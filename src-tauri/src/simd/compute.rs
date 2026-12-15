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

/// 네 묶음씩 스테레오로 바꾸고 읽은 바이트 수를 반환한다. 나머지는 장치 쪽 기존 계산을 쓴다.
pub fn pcm_blocks(data: &[u8], channels: usize, bytes: usize, float: bool, out: &mut Vec<u8>) -> usize {
    if !(1..=8).contains(&channels) || !(2..=4).contains(&bytes) || (float && bytes != 4) {
        return 0;
    }
    let stride = channels * bytes;
    // 한 표본에서 4바이트씩 읽는다. 16·24비트일 때 끝을 넘어 읽지 않게 마지막 묶음을 남긴다.
    let frames = prefix::<4>((data.len() / stride).saturating_sub(usize::from(bytes < 4)));
    if frames == 0 {
        return 0;
    }
    let start = out.len();
    out.resize(start + frames * 4, 0);
    avx2!({
        // 좌우, 중앙, 뒤쪽의 순서. 모노는 같은 표본을 양쪽에 쓴다.
        let offsets: [[i32; 8]; 3] = std::array::from_fn(|k| {
            std::array::from_fn(|i| {
                let ch = [if channels == 1 { 0 } else { i % 2 }, 2, 4 + i % 2][k];
                (i / 2 * stride + ch * bytes) as i32
            })
        });
        // 보통은 앞 두 채널만 읽으며 6채널 이상일 때만 중앙과 뒤쪽도 읽는다.
        let convert = if float { super::x64::oc_pcm_float } else { super::x64::oc_pcm_int };
        unsafe {
            convert(
                data.as_ptr(),
                out[start..].as_mut_ptr(),
                frames,
                offsets.as_ptr(),
                4 * stride,
                ((4 - bytes) * 8) as u32,
                u32::from(channels >= 6),
            );
        }
    });
    frames * stride
}

/// 확대된 그림의 색 차이와 투명도는 그대로 두고, 모델이 구한 밝기를 적용한다.
pub fn restore_color(px: &mut [u8], light: &[f32]) {
    assert_eq!(light.len().checked_mul(4), Some(px.len()));
    let n = prefix::<8>(light.len());
    avx2!({
        if n > 0 {
            // 매번 RGBA 여덟 칸과 밝기 여덟 개를 읽고 같은 위치에 RGB만 바꾼다.
            unsafe { super::x64::restore_line(px, &light[..n]) };
        }
    });
    for (p, &ny) in px[n * 4..].as_chunks_mut::<4>().0.iter_mut().zip(&light[n..]) {
        let (r0, g0, b0) = (p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0);
        let y0 = 0.299 * r0 + 0.587 * g0 + 0.114 * b0;
        let cr = (r0 - y0) * 0.713;
        let cb = (b0 - y0) * 0.564;
        let ny = ny.clamp(0.0, 1.0);
        let rgb = [ny + 1.403 * cr, ny - 0.714 * cr - 0.344 * cb, ny + 1.773 * cb];
        for (c, v) in p.iter_mut().zip(rgb) {
            *c = (v * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// ESPCN 두 번째와 세 번째 층 한 줄. 각 출력에서 더하는 순서는 왼쪽부터 원래와 같다.
pub fn conv_three(dst: &mut [f32], src: &[f32], kernel: &[f32], input: usize, output: usize) -> bool {
    if !matches!((input, output), (64, 32) | (32, 4 | 9 | 16)) {
        return false;
    }
    let stride = input * output;
    let w = src.len() / input;
    if w < 3 || src.len() != w * input || dst.len() != w * output || kernel.len() != 3 * stride {
        return false;
    }
    avx2!({
        // 맨 왼쪽 입력은 0, 1번 출력에만 더한다.
        accumulate(&mut dst[..output], &src[..input], &kernel[stride..2 * stride]);
        accumulate(&mut dst[output..2 * output], &src[..input], &kernel[..stride]);
        // 입력 1..w-1은 각각 출력 세 칸에 기여한다. 마지막 출력은 w-1이다.
        unsafe {
            use super::x64::conv_three_inner;
            let run = match output {
                4 => conv_three_inner::<4>,
                9 => conv_three_inner::<9>,
                16 => conv_three_inner::<16>,
                32 => conv_three_inner::<32>,
                _ => unreachable!(),
            };
            run(dst, &src[input..], kernel, w - 2);
        }
        let last = &src[(w - 1) * input..];
        accumulate(&mut dst[(w - 2) * output..][..output], last, &kernel[2 * stride..]);
        accumulate(&mut dst[(w - 1) * output..], last, &kernel[stride..2 * stride]);
        return true;
    });
    false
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
                64 => return conv64(acc, src, weights),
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
