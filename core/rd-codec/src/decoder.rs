use crate::mf::{self, MfRuntime};
use crate::CodecError;
use windows::core::Interface;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;

/// Quadro decodificado em NV12 (sem preenchimento entre linhas).
#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub nv12: Vec<u8>,
    pub pts_us: u64,
}

/// Decodificador H.264 da Microsoft (software, baixa latência).
pub struct H264Decoder {
    transform: IMFTransform,
    in_id: u32,
    out_id: u32,
    width: u32,
    height: u32,
    coded_width: u32,
    coded_height: u32,
    stride: u32,
    provides_samples: bool,
    out_size: u32,
    _rt: MfRuntime,
}

impl H264Decoder {
    pub fn new() -> Result<Self, CodecError> {
        let rt = MfRuntime::start()?;
        unsafe {
            let transform: IMFTransform = CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            // Baixa latência: entrega cada quadro assim que decodificado, sem
            // acumular para reordenação (o codificador não usa quadros B).
            if let Ok(attrs) = transform.GetAttributes() {
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            if let Ok(api) = transform.cast::<ICodecAPI>() {
                let _ = api.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
            }
            let (in_id, out_id) = mf::stream_ids(&transform);
            let in_type = mf::video_type(&MFVideoFormat_H264, 0, 0, 0)?;
            transform.SetInputType(in_id, &in_type, 0)?;
            let mut dec = Self {
                transform,
                in_id,
                out_id,
                width: 0,
                height: 0,
                coded_width: 0,
                coded_height: 0,
                stride: 0,
                provides_samples: false,
                out_size: 0,
                _rt: rt,
            };
            dec.select_nv12_output()?;
            dec.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            dec.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(dec)
        }
    }

    fn select_nv12_output(&mut self) -> Result<(), CodecError> {
        unsafe {
            let mut i = 0;
            loop {
                let t = match self.transform.GetOutputAvailableType(self.out_id, i) {
                    Ok(t) => t,
                    Err(e) if e.code() == MF_E_NO_MORE_TYPES => {
                        return Err(CodecError::Codec("decodificador sem saída NV12".into()))
                    }
                    Err(e) => return Err(e.into()),
                };
                if t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                    self.transform.SetOutputType(self.out_id, &t, 0)?;
                    if let Ok(size) = t.GetUINT64(&MF_MT_FRAME_SIZE) {
                        self.coded_width = (size >> 32) as u32;
                        self.coded_height = size as u32;
                    }
                    // Área visível (o decodificador alinha a altura a 16:
                    // 1080 → 1088; 360 → 368).
                    let (dw, dh) = read_aperture(&t).unwrap_or((self.coded_width, self.coded_height));
                    self.width = dw.min(self.coded_width) & !1;
                    self.height = dh.min(self.coded_height) & !1;
                    self.stride = t
                        .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                        .map(|s| s as i32)
                        .ok()
                        .filter(|s| *s > 0)
                        .map(|s| s as u32)
                        .unwrap_or(self.coded_width);
                    let info = self.transform.GetOutputStreamInfo(self.out_id)?;
                    self.provides_samples = info.dwFlags
                        & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
                            | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32)
                        != 0;
                    self.out_size = info.cbSize.max(self.stride * self.coded_height * 3 / 2);
                    return Ok(());
                }
                i += 1;
            }
        }
    }

    /// Decodifica um acesso Annex B. Retorna os quadros prontos.
    pub fn decode(&mut self, data: &[u8], pts_us: u64) -> Result<Vec<DecodedFrame>, CodecError> {
        let sample = mf::sample_from(data, (pts_us * 10) as i64, 0)?;
        let mut out = Vec::new();
        unsafe {
            match self.transform.ProcessInput(self.in_id, &sample, 0) {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_NOTACCEPTING => {
                    self.drain(&mut out)?;
                    self.transform.ProcessInput(self.in_id, &sample, 0)?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        self.drain(&mut out)?;
        Ok(out)
    }

    fn drain(&mut self, out: &mut Vec<DecodedFrame>) -> Result<(), CodecError> {
        loop {
            match mf::process_output(&self.transform, self.out_id, self.provides_samples, self.out_size) {
                Ok(Some(s)) => {
                    let raw = mf::sample_bytes(&s)?;
                    out.push(self.unpad(raw, mf::sample_time_us(&s)));
                }
                Ok(None) => return Ok(()),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.select_nv12_output()?,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Remove o preenchimento (stride e linhas de alinhamento) do buffer NV12,
    /// mantendo só a área visível.
    fn unpad(&self, raw: Vec<u8>, pts_us: u64) -> DecodedFrame {
        let (w, h, s) = (self.width as usize, self.height as usize, self.stride as usize);
        let ch = self.coded_height as usize;
        if s == w && ch == h {
            return DecodedFrame {
                width: self.width,
                height: self.height,
                nv12: raw,
                pts_us,
            };
        }
        if raw.len() < s * ch + s * (h / 2) {
            // Buffer inesperado: entrega como veio, sem recortar.
            return DecodedFrame {
                width: self.width,
                height: self.height,
                nv12: raw,
                pts_us,
            };
        }
        let mut v = Vec::with_capacity(w * h * 3 / 2);
        for row in 0..h {
            v.extend_from_slice(&raw[row * s..row * s + w]);
        }
        let uv = s * ch;
        for row in 0..h / 2 {
            v.extend_from_slice(&raw[uv + row * s..uv + row * s + w]);
        }
        DecodedFrame {
            width: self.width,
            height: self.height,
            nv12: v,
            pts_us,
        }
    }
}

/// Lê `MF_MT_MINIMUM_DISPLAY_APERTURE` (MFVideoArea) → (largura, altura).
fn read_aperture(t: &IMFMediaType) -> Option<(u32, u32)> {
    unsafe {
        let mut area = MFVideoArea::default();
        let buf = std::slice::from_raw_parts_mut(
            &mut area as *mut MFVideoArea as *mut u8,
            std::mem::size_of::<MFVideoArea>(),
        );
        t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, buf, None).ok()?;
        (area.Area.cx > 0 && area.Area.cy > 0).then_some((area.Area.cx as u32, area.Area.cy as u32))
    }
}
