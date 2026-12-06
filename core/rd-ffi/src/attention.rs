//! Chama a atenção do usuário para a janela do RemoteDesk (pedido de acesso
//! ou nova sessão). Usa APIs oficiais: restaura a janela e pisca na barra de
//! tarefas; não força nada além do que o Windows permite.

#[cfg(windows)]
pub fn request_attention() {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, FlashWindowEx, IsIconic, SetForegroundWindow, ShowWindow, FLASHWINFO,
        FLASHW_ALL, FLASHW_TIMERNOFG, SW_RESTORE,
    };
    unsafe {
        let Ok(hwnd) = FindWindowW(w!("FLUTTER_RUNNER_WIN32_WINDOW"), w!("RemoteDesk")) else {
            return;
        };
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        let info = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG,
            uCount: 0,
            dwTimeout: 0,
        };
        let _ = FlashWindowEx(&info);
    }
}

#[cfg(not(windows))]
pub fn request_attention() {}
