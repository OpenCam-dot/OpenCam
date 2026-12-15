//! 그리기·삽입, 콜라주, 흐리기, 이미지·동영상 저장에서 쓰는 알파 계산.
use super::prefix;

pub fn has_alpha(px: &[u8]) -> bool {
    avx2!({
        let n = px.len() / 32 * 32;
        if n > 0 {
            // n은 32의 배수이고 n바이트를 읽을 수 있다.
            if unsafe { super::x64::oc_has_alpha(px.as_ptr(), n) } != 0 {
                return true;
            }
            return px[n..].chunks_exact(4).any(|p| p[3] != 255);
        }
    });
    px.chunks_exact(4).any(|p| p[3] != 255)
}

pub fn premultiply(px: &mut [u8]) {
    let n = prefix::<16>(px.len());
    avx2!({
        if n > 0 {
            // 앞쪽 16바이트 묶음만 제자리에서 바꾼다.
            unsafe { super::x64::oc_premultiply(px.as_mut_ptr(), n) };
        }
    });
    for p in px[n..].chunks_exact_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
}

fn blend(fg: u8, bg: u8, a: u32, bias: u32) -> u8 {
    ((fg as u32 * a + bg as u32 * (255 - a) + bias) / 255) as u8
}

/// 콜라주는 나머지를 버린다.
pub fn over(src: &[u8], dst: &mut [u8]) {
    over_row(src, dst, 0);
}

/// 그리기·삽입은 반올림한다. 255로 나눌 때 나머지가 128 이상이면 올린다.
pub fn overlay(src: &[u8], dst: &mut [u8], opacity: f32) {
    if opacity == 1.0 {
        return over_row(src, dst, 127);
    }
    if opacity <= 0.0 {
        return;
    }
    let n = prefix::<8>(src.len().min(dst.len()));
    avx2!({
        if n > 0 {
            // 서로 겹치지 않는 두 줄의 앞쪽 n바이트만 두 픽셀씩 처리한다.
            unsafe { super::x64::oc_overlay_fade(src.as_ptr(), dst.as_mut_ptr(), n, opacity) };
        }
    });
    for (s, d) in src[n..].as_chunks::<4>().0.iter().zip(dst[n..].as_chunks_mut::<4>().0) {
        // 투명도를 먼저 8비트로 줄이면 페이드 중간에 색이 달라진다.
        let a = s[3] as f32 / 255.0;
        composite_pixel([s[0] as f32 * a, s[1] as f32 * a, s[2] as f32 * a, a], d, opacity);
    }
}

/// 앞 그림의 색에 픽셀 알파를 미리 곱한 상태에서 바탕과 섞는다.
#[inline]
pub(super) fn composite_pixel(p: [f32; 4], d: &mut [u8], opacity: f32) {
    let t = p[3] * opacity;
    for c in 0..3 {
        d[c] = (p[c] * opacity + d[c] as f32 * (1.0 - t)).round() as u8;
    }
    d[3] = (t * 255.0 + d[3] as f32 * (1.0 - t)).round() as u8;
}

fn over_row(src: &[u8], dst: &mut [u8], bias: u32) {
    let n = prefix::<16>(src.len().min(dst.len()));
    avx2!({
        if n > 0 {
            // 두 줄 모두 n바이트 이상이고 슬라이스가 겹치지 않는다.
            unsafe { super::x64::oc_over(src.as_ptr(), dst.as_mut_ptr(), n, bias) };
        }
    });
    for (s, d) in src[n..].as_chunks::<4>().0.iter().zip(dst[n..].as_chunks_mut::<4>().0) {
        let a = u32::from(s[3]);
        for c in 0..3 {
            d[c] = blend(s[c], d[c], a, bias);
        }
        d[3] = blend(255, d[3], a, bias);
    }
}

pub fn flatten(px: &mut [u8], rgb: [u8; 3]) {
    let n = prefix::<16>(px.len());
    avx2!({
        if n > 0 {
            let [r, g, b] = rgb;
            let p = px.as_mut_ptr();
            // 같은 위치에서 16바이트를 읽어 그 자리에 쓴다. 불투명한 묶음은 쓰지 않는다.
            unsafe { super::x64::oc_flatten(p, p, n, u32::from_le_bytes([r, g, b, 255])) };
        }
    });
    for p in px[n..].chunks_exact_mut(4) {
        let a = u32::from(p[3]);
        if a != 255 {
            for c in 0..3 {
                p[c] = blend(p[c], rgb[c], a, 0);
            }
            p[3] = 255;
        }
    }
}

pub fn rgb_on_white(px: &[u8]) -> Vec<u8> {
    let n = prefix::<16>(px.len());
    let mut out = vec![0; px.len() / 4 * 3];
    avx2!({
        if n > 0 {
            // 입력 16바이트마다 출력 12바이트를 쓴다.
            unsafe { super::x64::oc_rgb(px.as_ptr(), out.as_mut_ptr(), n, u32::MAX) };
        }
    });
    for (p, d) in px[n..].chunks_exact(4).zip(out[n / 4 * 3..].chunks_exact_mut(3)) {
        for c in 0..3 {
            d[c] = blend(p[c], 255, p[3] as u32, 0);
        }
    }
    out
}

pub fn unpremultiply(px: &mut [u8]) {
    let n = prefix::<8>(px.len());
    avx2!({
        if n > 0 {
            // 두 픽셀씩 앞의 n바이트 안에서만 읽고 쓴다.
            unsafe { super::x64::oc_unpremultiply(px.as_mut_ptr(), n) };
        }
    });
    for p in px[n..].chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}
