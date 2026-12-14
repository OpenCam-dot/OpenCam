use super::prefix;

/// 밝기 변화가 기준값을 넘는 곳에 검은 윤곽선을 긋는다. 알파는 유지한다.
pub fn outline(lum: &[f32], px: &mut [u8], w: usize, h: usize, threshold: f32) {
    assert_eq!(w.checked_mul(h), Some(lum.len()));
    assert_eq!(lum.len().checked_mul(4), Some(px.len()));
    if px.is_empty() {
        return;
    }
    let n = prefix::<8>(w.saturating_sub(2));
    let row = |y: usize| &lum[y * w..(y + 1) * w];
    for (y, dst) in px.chunks_exact_mut(w * 4).enumerate() {
        let (a, b, c) = (row(y.saturating_sub(1)), row(y), row((y + 1).min(h - 1)));
        avx2!({
            if n > 0 {
                // 각 줄에 n개와 양옆 한 칸씩 있다. 둘째 칸부터 n개만 바꾼다.
                unsafe {
                    super::x64::oc_outline(a.as_ptr(), b.as_ptr(), c.as_ptr(), dst.as_mut_ptr(), n * 4, threshold)
                };
            }
        });
        for x in std::iter::once(0).chain(1 + n..w) {
            let (l, r) = (x.saturating_sub(1), (x + 1).min(w - 1));
            let gx = a[r] + 2. * b[r] + c[r] - a[l] - 2. * b[l] - c[l];
            let gy = c[l] + 2. * c[x] + c[r] - a[l] - 2. * a[x] - a[r];
            if (gx * gx + gy * gy).sqrt() > threshold {
                dst[x * 4..x * 4 + 3].fill(0);
            }
        }
    }
}

/// 3×3 가운데값 한 번. 가장자리는 가장 가까운 칸을 다시 쓴다.
pub fn median(src: &[u8], dst: &mut [u8], w: usize, h: usize) {
    assert_eq!(w.checked_mul(h).and_then(|n| n.checked_mul(4)), Some(src.len()));
    assert_eq!(src.len(), dst.len());
    if src.is_empty() {
        return;
    }
    let pitch = w * 4;
    let n = prefix::<8>(w.saturating_sub(2));
    let line = |y: usize| &src[y * pitch..(y + 1) * pitch];
    for (y, row) in dst.chunks_exact_mut(pitch).enumerate() {
        let rows = [line(y.saturating_sub(1)), line(y), line((y + 1).min(h - 1))];
        avx2!({
            if n > 0 {
                // n은 8의 배수며 세 줄 모두 n픽셀 양쪽에 한 칸씩 더 있다.
                unsafe { super::x64::median_row(rows[0], rows[1], rows[2], row, n * 4) };
            }
        });
        for x in std::iter::once(0).chain(1 + n..w) {
            let i = x * 4;
            for c in 0..3 {
                let mut v = [0; 9];
                for (triple, src) in v.chunks_exact_mut(3).zip(rows) {
                    triple[0] = src[i.saturating_sub(4) + c];
                    triple[1] = src[i + c];
                    triple[2] = src[(i + 4).min(pitch - 4) + c];
                }
                v.sort_unstable();
                row[i + c] = v[4];
            }
            row[i + 3] = rows[1][i + 3];
        }
    }
}

/// 가로로 흐릴 때도 행과 열을 바꾸면 같은 세로 계산을 쓸 수 있다.
pub fn blur(px: &mut [u8], w: usize, h: usize, r: usize, passes: u32) {
    assert_eq!(w.checked_mul(h).and_then(|n| n.checked_mul(4)), Some(px.len()));
    if px.is_empty() || r == 0 || passes == 0 {
        return;
    }
    let mut tmp = vec![0u8; px.len()];
    avx2!({
        if w >= 8 && h >= 8 && r <= 128 {
            let mut sums = vec![0u16; 4 * w.max(h)];
            for _ in 0..passes {
                // 두 방향 모두 한 줄에 8픽셀 이상이고 (2r + 1) × 255가 u16 안에 든다.
                super::transpose(px, &mut tmp, w, h, false, false);
                unsafe { super::x64::blur_vertical(&tmp, px, &mut sums, 4 * h, r) };
                super::transpose(px, &mut tmp, h, w, false, false);
                unsafe { super::x64::blur_vertical(&tmp, px, &mut sums, 4 * w, r) };
            }
            return;
        }
    });
    for _ in 0..passes {
        blur_line(px, &mut tmp, w, h, r, true);
        blur_line(&tmp, px, w, h, r, false);
    }
}

/// 가로(horizontal) 또는 세로 한 방향 상자 흐리기. 가장자리는 끝 픽셀을 늘려 쓴다.
fn blur_line(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let idx = |line: usize, k: usize| if horizontal { (line * w + k) * 4 } else { (k * w + line) * 4 };
    let n = (2 * r + 1) as u32;
    for line in 0..lines {
        let mut sum = [0u32; 4];
        for k in 0..=2 * r {
            let i = idx(line, k.saturating_sub(r).min(len - 1));
            for c in 0..4 {
                sum[c] += src[i + c] as u32;
            }
        }
        for k in 0..len {
            let o = idx(line, k);
            for c in 0..4 {
                dst[o + c] = (sum[c] / n) as u8;
            }
            let add = idx(line, (k + r + 1).min(len - 1));
            let sub = idx(line, k.saturating_sub(r));
            for c in 0..4 {
                sum[c] = sum[c] + src[add + c] as u32 - src[sub + c] as u32;
            }
        }
    }
}
