use super::prefix;

#[inline]
pub fn pcm16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// Windows에서 받은 실수 스테레오 소리를 이미 쌓인 소리 뒤에 붙인다.
pub fn stereo16(data: &[u8], out: &mut Vec<u8>) {
    let data = &data[..data.len() / 8 * 8];
    let n = prefix::<32>(data.len());
    let start = out.len();
    out.resize(start + data.len() / 2, 0);
    let dst = &mut out[start..];
    avx2!({
        if n > 0 {
            // 32바이트마다 출력 16바이트를 쓴다. 두 슬라이스는 겹치지 않는다.
            unsafe { super::x64::oc_stereo16(data.as_ptr(), dst.as_mut_ptr(), n) };
        }
    });
    for (v, d) in data[n..].chunks_exact(4).zip(dst[n / 2..].chunks_exact_mut(2)) {
        d.copy_from_slice(&pcm16(f32::from_le_bytes([v[0], v[1], v[2], v[3]])).to_le_bytes());
    }
}

/// 한 위치의 입력 채널마다 출력 채널 수만큼 가중치가 연속해 있다.
#[inline]
pub fn accumulate(acc: &mut [f32], src: &[f32], weights: &[f32]) {
    let width = acc.len();
    assert_eq!(src.len().checked_mul(width), Some(weights.len()));
    if src.is_empty() || width == 0 {
        return;
    }
    avx2!({
        use super::x64::*;
        let (a, s, w, n) = (acc.as_mut_ptr(), src.as_ptr(), weights.as_ptr(), src.len());
        // 위 길이 검사로 출력 한 줄, 입력 n개, 가중치 n줄을 확보했다.
        unsafe {
            match width {
                64 if n == 1 => {
                    if src[0] != 0.0 {
                        oc_conv64(a, w, src[0]);
                    }
                    return;
                }
                32 => return oc_conv32(a, s, w, n),
                16 => return oc_conv16(a, s, w, n),
                9 => return oc_conv9(a, s, w, n),
                4 => return oc_conv4(a, s, w, n),
                _ => {}
            }
        }
    });
    for (&v, row) in src.iter().zip(weights.chunks_exact(width)) {
        if v != 0.0 {
            for (a, &wt) in acc.iter_mut().zip(row) {
                *a += v * wt;
            }
        }
    }
}
