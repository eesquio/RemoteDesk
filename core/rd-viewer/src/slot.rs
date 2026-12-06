use std::sync::{Mutex, MutexGuard};

type Notify = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct State {
    front: Vec<u8>,
    front_size: (u32, u32),
    back: Vec<u8>,
    back_size: (u32, u32),
    /// A interface está lendo `front` (o ponteiro não pode mudar).
    locked: bool,
    /// Há um quadro mais novo em `back` aguardando a liberação.
    pending: bool,
    has_frame: bool,
    generation: u64,
}

/// Buffer duplo de quadros RGBA (4 bytes por pixel, sem preenchimento).
#[derive(Default)]
pub struct FrameSlot {
    state: Mutex<State>,
    notify: Mutex<Option<Notify>>,
}

/// Quadro emprestado à interface. Válido até [`FrameSlot::release`].
#[derive(Debug, Clone, Copy)]
pub struct BorrowedFrame {
    pub data: *const u8,
    pub width: u32,
    pub height: u32,
}

impl FrameSlot {
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Função chamada a cada quadro novo (ex.: avisar a textura do Flutter).
    pub fn set_notify(&self, f: Option<Notify>) {
        *self.notify.lock().unwrap_or_else(|e| e.into_inner()) = f;
    }

    /// Publica um quadro. `scratch` é trocado com um buffer interno (sem
    /// cópia); o chamador reutiliza o que receber de volta.
    pub fn publish(&self, scratch: &mut Vec<u8>, width: u32, height: u32) {
        assert!(scratch.len() >= (width * height * 4) as usize, "quadro menor que o tamanho informado");
        {
            let mut s = self.state();
            if s.locked {
                std::mem::swap(&mut s.back, scratch);
                s.back_size = (width, height);
                s.pending = true;
            } else {
                std::mem::swap(&mut s.front, scratch);
                s.front_size = (width, height);
            }
            s.has_frame = true;
            s.generation += 1;
        }
        if let Some(n) = self.notify.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            n();
        }
    }

    /// Empresta o quadro atual. Retorna `None` se ainda não houver quadro ou
    /// se ele já estiver emprestado.
    pub fn acquire(&self) -> Option<BorrowedFrame> {
        let mut s = self.state();
        if !s.has_frame || s.locked {
            return None;
        }
        s.locked = true;
        Some(BorrowedFrame {
            data: s.front.as_ptr(),
            width: s.front_size.0,
            height: s.front_size.1,
        })
    }

    /// Devolve o quadro emprestado; promove um quadro pendente, se houver.
    pub fn release(&self) {
        let promoted = {
            let mut s = self.state();
            s.locked = false;
            if s.pending {
                let st = &mut *s;
                std::mem::swap(&mut st.front, &mut st.back);
                st.front_size = st.back_size;
                st.pending = false;
                true
            } else {
                false
            }
        };
        if promoted {
            if let Some(n) = self.notify.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                n();
            }
        }
    }

    pub fn generation(&self) -> u64 {
        self.state().generation
    }

    /// Cópia do quadro atual (testes e diagnóstico).
    pub fn snapshot(&self) -> Option<(Vec<u8>, u32, u32)> {
        let s = self.state();
        if !s.has_frame {
            return None;
        }
        let (w, h) = s.front_size;
        Some((s.front[..(w * h * 4) as usize].to_vec(), w, h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn frame(v: u8, w: u32, h: u32) -> Vec<u8> {
        vec![v; (w * h * 4) as usize]
    }

    #[test]
    fn empty_slot_has_nothing_to_acquire() {
        let s = FrameSlot::new();
        assert!(s.acquire().is_none());
        assert!(s.snapshot().is_none());
    }

    #[test]
    fn borrowed_frame_is_stable_until_release() {
        let s = FrameSlot::new();
        let notified = Arc::new(AtomicUsize::new(0));
        let n = notified.clone();
        s.set_notify(Some(Box::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
        })));

        let mut f = frame(1, 2, 2);
        s.publish(&mut f, 2, 2);
        let b = s.acquire().unwrap();
        assert_eq!((b.width, b.height), (2, 2));
        let first = unsafe { std::slice::from_raw_parts(b.data, 16) }.to_vec();

        // Quadro novo durante a leitura: fica pendente, o emprestado não muda.
        let mut g = frame(2, 4, 4);
        s.publish(&mut g, 4, 4);
        assert!(s.acquire().is_none(), "não pode emprestar duas vezes");
        assert_eq!(unsafe { std::slice::from_raw_parts(b.data, 16) }, &first[..]);

        s.release();
        let (data, w, h) = s.snapshot().unwrap();
        assert_eq!((w, h), (4, 4));
        assert!(data.iter().all(|&v| v == 2));
        assert_eq!(notified.load(Ordering::SeqCst), 3, "2 publicações + 1 promoção");
        assert_eq!(s.generation(), 2);
    }

    #[test]
    fn publish_reuses_buffers() {
        let s = FrameSlot::new();
        let mut a = frame(1, 8, 8);
        let ptr_a = a.as_ptr();
        s.publish(&mut a, 8, 8);
        let mut b = frame(2, 8, 8);
        s.publish(&mut b, 8, 8);
        // `b` agora contém o buffer antigo (de `a`), pronto para reuso.
        assert_eq!(b.as_ptr(), ptr_a);
    }
}
