//! Funções C usadas pela textura do Flutter no Windows
//! (`apps/remotedesk/windows/runner/viewer_texture.cpp`).
//!
//! Ciclo: o Rust chama o callback registrado quando há quadro novo → o C++
//! marca a textura como alterada → o Flutter chama `rd_viewer_acquire_frame`
//! (empresta o quadro RGBA) → copia para a GPU → `rd_viewer_release_frame`.
//! O empréstimo mantém o buffer vivo mesmo que a sessão termine no meio.

use crate::api::client::viewer;
use rd_viewer::FrameSlot;
use std::ffi::c_void;
use std::sync::Arc;

#[repr(C)]
pub struct RdFrame {
    pub data: *const u8,
    pub width: u32,
    pub height: u32,
    /// Devolver em `rd_viewer_release_frame`.
    pub handle: *const c_void,
}

/// Empresta o quadro atual do visualizador. Retorna `false` se não houver.
///
/// # Safety
/// `out` deve apontar para um `RdFrame` válido.
#[no_mangle]
pub unsafe extern "C" fn rd_viewer_acquire_frame(viewer_id: u64, out: *mut RdFrame) -> bool {
    if out.is_null() {
        return false;
    }
    let Some(v) = viewer(viewer_id) else { return false };
    let slot = v.slot.clone();
    let Some(b) = slot.acquire() else { return false };
    (*out).data = b.data;
    (*out).width = b.width;
    (*out).height = b.height;
    (*out).handle = Arc::into_raw(slot) as *const c_void;
    true
}

/// Devolve um quadro emprestado.
///
/// # Safety
/// `handle` deve ter vindo de `rd_viewer_acquire_frame` e ser devolvido uma vez.
#[no_mangle]
pub unsafe extern "C" fn rd_viewer_release_frame(handle: *const c_void) {
    if handle.is_null() {
        return;
    }
    let slot: Arc<FrameSlot> = Arc::from_raw(handle as *const FrameSlot);
    slot.release();
}

struct Callback {
    f: extern "C" fn(*mut c_void),
    ctx: *mut c_void,
}
// SAFETY: o C++ garante que `ctx` é válido e a função é segura entre threads
// (MarkTextureFrameAvailable do Flutter pode ser chamado de qualquer thread).
unsafe impl Send for Callback {}
unsafe impl Sync for Callback {}

impl Callback {
    // Método (e não acesso a campos) para a closure capturar a struct inteira.
    fn call(&self) {
        (self.f)(self.ctx)
    }
}

/// Registra (ou remove, com `f = NULL`) o aviso de quadro novo.
///
/// # Safety
/// `ctx` deve permanecer válido até ser removido com `f = NULL`.
#[no_mangle]
pub unsafe extern "C" fn rd_viewer_set_frame_callback(
    viewer_id: u64,
    f: Option<extern "C" fn(*mut c_void)>,
    ctx: *mut c_void,
) -> bool {
    let Some(v) = viewer(viewer_id) else { return false };
    match f {
        Some(f) => {
            let cb = Callback { f, ctx };
            v.slot.set_notify(Some(Box::new(move || cb.call())));
        }
        None => v.slot.set_notify(None),
    }
    true
}
