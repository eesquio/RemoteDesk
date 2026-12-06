//! Conversão de cor BGRA → NV12 (BT.709, faixa limitada 16–235).
//!
//! NV12: plano Y (largura × altura) seguido de plano UV intercalado
//! (largura × altura/2), com crominância subamostrada 2×2.

/// Tamanho em bytes de um quadro NV12. `width` e `height` devem ser pares.
pub fn nv12_size(width: u32, height: u32) -> usize {
    let (w, h) = (width as usize, height as usize);
    w * h + w * h / 2
}

/// Dimensão par (codificadores H.264 exigem dimensões pares).
pub fn even(v: u32) -> u32 {
    v & !1
}

#[inline]
fn y_of(r: i32, g: i32, b: i32) -> u8 {
    (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16).clamp(16, 235) as u8
}

/// Converte uma área `width`×`height` (pares) de `src` (BGRA com `stride`
/// bytes por linha) para NV12 em `dst` (tamanho [`nv12_size`]).
pub fn bgra_to_nv12(src: &[u8], stride: usize, width: u32, height: u32, dst: &mut [u8]) {
    let (w, h) = (width as usize, height as usize);
    assert!(w % 2 == 0 && h % 2 == 0, "dimensões devem ser pares");
    assert!(stride >= w * 4 && src.len() >= stride * (h - 1) + w * 4);
    assert!(dst.len() >= nv12_size(width, height));
    let (y_plane, uv_plane) = dst.split_at_mut(w * h);

    for row in (0..h).step_by(2) {
        let s0 = &src[row * stride..row * stride + w * 4];
        let s1 = &src[(row + 1) * stride..(row + 1) * stride + w * 4];
        let (y0, y1) = y_plane[row * w..(row + 2) * w].split_at_mut(w);
        let uv = &mut uv_plane[(row / 2) * w..(row / 2) * w + w];

        for x in (0..w).step_by(2) {
            let mut sr = 0i32;
            let mut sg = 0i32;
            let mut sb = 0i32;
            for (src_row, y_row) in [(s0, &mut *y0), (s1, &mut *y1)] {
                for dx in 0..2 {
                    let p = (x + dx) * 4;
                    let (b, g, r) = (src_row[p] as i32, src_row[p + 1] as i32, src_row[p + 2] as i32);
                    y_row[x + dx] = y_of(r, g, b);
                    sr += r;
                    sg += g;
                    sb += b;
                }
            }
            let (r, g, b) = (sr >> 2, sg >> 2, sb >> 2);
            let u = ((-26 * r - 87 * g + 113 * b + 128) >> 8) + 128;
            let v = ((112 * r - 102 * g - 10 * b + 128) >> 8) + 128;
            uv[x] = u.clamp(16, 240) as u8;
            uv[x + 1] = v.clamp(16, 240) as u8;
        }
    }
}

/// NV12 → RGBA (ordem de bytes usada pelas texturas do Flutter).
pub fn nv12_to_rgba(src: &[u8], width: u32, height: u32, dst: &mut [u8]) {
    nv12_to_rgb32(src, width, height, dst, true)
}

/// Conversão inversa NV12 → BGRA (BT.709, faixa limitada). Usada nos testes.
pub fn nv12_to_bgra(src: &[u8], width: u32, height: u32, dst: &mut [u8]) {
    nv12_to_rgb32(src, width, height, dst, false)
}

fn nv12_to_rgb32(src: &[u8], width: u32, height: u32, dst: &mut [u8], rgba: bool) {
    let (w, h) = (width as usize, height as usize);
    assert!(src.len() >= nv12_size(width, height) && dst.len() >= w * h * 4);
    let (y_plane, uv_plane) = src.split_at(w * h);
    let (ri, bi) = if rgba { (0, 2) } else { (2, 0) };
    for row in 0..h {
        let yr = &y_plane[row * w..row * w + w];
        let uvr = &uv_plane[(row / 2) * w..(row / 2) * w + w];
        let out = &mut dst[row * w * 4..row * w * 4 + w * 4];
        for x in (0..w).step_by(2) {
            let u = uvr[x] as i32 - 128;
            let v = uvr[x + 1] as i32 - 128;
            // Coeficientes BT.709 inversos (×256), calculados uma vez por par.
            let rv = 459 * v + 128;
            let gu = -55 * u - 136 * v + 128;
            let bu = 541 * u + 128;
            for dx in 0..2 {
                let c = 298 * (yr[x + dx] as i32 - 16);
                let o = (x + dx) * 4;
                out[o + ri] = ((c + rv) >> 8).clamp(0, 255) as u8;
                out[o + 1] = ((c + gu) >> 8).clamp(0, 255) as u8;
                out[o + bi] = ((c + bu) >> 8).clamp(0, 255) as u8;
                out[o + 3] = 255;
            }
        }
    }
}

#[allow(dead_code)]
fn nv12_to_bgra_reference(src: &[u8], width: u32, height: u32, dst: &mut [u8]) {
    let (w, h) = (width as usize, height as usize);
    assert!(src.len() >= nv12_size(width, height) && dst.len() >= w * h * 4);
    let (y_plane, uv_plane) = src.split_at(w * h);
    for row in 0..h {
        for x in 0..w {
            let y = y_plane[row * w + x] as i32 - 16;
            let uvi = (row / 2) * w + (x & !1);
            let u = uv_plane[uvi] as i32 - 128;
            let v = uv_plane[uvi + 1] as i32 - 128;
            // Coeficientes BT.709 inversos (×256).
            let c = 298 * y;
            let r = (c + 459 * v + 128) >> 8;
            let g = (c - 55 * u - 136 * v + 128) >> 8;
            let b = (c + 541 * u + 128) >> 8;
            let o = (row * w + x) * 4;
            dst[o] = b.clamp(0, 255) as u8;
            dst[o + 1] = g.clamp(0, 255) as u8;
            dst[o + 2] = r.clamp(0, 255) as u8;
            dst[o + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, bgra: [u8; 4]) -> Vec<u8> {
        bgra.iter().copied().cycle().take((w * h * 4) as usize).collect()
    }

    #[test]
    fn black_and_white_map_to_limited_range() {
        let mut out = vec![0u8; nv12_size(4, 2)];
        bgra_to_nv12(&solid(4, 2, [0, 0, 0, 255]), 16, 4, 2, &mut out);
        assert!(out[..8].iter().all(|&y| y == 16));
        assert!(out[8..].iter().all(|&c| c == 128));
        bgra_to_nv12(&solid(4, 2, [255, 255, 255, 255]), 16, 4, 2, &mut out);
        assert!(out[..8].iter().all(|&y| y == 235));
        assert!(out[8..].iter().all(|&c| (127..=129).contains(&c)));
    }

    #[test]
    fn roundtrip_preserves_colors_approximately() {
        let colors = [
            [0u8, 0, 255, 255],   // vermelho
            [0, 255, 0, 255],     // verde
            [255, 0, 0, 255],     // azul
            [60, 120, 200, 255],  // laranja
            [128, 128, 128, 255], // cinza
        ];
        for c in colors {
            let src = solid(8, 8, c);
            let mut nv12 = vec![0u8; nv12_size(8, 8)];
            bgra_to_nv12(&src, 32, 8, 8, &mut nv12);
            let mut back = vec![0u8; 8 * 8 * 4];
            nv12_to_bgra(&nv12, 8, 8, &mut back);
            for i in 0..3 {
                let d = (back[i] as i32 - c[i] as i32).abs();
                assert!(d <= 6, "cor {c:?}: canal {i} difere {d}");
            }
        }
    }

    #[test]
    fn fast_inverse_matches_reference_and_rgba_swaps() {
        let mut src = vec![0u8; 16 * 8 * 4];
        for (i, b) in src.iter_mut().enumerate() {
            *b = (i * 37 % 251) as u8;
        }
        let mut nv12 = vec![0u8; nv12_size(16, 8)];
        bgra_to_nv12(&src, 64, 16, 8, &mut nv12);
        let mut a = vec![0u8; 16 * 8 * 4];
        let mut b = vec![0u8; 16 * 8 * 4];
        let mut c = vec![0u8; 16 * 8 * 4];
        nv12_to_bgra(&nv12, 16, 8, &mut a);
        nv12_to_bgra_reference(&nv12, 16, 8, &mut b);
        nv12_to_rgba(&nv12, 16, 8, &mut c);
        assert_eq!(a, b);
        for p in 0..16 * 8 {
            assert_eq!(a[p * 4], c[p * 4 + 2]);
            assert_eq!(a[p * 4 + 2], c[p * 4]);
        }
    }

    #[test]
    fn respects_stride_padding() {
        // stride maior que largura*4 (como na GPU).
        let (w, h, stride) = (4u32, 2u32, 32usize);
        let mut src = vec![0u8; stride * h as usize];
        for row in 0..h as usize {
            for x in 0..w as usize {
                let o = row * stride + x * 4;
                src[o..o + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let mut out = vec![0u8; nv12_size(w, h)];
        bgra_to_nv12(&src, stride, w, h, &mut out);
        assert!(out[..8].iter().all(|&y| y == 235));
    }

    #[test]
    fn even_rounds_down() {
        assert_eq!(even(1921), 1920);
        assert_eq!(even(1080), 1080);
    }
}
