//! 2단계 효과: 필터, 화면 전환, 그림·텍스트·이미지 덧씌우기(등장/퇴장 애니메이션).
//! 모두 RGBA 픽셀 한 장을 제자리에서 바꾸는 함수들이다. 어느 프레임에 쓸지는 project.rs가 정한다.

use crate::simd::{Mix, Tone, mix, tone};
use serde::Deserialize;

/// 일부 영역에만 쓰는 필터(흐리게·모자이크)의 영역
#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    #[serde(default)]
    pub ellipse: bool,
}

impl Region {
    /// 사각형도 타원도 한 줄에서 이어지는 한 구간이다. 양 끝을 찾으면 통째로 복사할 수 있다.
    fn row_span(&self, y: i32, width: i32) -> Option<(i32, i32)> {
        let (mut left, mut end) = (self.x.max(0), self.x.saturating_add(self.w).min(width));
        if self.ellipse {
            while left < end && !self.contains(left, y) {
                left += 1;
            }
            while left < end && !self.contains(end - 1, y) {
                end -= 1;
            }
        }
        (left < end).then_some((left, end))
    }

    /// (x, y)가 영역 안이면 true
    fn contains(&self, x: i32, y: i32) -> bool {
        if x < self.x || y < self.y || x >= self.x.saturating_add(self.w) || y >= self.y.saturating_add(self.h) {
            return false;
        }
        if !self.ellipse {
            return true;
        }
        let rx = self.w as f32 / 2.0;
        let ry = self.h as f32 / 2.0;
        let dx = (x as f32 + 0.5 - self.x as f32 - rx) / rx;
        let dy = (y as f32 + 0.5 - self.y as f32 - ry) / ry;
        dx * dx + dy * dy <= 1.0
    }
}

pub type Rgb = [u8; 3];

#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Filter {
    /// -100 ~ 100
    Brightness {
        value: f32,
    },
    /// -100 ~ 100
    Contrast {
        value: f32,
    },
    /// 0.1 ~ 5 (1이면 그대로)
    Gamma {
        value: f32,
    },
    /// -100(흑백) ~ 100(두 배)
    Saturation {
        value: f32,
    },
    Grayscale,
    /// 0 ~ 100
    Sepia {
        amount: f32,
    },
    Invert,
    /// 0 ~ 100
    Sharpen {
        amount: f32,
    },
    Blur {
        radius: u32,
        region: Option<Region>,
    },
    Mosaic {
        size: u32,
        region: Option<Region>,
    },
    /// 0 ~ 100
    Vignette {
        amount: f32,
    },
    Scanline {
        gap: u32,
        strength: f32,
    },
    /// -100(차갑게) ~ 100(따뜻하게)
    Temperature {
        value: f32,
    },
    Monotone {
        color: Rgb,
    },
    Duotone {
        dark: Rgb,
        light: Rgb,
    },
    /// 가운데 띠(위치·폭은 %)만 또렷하고 위아래는 흐리게
    TiltShift {
        center: f32,
        band: f32,
        radius: u32,
    },
    /// 배경 흐림: 타원(가운데·반지름 %) 밖을 흐리게
    IrisBlur {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        radius: u32,
        feather: f32,
    },
    /// 색상 곡선: 입력 64·128·192가 나갈 값
    Curve {
        shadows: f32,
        midtones: f32,
        highlights: f32,
    },
    /// 색상 채널: -100 ~ 100
    Channels {
        brightness: f32,
        red: f32,
        green: f32,
        blue: f32,
    },
    /// 화이트밸런스: 기준 색이 없으면 자동
    WhiteBalance {
        reference: Option<Rgb>,
    },
    /// 노이즈 감소: 1 ~ 3
    Denoise {
        strength: u32,
    },
    /// 뽀샤시: 부드럽게(shiny=false) / 화사하게(shiny=true)
    Bloom {
        radius: u32,
        amount: f32,
        shiny: bool,
    },
    Cartoon {
        edges: f32,
        levels: u32,
    },
    /// 판화: 밝기 기준 %
    Print {
        threshold: f32,
    },
    Ascii {
        cell: u32,
        color: bool,
    },
    /// 잔상 효과: 앞 프레임이 남는다 (프레임 사이 효과라 project.rs에서 처리)
    Afterimage {
        strength: f32,
    },
    /// 크로마키: 그 색 근처를 투명하게(또는 대치 색으로)
    ChromaKey {
        color: Rgb,
        range: f32,
        adjacent: bool,
        replace: Option<Rgb>,
    },
    /// 지우개: 영역을 둘레 색으로 채운다
    Eraser {
        region: Option<Region>,
    },
}

pub(crate) fn clamp8(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

pub(crate) use crate::simd::luma;

/// 색 채널(R,G,B)마다 같은 표를 적용한다
fn apply_lut(px: &mut [u8], f: impl Fn(f32) -> f32) {
    let lut = std::array::from_fn(|v| clamp8(f(v as f32)));
    crate::simd::table(px, &[lut; 3]);
}

pub fn apply_filter(px: &mut [u8], w: u32, h: u32, f: &Filter) {
    let (wi, hi) = (w as i32, h as i32);
    match *f {
        Filter::Brightness { value } => {
            let d = value.clamp(-100.0, 100.0) * 2.55;
            apply_lut(px, |v| v + d);
        }
        Filter::Contrast { value } => {
            let c = ((value.clamp(-100.0, 100.0) + 100.0) / 100.0).powi(2);
            apply_lut(px, |v| (v - 128.0) * c + 128.0);
        }
        Filter::Gamma { value } => {
            let g = 1.0 / value.clamp(0.1, 5.0);
            apply_lut(px, |v| 255.0 * (v / 255.0).powf(g));
        }
        Filter::Saturation { value } => {
            let s = 1.0 + value.clamp(-100.0, 100.0) / 100.0;
            tone(px, Tone::Saturation(s));
        }
        Filter::Grayscale => crate::simd::grayscale(px, None),
        Filter::Sepia { amount } => {
            let a = amount.clamp(0.0, 100.0) / 100.0;
            tone(px, Tone::Sepia(a));
        }
        Filter::Invert => crate::simd::invert(px),
        Filter::Sharpen { amount } => {
            let a = amount.clamp(0.0, 100.0) / 50.0;
            let mut soft = px.to_vec();
            box_blur(&mut soft, w, h, 1, 1);
            mix(px, Mix::Rgb(&soft), -a);
        }
        Filter::Blur { radius, region } => {
            let rad = radius.clamp(1, 100);
            let Some(r) = region else {
                let mut soft = px.to_vec();
                box_blur(&mut soft, w, h, rad, 3);
                px.copy_from_slice(&soft);
                return;
            };
            let (rx0, ry0) = (r.x.max(0), r.y.max(0));
            let (rx1, ry1) = (r.x.saturating_add(r.w).min(wi), r.y.saturating_add(r.h).min(hi));
            if rx0 >= rx1 || ry0 >= ry1 {
                return;
            }
            // 상자 흐림 3번은 반경의 3배 거리까지만 참고한다
            let pad = 3 * rad as i32;
            let (bx0, by0) = ((rx0 - pad).max(0), (ry0 - pad).max(0));
            let (bx1, by1) = ((rx1 + pad).min(wi), (ry1 + pad).min(hi));
            let (sub_w, sub_h) = ((bx1 - bx0) as u32, (by1 - by0) as u32);
            if (bx0, by0, bx1, by1) == (0, 0, wi, hi) {
                let mut soft = px.to_vec();
                box_blur(&mut soft, w, h, rad, 3);
                copy_in_region(px, &soft, wi, hi, Some(r));
                return;
            }
            let row_bytes = sub_w as usize * 4;
            let mut soft = vec![0u8; row_bytes * sub_h as usize];
            for y in by0..by1 {
                let src_i = ((y * wi + bx0) * 4) as usize;
                let dst_i = (y - by0) as usize * row_bytes;
                soft[dst_i..dst_i + row_bytes].copy_from_slice(&px[src_i..src_i + row_bytes]);
            }
            box_blur(&mut soft, sub_w, sub_h, rad, 3);
            copy_region(px, wi, hi, &soft, r, (bx0, by0), sub_w as usize);
        }
        Filter::Mosaic { size, region } => {
            let size = size.clamp(2, 200) as i32;
            let r = region.unwrap_or(Region { x: 0, y: 0, w: wi, h: hi, ellipse: false });
            let mut out = px.to_vec();
            // 영역 왼쪽 위에 맞춰 칸을 나눈다
            // 칸은 영역 안에서만 평균을 낸다 (오른쪽·아래 끝 칸에 영역 밖의 색이 섞이지 않게)
            let (rx1, ry1) = (r.x.saturating_add(r.w).min(wi), r.y.saturating_add(r.h).min(hi));
            let mut by = r.y.max(0);
            while by < ry1 {
                let mut bx = r.x.max(0);
                while bx < rx1 {
                    let (x1, y1) = ((bx + size).min(rx1), (by + size).min(ry1));
                    // 색은 불투명도만큼 무게를 둬서 평균한다 (투명한 픽셀에 남은 색이 섞이지 않게)
                    let mut sum = [0u64; 4];
                    for y in by..y1 {
                        let row = &px[((y * wi + bx) * 4) as usize..((y * wi + x1) * 4) as usize];
                        for (s, v) in sum.iter_mut().zip(crate::simd::sum(row, crate::simd::Weight::Alpha)) {
                            *s += v;
                        }
                    }
                    let n = ((x1 - bx) * (y1 - by)) as u64;
                    let mut avg = [0u8; 4];
                    if sum[3] > 0 {
                        for k in 0..3 {
                            avg[k] = (sum[k] / sum[3]) as u8;
                        }
                        avg[3] = (sum[3] / n) as u8;
                    }
                    for y in by..y1 {
                        let row = &mut out[((y * wi + bx) * 4) as usize..((y * wi + x1) * 4) as usize];
                        crate::simd::fill(row, avg);
                    }
                    bx += size;
                }
                by += size;
            }
            copy_in_region(px, &out, wi, hi, region);
        }
        Filter::Vignette { amount } => {
            let a = amount.clamp(0.0, 100.0) / 100.0;
            let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
            let maxd = (cx * cx + cy * cy).sqrt();
            radial_mask(px, None, w, h, (cx, cy), (1., 1.), |d| {
                let t = ((d / maxd - 0.35) / 0.65).clamp(0.0, 1.0);
                1.0 - a * t * t * (3.0 - 2.0 * t)
            });
        }
        Filter::Scanline { gap, strength } => {
            let gap = gap.clamp(2, 20);
            let k = 1.0 - strength.clamp(0.0, 100.0) / 100.0;
            let lut = [std::array::from_fn(|v| clamp8(v as f32 * k)); 3];
            for y in (0..h).step_by(gap as usize) {
                let row = &mut px[(y * w * 4) as usize..][..(w * 4) as usize];
                crate::simd::table(row, &lut);
            }
        }
        Filter::Temperature { value } => {
            let d = value.clamp(-100.0, 100.0) * 0.4;
            let lut = [d, 0., -d].map(|offset| std::array::from_fn(|v| clamp8(v as f32 + offset)));
            crate::simd::table(px, &lut);
        }
        Filter::Monotone { color } => tone(px, Tone::Duo([0; 3], color)),
        Filter::Duotone { dark, light } => tone(px, Tone::Duo(dark, light)),
        Filter::IrisBlur { cx, cy, rx, ry, radius, feather } => {
            crate::filters::iris_blur(px, w, h, cx, cy, rx, ry, radius, feather)
        }
        Filter::Curve { shadows, midtones, highlights } => {
            crate::filters::apply_curve(px, &crate::filters::curve_lut(shadows, midtones, highlights))
        }
        Filter::Channels { brightness, red, green, blue } => {
            crate::filters::channels(px, brightness, [red, green, blue])
        }
        Filter::WhiteBalance { reference } => crate::filters::white_balance(px, reference),
        Filter::Denoise { strength } => crate::filters::denoise(px, w, h, strength),
        Filter::Bloom { radius, amount, shiny } => crate::filters::bloom(px, w, h, radius, amount, shiny),
        Filter::Cartoon { edges, levels } => crate::filters::cartoon(px, w, h, edges, levels),
        Filter::Print { threshold } => crate::filters::print(px, threshold),
        Filter::Ascii { cell, color } => crate::filters::ascii(px, w, h, cell, color),
        // 앞 프레임이 필요해서 여기서는 하지 않는다
        Filter::Afterimage { .. } => {}
        Filter::ChromaKey { color, range, adjacent, replace } => {
            crate::filters::chroma_key(px, w, h, color, range, adjacent, replace)
        }
        Filter::Eraser { region } => {
            if let Some(r) = region {
                crate::filters::eraser(px, w, h, r);
            }
        }
        Filter::TiltShift { center, band, radius } => {
            let mut soft = px.to_vec();
            box_blur(&mut soft, w, h, radius.clamp(1, 100), 3);
            let cy = h as f32 * center.clamp(0.0, 100.0) / 100.0;
            let half = (h as f32 * band.clamp(1.0, 100.0) / 100.0 / 2.0).max(1.0);
            for y in 0..hi {
                // 띠 안은 0, 띠 밖으로 띠 폭만큼 가면서 1까지
                let t = (((y as f32 + 0.5 - cy).abs() - half) / half).clamp(0.0, 1.0);
                let row = (y * wi * 4) as usize..((y + 1) * wi * 4) as usize;
                mix(&mut px[row.clone()], Mix::Rgba(&soft[row]), t);
            }
        }
    }
}

/// 중심에서의 거리에 따라 흐림이나 밝기를 바꾼다. 가로 거리의 제곱은 모든 줄에서 같다.
pub(crate) fn radial_mask(
    px: &mut [u8],
    other: Option<&[u8]>,
    w: u32,
    h: u32,
    (cx, cy): (f32, f32),
    (rx, ry): (f32, f32),
    weight: impl Fn(f32) -> f32,
) {
    let dx2: Vec<_> = (0..w).map(|x| ((x as f32 + 0.5 - cx) / rx).powi(2)).collect();
    let mut mask = vec![0.; w as usize];
    for y in 0..h {
        let dy2 = ((y as f32 + 0.5 - cy) / ry).powi(2);
        for (t, &x) in mask.iter_mut().zip(&dx2) {
            *t = weight((x + dy2).sqrt());
        }
        let start = y as usize * w as usize * 4;
        let row = start..start + w as usize * 4;
        crate::simd::mask_rgb(&mut px[row.clone()], other.map(|q| &q[row]), &mask);
    }
}

/// region이 있으면 그 안만 src로, 없으면 전부 src로
fn copy_in_region(px: &mut [u8], src: &[u8], w: i32, h: i32, region: Option<Region>) {
    let Some(r) = region else {
        px.copy_from_slice(src);
        return;
    };
    copy_region(px, w, h, src, r, (0, 0), w as usize);
}

fn copy_region(px: &mut [u8], w: i32, h: i32, src: &[u8], r: Region, (sx, sy): (i32, i32), stride: usize) {
    for y in r.y.max(0)..r.y.saturating_add(r.h).min(h) {
        let Some((x, end)) = r.row_span(y, w) else { continue };
        let from = ((y - sy) as usize * stride + (x - sx) as usize) * 4;
        let to = (y as usize * w as usize + x as usize) * 4;
        let bytes = (end - x) as usize * 4;
        px[to..to + bytes].copy_from_slice(&src[from..from + bytes]);
    }
}

/// 상자 흐리기를 passes번 (3번이면 가우시안과 거의 같다)
///
/// 투명한 곳이 있으면 색에 불투명도를 곱해 놓고 흐린 뒤 되돌린다. 그냥 섞으면 투명한 픽셀에 남아 있는 색
/// (크로마키로 지운 초록 등)이 가장자리로 번져 테두리가 생긴다.
pub fn box_blur(px: &mut [u8], w: u32, h: u32, r: u32, passes: u32) {
    let (w, h, r) = (w as usize, h as usize, r as usize);
    let has_alpha = crate::simd::has_alpha(px);
    if has_alpha {
        crate::simd::premultiply(px);
    }
    crate::simd::blur(px, w, h, r, passes);
    if has_alpha {
        crate::simd::unpremultiply(px);
    }
}

// ---------- 화면 전환 ----------

#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum TransitionKind {
    FadeInWhite,
    FadeInBlack,
    FadeOutWhite,
    FadeOutBlack,
    Flash,
    /// 끝부분을 첫 프레임으로 겹쳐서 반복이 자연스럽게
    CrossfadeLoop,
}

/// 두 색을 섞는다: t=0이면 a, 1이면 b
fn mix_into(px: &mut [u8], other: Mix<'_>, t: f32) {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return;
    }
    mix(px, other, t);
}

/// 전환 효과. tm: 이 프레임의 가운데 시각, total: 구간 전체 시간, ms: 효과 길이, first: 구간 첫 프레임 픽셀
pub fn apply_transition(px: &mut [u8], kind: TransitionKind, tm: f32, total: f32, ms: f32, first: &[u8]) {
    let ms = ms.max(1.0);
    // 효과 구간 밖에서는 0 (음수를 그대로 두면 플래시처럼 제곱할 때 다시 양수가 된다)
    let head = (1.0 - tm / ms).max(0.0); // 앞부분 효과 세기 (처음 1 → 0)
    let tail = (1.0 - (total - tm) / ms).max(0.0); // 뒷부분 효과 세기 (0 → 끝 1)
    match kind {
        TransitionKind::FadeInWhite => mix_into(px, Mix::Fade(255), head),
        TransitionKind::FadeInBlack => mix_into(px, Mix::Fade(0), head),
        TransitionKind::FadeOutWhite => mix_into(px, Mix::Fade(255), tail),
        TransitionKind::FadeOutBlack => mix_into(px, Mix::Fade(0), tail),
        TransitionKind::Flash => mix_into(px, Mix::Fade(255), head * head),
        TransitionKind::CrossfadeLoop => {
            if first.len() == px.len() {
                mix_into(px, Mix::Rgb(first), tail);
            }
        }
    }
}

// ---------- 둥근 모서리 (콜라주 칸) ----------

/// 모서리를 반지름 radius로 둥글게 깎는다 (바깥은 투명, 가장자리 1픽셀은 부드럽게)
pub fn round_corners(px: &mut [u8], w: u32, h: u32, radius: u32) {
    let (wi, hi) = (w as i32, h as i32);
    let r = radius.min(w.min(h) / 2) as f32;
    for y in 0..hi {
        for x in 0..wi {
            // 가장 가까운 모서리 원의 중심
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let cx = fx.clamp(r, w as f32 - r);
            let cy = fy.clamp(r, h as f32 - r);
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let cover = (r - d + 0.5).clamp(0.0, 1.0);
            if cover < 1.0 {
                let i = ((y * wi + x) * 4 + 3) as usize;
                px[i] = (px[i] as f32 * cover) as u8;
            }
        }
    }
}

// ---------- 덧씌우기 (그리기·텍스트·이미지) ----------

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Anim {
    #[default]
    None,
    Fade,
    /// 작게 시작해 커진다 (퇴장이면 작아지며 사라진다)
    ZoomIn,
    /// 크게 시작해 작아진다 (퇴장이면 커지며 사라진다)
    ZoomOut,
    Left,
    Right,
    Top,
    Bottom,
    /// 작아지며 사라짐(퇴장) / 커지며 나타남과 같은 크기 변화에 서서히 투명
    FadeSmall,
    /// 회전하며 작아지며 나타남 (크게 시작)
    RotateBig,
    /// 회전하며 커지며 나타남 (작게 시작)
    RotateSmall,
}

/// 덧씌울 그림 한 장 (화면에서 만들어 보낸다)
pub struct Overlay {
    pub rgba: Vec<u8>,
    pub w: u32,
    pub h: u32,
    /// 프레임에 놓일 왼쪽 위 위치
    pub x: f32,
    pub y: f32,
    pub anim_in: Anim,
    pub anim_out: Anim,
    pub in_ms: f32,
    pub out_ms: f32,
}

/// 한 번 찾은 투명 여백을 선택한 모든 프레임에서 함께 쓴다.
pub struct PreparedOverlay<'a> {
    layer: &'a Overlay,
    opaque: bool,
    /// 줄마다 앞 픽셀부터 끝 다음 픽셀까지. 좁은 그림은 따로 저장하지 않는다.
    spans: Vec<(u32, u32)>,
}

impl Overlay {
    pub fn prepare(&self) -> PreparedOverlay<'_> {
        let opaque = !crate::simd::has_alpha(&self.rgba);
        let spans = if opaque || self.w < 16 {
            Vec::new()
        } else {
            self.rgba
                .chunks_exact(self.w as usize * 4)
                .map(|row| crate::simd::visible_span(row).map_or((0, 0), |(a, b)| (a as u32, b as u32 + 1)))
                .collect()
        };
        PreparedOverlay { layer: self, opaque, spans }
    }
}

impl PreparedOverlay<'_> {
    pub fn visible(&self) -> bool {
        if self.opaque {
            true
        } else if self.spans.is_empty() {
            crate::simd::visible_span(&self.layer.rgba).is_some()
        } else {
            self.spans.iter().any(|&(a, b)| a < b)
        }
    }

    pub fn is_static(&self) -> bool {
        let layer = self.layer;
        (layer.anim_in == Anim::None || layer.in_ms <= 0.0) && (layer.anim_out == Anim::None || layer.out_ms <= 0.0)
    }

    /// 시각 tm(구간 안, ms)에 그린다. 구간 길이는 total.
    pub fn draw(&self, px: &mut [u8], fw: u32, fh: u32, tm: f32, total: f32) {
        let layer = self.layer;
        let mut alpha = 1.0f32;
        let mut scale = 1.0f32;
        let mut angle = 0.0f32;
        let (mut dx, mut dy) = (0.0f32, 0.0f32);
        let mut phase = |anim: Anim, p: f32| {
            let p = p.clamp(0.0, 1.0);
            let q = 1.0 - p; // 아직 남은 움직임
            match anim {
                Anim::None => {}
                Anim::Fade => alpha *= p,
                Anim::ZoomIn => scale *= p,
                Anim::ZoomOut => {
                    scale *= 1.0 + q;
                    alpha *= p;
                }
                Anim::Left => dx -= (layer.x + layer.w as f32) * q,
                Anim::Right => dx += (fw as f32 - layer.x) * q,
                Anim::Top => dy -= (layer.y + layer.h as f32) * q,
                Anim::Bottom => dy += (fh as f32 - layer.y) * q,
                Anim::FadeSmall => {
                    scale *= p;
                    alpha *= p;
                }
                Anim::RotateBig => {
                    scale *= 1.0 + q;
                    alpha *= p;
                    angle += q * std::f32::consts::TAU;
                }
                Anim::RotateSmall => {
                    scale *= p;
                    angle += q * std::f32::consts::TAU;
                }
            }
        };
        let (in_ms, out_ms) = fit_anim_times(layer.anim_in, layer.in_ms, layer.anim_out, layer.out_ms, total);
        if in_ms > 0.0 {
            phase(layer.anim_in, tm / in_ms);
        }
        if out_ms > 0.0 {
            phase(layer.anim_out, (total - tm) / out_ms);
        }
        if alpha <= 0.0 || scale <= 0.01 {
            return;
        }
        let cx = layer.x + layer.w as f32 / 2.0 + dx;
        let cy = layer.y + layer.h as f32 / 2.0 + dy;
        if scale == 1.0
            && angle == 0.0
            && let Some(x) = aligned_origin(cx, layer.w, fw)
            && let Some(y) = aligned_origin(cy, layer.h, fh)
        {
            self.draw_rows(px, fw, fh, x, y, alpha);
        } else {
            composite_rotated(px, fw, fh, &layer.rgba, layer.w, layer.h, cx, cy, scale, angle, alpha);
        }
    }

    /// 화면 밖으로 나간 부분과 투명 여백을 모두 뺀 뒤 남은 줄만 합성한다.
    fn draw_rows(&self, dst: &mut [u8], fw: u32, fh: u32, x: i32, y: i32, opacity: f32) {
        let layer = self.layer;
        let left = (-x).max(0) as u32;
        let right = (fw as i32 - x).max(0) as u32;
        if left >= right.min(layer.w) {
            return;
        }
        for sy in (-y).max(0)..(fh as i32 - y).min(layer.h as i32) {
            let (a, b) = self.spans.get(sy as usize).copied().unwrap_or((0, layer.w));
            let (start, end) = (a.max(left), b.min(right));
            if start >= end {
                continue;
            }
            let s = (sy as usize * layer.w as usize + start as usize) * 4;
            let d = ((sy + y) as usize * fw as usize + (x + start as i32) as usize) * 4;
            let bytes = (end - start) as usize * 4;
            let src = &layer.rgba[s..s + bytes];
            let row = &mut dst[d..d + bytes];
            if self.opaque && opacity == 1.0 {
                row.copy_from_slice(src);
            } else {
                crate::simd::overlay(src, row, opacity);
            }
        }
    }
}

/// 원래 계산은 픽셀 가운데에서 그림 좌표를 구해 내림한다. 정확히 반 칸이면 왼쪽에 놓인다.
fn aligned_origin(center: f32, size: u32, frame: u32) -> Option<i32> {
    // 반 픽셀을 정확하게 표현할 수 있는 범위에서만 정수 좌표를 쓴다.
    if size > 1 << 21 || frame > 1 << 21 || center.abs() > (1 << 22) as f32 || !center.is_finite() {
        return None;
    }
    let half = size as f32 / 2.0;
    let start = (center - half - 0.5).ceil() as i32;
    if (2.0 * center).fract() != 0.0 {
        // 드래그나 이동 효과로 소수점 위치가 되면 반올림 오차로 중간에 한 칸이 달라질 수 있다.
        let lo = ((center - half).floor() as i32).max(0);
        let hi = ((center + half).ceil() as i32).min(frame as i32);
        if (lo..hi).any(|i| (i as f32 + 0.5 - center + half).floor() as i32 != i - start) {
            return None;
        }
    }
    Some(start)
}

/// 등장·퇴장 시간을 구간 길이(total)에 맞춘다: 둘을 더한 것이 구간보다 길면 같은 비율로 줄인다.
/// 줄이지 않으면 짧은 구간(프레임 한 장 등)에서는 등장이 끝나기도 전에 퇴장이 시작돼,
/// 기본값(페이드 300ms씩)으로 한 장에 넣은 글자·그림이 거의 안 보였다. 효과가 없으면 0.
fn fit_anim_times(anim_in: Anim, in_ms: f32, anim_out: Anim, out_ms: f32, total: f32) -> (f32, f32) {
    let a = if anim_in != Anim::None { in_ms.max(0.0) } else { 0.0 };
    let b = if anim_out != Anim::None { out_ms.max(0.0) } else { 0.0 };
    if a + b > total && a + b > 0.0 {
        let k = total.max(0.0) / (a + b);
        (a * k, b * k)
    } else {
        (a, b)
    }
}

/// 그림을 (cx, cy) 중심에 scale배로, alpha만큼 덮는다 (쌍선형 보간)
#[allow(clippy::too_many_arguments)]
pub fn composite(
    dst: &mut [u8],
    fw: u32,
    fh: u32,
    src: &[u8],
    sw: u32,
    sh: u32,
    cx: f32,
    cy: f32,
    scale: f32,
    alpha: f32,
) {
    composite_rotated(dst, fw, fh, src, sw, sh, cx, cy, scale, 0.0, alpha);
}

/// composite에 회전(angle, 라디안, 시계 방향)을 더한 것
#[allow(clippy::too_many_arguments)]
pub fn composite_rotated(
    dst: &mut [u8],
    fw: u32,
    fh: u32,
    src: &[u8],
    sw: u32,
    sh: u32,
    cx: f32,
    cy: f32,
    scale: f32,
    angle: f32,
    alpha: f32,
) {
    if angle.abs() > 1e-4 {
        crate::simd::rotate_overlay(src, (sw, sh), dst, (fw, fh), (cx, cy), scale, angle, alpha);
    } else {
        crate::simd::scale_overlay(src, (sw, sh), dst, (fw, fh), (cx, cy), scale, alpha);
    }
}

// ---------- 줌 애니메이션 ----------

/// 확대 배율 고르기 (적당한 크기 / 최대의 절반 / 최대의 75% / 꽉 차게)
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum ZoomScale {
    GoodFit,
    Half,
    ThreeQuarter,
    Full,
}

/// 영역을 확대해서 보여주는 효과. 기본값: 중앙으로, 그림자 60%, 총 2초, 등장·퇴장 0.3초
#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ZoomFx {
    pub region: Region,
    pub scale: ZoomScale,
    /// 확대하면서 화면 가운데로 옮긴다 (끄면 제자리에서 커진다)
    pub to_center: bool,
    pub shadow: bool,
    /// 그림자 퍼짐 0 ~ 100
    pub spread: f32,
    pub total_ms: u32,
    pub intro_ms: u32,
    pub outro_ms: u32,
}

impl ZoomFx {
    /// 실제 배율. 확대한 영역이 프레임 밖으로 나가지 않는 배율이 "꽉 차게"다.
    pub fn factor(&self, w: u32, h: u32) -> f32 {
        let max = (w as f32 / self.region.w.max(1) as f32).min(h as f32 / self.region.h.max(1) as f32).max(1.0);
        let f = match self.scale {
            ZoomScale::GoodFit => (max * 0.85).min(3.0),
            ZoomScale::Half => max * 0.5,
            ZoomScale::ThreeQuarter => max * 0.75,
            ZoomScale::Full => max,
        };
        f.max(1.0)
    }

    /// 시각 tm(효과 시작부터 ms)에서 확대 진행 정도 0 ~ 1. total은 실제 효과 길이.
    pub fn progress(&self, tm: f32, total: f32) -> f32 {
        let (mut intro, mut outro) = (self.intro_ms as f32, self.outro_ms as f32);
        // 효과가 짧으면 등장·퇴장 시간을 같은 비율로 줄인다
        if intro + outro > total && intro + outro > 0.0 {
            let k = total / (intro + outro);
            intro *= k;
            outro *= k;
        }
        let p = if intro > 0.0 && tm < intro {
            tm / intro
        } else if outro > 0.0 && tm > total - outro {
            (total - tm) / outro
        } else {
            1.0
        };
        let p = p.clamp(0.0, 1.0);
        p * p * (3.0 - 2.0 * p) // 부드럽게 시작하고 끝난다
    }
}

/// 진행 정도 p(0 ~ 1)만큼 영역을 확대해 그린다. 확대되는 내용은 이 프레임의 같은 영역이다.
pub fn draw_zoom(px: &mut [u8], w: u32, h: u32, z: &ZoomFx, p: f32) {
    if p <= 0.0 {
        return;
    }
    let (wi, hi) = (w as i32, h as i32);
    let r = z.region;
    let rx = r.x.clamp(0, wi - 1);
    let ry = r.y.clamp(0, hi - 1);
    let rw = r.w.clamp(1, wi - rx);
    let rh = r.h.clamp(1, hi - ry);
    // 영역을 먼저 떼어 둔다 (그 위에 그림을 그리기 전에)
    let mut src = Vec::with_capacity((rw * rh * 4) as usize);
    for y in ry..ry + rh {
        let i = ((y * wi + rx) * 4) as usize;
        src.extend_from_slice(&px[i..i + (rw * 4) as usize]);
    }
    let scale = 1.0 + (z.factor(w, h) - 1.0) * p;
    let (pw, ph) = (rw as f32 * scale, rh as f32 * scale);
    let (c0x, c0y) = (rx as f32 + rw as f32 / 2.0, ry as f32 + rh as f32 / 2.0);
    let (c1x, c1y) = if z.to_center {
        (w as f32 / 2.0, h as f32 / 2.0)
    } else {
        // 제자리에서 커지되 프레임 밖으로는 나가지 않게
        let fit =
            |c: f32, half: f32, size: f32| if half * 2.0 >= size { size / 2.0 } else { c.clamp(half, size - half) };
        (fit(c0x, pw / 2.0, w as f32), fit(c0y, ph / 2.0, h as f32))
    };
    let cx = c0x + (c1x - c0x) * p;
    let cy = c0y + (c1y - c0y) * p;
    if z.shadow {
        draw_shadow(px, w, h, cx - pw / 2.0, cy - ph / 2.0, pw, ph, z.spread, p);
    }
    composite(px, w, h, &src, rw as u32, rh as u32, cx, cy, scale, 1.0);
}

/// 사각형 둘레에 부드러운 그림자 (오른쪽 아래로 조금 치우치게)
#[allow(clippy::too_many_arguments)]
fn draw_shadow(px: &mut [u8], w: u32, h: u32, x: f32, y: f32, pw: f32, ph: f32, spread: f32, p: f32) {
    let rad = spread.clamp(0.0, 100.0) / 100.0 * 0.25 * pw.min(ph) + 2.0;
    let off = rad * 0.3;
    let (l, t, r, b) = (x + off, y + off, x + pw + off, y + ph + off);
    let max_a = 0.55 * p;
    let x0 = ((l - rad).floor() as i32).max(0);
    let y0 = ((t - rad).floor() as i32).max(0);
    let x1 = ((r + rad).ceil() as i32).min(w as i32);
    let y1 = ((b + rad).ceil() as i32).min(h as i32);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let mut mask = vec![0.; (x1 - x0) as usize];
    for yy in y0..y1 {
        let fy = yy as f32 + 0.5;
        let dy = (t - fy).max(fy - b).max(0.0);
        for (xx, gain) in (x0..x1).zip(&mut mask) {
            let fx = xx as f32 + 0.5;
            let dx = (l - fx).max(fx - r).max(0.0);
            let k = (1.0 - (dx * dx + dy * dy).sqrt() / rad).clamp(0.0, 1.0);
            *gain = 1.0 - max_a * k * k;
        }
        let start = (yy as usize * w as usize + x0 as usize) * 4;
        crate::simd::mask_rgb(&mut px[start..start + mask.len() * 4], None, &mask);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        (0..w * h).flat_map(|_| rgba).collect()
    }

    #[test]
    fn color_filters() {
        let mut p = img(2, 2, [100, 150, 200, 255]);
        apply_filter(&mut p, 2, 2, &Filter::Grayscale);
        assert!(p[0] == p[1] && p[1] == p[2]);
        let mut p = img(1, 1, [100, 100, 100, 255]);
        apply_filter(&mut p, 1, 1, &Filter::Brightness { value: 100.0 });
        assert_eq!(p[0], 255);
        let mut p = img(1, 1, [10, 20, 30, 255]);
        apply_filter(&mut p, 1, 1, &Filter::Invert);
        assert_eq!(&p[..4], &[245, 235, 225, 255]);
    }

    #[test]
    fn blur_keeps_flat_image_and_region() {
        let mut p = img(8, 8, [50, 60, 70, 255]);
        apply_filter(&mut p, 8, 8, &Filter::Blur { radius: 3, region: None });
        assert_eq!(&p[..4], &[50, 60, 70, 255]);
        // 왼쪽 반은 흰색, 오른쪽 반은 검정. 왼쪽 위 2x2만 흐리게 하면 나머지는 그대로
        let mut p: Vec<u8> = (0..64).flat_map(|i| if i % 8 < 4 { [255; 4] } else { [0, 0, 0, 255] }).collect();
        let before = p.clone();
        let r = Region { x: 2, y: 0, w: 4, h: 2, ellipse: false };
        apply_filter(&mut p, 8, 8, &Filter::Blur { radius: 2, region: Some(r) });
        assert_ne!(p[..32], before[..32]); // 첫 줄 경계는 섞였다
        assert_eq!(p[8 * 4 * 4..], before[8 * 4 * 4..]); // 아래쪽은 그대로
    }

    #[test]
    fn mosaic_averages_blocks() {
        let mut p: Vec<u8> = [0u8, 0, 0, 255, 200, 200, 200, 255].repeat(2);
        apply_filter(&mut p, 2, 2, &Filter::Mosaic { size: 2, region: None });
        assert_eq!(&p[..3], &[100, 100, 100]);
    }

    #[test]
    fn transitions_fade() {
        let first = img(1, 1, [0, 0, 0, 255]);
        let mut p = img(1, 1, [0, 0, 0, 255]);
        // 맨 처음은 거의 흰색
        apply_transition(&mut p, TransitionKind::FadeInWhite, 0.0, 1000.0, 500.0, &first);
        assert_eq!(p[0], 255);
        let mut p = img(1, 1, [0, 0, 0, 255]);
        apply_transition(&mut p, TransitionKind::FadeInWhite, 600.0, 1000.0, 500.0, &first);
        assert_eq!(p[0], 0);
    }

    #[test]
    fn mosaic_stays_inside_its_region() {
        // 왼쪽 3칸은 검정, 오른쪽 1칸은 흰색. 왼쪽 3칸만 모자이크(칸 크기 2)하면 흰색이 섞이면 안 된다
        let mut p: Vec<u8> = [[0u8, 0, 0, 255], [0, 0, 0, 255], [0, 0, 0, 255], [255, 255, 255, 255]].concat();
        let region = Region { x: 0, y: 0, w: 3, h: 1, ellipse: false };
        apply_filter(&mut p, 4, 1, &Filter::Mosaic { size: 2, region: Some(region) });
        assert_eq!(&p[8..11], &[0, 0, 0], "영역 끝 칸에 영역 밖의 색이 섞였다");
        assert_eq!(&p[12..15], &[255, 255, 255]);
    }

    #[test]
    fn blur_and_mosaic_ignore_the_color_of_transparent_pixels() {
        // 투명한 초록(크로마키로 지운 곳) 옆의 불투명한 빨강: 섞어도 초록이 번지지 않는다
        let row: Vec<u8> = [[0u8, 255, 0, 0], [0, 255, 0, 0], [200, 0, 0, 255], [200, 0, 0, 255]].concat();
        let mut blurred = row.clone();
        box_blur(&mut blurred, 4, 1, 1, 1);
        for p in blurred.chunks_exact(4).filter(|p| p[3] > 0) {
            assert!(p[1] <= 2 && p[0] >= 190, "초록이 번졌다: {p:?}");
        }
        let mut mosaic = row.clone();
        apply_filter(&mut mosaic, 4, 1, &Filter::Mosaic { size: 4, region: None });
        assert_eq!(&mosaic[..4], &[200, 0, 0, 127]);
    }

    #[test]
    fn overlay_animation_fits_into_a_short_span() {
        // 프레임 한 장(100ms)에 페이드 300ms씩: 가운데 시각(50ms)에서 다 보여야 한다
        let (a, b) = fit_anim_times(Anim::Fade, 300.0, Anim::Fade, 300.0, 100.0);
        assert_eq!((a, b), (50.0, 50.0));
        assert!(50.0 / a >= 1.0 && (100.0 - 50.0) / b >= 1.0);
        // 넉넉한 구간에서는 그대로, 효과가 없으면 0
        assert_eq!(fit_anim_times(Anim::Fade, 300.0, Anim::None, 300.0, 1000.0), (300.0, 0.0));
        assert_eq!(fit_anim_times(Anim::Fade, 300.0, Anim::Fade, 100.0, 200.0), (150.0, 50.0));
    }

    #[test]
    fn flash_stays_off_after_its_length() {
        let first = img(1, 1, [0, 0, 0, 255]);
        // 효과 길이(500ms)가 지난 뒤에는 어느 시각이든 원래 색 그대로
        for tm in [500.0, 800.0, 1000.0, 1500.0, 3000.0] {
            let mut p = img(1, 1, [0, 0, 0, 255]);
            apply_transition(&mut p, TransitionKind::Flash, tm, 4000.0, 500.0, &first);
            assert_eq!(p[0], 0, "tm={tm}");
        }
        let mut p = img(1, 1, [0, 0, 0, 255]);
        apply_transition(&mut p, TransitionKind::Flash, 0.0, 4000.0, 500.0, &first);
        assert_eq!(p[0], 255);
    }

    #[test]
    fn rounded_corners_are_transparent() {
        let mut p = img(20, 20, [9, 9, 9, 255]);
        round_corners(&mut p, 20, 20, 6);
        assert_eq!(p[3], 0);
        assert_eq!(p[(10 * 20 + 10) * 4 + 3], 255);
    }

    #[test]
    fn rotated_composite_quarter_turn() {
        // 가로로 긴 2×1을 시계 방향으로 돌리면 가운데 열 위쪽은 빨강, 중앙은 두 색의 중간이다.
        let src = [255u8, 0, 0, 255, 0, 0, 255, 255];
        let mut dst = vec![0u8; 3 * 3 * 4];
        composite_rotated(&mut dst, 3, 3, &src, 2, 1, 1.5, 1.5, 1.0, std::f32::consts::FRAC_PI_2, 1.0);
        let pixels = dst.as_chunks::<4>().0;
        assert_eq!(pixels[1], [255, 0, 0, 255]);
        assert_eq!(pixels[4], [128, 0, 128, 255]);
        assert!(pixels.iter().enumerate().all(|(i, p)| i % 3 == 1 || p[3] == 0));
    }

    #[test]
    fn overlay_rows_match_pixel_sampling_at_edges_and_half_pixels() {
        let (fw, fh) = (37, 15);
        for w in [1, 4, 7, 15, 16, 17, 32, 47] {
            let h = 11;
            let mut rgba = img(w, h, [42, 37, 189, 0]);
            for (i, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (i as u32 % w, i as u32 / w);
                if y % 3 != 0 && x >= y % 4 && x + y % 5 < w {
                    p[3] = [0, 1, 127, 128, 254, 255][i % 6];
                }
            }
            for x in [-90.0, -8.5, -1.75, -0.5, 0.0, 0.499999, 0.5, 0.500001, 3.25, 27.7, 36.5, 37.0] {
                for y in [-11.0, -4.3, 0.0, 0.5, 2.500001, 13.0, 40.0] {
                    let layer = Overlay {
                        rgba: rgba.clone(),
                        w,
                        h,
                        x,
                        y,
                        anim_in: Anim::Fade,
                        anim_out: Anim::None,
                        in_ms: 100.,
                        out_ms: 0.,
                    };
                    let prepared = layer.prepare();
                    for tm in [0., 12.3, 50., 99., 180.] {
                        let mut got = img(fw, fh, [231, 5, 34, 73]);
                        let mut expected = got.clone();
                        prepared.draw(&mut got, fw, fh, tm, 200.);
                        composite_rotated(
                            &mut expected,
                            fw,
                            fh,
                            &rgba,
                            w,
                            h,
                            x + w as f32 / 2.,
                            y + h as f32 / 2.,
                            1.,
                            0.,
                            (tm / 100.).min(1.),
                        );
                        assert_eq!(got, expected, "{w}×{h} 위치=({x}, {y}) 시간={tm}");
                    }
                }
            }
        }
    }

    #[test]
    fn overlay_composite_and_anim() {
        let ov = Overlay {
            rgba: img(2, 2, [255, 0, 0, 255]),
            w: 2,
            h: 2,
            x: 1.0,
            y: 1.0,
            anim_in: Anim::Fade,
            anim_out: Anim::None,
            in_ms: 100.0,
            out_ms: 0.0,
        };
        let mut p = img(4, 4, [0, 0, 255, 255]);
        let ov = ov.prepare();
        ov.draw(&mut p, 4, 4, 500.0, 1000.0);
        assert_eq!(p.as_chunks::<4>().0[5], [255, 0, 0, 255]);
        assert_eq!(&p[..4], &[0, 0, 255, 255]);
        // 등장 중간(50%)이면 반쯤 섞인다
        let mut p = img(4, 4, [0, 0, 255, 255]);
        ov.draw(&mut p, 4, 4, 50.0, 1000.0);
        assert_eq!(p.as_chunks::<4>().0[5], [128, 0, 128, 255]);
    }

    #[test]
    fn zoom_progress_and_draw() {
        let z = ZoomFx {
            region: Region { x: 0, y: 0, w: 2, h: 2, ellipse: false },
            scale: ZoomScale::Full,
            to_center: true,
            shadow: false,
            spread: 0.0,
            total_ms: 1000,
            intro_ms: 200,
            outro_ms: 200,
        };
        assert_eq!(z.progress(0.0, 1000.0), 0.0);
        assert_eq!(z.progress(500.0, 1000.0), 1.0);
        assert_eq!(z.progress(1000.0, 1000.0), 0.0);
        // 효과가 짧으면 등장·퇴장이 같이 줄어든다: 200ms짜리면 100ms에서 최대
        assert_eq!(z.progress(100.0, 200.0), 1.0);
        // 8x8 프레임의 왼쪽 위 2x2(빨강)를 꽉 차게(4배) 확대하면 프레임 전체가 빨강
        let mut px: Vec<u8> =
            (0..64).flat_map(|i| if i % 8 < 2 && i / 8 < 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
        assert_eq!(z.factor(8, 8), 4.0);
        draw_zoom(&mut px, 8, 8, &z, 1.0);
        assert!(px.chunks_exact(4).all(|p| p == [255, 0, 0, 255]));
    }

    #[test]
    fn region_blur_matches_full_image_blur() {
        let mut base = vec![0u8; 40 * 30 * 4];
        for y in 0..30usize {
            for x in 0..40usize {
                let i = (y * 40 + x) * 4;
                base[i] = ((x * 7 + y * 3) % 256) as u8;
                base[i + 1] = ((x * 11 + y * 5) % 256) as u8;
                base[i + 2] = ((y * 13) % 256) as u8;
                base[i + 3] = if x < 3 && y < 3 { 128 } else { 255 };
            }
        }
        for (region, radius) in [
            (Region { x: 10, y: 8, w: 12, h: 9, ellipse: false }, 3),
            (Region { x: 0, y: 0, w: 8, h: 6, ellipse: true }, 4),
            (Region { x: 32, y: 20, w: 15, h: 15, ellipse: false }, 5),
        ] {
            let mut fast = base.clone();
            apply_filter(&mut fast, 40, 30, &Filter::Blur { radius, region: Some(region) });
            let mut full = base.clone();
            box_blur(&mut full, 40, 30, radius, 3);
            let mut expected = base.clone();
            copy_in_region(&mut expected, &full, 40, 30, Some(region));
            assert_eq!(fast, expected, "region={region:?} radius={radius}");
        }
    }
}
