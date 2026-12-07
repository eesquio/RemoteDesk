use crate::hdr::ToneMap;
use crate::monitors::{enumerate, Located};
use crate::CaptureError;
use rd_protocol::MonitorInfo;
use std::cell::RefCell;
use windows::core::Interface;
use windows::Win32::Foundation::{E_INVALIDARG, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5, IDXGIOutput6, IDXGIOutputDuplication,
    IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

/// Resultado de uma tentativa de captura.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureEvent {
    /// Nada mudou dentro do tempo de espera.
    NoChange,
    /// Imagem nova disponível (ou só o ponteiro mudou; a imagem anterior
    /// continua disponível para reenvio).
    Updated { image_changed: bool },
}

/// Visão de leitura da imagem capturada (BGRA, 4 bytes por pixel).
pub struct FrameView<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    pub width: u32,
    pub height: u32,
}

/// Captura contínua de um monitor via DXGI Desktop Duplication.
pub struct Capturer {
    monitor: MonitorInfo,
    _device: ID3D11Device,
    context: ID3D11DeviceContext,
    dupl: IDXGIOutputDuplication,
    staging: Option<ID3D11Texture2D>,
    staging_size: (u32, u32),
    has_image: bool,
    cursor: Option<(i32, i32)>,
    frame_held: bool,
    staging_format: DXGI_FORMAT,
    /// Presente quando o monitor está em HDR: converte scRGB → BGRA.
    tone_map: Option<ToneMap>,
    converted: RefCell<Vec<u8>>,
}

// O Capturer é usado em uma única thread dedicada, mas precisa ser movido
// para ela após a criação.
unsafe impl Send for Capturer {}

impl Capturer {
    /// Cria a captura do monitor `monitor_id` (ver [`crate::list_monitors`]).
    pub fn new(monitor_id: u32) -> Result<Self, CaptureError> {
        let located = enumerate()?
            .into_iter()
            .find(|m| m.info.id == monitor_id)
            .ok_or(CaptureError::MonitorNotFound(monitor_id))?;
        Self::for_located(located)
    }

    fn for_located(m: Located) -> Result<Self, CaptureError> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let adapter = factory.EnumAdapters1(m.adapter_index)?;
            let output = adapter.EnumOutputs(m.output_index)?;

            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.ok_or_else(|| CaptureError::Windows("D3D11 sem dispositivo".into()))?;
            let context = context.ok_or_else(|| CaptureError::Windows("D3D11 sem contexto".into()))?;

            // Com HDR ligado a área de trabalho é composta em ponto flutuante.
            // Pedir BGRA faz o Windows cortar os valores (imagem estourada);
            // então captura em 16 bits e converte com o branco SDR do monitor.
            let hdr = output
                .cast::<IDXGIOutput6>()
                .and_then(|o| o.GetDesc1())
                .map(|d| d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)
                .unwrap_or(false);
            let formats: &[DXGI_FORMAT] = if hdr {
                &[DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM]
            } else {
                &[DXGI_FORMAT_B8G8R8A8_UNORM]
            };

            // DuplicateOutput1 (Windows 10 1703+) permite escolher o formato;
            // se indisponível, usa a API original. E_INVALIDARG aqui significa
            // que este processo já duplica a saída (outra transmissão ativa).
            let busy = |e: windows::core::Error| {
                if e.code() == E_INVALIDARG {
                    CaptureError::Busy
                } else {
                    CaptureError::from(e)
                }
            };
            let dupl = match output.cast::<IDXGIOutput5>() {
                Ok(o5) => match o5.DuplicateOutput1(&device, 0, formats) {
                    Ok(d) => d,
                    Err(e) if e.code() == E_INVALIDARG => return Err(CaptureError::Busy),
                    Err(_) => output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device).map_err(busy)?,
                },
                Err(_) => output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device).map_err(busy)?,
            };

            Ok(Self {
                monitor: m.info,
                _device: device,
                context,
                dupl,
                staging: None,
                staging_size: (0, 0),
                has_image: false,
                cursor: None,
                frame_held: false,
                staging_format: DXGI_FORMAT_B8G8R8A8_UNORM,
                tone_map: hdr.then(|| ToneMap::new(m.sdr_white)),
                converted: RefCell::new(Vec::new()),
            })
        }
    }

    pub fn monitor(&self) -> &MonitorInfo {
        &self.monitor
    }

    /// Posição do ponteiro relativa ao monitor, se visível nele.
    pub fn cursor(&self) -> Option<(i32, i32)> {
        self.cursor
    }

    /// Dimensões da imagem capturada (disponíveis após a primeira captura).
    pub fn frame_size(&self) -> (u32, u32) {
        self.staging_size
    }

    /// Aguarda até `timeout_ms` por uma atualização da tela.
    pub fn capture(&mut self, timeout_ms: u32) -> Result<CaptureEvent, CaptureError> {
        self.release_held();
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        unsafe {
            match self.dupl.AcquireNextFrame(timeout_ms, &mut info, &mut resource) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(CaptureEvent::NoChange),
                Err(e) => return Err(e.into()),
            }
        }
        self.frame_held = true;

        if info.LastMouseUpdateTime != 0 {
            let p = info.PointerPosition;
            self.cursor = p.Visible.as_bool().then_some((p.Position.x, p.Position.y));
        }

        let image_changed = info.LastPresentTime != 0 && info.AccumulatedFrames > 0;
        if image_changed {
            let resource =
                resource.ok_or_else(|| CaptureError::Windows("quadro sem recurso".into()))?;
            unsafe {
                let tex: ID3D11Texture2D = resource.cast()?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                self.ensure_staging(desc.Width, desc.Height, desc.Format)?;
                let staging = self.staging.as_ref().expect("staging criado");
                self.context.CopyResource(staging, &tex);
            }
            self.has_image = true;
        }
        // Libera o quadro o quanto antes para não atrasar a composição.
        self.release_held();

        if image_changed || (self.has_image && info.LastMouseUpdateTime != 0) {
            Ok(CaptureEvent::Updated { image_changed })
        } else {
            Ok(CaptureEvent::NoChange)
        }
    }

    /// Lê a última imagem capturada. Retorna `None` se ainda não houver imagem.
    pub fn read<R>(&self, f: impl FnOnce(&FrameView<'_>) -> R) -> Result<Option<R>, CaptureError> {
        let Some(staging) = self.staging.as_ref().filter(|_| self.has_image) else {
            return Ok(None);
        };
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let (w, h) = self.staging_size;
            let stride = mapped.RowPitch as usize;
            let data = std::slice::from_raw_parts(mapped.pData as *const u8, stride * h as usize);
            let r = match &self.tone_map {
                Some(tone) if self.staging_format == DXGI_FORMAT_R16G16B16A16_FLOAT => {
                    let mut bgra = self.converted.borrow_mut();
                    bgra.resize(w as usize * h as usize * 4, 0);
                    tone.convert(data, stride, w, h, &mut bgra);
                    f(&FrameView {
                        data: &bgra,
                        stride: w as usize * 4,
                        width: w,
                        height: h,
                    })
                }
                _ => f(&FrameView {
                    data,
                    stride,
                    width: w,
                    height: h,
                }),
            };
            self.context.Unmap(staging, 0);
            Ok(Some(r))
        }
    }

    fn ensure_staging(
        &mut self,
        w: u32,
        h: u32,
        format: DXGI_FORMAT,
    ) -> Result<(), CaptureError> {
        if self.staging.is_some() && self.staging_size == (w, h) && self.staging_format == format {
            return Ok(());
        }
        let supported = format == DXGI_FORMAT_B8G8R8A8_UNORM
            || (format == DXGI_FORMAT_R16G16B16A16_FLOAT && self.tone_map.is_some());
        if !supported {
            return Err(CaptureError::Unsupported(format!(
                "formato de superfície não suportado: {}",
                format.0
            )));
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { self._device.CreateTexture2D(&desc, None, Some(&mut tex))? };
        self.staging = tex;
        self.staging_size = (w, h);
        self.staging_format = format;
        self.has_image = false;
        Ok(())
    }

    fn release_held(&mut self) {
        if self.frame_held {
            unsafe {
                let _ = self.dupl.ReleaseFrame();
            }
            self.frame_held = false;
        }
    }
}

impl Drop for Capturer {
    fn drop(&mut self) {
        self.release_held();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Captura real do monitor principal: deve obter uma imagem com as
    /// dimensões do monitor em até 2 segundos.
    #[test]
    fn captures_primary_monitor() {
        crate::ensure_dpi_awareness();
        let primary = crate::list_monitors()
            .unwrap()
            .into_iter()
            .find(|m| m.primary)
            .unwrap();
        let mut cap = Capturer::new(primary.id).expect("captura deve iniciar");
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = false;
        while Instant::now() < deadline {
            if let CaptureEvent::Updated { .. } = cap.capture(100).unwrap() {
                let size = cap
                    .read(|v| {
                        assert!(v.stride >= v.width as usize * 4);
                        (v.width, v.height)
                    })
                    .unwrap();
                if let Some((w, h)) = size {
                    let (ew, eh) = if primary.rotation % 180 == 0 {
                        (primary.width, primary.height)
                    } else {
                        (primary.height, primary.width)
                    };
                    assert_eq!((w, h), (ew, eh));
                    got = true;
                    break;
                }
            }
        }
        assert!(got, "nenhum quadro capturado em 2 s");
    }
}
