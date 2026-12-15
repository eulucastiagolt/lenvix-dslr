//! Conversão de cores puro Rust (sem libav no MVP).

use crate::core::transform::{self, Transform};
use std::sync::OnceLock;
use rayon::prelude::*;

const STANDBY_JPEG: &[u8] = include_bytes!("../../assets/standby.jpg");

static BASE_STANDBY_RGB: OnceLock<(u32, u32, Vec<u8>)> = OnceLock::new();

fn get_base_standby() -> &'static (u32, u32, Vec<u8>) {
    BASE_STANDBY_RGB.get_or_init(|| {
        let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(STANDBY_JPEG));
        if decoder.decode_headers().is_ok()
            && let Some(info) = decoder.info()
            && let Ok(rgb) = decoder.decode()
        {
            return (info.width as u32, info.height as u32, rgb);
        }
        // Fallback procedural se falhar: 1920x1080 cinza escuro (#151515)
        let (w, h) = (1920u32, 1080u32);
        let rgb = vec![21u8; (w * h * 3) as usize];
        (w, h, rgb)
    })
}

/// RGB8 (interleaved) → YUYV 4:2:2 packed (BT.601, full→limited) reutilizando buffer.
pub fn rgb_to_yuyv_into(rgb: &[u8], w: u32, h: u32, out: &mut Vec<u8>) {
    debug_assert_eq!(rgb.len(), (w * h * 3) as usize);
    let target_len = (w * h * 2) as usize;
    if out.len() != target_len {
        out.resize(target_len, 0);
    }
    if w == 0 {
        return;
    }
    out.par_chunks_mut(w as usize * 2)
        .with_min_len(32)
        .zip(rgb.par_chunks(w as usize * 3))
        .for_each(|(output, input)| {
            for (pair, out) in input.chunks_exact(6).zip(output.chunks_exact_mut(4)) {
                let (r0, g0, b0) = (pair[0] as i32, pair[1] as i32, pair[2] as i32);
                let (r1, g1, b1) = (pair[3] as i32, pair[4] as i32, pair[5] as i32);
                // Y por pixel
                out[0] = clamp8(((66 * r0 + 129 * g0 + 25 * b0 + 138) >> 8) + 16);
                out[2] = clamp8(((66 * r1 + 129 * g1 + 25 * b1 + 138) >> 8) + 16);
                // Croma: média dos dois pixels do par (4:2:2; linear ⇒ média exata).
                // escala /256 (>>8): aritmética BT.601 padrão
                let (r, g, b) = ((r0 + r1) / 2, (g0 + g1) / 2, (b0 + b1) / 2);
                let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
                let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
                out[1] = clamp8(u);
                out[3] = clamp8(v);
            }
        });
}

/// RGB8 (interleaved) → YUYV 4:2:2 packed (BT.601, full→limited).
/// YUYV: pares de pixels compartilham U/V: [Y0 U Y1 V] = 4 bytes / 2 pixels.
/// Croma é decimado pela média dos dois pixels do par (4:2:2 fiel).
pub fn rgb_to_yuyv(rgb: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut yuyv = Vec::with_capacity((w * h * 2) as usize);
    rgb_to_yuyv_into(rgb, w, h, &mut yuyv);
    yuyv
}

#[inline(always)]
fn clamp8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Espelha RGB horizontalmente (in-place) — para "imagem espelhada" do preview/webcam
pub fn flip_rgb_h(rgb: &mut [u8], w: u32, h: u32) {
    let stride = (w * 3) as usize;
    let half = (w as usize) / 2;
    for y in 0..h as usize {
        let row = &mut rgb[y * stride..(y + 1) * stride];
        for x in 0..half {
            let a = x * 3;
            let b = (w as usize - 1 - x) * 3;
            row.swap(a, b);
            row.swap(a + 1, b + 1);
            row.swap(a + 2, b + 2);
        }
    }
}

/// Frame "standby" (webcam sem câmera conectada): tela fixa estilo Canon EOS Webcam Utility,
/// proporcional e escalada para as dimensões solicitadas (w, h).
pub fn pattern_rgb(w: u32, h: u32) -> Vec<u8> {
    let (bw, bh, base_rgb) = get_base_standby();
    let (target_w, target_h) = (w & !1, h & !1);
    if (*bw, *bh) == (target_w, target_h) {
        return base_rgb.clone();
    }
    let t = Transform {
        zoom: 1.0,
        pan_x: 0,
        pan_y: 0,
        out: Some((target_w, target_h)),
    };
    let (_, _, scaled) = transform::apply(base_rgb, *bw, *bh, &t);
    scaled
}

/// RGB8 → RGBA8 (para textura GTK; opaque alpha 255)
pub fn rgb_to_rgba(rgb: &[u8], out: &mut Vec<u8>) {
    let out_len = (rgb.len() / 3) * 4;
    out.resize(out_len, 255);
    let chunks_in = rgb.as_chunks::<3>().0;
    let chunks_out = out.as_chunks_mut::<4>().0;
    for (src, dst) in chunks_in.iter().zip(chunks_out.iter_mut()) {
        dst[0] = src[0];
        dst[1] = src[1];
        dst[2] = src[2];
        dst[3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_color_conversion_preserves_rows() {
        let rgb = [0, 0, 0, 255, 255, 255, 255, 0, 0, 255, 0, 0].repeat(65);
        let expected = [16, 128, 235, 128, 82, 90, 82, 240].repeat(65);
        assert_eq!(rgb_to_yuyv(&rgb, 2, 130), expected);
    }

    #[test]
    fn test_standby_pattern_dimensions() {
        for (w, h) in [(1920, 1080), (1280, 720), (1056, 704), (960, 540)] {
            let rgb = pattern_rgb(w, h);
            assert_eq!(rgb.len(), (w * h * 3) as usize);

            let yuyv = rgb_to_yuyv(&rgb, w, h);
            assert_eq!(yuyv.len(), (w * h * 2) as usize);

            let mut rgba = Vec::new();
            rgb_to_rgba(&rgb, &mut rgba);
            assert_eq!(rgba.len(), (w * h * 4) as usize);
        }
    }
}
