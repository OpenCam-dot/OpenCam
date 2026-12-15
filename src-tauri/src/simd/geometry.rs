use super::prefix;

/// 한 줄을 거꾸로 읽으면 좌우 반전, 그림 전체를 거꾸로 읽으면 180도 회전이다.
pub fn reverse(src: &[u8], dst: &mut [u8]) {
    assert_eq!(src.len(), dst.len());
    assert_eq!(src.len() % 4, 0);
    let n = prefix::<32>(src.len());
    avx2!({
        if n > 0 {
            // 출력 끝에서 32바이트씩 뺀 다음에 쓴다. 남는 픽셀은 출력 앞쪽이다.
            unsafe { super::x64::oc_reverse(src.as_ptr(), dst.as_mut_ptr().add(dst.len()), n) };
        }
    });
    for (s, d) in src[n..].chunks_exact(4).rev().zip(dst.chunks_exact_mut(4)) {
        d.copy_from_slice(s);
    }
}

/// 행과 열을 바꾼다. 입력 행을 뒤집으면 오른쪽, 출력 행을 뒤집으면 왼쪽으로 90도 회전한다.
pub fn transpose(src: &[u8], dst: &mut [u8], w: usize, h: usize, flip_y: bool, flip_x: bool) {
    assert_eq!(w.checked_mul(h).and_then(|n| n.checked_mul(4)), Some(src.len()));
    assert_eq!(src.len(), dst.len());
    if src.is_empty() {
        return;
    }
    let cols = prefix::<8>(w);
    let rows = h / 8 * 8;
    avx2!({
        if cols > 0 && rows > 0 {
            // 위에서 양쪽의 크기를 확인했다. 끝에 남은 줄과 칸은 아래에서 처리한다.
            unsafe { super::x64::transpose_tiles::<false>(src, dst, (w, h), (w * 4, h * 4), (flip_y, flip_x)) };
        }
    });
    for y in 0..h {
        let sy = if flip_y { h - 1 - y } else { y };
        let start = if y < rows { cols } else { 0 };
        for x in start..w {
            let dy = if flip_x { w - 1 - x } else { x };
            let i = (sy * w + x) * 4;
            let o = (dy * h + y) * 4;
            dst[o..o + 4].copy_from_slice(&src[i..i + 4]);
        }
    }
}
