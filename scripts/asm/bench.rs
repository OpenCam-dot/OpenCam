//! 같은 버퍼로 계산만 재고, 출력 검사는 각 측정이 끝난 뒤에 한다.
#![allow(dead_code, unused_imports)]
#[path = "../../src-tauri/src/capture/bgra.rs"]
mod bgra;
#[path = "../../src-tauri/src/simd/mod.rs"]
mod simd;

use std::hint::black_box;
use std::io::Write;
use std::time::Instant;

fn data(size: usize, mut s: u32) -> Vec<u8> {
    (0..size)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as u8
        })
        .collect()
}

fn main() {
    let file = std::env::args()
        .nth(1)
        .expect("측정값을 쓸 파일이 필요합니다");
    let mut report = std::io::BufWriter::new(std::fs::File::create(file).unwrap());
    let rounds: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let (w, h) = if std::env::args().nth(3).as_deref() == Some("4k") {
        (3840usize, 2160usize)
    } else {
        (1920usize, 1080usize)
    };
    let original = data(w * h * 4, 811);
    let other = data(original.len(), 131);
    let mut work = original.clone();
    let mut output = vec![0u8; original.len()];
    let mut sent = other.clone();

    // 한 번 예열하고, 입력을 원상복구하는 시간은 빼고 잰다.
    macro_rules! measure {
        ($title:literal, $body:expr, $result:expr $(, $prepare:expr)?) => {{
            let mut times = Vec::with_capacity(rounds);
            for i in 0..=rounds {
                work.copy_from_slice(black_box(&original));
                $($prepare;)?
                let start = Instant::now();
                black_box($body);
                black_box(&work);
                black_box(&output);
                let nanos = start.elapsed().as_nanos();
                if i > 0 {
                    times.push(nanos);
                }
            }
            let check: &[u8] = $result;
            let hash = check.iter().fold(0xcbf29ce484222325u64, |a, &v| {
                (a ^ v as u64).wrapping_mul(0x100000001b3)
            });
            write!(report, "{}\t{hash:016x}", $title).unwrap();
            for t in times {
                write!(report, "\t{t}").unwrap();
            }
            writeln!(report).unwrap();
        }};
    }

    measure!(
        "캡처 BGRA",
        {
            for (s, d) in work.chunks_exact(w * 4).zip(output.chunks_exact_mut(w * 4)) {
                bgra::bgra_row_to_rgba(s, d);
            }
        },
        &output
    );
    let mut rgb = vec![0u8; w * h * 3];
    measure!(
        "MP4 캡처 RGB24",
        {
            for (s, d) in work.chunks_exact(w * 4).zip(rgb.chunks_exact_mut(w * 3)) {
                simd::pack_rgb(s, d, true);
            }
        },
        &rgb
    );
    let mut same = vec![0u8; h];
    measure!(
        "캡처 때 정지 화면 비교",
        {
            for ((s, d), keep) in work
                .chunks_exact(w * 4)
                .zip(output.chunks_exact(w * 4))
                .zip(&mut same)
            {
                *keep = simd::same_bgra(s, d) as u8;
            }
        },
        &same
    );
    assert!(same.iter().all(|&x| x == 1));
    let hdr = data(original.len() * 2, 893);
    let lut16: Box<[u8; 65536]> = data(65536, 707).into_boxed_slice().try_into().unwrap();
    measure!(
        "캡처 HDR",
        {
            for (s, d) in hdr.chunks_exact(w * 8).zip(output.chunks_exact_mut(w * 4)) {
                simd::hdr(s, d, &lut16);
            }
        },
        &output
    );
    measure!(
        "세로 화면 BGRA",
        assert!(simd::rotated_screen(
            &work,
            w * 4,
            &mut output,
            h * 4,
            (h, w),
            1,
            None,
        )),
        &output
    );
    measure!(
        "세로 화면 HDR",
        assert!(simd::rotated_screen(
            &hdr,
            w * 8,
            &mut output,
            h * 4,
            (h, w),
            3,
            Some(&lut16),
        )),
        &output
    );
    measure!(
        "화면 일치",
        {
            output[0] = simd::equal(&work, black_box(&original)) as u8;
        },
        &output[..1]
    );
    measure!(
        "바뀐 픽셀",
        {
            output[..8].copy_from_slice(
                &(simd::changed_pixels(&work, &other, 77, 256, usize::MAX) as u64).to_le_bytes(),
            );
        },
        &output[..8]
    );
    let mut palette = simd::Palette::new(
        other
            .chunks_exact(4)
            .enumerate()
            .take(256)
            .map(|(i, p)| [p[0], p[1], p[2], i as u8]),
    );
    palette.prepare(65536);
    measure!(
        "GIF 256색 찾기 65536회",
        {
            for (v, p) in output.iter_mut().take(65536).zip(work.chunks_exact(4)) {
                *v = palette.nearest(p[0], p[1], p[2]);
            }
        },
        &output[..65536]
    );
    measure!(
        "GIF 새 픽셀",
        {
            black_box(simd::gif_update(
                &mut work,
                &mut sent,
                black_box(4),
                Some(&other),
            ));
            black_box(&sent);
        },
        &work,
        sent.copy_from_slice(black_box(&other))
    );
    measure!("반전", simd::invert(&mut work), &work);
    measure!("흑백", simd::grayscale(&mut work, None), &work);
    measure!(
        "채도",
        simd::tone(&mut work, simd::Tone::Saturation(black_box(1.43))),
        &work
    );
    measure!(
        "세피아",
        simd::tone(&mut work, simd::Tone::Sepia(black_box(0.7))),
        &work
    );
    measure!(
        "두 색",
        simd::tone(&mut work, simd::Tone::Duo([51, 150, 209], [192, 243, 80])),
        &work
    );
    measure!(
        "크로마키",
        simd::chroma(&mut work, [124, 172, 90], black_box(120.35), None),
        &work
    );
    measure!(
        "보이는 색 합계",
        {
            for (d, v) in output
                .chunks_exact_mut(8)
                .zip(simd::sum(&work, simd::Weight::Visible))
            {
                d.copy_from_slice(&v.to_ne_bytes());
            }
        },
        &output[..32]
    );
    measure!(
        "가중치 색 합계",
        {
            for (d, v) in output
                .chunks_exact_mut(8)
                .zip(simd::sum(&work, simd::Weight::Alpha))
            {
                d.copy_from_slice(&v.to_ne_bytes());
            }
        },
        &output[..32]
    );
    let lut: [[u8; 256]; 3] =
        std::array::from_fn(|k| std::array::from_fn(|v| ((17 + k) * v + k) as u8));
    measure!("색상 표", simd::table(&mut work, black_box(&lut)), &work);
    let lum = simd::luminance(&other);
    measure!(
        "만화 윤곽선",
        simd::outline(&lum, &mut work, w, h, black_box(108.)),
        &work
    );
    let mask: Vec<_> = lum.into_iter().map(|x| x / 255.).collect();
    measure!(
        "배경 흐림 합성",
        simd::mask_rgb(&mut work, Some(&other), &mask),
        &work
    );
    measure!(
        "비네팅·그림자",
        simd::mask_rgb(&mut work, None, &mask),
        &work
    );
    measure!("콜라주 합성", simd::over(&other, &mut work), &work);
    measure!(
        "그리기·삽입",
        simd::overlay(&other, &mut work, black_box(1.0)),
        &work
    );
    measure!(
        "삽입 페이드",
        simd::overlay(&other, &mut work, black_box(0.37)),
        &work
    );
    measure!(
        "두 배 확대 합성",
        simd::scale_overlay(
            &other[..w * h],
            ((w / 2) as u32, (h / 2) as u32),
            &mut work,
            (w as u32, h as u32),
            (w as f32 / 2., h as f32 / 2.),
            black_box(2.),
            black_box(1.),
        ),
        &work
    );
    measure!(
        "회전 합성",
        simd::rotate_overlay(
            &other,
            (w as u32, h as u32),
            &mut work,
            (w as u32, h as u32),
            (w as f32 / 2., h as f32 / 2.),
            black_box(0.79),
            black_box(0.23),
            black_box(0.76),
        ),
        &work
    );
    measure!("배경 합성", simd::flatten(&mut work, [17, 130, 54]), &work);
    measure!("알파 곱", simd::premultiply(&mut work), &work);
    measure!("알파 복원", simd::unpremultiply(&mut work), &work);
    measure!(
        "화면 전환",
        simd::mix(&mut work, simd::Mix::Rgb(&other), black_box(0.45)),
        &work
    );
    measure!(
        "90도 회전",
        simd::transpose(&work, &mut output, w, h, true, false),
        &output
    );
    measure!("180도 회전", simd::reverse(&work, &mut output), &output);
    let n = 640 * 360 * 4;
    measure!(
        "노이즈 감소 640×360",
        simd::median(&work[..n], &mut output[..n], 640, 360),
        &output[..n]
    );
    measure!(
        "흐리기 640×360",
        simd::blur(&mut work[..n], 640, 360, 8, 3),
        &work[..n]
    );

    let samples: Vec<_> = original
        .iter()
        .take(96_000)
        .flat_map(|&v| (v as f32 / 127. - 1.).to_le_bytes())
        .collect();
    let mut pcm = Vec::with_capacity(samples.len() / 2);
    measure!(
        "소리 변환 48kHz 1초",
        {
            pcm.clear();
            simd::stereo16(black_box(&samples), &mut pcm);
            black_box(&pcm);
        },
        &pcm
    );

    let floats = |n| {
        original
            .iter()
            .take(n)
            .map(|&v| if v < 64 { 0. } else { v as f32 / 255. - 0.5 })
            .collect::<Vec<_>>()
    };
    let weights = floats(64 * 32);
    let input = floats(64 * 4096);
    let mut result = [0u8; 128];
    measure!(
        "확대 64→32 채널 4096회",
        {
            let mut totals = [0.; 32];
            for group in input.chunks_exact(64) {
                simd::accumulate(&mut totals, black_box(group), black_box(&weights));
            }
            for (pixel, out) in totals.iter().zip(result.chunks_exact_mut(4)) {
                out.copy_from_slice(&pixel.to_ne_bytes());
            }
            black_box(&result);
        },
        &result
    );
    report.flush().unwrap();
}
