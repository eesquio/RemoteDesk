//! Funções auxiliares de Media Foundation.

use crate::CodecError;
use std::mem::ManuallyDrop;
use windows::core::GUID;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

/// Mantém COM e Media Foundation ativos enquanto existir.
pub(crate) struct MfRuntime;

impl MfRuntime {
    pub(crate) fn start() -> Result<Self, CodecError> {
        unsafe {
            // Pode retornar S_FALSE (já iniciado) ou RPC_E_CHANGED_MODE; ambos
            // são aceitáveis para o uso do Media Foundation.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE)
                .map_err(|e| CodecError::MediaFoundation(e.message()))?;
        }
        Ok(MfRuntime)
    }
}

impl Drop for MfRuntime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}

pub(crate) fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

pub(crate) fn video_type(
    subtype: &GUID,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<IMFMediaType, CodecError> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        if width > 0 && height > 0 {
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
        }
        if fps > 0 {
            t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        }
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        Ok(t)
    }
}

/// Cria uma amostra com um buffer contendo `data`.
pub(crate) fn sample_from(data: &[u8], time_100ns: i64, duration_100ns: i64) -> Result<IMFSample, CodecError> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut ptr = std::ptr::null_mut();
        buffer.Lock(&mut ptr, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(data.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time_100ns)?;
        if duration_100ns > 0 {
            sample.SetSampleDuration(duration_100ns)?;
        }
        Ok(sample)
    }
}

/// Amostra vazia para MFTs que não fornecem as próprias amostras de saída.
pub(crate) fn empty_sample(size: u32) -> Result<IMFSample, CodecError> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(size.max(1))?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        Ok(sample)
    }
}

/// Copia o conteúdo de uma amostra.
pub(crate) fn sample_bytes(sample: &IMFSample) -> Result<Vec<u8>, CodecError> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        buffer.Lock(&mut ptr, None, Some(&mut len))?;
        let v = std::slice::from_raw_parts(ptr, len as usize).to_vec();
        buffer.Unlock()?;
        Ok(v)
    }
}

pub(crate) fn sample_time_us(sample: &IMFSample) -> u64 {
    unsafe { sample.GetSampleTime().map(|t| (t.max(0) / 10) as u64).unwrap_or(0) }
}

/// Executa um `ProcessOutput` de um fluxo. Retorna:
/// - `Ok(Some(sample))` com a amostra produzida;
/// - `Ok(None)` se o MFT precisa de mais entrada;
/// - `Err` em outros erros (inclusive mudança de formato, tratada pelo chamador).
pub(crate) fn process_output(
    transform: &IMFTransform,
    stream_id: u32,
    provides_samples: bool,
    buffer_size: u32,
) -> Result<Option<IMFSample>, windows::core::Error> {
    unsafe {
        let mut out = [MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: stream_id,
            pSample: ManuallyDrop::new(if provides_samples {
                None
            } else {
                Some(empty_sample(buffer_size).map_err(|_| windows::core::Error::from(MF_E_NOTACCEPTING))?)
            }),
            dwStatus: 0,
            pEvents: ManuallyDrop::new(None),
        }];
        let mut status = 0u32;
        let r = transform.ProcessOutput(0, &mut out, &mut status);
        let sample = ManuallyDrop::take(&mut out[0].pSample);
        drop(ManuallyDrop::take(&mut out[0].pEvents));
        match r {
            Ok(()) => Ok(sample),
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            Err(e) => Err(e),
        }
    }
}

pub(crate) fn stream_ids(transform: &IMFTransform) -> (u32, u32) {
    let mut i = [0u32];
    let mut o = [0u32];
    unsafe {
        if transform.GetStreamIDs(&mut i, &mut o).is_ok() {
            (i[0], o[0])
        } else {
            (0, 0)
        }
    }
}

/// Nome amigável de um MFT registrado.
pub(crate) fn friendly_name(activate: &IMFActivate) -> String {
    unsafe {
        let mut buf = [0u16; 256];
        let mut len = 0u32;
        if activate
            .GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, Some(&mut len))
            .is_ok()
        {
            String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())])
        } else {
            "Codificador de hardware".to_string()
        }
    }
}
