//! 화면이나 소리 장치 없이 같은 합성 영상으로 녹화 중 MP4 저장 비용을 잰다.
#![allow(dead_code, unused_imports, unused_mut)]

#[path = "../src-tauri/src/collage.rs"]
mod collage;
#[path = "../src-tauri/src/effects.rs"]
mod effects;
#[path = "../src-tauri/src/export.rs"]
mod export;
#[path = "../src-tauri/src/filters.rs"]
mod filters;
#[path = "../src-tauri/src/frame.rs"]
mod frame;
#[path = "../src-tauri/src/h264.rs"]
mod h264;
#[path = "../src-tauri/src/import.rs"]
mod import;
#[path = "../src-tauri/src/project.rs"]
mod project;
#[path = "../src-tauri/src/settings.rs"]
mod settings;
#[path = "../src-tauri/src/simd/mod.rs"]
mod simd;
#[path = "../src-tauri/src/superres.rs"]
mod superres;

use anyhow::{Result, ensure};
use frame::CaptureFormat;
use h264::Encoder;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

const W: u32 = 1280;
const H: u32 = 720;
const FPS: u32 = 60;
const FRAMES: u32 = 120;

fn pictures() -> Vec<Arc<Vec<u8>>> {
    (0..12)
        .map(|i| {
            let mut px = Vec::with_capacity((W * H * 4) as usize);
            for y in 0..H {
                for x in 0..W {
                    let color = if x.abs_diff(120 + i * 86) < 58 && y.abs_diff(360) < 158 {
                        [30, 176, 254, 255]
                    } else if y % 48 < 3 || x % 128 < 3 {
                        [63, 75, 81, 255]
                    } else {
                        [(x / 7) as u8, (y / 5) as u8, 84, 255]
                    };
                    px.extend_from_slice(&color);
                }
            }
            Arc::new(px)
        })
        .collect()
}

// 화면 캡처 시간과 GPU 검사 시간은 뺀다. FFmpeg 시작·입력·파일 마무리는 포함한다.
fn measure(
    path: &Path,
    input: &[Arc<Vec<u8>>],
    encoder: Encoder,
    keep: bool,
    format: CaptureFormat,
) -> Result<u128> {
    let start = Instant::now();
    let out = export::Mp4Stream::start_with(path, (W, H), FPS, 90, true, encoder, format)?;
    let mut edit = Vec::new();
    for i in 0..FRAMES {
        let px = &input[i as usize % input.len()];
        out.push(px.clone(), 1);
        if keep {
            edit.push(frame::Frame::from_rgba(W, H, px, 0));
        }
    }
    out.finish()?;
    let elapsed = start.elapsed().as_micros();
    let packed: usize = edit.iter().map(frame::Frame::packed_bytes).sum();
    let info = import::probe_video(&path.to_string_lossy())?;
    ensure!(
        (info.width, info.height) == (W, H) && info.duration_ms == 2000 && info.fps.round() == FPS as f32,
        "저장된 영상의 크기·FPS·길이가 다릅니다"
    );
    println!(
        "{}  {format:?}  편집={}  {} µs  압축 픽셀={} B  파일={} B",
        encoder.name(),
        keep,
        elapsed,
        packed,
        path.metadata()?.len()
    );
    std::fs::remove_file(path)?;
    Ok(elapsed)
}

fn main() -> Result<()> {
    ensure!(export::find_ffmpeg().is_some(), "실행 파일 옆이나 PATH에 ffmpeg.exe가 필요합니다");
    let input = pictures();
    let rgb: Vec<_> = input
        .iter()
        .map(|p| {
            let mut bytes = vec![0; p.len() / 4 * 3];
            simd::pack_rgb(p, &mut bytes, false);
            Arc::new(bytes)
        })
        .collect();
    let chosen = h264::choose(true, W, H, (FPS as u64, 1), 90, true);
    println!("{W}×{H}  {FPS} FPS  {FRAMES}장  GPU 우선 선택 결과 {}", chosen.name());
    use CaptureFormat::{Rgb24, Rgba};
    let mut modes = vec![
        (Encoder::Cpu, true, Rgba),
        (Encoder::Cpu, false, Rgba),
        (Encoder::Cpu, false, Rgb24),
    ];
    if chosen != Encoder::Cpu {
        modes.push((chosen, false, Rgba));
        modes.push((chosen, false, Rgb24));
    }
    let mut times = vec![Vec::new(); modes.len()];
    let dir = std::env::temp_dir().join(format!("opencam-mp4-{}-{}", std::process::id(), frame::new_id()));
    std::fs::create_dir(&dir)?;
    let path = dir.join("bench.mp4");
    let run = || -> Result<()> {
        for k in 0..6 {
            println!("회차 {k}");
            for n in 0..modes.len() {
                let i = (k + n) % modes.len();
                let (enc, keep, format) = modes[i];
                let frames = if format == Rgb24 { &rgb } else { &input };
                let us = measure(&path, frames, enc, keep, format)?;
                if k > 0 {
                    times[i].push(us);
                }
            }
        }
        for ((enc, keep, format), mut samples) in modes.into_iter().zip(times) {
            samples.sort();
            println!(
                "{}  {format:?}  편집={}  5회 중앙값 {} µs",
                enc.name(),
                keep,
                samples[2]
            );
        }
        Ok(())
    };
    let result = run();
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_dir(dir);
    result
}
