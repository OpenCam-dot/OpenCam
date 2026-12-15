//! 새 빈 영상, 콜라주 (여러 움짤을 한 화면에 칸으로 나눠 함께 재생).
//! 기본값: 선 폭 10, 가장자리 여백 0, 둥글기 0, 선 색·배경 흰색, 테두리 안 그림.

use crate::effects::{Rgb, round_corners};
use crate::frame::Frame;
use crate::import::{Fit, fit_rgba};
use anyhow::{Result, bail};
use rayon::prelude::*;
use serde::Deserialize;

/// 빈(한 색) 영상. fps마다 한 장, 총 sec초.
pub fn blank(w: u32, h: u32, fps: f32, sec: f32, rgba: [u8; 4]) -> Result<Vec<Frame>> {
    let (w, h) = (w.clamp(1, 8192), h.clamp(1, 8192));
    let fps = fps.clamp(1.0, 60.0);
    let n = ((sec.max(0.01) * fps).round() as u64).clamp(1, 36_000);
    let px: Vec<u8> = rgba.repeat((w * h) as usize);
    let base = Frame::from_rgba(w, h, &px, 0);
    let stamp = |k: u64| (k as f64 * 1000.0 / fps as f64).round() as u32;
    // 픽셀은 한 번만 압축해 두고 모든 프레임이 같이 쓴다
    Ok((0..n).map(|k| base.duplicate().with_delay((stamp(k + 1) - stamp(k)).max(10))).collect())
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum PlayMode {
    /// 짧은 영상은 마지막 장면에서 멈춰 있다
    Hold,
    /// 짧은 영상은 가장 긴 영상이 끝날 때까지 반복
    Repeat,
    /// 모든 영상을 가장 긴 영상 길이에 맞춰 늘린다 (재생 시간 동기화)
    Sync,
    /// 한 칸씩 차례로 재생 (나머지 칸은 멈춰 있음)
    Sequence,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CollageOptions {
    pub cols: u32,
    pub rows: u32,
    pub width: u32,
    pub height: u32,
    /// 바깥 여백
    pub margin: u32,
    /// 칸 사이 선 폭
    pub gap: u32,
    /// 칸 모서리 둥글기 (픽셀)
    pub roundness: u32,
    /// 배경색과 불투명도(0 ~ 255)
    pub background: Rgb,
    pub background_alpha: u8,
    /// 테두리(칸 사이·바깥 선)를 선 색으로 칠한다
    pub draw_border: bool,
    pub border_color: Rgb,
    pub play: PlayMode,
}

/// 칸 위치들 (왼쪽 위부터 가로로)
fn cells(o: &CollageOptions) -> Vec<(u32, u32, u32, u32)> {
    let (cols, rows) = (o.cols.clamp(1, 10), o.rows.clamp(1, 10));
    let inner_w = o.width.saturating_sub(2 * o.margin + (cols - 1) * o.gap).max(cols);
    let inner_h = o.height.saturating_sub(2 * o.margin + (rows - 1) * o.gap).max(rows);
    let mut out = vec![];
    for r in 0..rows {
        for c in 0..cols {
            // 나머지 픽셀은 앞쪽 칸부터 1씩 나눠 준다
            let x0 = o.margin + c * o.gap + inner_w * c / cols;
            let x1 = o.margin + c * o.gap + inner_w * (c + 1) / cols;
            let y0 = o.margin + r * o.gap + inner_h * r / rows;
            let y1 = o.margin + r * o.gap + inner_h * (r + 1) / rows;
            out.push((x0, y0, x1 - x0, y1 - y0));
        }
    }
    out
}

/// 바탕: 배경 이미지(있으면) 또는 배경색, 테두리를 그리면 칸 바깥은 선 색
fn base_canvas(o: &CollageOptions, cells: &[(u32, u32, u32, u32)], bg_image: Option<&(u32, u32, Vec<u8>)>) -> Result<Vec<u8>> {
    let (w, h) = (o.width, o.height);
    let mut px = match bg_image {
        Some((bw, bh, img)) => fit_cover(*bw, *bh, img, w, h)?,
        None => {
            let [r, g, b] = o.background;
            [r, g, b, o.background_alpha].repeat((w * h) as usize)
        }
    };
    if o.draw_border && (o.gap != 0 || o.margin != 0) {
        let [r, g, b] = o.border_color;
        let line = [r, g, b, 255];
        let pitch = w as usize * 4;
        let mut end = 0;
        // cells는 왼쪽 위부터 한 줄씩 들어 있다. 칸 사이와 여백만 칠하면 화면 크기의 표시판이 필요 없다.
        for band in cells.chunks(o.cols.clamp(1, 10) as usize) {
            let (_, y, _, ch) = band[0];
            let start = y as usize * pitch;
            crate::simd::fill(&mut px[end..start], line);
            end = (y + ch) as usize * pitch;
            for row in px[start..end].chunks_exact_mut(pitch) {
                let mut left = 0;
                for &(x, _, cw, _) in band {
                    crate::simd::fill(&mut row[left..x as usize * 4], line);
                    left = (x + cw) as usize * 4;
                }
                crate::simd::fill(&mut row[left..], line);
            }
        }
        crate::simd::fill(&mut px[end..], line);
    }
    Ok(px)
}

/// 비율을 지키며 꽉 채우고 넘치는 부분은 잘라낸다 (배경 이미지용)
fn fit_cover(w: u32, h: u32, px: &[u8], tw: u32, th: u32) -> Result<Vec<u8>> {
    use fast_image_resize::{
        FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
        images::{Image, ImageRef},
    };
    if crate::frame::import_rgba_len(w, h) != Some(px.len()) {
        bail!("배경 그림 크기가 맞지 않습니다");
    }
    let s = (tw as f32 / w as f32).max(th as f32 / h as f32);
    let expanded = |size: u32, goal: u32| ((size as f32 * s).ceil() as u64).max(u64::from(goal));
    let (nw, nh) = (expanded(w, tw), expanded(h, th));
    // 평소에는 원래 방식대로 확대해야 가장자리의 반올림까지 이전과 같다.
    if nw * nh <= (crate::frame::MAX_FRAME_BYTES / 4) as u64 {
        let (nw, nh) = (nw as u32, nh as u32);
        let big = crate::project::resize_rgba(w, h, px, nw, nh, true);
        if (nw, nh) == (tw, th) {
            return Ok(big);
        }
        let (ox, oy) = ((nw - tw) / 2, (nh - th) / 2);
        let mut out = Vec::with_capacity((tw * th * 4) as usize);
        for y in 0..th {
            let start = (((oy + y) * nw + ox) * 4) as usize;
            out.extend_from_slice(&big[start..start + (tw * 4) as usize]);
        }
        return Ok(out);
    }
    // 가늘고 긴 그림을 먼저 확대하면 바로 버릴 여백만 수십 GB가 될 수 있다.
    // 확대 후 가운데를 잘라내던 위치를 원본 좌표로 환산해 필요한 부분만 만든다.
    let crop = |size: u32, goal: u32, full: u64| {
        let offset = (full - u64::from(goal)) / 2;
        let start = offset as f64 * f64::from(size) / full as f64;
        let len = f64::from(goal) * f64::from(size) / full as f64;
        (start, len.min(f64::from(size) - start))
    };
    let (left, width) = crop(w, tw, nw);
    let (top, height) = crop(h, th, nh);
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3)).crop(left, top, width, height);
    let src = ImageRef::new(w, h, px, PixelType::U8x4)?;
    let mut dst = Image::new(tw, th, PixelType::U8x4);
    Resizer::new().resize(&src, &mut dst, &options)?;
    Ok(dst.into_vec())
}

/// 칸에 비율을 지켜 넣는다. 모서리 둥글기는 칸이 아니라 실제로 보이는 그림에 준다
/// (칸과 비율이 달라 위아래·좌우가 비면 그 빈 곳은 투명).
fn fit_rounded(w: u32, h: u32, px: &[u8], cw: u32, ch: u32, radius: u32) -> Vec<u8> {
    if radius == 0 {
        return fit_rgba(w, h, px, cw, ch, Fit::Contain);
    }
    let s = (cw as f32 / w as f32).min(ch as f32 / h as f32);
    let (nw, nh) = (((w as f32 * s).round() as u32).clamp(1, cw), ((h as f32 * s).round() as u32).clamp(1, ch));
    let mut small = crate::project::resize_rgba(w, h, px, nw, nh, true);
    round_corners(&mut small, nw, nh, radius);
    fit_rgba(nw, nh, &small, cw, ch, Fit::Contain)
}

/// 칸 그림(cw×ch)을 바탕 위에 알파 합성
fn paste(dst: &mut [u8], dw: u32, src: &[u8], x: u32, y: u32, cw: u32, ch: u32) {
    let bytes = cw as usize * 4;
    for yy in 0..ch as usize {
        let s = yy * bytes;
        let d = ((y as usize + yy) * dw as usize + x as usize) * 4;
        crate::simd::over(&src[s..][..bytes], &mut dst[d..][..bytes]);
    }
}

/// 한 영상의 프레임 시작 시각들과 전체 길이.
/// 시각은 u64로 센다 (600초 프레임 7200장이면 u32를 넘는다)
fn starts(frames: &[Frame]) -> (Vec<u64>, u64) {
    let mut t = 0u64;
    let s = frames
        .iter()
        .map(|f| {
            let st = t;
            t += u64::from(f.delay_ms);
            st
        })
        .collect();
    (s, t.max(1))
}

/// 영상 안의 시각 local에 보이는 프레임 번호
fn index_at(st: &[u64], local: u64) -> usize {
    st.partition_point(|&s| s <= local).saturating_sub(1)
}

/// 다음 장면이 시작되는 시각만 칸마다 하나씩 담는다.
/// 짧은 움짤을 며칠짜리 영상에 맞춰 반복해도 모든 반복 시각을 미리 펼치지 않는다.
fn scenes<'a>(
    info: &'a [(Vec<u64>, u64)],
    offsets: &'a [u64],
    play: PlayMode,
    total: u64,
) -> impl Iterator<Item = (u64, u64)> + 'a {
    use std::{cmp::Reverse, collections::BinaryHeap};
    let mut next = BinaryHeap::new();
    for (i, &offset) in offsets.iter().enumerate() {
        next.push(Reverse((if play == PlayMode::Sequence { offset } else { 0 }, i, 0usize)));
    }
    let mut start = 0;
    std::iter::from_fn(move || {
        while let Some(Reverse((t, i, k))) = next.pop() {
            let (st, d) = &info[i];
            if let Some(&s) = st.get(k + 1) {
                let at = match play {
                    // 재생 위치를 구할 때 내림하므로 반대로 시작 시각을 구할 때는 올린다.
                    // 여기서도 내리면 아직 이전 장면을 가리켜 다음 장면이 빠진다.
                    PlayMode::Sync => (u128::from(s) * u128::from(total)).div_ceil(u128::from(*d)) as u64,
                    _ => t - st[k] + s,
                };
                if at < total {
                    next.push(Reverse((at, i, k + 1)));
                }
            } else if play == PlayMode::Repeat && st.len() > 1 {
                // 정지 그림은 반복해도 장면이 바뀌지 않는다.
                let at = t - st[k] + d;
                if at < total {
                    next.push(Reverse((at, i, 0)));
                }
            }
            // GIF는 10ms 단위라 너무 가까운 경계는 합친다.
            if t >= start + 10 {
                return Some((std::mem::replace(&mut start, t), t));
            }
        }
        (start < total).then(|| (std::mem::replace(&mut start, total), total))
    })
}

/// max_bytes: 결과가 쓸 수 있는 메모리(압축된 크기). 넘으면 만들지 않고 오류.
pub fn make(
    clips: &[Vec<Frame>],
    o: &CollageOptions,
    bg_image: Option<(u32, u32, Vec<u8>)>,
    max_bytes: usize,
) -> Result<Vec<Frame>> {
    let clips: Vec<&Vec<Frame>> = clips.iter().filter(|c| !c.is_empty()).collect();
    if clips.is_empty() {
        bail!("콜라주에 넣을 영상이 없습니다");
    }
    if o.width < 2 || o.height < 2 {
        bail!("캔버스가 너무 작습니다");
    }
    if o.width > 8192 || o.height > 8192 {
        bail!("콜라주 가로와 세로는 각각 8192픽셀까지 만들 수 있습니다");
    }
    // 여백·선 폭이 캔버스를 다 차지하면 칸이 캔버스 밖으로 나간다 (칸마다 최소 1픽셀)
    let fits = |size: u32, n: u32| {
        let n = u64::from(n.clamp(1, 10));
        2 * u64::from(o.margin) + (n - 1) * u64::from(o.gap) + n <= u64::from(size)
    };
    if !fits(o.width, o.cols) || !fits(o.height, o.rows) {
        bail!("가장자리 여백과 선 폭이 캔버스보다 커서 칸을 넣을 자리가 없습니다");
    }
    let cells = cells(o);
    let used = clips.len().min(cells.len());
    let base = base_canvas(o, &cells, bg_image.as_ref())?;

    // 영상마다 칸 크기에 맞춘 그림을 미리 만들어 둔다 (모서리 둥글기도 여기서).
    // 풀어 둔 채로 다 들고 있으면 긴 영상에서 메모리가 모자라므로 압축해 두고 붙일 때만 푼다.
    // 같은 그림을 함께 쓰는 프레임(멈춘 화면 등)은 한 번만 만든다.
    let fitted: Vec<Vec<Frame>> = (0..used)
        .into_par_iter()
        .map(|i| {
            let (_, _, cw, ch) = cells[i];
            let mut made: std::collections::HashMap<usize, Frame> = std::collections::HashMap::new();
            clips[i]
                .iter()
                .map(|f| {
                    made.entry(f.packed_key())
                        .or_insert_with(|| {
                            let px = fit_rounded(f.width, f.height, &f.rgba(), cw, ch, o.roundness);
                            Frame::from_rgba(cw, ch, &px, 0)
                        })
                        .clone()
                })
                .collect()
        })
        .collect();

    let info: Vec<(Vec<u64>, u64)> = clips[..used].iter().map(|c| starts(c)).collect();
    let longest = info.iter().map(|(_, d)| *d).max().unwrap_or(1);
    let offsets: Vec<u64> = info
        .iter()
        .scan(0u64, |acc, (_, d)| {
            let o = *acc;
            *acc += d;
            Some(o)
        })
        .collect();
    let total = if o.play == PlayMode::Sequence { info.iter().map(|(_, d)| d).sum() } else { longest };

    let frame_at = |i: usize, t: u64| -> usize {
        let (st, d) = &info[i];
        let local = match o.play {
            PlayMode::Hold => t.min(d - 1),
            PlayMode::Repeat => t % d,
            PlayMode::Sync => scale_time(t, *d, longest),
            PlayMode::Sequence => t.saturating_sub(offsets[i]).min(d - 1),
        };
        index_at(st, local)
    };

    // 결과가 메모리 한도를 넘으면 더 만들지 않는다 (짧은 영상을 긴 영상에 맞춰 반복하면 수만 장이 될 수 있다)
    let bytes = std::sync::atomic::AtomicUsize::new(0);
    let over = || bytes.load(std::sync::atomic::Ordering::Relaxed) > max_bytes;
    let mut out = Vec::new();
    let mut times = scenes(&info, &offsets, o.play, total);
    let batch_size = (crate::frame::MAX_FRAME_BYTES / base.len()).clamp(1, 128);
    let mut batch = Vec::with_capacity(batch_size);
    loop {
        batch.clear();
        batch.extend(times.by_ref().take(batch_size));
        if batch.is_empty() {
            break;
        }
        let frames: Vec<Frame> = batch
            .par_iter()
            .map(|&(t, end)| {
                if over() {
                    return None;
                }
                let mut px = base.clone();
                for i in 0..used {
                    let (x, y, cw, ch) = cells[i];
                    paste(&mut px, o.width, &fitted[i][frame_at(i, t)].rgba(), x, y, cw, ch);
                }
                let delay = u32::try_from((end - t).max(10)).unwrap_or(u32::MAX);
                let f = Frame::from_rgba(o.width, o.height, &px, delay);
                bytes.fetch_add(f.packed_bytes(), std::sync::atomic::Ordering::Relaxed);
                Some(f)
            })
            .while_some()
            .collect();
        if over() || frames.len() != batch.len() {
            bail!("콜라주가 편집 메모리 한도를 넘어 만들지 않았습니다. 캔버스 크기나 영상 길이를 줄이거나 설정에서 한도를 바꿔 주세요");
        }
        out.extend(frames);
    }
    Ok(out)
}

/// 재생 시간 동기화에서 시각을 늘이거나 줄인다: t × num / den.
/// 두 값이 다 크면 곱이 u64를 넘을 수 있어 u128로 계산한다 (t가 den보다 작아서 결과는 num보다 작다)
fn scale_time(t: u64, num: u64, den: u64) -> u64 {
    (u128::from(t) * u128::from(num) / u128::from(den)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(n: usize, delay: u32, v: u8) -> Vec<Frame> {
        (0..n).map(|i| Frame::from_rgba(2, 2, &[v, i as u8, 0, 255].repeat(4), delay)).collect()
    }

    fn opts(play: PlayMode) -> CollageOptions {
        CollageOptions {
            cols: 2,
            rows: 1,
            width: 10,
            height: 4,
            margin: 0,
            gap: 2,
            roundness: 0,
            background: [255, 255, 255],
            background_alpha: 255,
            draw_border: false,
            border_color: [0, 0, 0],
            play,
        }
    }

    #[test]
    fn rounded_corners_on_visible_picture_and_border() {
        // 넓은 그림(4x2)을 정사각형 칸(4x4)에 넣으면 위아래가 빈다. 둥글기는 그림의 모서리(1번째 줄)에 들어가야 한다.
        let px = fit_rounded(4, 2, &[200u8, 0, 0, 255].repeat(8), 4, 4, 1);
        assert_eq!(px[3], 0); // 빈 위쪽 줄은 투명
        assert!(px[(4 * 4) + 3] < 255); // 그림 첫 줄 왼쪽 끝(모서리)은 둥글게 깎임
        assert_eq!(px[(4 * 4) + 4 + 3], 255); // 그 옆은 그대로
        // 테두리를 그리면 칸 사이 선이 선 색
        let mut o = opts(PlayMode::Hold);
        o.draw_border = true;
        o.border_color = [0, 0, 255];
        let out = make(&[clip(1, 100, 9), clip(1, 100, 9)], &o, None, usize::MAX).unwrap();
        assert_eq!(&out[0].rgba()[4 * 4..4 * 4 + 3], &[0, 0, 255]);
    }

    #[test]
    fn cover_matches_the_center_of_the_resized_background() {
        for (w, h, tw, th) in [
            (5, 14, 7, 7),
            (17, 3, 6, 8),
            (41, 32, 30, 30),
            (32, 41, 30, 30),
            (13, 19, 13, 13),
            (11, 17, 29, 31),
        ] {
            let px: Vec<u8> = (0..w * h * 4).map(|i| (i * 97 + i / 3) as u8).collect();
            let s = (tw as f32 / w as f32).max(th as f32 / h as f32);
            let (nw, nh) = (((w as f32 * s).ceil() as u32).max(tw), ((h as f32 * s).ceil() as u32).max(th));
            let big = crate::project::resize_rgba(w, h, &px, nw, nh, true);
            let got = fit_cover(w, h, &px, tw, th).unwrap();
            for (y, row) in got.chunks_exact(tw as usize * 4).enumerate() {
                let start = (((nh - th) / 2 + y as u32) * nw + (nw - tw) / 2) as usize * 4;
                assert_eq!(row, &big[start..start + row.len()], "{w}×{h} → {tw}×{th} {y}번째 줄");
            }
        }
    }

    #[test]
    fn thin_background_only_needs_the_visible_area() {
        for (w, h) in [(8192, 1), (1, 8192)] {
            let mut src = [10, 80, 90, 255].repeat(8192);
            src[4090 * 4..4102 * 4].copy_from_slice(&[90, 60, 30, 255].repeat(12));
            let out = fit_cover(w, h, &src, 256, 256).unwrap();
            assert_eq!(out.len(), 256 * 256 * 4);
            assert!(out.as_chunks::<4>().0.iter().all(|&p| p == [90, 60, 30, 255]));
        }
    }

    #[test]
    fn repeating_a_still_does_not_split_a_long_scene() {
        let clips = [clip(1, 3_600_000, 10), clip(1, 100, 200)];
        let out = make(&clips, &opts(PlayMode::Repeat), None, 1024).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].delay_ms, 3_600_000);
        let mut options = opts(PlayMode::Repeat);
        options.width = u32::MAX;
        assert!(make(&clips, &options, None, usize::MAX).is_err());
    }

    #[test]
    fn long_repeats_stop_at_the_memory_limit_and_keep_frame_order_across_batches() {
        let short = clip(2, 10, 200);
        let options = opts(PlayMode::Repeat);
        assert!(make(&[clip(1, u32::MAX, 10), short.clone()], &options, None, 512).is_err());
        let out = make(&[clip(1, 3050, 10), short], &options, None, usize::MAX).unwrap();
        assert_eq!(out.len(), 305);
        for (i, f) in out.iter().enumerate() {
            assert_eq!(f.delay_ms, 10);
            assert_eq!(&f.rgba()[24..26], &[200, (i % 2) as u8]);
        }
    }

    #[test]
    fn sync_shows_the_next_frame_when_the_ratio_is_fractional() {
        let clips = [clip(1, 333, 10), clip(2, 100, 200)];
        let out = make(&clips, &opts(PlayMode::Sync), None, usize::MAX).unwrap();
        assert_eq!(out.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [167, 166]);
        assert_eq!(&out[0].rgba()[24..26], &[200, 0]);
        assert_eq!(&out[1].rgba()[24..26], &[200, 1]);
    }

    #[test]
    fn borders_leave_each_cell_and_its_alpha_intact() {
        let mut o = opts(PlayMode::Hold);
        o.width = 47;
        o.height = 33;
        o.background = [1, 2, 3];
        o.background_alpha = 8;
        o.border_color = [55, 29, 105];
        let image = (47, 33, (0..47 * 33 * 4).map(|i| (i * 93) as u8).collect::<Vec<_>>());
        for (cols, rows, margin, gap) in [(1, 1, 0, 0), (1, 3, 2, 4), (3, 2, 0, 5), (4, 7, 4, 0), (10, 10, 2, 2)] {
            (o.cols, o.rows, o.margin, o.gap) = (cols, rows, margin, gap);
            let layout = cells(&o);
            for img in [None, Some(&image)] {
                for border in [false, true] {
                    o.draw_border = border;
                    let actual = base_canvas(&o, &layout, img).unwrap();
                    for (i, p) in actual.as_chunks::<4>().0.iter().enumerate() {
                        let (x, y) = (i as u32 % o.width, i as u32 / o.width);
                        let inside =
                            layout.iter().any(|&(l, t, w, h)| (l..l + w).contains(&x) && (t..t + h).contains(&y));
                        let expected: &[u8] = match (border && !inside, img) {
                            (true, _) => &[55, 29, 105, 255],
                            (false, Some(img)) => &img.2[i * 4..][..4],
                            (false, None) => &[1, 2, 3, 8],
                        };
                        assert_eq!(p, expected, "{cols}×{rows} 중 ({x}, {y})");
                    }
                }
            }
        }
    }

    #[test]
    fn margin_or_gap_larger_than_canvas_is_an_error() {
        // 예전에는 칸이 캔버스 밖으로 나가 그리다가 프로그램이 꺼졌다
        let mut o = opts(PlayMode::Hold);
        o.margin = 6; // 가로 10에 여백 6×2
        assert!(make(&[clip(1, 100, 9)], &o, None, usize::MAX).is_err());
        let mut o = opts(PlayMode::Hold);
        o.gap = 9; // 칸 2개 + 선 9 = 11 > 10
        assert!(make(&[clip(1, 100, 9), clip(1, 100, 9)], &o, None, usize::MAX).is_err());
        // 딱 맞으면 된다: 칸 1 + 선 8 + 칸 1 = 10
        o.gap = 8;
        let out = make(&[clip(1, 100, 9), clip(1, 100, 9)], &o, None, usize::MAX).unwrap();
        assert_eq!((out[0].width, out[0].height), (10, 4));
    }

    #[test]
    fn blank_frames() {
        let f = blank(4, 3, 10.0, 1.0, [1, 2, 3, 255]).unwrap();
        assert_eq!(f.len(), 10);
        assert_eq!(f.iter().map(|f| f.delay_ms).sum::<u32>(), 1000);
        assert_eq!(&f[5].rgba()[..4], &[1, 2, 3, 255]);
    }

    #[test]
    fn cell_layout_with_gap() {
        // 가로 10 = 칸 4 + 선 2 + 칸 4
        assert_eq!(cells(&opts(PlayMode::Hold)), vec![(0, 0, 4, 4), (6, 0, 4, 4)]);
    }

    #[test]
    fn play_modes_total_time() {
        let a = clip(4, 100, 10); // 400ms
        let b = clip(2, 100, 200); // 200ms
        let total = |m| {
            make(&[a.clone(), b.clone()], &opts(m), None, usize::MAX).unwrap().iter().map(|f| f.delay_ms).sum::<u32>()
        };
        assert_eq!(total(PlayMode::Hold), 400);
        assert_eq!(total(PlayMode::Repeat), 400);
        assert_eq!(total(PlayMode::Sync), 400);
        assert_eq!(total(PlayMode::Sequence), 600);
        // 반복: 300ms 지점에서 짧은 영상은 두 번째 바퀴의 두 번째 장면(초록 1)
        // 메모리 한도를 넘으면 만들지 않는다
        assert!(make(&[a.clone(), b.clone()], &opts(PlayMode::Repeat), None, 1).is_err());
        let out = make(&[a.clone(), b.clone()], &opts(PlayMode::Repeat), None, usize::MAX).unwrap();
        let px = out[3].rgba();
        let i = (6 * 4) as usize; // 오른쪽 칸 첫 픽셀 (y=0, 2x2를 4x4로 늘린 것)
        assert_eq!(&px[i..i + 2], &[200, 1]);
        // 칸 사이(선)는 배경색
        assert_eq!(&px[4 * 4..4 * 4 + 3], &[255, 255, 255]);
    }

    #[test]
    fn long_clips_total_time_beyond_u32() {
        // 30억 ms 프레임(600초 프레임 5000장을 합친 길이). 예전에는 시각 합이 u32를 넘어 디버그에서 멈췄다
        let long = 3_000_000_000;
        let a = clip(2, long, 10); // 60억 ms
        let b = clip(1, long, 200); // 30억 ms
        let out = |m| make(&[a.clone(), b.clone()], &opts(m), None, usize::MAX).unwrap();
        let delays = |m| out(m).iter().map(|f| f.delay_ms).collect::<Vec<_>>();
        assert_eq!(delays(PlayMode::Hold), vec![long; 2]);
        assert_eq!(delays(PlayMode::Repeat), vec![long; 2]);
        assert_eq!(delays(PlayMode::Sync), vec![long; 2]);
        assert_eq!(delays(PlayMode::Sequence), vec![long; 3]);
        // 차례로 재생: 왼쪽 칸은 두 번째 장면(초록 1)부터 끝까지 그 장면에 멈춰 있다
        let seq = out(PlayMode::Sequence);
        assert_eq!(&seq[1].rgba()[..2], &[10, 1]);
        assert_eq!(&seq[2].rgba()[..2], &[10, 1]);
    }
}
