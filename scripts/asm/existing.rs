//! 합성 입력을 쓰고, 준비와 비교 시간을 제외한 개별 작업의 시간을 기록한다.
#![allow(dead_code, unused_imports)]
mod effects;
mod filters;
mod frame;
mod project;
mod simd;
mod superres;
mod canvas {
    use crate::{effects::Rgb, frame::Frame};
    use anyhow::{Result, bail};
    use serde::Deserialize;
    include!("collage.rs");

    pub fn draw(w: u32, h: u32, border: bool, image: Option<&(u32, u32, Vec<u8>)>) -> Vec<u8> {
        let o = CollageOptions {
            cols: 3,
            rows: 2,
            width: w,
            height: h,
            gap: 10,
            margin: 8,
            roundness: 0,
            background: [48, 179, 198],
            background_alpha: 221,
            draw_border: border,
            border_color: [22, 30, 211],
            play: PlayMode::Hold,
        };
        let pixels = base_canvas(&o, &cells(&o), image);
        // 새 버전에서는 배경 크기가 맞지 않으면 오류를 돌려준다.
        #[cfg(feature = "after")]
        let pixels = pixels.unwrap();
        pixels
    }
}
mod export {
    use imagequant::RGBA;
    include!("export.rs");
    pub struct Groups(Option<(Vec<GifColor>, Vec<GifRun>)>);
    pub fn group(input: &[RGBA]) -> Groups {
        Groups(group_colors(input))
    }
    pub fn summary(groups: &Groups) -> Vec<u8> {
        let Some((colors, runs)) = &groups.0 else {
            return Vec::new();
        };
        let mut data = Vec::new();
        for c in colors {
            data.extend([c.color.r, c.color.g, c.color.b, c.color.a]);
            data.extend(c.count.to_le_bytes());
        }
        for r in runs {
            data.extend(r.0.to_le_bytes());
        }
        data
    }
    pub fn palette(from: &[RGBA], to: &[RGBA]) -> [u8; 256] {
        palette_map(from, to)
    }
}
mod audio {
    include!("audio.rs");
    pub fn convert(data: &[u8], channels: usize, bits: u32, out: &mut Vec<u8>) {
        let sample = match bits {
            16 => Sample::I16,
            24 => Sample::I24,
            32 => Sample::I32,
            _ => Sample::F32,
        };
        to_stereo16(
            &Format {
                sample,
                channels,
                rate: 48000,
            },
            data,
            out,
        );
    }
}
mod lens {
    include!("lens.rs");
    pub fn draw(src: &[u8], n: i32, dst: &mut [u8]) {
        render(src, n, dst, n * ZOOM);
    }
}
mod cursor {
    include!("cursor.rs");
    pub fn draw(dst: &mut [u8], bytes: usize, r: i32, ring: bool) {
        blend_circle(
            dst,
            Rect { w: 128, h: 128 },
            bytes,
            (65, 63),
            r,
            0x235ab7,
            if ring { 0.8 } else { 0.35 },
            ring,
        );
    }
}

use effects::{Filter, Region, ZoomFx, ZoomScale};
use std::{hint::black_box, sync::Arc, time::Instant};

fn data(n: usize, mut s: u32) -> Vec<u8> {
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as u8
        })
        .collect()
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let rounds: usize = args[1].parse().unwrap();
    let (w, h) = if args[2] == "4k" {
        (3840u32, 2160u32)
    } else {
        (1920, 1080)
    };
    let bytes = (w * h * 4) as usize;
    let original = data(bytes, 89);
    let other = data(bytes, 971);
    let mut work = original.clone();

    macro_rules! measure {
        ($name:expr, $prepare:expr, $job:expr, $result:expr) => {{
            let label = $name;
            if args[3].split(',').any(|s| label.contains(s)) {
                let mut times = Vec::with_capacity(rounds);
                for i in 0..=rounds {
                    $prepare;
                    let t = Instant::now();
                    black_box($job);
                    let elapsed = t.elapsed().as_nanos();
                    if i > 0 {
                        times.push(elapsed);
                    }
                }
                let check: &[u8] = $result;
                let hash = check.iter().fold(0xcbf29ce484222325u64, |a, &v| {
                    (a ^ v as u64).wrapping_mul(0x100000001b3)
                });
                print!("{label}\t{hash:016x}");
                for ns in times {
                    print!("\t{ns}");
                }
                println!();
            }
        }};
    }

    let region = Region {
        x: 39,
        y: 47,
        w: (w / 3) as i32,
        h: (h / 3) as i32,
        ellipse: false,
    };
    let reset = |px: &mut [u8]| px.copy_from_slice(black_box(&original));
    measure!(
        "비네팅",
        reset(&mut work),
        effects::apply_filter(&mut work, w, h, &Filter::Vignette { amount: 71. }),
        &work
    );
    measure!(
        "배경 흐림",
        reset(&mut work),
        filters::iris_blur(&mut work, w, h, 42., 57., 25., 23., 9, 37.),
        &work
    );
    let z = ZoomFx {
        region,
        scale: ZoomScale::Full,
        to_center: true,
        shadow: true,
        spread: 60.,
        total_ms: 2000,
        intro_ms: 300,
        outro_ms: 300,
    };
    measure!(
        "줌과 그림자",
        reset(&mut work),
        effects::draw_zoom(&mut work, w, h, &z, 0.65),
        &work
    );
    let center = (w as f32 * 0.51, h as f32 * 0.48);
    for scale in [0.71, 1.6] {
        measure!(
            format!("배율 {scale}"),
            reset(&mut work),
            simd::scale_overlay(&other, (w, h), &mut work, (w, h), center, scale, 0.93),
            &work
        );
    }
    for (angle, scale) in [(0.037, 1.), (0.7, 0.68)] {
        measure!(
            format!("회전 {angle}"),
            reset(&mut work),
            simd::rotate_overlay(
                &other,
                (w, h),
                &mut work,
                (w, h),
                center,
                scale,
                angle,
                0.86
            ),
            &work
        );
    }
    for radius in [8, 36, 120, 480] {
        measure!(
            format!("둥근 모서리 {radius}"),
            reset(&mut work),
            effects::round_corners(&mut work, w, h, radius),
            &work
        );
    }
    for size in [3, 12, 32, 97] {
        for selected in [
            None,
            Some(Region {
                ellipse: true,
                ..region
            }),
        ] {
            let area = if selected.is_some() {
                "타원"
            } else {
                "전체"
            };
            measure!(
                format!("모자이크 {area} {size}"),
                reset(&mut work),
                effects::apply_filter(
                    &mut work,
                    w,
                    h,
                    &Filter::Mosaic {
                        size,
                        region: selected
                    }
                ),
                &work
            );
        }
    }
    for cell in [6, 12, 32] {
        measure!(
            format!("아스키 {cell}"),
            reset(&mut work),
            filters::ascii(&mut work, w, h, cell, true),
            &work
        );
    }
    for ellipse in [false, true] {
        measure!(
            if ellipse {
                "타원 지우개"
            } else {
                "사각 지우개"
            },
            reset(&mut work),
            filters::eraser(&mut work, w, h, Region { ellipse, ..region }),
            &work
        );
    }
    let mut screen = original.clone();
    for (i, p) in screen.chunks_exact_mut(4).enumerate() {
        if i % (w as usize) < w as usize / 2 {
            p.copy_from_slice(&[10, 210, 30, 255]);
        }
    }
    for (name, input) in [("배경 크로마키", &screen), ("잡음 크로마키", &original)] {
        measure!(
            name,
            work.copy_from_slice(input),
            filters::chroma_key(&mut work, w, h, [10, 210, 30], 17., true, None),
            &work
        );
    }
    let mut score = 0f32;
    reset(&mut work);
    screen[..bytes - 32 * w as usize * 4].copy_from_slice(&original[..bytes - 32 * w as usize * 4]);
    for (label, a, b) in [
        ("같은 화면", &original, &work),
        ("일부 변경", &screen, &original),
        ("전체 변경", &original, &other),
    ] {
        measure!(
            format!("영상 요약 {label}"),
            (),
            {
                for _ in 0..32 {
                    score = black_box(project::change_ratio(black_box(a), black_box(b), w, h));
                }
            },
            &score.to_le_bytes()
        );
    }
    for factor in [2, 3, 4] {
        let mut dst = Vec::new();
        let (sw, sh) = (w / factor, h / factor);
        let input = &original[..(sw * sh) as usize * 4];
        measure!(
            format!("픽셀 확대 {factor}배"),
            drop(std::mem::take(&mut dst)),
            {
                dst = project::resize_rgba(sw, sh, input, w, h, false);
            },
            &dst
        );
        measure!(
            format!("픽셀 축소 {factor}배"),
            drop(std::mem::take(&mut dst)),
            {
                dst = project::resize_rgba(w, h, &original, sw, sh, false);
            },
            &dst
        );
    }
    for (label, dw, dh, smooth) in [
        ("픽셀 임의 축소", w * 3 / 5, h * 3 / 5, false),
        ("부드러운 축소", w / 2, h / 2, true),
    ] {
        let mut dst = Vec::new();
        measure!(
            label,
            drop(std::mem::take(&mut dst)),
            {
                dst = project::resize_rgba(w, h, &original, dw, dh, smooth);
            },
            &dst
        );
    }
    if args[3].split(',').any(|s| {
        ["GIF 색 묶기", "APNG 색 번호", "APNG 색 적용"]
            .iter()
            .any(|t| t.contains(s) || s.contains(t))
    }) {
        use imagequant::RGBA;
        let pixels = |p: &[u8]| {
            p.chunks_exact(4)
                .map(|v| RGBA::new(v[0], v[1], v[2], v[3]))
                .collect::<Vec<_>>()
        };
        let mut gif = pixels(&original);
        let mut groups = export::group(&[]);
        for mode in ["사진", "단색 배경", "투명", "줄무늬", "무늬"] {
            if mode != "사진" {
                for (i, p) in gif.iter_mut().enumerate() {
                    let x = i % w as usize;
                    let v = (x / (if mode == "무늬" { 1 } else { 64 })) as u8;
                    *p = match mode {
                        "단색 배경" if x < w as usize * 9 / 10 => RGBA::new(70, 30, 10, 255),
                        "투명" => RGBA::new(x as u8, 0, 0, 0),
                        _ => RGBA::new(v, v, v, 255),
                    };
                }
            }
            measure!(
                format!("GIF 색 묶기 {mode}"),
                (),
                {
                    groups = export::group(black_box(&gif));
                },
                &export::summary(&groups)
            );
        }
        let from = pixels(&original[..1024]);
        let to = pixels(&other[..1024]);
        let mut table = [0; 256];
        for count in [16, 256] {
            measure!(
                format!("APNG 색 번호 {count}색"),
                (),
                {
                    for _ in 0..16 {
                        table = black_box(export::palette(
                            black_box(&from[..count]),
                            black_box(&to[..count]),
                        ));
                    }
                },
                &table
            );
        }
        measure!(
            "APNG 색 적용",
            work[..bytes / 4].copy_from_slice(&original[..bytes / 4]),
            export::remap(
                &mut work[..bytes / 4],
                black_box(std::array::from_fn(|i| other[i]))
            ),
            &work[..bytes / 4]
        );
    }
    let snap = Arc::new(original[..bytes / 4 * 3].to_vec());
    let mut shot = Arc::new(Vec::new());
    measure!(
        "MP4 현재 화면",
        black_box(&shot),
        {
            shot = frame::CaptureFormat::Rgb24.snapshot(Arc::clone(black_box(&snap)));
        },
        &shot
    );
    for n in [81, 161] {
        let mut dst = vec![0; (n * n * 36) as usize];
        measure!(
            format!("돋보기 {}", n * 3),
            dst.fill(0),
            lens::draw(&original[..(n * n * 4) as usize], n, &mut dst),
            &dst
        );
    }
    for b in [3, 4] {
        for ring in [false, true] {
            let mut dst = vec![0; 128 * 128 * b];
            measure!(
                format!("커서 {b}바이트 테두리 {ring}"),
                dst.copy_from_slice(&original[..128 * 128 * b]),
                {
                    for _ in 0..64 {
                        cursor::draw(black_box(&mut dst), b, if ring { 18 } else { 22 }, ring);
                    }
                },
                &dst
            );
        }
    }
    for (channels, bits) in [
        (1, 0),
        (6, 0),
        (8, 0),
        (1, 16),
        (2, 24),
        (2, 32),
        (6, 16),
        (8, 24),
    ] {
        let len = channels * (if bits == 0 { 4 } else { bits / 8 }) as usize * 481;
        let mut out = Vec::with_capacity(481 * 4);
        measure!(
            format!("소리 {channels}채널 {bits}"),
            out.clear(),
            {
                for _ in 0..128 {
                    out.clear();
                    audio::convert(black_box(&other[..len]), channels, bits, &mut out);
                    black_box(&out);
                }
            },
            &out
        );
    }
    let mut up = Vec::new();
    for factor in [2, 3, 4] {
        measure!(
            format!("초해상도 {factor}배"),
            up.clear(),
            {
                up = superres::upscale_rgba(192, 108, &original[..192 * 108 * 4], factor).2;
            },
            &up
        );
    }

    let mut frames = Vec::new();
    measure!(
        "단색 영상",
        frames.clear(),
        {
            frames = canvas::blank(w, h, 30., 10., black_box([48, 179, 198, 221])).unwrap();
        },
        &frames[0].rgba()
    );
    let background = (w, h, original);
    for (name, border, image) in [
        ("단색", false, None),
        ("테두리", true, None),
        ("그림과 테두리", true, Some(&background)),
    ] {
        let mut canvas = Vec::new();
        measure!(
            format!("콜라주 {name}"),
            drop(std::mem::take(&mut canvas)),
            {
                canvas = canvas::draw(w, h, border, image);
            },
            &canvas
        );
    }
    // 짧은 색 구간에서 벡터 계산을 준비하는 시간이 더 길어지는지 따로 잰다.
    for (width, alternate) in [
        (2, false),
        (4, false),
        (8, false),
        (16, false),
        (1, true),
        (4, true),
    ] {
        let mode = if alternate {
            "투명 교대"
        } else {
            "짧은 구간"
        };
        let label = format!("GIF {mode} {width}");
        if !args[3].split(',').any(|s| label.contains(s)) {
            continue;
        }
        let gif: Vec<_> = (0..w * h)
            .map(|i| {
                let v = ((i % w) / width) as u8;
                if alternate {
                    imagequant::RGBA::new(11, 20, 9, if v % 2 == 0 { 255 } else { 0 })
                } else {
                    imagequant::RGBA::new(v, v, v, 255)
                }
            })
            .collect();
        let mut groups = export::group(&[]);
        measure!(
            label,
            (),
            {
                groups = export::group(black_box(&gif));
            },
            &export::summary(&groups)
        );
    }
}
