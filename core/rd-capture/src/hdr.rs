//! Conversão de área de trabalho HDR (scRGB em ponto flutuante de 16 bits)
//! para BGRA 8 bits (SDR).
//!
//! Com o HDR ligado, o Windows compõe a tela em scRGB linear, onde 1,0 = 80
//! nits, e o "branco" das janelas comuns vale `branco SDR / 80` (ex.: 6,0 com
//! o brilho SDR em 480 nits). Sem essa divisão a imagem sai estourada.
//! Conteúdo HDR acima do branco SDR é limitado ao branco.

/// Tabela de conversão: valor f16 (bits) → byte sRGB.
pub struct ToneMap {
    lut: Box<[u8; 65536]>,
}

fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let frac = (h & 0x3ff) as f32;
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 if frac == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        _ => sign * (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

fn linear_to_srgb(v: f32) -> u8 {
    // NaN e negativos (cores fora da gama sRGB) viram preto.
    let v = if v > 0.0 { v.min(1.0) } else { 0.0 };
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

impl ToneMap {
    /// `sdr_white`: valor scRGB do branco SDR (1,0 = 80 nits).
    pub fn new(sdr_white: f32) -> Self {
        let white = if sdr_white.is_finite() && sdr_white >= 1.0 {
            sdr_white
        } else {
            1.0
        };
        let mut lut = vec![0u8; 65536];
        for (bits, out) in lut.iter_mut().enumerate() {
            *out = linear_to_srgb(half_to_f32(bits as u16) / white);
        }
        Self {
            lut: lut.into_boxed_slice().try_into().expect("tabela de 65536"),
        }
    }

    /// Converte `src` (RGBA f16, `stride` bytes por linha) para BGRA sem
    /// preenchimento em `dst` (`width * height * 4` bytes).
    pub fn convert(&self, src: &[u8], stride: usize, width: u32, height: u32, dst: &mut [u8]) {
        let (w, h) = (width as usize, height as usize);
        for row in 0..h {
            let s = &src[row * stride..row * stride + w * 8];
            let d = &mut dst[row * w * 4..(row + 1) * w * 4];
            for (p, o) in s.as_chunks::<8>().0.iter().zip(d.as_chunks_mut::<4>().0) {
                let ch = |i: usize| self.lut[u16::from_le_bytes([p[i], p[i + 1]]) as usize];
                o[0] = ch(4); // B
                o[1] = ch(2); // G
                o[2] = ch(0); // R
                o[3] = 255;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: u16 = 0x3c00; // 1,0 em f16
    const SIX: u16 = 0x4600; // 6,0 em f16

    fn pixel(r: u16, g: u16, b: u16) -> [u8; 8] {
        let mut p = [0u8; 8];
        for (i, v) in [r, g, b, ONE].into_iter().enumerate() {
            p[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }
        p
    }

    fn map(white: f32, p: [u8; 8]) -> [u8; 4] {
        let mut out = [0u8; 4];
        ToneMap::new(white).convert(&p, 8, 1, 1, &mut out);
        out
    }

    #[test]
    fn half_decoding() {
        assert_eq!(half_to_f32(0), 0.0);
        assert_eq!(half_to_f32(ONE), 1.0);
        assert_eq!(half_to_f32(SIX), 6.0);
        assert_eq!(half_to_f32(0xbc00), -1.0);
    }

    #[test]
    fn sdr_white_maps_to_255_and_order_is_bgra() {
        assert_eq!(map(6.0, pixel(SIX, SIX, SIX)), [255, 255, 255, 255]);
        assert_eq!(map(6.0, pixel(SIX, 0, 0)), [0, 0, 255, 255]);
        // Sem considerar o branco SDR, um cinza viraria branco (o defeito).
        assert_eq!(map(1.0, pixel(ONE, ONE, ONE))[0], 255);
        // Com branco = 6, o valor 1,0 é um cinza (1/6 linear ≈ 112 em sRGB).
        assert!((map(6.0, pixel(ONE, ONE, ONE))[0] as i32 - 112).abs() <= 1);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        assert_eq!(map(1.0, pixel(0xbc00, SIX, 0x7e00)), [0, 255, 0, 255]);
    }
}
