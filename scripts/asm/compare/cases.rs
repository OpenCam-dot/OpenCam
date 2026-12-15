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
    {
        use crate::{
            collage::{self, CollageOptions, PlayMode},
            frame::Frame,
        };
        let blank = collage::blank(w, h, 10., 0.1, [3, 2, 45, level as u8]).unwrap();
        result.push(("단색 영상".into(), blank[0].rgba()));
        let clips = [vec![Frame::from_rgba(w, h, src, 100)], blank];
        for picture in [false, true] {
            let options = CollageOptions {
                cols: 3,
                rows: 2,
                width: w + 19,
                height: h + 15,
                margin: 2,
                gap: 5,
                roundness: 9,
                background: color,
                background_alpha: 81,
                draw_border: true,
                border_color: blue,
                play: PlayMode::Hold,
            };
            let background = picture.then(|| (w, h, other.to_vec()));
            let frames = collage::make(&clips, &options, background, usize::MAX).unwrap();
            result.push((format!("테두리와 바탕 그림 {picture}"), frames[0].rgba()));
        }
    }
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
    // 지운 부분이 화면 전체나 한쪽 변에 닿으면 바깥에 이웃 픽셀이 없다.
    let (wi, hi) = (w as i32, h as i32);
    for ellipse in [false, true] {
        for (x, y, rw, rh) in [
            (0, 0, wi, hi),
            (1, 1, wi - 2, hi - 2),
            (-2, -1, wi + 1, hi),
            (wi / 2, hi / 2, wi, hi),
            (0, hi / 3, wi, 1),
            (wi / 2, 0, 1, hi),
            (0, 0, wi, hi - 1),
            (1, 0, wi, hi),
        ] {
            let region = Region {
                x,
                y,
                w: rw.max(1),
                h: rh.max(1),
                ellipse,
            };
            let mut out = src.to_vec();
            filters::eraser(&mut out, w, h, region);
            result.push((format!("지우개 {region:?}"), out));
        }
    }
    for factor in 2..=4 {
        let big = resize_rgba(w, h, src, w * factor, h * factor, false);
        result.push((
            format!("픽셀 축소 {factor}"),
            resize_rgba(w * factor, h * factor, &big, w, h, false),
        ));
        result.push((format!("픽셀 확대 {factor}"), big));
    }
    for r in [0, 1, 3, 8, 17, 70, 500] {
        let mut out = src.to_vec();
        round_corners(&mut out, w, h, r);
        result.push((format!("둥근 모서리 {r}"), out));
    }
    // 같은 색이 대각선으로만 닿거나 좁은 길로 이어진 구간에서 안쪽까지 지우지 않는지 비교한다.
    for threshold in [64, 137, 211] {
        let mut mask = src.to_vec();
        for p in mask.chunks_exact_mut(4) {
            if p[0] <= threshold {
                p[..3].copy_from_slice(&color);
            } else {
                p[..3].copy_from_slice(&blue);
            }
        }
        for replacement in [None, Some([9, 8, 7])] {
            let mut out = mask.clone();
            filters::chroma_key(&mut out, w, h, color, 0., true, replacement);
            result.push((format!("연결된 색 {threshold}, {replacement:?}"), out));
        }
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
    // 원본을 공유하는 프레임에도 등장·퇴장 시각과 투명 여백이 정확히 반영돼야 한다.
    use crate::frame::{Frame, tag};
    let mut picture = other.to_vec();
    for (i, p) in picture.chunks_exact_mut(4).enumerate() {
        if (i / w as usize) % 5 == 2 || (i % w as usize) < w as usize / 4 {
            p[3] = 0;
        }
    }
    let first = Frame::from_rgba(w, h, src, 33);
    let mut project = Project::default();
    for anim in [
        Anim::None,
        Anim::Fade,
        Anim::Left,
        Anim::Top,
        Anim::Right,
        Anim::Bottom,
        Anim::ZoomIn,
        Anim::ZoomOut,
        Anim::FadeSmall,
        Anim::RotateBig,
        Anim::RotateSmall,
    ] {
        let layer = Overlay {
            rgba: picture.clone(),
            w,
            h,
            x: if level == 50. { 0.5 } else { level / 11. },
            y: if level == 50. { -0.5 } else { -level / 19. },
            anim_in: anim,
            anim_out: anim,
            in_ms: 71.,
            out_ms: 47.,
        };
        project.load(vec![
            first.clone(),
            first.duplicate().with_delay(89),
            first.duplicate().with_delay(41),
        ]);
        project.overlays(&[], &[layer], tag::INSERT);
        for (i, fr) in project.frames.iter().enumerate() {
            result.push((
                format!("삽입 {anim:?} {i} {} {}", fr.tags, fr.delay_ms),
                fr.rgba(),
            ));
        }
    }
    for p in [0.17, 0.5, 1.] {
        let mut out = src.to_vec();
        let z = ZoomFx {
            region: Region {
                x: 0,
                y: 0,
                w: (w / 3).max(1) as i32,
                h: (h / 2).max(1) as i32,
                ellipse: false,
            },
            scale: ZoomScale::Full,
            to_center: true,
            shadow: p < 1.,
            spread: 21.,
            total_ms: 1000,
            intro_ms: 300,
            outro_ms: 300,
        };
        draw_zoom(&mut out, w, h, &z, p);
        result.push((format!("확대 {p}"), out));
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

/// 준비한 프로젝트에서 적용 한 번만 잰다. 결과를 검사하기 전에 원본으로 되돌려 둔다.
pub fn overlay_case(
    w: u32,
    h: u32,
    n: u32,
    case: &str,
) -> impl FnMut() -> (f64, Vec<crate::frame::Frame>) {
    use crate::{
        effects::{Anim, Overlay, Region, ZoomFx, ZoomScale},
        frame::{Frame, tag},
        project::Project,
    };
    let mut project = Project::default();
    project.undo_enabled = true;
    let mut source = Vec::with_capacity((w * h * 4) as usize);
    let mut rgba = Vec::with_capacity(source.capacity());
    for y in 0..h {
        for x in 0..w {
            source.extend_from_slice(&[(x / 7) as u8, (y / 5) as u8, 84, 255]);
            let inside = (550..1190).contains(&x) && (200..362).contains(&y);
            let a = match case {
                "불투명" => 255,
                "투명" => 0,
                _ if inside || case == "전체" => ((x * 31 + y * 3) % 255 + 1) as u8,
                _ => 0,
            };
            rgba.extend_from_slice(&[53, 177, 231, a]);
        }
    }
    let first = Frame::from_rgba(w, h, &source, 50);
    project.load(
        (0..n)
            .map(|i| {
                if case == "복제" {
                    return first.duplicate();
                }
                // 같은 바탕에서 표시 한 곳이 매번 조금씩 달라진다.
                source[(i * 127 * 4) as usize] = 251;
                Frame::from_rgba(w, h, &source, 50)
            })
            .collect(),
    );
    let anim = if case == "페이드" {
        Anim::Fade
    } else {
        Anim::None
    };
    let layers = [Overlay {
        rgba,
        w,
        h,
        x: 0.,
        y: 0.,
        anim_in: anim,
        anim_out: anim,
        in_ms: 300.,
        out_ms: 300.,
    }];
    let zoom = ZoomFx {
        region: Region {
            x: 160,
            y: 90,
            w: 640,
            h: 360,
            ellipse: false,
        },
        scale: ZoomScale::Full,
        to_center: true,
        shadow: false,
        spread: 0.,
        total_ms: n * 50,
        intro_ms: 150,
        outro_ms: 150,
    };
    let enlarge = case == "확대";
    let transparent = case == "투명";
    move || {
        let begin = Instant::now();
        if enlarge {
            project.zoom_fx(0, &zoom);
        } else {
            project.overlays(&[], &layers, tag::DRAW);
        }
        let time = begin.elapsed().as_secs_f64() * 1000.;
        let out = project.frames.clone();
        // 예전 버전은 완전히 투명한 그림도 되돌리기 기록에 넣었다.
        assert!(project.undo() || transparent);
        (time, out)
    }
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

/// 프레임을 만들고 GIF 또는 256색 APNG로 저장한다. 출력 파일을 비교하는 시간은 넣지 않는다.
pub fn pipeline(source: &[Vec<u8>], edit: bool, path: &Path, w: u32, h: u32) -> [f64; 3] {
    use crate::{
        effects::{Filter, apply_filter},
        export::{ExportOptions, Format, export},
        frame::Frame,
        project::{Rotate, rotate_rgba},
        settings::Settings,
    };
    let apng = path.extension().is_some_and(|s| s == "png");
    let settings = Settings {
        apng_256_colors: apng,
        ..Settings::default()
    };
    let opt = ExportOptions {
        format: if apng { Format::Apng } else { Format::Gif },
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
