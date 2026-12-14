//! 모니터에서 받은 화면을 녹화에 쓸 방향과 색 순서로 바꾼다.
use super::prefix;

/// MP4만 저장할 때 알파를 빼고 바로 RGB를 만든다. 크기가 맞지 않으면 쓰지 않는다.
pub fn pack_rgb(src: &[u8], dst: &mut [u8], bgra: bool) {
    assert!(src.len().is_multiple_of(4) && dst.len() == src.len() / 4 * 3);
    let n = prefix::<64>(src.len());
    avx2!({
        if n != 0 {
            // 64바이트를 읽을 때마다 출력에는 정확히 48바이트가 남아 있다.
            unsafe { super::x64::oc_pack_rgb(src.as_ptr(), dst.as_mut_ptr(), n, bgra as u32) }
        }
    });
    let (r, b) = if bgra { (2, 0) } else { (0, 2) };
    for (p, d) in src[n..].as_chunks::<4>().0.iter().zip(dst[n / 4 * 3..].as_chunks_mut::<3>().0) {
        *d = [p[r], p[1], p[b]];
    }
}

/// 화면의 BGRA 한 줄을 불투명한 RGBA로 바꾸면 직전 줄과 같은가.
pub fn same_bgra(src: &[u8], previous: &[u8]) -> bool {
    if !src.len().is_multiple_of(4) || src.len() != previous.len() {
        return false;
    }
    let n = prefix::<128>(src.len());
    avx2!({
        // 둘 다 같은 길이다. 양쪽에서 온전한 32픽셀 묶음만 읽는다.
        if n != 0 && unsafe { super::x64::oc_same_bgra(src.as_ptr(), previous.as_ptr(), n) } == 0 {
            return false;
        }
    });
    src[n..].as_chunks::<4>().0.iter().zip(previous[n..].as_chunks::<4>().0).all(|(s, p)| *p == [s[2], s[1], s[0], 255])
}

fn fits(len: usize, pitch: usize, w: usize, h: usize, bpp: usize) -> bool {
    let Some(row) = w.checked_mul(bpp) else { return false };
    row <= pitch && (h - 1).checked_mul(pitch).and_then(|n| n.checked_add(row)).is_some_and(|n| n <= len)
}

/// src와 dst는 각각 옮길 부분의 왼쪽 위에서 시작한다. w, h는 돌린 뒤의 크기다.
/// HDR은 16비트 색상 표를 받는다. 나머지 화면의 입력은 BGRA다.
pub fn rotated_screen(
    src: &[u8],
    pitch: usize,
    dst: &mut [u8],
    stride: usize,
    (w, h): (usize, usize),
    quarter: u8,
    lut: Option<&[u8; 65536]>,
) -> bool {
    if w == 0 || h == 0 {
        return true;
    }
    let bpp = if lut.is_some() { 8 } else { 4 };
    let (sw, sh) = if quarter == 2 { (w, h) } else { (h, w) };
    if !(1..=3).contains(&quarter) || !fits(src.len(), pitch, sw, sh, bpp) || !fits(dst.len(), stride, w, h, 4) {
        return false;
    }
    let cols = prefix::<8>(w);
    let rows = if quarter == 2 { h } else { h / 8 * 8 };
    avx2!({
        if cols != 0 && rows != 0 {
            // 위에서 두 버퍼의 마지막 줄 끝까지 확인했다. 한 줄의 앞 cols개만 읽어 끝에서부터 쓴다.
            if quarter == 2 {
                for y in 0..h {
                    let input = src[(h - 1 - y) * pitch..].as_ptr();
                    let end = dst[y * stride + w * 4..].as_mut_ptr();
                    unsafe {
                        if let Some(table) = lut {
                            super::x64::oc_reverse_hdr(input, end, cols * 8, table.as_ptr());
                        } else {
                            super::x64::oc_reverse_bgra(input, end, cols * 4);
                        }
                    }
                }
            } else if let Some(table) = lut {
                // 8줄씩 연속해서 읽고 색을 바꾼 뒤 타일을 돌린다. 전체 화면 사본은 만들지 않는다.
                let mut tile = [0u8; 8 * 64 * 4];
                for x in (0..cols).step_by(8) {
                    for y in (0..rows).step_by(64) {
                        let count = (rows - y).min(64);
                        for k in 0..8 {
                            let sy = if quarter == 1 { w - 1 - x - k } else { x + k };
                            let row = &src[sy * pitch + y * 8..][..count * 8];
                            super::hdr(row, &mut tile[k * count * 4..][..count * 4], table);
                        }
                        let dy = if quarter == 1 { y } else { h - y - count };
                        let out = &mut dst[dy * stride + x * 4..];
                        // 타일 폭과 높이가 모두 8의 배수이고, 출력 8칸과 count줄이 남아 있다.
                        unsafe {
                            super::x64::transpose_tiles::<false>(
                                &tile,
                                out,
                                (count, 8),
                                (count * 4, stride),
                                (false, quarter == 3),
                            );
                        }
                    }
                }
            } else {
                // BGRA는 타일을 돌리는 동안 레지스터에서 바로 빨강·파랑과 알파를 바꾼다.
                unsafe {
                    super::x64::transpose_tiles::<true>(
                        src,
                        dst,
                        (h, w),
                        (pitch, stride),
                        (quarter == 1, quarter == 3),
                    );
                }
            }
        }
    });
    // 90도와 270도에서 남는 줄은 각각 화면 아래와 위에 있다. 180도에서 남는 칸은 왼쪽이다.
    for y in 0..h {
        let (start, end) = match quarter {
            1 if y < rows => (cols, w),
            2 => (0, w - cols),
            3 if y >= h - rows => (cols, w),
            _ => (0, w),
        };
        for x in start..end {
            let (sx, sy) = match quarter {
                1 => (y, w - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                _ => (h - 1 - y, x),
            };
            let s = &src[sy * pitch + sx * bpp..][..bpp];
            let d = &mut dst[y * stride + x * 4..][..4];
            if let Some(table) = lut {
                for c in 0..3 {
                    d[c] = table[u16::from_le_bytes([s[2 * c], s[2 * c + 1]]) as usize];
                }
                d[3] = 255;
            } else {
                d.copy_from_slice(&[s[2], s[1], s[0], 255]);
            }
        }
    }
    true
}
