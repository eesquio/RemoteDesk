use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

/// Ativa DPI "por monitor v2" no processo, para que coordenadas e resoluções
/// sejam em pixels físicos. Ignora o erro se já estiver definido (por exemplo,
/// pelo manifesto do aplicativo).
pub fn ensure_dpi_awareness() {
    // SAFETY: chamada simples de configuração do processo.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}
