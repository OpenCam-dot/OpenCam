/// 녹화할 때 바로 앞 화면과 비교한다. 한 바이트만 달라도 다른 화면이다.
pub fn equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    avx2!({
        let bytes = a.len() / 32 * 32;
        if bytes != 0 {
            // 두 버퍼 모두 bytes만큼 읽을 수 있고 길이는 32의 배수다.
            return unsafe { super::x64::oc_equal(a.as_ptr(), b.as_ptr(), bytes) != 0 } && a[bytes..] == b[bytes..];
        }
    });
    a == b
}

/// 영상 요약에서 일정 간격으로 살펴보는 칸 중 한 채널이라도 20 넘게 달라진 칸의 수.
pub fn sampled_changes(a: &[u8], b: &[u8], step: usize) -> usize {
    assert!(step > 0 && a.len() == b.len());
    let len = (a.len() / 4).div_ceil(step);
    let mut changed = 0;
    #[allow(unused_mut)] // Rust만 쓰는 빌드에서는 처음부터 비교한다.
    let mut done = 0;
    avx2!({
        // 두 줄의 마지막 표본까지 4바이트가 있고, 여덟 번째 칸의 번호도 i32에 들어간다.
        if step <= i32::MAX as usize / 7 && len >= 8 && std::is_x86_feature_detected!("popcnt") {
            done = len / 8 * 8;
            changed = unsafe { super::x64::oc_sampled(a.as_ptr(), b.as_ptr(), done, step) };
        }
    });
    for x in done..len {
        let i = x * step * 4;
        changed += usize::from((0..4).any(|k| a[i + k].abs_diff(b[i + k]) > 20));
    }
    changed
}

/// 채널 하나 또는 네 채널의 차이 합이 기준을 넘은 픽셀 수. limit을 넘는 순간부터는 세지 않아도 된다.
pub fn changed_pixels(a: &[u8], b: &[u8], channel: u8, sum: i32, limit: usize) -> usize {
    let mut changed = 0;
    #[allow(unused_mut)] // Rust만 쓰는 빌드에서는 처음부터 비교한다.
    let mut done = 0;
    avx2!({
        let bytes = a.len().min(b.len()) / 32 * 32;
        if bytes != 0 && std::is_x86_feature_detected!("popcnt") {
            // 같은 크기의 32바이트 묶음만 읽는다. 알파도 한 채널이다.
            changed = unsafe { super::x64::oc_changed(a.as_ptr(), b.as_ptr(), bytes, u32::from(channel), sum, limit) };
            if changed > limit {
                return changed;
            }
            done = bytes;
        }
    });
    for (p, q) in a[done..].chunks_exact(4).zip(b[done..].chunks_exact(4)) {
        let d = [p[0].abs_diff(q[0]), p[1].abs_diff(q[1]), p[2].abs_diff(q[2]), p[3].abs_diff(q[3])];
        if d.iter().any(|&v| v > channel) || d.into_iter().map(i32::from).sum::<i32>() > sum {
            changed += 1;
            if changed > limit {
                break;
            }
        }
    }
    changed
}

/// 한 줄에서 투명하지 않은 첫 픽셀과 마지막 픽셀을 찾는다. 양쪽 끝 좌표를 모두 포함한다.
pub fn visible_span(row: &[u8]) -> Option<(usize, usize)> {
    span(row, None)
}

/// GIF가 다음 장을 그리기 전에 비울 구간이다.
pub fn disposal_span(row: &[u8], next: &[u8]) -> Option<(usize, usize)> {
    assert_eq!(row.len(), next.len());
    span(row, Some(next))
}

fn span(row: &[u8], next: Option<&[u8]>) -> Option<(usize, usize)> {
    avx2!({
        let bytes = row.len() / 4 * 4;
        if bytes >= 32 && bytes <= u32::MAX as usize {
            // 양 끝에서 32바이트씩 읽는다. 마지막 묶음은 반대쪽 끝에 맞춰 겹쳐서 읽는다.
            let mask = next.map_or(std::ptr::null(), |q| q.as_ptr());
            let pair = unsafe { super::x64::oc_visible(row.as_ptr(), bytes, mask) };
            return (pair != u64::MAX).then_some((pair as u32 as usize, (pair >> 32) as usize));
        }
    });
    let hit = |i: usize| row[4 * i + 3] != 0 && next.is_none_or(|q| q[4 * i + 3] < 128);
    let pixels = 0..row.len() / 4;
    Some((pixels.clone().position(hit)?, pixels.into_iter().rposition(hit)?))
}

/// GIF에 새로 쓸 색을 표시하고 보낸 원본을 갱신한다. sent의 알파는 0 또는 255다.
/// 이번 줄에 쓸 범위(양 끝 포함)와 다음 장을 그리기 전에 지울지 여부를 함께 돌려준다.
pub fn gif_update(px: &mut [u8], sent: &mut [u8], tol: u8, next: Option<&[u8]>) -> Option<(usize, usize, bool)> {
    assert_eq!(px.len(), sent.len());
    assert!(next.is_none_or(|row| row.len() == px.len()));
    // 마지막 위치의 맨 윗비트 한 칸은 지우기 표시로 쓴다.
    let n = super::prefix::<32>(px.len().min(i32::MAX as usize));
    #[allow(unused_mut)]
    let (mut left, mut right, mut clear) = (usize::MAX, 0, false);
    avx2!({
        if n != 0 {
            let mask = next.map_or(std::ptr::null(), |row| row.as_ptr());
            // 모든 줄에 n바이트가 있으며 32바이트씩 제자리에서 갱신한다.
            let pair =
                unsafe { super::x64::oc_gif_update(px.as_mut_ptr(), sent.as_mut_ptr(), mask, n, u32::from(tol)) };
            if pair as u32 != u32::MAX {
                left = pair as u32 as usize / 4;
                right = ((pair >> 32) as usize & 0x7fff_ffff) / 4;
                clear = pair >> 63 != 0;
            }
        }
    });
    for (p, s) in px[n..].as_chunks_mut::<4>().0.iter_mut().zip(sent[n..].as_chunks_mut::<4>().0) {
        if p[3] >= 128 && (s[3] < 128 || (0..3).any(|c| p[c].abs_diff(s[c]) > tol)) {
            p[3] = 255;
            *s = *p;
        } else {
            p[3] = 0;
        }
    }
    if n < px.len() {
        if let Some((a, b)) = visible_span(&px[n..]) {
            left = left.min(n / 4 + a);
            right = right.max(n / 4 + b);
        }
        if let Some((a, b)) = next.and_then(|q| disposal_span(&sent[n..], &q[n..])) {
            left = left.min(n / 4 + a);
            right = right.max(n / 4 + b);
            clear = true;
        }
    }
    (left <= right).then_some((left, right, clear))
}
