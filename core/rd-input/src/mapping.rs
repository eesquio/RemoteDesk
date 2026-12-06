//! Cálculos puros (testáveis em qualquer plataforma).

use rd_protocol::MonitorInfo;

/// Retângulo do desktop virtual (todos os monitores), em pixels físicos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualDesktop {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl VirtualDesktop {
    /// Calcula a partir da lista de monitores.
    pub fn from_monitors(monitors: &[MonitorInfo]) -> Option<Self> {
        let left = monitors.iter().map(|m| m.x).min()?;
        let top = monitors.iter().map(|m| m.y).min()?;
        let right = monitors.iter().map(|m| m.x + m.width as i32).max()?;
        let bottom = monitors.iter().map(|m| m.y + m.height as i32).max()?;
        Some(Self {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }
}

/// Ponto normalizado (0–1) dentro do monitor → pixel no desktop virtual.
pub fn monitor_point(m: &MonitorInfo, x: f32, y: f32) -> Option<(i32, i32)> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let x = x.clamp(0.0, 1.0);
    let y = y.clamp(0.0, 1.0);
    let px = m.x + (x * (m.width.saturating_sub(1)) as f32).round() as i32;
    let py = m.y + (y * (m.height.saturating_sub(1)) as f32).round() as i32;
    Some((px, py))
}

/// Pixel do desktop virtual → coordenadas absolutas do `SendInput`
/// (0–65535 com `MOUSEEVENTF_VIRTUALDESK`).
pub fn to_absolute(vd: &VirtualDesktop, px: i32, py: i32) -> (i32, i32) {
    let nx = ((px - vd.x) as i64 * 65535 / (vd.width - 1).max(1) as i64) as i32;
    let ny = ((py - vd.y) as i64 * 65535 / (vd.height - 1).max(1) as i64) as i32;
    (nx.clamp(0, 65535), ny.clamp(0, 65535))
}

/// Inverso aproximado de [`to_absolute`] (usado nos testes).
pub fn from_absolute(vd: &VirtualDesktop, nx: i32, ny: i32) -> (i32, i32) {
    let px = vd.x + ((nx as i64 * (vd.width - 1) as i64 + 32767) / 65535) as i32;
    let py = vd.y + ((ny as i64 * (vd.height - 1) as i64 + 32767) / 65535) as i32;
    (px, py)
}

/// Teclas que exigem a flag "estendida" no `SendInput`.
pub fn is_extended_key(vk: u16) -> bool {
    matches!(
        vk,
        0x21..=0x28 // PageUp, PageDown, End, Home, setas
            | 0x2C // Print Screen
            | 0x2D // Insert
            | 0x2E // Delete
            | 0x5B | 0x5C | 0x5D // Win esquerda/direita, Menu
            | 0x6F // Num /
            | 0x90 // NumLock
            | 0xA3 // Ctrl direito
            | 0xA5 // Alt direito (AltGr)
    )
}

/// Converte um código USB HID (página de teclado 0x07, com ou sem o prefixo
/// de página) no código de varredura PS/2 "set 1" usado pelo Windows.
/// Retorna `(scan, estendida)`. Teclas sem equivalente retornam `None`.
pub fn hid_to_scan(usage: u32) -> Option<(u16, bool)> {
    let page = usage >> 16;
    if page != 0 && page != 0x07 {
        return None;
    }
    let u = (usage & 0xFFFF) as u16;
    const LETTERS: [u16; 26] = [
        0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18,
        0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
    ];
    let n = |s: u16| Some((s, false));
    let e = |s: u16| Some((s, true));
    match u {
        0x04..=0x1D => n(LETTERS[(u - 0x04) as usize]),
        0x1E..=0x26 => n(u - 0x1E + 0x02), // 1–9
        0x27 => n(0x0B),                   // 0
        0x28 => n(0x1C),                   // Enter
        0x29 => n(0x01),                   // Esc
        0x2A => n(0x0E),                   // Backspace
        0x2B => n(0x0F),                   // Tab
        0x2C => n(0x39),                   // Espaço
        0x2D => n(0x0C),
        0x2E => n(0x0D),
        0x2F => n(0x1A),
        0x30 => n(0x1B),
        0x31 | 0x32 => n(0x2B),
        0x33 => n(0x27), // ç no ABNT2
        0x34 => n(0x28),
        0x35 => n(0x29),
        0x36 => n(0x33),
        0x37 => n(0x34),
        0x38 => n(0x35),
        0x39 => n(0x3A),                   // Caps Lock
        0x3A..=0x43 => n(u - 0x3A + 0x3B), // F1–F10
        0x44 => n(0x57),                   // F11
        0x45 => n(0x58),                   // F12
        0x46 => e(0x37),                   // Print Screen
        0x47 => n(0x46),                   // Scroll Lock
        0x49 => e(0x52),                   // Insert
        0x4A => e(0x47),                   // Home
        0x4B => e(0x49),                   // Page Up
        0x4C => e(0x53),                   // Delete
        0x4D => e(0x4F),                   // End
        0x4E => e(0x51),                   // Page Down
        0x4F => e(0x4D),                   // →
        0x50 => e(0x4B),                   // ←
        0x51 => e(0x50),                   // ↓
        0x52 => e(0x48),                   // ↑
        0x53 => e(0x45),                   // Num Lock
        0x54 => e(0x35),                   // Num /
        0x55 => n(0x37),                   // Num *
        0x56 => n(0x4A),                   // Num -
        0x57 => n(0x4E),                   // Num +
        0x58 => e(0x1C),                   // Num Enter
        0x59 => n(0x4F),
        0x5A => n(0x50),
        0x5B => n(0x51),
        0x5C => n(0x4B),
        0x5D => n(0x4C),
        0x5E => n(0x4D),
        0x5F => n(0x47),
        0x60 => n(0x48),
        0x61 => n(0x49),
        0x62 => n(0x52), // Num 0
        0x63 => n(0x53), // Num .
        0x64 => n(0x56), // \ ao lado do Shift esquerdo (ABNT2)
        0x65 => e(0x5D), // Menu
        0x67 => n(0x59), // Num =
        0x68..=0x6F => n(u - 0x68 + 0x64), // F13–F20
        0x70 => n(0x6C),
        0x71 => n(0x6D),
        0x72 => n(0x6E),
        0x73 => n(0x76), // F24
        0x85 => n(0x7E), // Num , (ABNT2)
        0x87 => n(0x73), // /? (ABNT2, Internacional 1)
        0x88 => n(0x70),
        0x89 => n(0x7D),
        0x8A => n(0x79),
        0x8B => n(0x7B),
        0xE0 => n(0x1D), // Ctrl esquerdo
        0xE1 => n(0x2A), // Shift esquerdo
        0xE2 => n(0x38), // Alt esquerdo
        0xE3 => e(0x5B), // Win esquerdo
        0xE4 => e(0x1D), // Ctrl direito
        0xE5 => n(0x36), // Shift direito
        0xE6 => e(0x38), // AltGr
        0xE7 => e(0x5C), // Win direito
        _ => None,
    }
}

/// Códigos virtuais aceitos (1–254; exclui botões de mouse 0x01–0x06).
pub fn is_valid_key(vk: u16) -> bool {
    (0x07..=0xFE).contains(&vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(id: u32, x: i32, y: i32, w: u32, h: u32) -> MonitorInfo {
        MonitorInfo {
            id,
            name: String::new(),
            x,
            y,
            width: w,
            height: h,
            primary: x == 0 && y == 0,
            rotation: 0,
            scale_percent: 100,
        }
    }

    #[test]
    fn virtual_desktop_with_negative_monitor() {
        // Secundário à esquerda e acima do principal.
        let ms = [mon(1, 0, 0, 2560, 1440), mon(2, -1920, -200, 1920, 1080)];
        let vd = VirtualDesktop::from_monitors(&ms).unwrap();
        assert_eq!(vd, VirtualDesktop { x: -1920, y: -200, width: 4480, height: 1640 });
        assert_eq!(monitor_point(&ms[1], 0.0, 0.0), Some((-1920, -200)));
        assert_eq!(monitor_point(&ms[1], 1.0, 1.0), Some((-1, 879)));
        assert_eq!(to_absolute(&vd, -1920, -200), (0, 0));
        assert_eq!(to_absolute(&vd, 2559, 1439), (65535, 65535));
    }

    #[test]
    fn absolute_roundtrip_is_pixel_exact() {
        let ms = [mon(1, 0, 0, 2560, 1440), mon(2, 2560, 0, 2560, 1440), mon(3, -1080, 0, 1080, 1920)];
        let vd = VirtualDesktop::from_monitors(&ms).unwrap();
        for m in &ms {
            for (x, y) in [(0.0, 0.0), (0.5, 0.5), (1.0, 1.0), (0.123, 0.987)] {
                let (px, py) = monitor_point(m, x, y).unwrap();
                let (nx, ny) = to_absolute(&vd, px, py);
                let (bx, by) = from_absolute(&vd, nx, ny);
                assert!((bx - px).abs() <= 1 && (by - py).abs() <= 1, "{m:?} {x},{y}");
            }
        }
    }

    #[test]
    fn rejects_nan_and_clamps() {
        let m = mon(1, 0, 0, 100, 100);
        assert_eq!(monitor_point(&m, f32::NAN, 0.5), None);
        assert_eq!(monitor_point(&m, 2.0, -1.0), Some((99, 0)));
    }

    #[test]
    fn hid_to_scan_table() {
        assert_eq!(hid_to_scan(0x0007_0004), Some((0x1E, false))); // A
        assert_eq!(hid_to_scan(0x04), Some((0x1E, false)));
        assert_eq!(hid_to_scan(0x0007_001D), Some((0x2C, false))); // Z
        assert_eq!(hid_to_scan(0x0007_0027), Some((0x0B, false))); // 0
        assert_eq!(hid_to_scan(0x0007_0033), Some((0x27, false))); // ç
        assert_eq!(hid_to_scan(0x0007_0087), Some((0x73, false))); // /? ABNT2
        assert_eq!(hid_to_scan(0x0007_0050), Some((0x4B, true))); // ←
        assert_eq!(hid_to_scan(0x0007_00E6), Some((0x38, true))); // AltGr
        assert_eq!(hid_to_scan(0x0007_0045), Some((0x58, false))); // F12
        assert_eq!(hid_to_scan(0x000C_00E9), None); // página de mídia
        assert_eq!(hid_to_scan(0x0007_0048), None); // Pause (sem equivalente simples)
        // Nenhuma tecla mapeada para scan 0.
        for u in 0..=0xFFu32 {
            if let Some((s, _)) = hid_to_scan(u) {
                assert!(s > 0 && s < 0x80, "usage {u:#x} → {s:#x}");
            }
        }
    }

    #[test]
    fn key_classification() {
        assert!(is_extended_key(0x25)); // seta esquerda
        assert!(!is_extended_key(0x41)); // A
        assert!(is_valid_key(0x41));
        assert!(!is_valid_key(0x01)); // botão do mouse
        assert!(!is_valid_key(0xFF));
    }
}
