//! 가로 거리는 여러 줄이 공유한다. 여덟 칸씩 거리를 구해 바로 색에 적용한다.
use super::{mask_rgb, prefix};

/// 콜라주의 마주 보는 두 줄. 네 모서리의 경계까지 거리가 같아 한 번만 계산한다.
pub fn corner_rows(top: &mut [u8], bottom: &mut [u8], radius: usize, y: usize) {
    assert!(y < radius && radius <= top.len() / 8 && top.len().is_multiple_of(4) && top.len() == bottom.len());
    let r = radius as f32;
    let dy2 = (y as f32 + 0.5 - r).powi(2);
    let n = prefix::<8>(radius);
    avx2!({
        if n > 0 {
            let params = [r, dy2, 0.5, 1.0];
            // 양 끝에서 각각 n픽셀을 읽고 쓴다. 두 구간과 두 줄은 겹치지 않는다.
            unsafe { super::x64::oc_corners(top.as_mut_ptr(), bottom.as_mut_ptr(), top.len(), params.as_ptr(), n) };
        }
    });
    for x in n..radius {
        let d = ((x as f32 + 0.5 - r).powi(2) + dy2).sqrt();
        let cover = (r - d + 0.5).clamp(0., 1.);
        if cover >= 1. {
            break;
        }
        for i in [x * 4 + 3, top.len() - x * 4 - 1] {
            top[i] = (top[i] as f32 * cover) as u8;
            bottom[i] = (bottom[i] as f32 * cover) as u8;
        }
    }
}

#[derive(Clone, Copy)]
pub enum Shade {
    Vignette(f32, f32), // 반지름, 세기
    Iris(f32),          // 흐려지는 경계의 폭
    Shadow(f32, f32),   // 반지름, 불투명도
}

impl Shade {
    fn weight(self, d: f32) -> f32 {
        match self {
            Self::Vignette(radius, amount) => {
                let t = ((d / radius - 0.35) / 0.65).clamp(0., 1.);
                1. - amount * t * t * (3. - 2. * t)
            }
            Self::Iris(width) => {
                let t = ((d - 1.) / width).clamp(0., 1.);
                t * t * (3. - 2. * t)
            }
            Self::Shadow(radius, amount) => {
                let t = (1. - d / radius).clamp(0., 1.);
                1. - amount * t * t
            }
        }
    }
}

pub fn shade_row(px: &mut [u8], other: Option<&[u8]>, dx2: &[f32], dy2: f32, shade: Shade) {
    assert_eq!(dx2.len().checked_mul(4), Some(px.len()));
    assert_eq!(matches!(shade, Shade::Iris(_)), other.is_some());
    if let Some(q) = other {
        assert_eq!(px.len(), q.len());
    }
    let n = prefix::<8>(dx2.len());
    avx2!({
        if n != 0 {
            // 매번 거리 8개와 RGBA 32바이트만 쓴다. 배경 흐림일 때만 두 번째 줄을 읽는다.
            unsafe {
                use super::x64::shade_line;
                match shade {
                    Shade::Vignette(r, a) => shade_line::<0>(px, None, &dx2[..n], dy2, r, a),
                    Shade::Iris(f) => shade_line::<1>(px, other, &dx2[..n], dy2, f, 1.),
                    Shade::Shadow(r, a) => shade_line::<2>(px, None, &dx2[..n], dy2, r, a),
                }
            }
        }
    });
    for (i, xs) in dx2[n..].chunks(128).enumerate() {
        let mut weights = [0.; 128];
        for (weight, &x) in weights.iter_mut().zip(xs) {
            *weight = shade.weight((x + dy2).sqrt());
        }
        let start = (n + i * 128) * 4;
        let range = start..start + xs.len() * 4;
        mask_rgb(&mut px[range.clone()], other.map(|q| &q[range]), &weights[..xs.len()]);
    }
}
