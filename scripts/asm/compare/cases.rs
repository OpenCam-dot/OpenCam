//! 같은 모듈을 기준판과 실험판에 각각 붙인다. 실제 편집·저장 함수만 버전별로 달라진다.
use std::{fmt::Write, hint::black_box, path::Path, time::Instant};

/// 각 결과를 이름과 바이트 배열로 돌려줘 첫 차이가 난 위치까지 찾을 수 있게 한다.
pub fn edits(src: &[u8], other: &[u8], w: u32, h: u32, level: f32) -> Vec<(String, Vec<u8>)> {
    use crate::{effects::*, filters, project::*, superres};
    use Filter::*;
    let mut result = Vec::<(String, Vec<u8>)>::new();
    let reg = Some(Region {
        x: -2,
        y: 1,
        w: (w as i32 / 2 + 3),
        h: (h as i32 / 2 + 1),
        ellipse: true,
    });
    let color = [13, 211, 55];
    let blue = [111, 70, 186];
    for filter in [
        Brightness { value: level },
        Contrast { value: level },
        Gamma { value: level / 30. },
        Saturation { value: level },
        Grayscale,
        Sepia { amount: level },
        Invert,
        Sharpen { amount: level },
        Blur {
            radius: 5,
            region: None,
        },
        Blur {
            radius: 4,
            region: reg,
        },
        Mosaic {
            size: 11,
            region: None,
        },
        Mosaic {
            size: 3,
            region: reg,
        },
        Vignette { amount: level },
        Scanline {
            gap: 5,
            strength: level,
        },
        Temperature { value: level },
        Monotone { color },
        Duotone {
            dark: blue,
            light: color,
        },
        TiltShift {
            center: level,
            band: 20.,
            radius: 4,
        },
        IrisBlur {
            cx: 55.,
            cy: 44.,
            rx: 27.,
            ry: 13.,
            radius: 2,
            feather: level,
        },
        Curve {
            shadows: 40.,
            midtones: 103.,
            highlights: 194.,
        },
        Channels {
            brightness: 18.,
            red: level,
            green: 13.7,
            blue: -35.4,
        },
        WhiteBalance { reference: None },
        WhiteBalance {
            reference: Some(color),
        },
        Denoise { strength: 2 },
        Bloom {
            radius: 2,
            amount: level,
            shiny: true,
        },
        Bloom {
            radius: 3,
            amount: level,
            shiny: false,
        },
        Cartoon {
            edges: level,
            levels: 8,
        },
        Print { threshold: level },
        Ascii {
            cell: 7,
            color: true,
        },
        ChromaKey {
            color,
            range: level,
            adjacent: false,
            replace: None,
        },
        ChromaKey {
            color,
            range: level,
            adjacent: false,
            replace: Some(blue),
        },
        ChromaKey {
            color,
            range: level,
            adjacent: true,
            replace: None,
        },
        Eraser { region: reg },
    ] {
        let mut out = src.to_vec();
        apply_filter(&mut out, w, h, &filter);
        result.push((format!("{filter:?}"), out));
    }
    use TransitionKind::*;
    for kind in [
        FadeInWhite,
        FadeInBlack,
        FadeOutWhite,
        FadeOutBlack,
        Flash,
        CrossfadeLoop,
    ] {
        let mut out = src.to_vec();
        apply_transition(&mut out, kind, level, 125., 110., other);
        result.push((format!("{kind:?}"), out));
    }
    let mut after = src.to_vec();
    filters::afterimage(&mut after, other, level);
    result.push(("잔상".to_owned(), after));
    for (i, angle) in [
        Rotate::Left,
        Rotate::Right,
        Rotate::Half,
        Rotate::FlipH,
        Rotate::FlipV,
    ]
    .into_iter()
    .enumerate()
    {
        let (x, y, out) = rotate_rgba(w, h, src, angle);
        result.push((format!("회전·반전 {i} {x}x{y}"), out));
    }
    let mut comparison = String::new();
    for t in [-1, 0, 1, 20, 40, 127, 255, 300, 510] {
        for ratio in [0., 0.010, 0.15, 0.5, 0.9, 1.] {
            write!(comparison, "{} ", is_similar(src, other, w, h, ratio, t)).unwrap();
        }
    }
    write!(comparison, "{} ", change_ratio(src, other, w, h)).unwrap();
    result.push(("프레임 비교".to_string(), comparison.into_bytes()));
    if w == 13 && h == 11 {
        for times in 2..=4 {
            let (_, _, out) = superres::upscale_rgba(w, h, src, times);
            result.push((format!("ESPCN{times}"), out));
        }
    }
    result
}

/// 투명도 경계와 묶음 경계를 지나면서 색 보호, 디더링, 진행 막대 설정을 바꾼다.
pub fn gif(w: u32, h: u32, case: u32, outpath: &Path) -> Vec<u8> {
    use crate::{export::*, frame::Frame, settings::Settings};
    let mut frames = vec![];
    for i in 0..13 {
        let mut px = vec![];
        for y in 0..h {
            for x in 0..w {
                let changed = x >= i && x < i + 3 && y > 2;
                let a = match (x + 3 * y + i * 13) % 21 {
                    0 => 0,
                    1 => 127,
                    2 => 128,
                    _ => 255,
                };
                if i == 0 && case % 2 == 0 {
                    px.extend([12, 244, 15, 0]);
                } else if changed {
                    px.extend([44, 15, 18, a]);
                } else {
                    px.extend([
                        (x * 7 + i % 4) as u8,
                        (y * 12) as u8,
                        ((x + y) % 5 * 29) as u8,
                        a,
                    ]);
                }
            }
        }
        frames.push(Frame::from_rgba(w, h, &px, 20 + i * 10));
    }
    let s = Settings {
        gif_remove_similar_pixels: case % 2 == 0,
        gif_dither: case % 4 == 2,
        ..Settings::default()
    };
    let opt = ExportOptions {
        format: Format::Gif,
        quality: if case % 2 == 0 { 55 } else { 93 },
        limit_fps: None,
        skip_similar: None,
        skip_similar_time_limit_ms: None,
        resize_percent: 100,
        embed_progress: case >= 4,
        protect_colors: if case % 4 >= 2 {
            vec![[44, 15, 18]]
        } else {
            vec![]
        },
        gif_fit_50fps: false,
    };
    export(&frames, outpath, &opt, &s, &|_, _| {}).unwrap();
    std::fs::read(outpath).unwrap()
}

/// 프레임을 만들고 GIF로 저장한다. 출력 파일을 비교하는 시간은 넣지 않는다.
pub fn pipeline(source: &[Vec<u8>], edit: bool, path: &Path, w: u32, h: u32) -> [f64; 3] {
    use crate::{
        effects::{Filter, apply_filter},
        export::{ExportOptions, Format, export},
        frame::Frame,
        project::{Rotate, rotate_rgba},
        settings::Settings,
    };
    let settings = Settings::default();
    let opt = ExportOptions {
        format: Format::Gif,
        quality: 80,
        limit_fps: None,
        skip_similar: None,
        skip_similar_time_limit_ms: None,
        resize_percent: 100,
        embed_progress: false,
        protect_colors: vec![],
        gif_fit_50fps: false,
    };
    let begin = Instant::now();
    let frames: Vec<_> = source
        .iter()
        .map(|input| {
            if edit {
                let mut pixels = input.clone();
                apply_filter(&mut pixels, w, h, &Filter::Grayscale);
                let (nw, nh, out) = rotate_rgba(w, h, &pixels, Rotate::Right);
                Frame::from_rgba(nw, nh, &out, 50)
            } else {
                Frame::from_rgba(w, h, input, 50)
            }
        })
        .collect();
    let before_save = Instant::now();
    export(black_box(&frames), path, &opt, &settings, &|_, _| {}).unwrap();
    let end = Instant::now();
    [
        before_save.duration_since(begin),
        end.duration_since(before_save),
        end.duration_since(begin),
    ]
    .map(|d| d.as_secs_f64() * 1000.)
}
