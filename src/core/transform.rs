//! Transformação de frame do pipeline RGB (puro Rust, nearest-neighbor).
//!
//! Após decode e espelho:
//!   crop (aspecto = saída; tamanho controlado pelo zoom; posição = pan ±100%)
//!   → escala para o tamanho de saída escolhido (ex.: 1280×720 p/ OBS 16:9).
//! dimensões sempre pares (YUYV 4:2:2 precisa de pares de pixels).

use rayon::prelude::*;

#[derive(Debug, Clone, Copy)]
pub struct Transform {
    /// 1.0 = sem zoom; 2.0 = metade da área
    pub zoom: f32,
    /// pan X: -100 ..= 100 (0 = centrado; ±100 = borda)
    pub pan_x: i16,
    /// pan Y: -100 ..= 100
    pub pan_y: i16,
    /// tamanho de saída (None = nativo do crop)
    pub out: Option<(u32, u32)>,
}

impl Default for Transform {
    fn default() -> Self {
        Self { zoom: 1.0, pan_x: 0, pan_y: 0, out: None }
    }
}

impl Transform {
    pub fn native(&self) -> bool {
        self.zoom <= 1.0 && self.out.is_none() && self.pan_x == 0 && self.pan_y == 0
    }
}

/// crop+escala. Retorna (w, h, rgb novo). A fonte NÃO é modificada.
#[allow(clippy::too_many_lines)]
fn crop(sw: u32, sh: u32, t: &Transform) -> (usize, usize, u32, u32) {
    let (ow, oh) = t.out.unwrap_or((sw, sh));
    // saída definida? recorta-cobre (crop-fill) no aspecto da SAÍDA, sem
    // distorção: maior retângulo do aspecto alvo dentro do frame, depois
    // escala para (ow, oh). out=None mantém aspecto nativo (zoom/pan só recortam).
    let aspect = ow as f32 / oh as f32;

    // maior retângulo inteiro do aspecto desejado dentro do frame
    let (full_w, full_h) = if sw as f32 / sh as f32 > aspect {
        // fonte mais larga que o alvo: altura cheia, largura cortada
        ((sh as f32 * aspect) as u32, sh)
    } else {
        (sw, (sw as f32 / aspect) as u32)
    };
    let zoom = t.zoom.max(1.0);
    let cw0 = ((full_w as f32 / zoom) as u32 & !1).clamp(2, sw & !1);
    let ch0 = ((full_h as f32 / zoom) as u32 & !1).clamp(2, sh & !1);

    // pan: 0 = centro; ±100 = encostar na borda (livre/2 no máximo)
    let free = |avail: u32, need: u32| -> i32 {
        let f = avail as i32 - need as i32;
        f.max(0)
    };
    let map_pan = |pan: i16, free: i32| -> i32 {
        if free == 0 {
            0
        } else {
            (f64::from(pan) / 100.0 * (free as f64 / 2.0)).round() as i32
        }
    };
    let crop_x = (free(sw, cw0) / 2 + map_pan(t.pan_x, free(sw, cw0)))
        .clamp(0, (sw - cw0) as i32)
        & !1; // par: alinhamento de par de pixels do YUYV
    let crop_y = (free(sh, ch0) / 2 + map_pan(t.pan_y, free(sh, ch0)))
        .clamp(0, (sh - ch0) as i32)
        & !1;

    (crop_x as usize, crop_y as usize, cw0, ch0)
}

pub(super) fn preview_crop(src: &[u8], sw: u32, sh: u32, t: &Transform) -> Option<(u32, u32, Vec<u8>)> {
    let (ow, oh) = t.out?;
    let (x, y, w, h) = crop(sw, sh, t);
    if w >= ow || h >= oh || w * oh != h * ow {
        return None;
    }
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for row in src.chunks_exact(sw as usize * 3).skip(y).take(h as usize) {
        rgb.extend_from_slice(&row[x * 3..(x + w as usize) * 3]);
    }
    Some((w, h, rgb))
}

pub fn apply(src: &[u8], sw: u32, sh: u32, t: &Transform) -> (u32, u32, Vec<u8>) {
    if t.native() {
        return (sw, sh, src.to_vec());
    }
    let (ow, oh) = t.out.unwrap_or((sw, sh));
    let (crop_x, crop_y, cw0, ch0) = crop(sw, sh, t);
    let (dw, dh) = (ow & !1, oh & !1);

    let mut dst = vec![0u8; (dw * dh * 3) as usize];
    let sx_step = ((cw0 as u64) << 16) / dw as u64;
    let sy_step = ((ch0 as u64) << 16) / dh as u64;
    let offsets: Vec<_> = (0..dw as u64).map(|x| ((x * sx_step) >> 16) as usize * 3).collect();
    dst.par_chunks_exact_mut(dw as usize * 3)
        .enumerate()
        .with_min_len(32)
        .for_each(|(dy, output)| {
            let sy = crop_y + ((dy as u64 * sy_step) >> 16) as usize;
            let start = (sy * sw as usize + crop_x) * 3;
            let row = &src[start..start + cw0 as usize * 3];
            for (pixel, &offset) in output.chunks_exact_mut(3).zip(&offsets) {
                pixel.copy_from_slice(&row[offset..offset + 3]);
            }
        });
    (dw, dh, dst)
}

pub(super) fn fit_into(
    src: &[u8],
    (sw, sh): (u32, u32),
    (dw, dh): (u32, u32),
    dst: &mut Vec<u8>,
) {
    let (sw, sh, dw, dh) = (sw as usize, sh as usize, dw as usize, dh as usize);
    dst.resize(dw * dh * 3, 0);
    dst.fill(0);
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return;
    }
    let (width, height) = if sw * dh > dw * sh {
        (dw, (dw * sh / sw).max(1))
    } else {
        ((dh * sw / sh).max(1), dh)
    };
    let left = (dw - width) / 2;
    let top = (dh - height) / 2;
    let step = ((sw as u64) << 32) / width as u64;
    for y in 0..height {
        let start = ((top + y) * dw + left) * 3;
        let row = y * sh / height * sw * 3;
        for (x, pixel) in dst[start..start + width * 3].chunks_exact_mut(3).enumerate() {
            let offset = row + ((x as u64 * step) >> 32) as usize * 3;
            pixel.copy_from_slice(&src[offset..offset + 3]);
        }
    }
}

#[test]
fn preview_uses_camera_pixels_for_full_hd() {
    let mut src = vec![0; 1056 * 704 * 3];
    src[54 * 1056 * 3] = 99;
    let transform = Transform { out: Some((1920, 1080)), ..Transform::default() };
    let (w, h, rgb) = preview_crop(&src, 1056, 704, &transform).unwrap();
    assert_eq!((w, h, rgb.len(), rgb[0]), (1056, 594, 1056 * 594 * 3, 99));
    assert!(preview_crop(&src, 1056, 704, &Transform::default()).is_none());
}

#[test]
fn scaling_preserves_pixel_order() {
    let src = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
    let transform = Transform { out: Some((4, 4)), ..Transform::default() };
    let (_, _, dst) = apply(&src, 2, 2, &transform);
    let top = [1, 2, 3, 1, 2, 3, 4, 5, 6, 4, 5, 6].repeat(2);
    let bottom = [7, 8, 9, 7, 8, 9, 10, 11, 12, 10, 11, 12].repeat(2);
    assert_eq!(dst, [top, bottom].concat());
}

#[test]
fn native_webcam_preserves_frame_and_clears_padding() {
    let mut dst = vec![255; 8 * 4 * 3];
    fit_into(&[42; 6 * 4 * 3], (6, 4), (8, 4), &mut dst);
    for row in dst.chunks_exact(24) {
        assert_eq!(&row[..3], &[0; 3]);
        assert_eq!(&row[3..21], &[42; 18]);
        assert_eq!(&row[21..], &[0; 3]);
    }
    fit_into(&[99; 4 * 3], (4, 1), (8, 4), &mut dst);
    assert_eq!(&dst[..24], &[0; 24]);
    assert_eq!(&dst[24..72], &[99; 48]);
    assert_eq!(&dst[72..], &[0; 24]);
}
