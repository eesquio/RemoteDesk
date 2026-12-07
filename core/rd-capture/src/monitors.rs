use crate::CaptureError;
use rd_protocol::MonitorInfo;
use std::collections::HashMap;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_SDR_WHITE_LEVEL,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270, DXGI_MODE_ROTATION_ROTATE90,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

const MONITORINFOF_PRIMARY: u32 = 1;

/// Monitor com a localização DXGI (adaptador/saída) usada pela captura.
#[derive(Debug, Clone)]
pub(crate) struct Located {
    pub info: MonitorInfo,
    pub adapter_index: u32,
    pub output_index: u32,
    /// Branco SDR em unidades scRGB (1,0 = 80 nits); relevante só com HDR.
    pub sdr_white: f32,
}

fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

/// `\\.\DISPLAY3` → 3. Identificador estável enquanto a configuração não mudar.
fn display_number(gdi_name: &str) -> Option<u32> {
    let digits: String = gdi_name
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

/// Nome amigável (ex.: "DELL U2720Q") por nome GDI, via DisplayConfig.
fn friendly_names() -> HashMap<String, (String, f32)> {
    let mut out = HashMap::new();
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        ) != ERROR_SUCCESS
        {
            return out;
        }
        for p in paths.iter().take(np as usize) {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: p.sourceInfo.adapterId,
                    id: p.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
                continue;
            }
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: p.targetInfo.adapterId,
                    id: p.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut target.header) != 0 {
                continue;
            }
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    size: std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                    adapterId: p.targetInfo.adapterId,
                    id: p.targetInfo.id,
                },
                ..Default::default()
            };
            let sdr_white = if DisplayConfigGetDeviceInfo(&mut white.header) == 0 {
                white.SDRWhiteLevel as f32 / 1000.0
            } else {
                1.0
            };
            let gdi = wide_to_string(&source.viewGdiDeviceName);
            let name = wide_to_string(&target.monitorFriendlyDeviceName);
            if !name.trim().is_empty() {
                out.insert(gdi, (name, sdr_white));
            } else {
                out.insert(gdi, (String::new(), sdr_white));
            }
        }
    }
    out
}

pub(crate) fn enumerate() -> Result<Vec<Located>, CaptureError> {
    let names = friendly_names();
    let mut result = Vec::new();
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut ai = 0;
        while let Ok(adapter) = factory.EnumAdapters1(ai) {
            let mut oi = 0;
            while let Ok(output) = adapter.EnumOutputs(oi) {
                let desc = output.GetDesc()?;
                if desc.AttachedToDesktop.as_bool() {
                    let gdi = wide_to_string(&desc.DeviceName);
                    let r = desc.DesktopCoordinates;
                    let mut mi = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    let primary = GetMonitorInfoW(desc.Monitor, &mut mi).as_bool()
                        && (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
                    let (mut dx, mut dy) = (96u32, 96u32);
                    let scale = if GetDpiForMonitor(desc.Monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() {
                        ((dx as f32 / 96.0) * 100.0).round() as u16
                    } else {
                        100
                    };
                    let rotation = match desc.Rotation {
                        DXGI_MODE_ROTATION_ROTATE90 => 90,
                        DXGI_MODE_ROTATION_ROTATE180 => 180,
                        DXGI_MODE_ROTATION_ROTATE270 => 270,
                        _ => 0,
                    };
                    let id = display_number(&gdi).unwrap_or(ai * 16 + oi + 100);
                    let fallback = format!("Monitor {id}");
                    result.push(Located {
                        info: MonitorInfo {
                            id,
                            name: names
                                .get(&gdi)
                                .map(|(n, _)| n.clone())
                                .filter(|n| !n.is_empty())
                                .unwrap_or(fallback),
                            x: r.left,
                            y: r.top,
                            width: (r.right - r.left).max(0) as u32,
                            height: (r.bottom - r.top).max(0) as u32,
                            primary,
                            rotation,
                            scale_percent: scale,
                        },
                        adapter_index: ai,
                        output_index: oi,
                        sdr_white: names.get(&gdi).map(|(_, w)| *w).unwrap_or(1.0),
                    });
                }
                oi += 1;
            }
            ai += 1;
        }
    }
    // Ordena: principal primeiro, depois da esquerda para a direita.
    result.sort_by_key(|m| (!m.info.primary, m.info.x, m.info.y));
    Ok(result)
}

/// Lista os monitores ativos do computador.
pub fn list_monitors() -> Result<Vec<MonitorInfo>, CaptureError> {
    Ok(enumerate()?.into_iter().map(|m| m.info).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_number_parses_gdi_names() {
        assert_eq!(display_number(r"\\.\DISPLAY1"), Some(1));
        assert_eq!(display_number(r"\\.\DISPLAY12"), Some(12));
        assert_eq!(display_number("sem numero"), None);
    }

    /// Executa no hardware real: deve haver ao menos um monitor, com
    /// exatamente um principal e dimensões válidas.
    #[test]
    fn enumerates_real_monitors() {
        crate::ensure_dpi_awareness();
        let list = list_monitors().expect("enumeração deve funcionar");
        assert!(!list.is_empty(), "nenhum monitor encontrado");
        assert_eq!(list.iter().filter(|m| m.primary).count(), 1);
        for m in &list {
            assert!(m.width > 0 && m.height > 0);
            assert!(m.scale_percent >= 100);
            eprintln!("{m:?}");
        }
        let mut ids: Vec<u32> = list.iter().map(|m| m.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), list.len(), "IDs devem ser únicos");
    }
}
