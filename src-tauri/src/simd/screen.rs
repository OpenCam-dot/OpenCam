//! 모니터에서 받은 화면을 녹화에 쓸 방향과 색 순서로 바꾼다.
use super::prefix;

/// 돋보기에서 BGRA 한 칸을 불투명한 세 칸으로 늘린다.
pub fn lens_row(src: &[u8], dst: &mut [u8]) {
    assert!(src.len().is_multiple_of(4) && src.len().checked_mul(3) == Some(dst.len()));
    let n = prefix::<32>(src.len());
    avx2!({
        if n > 0 {
            // 32바이트를 읽고 출력에 96바이트를 쓴다.
            unsafe { super::x64::oc_lens(src.as_ptr(), dst.as_mut_ptr(), n) };
        }
    });
    for (p, out) in src[n..].as_chunks::<4>().0.iter().zip(dst[n * 3..].as_chunks_mut::<12>().0) {
        let cell = [p[0], p[1], p[2], 255];
        for d in out.as_chunks_mut::<4>().0 {
            d.copy_from_slice(&cell);
        }
    }
}

/// 픽셀을 섞지 않고 가로와 세로를 정확히 1/2, 1/3, 1/4로 줄인다.
pub fn reduce_pixels(src: &[u8], (sw, sh): (u32, u32), (w, h): (u32, u32)) -> Option<Vec<u8>> {
    let width = (w as usize).checked_mul(4)?;
    let n = prefix::<32>(width);
    let size = width.checked_mul(h as usize)?;
    // 큰 출력에서는 기존 크기 변경 함수보다 빨라지지 않는 경우가 있었다.
    if n == 0 || size == 0 || size > 1024 * 1024 {
        return None;
    }
    let k = sw / w;
    if !matches!(k, 2..=4) || w * k != sw || h.checked_mul(k)? != sh {
        return None;
    }
    let pitch = (sw as usize).checked_mul(4)?;
    if pitch.checked_mul(sh as usize)? != src.len() {
        return None;
    }
    let mut out = Vec::<u8>::with_capacity(size);
    let k = k as usize;
    // 각 사각형의 가운데 칸을 선택한다. 짝수 폭이면 오른쪽 아래 칸이다.
    let mid = k / 2;
    for lines in src.chunks_exact(pitch * k) {
        let row = &lines[mid * pitch..][..pitch];
        avx2!({
            // 한 줄의 앞 n × k바이트만 읽고, 확보한 공간에 n바이트를 남김없이 쓴다.
            // n은 출력 한 줄보다 길지 않고 전체 줄 수와 용량은 위에서 확인했다.
            unsafe {
                super::x64::oc_reduce(row.as_ptr(), out.spare_capacity_mut().as_mut_ptr().cast(), n, k);
                out.set_len(out.len() + n);
            }
        });
        for p in row[n * k..].chunks_exact(4 * k) {
            out.extend_from_slice(&p[mid * 4..][..4]);
        }
    }
    Some(out)
}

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

/// RGB를 PNG의 RGBA 또는 커서용 BGRA로 바꾼다.
pub fn unpack_rgb(src: &[u8], dst: &mut [u8], bgra: bool) {
    assert!(dst.len().is_multiple_of(4) && src.len() == dst.len() / 4 * 3);
    let n = prefix::<48>(src.len());
    avx2!({
        if n != 0 {
            // 입력 48바이트마다 출력에 64바이트를 확보했다.
            unsafe { super::x64::oc_unpack_rgb(src.as_ptr(), dst.as_mut_ptr(), n, bgra as u32) };
        }
    });
    let (r, b) = if bgra { (2, 0) } else { (0, 2) };
    for (p, d) in src[n..].as_chunks::<3>().0.iter().zip(dst[n / 3 * 4..].as_chunks_mut::<4>().0) {
        *d = [p[r], p[1], p[b], 255];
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
