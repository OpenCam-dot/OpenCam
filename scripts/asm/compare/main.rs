//! 결과가 한 바이트라도 다르면 그 자리에서 중단한다. 속도는 두 실행 순서를 바꿔 가며 잰다.
use std::path::Path;
const W: u32 = 640;
const H: u32 = 360;
const N: u32 = 24;

fn make_frames() -> Vec<Vec<u8>> {
    (0..N)
        .map(|frame| {
            let mut data = Vec::with_capacity((W * H * 4) as usize);
            for y in 0..H {
                for x in 0..W {
                    let left = 20 + frame * 18;
                    let top = 30 + (frame * 11) % 180;
                    let pixel = if (left..left + 82).contains(&x) && (top..top + 56).contains(&y) {
                        [32 + (x % 48) as u8, 75 + (y % 78) as u8, 245, 255]
                    } else if y < 28 || x < 44 {
                        [31, 45, 61, 255]
                    } else if y % 31 < 4 && x % 122 < 87 {
                        [54, 64, 85, 255]
                    } else {
                        let shade = ((x / 80 + y / 60) % 5) as u8;
                        [232 + shade * 3, 240 + shade, 252, 255]
                    };
                    data.extend_from_slice(&pixel);
                }
            }
            data
        })
        .collect()
}

fn compare_buffers() {
    let mut seed = 0x714fd33fu32;
    let input: Vec<u8> = (0..3_000_000)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect();
    let mut count = 0;
    let mut bytes = 0;
    for size in [
        (1, 1),
        (3, 5),
        (7, 12),
        (8, 8),
        (9, 17),
        (11, 9),
        (15, 16),
        (16, 17),
        (32, 32),
        (63, 65),
        (79, 143),
        (201, 157),
        (360, 640),
    ] {
        for turn in 0..4 {
            for flags in 0..8 {
                let (padded, hdr, cropped) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
                let a = original::buffers::screen(&input, size, turn, padded, hdr, cropped);
                let b = trial::buffers::screen(&input, size, turn, padded, hdr, cropped);
                assert_eq!(a.len(), b.len());
                assert_eq!(
                    a.iter().zip(&b).position(|(x, y)| x != y),
                    None,
                    "화면 {size:?} 회전 {turn} 설정 {flags}"
                );
                count += 1;
                bytes += a.len();
            }
        }
    }
    println!("동일한 화면 {count}개 / {bytes}바이트");
    count = 0;
    bytes = 0;
    for sample in 0..4 {
        for channels in [1, 2, 4, 6, 8] {
            for n in (0..=65).chain([511, 512, 513, 8191, 32768, 384000]) {
                let data = &input[7..7 + n];
                let a = original::buffers::audio(data, sample, channels);
                let b = trial::buffers::audio(data, sample, channels);
                assert_eq!(a.len(), b.len());
                assert_eq!(
                    a.iter().zip(&b).position(|(x, y)| x != y),
                    None,
                    "소리 형식 {sample} 채널 {channels} 길이 {n}"
                );
                count += 1;
                bytes += a.len();
            }
        }
    }
    println!("동일한 소리 {count}개 / {bytes}바이트");
}

fn compare_edits() {
    let mut count = 0;
    let mut byte_count = 0usize;
    let mut seed = 0x4991289du32;
    for (w, h) in [
        (1, 1),
        (3, 2),
        (7, 13),
        (8, 8),
        (9, 11),
        (13, 11),
        (17, 23),
        (31, 29),
        (32, 32),
        (257, 35),
        (437, 221),
    ] {
        let mut make = || -> Vec<u8> {
            (0..w * h * 4)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as u8
                })
                .collect()
        };
        let mut px = make();
        let other = make();
        for (case, level) in [-55., 0., 21.27, 50., 73.95, 100.].into_iter().enumerate() {
            if case == 2 {
                for p in px.chunks_exact_mut(4) {
                    p[3] = 0;
                }
            }
            if case == 3 {
                px = make();
            }
            if case == 4 {
                for p in px.chunks_exact_mut(4) {
                    p[3] = 255;
                }
            }
            if case == 5 {
                px = make();
            }
            let a = original::cases::edits(&px, &other, w, h, level);
            let b = trial::cases::edits(&px, &other, w, h, level);
            assert_eq!(a.len(), b.len());
            for ((desc, first), (n, second)) in a.iter().zip(&b) {
                assert_eq!(desc, n);
                assert_eq!(first.len(), second.len());
                if let Some(i) = first.iter().zip(second).position(|(u, v)| u != v) {
                    panic!(
                        "{w}x{h} {level} {desc} 위치 {i}, 원본 {} 실험 {}",
                        first[i], second[i]
                    );
                }
                count += 1;
                byte_count += first.len();
            }
        }
    }
    println!("동일한 결과 {count}개 / {byte_count}바이트");
}

fn compare_gif(a_path: &Path, b_path: &Path) {
    let mut total = 0;
    let mut count = 0;
    for (w, h) in [(1, 3), (8, 8), (9, 7), (17, 23), (78, 51)] {
        for case in 0..8 {
            let a = original::cases::gif(w, h, case, a_path);
            let b = trial::cases::gif(w, h, case, b_path);
            assert_eq!(a.len(), b.len(), "{w} {h} {case}");
            assert_eq!(
                a.iter().zip(&b).position(|(x, y)| x != y),
                None,
                "{w}x{h} 설정 {case}"
            );
            total += a.len();
            count += 1;
        }
    }
    println!("동일한 GIF {count}개 / {total}바이트");
}

fn compare_overlays() {
    println!("1920×1080 12장 편집, 한 번 예열 후 순서를 바꿔 10회씩 측정");
    for case in ["부분", "전체", "불투명", "투명", "복제", "페이드", "확대"] {
        let mut old = original::cases::overlay_case(1920, 1080, 12, case);
        let mut new = trial::cases::overlay_case(1920, 1080, 12, case);
        let mut times = [vec![], vec![]];
        for i in 0..=10 {
            let ((ta, a), (tb, b)) = if i % 2 == 0 {
                (old(), new())
            } else {
                let b = new();
                (old(), b)
            };
            assert_eq!(a.len(), b.len());
            for (j, (left, right)) in a.iter().zip(&b).enumerate() {
                assert_eq!((left.delay_ms, left.tags), (right.delay_ms, right.tags));
                assert!(
                    left.rgba() == right.rgba(),
                    "{case} {j}번 프레임이 다릅니다"
                );
            }
            if i > 0 {
                times[0].push(ta);
                times[1].push(tb);
            }
        }
        let [a, b] = times.map(|mut v| {
            v.sort_by(f64::total_cmp);
            (v[4] + v[5]) / 2.
        });
        println!(
            "편집 {case} 중앙값 원본 {a:.3}ms 실험 {b:.3}ms {:.2}배",
            a / b
        );
    }
}

fn main() {
    let source = make_frames();
    let dir = std::env::current_dir().unwrap();
    println!("결과 위치 {}", dir.display());
    let (a, b) = (dir.join("original.gif"), dir.join("experiment.gif"));
    compare_buffers();
    compare_edits();
    if std::env::args().any(|s| s == "--overlays") {
        compare_overlays();
    }
    compare_gif(&a, &b);
    println!(
        "합성 화면 {W}×{H} {N}장, 흑백·오른쪽 90도 회전 적용 여부에 따라 각각 한 번 예열 후 10회 측정"
    );
    for edit in [false, true] {
        let mut samples = [vec![], vec![]];
        let mut sizes = 0;
        for i in 0..11 {
            let (old, new) = if i % 2 == 0 {
                let first = original::cases::pipeline(&source, edit, &a, W, H);
                (first, trial::cases::pipeline(&source, edit, &b, W, H))
            } else {
                let second = trial::cases::pipeline(&source, edit, &b, W, H);
                (original::cases::pipeline(&source, edit, &a, W, H), second)
            };
            let original = std::fs::read(&a).unwrap();
            let trial = std::fs::read(&b).unwrap();
            sizes = original.len();
            assert!(original == trial, "GIF 파일이 서로 다릅니다");
            if i > 0 {
                samples[0].push(old);
                samples[1].push(new);
                println!("편집={edit} 회차={i} 원본={old:.3?} 변환={new:.3?}");
            }
        }
        for (k, items) in samples.iter().enumerate() {
            let medians: Vec<_> = (0..3)
                .map(|index| {
                    let mut vals: Vec<_> = items.iter().map(|s| s[index]).collect();
                    vals.sort_by(f64::total_cmp);
                    (vals[4] + vals[5]) * 0.5
                })
                .collect();
            let name = if k == 0 { "원본" } else { "실험" };
            println!(
                "중앙값 편집={edit} {name} GIF={sizes}바이트 [프레임 준비,저장,전체] ms={medians:.3?}"
            );
        }
    }
}
