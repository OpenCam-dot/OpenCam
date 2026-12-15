//! 확대·축소·회전은 먼저 가로로 섞고 그 두 줄을 세로로 섞는다. 중간 결과는 반올림하지 않는다.
use super::{alpha::composite_pixel, prefix};

type Pixel = [f32; 4];

/// 픽셀 가운데를 기준으로 이웃 두 칸과 오른쪽(아래쪽) 칸의 비율을 구한다.
/// 그림 안에서는 가장자리를 늘려 쓰고, 그림 밖은 투명하게 둔다.
fn neighbors(pos: f32, size: usize, nearest: bool) -> Option<(usize, usize, f32)> {
    if !(0.0..size as f32).contains(&pos) {
        return None;
    }
    if nearest {
        return Some((pos as usize, pos as usize, 0.0));
    }
    let x = pos - 0.5;
    let left = x.floor() as isize;
    Some((left.max(0) as usize, ((left + 1) as usize).min(size - 1), x - left as f32))
}

fn sample(p: &[u8; 4]) -> Pixel {
    // 먼저 알파를 곱해야 투명 픽셀에 남은 색이 테두리로 번지지 않는다.
    let a = p[3] as f32 / 255.;
    [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, a]
}

fn between(a: Pixel, b: Pixel, t: f32) -> Pixel {
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

/// 가로 위치는 모든 줄이 공유한다. 그림 밖은 0번 칸을 읽고 음수 비율로 표시해 투명하게 만든다.
#[repr(C)]
pub(super) struct Column {
    left: u32,
    right: u32,
    t: f32,
}

const _: () = assert!(size_of::<Column>() == 12);

#[test]
fn scale_line_preserves_every_alpha_bit() {
    for a in 0..=255 {
        let a = a as f32;
        let divided = a / 255.;
        let split = a * (1. / 256.) + a * (1. / 65280.);
        assert_eq!(divided.to_bits(), split.to_bits());
    }
    avx2!({
        let src: Vec<_> = (0..=255).map(|a| [23, 117, 255, a]).collect();
        let cols: Vec<_> = (0..256).map(|i| Column { left: i, right: i, t: 0. }).collect();
        let mut out = vec![[0.; 4]; cols.len()];
        // 모든 열이 원본 안에 있고 두 픽셀 단위로 맞는다.
        unsafe { super::x64::oc_scale_line(src.as_ptr(), cols.as_ptr(), out.as_mut_ptr(), cols.len()) };
        for (p, got) in src.iter().zip(out) {
            assert_eq!(sample(p).map(f32::to_bits), got.map(f32::to_bits));
        }
    });
}

/// 가로 계산이 끝난 두 줄에서 세로 위치에 맞는 색을 구해 곧바로 바탕에 덮는다.
fn draw_row(top: &[Pixel], bottom: &[Pixel], dst: &mut [u8], ty: f32, opacity: f32) {
    let count = dst.len() / 4;
    assert_eq!(top.len(), count);
    assert_eq!(bottom.len(), count);
    let n = prefix::<2>(count);
    avx2!({
        if n > 0 {
            // 두 입력에서 각 n개 픽셀(픽셀당 실수 4개)을 읽고 출력에 n × 4바이트만 쓴다.
            unsafe { super::x64::oc_overlay_rows(top.as_ptr(), dst.as_mut_ptr(), n * 4, bottom.as_ptr(), ty, opacity) };
        }
    });
    for (i, d) in dst[n * 4..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let p = between(top[n + i], bottom[n + i], ty);
        composite_pixel(p, d, opacity);
    }
}

/// 회전이 없을 때는 같은 원본 줄을 여러 번 확대해도 가로 보간은 한 번만 한다.
pub fn scale_overlay(
    src: &[u8],
    (sw, sh): (u32, u32),
    dst: &mut [u8],
    (fw, fh): (u32, u32),
    (cx, cy): (f32, f32),
    scale: f32,
    opacity: f32,
) {
    let (sw, sh, fw, fh) = (sw as usize, sh as usize, fw as usize, fh as usize);
    let (pixels, tail) = src.as_chunks::<4>();
    assert!(tail.is_empty() && sw.checked_mul(sh) == Some(pixels.len()));
    assert_eq!(fw.checked_mul(fh).and_then(|n| n.checked_mul(4)), Some(dst.len()));
    let bounds = |center: f32, size: usize, frame: usize| {
        let half = size as f32 * scale / 2.;
        ((center - half).floor() as usize)..((center + half).ceil() as usize).min(frame)
    };
    let xs = bounds(cx, sw, fw);
    let ys = bounds(cy, sh, fh);
    if pixels.is_empty() || xs.is_empty() || ys.is_empty() {
        return;
    }
    // 원래 크기에 아주 가까우면 기존 편집기처럼 한 칸만 읽는다.
    let nearest = (scale - 1.0).abs() < 1e-4;
    let axis = |i: usize, center: f32, size: usize| {
        neighbors((i as f32 + 0.5 - center) / scale + size as f32 / 2., size, nearest)
    };
    // 긴 파노라마도 작업 공간을 두 줄의 일부로 제한한다.
    const BLOCK: usize = 1024;
    let width = xs.len().min(BLOCK);
    let mut top = vec![[0.; 4]; width];
    let mut bottom = top.clone();
    let mut cols = Vec::with_capacity(width);
    for x in xs.clone().step_by(BLOCK) {
        let end = (x + width).min(xs.end);
        cols.clear();
        cols.extend((x..end).map(|i| {
            let (l, r, t) = axis(i, cx, sw).unwrap_or((0, 0, -1.));
            // 인덱스를 줄마다 다시 검사하지 않아도 되도록 여기서 확인한다.
            assert!(l < sw && r < sw);
            Column { left: l as u32, right: r as u32, t }
        }));
        let pairs = prefix::<2>(cols.len());
        let horizontal = |out: &mut [Pixel], row: usize| {
            let src = &pixels[row * sw..][..sw];
            avx2!({
                if pairs > 0 {
                    // 열 번호는 위에서 검사했다. 두 칸씩 읽고 결과는 두 픽셀(실수 8개)이다.
                    unsafe { super::x64::oc_scale_line(src.as_ptr(), cols.as_ptr(), out.as_mut_ptr(), pairs) };
                }
            });
            for (p, col) in out[pairs..].iter_mut().zip(&cols[pairs..]) {
                *p = if col.t < 0. {
                    [0.; 4]
                } else {
                    between(sample(&src[col.left as usize]), sample(&src[col.right as usize]), col.t)
                };
            }
        };
        let (mut top_y, mut bottom_y) = (None, None);
        for y in ys.clone() {
            let Some((a, b, ty)) = axis(y, cy, sh) else { continue };
            if bottom_y == Some(a) {
                std::mem::swap(&mut top, &mut bottom);
                std::mem::swap(&mut top_y, &mut bottom_y);
            }
            if top_y != Some(a) {
                horizontal(&mut top, a);
                top_y = Some(a);
            }
            if a != b && bottom_y != Some(b) {
                horizontal(&mut bottom, b);
                bottom_y = Some(b);
            }
            let lower = if a == b { &top } else { &bottom };
            let row = &mut dst[(y * fw + x) * 4..(y * fw + end) * 4];
            draw_row(&top[..cols.len()], &lower[..cols.len()], row, ty, opacity);
        }
    }
}

/// 회전하면 이웃 네 칸이 픽셀마다 다르다. 왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래 순서다.
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub(super) struct Quad {
    corners: [[u8; 4]; 4],
    tx: f32,
    ty: f32,
}

const _: () = assert!(size_of::<Quad>() == 24 && std::mem::offset_of!(Quad, tx) == 16);

fn draw_quads(src: &[Quad], dst: &mut [u8], opacity: f32) {
    assert_eq!(src.len().checked_mul(4), Some(dst.len()));
    let n = prefix::<2>(src.len());
    avx2!({
        if n > 0 {
            // 각 쌍마다 연속된 입력 48바이트와 출력 8바이트 안에서만 읽고 쓴다.
            unsafe { super::x64::oc_overlay_quads(src.as_ptr(), dst.as_mut_ptr(), n * 4, opacity) };
        }
    });
    for (q, pixel) in src[n..].iter().zip(dst[n * 4..].as_chunks_mut::<4>().0) {
        let [a, b, c, d] = q.corners.map(|p| sample(&p));
        let p = between(between(a, b, q.tx), between(c, d, q.tx), q.ty);
        composite_pixel(p, pixel, opacity);
    }
}

/// 시계 방향으로 돌린 그림의 바깥 상자에서 원본 좌표를 거꾸로 찾는다.
#[allow(clippy::too_many_arguments)]
pub fn rotate_overlay(
    src: &[u8],
    (sw, sh): (u32, u32),
    dst: &mut [u8],
    (fw, fh): (u32, u32),
    (cx, cy): (f32, f32),
    scale: f32,
    angle: f32,
    opacity: f32,
) {
    let (sw, sh, fw, fh) = (sw as usize, sh as usize, fw as usize, fh as usize);
    let (pixels, tail) = src.as_chunks::<4>();
    assert!(tail.is_empty() && sw.checked_mul(sh) == Some(pixels.len()));
    assert_eq!(fw.checked_mul(fh).and_then(|n| n.checked_mul(4)), Some(dst.len()));
    let (sin, cos) = angle.sin_cos();
    let (hw0, hh0) = (sw as f32 * scale / 2., sh as f32 * scale / 2.);
    let (hw, hh) = (hw0 * cos.abs() + hh0 * sin.abs(), hw0 * sin.abs() + hh0 * cos.abs());
    let (x0, y0) = ((cx - hw).floor() as usize, (cy - hh).floor() as usize);
    let (x1, y1) = (((cx + hw).ceil() as usize).min(fw), ((cy + hh).ceil() as usize).min(fh));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let mut block = [Quad::default(); 128];
    // 두 변을 f32로 정확히 표현하고, 모든 픽셀 번호가 부호 있는 32비트에 들어갈 때만 묶어서 읽는다.
    let small = !pixels.is_empty()
        && fw <= i32::MAX as usize
        && sw <= 1 << 24
        && sh <= 1 << 24
        && pixels.len() <= i32::MAX as usize;
    for y in y0..y1 {
        let dy = y as f32 + 0.5 - cy;
        for start in (x0..x1).step_by(block.len()) {
            let count = (x1 - start).min(block.len());
            let mut first = count;
            let mut end = 0;
            let n = if small { prefix::<8>(count) } else { 0 };
            avx2!({
                let params = [cx, cos, sin * dy, -sin, cos * dy, scale, sw as f32, sh as f32, 0.5];
                // 가로·세로를 각각 원본 안으로 제한한 뒤 네 곳을 읽는다. 출력은 8칸씩이다.
                if n > 0 && unsafe { super::x64::rotation_points(start as i32, &params, pixels, &mut block[..n]) } {
                    first = 0;
                    end = n;
                }
            });
            for (i, q) in block[..count].iter_mut().enumerate().skip(n) {
                let dx = (start + i) as f32 + 0.5 - cx;
                let sx = (cos * dx + sin * dy) / scale + sw as f32 / 2.;
                let sy = (-sin * dx + cos * dy) / scale + sh as f32 / 2.;
                let (Some((l, r, tx)), Some((t, b, ty))) = (neighbors(sx, sw, false), neighbors(sy, sh, false)) else {
                    *q = Quad::default();
                    continue;
                };
                let corners = [pixels[t * sw + l], pixels[t * sw + r], pixels[b * sw + l], pixels[b * sw + r]];
                *q = Quad { corners, tx, ty };
                first = first.min(i);
                end = i + 1;
            }
            if first < end {
                let offset = y * fw + start;
                draw_quads(&block[first..end], &mut dst[(offset + first) * 4..(offset + end) * 4], opacity);
            }
        }
    }
}
