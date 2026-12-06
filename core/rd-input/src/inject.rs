use crate::mapping::{self, VirtualDesktop};
use crate::InputError;
use rd_protocol::{InputEvent, MonitorInfo, MouseButton, MAX_INPUT_TEXT_CHARS};
use std::collections::HashSet;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, XBUTTON1, XBUTTON2,
};

/// Executa eventos de entrada e controla o que está pressionado.
#[derive(Default)]
pub struct InputInjector {
    keys_down: HashSet<u16>,
    hid_down: HashSet<u32>,
    buttons_down: HashSet<MouseButton>,
}

/// Tecla por código de varredura (independe do código virtual; o layout do
/// Host decide o caractere).
fn scan_key(scan: u16, extended: bool, down: bool) -> INPUT {
    let mut flags = KEYEVENTF_SCANCODE;
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    key(0, scan, flags)
}

fn virtual_desktop() -> VirtualDesktop {
    unsafe {
        VirtualDesktop {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

fn send(inputs: &[INPUT]) -> Result<(), InputError> {
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(InputError::Blocked)
    }
}

fn mouse(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn button_flags(b: MouseButton, down: bool) -> (MOUSE_EVENT_FLAGS, u32) {
    match (b, down) {
        (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
        (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (MouseButton::Back, true) => (MOUSEEVENTF_XDOWN, XBUTTON1 as u32),
        (MouseButton::Back, false) => (MOUSEEVENTF_XUP, XBUTTON1 as u32),
        (MouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, XBUTTON2 as u32),
        (MouseButton::Forward, false) => (MOUSEEVENTF_XUP, XBUTTON2 as u32),
    }
}

impl InputInjector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Executa um evento. `monitors` é a lista atual de monitores do Host.
    pub fn inject(&mut self, ev: &InputEvent, monitors: &[MonitorInfo]) -> Result<(), InputError> {
        match ev {
            InputEvent::MouseMove { monitor_id, x, y } => {
                let m = monitors
                    .iter()
                    .find(|m| m.id == *monitor_id)
                    .ok_or(InputError::UnknownMonitor(*monitor_id))?;
                let (px, py) = mapping::monitor_point(m, *x, *y).ok_or(InputError::Invalid("coordenada inválida"))?;
                let (nx, ny) = mapping::to_absolute(&virtual_desktop(), px, py);
                send(&[mouse(
                    nx,
                    ny,
                    0,
                    MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                )])
            }
            InputEvent::MouseButton { button, down } => {
                let (flags, data) = button_flags(*button, *down);
                send(&[mouse(0, 0, data, flags)])?;
                if *down {
                    self.buttons_down.insert(*button);
                } else {
                    self.buttons_down.remove(button);
                }
                Ok(())
            }
            InputEvent::MouseWheel { delta_x, delta_y } => {
                let mut v = Vec::new();
                if *delta_y != 0 {
                    v.push(mouse(0, 0, *delta_y as i32 as u32, MOUSEEVENTF_WHEEL));
                }
                if *delta_x != 0 {
                    v.push(mouse(0, 0, *delta_x as i32 as u32, MOUSEEVENTF_HWHEEL));
                }
                if v.is_empty() {
                    Ok(())
                } else {
                    send(&v)
                }
            }
            InputEvent::Key { vk, down } => {
                if !mapping::is_valid_key(*vk) {
                    return Err(InputError::Invalid("código de tecla inválido"));
                }
                let scan = unsafe { MapVirtualKeyW(*vk as u32, MAPVK_VK_TO_VSC_EX) } as u16;
                let mut flags = KEYBD_EVENT_FLAGS(0);
                if mapping::is_extended_key(*vk) || (scan & 0xFF00) == 0xE000 {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                if !down {
                    flags |= KEYEVENTF_KEYUP;
                }
                send(&[key(*vk, scan & 0xFF, flags)])?;
                if *down {
                    self.keys_down.insert(*vk);
                } else {
                    self.keys_down.remove(vk);
                }
                Ok(())
            }
            InputEvent::Text { text } => {
                if text.chars().count() > MAX_INPUT_TEXT_CHARS {
                    return Err(InputError::Invalid("texto muito longo"));
                }
                let mut v = Vec::with_capacity(text.len() * 4);
                for unit in text.encode_utf16() {
                    // Quebras de linha viram Enter.
                    if unit == '\n' as u16 {
                        v.push(key(0x0D, 0, KEYBD_EVENT_FLAGS(0)));
                        v.push(key(0x0D, 0, KEYEVENTF_KEYUP));
                        continue;
                    }
                    if unit == '\r' as u16 {
                        continue;
                    }
                    v.push(key(0, unit, KEYEVENTF_UNICODE));
                    v.push(key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                }
                if v.is_empty() {
                    Ok(())
                } else {
                    send(&v)
                }
            }
            InputEvent::ReleaseAll => {
                self.release_all();
                Ok(())
            }
            InputEvent::KeyHid { usage, down } => {
                let (scan, extended) =
                    mapping::hid_to_scan(*usage).ok_or(InputError::Invalid("tecla sem equivalente"))?;
                send(&[scan_key(scan, extended, *down)])?;
                if *down {
                    self.hid_down.insert(*usage);
                } else {
                    self.hid_down.remove(usage);
                }
                Ok(())
            }
        }
    }

    /// Solta tudo o que esta sessão deixou pressionado.
    pub fn release_all(&mut self) {
        let keys: Vec<u16> = self.keys_down.drain().collect();
        for vk in keys {
            let _ = self.inject_key_up(vk);
        }
        let hid: Vec<u32> = self.hid_down.drain().collect();
        for usage in hid {
            if let Some((scan, extended)) = mapping::hid_to_scan(usage) {
                let _ = send(&[scan_key(scan, extended, false)]);
            }
        }
        let buttons: Vec<MouseButton> = self.buttons_down.drain().collect();
        for b in buttons {
            let (flags, data) = button_flags(b, false);
            let _ = send(&[mouse(0, 0, data, flags)]);
        }
    }

    fn inject_key_up(&mut self, vk: u16) -> Result<(), InputError> {
        let mut flags = KEYEVENTF_KEYUP;
        if mapping::is_extended_key(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX) } as u16;
        send(&[key(vk, scan & 0xFF, flags)])
    }

    pub fn pressed_count(&self) -> usize {
        self.keys_down.len() + self.hid_down.len() + self.buttons_down.len()
    }
}

impl Drop for InputInjector {
    fn drop(&mut self) {
        self.release_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    /// Move o ponteiro REAL do mouse para o centro de cada monitor e confere a
    /// posição; depois restaura a posição original. Rodar manualmente:
    /// `cargo test -p rd-input -- --ignored`.
    #[test]
    #[ignore]
    fn moves_real_cursor_to_each_monitor() {
        unsafe {
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
                windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            );
        }
        let mut original = POINT::default();
        unsafe { GetCursorPos(&mut original).unwrap() };
        let monitors = vec![
            // Preenchido pelos testes de integração com dados reais; aqui usamos
            // o desktop virtual inteiro como um "monitor".
            {
                let vd = virtual_desktop();
                MonitorInfo {
                    id: 1,
                    name: "virtual".into(),
                    x: vd.x,
                    y: vd.y,
                    width: vd.width as u32,
                    height: vd.height as u32,
                    primary: true,
                    rotation: 0,
                    scale_percent: 100,
                }
            },
        ];
        let mut inj = InputInjector::new();
        for (x, y) in [(0.25f32, 0.5f32), (0.75, 0.5)] {
            inj.inject(&InputEvent::MouseMove { monitor_id: 1, x, y }, &monitors).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            let mut p = POINT::default();
            unsafe { GetCursorPos(&mut p).unwrap() };
            let (ex, ey) = mapping::monitor_point(&monitors[0], x, y).unwrap();
            assert!((p.x - ex).abs() <= 2 && (p.y - ey).abs() <= 2, "esperado {ex},{ey}, obtido {},{}", p.x, p.y);
        }
        unsafe { SetCursorPos(original.x, original.y).unwrap() };
    }

    #[test]
    fn rejects_invalid_events_without_injecting() {
        let mut inj = InputInjector::new();
        assert_eq!(
            inj.inject(&InputEvent::Key { vk: 0x01, down: true }, &[]),
            Err(InputError::Invalid("código de tecla inválido"))
        );
        assert_eq!(
            inj.inject(&InputEvent::MouseMove { monitor_id: 9, x: 0.5, y: 0.5 }, &[]),
            Err(InputError::UnknownMonitor(9))
        );
        let long = "a".repeat(MAX_INPUT_TEXT_CHARS + 1);
        assert!(inj.inject(&InputEvent::Text { text: long }, &[]).is_err());
        assert_eq!(inj.pressed_count(), 0);
    }
}
