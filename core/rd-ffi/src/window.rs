//! Tela cheia da janela do aplicativo (Windows), sem plugins extras.

#[cfg(windows)]
mod imp {
    use std::sync::Mutex;
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowLongPtrW, GetWindowPlacement, SetWindowLongPtrW, SetWindowPlacement,
        SetWindowPos, GWL_STYLE, HWND_TOP, SWP_FRAMECHANGED, SWP_NOOWNERZORDER, WINDOWPLACEMENT,
        WS_OVERLAPPEDWINDOW,
    };

    struct Saved {
        style: isize,
        placement: WINDOWPLACEMENT,
    }
    // SAFETY: dados simples copiados; usados só para restaurar a janela.
    unsafe impl Send for Saved {}

    static SAVED: Mutex<Option<Saved>> = Mutex::new(None);

    fn window() -> Option<HWND> {
        unsafe { FindWindowW(w!("FLUTTER_RUNNER_WIN32_WINDOW"), w!("RemoteDesk")).ok() }
    }

    pub fn set_fullscreen(enable: bool) {
        let Some(hwnd) = window() else { return };
        let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            if enable && saved.is_none() {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let mut placement = WINDOWPLACEMENT {
                    length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                let _ = GetWindowPlacement(hwnd, &mut placement);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                    return;
                }
                let r: RECT = mi.rcMonitor;
                SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW.0 as isize));
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
                );
                *saved = Some(Saved { style, placement });
            } else if !enable {
                if let Some(s) = saved.take() {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, s.style);
                    let _ = SetWindowPlacement(hwnd, &s.placement);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOOWNERZORDER
                            | SWP_FRAMECHANGED
                            | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                            | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                            | windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
                    );
                }
            }
        }
    }
}

#[cfg(windows)]
pub use imp::set_fullscreen;

#[cfg(not(windows))]
pub fn set_fullscreen(_enable: bool) {}
