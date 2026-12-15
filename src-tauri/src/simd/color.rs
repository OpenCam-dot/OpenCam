//! 색상 표와 밝기 변환. 그림의 알파와 마지막 픽셀 뒤의 바이트는 바꾸지 않는다.
use super::prefix;

/// 글자 모양에 따라 원본 투명도 위에 검정 또는 글자색을 쓴다.
pub fn glyph_row(px: &mut [u8], mask: &[u8], ink: [u8; 3]) {
    assert_eq!(mask.len().checked_mul(4), Some(px.len()));
    let n = prefix::<4>(mask.len());
    avx2!({
        if n > 0 {
            let [r, g, b] = ink;
            // 마스크 한 칸마다 픽셀 네 바이트를 읽고 쓴다.
            unsafe { super::x64::oc_glyph(px.as_mut_ptr(), mask.as_ptr(), n, u32::from_le_bytes([r, g, b, 0])) };
        }
    });
    for (p, &m) in px[n * 4..].as_chunks_mut::<4>().0.iter_mut().zip(&mask[n..]) {
        p[..3].copy_from_slice(if m >= 128 { &ink } else { &[0; 3] });
    }
}

pub fn fill(px: &mut [u8], color: [u8; 4]) {
    let n = prefix::<32>(px.len());
    avx2!({
        if n > 0 {
            // 앞의 n바이트만 32바이트씩 쓴다.
            unsafe { super::x64::oc_fill(px.as_mut_ptr(), n, u32::from_le_bytes(color)) };
        }
    });
    for p in px[n..].chunks_exact_mut(4) {
        p.copy_from_slice(&color);
    }
}

pub fn invert(px: &mut [u8]) {
    let n = prefix::<32>(px.len());
    avx2!({
        if n > 0 {
            // n바이트가 모두 이 슬라이스에 들어온다.
            unsafe { super::x64::oc_invert(px.as_mut_ptr(), n) };
        }
    });
    for p in px[n..].chunks_exact_mut(4) {
        for c in &mut p[..3] {
            *c = !*c;
        }
    }
}

/// 큰 그림에서는 색상 표에서 읽은 값을 바로 합칠 수 있도록 각 채널 위치에 미리 맞춘다.
pub fn table(px: &mut [u8], lut: &[[u8; 256]; 3]) {
    let n = if px.len() >= 4096 { prefix::<32>(px.len()) } else { 0 };
    avx2!({
        if n > 0 {
            let values: [[u32; 256]; 3] = std::array::from_fn(|c| lut[c].map(|v| u32::from(v) << (8 * c)));
            // 한 채널은 8비트이므로 최대 인덱스는 255다. 표 세 개는 빈틈 없이 이어진다.
            unsafe { super::x64::oc_color_table(px.as_mut_ptr(), n, values.as_ptr().cast()) };
        }
    });
    for p in px[n..].chunks_exact_mut(4) {
        for c in 0..3 {
            p[c] = lut[c][p[c] as usize];
        }
    }
}

#[inline]
pub fn luma(p: &[u8]) -> f32 {
    0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32
}

pub fn luminance(px: &[u8]) -> Vec<f32> {
    let n = prefix::<32>(px.len());
    let mut out = vec![0.; px.len() / 4];
    avx2!({
        if n > 0 {
            // 입력 4바이트마다 f32 한 칸을 쓴다.
            unsafe { super::x64::oc_luma(px.as_ptr(), n, out.as_mut_ptr()) };
        }
    });
    for (p, y) in px[n..].chunks_exact(4).zip(&mut out[n / 4..]) {
        *y = luma(p);
    }
    out
}

/// 판화는 밝기가 기준을 넘을 때만 흰색이다. 기준이 없으면 흑백 사진으로 만든다.
pub fn grayscale(px: &mut [u8], threshold: Option<f32>) {
    let n = prefix::<32>(px.len());
    avx2!({
        if n > 0 {
            // 두 함수 모두 n바이트 안에서 8픽셀씩 읽고 같은 자리에 쓴다.
            unsafe {
                match threshold {
                    Some(t) => super::x64::oc_print(px.as_mut_ptr(), n, t),
                    None => super::x64::oc_gray(px.as_mut_ptr(), n),
                }
            }
        }
    });
    for p in px[n..].chunks_exact_mut(4) {
        let y = luma(p);
        let v = match threshold {
            Some(t) => {
                if y > t {
                    255
                } else {
                    0
                }
            }
            None => y.round() as u8,
        };
        p[..3].fill(v);
    }
}

#[derive(Clone, Copy)]
pub enum Tone {
    Saturation(f32),
    Sepia(f32),
    Duo([u8; 3], [u8; 3]),
}

/// 채도, 세피아, 단색·두 색 필터. Duo의 어두운 쪽을 검정으로 두면 단색 필터다.
pub fn tone(px: &mut [u8], mode: Tone) {
    let n = match mode {
        Tone::Saturation(s) | Tone::Sepia(s) if !(0.0..=2.0).contains(&s) => 0,
        _ => prefix::<8>(px.len()),
    };
    avx2!({
        if n > 0 {
            let p = px.as_mut_ptr();
            let rgb = |[r, g, b]: [u8; 3]| u32::from_le_bytes([r, g, b, 0]);
            // 각 함수는 n바이트를 두 픽셀씩 읽고 제자리에 쓴다.
            unsafe {
                match mode {
                    Tone::Saturation(s) => super::x64::oc_saturation(p, n, s),
                    Tone::Sepia(a) => super::x64::oc_sepia(p, n, a),
                    Tone::Duo(dark, light) => super::x64::oc_duotone(p, n, rgb(dark), rgb(light)),
                }
            }
        }
    });
    for p in px[n..].chunks_exact_mut(4) {
        let rgb: [f32; 3] = match mode {
            Tone::Saturation(s) => {
                let l = luma(p);
                std::array::from_fn(|c| l + (p[c] as f32 - l) * s)
            }
            Tone::Sepia(a) => {
                let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
                let s = [
                    0.393 * r + 0.769 * g + 0.189 * b,
                    0.349 * r + 0.686 * g + 0.168 * b,
                    0.272 * r + 0.534 * g + 0.131 * b,
                ];
                std::array::from_fn(|c| p[c] as f32 * (1.0 - a) + s[c] * a)
            }
            Tone::Duo(dark, light) => {
                let l = luma(p) / 255.0;
                std::array::from_fn(|c| dark[c] as f32 + (light[c] as f32 - dark[c] as f32) * l)
            }
        };
        p[..3].copy_from_slice(&rgb.map(|v| v.round().clamp(0.0, 255.0) as u8));
    }
}
