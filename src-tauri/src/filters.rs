//! 필터 2차분: 배경 흐림, 색상 곡선, 색상 채널, 화이트밸런스, 노이즈 감소, 뽀샤시, 카툰, 판화,
//! 아스키 아트, 잔상 효과, 크로마키, 지우개. 모두 RGBA 한 장을 제자리에서 바꾼다(잔상 효과만 프레임 사이).

use crate::effects::{Region, Rgb, box_blur, clamp8, luma};
use crate::simd::{Mix, mix};

/// 배경 흐림: 타원 안은 또렷하고 밖으로 갈수록 흐리게. 위치·크기는 프레임에 대한 %
#[allow(clippy::too_many_arguments)]
pub fn iris_blur(px: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, rx: f32, ry: f32, radius: u32, feather: f32) {
    let mut soft = px.to_vec();
    box_blur(&mut soft, w, h, radius.clamp(1, 100), 3);
    let (cx, cy) = (w as f32 * cx / 100.0, h as f32 * cy / 100.0);
    let (rx, ry) = ((w as f32 * rx / 100.0).max(1.0), (h as f32 * ry / 100.0).max(1.0));
    let f = (feather / 100.0).max(0.01);
    let width = ((1. + f) - 1.0).max(1e-6);
    crate::effects::radial_mask(px, Some(&soft), w, h, (cx, cy), (rx, ry), crate::simd::Shade::Iris(width));
}

/// 색상 곡선: (0,0) (64,어두운 곳) (128,중간) (192,밝은 곳) (255,255)을 지나는 부드러운 곡선.
/// 넘치지 않게 단조 3차 보간(PCHIP)을 쓴다.
pub fn curve_lut(shadows: f32, midtones: f32, highlights: f32) -> [u8; 256] {
    let xs = [0.0f32, 64.0, 128.0, 192.0, 255.0];
    let ys = [0.0f32, shadows.clamp(0.0, 255.0), midtones.clamp(0.0, 255.0), highlights.clamp(0.0, 255.0), 255.0];
    let n = xs.len();
    let d: Vec<f32> = (0..n - 1).map(|i| (ys[i + 1] - ys[i]) / (xs[i + 1] - xs[i])).collect();
    let mut m = vec![0.0f32; n];
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for i in 1..n - 1 {
        m[i] = if d[i - 1] * d[i] <= 0.0 { 0.0 } else { 2.0 / (1.0 / d[i - 1] + 1.0 / d[i]) };
    }
    let mut lut = [0u8; 256];
    for (v, out) in lut.iter_mut().enumerate() {
        let x = v as f32;
        let i = (0..n - 1).find(|&i| x <= xs[i + 1]).unwrap_or(n - 2);
        let hgt = xs[i + 1] - xs[i];
        let t = (x - xs[i]) / hgt;
        let (t2, t3) = (t * t, t * t * t);
        let y = (2.0 * t3 - 3.0 * t2 + 1.0) * ys[i]
            + (t3 - 2.0 * t2 + t) * hgt * m[i]
            + (-2.0 * t3 + 3.0 * t2) * ys[i + 1]
            + (t3 - t2) * hgt * m[i + 1];
        *out = clamp8(y);
    }
    lut
}

pub fn apply_curve(px: &mut [u8], lut: &[u8; 256]) {
    crate::simd::table(px, &[*lut; 3]);
}

/// 색상 채널: 밝기와 빨강·녹색·파랑을 따로 (-100 ~ 100)
pub fn channels(px: &mut [u8], brightness: f32, rgb: [f32; 3]) {
    let b = brightness.clamp(-100.0, 100.0) * 2.55;
    let k = rgb.map(|v| 1.0 + v.clamp(-100.0, 100.0) / 100.0);
    let lut = k.map(|gain| std::array::from_fn(|v| clamp8(v as f32 * gain + b)));
    crate::simd::table(px, &lut);
}

/// 화이트밸런스. reference가 있으면 그 색이 흰색이 되게, 없으면 전체 평균이 회색이 되게(자동)
pub fn white_balance(px: &mut [u8], reference: Option<Rgb>) {
    let gains = match reference {
        Some([r, g, b]) => [r, g, b].map(|v| 255.0 / (v.max(1) as f32)),
        None => {
            let [r, g, b, count] = crate::simd::sum(px, crate::simd::Weight::Visible);
            if count == 0 {
                return;
            }
            let avg = [r, g, b].map(|s| (s as f64 / count as f64) as f32);
            let gray = (avg[0] + avg[1] + avg[2]) / 3.0;
            avg.map(|a| (gray / a.max(1.0)).clamp(0.5, 2.0))
        }
    };
    let lut = gains.map(|gain| std::array::from_fn(|v| clamp8(v as f32 * gain)));
    crate::simd::table(px, &lut);
}

/// 노이즈 감소: 3×3 가운데값(median)을 strength번
pub fn denoise(px: &mut [u8], w: u32, h: u32, strength: u32) {
    let mut src = px.to_vec();
    for pass in 0..strength.clamp(1, 3) {
        if pass > 0 {
            src.copy_from_slice(px);
        }
        crate::simd::median(&src, px, w as usize, h as usize);
    }
}

/// 뽀샤시: 흐린 사본을 섞는다. shiny(화사하게)면 밝게 빛나게(스크린 합성), 아니면 부드럽게
pub fn bloom(px: &mut [u8], w: u32, h: u32, radius: u32, amount: f32, shiny: bool) {
    let a = amount.clamp(0.0, 100.0) / 100.0;
    let mut soft = px.to_vec();
    box_blur(&mut soft, w, h, radius.clamp(1, 60), 3);
    mix(px, Mix::Bloom(&soft, shiny), a);
}

/// 카툰: 색을 몇 단계로 줄이고 윤곽선을 검게
pub fn cartoon(px: &mut [u8], w: u32, h: u32, edges: f32, levels: u32) {
    let lum = crate::simd::luminance(px);
    denoise(px, w, h, 1);
    let lv = levels.clamp(2, 16) as f32;
    let step = 255.0 / (lv - 1.0);
    let lut = std::array::from_fn(|v| clamp8((v as f32 / step).round() * step));
    apply_curve(px, &lut);
    // 윤곽 세기가 이 값을 넘으면 선 (edges가 클수록 선이 많다)
    let thr = 255.0 * (1.0 - edges.clamp(0.0, 100.0) / 100.0).max(0.05);
    crate::simd::outline(&lum, px, w as usize, h as usize, thr);
}

/// 판화: 밝기가 threshold(0 ~ 100%)를 넘으면 흰색, 아니면 검정
pub fn print(px: &mut [u8], threshold: f32) {
    let t = threshold.clamp(0.0, 100.0) * 2.55;
    crate::simd::grayscale(px, Some(t));
}

/// 아스키 아트용 5×7 글자 (어두운 것부터 밝은 것 순서)
const ASCII_GLYPHS: [[u8; 7]; 10] = [
    [0, 0, 0, 0, 0, 0, 0],                                           // ' '
    [0, 0, 0, 0, 0, 0, 0b00100],                                     // '.'
    [0, 0, 0b00100, 0, 0, 0b00100, 0],                               // ':'
    [0, 0, 0, 0b01110, 0, 0, 0],                                     // '-'
    [0, 0, 0b11111, 0, 0b11111, 0, 0],                               // '='
    [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],             // '+'
    [0, 0b10101, 0b01110, 0b11111, 0b01110, 0b10101, 0],             // '*'
    [0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010], // '#'
    [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011], // '%'
    [0b01110, 0b10001, 0b10111, 0b10101, 0b10111, 0b10000, 0b01111], // '@'
];

/// 글자 10개의 가로줄을 셀 너비에 맞춰 둔다. 마지막 한 줄은 글자 위아래의 빈칸이다.
fn glyph_rows(width: usize) -> Vec<u8> {
    let mut rows = vec![0; (ASCII_GLYPHS.len() * 7 + 1) * width];
    for x in 0..width {
        let gx = ((x as f32 + 0.5) / width as f32 * 7.0 - 1.0).floor();
        if (0.0..5.0).contains(&gx) {
            for (i, &bits) in ASCII_GLYPHS.iter().flatten().enumerate() {
                if bits & (0b10000 >> gx as u32) != 0 {
                    rows[i * width + x] = 255;
                }
            }
        }
    }
    rows
}

/// 아스키 아트: cell 크기 칸마다 밝기에 맞는 글자를 그린다. color면 글자를 그 칸의 평균 색으로
pub fn ascii(px: &mut [u8], w: u32, h: u32, cell: u32, color: bool) {
    let cell = cell.clamp(4, 64);
    let full = glyph_rows(cell as usize);
    let last = glyph_rows((w % cell) as usize);
    for by in (0..h).step_by(cell as usize) {
        let y1 = (by + cell).min(h);
        let mut lines = [0i32; 64];
        for y in by..y1 {
            lines[(y - by) as usize] = (((y - by) as f32 + 0.5) / (y1 - by) as f32 * 9.0 - 1.0).floor() as i32;
        }
        for bx in (0..w).step_by(cell as usize) {
            let x1 = (bx + cell).min(w);
            let width = (x1 - bx) as usize;
            let rows = if x1 - bx == cell { &full } else { &last };
            // 칸끼리 겹치지 않으므로 이 칸의 평균을 구한 뒤 바로 덮어써도 된다.
            let [r, g, b, n] = crate::simd::cell_sum(
                &px[((by * w + bx) * 4) as usize..],
                w as usize * 4,
                width,
                (y1 - by) as usize,
                crate::simd::Weight::All,
            );
            let avg = [r, g, b].map(|s| (s / n.max(1)) as u8);
            let l = luma(&[avg[0], avg[1], avg[2], 255]);
            let index = ((l / 256.0) * 10.0) as usize;
            let ink = if color { avg } else { [255, 255, 255] };
            for y in by..y1 {
                let line = lines[(y - by) as usize];
                let i = if (0..7).contains(&line) { index * 7 + line as usize } else { ASCII_GLYPHS.len() * 7 };
                let row = &mut px[((y * w + bx) * 4) as usize..][..width * 4];
                crate::simd::glyph_row(row, &rows[i * width..][..width], ink);
            }
        }
    }
}

/// 잔상 효과: 앞 프레임(이미 잔상이 섞인 것)을 strength만큼 남긴다
pub fn afterimage(px: &mut [u8], prev: &[u8], strength: f32) {
    if prev.len() != px.len() {
        return;
    }
    let s = strength.clamp(0.0, 95.0) / 100.0;
    mix(px, Mix::Trail(prev), s);
}

/// 크로마키: key 색과 range(%) 안의 색을 투명하게(또는 replace 색으로).
/// adjacent면 가장자리에서 이어진 부분만 (그림 속 같은 색은 남긴다)
pub fn chroma_key(px: &mut [u8], w: u32, h: u32, key: Rgb, range: f32, adjacent: bool, replace: Option<Rgb>) {
    let r = (range.clamp(0.0, 100.0) / 100.0 * 441.7).max(1.0);
    if !adjacent {
        return crate::simd::chroma(px, key, r, replace);
    }
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 {
        return;
    }
    let mut pending = crate::simd::key_mask(px, key, r);
    // 한 줄에서 이어지는 구간을 통째로 처리한다. 그 구간과 맞닿은 위아래만 다음에 검사한다.
    let mut queue = std::collections::VecDeque::new();
    let mut visit = |y: usize, from: usize, to: usize, queue: &mut std::collections::VecDeque<_>| {
        let row = &mut pending[y * w..][..w];
        let mut x = from;
        while x < to {
            if row[x] == 0 {
                x += 1;
                continue;
            }
            let mut left = x;
            while left > 0 && row[left - 1] != 0 {
                left -= 1;
            }
            while x < w && row[x] != 0 {
                x += 1;
            }
            row[left..x].fill(0);
            let pixels = &mut px[(y * w + left) * 4..(y * w + x) * 4];
            if let Some([r, g, b]) = replace {
                crate::simd::fill(pixels, [r, g, b, 255]);
            } else {
                for p in pixels.as_chunks_mut::<4>().0 {
                    p[3] = 0;
                }
            }
            queue.push_back((y, left, x));
        }
    };
    for y in 0..h {
        if y == 0 || y + 1 == h {
            visit(y, 0, w, &mut queue);
        } else {
            visit(y, 0, 1, &mut queue);
            visit(y, w - 1, w, &mut queue);
        }
    }
    while let Some((y, start, end)) = queue.pop_front() {
        if y > 0 {
            visit(y - 1, start, end, &mut queue);
        }
        if y + 1 < h {
            visit(y + 1, start, end, &mut queue);
        }
    }
}

/// 지우개: 영역 안을 둘레 색으로 채운다 (가장자리부터 안쪽으로 이웃 평균을 번지게)
pub fn eraser(px: &mut [u8], w: u32, h: u32, region: Region) {
    let (wi, hi) = (w as i32, h as i32);
    let (x0, y0) = (region.x.max(0), region.y.max(0));
    let (x1, y1) = (region.x.saturating_add(region.w).min(wi), region.y.saturating_add(region.h).min(hi));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    // 사각형과 타원 모두 줄마다 지울 범위가 한 구간이다. 두 번 부드럽게 할 때도 같은 구간을 쓴다.
    let spans: Vec<_> =
        (y0..y1).filter_map(|y| region.row_span(y, wi).map(|(a, b)| (y as usize, a as usize..b as usize))).collect();
    let pitch = w as usize * 4;
    // 방금 칠한 색은 다음 겹부터 읽어야 하므로 위쪽 줄의 원래 범위를 기억한다.
    let (w, h) = (w as usize, h as usize);
    let mut blank = vec![0..0; h];
    for (y, span) in &spans {
        blank[*y] = span.clone();
    }
    let mut rows = y0 as usize..y1 as usize;
    while !rows.is_empty() {
        let mut above = 0..0;
        let mut remaining = h..0;
        let mut changed = false;
        for y in rows {
            let span = blank[y].clone();
            if span.is_empty() {
                above = span;
                continue;
            }
            // 위아래 세 줄이 모두 비어 있는 구간에서 양옆 한 칸씩을 빼면 다음 겹만 남는다.
            // 화면 밖에는 참고할 색이 없어 그 방향으로는 줄이지 않는다.
            let around = y.saturating_sub(1)..(y + 2).min(h);
            let before = |v: usize| if v < y { &above } else { &blank[v] };
            let mut inner = span.clone();
            for v in around.clone() {
                let near = before(v);
                inner.start = inner.start.max(near.start);
                inner.end = inner.end.min(near.end);
            }
            inner.start += usize::from(inner.start > 0);
            inner.end = inner.end.saturating_sub(usize::from(inner.end < w));
            if inner.is_empty() {
                inner = span.start..span.start;
            } else {
                remaining.start = remaining.start.min(y);
                remaining.end = y + 1;
            }
            changed |= inner != span;
            // 한쪽 줄만 모두 채워져 있으면 양 끝을 뺀 부분은 한 번에 계산한다.
            let mut done = inner.clone();
            if span.len() >= 6 && inner.is_empty() && y > 0 && y + 1 < h {
                let below = &blank[y + 1];
                let covers = |r: &std::ops::Range<usize>| r.start <= span.start && r.end >= span.end;
                let top = above.is_empty() && covers(below);
                if top || (below.is_empty() && covers(&above)) {
                    let (a, b) = px.split_at_mut(if top { y * pitch } else { (y + 1) * pitch });
                    let offset = a.len() - pitch;
                    let a = &mut a[offset..];
                    let (src, dst) = if top { (a, b) } else { (b, a) };
                    done = span.start + 1..span.end - 1;
                    crate::simd::spread_row(&src[4 * span.start..4 * span.end], &mut dst[4 * done.start..4 * done.end]);
                }
            }
            for x in (span.start..done.start).chain(done.end..span.end) {
                let mut sum = [0u32; 4];
                let mut count = 0;
                for v in around.clone() {
                    for u in x.saturating_sub(1)..(x + 2).min(w) {
                        if !before(v).contains(&u) {
                            let i = (v * w + u) * 4;
                            for c in 0..4 {
                                sum[c] += u32::from(px[i + c]);
                            }
                            count += 1;
                        }
                    }
                }
                let i = (y * w + x) * 4;
                px[i..i + 4].copy_from_slice(&sum.map(|s| (s / count) as u8));
            }
            above = span;
            blank[y] = inner;
        }
        if !changed {
            break; // 화면 전체를 지우면 가져올 색이 없다.
        }
        rows = remaining;
    }
    // 매번 지운 곳과 그 위아래 한 줄만 복사한다.
    let first = y0.saturating_sub(1).max(0) as usize;
    let end = (y1 as usize + 1).min(h);
    let mut src = Vec::with_capacity((end - first) * pitch);
    for _ in 0..2 {
        src.clear();
        src.extend_from_slice(&px[first * pitch..end * pitch]);
        let row = |y: usize| &src[(y - first) * pitch..][..pitch];
        for (y, span) in &spans {
            let rows = [row(y.saturating_sub(1)), row(*y), row((y + 1).min(end - 1))];
            crate::simd::smooth_row(rows, &mut px[y * pitch..][..pitch], span.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        (0..w * h).flat_map(|_| rgba).collect()
    }

    #[test]
    fn curve_identity_and_monotone() {
        let lut = curve_lut(64.0, 128.0, 192.0);
        assert!(lut.iter().enumerate().all(|(i, &v)| (v as i32 - i as i32).abs() <= 1));
        let lut = curve_lut(100.0, 180.0, 230.0); // 밝게
        assert!(lut.windows(2).all(|w| w[1] >= w[0]));
        assert!(lut[128] > 170);
    }

    #[test]
    fn white_balance_reference_and_auto() {
        let mut p = img(1, 1, [200, 220, 250, 255]);
        white_balance(&mut p, Some([200, 220, 250]));
        assert_eq!(&p[..3], &[255, 255, 255]);
        // 파랗게 치우친 그림은 자동으로 회색 쪽으로
        let mut p = img(2, 2, [80, 100, 160, 255]);
        white_balance(&mut p, None);
        assert!((p[0] as i32 - p[2] as i32).abs() < 10);
    }

    #[test]
    fn denoise_removes_speck() {
        let mut p = img(5, 5, [100, 100, 100, 255]);
        p[(2 * 5 + 2) * 4] = 255; // 가운데 점 하나
        denoise(&mut p, 5, 5, 1);
        assert_eq!(p[(2 * 5 + 2) * 4], 100);
    }

    #[test]
    fn chroma_key_adjacent_only() {
        // 초록 배경, 가운데에 빨강, 빨강 안에 초록 점 하나 → 인접만이면 그 점은 남는다
        let mut p = img(5, 5, [0, 255, 0, 255]);
        for y in 1..4 {
            for x in 1..4 {
                p[((y * 5 + x) * 4) as usize..][..3].copy_from_slice(&[255, 0, 0]);
            }
        }
        p[(2 * 5 + 2) * 4..][..3].copy_from_slice(&[0, 255, 0]);
        let mut a = p.clone();
        chroma_key(&mut a, 5, 5, [0, 255, 0], 10.0, true, None);
        assert_eq!(a[3], 0); // 배경은 투명
        assert_eq!(a[(2 * 5 + 2) * 4 + 3], 255); // 갇힌 초록 점은 그대로
        chroma_key(&mut p, 5, 5, [0, 255, 0], 10.0, false, Some([9, 9, 9]));
        assert_eq!(&p[(2 * 5 + 2) * 4..][..4], &[9, 9, 9, 255]);
    }

    #[test]
    fn eraser_fills_from_border() {
        let mut p = img(6, 6, [50, 60, 70, 255]);
        p[(3 * 6 + 3) * 4..][..3].copy_from_slice(&[255, 0, 0]); // 지울 빨간 점
        eraser(&mut p, 6, 6, Region { x: 2, y: 2, w: 3, h: 3, ellipse: false });
        assert_eq!(&p[(3 * 6 + 3) * 4..][..3], &[50, 60, 70]);
    }

    #[test]
    fn print_ascii_cartoon_run() {
        let mut p: Vec<u8> = (0..64u32).flat_map(|i| [(i * 4) as u8, (i * 4) as u8, (i * 4) as u8, 255]).collect();
        let base = p.clone();
        print(&mut p, 50.0);
        assert!(p.chunks_exact(4).all(|c| c[0] == 0 || c[0] == 255));
        let mut a = base.clone();
        ascii(&mut a, 8, 8, 8, false);
        assert!(a.chunks_exact(4).any(|c| c[0] == 255)); // 밝은 칸에는 글자가 있다
        let mut c = base.clone();
        cartoon(&mut c, 8, 8, 50.0, 4);
        let mut s = base.clone();
        bloom(&mut s, 8, 8, 2, 50.0, true);
        assert!(s.chunks_exact(4).zip(base.chunks_exact(4)).all(|(a, b)| a[0] >= b[0]));
        let mut i = base;
        iris_blur(&mut i, 8, 8, 50.0, 50.0, 20.0, 20.0, 2, 30.0);
    }
}
