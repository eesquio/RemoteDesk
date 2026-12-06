use crate::mf::{self, MfRuntime};
use crate::{nal, CodecError, EncodedFrame};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};
use windows::core::Interface;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;

/// Parâmetros do codificador. Largura e altura devem ser pares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncoderKind {
    Hardware(String),
    Software,
}

impl EncoderKind {
    pub fn describe(&self) -> String {
        match self {
            EncoderKind::Hardware(n) => format!("{n} (hardware)"),
            EncoderKind::Software => "Microsoft H.264 (software)".into(),
        }
    }
}

/// Codificador H.264 de baixa latência.
pub struct H264Encoder {
    transform: IMFTransform,
    codec_api: Option<ICodecAPI>,
    events: Option<IMFMediaEventGenerator>,
    kind: EncoderKind,
    config: EncoderConfig,
    in_id: u32,
    out_id: u32,
    provides_samples: bool,
    out_size: u32,
    pending_need_input: u32,
    sequence_header: Option<Vec<u8>>,
    frame_duration: i64,
    pts_offset_us: u64,
    _rt: MfRuntime,
}

impl H264Encoder {
    /// Cria o melhor codificador disponível: hardware primeiro, software
    /// como alternativa. `allow_hardware = false` força o software.
    pub fn new(config: EncoderConfig, allow_hardware: bool) -> Result<Self, CodecError> {
        if config.width == 0 || config.height == 0 || !config.width.is_multiple_of(2) || !config.height.is_multiple_of(2) {
            return Err(CodecError::Invalid("largura e altura devem ser pares e maiores que zero"));
        }
        let rt = MfRuntime::start()?;
        let mut errors = Vec::new();
        if allow_hardware {
            for (name, activate) in hardware_encoders()? {
                match Self::from_activate(&activate, name.clone(), config) {
                    Ok(mut enc) => match enc.self_test() {
                        Ok(()) => {
                            info!("codificador de hardware em uso: {name}");
                            return Ok(enc);
                        }
                        Err(e) => {
                            warn!("codificador {name} falhou no teste inicial: {e}");
                            errors.push(format!("{name}: {e}"));
                        }
                    },
                    Err(e) => {
                        debug!("codificador {name} indisponível: {e}");
                        errors.push(format!("{name}: {e}"));
                    }
                }
                unsafe {
                    let _ = activate.ShutdownObject();
                }
            }
        }
        let transform: IMFTransform = unsafe {
            CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| CodecError::NoEncoder(format!("{}; {}", e.message(), errors.join("; "))))?
        };
        let mut enc = Self::configure(transform, EncoderKind::Software, config, false)?;
        enc.self_test()?;
        info!("codificador por software em uso");
        drop(rt);
        Ok(enc)
    }

    fn from_activate(activate: &IMFActivate, name: String, config: EncoderConfig) -> Result<Self, CodecError> {
        let transform: IMFTransform = unsafe { activate.ActivateObject()? };
        Self::configure(transform, EncoderKind::Hardware(name), config, true)
    }

    fn configure(
        transform: IMFTransform,
        kind: EncoderKind,
        config: EncoderConfig,
        is_async: bool,
    ) -> Result<Self, CodecError> {
        unsafe {
            let mut events = None;
            if is_async {
                let attrs = transform.GetAttributes()?;
                attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                events = Some(transform.cast::<IMFMediaEventGenerator>()?);
            }
            let codec_api = transform.cast::<ICodecAPI>().ok();
            if let Some(api) = &codec_api {
                // Configurações opcionais: nem todo codificador aceita todas.
                let gop = (config.fps * 2).max(1);
                let _ = api.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
                let _ = api.SetValue(
                    &CODECAPI_AVEncCommonRateControlMode,
                    &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
                );
                let _ = api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(config.bitrate_kbps * 1000));
                let _ = api.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(gop));
                let _ = api.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
            }
            let (in_id, out_id) = mf::stream_ids(&transform);

            // Codificadores: tipo de saída antes do de entrada.
            let out_type = mf::video_type(&MFVideoFormat_H264, config.width, config.height, config.fps)?;
            out_type.SetUINT32(&MF_MT_AVG_BITRATE, config.bitrate_kbps * 1000)?;
            out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            transform.SetOutputType(out_id, &out_type, 0)?;

            let in_type = mf::video_type(&MFVideoFormat_NV12, config.width, config.height, config.fps)?;
            in_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            in_type.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
            in_type.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            transform.SetInputType(in_id, &in_type, 0)?;

            let info = transform.GetOutputStreamInfo(out_id)?;
            let provides_samples = info.dwFlags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32)
                != 0;
            let out_size = info.cbSize.max(config.width * config.height * 3 / 2);

            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;

            let sequence_header = transform
                .GetOutputCurrentType(out_id)
                .ok()
                .and_then(|t| read_blob(&t, &MF_MT_MPEG_SEQUENCE_HEADER))
                .map(|b| nal::to_annexb_parameter_sets(&b));

            Ok(Self {
                transform,
                codec_api,
                events,
                kind,
                config,
                in_id,
                out_id,
                provides_samples,
                out_size,
                pending_need_input: 0,
                sequence_header,
                frame_duration: 10_000_000 / config.fps.max(1) as i64,
                pts_offset_us: 0,
                _rt: MfRuntime::start()?,
            })
        }
    }

    /// Codifica alguns quadros sintéticos para confirmar que o codificador
    /// realmente produz H.264 decodificável (alguns drivers aceitam a
    /// configuração mas falham ao codificar).
    fn self_test(&mut self) -> Result<(), CodecError> {
        let size = (self.config.width * self.config.height * 3 / 2) as usize;
        let frame = vec![128u8; size];
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut got = false;
        let mut i = 0u64;
        while Instant::now() < deadline && !got {
            for f in self.encode(&frame, i * 33_333, i == 0)? {
                if nal::contains_idr(&f.data) {
                    got = true;
                }
            }
            i += 1;
        }
        if got {
            // Mantém os carimbos de tempo crescentes no fluxo real.
            self.pts_offset_us = (i + 1) * 33_333;
            Ok(())
        } else {
            Err(CodecError::Codec("o codificador não produziu quadros".into()))
        }
    }

    pub fn kind(&self) -> &EncoderKind {
        &self.kind
    }

    pub fn config(&self) -> EncoderConfig {
        self.config
    }

    /// Codifica um quadro NV12. Pode retornar zero ou mais quadros
    /// codificados (codificadores de hardware podem ter atraso de um quadro).
    pub fn encode(&mut self, nv12: &[u8], pts_us: u64, force_keyframe: bool) -> Result<Vec<EncodedFrame>, CodecError> {
        let expected = (self.config.width * self.config.height * 3 / 2) as usize;
        if nv12.len() < expected {
            return Err(CodecError::Invalid("quadro NV12 menor que o esperado"));
        }
        if force_keyframe {
            if let Some(api) = &self.codec_api {
                unsafe {
                    let _ = api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
                }
            }
        }
        let pts = pts_us + self.pts_offset_us;
        let sample = mf::sample_from(&nv12[..expected], (pts * 10) as i64, self.frame_duration)?;
        let mut out = Vec::new();
        if self.events.is_some() {
            self.encode_async(&sample, &mut out)?;
        } else {
            self.encode_sync(&sample, &mut out)?;
        }
        for f in &mut out {
            f.pts_us = f.pts_us.saturating_sub(self.pts_offset_us);
        }
        Ok(out)
    }

    fn encode_sync(&mut self, sample: &IMFSample, out: &mut Vec<EncodedFrame>) -> Result<(), CodecError> {
        unsafe {
            match self.transform.ProcessInput(self.in_id, sample, 0) {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_NOTACCEPTING => {
                    self.drain_outputs(out)?;
                    self.transform.ProcessInput(self.in_id, sample, 0)?;
                }
                Err(e) => return Err(e.into()),
            }
        }
        self.drain_outputs(out)
    }

    fn drain_outputs(&mut self, out: &mut Vec<EncodedFrame>) -> Result<(), CodecError> {
        loop {
            match mf::process_output(&self.transform, self.out_id, self.provides_samples, self.out_size) {
                Ok(Some(s)) => out.push(self.make_frame(&s)?),
                Ok(None) => return Ok(()),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.renegotiate_output()?,
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn encode_async(&mut self, sample: &IMFSample, out: &mut Vec<EncodedFrame>) -> Result<(), CodecError> {
        // Espera o pedido de entrada (normalmente imediato).
        let deadline = Instant::now() + Duration::from_millis(500);
        self.pump_events(out)?;
        while self.pending_need_input == 0 {
            if Instant::now() > deadline {
                return Err(CodecError::Codec("codificador de hardware não aceitou entrada".into()));
            }
            std::thread::sleep(Duration::from_millis(1));
            self.pump_events(out)?;
        }
        unsafe { self.transform.ProcessInput(self.in_id, sample, 0)? };
        self.pending_need_input -= 1;
        // Aguarda brevemente a saída deste quadro para manter a latência baixa.
        let wait_until = Instant::now() + Duration::from_millis(30);
        let before = out.len();
        loop {
            self.pump_events(out)?;
            if out.len() > before || Instant::now() > wait_until {
                break;
            }
            std::thread::sleep(Duration::from_micros(500));
        }
        Ok(())
    }

    fn pump_events(&mut self, out: &mut Vec<EncodedFrame>) -> Result<(), CodecError> {
        let Some(events) = self.events.clone() else { return Ok(()) };
        loop {
            let ev = unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) };
            let ev = match ev {
                Ok(ev) => ev,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                Err(e) => return Err(e.into()),
            };
            let t = unsafe { ev.GetType()? };
            if t == METransformNeedInput.0 as u32 {
                self.pending_need_input += 1;
            } else if t == METransformHaveOutput.0 as u32 {
                match mf::process_output(&self.transform, self.out_id, self.provides_samples, self.out_size) {
                    Ok(Some(s)) => out.push(self.make_frame(&s)?),
                    Ok(None) => {}
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.renegotiate_output()?,
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }

    fn renegotiate_output(&mut self) -> Result<(), CodecError> {
        unsafe {
            let t = self.transform.GetOutputAvailableType(self.out_id, 0)?;
            self.transform.SetOutputType(self.out_id, &t, 0)?;
            if let Some(b) = read_blob(&t, &MF_MT_MPEG_SEQUENCE_HEADER) {
                self.sequence_header = Some(nal::to_annexb_parameter_sets(&b));
            }
            let info = self.transform.GetOutputStreamInfo(self.out_id)?;
            self.out_size = info.cbSize.max(self.out_size);
        }
        Ok(())
    }

    fn make_frame(&mut self, sample: &IMFSample) -> Result<EncodedFrame, CodecError> {
        let mut data = mf::sample_bytes(sample)?;
        let keyframe = nal::contains_idr(&data);
        // Garante SPS/PPS em todo quadro-chave (para quem entra no meio do fluxo).
        if keyframe && !nal::contains_parameter_sets(&data) {
            if self.sequence_header.is_none() {
                self.sequence_header = unsafe {
                    self.transform
                        .GetOutputCurrentType(self.out_id)
                        .ok()
                        .and_then(|t| read_blob(&t, &MF_MT_MPEG_SEQUENCE_HEADER))
                        .map(|b| nal::to_annexb_parameter_sets(&b))
                };
            }
            if let Some(h) = &self.sequence_header {
                let mut v = h.clone();
                v.extend_from_slice(&data);
                data = v;
            }
        } else if keyframe {
            // Guarda os parâmetros vistos no fluxo.
            let units = nal::nal_units(&data);
            let mut ps = Vec::new();
            for u in units {
                if matches!(nal::nal_type(u), nal::NAL_SPS | nal::NAL_PPS) {
                    ps.extend_from_slice(&[0, 0, 0, 1]);
                    ps.extend_from_slice(u);
                }
            }
            self.sequence_header = Some(ps);
        }
        Ok(EncodedFrame {
            data,
            keyframe,
            pts_us: mf::sample_time_us(sample),
        })
    }
}

impl Drop for H264Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            if let Some(ev) = &self.events {
                if let Ok(shutdown) = ev.cast::<IMFShutdown>() {
                    let _ = shutdown.Shutdown();
                }
            }
        }
    }
}

fn read_blob(t: &IMFMediaType, key: &windows::core::GUID) -> Option<Vec<u8>> {
    unsafe {
        let size = t.GetBlobSize(key).ok()?;
        let mut buf = vec![0u8; size as usize];
        t.GetBlob(key, &mut buf, None).ok()?;
        Some(buf)
    }
}

/// Codificadores H.264 de hardware registrados (em ordem de preferência do sistema).
fn hardware_encoders() -> Result<Vec<(String, IMFActivate)>, CodecError> {
    unsafe {
        let input = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_NV12,
        };
        let output = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_H264,
        };
        let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0),
            Some(&input),
            Some(&output),
            &mut ptr,
            &mut count,
        )?;
        let mut list = Vec::new();
        if !ptr.is_null() {
            for i in 0..count as usize {
                if let Some(a) = std::ptr::read(ptr.add(i)) {
                    list.push((mf::friendly_name(&a), a));
                }
            }
            CoTaskMemFree(Some(ptr as *const _));
        }
        Ok(list)
    }
}

/// Lista os nomes dos codificadores de hardware disponíveis (diagnóstico).
pub fn list_hardware_encoders() -> Vec<String> {
    let Ok(_rt) = MfRuntime::start() else { return Vec::new() };
    hardware_encoders()
        .map(|v| v.into_iter().map(|(n, _)| n).collect())
        .unwrap_or_default()
}
