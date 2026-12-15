use super::prefix;

/// 픽셀마다 다른 0~1의 세기를 쓴다. 두 번째 그림이 있으면 그쪽으로 섞고 없으면 밝기에 곱한다.
pub fn mask_rgb(px: &mut [u8], other: Option<&[u8]>, weights: &[f32]) {
    assert_eq!(weights.len().checked_mul(4), Some(px.len()));
    if let Some(q) = other {
        assert_eq!(px.len(), q.len());
    }
    let n = prefix::<8>(px.len());
    avx2!({
        if n > 0 {
            // 두 픽셀마다 그림 8바이트와 세기 두 개를 읽고, 첫 그림의 그 위치만 바꾼다.
            unsafe {
                match other {
                    Some(q) => super::x64::oc_mask_rgb(px.as_mut_ptr(), n, q.as_ptr(), weights.as_ptr()),
                    None => super::x64::oc_mask_gain(px.as_mut_ptr(), n, weights.as_ptr()),
                }
            }
        }
    });
    for (i, p) in px[n..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let t = weights[n / 4 + i];
        for c in 0..3 {
            let v = p[c] as f32;
            let value = match other {
                Some(q) => v + (q[n + i * 4 + c] as f32 - v) * t,
                None => v * t,
            };
            p[c] = value.round() as u8;
        }
    }
}

/// 화면 전환·필터마다 알파를 섞는지와 반올림 순서가 다르다.
#[derive(Clone, Copy)]
pub enum Mix<'a> {
    Fade(u8),
    Rgb(&'a [u8]),
    Rgba(&'a [u8]),
    Trail(&'a [u8]),
    Bloom(&'a [u8], bool),
}

pub fn mix(px: &mut [u8], mode: Mix<'_>, t: f32) {
    use Mix::*;
    match mode {
        Fade(_) => {}
        Rgb(q) | Rgba(q) | Trail(q) | Bloom(q, _) => assert_eq!(px.len(), q.len()),
    }
    // 선명하게는 음수, 그 밖의 효과는 0~1이다. 이 범위에서 정수 변환이 넘치지 않는다.
    let n = if (-2.0..=1.0).contains(&t) { prefix::<8>(px.len()) } else { 0 };
    avx2!({
        if n > 0 {
            use super::x64::*;
            let p = px.as_mut_ptr();
            // 읽고 쓰는 양은 모두 n바이트이고 두 그림은 겹치지 않는다.
            unsafe {
                match mode {
                    Fade(value) => oc_fade(p, n, value.into(), t),
                    Rgb(q) => oc_mix_rgb(p, n, q.as_ptr(), t),
                    Rgba(q) => oc_mix_rgba(p, n, q.as_ptr(), t),
                    Trail(q) => oc_trail(p, n, q.as_ptr(), t),
                    Bloom(q, false) => oc_bloom(p, n, q.as_ptr(), t),
                    Bloom(q, true) => oc_shine(p, n, q.as_ptr(), t),
                }
            }
        }
    });
    for (i, v) in px.iter_mut().enumerate().skip(n) {
        if i % 4 == 3 && !matches!(mode, Rgba(_) | Trail(_)) {
            continue;
        }
        let a = *v as f32;
        let mixed = match mode {
            Fade(b) => a + (b as f32 - a) * t,
            Rgb(q) | Rgba(q) => a + (q[i] as f32 - a) * t,
            Trail(q) => a * (1.0 - t) + q[i] as f32 * t,
            Bloom(q, shiny) => {
                let (o, b) = (a / 255.0, q[i] as f32 / 255.0);
                let v = if shiny { 1.0 - (1.0 - o) * (1.0 - b * t) } else { o + (b - o) * t * 0.7 };
                v * 255.0
            }
        };
        *v = mixed.round().clamp(0.0, 255.0) as u8;
    }
}
