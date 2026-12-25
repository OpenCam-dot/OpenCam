//! 저장: GIF(libimagequant) / WebP / APNG / MP4·WebM·AVIF(내장 FFmpeg) / PNG 연속 이미지.
//! 저장 전 "파일 크기 줄이기"(FPS 제한, 비슷한 이미지 건너뛰기, 크기 %)와 진행 막대 넣기도 여기서 한다.

use crate::frame::{CaptureFormat, Frame};
use crate::h264::{self, Encoder as H264};
use crate::project::{find_similar_until, resize_rgba};
use crate::settings::Settings;
use anyhow::{Context, Result, anyhow, bail};
use opencam_media::command as ffmpeg;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// 덮어쓰기를 물어본 파일의 실제 이름과 그때의 상태. 연속 이미지의 번호까지 포함한다.
pub type Overwrites = std::collections::HashMap<PathBuf, String>;

#[derive(Debug)]
pub struct SavedFiles {
    pub paths: Vec<PathBuf>,
    pub versions: Overwrites,
}

/// 경로와 크기, 저장 시각이 같아도 Windows가 부여한 파일 번호로 구별한다.
#[cfg(windows)]
fn opened_id(file: &std::fs::File) -> Result<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)? };
    if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT).0 != 0
        || (info.nFileIndexHigh, info.nFileIndexLow) == (0, 0)
    {
        bail!("원본 파일을 확인할 수 없습니다");
    }
    Ok((info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
}

#[cfg(windows)]
fn opened_state(file: &std::fs::File) -> Result<FileState> {
    let id = opened_id(file)?;
    let meta = file.metadata()?;
    Ok(FileState { id, len: meta.len(), modified: meta.modified().ok(), readonly: meta.permissions().readonly() })
}

#[cfg(windows)]
pub(crate) fn media_version(file: &std::fs::File) -> Result<String> {
    Ok(opened_state(file)?.version())
}

pub(crate) fn media_version_at(path: &Path) -> Result<String> {
    file_version(path)?.context("파일이 없습니다")
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Gif,
    Webp,
    Apng,
    Mp4,
    Webm,
    Png,
    Avif,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Gif => "gif",
            Format::Webp => "webp",
            Format::Apng => "png",
            Format::Mp4 => "mp4",
            Format::Webm => "webm",
            Format::Png => "png",
            Format::Avif => "avif",
        }
    }
}

/// 저장할 때 바꿀 수 있는 옵션 (저장 창에서 넘어온다)
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ExportOptions {
    pub format: Format,
    pub quality: u8,
    pub limit_fps: Option<u32>,
    pub skip_similar: Option<u32>,
    pub skip_similar_time_limit_ms: Option<u32>,
    pub resize_percent: u32,
    pub embed_progress: bool,
    /// GIF에서 꼭 지킬 색들 (팔레트에 고정).
    #[serde(default)]
    pub protect_colors: Vec<[u8; 3]>,
    /// GIF를 20ms 간격(50 FPS)으로 다시 뽑는다. 20ms보다 짧은 프레임은 GIF에 쓸 수 없어서.
    #[serde(default)]
    pub gif_fit_50fps: bool,
}

/// 용량에 맞추기: 목표 크기와 알아서 바꿔도 되는 항목 (저장 창에서 넘어온다).
/// 바꿔도 되는 항목은 사용자가 정한 값 대신 가장 큰 값(화질 100, 원래 FPS, 원래 크기)부터 찾는다.
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FitOptions {
    pub target_bytes: u64,
    pub allow_quality: bool,
    pub allow_fps: bool,
    pub allow_resize: bool,
    /// 내려가도 되는 가장 낮은 화질·FPS·이미지 크기(%)
    pub min_quality: u8,
    pub min_fps: u32,
    pub min_resize: u32,
}

/// 용량에 맞추기로 실제로 쓴 설정. fitted가 false면 다 낮춰도 목표보다 크다.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FitInfo {
    pub quality: u8,
    /// FPS를 제한했으면 실제로 나오는 FPS (제한 값이 아니라 프레임을 합친 결과)
    pub limit_fps: Option<u32>,
    pub resize_percent: u32,
    pub fitted: bool,
    pub target_bytes: u64,
}

/// 용량에 맞추기 단계 수. 0단계는 가장 큰 설정, 마지막 단계는 모두 최소값
const FIT_LEVELS: u32 = 60;

/// 시험해 볼 설정 목록. 맨 앞이 가장 크고 뒤로 갈수록 작아진다. 바꿔도 되는 항목을 모두 같은 비율로 함께 낮춘다
/// (한 가지만 끝까지 낮추면 화질만 뭉개지고 크기는 그대로인 결과가 나오기 쉬워서).
/// 바꿔도 되는 항목은 사용자가 정한 값을 무시하고 가장 큰 값에서 시작해 사용자가 정한 최소값까지 간다:
/// 화질 100 → 최소, 이미지 크기 100% → 최소, FPS는 제한·비슷한 장면 건너뛰기 없이 원래대로 → 최소.
/// FPS는 프레임을 합쳐 줄이므로 원래의 1/2, 1/3…만 나온다. 같은 배율로 줄인 값에 가장 가까운 것을 고른다.
/// 바꾸면 안 되는 항목은 사용자가 정한 값 그대로다. 앞 단계와 같은 설정은 빼므로 모든 항목이 뒤로 갈수록 같거나 작다.
fn fit_ladder(frames: &[Frame], opt: &ExportOptions, fit: &FitOptions) -> Vec<ExportOptions> {
    let mut base = opt.clone();
    if fit.allow_fps {
        base.limit_fps = None;
        base.skip_similar = None;
        base.skip_similar_time_limit_ms = None;
    }
    // 원래 FPS: 프레임 시간의 가운데 값으로 셈. FPS 제한은 프레임을 n장씩 합쳐 지키므로 원래 FPS의 1/n만 나온다
    let d = median_delay(frames);
    let cap = 1000.0 / f64::from(d);
    let min_q = f64::from(fit.min_quality.clamp(1, 100));
    let min_r = f64::from(fit.min_resize.clamp(1, 100));
    let min_fps = f64::from(fit.min_fps.max(1));
    // 최소 FPS를 지키면서 합칠 수 있는 가장 많은 장 수
    let max_n = ((cap / min_fps).floor() as u32).max(1);

    let mut steps: Vec<ExportOptions> = vec![];
    for k in 0..=FIT_LEVELS {
        let t = f64::from(k) / f64::from(FIT_LEVELS);
        let mut step = base.clone();
        if fit.allow_quality {
            step.quality = (100.0 - t * (100.0 - min_q)).round() as u8;
        }
        if fit.allow_resize {
            step.resize_percent = (100.0 - t * (100.0 - min_r)).round() as u32;
        }
        if fit.allow_fps && max_n > 1 {
            // 원래 FPS에서 최소 FPS까지 같은 배율로 줄인 값에 가장 가까운, 실제로 나오는 FPS(1/n)를 고른다
            let want = cap * (min_fps / cap).powf(t);
            let n = ((cap / want).round() as u32).clamp(1, max_n);
            step.limit_fps = (n > 1).then(|| limit_for_merge(d, n));
        }
        let same = steps.last().is_some_and(|p: &ExportOptions| {
            (p.quality, p.limit_fps, p.resize_percent) == (step.quality, step.limit_fps, step.resize_percent)
        });
        if !same {
            steps.push(step);
        }
    }
    steps
}

/// 프레임 시간의 가운데 값(ms)
fn median_delay(frames: &[Frame]) -> u32 {
    let mut delays: Vec<u32> = frames.iter().map(|f| f.delay_ms.max(1)).collect();
    delays.sort_unstable();
    delays.get(delays.len() / 2).copied().unwrap_or(100)
}

/// 프레임 시간이 d ms인 녹화에서 n장씩 합쳐지게 하는 FPS 제한 값 (`prepare`는 1000/제한 ms가 찰 때까지 합친다)
fn limit_for_merge(d: u32, n: u32) -> u32 {
    1000u32.div_ceil(d.max(1) * n.max(1)).max(1)
}

/// FPS 제한 값을 주면 프레임 시간이 d ms인 녹화에서 실제로 나오는 FPS
fn actual_fps(d: u32, limit: u32) -> u32 {
    let n = (1000 / limit.max(1)).div_ceil(d.max(1)).max(1);
    (1000.0 / f64::from(d.max(1) * n)).round() as u32
}

/// 진행 표시용 설정 설명: "화질 70, 15 FPS, 크기 90%". FPS는 제한 값이 아니라 실제로 나오는 값 (d는 프레임 시간 가운데 값)
fn fit_step_text(step: &ExportOptions, d: u32) -> String {
    let fps = step.limit_fps.map_or("FPS 그대로".to_string(), |v| format!("{} FPS", actual_fps(d, v)));
    format!("화질 {}, {fps}, 크기 {}%", step.quality, step.resize_percent)
}

/// 실제로 저장해 본 크기로 다음에 저장해 볼 단계를 고른다. 그만해도 되면 None.
/// 단계가 하나 바뀔 때 파일 크기가 몇 배가 되는지를 실제 저장 두 번(없으면 예상 크기들)으로 어림해서,
/// 목표의 95%에 닿을 단계로 한 번에 건너뛴다. 목표를 넘은 단계와 목표 안에 든 단계 사이에서만 고른다.
/// probes는 예상해 본 (단계, 예상 크기), real은 실제로 저장해 본 (단계, 크기)다.
fn next_fit_index(len: usize, target: u64, probes: &[(usize, f64)], real: &[(usize, u64)]) -> Option<usize> {
    // 목표 안에 든 가장 큰 설정(번호가 작은 것)과 목표를 넘은 가장 작은 설정(번호가 큰 것)
    let best = real.iter().filter(|r| r.1 <= target).min_by_key(|r| r.0).copied();
    let over = real.iter().filter(|r| r.1 > target).max_by_key(|r| r.0).copied();
    let lo = over.map_or(0, |o| o.0 + 1);
    let (anchor, hi) = match best {
        // 목표의 90% 넘게 찼으면 충분하다
        Some(b) if u128::from(b.1) * 100 >= u128::from(target) * 90 => return None,
        Some(b) => (b, b.0.checked_sub(1)?),
        None => (over?, len.checked_sub(1)?),
    };
    if lo > hi {
        return None;
    }
    let ln = |v: f64| v.max(1.0).ln();
    // 단계 하나에 ln(크기)가 얼마나 줄어드나 (음수). 실제 저장 중 기준과 가장 가까운 것, 없으면 예상 크기들로
    let from_real = real
        .iter()
        .filter(|r| r.0 != anchor.0)
        .min_by_key(|r| r.0.abs_diff(anchor.0))
        .map(|r| (ln(r.1 as f64) - ln(anchor.1 as f64)) / (r.0 as f64 - anchor.0 as f64));
    let from_probes = || {
        let n = probes.len() as f64;
        let (sx, sy) = probes.iter().fold((0.0, 0.0), |(sx, sy), p| (sx + p.0 as f64, sy + ln(p.1)));
        let (mx, my) = (sx / n, sy / n);
        let (cov, var) = probes.iter().fold((0.0, 0.0), |(c, v), p| {
            let dx = p.0 as f64 - mx;
            (c + dx * (ln(p.1) - my), v + dx * dx)
        });
        (var > 0.0).then(|| cov / var)
    };
    let slope = from_real.filter(|s| *s < 0.0).or_else(|| from_probes().filter(|s| *s < 0.0));
    let aim = target as f64 * 0.95;
    let guess = match slope {
        Some(sl) => (anchor.0 as f64 + (ln(aim) - ln(anchor.1 as f64)) / sl).ceil(),
        // 어림할 수 없으면 한 단계씩
        None if best.is_some() => anchor.0 as f64 - 1.0,
        None => anchor.0 as f64 + 1.0,
    };
    Some((guess.max(lo as f64) as usize).clamp(lo, hi))
}

/// 목표 크기 안에 들어오도록 설정을 낮춰 저장한다 (GIF·WebP만).
/// 먼저 녹화의 일부(고르게 뽑은 5구간, 약 1/5)만 저장해 보고 길이 비율로 전체 크기를 짐작해서,
/// 목표의 95% 안에 드는 가장 덜 낮춘 설정을 반씩 좁혀 찾는다. 그 설정으로 실제로 저장해 보고,
/// 목표를 넘거나 목표의 90%도 안 되면 실제 크기로 몇 단계를 옮길지 어림해 한 번에 건너뛴다(`next_fit_index`, 전체 저장은 최대 4번).
/// 목표 안에 든 것 중 가장 큰 설정을 남기고, 끝까지 넘으면 가장 작게 해 본 결과를 저장한다.
/// 저장은 임시 폴더에 한 뒤 옮기므로, 중간에 실패해도 원래 있던 파일은 그대로다.
pub fn export_fit(
    frames: &[Frame],
    path: &Path,
    opt: &ExportOptions,
    fit: &FitOptions,
    s: &Settings,
    confirmed: Option<&Overwrites>,
    progress: Progress,
) -> Result<(SavedFiles, FitInfo)> {
    if !matches!(opt.format, Format::Gif | Format::Webp) {
        bail!("용량에 맞추기는 GIF와 WebP만 사용할 수 있습니다");
    }
    if frames.is_empty() {
        bail!("저장할 프레임이 없습니다");
    }
    // 여러 번 저장해 보는 동안에도 사용자가 고른 원본은 바뀔 수 있다.
    let before = original(path, confirmed)?;
    // 무손실 WebP의 "화질"은 압축에 들이는 수고라서 100이 가장 작다. 낮추면 오히려 커지므로 화질은 건드리지 않는다.
    let lossless = opt.format == Format::Webp && s.webp_lossless;
    let fit = &FitOptions { allow_quality: fit.allow_quality && !lossless, ..fit.clone() };
    let steps = fit_ladder(frames, opt, fit);
    // 모든 항목이 최소값인 설정. 아래에서 고른 설정들이 다 목표를 넘으면 마지막으로 이것을 저장해 본다.
    let floor = steps.last().cloned();
    let same_step = |a: &ExportOptions, b: &ExportOptions| {
        (a.quality, a.limit_fps, a.resize_percent, a.skip_similar) == (b.quality, b.limit_fps, b.resize_percent, b.skip_similar)
    };
    let d = median_delay(frames);
    let whole = frames.len() <= 40;
    // 구간마다 따로 저장해 크기를 더한다. WebP 인코더는 한 번에 코어 하나만 쓰므로 구간을 나란히 돌리면 빠르다.
    let segments: Vec<&[Frame]> = if whole {
        vec![frames]
    } else {
        let len = (frames.len() / 25).max(2);
        (0..5)
            .map(|i| {
                let start = (frames.len() - len) * i / 4;
                &frames[start..start + len]
            })
            .collect()
    };
    let duration = |fs: &[Frame]| -> u128 { fs.iter().map(|f| u128::from(f.delay_ms)).sum() };
    let total_ms = duration(frames);
    let sample_ms: u128 = segments.iter().map(|seg| duration(seg)).sum();
    let aim = u128::from(fit.target_bytes) * 95 / 100;

    // 짐작은 진행률 0~50%. 반씩 좁히므로 한 번 찾을 때 대략 log2(단계 수)번 한다 (FPS를 바꾸면 두 번 찾는다).
    let refine = fit.allow_fps && (fit.allow_quality || fit.allow_resize);
    let rounds = (steps.len() as f32).log2().ceil().max(1.0) * if refine { 2.0 } else { 1.0 };
    let mut tries = 0usize;
    // 목표의 95% 안에 드는 가장 큰 단계를 반씩 좁혀 찾는다. 예상해 본 (단계, 예상 크기)도 돌려준다
    let mut search = |steps: &[ExportOptions]| -> Result<(usize, Vec<(usize, f64)>)> {
        let (mut low, mut high) = (0usize, steps.len());
        let mut probes: Vec<(usize, f64)> = vec![];
        while low < high {
            check_cancel()?;
            let mid = (low + high) / 2;
            let step = &steps[mid];
            progress((tries as f32 / rounds * 0.5).min(0.49), "예상 크기 계산 중");
            let sizes = segments.par_iter().map(|seg| estimate_size(seg, step, s)).collect::<Result<Vec<_>>>()?;
            let size: u128 = sizes.into_iter().map(u128::from).sum();
            let estimate = if whole || sample_ms == 0 { size } else { size.saturating_mul(total_ms) / sample_ms };
            tries += 1;
            probes.push((mid, estimate as f64));
            let msg = format!("{tries}번째 예상 - {} → 예상 {:.1}MB", fit_step_text(step, d), estimate as f64 / 1_000_000.0);
            progress((tries as f32 / rounds * 0.49).min(0.49), &msg);
            if estimate <= aim {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        Ok((low.min(steps.len() - 1), probes))
    };
    let (found, probes) = search(&steps)?;
    // FPS는 원래의 1/2, 1/3…로만 줄어서 한 단계에 크기가 뚝 떨어질 수 있다. FPS를 줄였으면 그 FPS로 고정하고
    // 화질·크기를 처음부터 다시 찾아, 떨어진 만큼 화질·크기를 되올린다.
    let (steps, mut index, probes) = match steps[found].limit_fps {
        Some(limit) if refine => {
            let mut fixed = opt.clone();
            fixed.limit_fps = Some(limit);
            fixed.skip_similar = None;
            fixed.skip_similar_time_limit_ms = None;
            let sub = fit_ladder(frames, &fixed, &FitOptions { allow_fps: false, ..fit.clone() });
            let (i, p) = search(&sub)?;
            (sub, i, p)
        }
        _ => (steps, found, probes),
    };

    let dir = create_temp_dir(&std::env::temp_dir(), "opencam_fit")?;
    // 실제 저장은 진행률 50~100%, 한 번에 12.5%씩
    let result = (|| -> Result<(SavedFiles, FitInfo)> {
        // 실제로 저장해 본 (단계, 크기)와 그 임시 파일
        let mut real: Vec<(usize, u64)> = vec![];
        let mut temps: Vec<PathBuf> = vec![];
        for attempt in 0..4 {
            let step = &steps[index];
            let temp = dir.join(format!("fit{attempt}.{}", opt.format.ext()));
            let message = format!("{}번째 저장 - {}", attempt + 1, fit_step_text(step, d));
            let base = 0.5 + attempt as f32 * 0.125;
            export(frames, &temp, step, s, &|p, _| progress(base + p.clamp(0.0, 1.0) * 0.125, &message))?;
            real.push((index, std::fs::metadata(&temp)?.len()));
            temps.push(temp);
            match next_fit_index(steps.len(), fit.target_bytes, &probes, &real) {
                Some(next) => index = next,
                None => break,
            }
        }
        // 해 본 것이 모두 목표를 넘었으면 최소값까지 내려가 본다. 먼저 지금 목록의 마지막 단계,
        // 그래도 넘으면 모든 항목이 최소인 설정(FPS를 고정해 다시 찾은 목록에는 최소 FPS가 없다).
        // 예전에는 4번 해 보고 그만둬서, 더 낮출 수 있는데도 "목표에 못 맞췄다"고 알렸다.
        let all_over = |real: &[(usize, u64)]| real.iter().all(|r| r.1 > fit.target_bytes);
        let last = steps.len() - 1;
        if all_over(&real) && !real.iter().any(|r| r.0 == last) {
            let temp = dir.join(format!("fit_last.{}", opt.format.ext()));
            let message = format!("가장 작은 설정으로 저장 - {}", fit_step_text(&steps[last], d));
            export(frames, &temp, &steps[last], s, &|p, _| progress(0.9 + p.clamp(0.0, 1.0) * 0.05, &message))?;
            real.push((last, std::fs::metadata(&temp)?.len()));
            temps.push(temp);
        }
        let mut lowest: Option<(ExportOptions, PathBuf, u64)> = None;
        if all_over(&real)
            && let Some(floor) = floor.as_ref().filter(|f| !same_step(f, &steps[last]))
        {
            let temp = dir.join(format!("fit_floor.{}", opt.format.ext()));
            let message = format!("가장 작은 설정으로 저장 - {}", fit_step_text(floor, d));
            export(frames, &temp, floor, s, &|p, _| progress(0.95 + p.clamp(0.0, 1.0) * 0.05, &message))?;
            let size = std::fs::metadata(&temp)?.len();
            lowest = Some((floor.clone(), temp, size));
        }
        // 목표 안에 든 것 중 가장 큰 설정(번호가 작은 것), 없으면 넘은 것 중 가장 작은 설정(번호가 큰 것)
        let fits = |k: &usize| real[*k].1 <= fit.target_bytes;
        let pick = (0..real.len()).filter(fits).min_by_key(|&k| real[k].0).map(|k| (k, true));
        let pick = pick.or_else(|| (0..real.len()).max_by_key(|&k| real[k].0).map(|k| (k, false)));
        let Some((k, fitted)) = pick else { bail!("저장한 결과가 없습니다") };
        let (step, temp, fitted) = match lowest {
            Some((step, temp, size)) => (step, temp, size <= fit.target_bytes),
            None => (steps[real[k].0].clone(), temps[k].clone(), fitted),
        };
        // 다른 드라이브로 옮길 때도 새 파일에만 복사한다. 복사 도중 용량이 부족해도 원본은 그대로다.
        let paths = vec![path.to_path_buf()];
        let check = || {
            check_cancel()?;
            check_unchanged(path, before).map(|_| ())
        };
        let versions = publish_files(&paths, confirmed, check, |_, pending| {
            if std::fs::rename(&temp, pending).is_err() {
                std::fs::copy(&temp, pending)?;
            }
            Ok(())
        })?;
        progress(1.0, "저장 완료");
        let info = FitInfo {
            quality: step.quality,
            limit_fps: step.limit_fps.map(|l| actual_fps(d, l)),
            resize_percent: step.resize_percent,
            fitted,
            target_bytes: fit.target_bytes,
        };
        Ok((SavedFiles { paths, versions }, info))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

pub type Progress<'a> = &'a (dyn Fn(f32, &str) + Sync);

const CANCEL_MESSAGE: &str = "저장을 취소했습니다";

/// 예상 크기도 실제 파일을 만들어 잰다. 한 번에 한 작업만 허용하고
/// 앞선 계산의 취소가 늦게 도착해도 새 저장은 멈추지 않도록 번호로 구별한다.
#[derive(Default)]
struct Jobs {
    active: Option<u64>,
    stopped: Option<u64>,
}

impl Jobs {
    fn begin(&mut self, id: u64) -> Result<()> {
        if self.active.is_some() {
            bail!("이전 계산이나 저장을 마무리하고 있습니다. 잠시 뒤 다시 시도해 주세요");
        }
        if self.stopped == Some(id) {
            bail!(CANCEL_MESSAGE);
        }
        self.active = Some(id);
        Ok(())
    }

    fn stop(&mut self, id: u64) {
        // 명령을 보낸 직후 취소하면 시작보다 취소 요청이 먼저 올 수도 있다.
        if self.active.is_none() || self.active == Some(id) {
            self.stopped = Some(id);
        }
    }

    fn cancelled(&self) -> bool {
        self.active.is_some() && self.active == self.stopped
    }
}

static JOBS: std::sync::Mutex<Jobs> = std::sync::Mutex::new(Jobs { active: None, stopped: None });

#[must_use]
pub struct Job(());

impl Job {
    pub fn begin(id: u64) -> Result<Self> {
        JOBS.lock().unwrap().begin(id)?;
        Ok(Self(()))
    }

    pub fn stop(id: u64) {
        JOBS.lock().unwrap().stop(id);
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        JOBS.lock().unwrap().active = None;
    }
}

fn cancelled() -> bool {
    JOBS.lock().unwrap().cancelled()
}

fn check_cancel() -> Result<()> {
    if cancelled() {
        bail!(CANCEL_MESSAGE);
    }
    Ok(())
}

fn scaled_size(w: u32, h: u32, scale: u32) -> (u32, u32) {
    // 가로가 아주 길면 100으로 나누기 전의 값이 u32를 넘을 수 있다.
    let side = |n| (u64::from(n) * u64::from(scale) / 100).clamp(1, u64::from(u32::MAX)) as u32;
    (side(w), side(h))
}

/// 확대할 그림을 만들기 전에 크기와 파일 형식을 확인한다.
fn check_export_size(w: u32, h: u32, opt: &ExportOptions) -> Result<()> {
    let (w, h) = scaled_size(w, h, opt.resize_percent.clamp(1, 400));
    if crate::frame::packable_len(w, h).is_none() {
        bail!("저장할 그림 한 장이 너무 큽니다 ({w}×{h}). 이미지 크기 비율을 줄여 주세요");
    }
    match opt.format {
        Format::Gif if w.max(h) > u32::from(u16::MAX) => bail!("GIF는 가로와 세로가 각각 1~65535픽셀이어야 합니다"),
        Format::Webp if w.max(h) > 16383 => bail!("WebP는 가로와 세로가 각각 1~16383픽셀이어야 합니다"),
        _ => Ok(()),
    }
}

/// 저장 전 가공. 원본 프로젝트는 건드리지 않는다.
pub fn prepare(frames: &[Frame], opt: &ExportOptions, s: &Settings) -> Result<Vec<Frame>> {
    check_cancel()?;
    let mut out: Vec<Frame> = frames.to_vec();

    if opt.format == Format::Gif && opt.gif_fit_50fps {
        out = resample_on_grid(&out, 20);
    }

    // FPS 제한: 프레임 시간이 1000/fps보다 짧으면 다음 프레임과 합친다
    if let Some(fps) = opt.limit_fps.filter(|&f| f > 0) {
        let min = 1000 / fps.max(1);
        let mut merged: Vec<Frame> = vec![];
        for f in out {
            match merged.last_mut() {
                Some(last) if last.delay_ms < min && last.delay_ms.checked_add(f.delay_ms).is_some() => {
                    last.delay_ms += f.delay_ms;
                }
                _ => merged.push(f),
            }
        }
        out = merged;
    }

    // 비슷한 이미지 건너뛰기 (속도는 유지)
    if let Some(pct) = opt.skip_similar {
        let all: Vec<usize> = (0..out.len()).collect();
        let drop = find_similar_until(&out, &all, pct, s.reduce_tolerance, opt.skip_similar_time_limit_ms, cancelled)
            .context(CANCEL_MESSAGE)?;
        let mut gone = vec![false; out.len()];
        for i in drop {
            gone[i] = true;
        }
        let mut kept: Vec<Frame> = vec![];
        for (i, f) in out.into_iter().enumerate() {
            // 시간은 앞 프레임에 넘긴다. 넘기면 한 프레임 시간(u32 ms)을 넘을 때는 이 프레임을 남겨 전체 시간을 지킨다
            match kept.last_mut() {
                Some(last) if gone[i] && last.delay_ms.checked_add(f.delay_ms).is_some() => {
                    *last = last.with_delay(last.delay_ms + f.delay_ms)
                }
                _ => kept.push(f),
            }
        }
        out = kept;
    }

    let scale = opt.resize_percent.clamp(1, 400);
    // 전체 시간은 u32를 넘을 수 있다 (600초 프레임 7200장이면 43억 ms)
    let total: u64 = out.iter().map(|f| u64::from(f.delay_ms)).sum();
    let progress = opt.embed_progress && total >= u64::from(s.embed_progress_min_sec) * 1000;
    if (scale != 100 || progress) && let Some(first) = out.first() {
        let (w, h) = (first.width, first.height);
        let (nw, nh) = scaled_size(w, h, scale);
        let bytes = crate::frame::rgba_len(w.max(nw), h.max(nh)).unwrap_or(usize::MAX);
        if scale != 100 && !progress {
            let mut uniq: std::collections::HashMap<usize, &Frame> = std::collections::HashMap::new();
            for f in &out {
                uniq.entry(f.packed_key()).or_insert(f);
            }
            let reps: Vec<(usize, &Frame)> = uniq.into_iter().collect();
            let resized: std::collections::HashMap<usize, Frame> = reps
                .par_iter()
                .with_min_len(crate::frame::min_chunk_len(reps.len(), bytes))
                .map(|&(key, f)| {
                    check_cancel()?;
                    let nf = f.map_pixels(|w, h, px| {
                        let (nw, nh) = scaled_size(w, h, scale);
                        (nw, nh, resize_rgba(w, h, &px, nw, nh, true))
                    });
                    Ok((key, nf))
                })
                .collect::<Result<_>>()?;
            out = out.iter().map(|f| f.share_pixels_from(&resized[&f.packed_key()])).collect();
        } else {
            let starts: Vec<u64> = out
                .iter()
                .scan(0u64, |t, f| {
                    let st = *t;
                    *t += u64::from(f.delay_ms);
                    Some(st)
                })
                .collect();
            out = out
                .par_iter()
                .zip(starts.par_iter())
                .with_min_len(crate::frame::min_chunk_len(out.len(), bytes))
                .map(|(f, &start)| {
                    check_cancel()?;
                    Ok(f.map_pixels(|w, h, px| {
                        let (mut w, mut h, mut px) = (w, h, px);
                        if scale != 100 {
                            let (nw, nh) = scaled_size(w, h, scale);
                            px = resize_rgba(w, h, &px, nw, nh, true);
                            (w, h) = (nw, nh);
                        }
                        if progress {
                            let pos = (start + u64::from(f.delay_ms)) as f32 / total.max(1) as f32;
                            draw_progress(&mut px, w, h, pos, s);
                        }
                        (w, h, px)
                    }))
                })
                .collect::<Result<_>>()?;
        }
    }
    check_cancel()?;
    Ok(out)
}

fn bgr(c: u32) -> [u8; 3] {
    [(c & 0xff) as u8, ((c >> 8) & 0xff) as u8, ((c >> 16) & 0xff) as u8]
}

/// 아래쪽에 재생 진행 막대를 그린다
fn draw_progress(px: &mut [u8], w: u32, h: u32, pos: f32, s: &Settings) {
    let lw = s.embed_progress_line_width.clamp(1, h);
    let fg = bgr(s.embed_progress_color);
    let bg = bgr(s.embed_progress_bg_color);
    let filled = (w as f32 * pos.clamp(0.0, 1.0)).round() as u32;
    for y in h - lw..h {
        let row = &mut px[(y * w * 4) as usize..][..(w * 4) as usize];
        let (filled, empty) = row.split_at_mut((filled * 4) as usize);
        crate::simd::fill(filled, [fg[0], fg[1], fg[2], 255]);
        crate::simd::fill(empty, [bg[0], bg[1], bg[2], 255]);
    }
}

pub fn export(frames: &[Frame], path: &Path, opt: &ExportOptions, s: &Settings, progress: Progress) -> Result<Vec<PathBuf>> {
    export_checked(frames, path, opt, s, None, progress).map(|saved| saved.paths)
}

pub fn export_checked(
    frames: &[Frame],
    path: &Path,
    opt: &ExportOptions,
    s: &Settings,
    confirmed: Option<&Overwrites>,
    progress: Progress,
) -> Result<SavedFiles> {
    let Some(first) = frames.first() else {
        bail!("저장할 프레임이 없습니다");
    };
    check_export_size(first.width, first.height, opt)?;
    if frames.iter().any(|f| (f.width, f.height) != (first.width, first.height)) {
        bail!("프레임 크기가 서로 달라 저장할 수 없습니다");
    }
    progress(0.0, "준비 중");
    if opt.format == Format::Png {
        let frames = prepare(frames, opt, s)?;
        return png_sequence(&frames, path, confirmed, progress, check_cancel);
    }
    let paths = vec![path.to_path_buf()];
    let versions = publish_files(&paths, confirmed, check_cancel, |_, tmp| {
        let frames = prepare(frames, opt, s)?;
        match opt.format {
            Format::Gif => gif_direct(&frames, tmp, opt.quality, &opt.protect_colors, gif_keep_tolerance(opt.quality), s, progress),
            Format::Webp => webp(&frames, tmp, opt.quality, s, progress),
            Format::Apng => apng(&frames, tmp, s, progress),
            _ => video(&frames, tmp, opt.format, opt.quality, s, progress),
        }
    })?;
    Ok(SavedFiles { paths, versions })
}

/// 저장하지 않고 예상 크기만 계산 (임시 폴더에 써 보고 지운다).
/// 계산마다 따로 폴더를 써서 겹쳐 계산해도 섞이지 않고, PNG 연속 이미지는 모든 장을 더한다.
pub fn estimate_size(frames: &[Frame], opt: &ExportOptions, s: &Settings) -> Result<u64> {
    let dir = create_temp_dir(&std::env::temp_dir(), "opencam_est")?;
    let paths = export(frames, &dir.join(format!("estimate.{}", opt.format.ext())), opt, s, &|_, _| {});
    let size = paths.and_then(|paths| paths.iter().try_fold(0, |n, p| Ok(n + std::fs::metadata(p)?.len())));
    let _ = std::fs::remove_dir_all(&dir);
    size
}

/// 반복 횟수 설정을 "몇 번 재생"으로. None이면 무한 반복.
fn plays(finite: bool, count: u16) -> Option<u16> {
    finite.then_some(count.max(1))
}

/// grid ms 간격의 시각마다 그때 보이는 프레임을 고른다. 짧은 프레임끼리 합치면 60 FPS가 30 FPS가 되지만,
/// 이렇게 하면 50 FPS(6장 중 1장만 빠짐)가 된다. 같은 프레임이 이어지면 하나로 합친다.
/// 마지막 프레임은 꼭 넣고 최소 grid만큼 보이게 해서 끝 화면을 잃지 않는다 (전체 시간이 grid 2칸 미만 늘 수 있음).
fn resample_on_grid(frames: &[Frame], grid: u32) -> Vec<Frame> {
    let total: u64 = frames.iter().map(|f| u64::from(f.delay_ms)).sum();
    if frames.is_empty() || total == 0 || grid == 0 {
        return frames.to_vec();
    }
    // (원본 번호, 시작 시각)
    let mut picks: Vec<(usize, u64)> = vec![];
    let (mut j, mut start_j) = (0usize, 0u64);
    let mut t = 0u64;
    while t < total {
        while j + 1 < frames.len() && start_j + u64::from(frames[j].delay_ms) <= t {
            start_j += u64::from(frames[j].delay_ms);
            j += 1;
        }
        if picks.last().map(|&(k, _)| k) != Some(j) {
            picks.push((j, t));
        }
        // 정지 화면은 같은 프레임을 매번 고르지 않고 다음 장이 시작되는 칸으로 건너뛴다.
        let end = start_j + u64::from(frames[j].delay_ms);
        t = end.div_ceil(u64::from(grid)) * u64::from(grid);
    }
    // 마지막 프레임이 격자 사이에 끼어 빠졌으면: 마지막 칸이 한 칸짜리면 그 칸을 마지막 프레임으로 바꾸고,
    // 아니면(긴 프레임을 잃지 않게) 뒤에 한 칸 붙인다.
    let last = frames.len() - 1;
    let n = picks.len();
    let (k, st) = picks[n - 1];
    if k != last {
        if n > 1 && st + u64::from(grid) == t {
            picks[n - 1].0 = last;
        } else {
            picks.push((last, t));
        }
    }
    picks
        .iter()
        .enumerate()
        .flat_map(|(n, &(k, st))| {
            let end = picks.get(n + 1).map_or(total.max(st + u64::from(grid)), |&(_, s)| s);
            let ms = end - st;
            // 격자에 맞춰 반올림하면서 한 장의 시간 범위를 넘길 수 있다.
            let first = if ms > u64::from(u32::MAX) { u64::from(u32::MAX / grid * grid) } else { ms };
            std::iter::once(frames[k].with_delay(first as u32))
                .chain((ms > first).then(|| frames[k].with_delay((ms - first) as u32)))
        })
        .collect()
}

/// GIF 프레임 시간(1/100초 단위). 프레임마다 버리면 오차가 쌓여(33ms → 30ms) 영상이 빨라지므로,
/// 누적 시간을 반올림한 끝 시각에서 앞까지 쓴 시간을 뺀다. 최소 2(20ms):
/// 그보다 짧으면 브라우저가 오히려 느리게(100ms) 재생한다.
fn gif_delays_cs(frames: &[Frame]) -> Vec<u32> {
    let (mut end_ms, mut written) = (0u64, 0u64);
    frames
        .iter()
        .map(|f| {
            end_ms += u64::from(f.delay_ms);
            let d = ((end_ms + 5) / 10).saturating_sub(written).max(2);
            written += d;
            d as u32
        })
        .collect()
}

/// 긴 정지 화면을 형식별 한도 안에서 나눈다. 마지막 한 장만 너무 짧아지지 않게 고르게 나눈다.
fn split_delay(delay: u32, limit: u32) -> impl ExactSizeIterator<Item = u32> {
    let count = delay.div_ceil(limit).max(1);
    (0..count).map(move |i| delay / count + u32::from(i < delay % count))
}

/// 앞 프레임과 이만큼(채널별 차이) 비슷하면 바뀌지 않은 픽셀로 본다. 화질 100이면 똑같을 때만.
/// 크게 잡으면 용량이 줄지만 글자 가장자리나 천천히 변하는 면에 지난 색이 남는다.
/// 화질 80에서 기준은 4다.
fn gif_keep_tolerance(quality: u8) -> u8 {
    ((100 - u32::from(quality.clamp(1, 100))) / 5) as u8
}

/// libimagequant로 직접 GIF를 만든다 (프레임마다 팔레트를 따로 만든다).
/// 마지막으로 쓸 때의 원본 색과 거의 같은 픽셀은 투명으로 비우고(앞 프레임이 그대로 보인다),
/// 바뀐 부분을 감싸는 사각형만 새로 쓴다. 화면에 보이는 색(색을 줄인 결과)과 비교하면
/// 줄일 때 생긴 오차 때문에 안 바뀐 픽셀까지 매번 다시 쓰게 되므로 원본끼리 비교한다.
/// 다음 프레임에서 투명해질 곳이 있으면 현재 사각형에 포함하고, 표시가 끝난 뒤 그 사각형을 비운다.
/// 비운 곳의 불투명 픽셀은 다음 프레임에서 다시 쓴다. 그 밖에는 앞 프레임을 그대로 남긴다.
/// 색 줄이기도 바뀐 픽셀만 보고 하므로 256색을 바뀐 곳에 몰아 쓴다.
/// 팔레트는 libimagequant로 만든 뒤 가장 가까운 색 고르기로 다듬는다(`refine_nearest`). 디더링을 켜면 다듬은 팔레트로 디더링한다.
/// colors는 팔레트에 그대로 박아 둘 색(특정 색 보호).
fn gif_direct(
    frames: &[Frame],
    path: &Path,
    quality: u8,
    colors: &[[u8; 3]],
    tol: u8,
    s: &Settings,
    progress: Progress,
) -> Result<()> {
    let file = BufWriter::new(std::fs::File::create(path)?);
    write_gif(frames, file, quality, colors, tol, s, progress)
}

fn gif_batch(pixels: usize, workers: usize) -> usize {
    // 동시에 색을 줄일 원본은 192MiB까지, 4K라면 6장이다. 더 큰 그림도 한 장은 허용한다.
    (48 * 1024 * 1024 / pixels.max(1)).clamp(1, workers.max(1) * 2)
}

fn write_gif<W: Write>(
    frames: &[Frame],
    file: W,
    quality: u8,
    colors: &[[u8; 3]],
    tol: u8,
    s: &Settings,
    progress: Progress,
) -> Result<()> {
    let (w, h) = (frames[0].width as usize, frames[0].height as usize);
    if w == 0 || h == 0 || w > u16::MAX as usize || h > u16::MAX as usize {
        bail!("GIF는 가로와 세로가 각각 1~65535픽셀이어야 합니다");
    }
    let mut enc = gif::Encoder::new(file, w as u16, h as u16, &[])?;
    match plays(s.gif_finite_loop, s.gif_loop_count) {
        Some(n) => enc.set_repeat(gif::Repeat::Finite(n - 1))?,
        None => enc.set_repeat(gif::Repeat::Infinite)?,
    }
    // 보낸 원본 색을 RGBA로 기억한다. 알파가 0이면 빈 곳이라서 숨은 RGB와 비교하지 않는다.
    let mut sent = vec![0u8; w * h * 4];
    let tolerance = if s.gif_remove_similar_pixels { tol } else { 0 };
    let delays = gif_delays_cs(frames);
    // 한 장의 압축이 끝나면 곧바로 다음 장을 맡는다. 저장 순서를 기다리는 압축 결과도 제한한다.
    let parallel = gif_batch(w * h, rayon::current_num_threads());
    let batch = parallel * 2;
    let mut done = 0;
    // 다음 한 장만 미리 읽고 묶음이 바뀌어도 이어 쓴다. 모든 원본을 한꺼번에 풀지 않는다.
    let mut next_rgba = Some(frames[0].rgba());
    for first in (0..frames.len()).step_by(batch) {
        let jobs = (first..(first + batch).min(frames.len())).map(|i| {
            let mut px = next_rgba.take().unwrap();
            next_rgba = frames.get(i + 1).map(Frame::rgba);
            // 첫 장은 투명한 곳까지 포함해 전체 영역을 쓴다.
            let (mut x0, mut y0, mut x1, mut y1) = if i == 0 { (0, 0, w, h) } else { (w, h, 0, 0) };
            let mut dispose = gif::DisposalMethod::Keep;
            for y in 0..h {
                let row = y * w * 4..(y + 1) * w * 4;
                // 바뀐 곳과 다음 장에서 지울 곳을 한 번에 찾는다.
                let next = next_rgba.as_ref().map(|v| &v[row.clone()]);
                if let Some((left, right, clear)) =
                    crate::simd::gif_update(&mut px[row.clone()], &mut sent[row], tolerance, next)
                {
                    (x0, y0, x1, y1) = (x0.min(left), y0.min(y), x1.max(right + 1), y1.max(y + 1));
                    if clear {
                        dispose = gif::DisposalMethod::Background;
                    }
                }
            }
            if x0 >= x1 {
                // 바뀐 곳이 없으면 1×1 투명 프레임으로 시간만 잇는다
                (x0, y0, x1, y1) = (0, 0, 1, 1);
            }
            // 전체를 쓸 때는 위에서 투명도까지 정리한 그림을 그대로 넘긴다.
            // 일부만 바뀐 장은 필요한 사각형만 남겨 큰 원본을 계속 들고 있지 않게 한다.
            let rgba = if (x0, y0, x1, y1) == (0, 0, w, h) {
                px
            } else {
                let mut area = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
                for y in y0..y1 {
                    area.extend_from_slice(&px[(y * w + x0) * 4..(y * w + x1) * 4]);
                }
                area
            };
            if dispose == gif::DisposalMethod::Background {
                // 다음 장은 표시 뒤 사각형 전체가 지워진 상태를 기준으로 판단한다.
                for y in y0..y1 {
                    sent[(y * w + x0) * 4..(y * w + x1) * 4].fill(0);
                }
            }
            (i, x0, y0, x1 - x0, y1 - y0, dispose, rgba)
        });
        // 앞 장을 기준으로 바뀐 영역을 구할 때만 순서를 지킨다.
        // 다른 작업이 다음 장을 준비하는 동안에는 잠금을 풀고 색을 줄여 압축한다.
        let jobs = std::sync::Mutex::new(jobs);
        let mut encoded: Vec<_> = (0..parallel.min(frames.len() - first))
            .into_par_iter()
            .flat_map_iter(|_| std::iter::from_fn(|| jobs.lock().unwrap().next()))
            .map(|(i, x0, y0, bw, bh, dispose, px)| -> Result<_> {
                check_cancel()?;
                let mut attr = imagequant::new();
                attr.set_quality(0, quality.clamp(1, 100))?;
                // 팔레트를 다듬을 때도 원본이 필요하다. 색을 줄일 때 잠깐 빌려서 한 장 더 복사하지 않는다.
                let px = rgba_colors(&px);
                let mut img = attr.new_image_borrowed(px, bw, bh, 0.0)?;
                for &[r, g, b] in colors.iter().take(255) {
                    img.add_fixed_color(imagequant::RGBA::new(r, g, b, 255))?;
                }
                let mut res = attr.quantize(&mut img)?;
                res.set_dithering_level(0.0)?;
                let (mut palette, mut indices) = res.remapped(&mut img)?;
                drop(res);
                drop(img);
                check_cancel()?;
                refine_nearest(px, &mut palette, &mut indices, colors, 3);
                if s.gif_dither {
                    // 다듬은 팔레트로 디더링만 다시 한다
                    let mut res = imagequant::QuantizationResult::from_palette(&attr, &palette, 0.0)?;
                    res.set_dithering_level(1.0)?;
                    (palette, indices) = res.remapped(&mut attr.new_image_borrowed(px, bw, bh, 0.0)?)?;
                }
                let mut frame = gif::Frame {
                    left: x0 as u16,
                    top: y0 as u16,
                    width: bw as u16,
                    height: bh as u16,
                    buffer: std::borrow::Cow::Owned(indices),
                    palette: Some(palette.iter().flat_map(|c| [c.r, c.g, c.b]).collect()),
                    transparent: palette.iter().position(|c| c.a == 0).map(|t| t as u8),
                    dispose,
                    ..Default::default()
                };
                frame.make_lzw_pre_encoded();
                Ok((i, frame))
            })
            .collect::<Result<_>>()?;
        encoded.sort_unstable_by_key(|(i, _)| *i);
        for (i, mut frame) in encoded {
            // 655.35초를 넘겨도 같은 그림을 보여 주고, 다음 장으로 넘어갈 때만 지운다.
            let dispose = frame.dispose;
            let mut parts = split_delay(delays[i], u32::from(u16::MAX));
            while let Some(delay) = parts.next() {
                check_cancel()?;
                frame.delay = delay as u16;
                frame.dispose = if parts.len() == 0 { dispose } else { gif::DisposalMethod::Keep };
                enc.write_lzw_pre_encoded_frame(&frame)?;
            }
            done += 1;
            progress(done as f32 / frames.len() as f32, "GIF 인코딩 중");
        }
    }
    enc.into_inner()?.flush()?;
    Ok(())
}

/// 픽셀마다 팔레트에서 화면 색(RGB)이 가장 가까운 색을 다시 고르고, 팔레트 색을 그 색을 쓰는 픽셀들의 평균으로
/// 옮기기를 rounds번 되풀이한다. libimagequant는 사람 눈 기준의 다른 색 공간에서 고르기 때문에, 고른 번호가
/// 실제로 가장 가까운 색이 아닌 경우가 많다(게임 화면에서 13%). 가장 가까운 색을 쓰면 같은 크기에서
/// 화질이 높고 압축도 잘 된다(TODO.md). 알파 0 픽셀은 투명 색으로, 보호할 색(fixed)은 옮기지 않는다.
fn refine_nearest(px: &[imagequant::RGBA], palette: &mut [imagequant::RGBA], indices: &mut [u8], fixed: &[[u8; 3]], rounds: usize) {
    let transparent = palette.iter().position(|c| c.a == 0).map(|t| t as u8);
    let mut grouped = group_colors(px);
    for round in 0..=rounds {
        if round > 0 {
            let mut sum = [[0u64; 4]; 256];
            let mut add = |p: &imagequant::RGBA, index: u8, n: u64| {
                let s = &mut sum[index as usize];
                s[0] += u64::from(p.r) * n;
                s[1] += u64::from(p.g) * n;
                s[2] += u64::from(p.b) * n;
                s[3] += n;
            };
            if let Some((colors, _)) = &grouped {
                for c in colors {
                    add(&c.color, c.index, u64::from(c.count));
                }
            } else {
                for (p, &i) in px.iter().zip(indices.iter()) {
                    if p.a != 0 {
                        add(p, i, 1);
                    }
                }
            }
            let mut changed = false;
            for (c, s) in palette.iter_mut().zip(&sum) {
                if s[3] > 0 && c.a != 0 && !fixed.contains(&[c.r, c.g, c.b]) {
                    let avg = |v: u64| ((v + s[3] / 2) / s[3]) as u8;
                    let next = imagequant::RGBA::new(avg(s[0]), avg(s[1]), avg(s[2]), 255);
                    changed |= *c != next;
                    *c = next;
                }
            }
            if !changed {
                break;
            }
        }
        let mut search = crate::simd::Palette::new(
            palette.iter().enumerate().filter(|(_, c)| c.a != 0).map(|(j, c)| [c.r, c.g, c.b, j as u8]),
        );
        if let Some((colors, _)) = &mut grouped {
            search.prepare(colors.len());
            for c in colors {
                let p = c.color;
                c.index = search.nearest(p.r, p.g, p.b);
            }
        } else {
            // 색이 대부분 다르면 큰 색 목록을 보관하지 않고 바로 찾는다.
            search.prepare(px.len());
            for (p, i) in px.iter().zip(indices.iter_mut()) {
                if p.a != 0 {
                    *i = search.nearest(p.r, p.g, p.b);
                } else if let Some(t) = transparent {
                    *i = t;
                }
            }
        }
    }
    if let Some((colors, runs)) = grouped {
        let mut start = 0;
        for run in runs {
            let end = start + run.len();
            if run.id() != GifRun::TRANSPARENT {
                indices[start..end].fill(colors[run.id() as usize].index);
            } else if let Some(t) = transparent {
                indices[start..end].fill(t);
            }
            start = end;
        }
        debug_assert_eq!(start, indices.len());
    }
}

struct GifColor {
    color: imagequant::RGBA,
    count: u32,
    index: u8,
}

/// 연속된 같은 색을 4바이트로 기록한다. 위 20비트는 색 번호, 아래 12비트는 길이에서 1을 뺀 값이다.
struct GifRun(u32);

impl GifRun {
    const MAX_LEN: usize = 1 << 12;
    // 색 목록은 262,144개까지 만들고 그 다음 번호는 투명한 구간에 쓴다.
    const TRANSPARENT: u32 = 1 << 18;

    fn new(id: u32, len: usize) -> Self {
        debug_assert!(id <= Self::TRANSPARENT && (1..=Self::MAX_LEN).contains(&len));
        Self((id << 12) | (len as u32 - 1))
    }

    fn id(&self) -> u32 {
        self.0 >> 12
    }

    fn len(&self) -> usize {
        (self.0 as usize & (Self::MAX_LEN - 1)) + 1
    }
}

// RGBA 한 개와 바이트 네 개는 빈틈 없이 같은 순서로 놓이고 정렬도 같다.
const _: () = {
    use imagequant::RGBA;
    assert!(size_of::<RGBA>() == 4 && align_of::<RGBA>() == 1);
    assert!(std::mem::offset_of!(RGBA, r) == 0 && std::mem::offset_of!(RGBA, g) == 1);
    assert!(std::mem::offset_of!(RGBA, b) == 2 && std::mem::offset_of!(RGBA, a) == 3);
};

fn rgba_colors(px: &[u8]) -> &[imagequant::RGBA] {
    assert!(px.len().is_multiple_of(4));
    // 위에서 확인한 u8 네 개는 모든 비트 조합이 유효하다. 원본 수명 동안 읽기만 한다.
    unsafe { std::slice::from_raw_parts(px.as_ptr().cast(), px.len() / 4) }
}

fn rgba_bytes(px: &[imagequant::RGBA]) -> &[[u8; 4]] {
    // 위와 같은 배치이며 수명과 픽셀 개수는 그대로다.
    unsafe { std::slice::from_raw_parts(px.as_ptr().cast(), px.len()) }
}

const GIF_PREFIX: usize = 16_384;
const GIF_COLOR_LIMIT: usize = 12_288;

/// 처음 16,384픽셀에서 빨강과 초록만 봐도 색이 너무 많으면 색 목록을 만들지 않는다.
/// 파랑이 달라 실제 색이 더 많은 경우는 원래 검사에서 잡는다. 투명 픽셀의 숨은 색은 세지 않는다.
fn too_many_gif_colors(px: &[imagequant::RGBA]) -> bool {
    if px.len() <= GIF_COLOR_LIMIT {
        return false;
    }
    let mut seen = [0u64; 1024];
    for p in px.iter().take(GIF_PREFIX) {
        if p.a != 0 {
            let rg = u16::from_le_bytes([p.r, p.g]) as usize;
            seen[rg / 64] |= 1 << (rg % 64);
        }
    }
    seen.iter().map(|v| v.count_ones()).sum::<u32>() > GIF_COLOR_LIMIT as u32
}

/// 팔레트를 바꿔도 같은 원본 색은 항상 같은 번호를 받는다. 묶음과 개수를 한 번만 구한다.
fn group_colors(px: &[imagequant::RGBA]) -> Option<(Vec<GifColor>, Vec<GifRun>)> {
    if px.len() > 32 * 1024 * 1024 {
        return None;
    }
    if crate::simd::prefer_gif_edges(rgba_bytes(px)) {
        collect_runs::<true>(px)
    } else if too_many_gif_colors(px) {
        None
    } else {
        collect_runs::<false>(px)
    }
}

/// 어느 쪽을 쓸지 한 장에 한 번만 정한다. 4,096칸이 넘는 구간은 같은 번호로 나눠 적는다.
fn collect_runs<const BATCH: bool>(px: &[imagequant::RGBA]) -> Option<(Vec<GifColor>, Vec<GifRun>)> {
    use std::collections::hash_map::{Entry, HashMap};
    let mut map: HashMap<u32, u32, std::hash::BuildHasherDefault<ColorHasher>> = HashMap::default();
    let mut colors = Vec::new();
    let mut runs = Vec::with_capacity(px.len().min(262_144));
    let mut edges = crate::simd::gif_edges(rgba_bytes(px));
    let mut next = 0;
    let mut first = 0;
    while first < px.len() {
        let p = px[first];
        let stop = (first + GifRun::MAX_LEN).min(px.len());
        let mut end = first + 1;
        if BATCH {
            if first == next {
                next = edges.next().expect("마지막 구간은 그림 끝까지 이어집니다");
            }
            end = stop.min(next);
        }
        if p.a == 0 {
            if !BATCH {
                while end < stop && px[end].a == 0 {
                    end += 1;
                }
            }
            runs.push(GifRun::new(GifRun::TRANSPARENT, end - first));
        } else {
            if !BATCH {
                while end < stop && px[end] == p {
                    end += 1;
                }
            }
            let key = u32::from_le_bytes([p.r, p.g, p.b, 0]);
            let id = match map.entry(key) {
                Entry::Occupied(e) => *e.get(),
                Entry::Vacant(e) => {
                    // 처음부터 색이 대부분 다르거나 목록이 너무 크면 직접 찾는다.
                    if (first < GIF_PREFIX && colors.len() >= GIF_COLOR_LIMIT) || colors.len() == GifRun::TRANSPARENT as usize {
                        return None;
                    }
                    let id = colors.len() as u32;
                    colors.push(GifColor { color: p, count: 0, index: 0 });
                    e.insert(id);
                    id
                }
            };
            colors[id as usize].count += (end - first) as u32;
            runs.push(GifRun::new(id, end - first));
        }
        first = end;
    }
    Some((colors, runs))
}

/// RGB 색 하나(u32)용 해시. 기본 해시(SipHash)는 이 용도에 느리다.
#[derive(Default)]
struct ColorHasher(u64);

impl std::hash::Hasher for ColorHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 << 8 | u64::from(b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }
    fn write_u32(&mut self, v: u32) {
        // 곱한 값의 아래 비트는 입력의 아래 비트에만 달려 있어서 위 비트를 섞어 내린다
        let h = u64::from(v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 29);
    }
}

/// WebP 인코더는 프레임 시각을 i32(ms)로 받는다. 시각은 u64로 더하고,
/// 약 24.8일을 넘으면 시간을 바꾸지 않고 오류로 알린다 (예전에는 i32로 더하다 넘쳤다)
fn webp_stamp(t: u64) -> Result<i32> {
    i32::try_from(t).map_err(|_| anyhow!("WebP는 전체 길이가 약 24.8일을 넘으면 저장할 수 없습니다"))
}

fn webp(frames: &[Frame], path: &Path, quality: u8, s: &Settings, progress: Progress) -> Result<()> {
    // 너무 길면 인코딩하기 전에 알린다
    webp_stamp(frames.iter().map(|f| u64::from(f.delay_ms)).sum())?;
    let parts = (frames.len() / 8).clamp(1, rayon::current_num_threads().max(1));
    let data = write_webp(frames, quality, s, parts, progress)?;
    std::fs::write(path, data)?;
    Ok(())
}

/// WebP 인코더는 한 번에 코어 하나만 쓴다. 그래서 프레임을 parts개로 나눠 동시에 각각 애니메이션으로 만들고
/// 프레임 조각(ANMF)만 차례로 이어 붙인다. 나눈 곳의 첫 프레임은 통째로 저장되어 아주 조금 커질 수 있다.
/// 이어 붙일 수 없는 모양이 나오면(한 장짜리라 정지 그림으로 나오는 경우 등) 한 번에 다시 만든다.
fn write_webp(frames: &[Frame], quality: u8, s: &Settings, parts: usize, progress: Progress) -> Result<Vec<u8>> {
    let done = std::sync::atomic::AtomicUsize::new(0);
    let step = || {
        let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        progress(n as f32 / frames.len() as f32, "WebP 인코딩 중");
    };
    if parts > 1 {
        let len = frames.len().div_ceil(parts);
        let encoded = frames.par_chunks(len).map(|part| webp_part(part, quality, s, &step)).collect::<Result<Vec<_>>>()?;
        if let Some(data) = join_webp_parts(&encoded) {
            return Ok(data);
        }
        done.store(0, std::sync::atomic::Ordering::Relaxed);
    }
    webp_part(frames, quality, s, &step)
}

/// 프레임들을 WebP 애니메이션 하나로 만든다. 시간은 이 묶음의 처음부터 센다.
fn webp_part(frames: &[Frame], quality: u8, s: &Settings, step: &(dyn Fn() + Sync)) -> Result<Vec<u8>> {
    use webp_animation::{AnimParams, Encoder, EncoderOptions, EncodingConfig, EncodingType};
    let (w, h) = (frames[0].width, frames[0].height);
    let config = EncodingConfig {
        encoding_type: if s.webp_lossless { EncodingType::Lossless } else { EncodingType::new_lossy() },
        quality: quality as f32,
        method: s.webp_method.min(6) as usize,
    };
    let mut opts = EncoderOptions {
        anim_params: AnimParams { loop_count: plays(s.webp_finite_loop, s.webp_loop_count).map_or(0, i32::from) },
        encoding_config: Some(config),
        ..Default::default()
    };
    if s.webp_iphone_compat {
        // 아이폰(사파리)은 앞 프레임에 덧그리는 부분 프레임을 잘못 보여줄 때가 있어 모든 프레임을 통째로 저장한다
        opts.kmin = 0;
        opts.kmax = 1;
        opts.allow_mixed = false;
    }
    let mut enc = Encoder::new_with_options((w, h), opts).map_err(|e| anyhow!("WebP 인코더 오류: {e:?}"))?;
    let mut t = 0u64;
    for f in frames {
        let pixels = f.rgba();
        // WebP 한 장의 시간은 24비트(ms)다.
        for delay in split_delay(f.delay_ms, (1 << 24) - 1) {
            check_cancel()?;
            enc.add_frame(&pixels, webp_stamp(t)?).map_err(|e| anyhow!("WebP 프레임 오류: {e:?}"))?;
            t += u64::from(delay);
        }
        step();
    }
    let data = enc.finalize(webp_stamp(t)?).map_err(|e| anyhow!("WebP 저장 오류: {e:?}"))?;
    Ok(data.to_vec())
}

/// RIFF 안의 조각들: (이름, 조각 전체 바이트). 모양이 틀리면 None.
fn riff_chunks(data: &[u8]) -> Option<Vec<([u8; 4], &[u8])>> {
    if data.len() < 12 || &data[..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return None;
    }
    let mut out = vec![];
    let mut pos = 12;
    while pos < data.len() {
        let head = data.get(pos..pos + 8)?;
        let size = u32::from_le_bytes(head[4..8].try_into().ok()?) as usize;
        // 조각 길이가 홀수면 1바이트를 채운다
        let end = pos.checked_add(8 + size + (size & 1))?;
        out.push((head[..4].try_into().ok()?, data.get(pos..end.min(data.len()))?));
        pos = end;
    }
    Some(out)
}

/// 따로 만든 WebP 애니메이션들의 프레임을 하나로 잇는다. 첫 파일의 VP8X·ANIM(크기, 반복)을 쓰고
/// 투명 표시는 하나라도 있으면 켠다. 애니메이션 모양(VP8X, ANIM, ANMF만)이 아니면 None.
fn join_webp_parts(parts: &[Vec<u8>]) -> Option<Vec<u8>> {
    const ALPHA: u8 = 0x10;
    let mut vp8x: Option<Vec<u8>> = None;
    let mut anim: Option<&[u8]> = None;
    let mut alpha = 0u8;
    let mut frames: Vec<&[u8]> = vec![];
    for part in parts {
        let chunks = riff_chunks(part)?;
        if chunks.iter().filter(|(name, _)| name == b"ANMF").count() == 0 {
            return None;
        }
        for (name, chunk) in chunks {
            match &name {
                b"VP8X" => {
                    alpha |= chunk.get(8)? & ALPHA;
                    vp8x.get_or_insert_with(|| chunk.to_vec());
                }
                b"ANIM" => {
                    anim.get_or_insert(chunk);
                }
                b"ANMF" => frames.push(chunk),
                _ => return None,
            }
        }
    }
    let mut vp8x = vp8x?;
    vp8x[8] |= alpha;
    let body: usize = vp8x.len() + anim?.len() + frames.iter().map(|f| f.len()).sum::<usize>();
    let mut out = Vec::with_capacity(12 + body);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&u32::try_from(4 + body).ok()?.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&vp8x);
    out.extend_from_slice(anim?);
    for f in frames {
        out.extend_from_slice(f);
    }
    Some(out)
}

/// 모든 프레임이 함께 쓸 256색 팔레트를 만든 뒤 색 번호를 나눠서 저장한다.
fn indexed_apng(
    frames: &[Frame],
    quality: u8,
    mut enc: png::Encoder<'_, impl Write + Send>,
    progress: Progress,
) -> Result<()> {
    let mut attr = imagequant::new();
    attr.set_quality(0, quality.clamp(1, 100))?;
    let mut hist = imagequant::Histogram::new(&attr);
    // 팔레트를 만들 때와 색 번호를 매길 때 모두 압축을 푼 메모리를 그대로 빌려 쓴다.
    let mut pixels = Vec::new();
    // 복제한 장면은 압축을 한 번만 푼다. 팔레트에는 원래 등장 횟수대로 반영한다.
    let runs: Vec<_> = frames.chunk_by(|a, b| a.pixels_id() == b.pixels_id()).collect();
    for run in &runs {
        run[0].decode_into(&mut pixels);
        for f in *run {
            check_cancel()?;
            let mut img = attr.new_image_borrowed(rgba_colors(&pixels), f.width as usize, f.height as usize, 0.0)?;
            hist.add_image(&attr, &mut img)?;
        }
    }
    drop(pixels);
    let mut res = hist.quantize(&attr)?;
    res.set_dithering_level(1.0)?;
    // 마지막 장의 팔레트를 파일 전체에 쓴다. 첫 묶음에서 마지막 장도 함께 변환한다.
    // 앞 묶음을 쓰는 동안 다음 묶음을 만든다. 한 묶음의 색 번호는 약 16MiB 또는 한 장까지.
    // 아주 작은 그림은 장마다 붙는 팔레트와 작업 목록도 길어지지 않게 한다.
    let (last, rest) = runs.split_last().unwrap();
    let batch = (16 * 1024 * 1024 / (last[0].width as usize * last[0].height as usize)).clamp(1, 128);
    let mut groups = rest.chunks(batch);
    let map = |group: &[&[Frame]], extra: &[&[Frame]]| {
        group
            .par_iter()
            .chain(extra.par_iter())
            .map_init(
                || (res.clone(), Vec::new()),
                |(res, pixels), run| -> Result<_> {
                    check_cancel()?;
                    let f = &run[0];
                    f.decode_into(pixels);
                    let mut img =
                        attr.new_image_borrowed(rgba_colors(pixels), f.width as usize, f.height as usize, 0.0)?;
                    Ok(res.remapped(&mut img)?)
                },
            )
            .collect::<Result<Vec<_>>>()
    };
    let mut current = map(groups.next().unwrap_or_default(), std::slice::from_ref(last))?;
    let (palette, last_pixels) = current.pop().unwrap();
    let rgb: Vec<u8> = palette.iter().flat_map(|c| [c.r, c.g, c.b]).collect();
    let trns: Vec<u8> = palette.iter().map(|c| c.a).collect();
    enc.set_color(png::ColorType::Indexed);
    enc.set_palette(rgb);
    if trns.iter().any(|&a| a < 255) {
        enc.set_trns(trns);
    }
    let mut writer = enc.write_header()?;
    let mut i = 0;
    let mut remaining = runs.iter();
    let mut write_run = |idx: &[u8]| -> Result<()> {
        for f in *remaining.next().unwrap() {
            write_apng_frame(&mut writer, f.delay_ms, idx)?;
            i += 1;
            progress(i as f32 / frames.len() as f32, "APNG 저장 중");
        }
        Ok(())
    };
    while !current.is_empty() {
        let next = groups.next().unwrap_or_default();
        let (written, mapped) = rayon::join(
            || -> Result<()> {
                for (pal, mut idx) in current {
                    // 색 번호를 매길 때 각 장의 팔레트가 조금씩 달라질 수 있다.
                    if pal != palette {
                        let table = palette_map(&pal, &palette);
                        for i in idx.iter_mut() {
                            *i = table[*i as usize];
                        }
                    }
                    write_run(&idx)?;
                }
                Ok(())
            },
            || map(next, &[]),
        );
        written?;
        current = mapped?;
    }
    write_run(&last_pixels)?;
    writer.finish()?;
    Ok(())
}

/// from 팔레트의 색 번호를 to 팔레트에서 가장 가까운 색의 번호로 바꾸는 표
fn palette_map(from: &[imagequant::RGBA], to: &[imagequant::RGBA]) -> [u8; 256] {
    crate::simd::palette_map(rgba_bytes(from), rgba_bytes(to))
}

/// APNG 프레임 시간은 "분자/분모 초"이고 둘 다 u16이다.
/// 65.535초까지는 예전처럼 ms/1000으로 써서 저장 결과가 바뀌지 않는다.
/// 더 길면 분모를 줄여 분자가 u16에 들어가게 하고, 분모를 1부터 차례로 보며 실제 시간에 가장 가까운 값을 고른다.
/// 120초는 120/1, 65.536초는 8192/125처럼 정확히 담을 수 있으면 그대로 담는다 (600초까지는 10ms 단위 값이면 모두 정확).
/// 70.001초처럼 정확히 담을 수 없으면 가장 가까운 값(65521/936초, 약 0.07ms 차이)이 되고, 65535초가 넘으면 65535초로 쓴다.
fn apng_delay(ms: u32) -> (u16, u16) {
    if let Ok(num) = u16::try_from(ms) {
        return (num, 1000);
    }
    let ms = u64::from(ms);
    let max = u64::from(u16::MAX);
    // 분모가 이보다 크면 분자가 u16을 넘는다
    let max_den = (max * 1000 / ms).max(1);
    let mut best: Option<(u64, u64, u64)> = None; // (분자, 분모, 오차 × 분모)
    for den in 1..=max_den {
        let num = ((ms * den + 500) / 1000).min(max);
        let err = (num * 1000).abs_diff(ms * den);
        // 실제 오차는 err / den ms. 나누지 않고 곱해서 비교하고, 같으면 작은 분모를 남긴다
        if best.is_none_or(|(_, d, e)| err * d < e * den) {
            best = Some((num, den, err));
        }
        if err == 0 {
            break;
        }
    }
    let (num, den, _) = best.unwrap_or((max, 1, 0));
    (num as u16, den as u16)
}

/// 65535초를 넘는 정지 화면은 초 단위로 나눈다. 자투리 시간은 마지막 1초와 함께 ms 단위로 쓴다.
fn apng_delays(ms: u32) -> impl Iterator<Item = (u16, u16)> {
    let long = ms > u32::from(u16::MAX) * 1000;
    let tail = long && !ms.is_multiple_of(1000);
    let seconds = ms / 1000 - u32::from(tail);
    split_delay(seconds, u32::from(u16::MAX))
        .map(move |s| if long { (s as u16, 1) } else { apng_delay(ms) })
        .chain(tail.then_some((1000 + (ms % 1000) as u16, 1000)))
}

fn apng(frames: &[Frame], path: &Path, s: &Settings, progress: Progress) -> Result<()> {
    let (w, h) = (frames[0].width, frames[0].height);
    let file = BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, w, h);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    // APNG의 num_plays는 0이면 무한 반복
    let count = frames.iter().map(|f| apng_delays(f.delay_ms).count()).sum::<usize>();
    enc.set_animated(u32::try_from(count)?, plays(s.apng_finite_loop, s.apng_loop_count).map_or(0, u32::from))?;
    if s.apng_256_colors {
        progress(0.0, "APNG 색 줄이는 중");
        return indexed_apng(frames, 90, enc, progress);
    }
    enc.set_color(png::ColorType::Rgba);
    let mut writer = enc.write_header()?;
    for (i, f) in frames.iter().enumerate() {
        write_apng_frame(&mut writer, f.delay_ms, &f.rgba())?;
        progress((i + 1) as f32 / frames.len() as f32, "APNG 저장 중");
    }
    writer.finish()?;
    Ok(())
}

fn write_apng_frame(writer: &mut png::Writer<impl Write>, ms: u32, pixels: &[u8]) -> Result<()> {
    for (num, den) in apng_delays(ms) {
        check_cancel()?;
        writer.set_frame_delay(num, den)?;
        writer.write_image_data(pixels)?;
    }
    Ok(())
}

// Rust 테스트 실행 파일도 창을 띄우지 않고 같은 코덱을 검사한다.
// 테스트에서는 main을 libtest가 만들기 때문에 인수 처리 전에 작업 모드를 나눈다.
#[cfg(test)]
#[used]
#[unsafe(link_section = ".CRT$XCU")]
static TEST_MEDIA_WORKER: extern "C" fn() = {
    extern "C" fn init() {
        opencam_media::run_if_worker();
    }
    init
};

/// ffmpeg 오류 메시지는 끝부분 이만큼만 남긴다
pub(crate) const STDERR_TAIL: usize = 8 * 1024;

/// stderr를 다른 스레드에서 끝까지 읽어 마지막 keep바이트만 남긴다.
/// 읽어 주지 않으면 ffmpeg가 오류를 많이 쓸 때(깨진 동영상 등) 파이프가 가득 차 ffmpeg가 멈추고,
/// stdin에 쓰거나 stdout을 기다리는 쪽도 같이 멈춘다.
pub(crate) fn spawn_stderr_tail(
    mut err: impl Read + Send + 'static,
    keep: usize,
) -> std::io::Result<std::thread::JoinHandle<String>> {
    std::thread::Builder::new().name("ffmpeg-stderr".into()).spawn(move || {
        let mut tail: Vec<u8> = Vec::new();
        let mut cut = false;
        let mut chunk = [0u8; 4096];
        loop {
            match err.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    tail.extend_from_slice(&chunk[..n]);
                    // 매번 앞을 지우면 느리므로 두 배가 넘으면 한 번에 자른다
                    if tail.len() > keep * 2 {
                        let extra = tail.len() - keep;
                        tail.drain(..extra);
                        cut = true;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        if tail.len() > keep {
            let extra = tail.len() - keep;
            tail.drain(..extra);
            cut = true;
        }
        let text = String::from_utf8_lossy(&tail);
        // 앞이 잘렸으면 첫 줄은 중간부터라 버린다
        let text = match (cut, text.find('\n')) {
            (true, Some(i)) => &text[i + 1..],
            _ => &text[..],
        };
        text.trim().to_string()
    })
}

/// 동영상 저장의 고정 FPS를 분수(분자, 분모)로 정한다. 프레임 시간이 모두 한 칸의 정수배가 되게
/// 프레임 시간들의 최대공약수를 쓰고, 60FPS를 넘으면 60FPS로 둔다(1FPS 아래로는 내리지 않는다).
/// 예전에는 1000을 가장 짧은 시간으로 나눈 몫(정수)을 써서, 600ms 프레임이 1FPS 한 칸(1초)이 되어 영상이 느려졌다.
fn video_rate(delays: impl Iterator<Item = u32>) -> (u64, u64) {
    fn gcd(a: u64, b: u64) -> u64 {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let mut g = 0u64;
    let mut min = u64::MAX;
    for d in delays {
        let d = d.max(10) as u64;
        g = gcd(g, d);
        min = min.min(d);
    }
    if g == 0 {
        return (10, 1); // 프레임이 없을 때 (예전 기본값 100ms와 같음)
    }
    // 한 칸 길이(ms): 모두 나누어떨어지는 길이가 너무 짧으면 가장 짧은 프레임 길이
    let step = if g >= 17 { g } else { min };
    if step < 17 {
        (60, 1)
    } else if step > 1000 {
        (1, 1)
    } else {
        let k = gcd(1000, step);
        (1000 / k, step / k)
    }
}

/// 누적 시간 t(ms)까지 들어가야 하는 출력 프레임 수. 반올림해서 전체 시간이 어긋나지 않게 한다.
fn output_frames_until(t: u64, fps_num: u64, fps_den: u64, written: u64) -> u64 {
    let n = t as u128 * fps_num as u128;
    let d = fps_den as u128 * 1000;
    (((n * 2 + d) / (d * 2)) as u64).max(written)
}

/// 긴 정지 화면은 픽셀을 한 번만 보내고 내장 인코더에서 같은 시간만큼 반복한다.
/// (원본 번호, 다음 전송 프레임 번호, 생략한 칸 수). 시간 식이 너무 길어지지 않게 32곳만 줄인다.
fn video_holds(frames: &[Frame], fps: (u64, u64)) -> Vec<(usize, u64, u64)> {
    let mut holds = Vec::new();
    let (mut ms, mut written, mut skipped) = (0, 0, 0);
    for (i, f) in frames.iter().enumerate() {
        ms += u64::from(f.delay_ms);
        let until = output_frames_until(ms, fps.0, fps.1, written);
        let count = until - written;
        if count >= 12 && holds.len() < 32 {
            holds.push((i, written + 1 - skipped, count - 1));
            skipped += count - 1;
        }
        written = until;
    }
    // 짧은 장면이 대부분이면 시간 변환을 거치지 않는 편이 낫다.
    if skipped < written.div_ceil(2) || written > (1 << 53) {
        holds.clear();
    }
    holds
}

fn video(frames: &[Frame], path: &Path, format: Format, quality: u8, s: &Settings, progress: Progress) -> Result<()> {
    check_cancel()?;
    let fps = video_rate(frames.iter().map(|f| f.delay_ms));
    let gpu = format == Format::Mp4 && s.mp4_gpu;
    if gpu {
        progress(0.0, "GPU 인코더 확인 중");
    }
    let enc = h264::choose(gpu, frames[0].width, frames[0].height, fps, quality, false, cancelled);
    check_cancel()?;
    let run = |enc| encode_video(frames, path, format, quality, s, progress, enc, fps);
    match run(enc) {
        Err(err) if enc != H264::Cpu && !cancelled() => {
            // 이미 원본이 있는 편집 저장만 처음부터 다시 할 수 있다.
            progress(0.0, "GPU 저장 실패, CPU로 다시 저장 중");
            run(H264::Cpu).with_context(|| format!("GPU 저장 실패 ({err:#}) 후 CPU 저장도 실패했습니다"))
        }
        result => result,
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_video(
    frames: &[Frame],
    path: &Path,
    format: Format,
    quality: u8,
    s: &Settings,
    progress: Progress,
    enc: H264,
    (fps_num, fps_den): (u64, u64),
) -> Result<()> {
    check_cancel()?;
    let mut cmd = ffmpeg()?;
    let (w, h) = (frames[0].width, frames[0].height);
    let message = if format == Format::Mp4 {
        format!("MP4 저장 중 ({})", enc.name())
    } else {
        "동영상 인코딩 중".to_owned()
    };
    let q = quality.min(100) as f32;
    // MP4는 투명을 못 쓴다: "다른 색으로 바꾸기"가 켜져 있으면 그 색, 아니면 검정 위에 합성
    let matte = matches!(format, Format::Mp4 | Format::Avif)
        .then(|| if s.mp4_replace_transparent { bgr(s.transparent_replace_color) } else { [0, 0, 0] });
    // 홀수 크기 WebM(yuva420p)에서 기본 검은 테두리가 남지 않게 투명으로 채운다
    let mut pad = match matte {
        Some([r, g, b]) => format!("pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0:color=#{r:02x}{g:02x}{b:02x}"),
        None => "pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0:color=black@0".into(),
    };
    let holds =
        if format == Format::Mp4 && enc == H264::Cpu { video_holds(frames, (fps_num, fps_den)) } else { Vec::new() };
    if !holds.is_empty() {
        // N은 0부터 시작한다. 다음 장면과 영상 끝의 시각을 생략한 칸만큼 뒤로 옮긴다.
        // 인코더에 필요한 색으로 한 번 바꾼 뒤 반복해야 같은 화면을 매번 다시 변환하지 않는다.
        pad.push_str(",format=yuv420p,setpts='N");
        for (_, start, skip) in &holds {
            pad.push_str(&format!("+{skip}*gte(N,{start})"));
        }
        pad.push_str(&format!("',fps={fps_num}/{fps_den}"));
    }
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .args(["-s", &format!("{w}x{h}"), "-r", &format!("{fps_num}/{fps_den}"), "-i", "pipe:0"])
        // yuv420p는 가로·세로가 짝수여야 한다
        .args(["-vf", &pad]);
    match format {
        Format::Mp4 => {
            enc.configure(&mut cmd, quality, false);
            cmd.args(["-movflags", "+faststart"]);
        }
        Format::Avif => {
            // AV1 정지/움직이는 그림. 화질 80 → crf 19 (0이 가장 좋음, 63이 가장 나쁨)
            let crf = (63.0 - q * 0.55).round() as u32;
            cmd.args(["-c:v", "libaom-av1", "-crf", &crf.to_string(), "-b:v", "0", "-cpu-used", "6", "-row-mt", "1"])
                .args(["-pix_fmt", "yuv420p", "-still-picture", "0", "-f", "avif"]);
        }
        _ => {
            let crf = (63.0 - q * 0.55).round() as u32; // 화질 80 → crf 19
            cmd.args(["-c:v", "libvpx-vp9", "-b:v", "0", "-crf", &crf.to_string(), "-pix_fmt", "yuva420p", "-row-mt", "1"]);
        }
    }
    cmd.arg(path).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    let child = cmd.spawn().context("ffmpeg 실행 실패")?;
    send_video(child, cancelled, |stdin| {
        let mut px = Vec::new();
        let mut decoded = None;
        let mut written = 0u64; // 지금까지 넣은 출력 프레임 수
        let mut holds = holds.iter().peekable();
        let mut t = 0u64;
        for (i, f) in frames.iter().enumerate() {
            check_cancel()?;
            t += f.delay_ms as u64;
            let mut until = output_frames_until(t, fps_num, fps_den, written);
            if i + 1 == frames.len() && until == 0 {
                until = 1; // 아주 짧은 영상이라도 한 장은 넣는다
            }
            if until == written {
                // 출력 한 칸보다 짧은 프레임: 건너뛰어도 전체 시간은 그대로다
                progress((i + 1) as f32 / frames.len() as f32 * 0.95, &message);
                continue;
            }
            if decoded != Some(f.pixels_id()) {
                f.decode_into(&mut px);
                if let Some(c) = matte {
                    composite_over(&mut px, c);
                }
                decoded = Some(f.pixels_id());
            }
            let count = if holds.next_if(|h| h.0 == i).is_some() { 1 } else { until - written };
            for _ in 0..count {
                check_cancel()?;
                stdin.write_all(&px)?;
            }
            written = until;
            progress((i + 1) as f32 / frames.len() as f32 * 0.95, &message);
        }
        Ok(())
    })
}

fn send_video(
    mut child: std::process::Child,
    stop: impl Fn() -> bool,
    send: impl FnOnce(&mut dyn Write) -> Result<()> + Send,
) -> Result<()> {
    let abort = |child: &mut std::process::Child| {
        let _ = child.kill();
        let _ = child.wait();
    };
    let err_tail = spawn_stderr_tail(child.stderr.take().unwrap(), STDERR_TAIL)
        .inspect_err(|_| abort(&mut child))
        .context("ffmpeg 실행 실패")?;
    let input = child.stdin.take().unwrap();
    // 인코더가 입력을 받지 않으면 한 장을 쓰는 중에도 멈출 수 있다.
    // 쓰기와 종료 대기를 나눠 두 단계 모두 취소할 수 있게 한다.
    let result = std::thread::scope(|scope| -> Result<_> {
        let writer = std::thread::Builder::new()
            .name("opencam-video".into())
            .spawn_scoped(scope, move || -> Result<()> {
                let mut input = BufWriter::new(input);
                send(&mut input)?;
                input.flush()?;
                Ok(())
            })
            .inspect_err(|_| abort(&mut child))
            .context("동영상 기록을 시작하지 못했습니다")?;
        let status = loop {
            if stop() {
                break Err(anyhow!(CANCEL_MESSAGE));
            }
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
                Err(e) => break Err(e.into()),
            }
        };
        // 먼저 인코더를 닫아야 가득 찬 파이프에서 기다리던 쓰기도 끝난다.
        if status.is_err() {
            abort(&mut child);
        }
        let sent = writer.join().map_err(|_| anyhow!("동영상 전송이 중단됐습니다"))?;
        Ok((status?, sent))
    });
    // ffmpeg가 끝나 stderr가 닫히면 스레드도 끝난다
    let err = err_tail.join().unwrap_or_default();
    if stop() {
        bail!(CANCEL_MESSAGE);
    }
    let (status, sent) = result?;
    if !status.success() {
        bail!("ffmpeg 오류: {err}");
    }
    sent
}

/// 대기열에는 최대 64 MiB 또는 한 장까지 둔다. 대기열이 차면 건너뛰지 않고 기다린다.
fn queue_frames(frame_bytes: usize) -> usize {
    (64 * 1024 * 1024 / frame_bytes.max(1)).clamp(1, 8)
}

// 전송 실패 직후에도 인코더가 앞서 받은 화면을 한동안 처리할 수 있다.
const ENCODER_IDLE: Duration = Duration::from_secs(30);

// Windows의 강제 종료는 파일을 바로 놓지 않을 수 있다. 정리할 시간을 주되 끝없이 기다리지 않는다.
fn stop_encoder(child: &mut std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::WaitForSingleObject;

    let _ = child.kill();
    let _ = unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), 2_000) };
}

fn encoder_progress(child: &std::process::Child, target: &RecordingTemp) -> impl PartialEq + use<> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Threading::{GetProcessIoCounters, IO_COUNTERS};

    let mut io = IO_COUNTERS::default();
    let transferred = unsafe { GetProcessIoCounters(HANDLE(child.as_raw_handle()), &mut io) }
        .ok()
        .map(|_| (io.ReadTransferCount, io.WriteTransferCount));
    // Wine에서는 쓰는 중에도 위 통계가 0일 수 있다. 처음 확보한 파일 자체도 확인한다.
    let output = target.file.as_ref().and_then(|file| file.metadata().ok());
    (transferred, output.map(|m| (m.len(), m.modified().ok())))
}

fn wait_for_encoder(
    child: &mut std::process::Child,
    target: &RecordingTemp,
    idle: Duration,
) -> Result<std::process::ExitStatus> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::WaitForSingleObject;

    let handle = HANDLE(child.as_raw_handle());
    let mut last = encoder_progress(child, target);
    loop {
        match unsafe { WaitForSingleObject(handle, idle.as_millis() as u32) } {
            WAIT_OBJECT_0 => return Ok(child.wait()?),
            WAIT_TIMEOUT => {
                let now = encoder_progress(child, target);
                if now == last {
                    break;
                }
                last = now;
            }
            _ => {
                let err = std::io::Error::last_os_error();
                stop_encoder(child);
                return Err(err.into());
            }
        }
    }
    stop_encoder(child);
    bail!("MP4를 마무리하는 중 인코더가 응답하지 않습니다")
}

/// 인코더가 정상적으로 마무리한 파일. 전송이 끊긴 경우에도 소리를 합칠 수 있도록 경로를 보존한다.
#[derive(Debug)]
pub struct SavedMp4 {
    pub path: PathBuf,
    pub partial: bool,
}

/// 녹화하면서 MP4로 바로 저장. 프레임은 다른 스레드에서 ffmpeg로 보낸다.
pub struct Mp4Stream {
    target: RecordingTemp,
    pub format: CaptureFormat,
    child: std::process::Child,
    frame_bytes: usize,
    tx: Option<crossbeam_channel::Sender<(std::sync::Arc<Vec<u8>>, u32)>>,
    writer: Option<std::thread::JoinHandle<()>>,
    /// ffmpeg가 더 받지 못하게 됐다 (디스크가 가득 참, ffmpeg가 꺼짐 등)
    failed: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Mp4Stream {
    /// faststart: 다 만든 뒤 파일 정보를 앞쪽으로 옮긴다(웹에서 바로 재생되게). 파일을 한 번 더 쓰는 일이라,
    /// 뒤에 소리를 넣으면서 어차피 다시 쓸 때는 끈다.
    #[cfg(test)]
    pub fn start(path: &Path, w: u32, h: u32, fps: u32, quality: u8, faststart: bool) -> Result<Self> {
        Self::start_with(path, (w, h), fps, quality, faststart, H264::Cpu, CaptureFormat::Rgba)
    }

    pub fn start_with(
        path: &Path,
        (w, h): (u32, u32),
        fps: u32,
        quality: u8,
        faststart: bool,
        enc: H264,
        format: CaptureFormat,
    ) -> Result<Self> {
        let mut cmd = ffmpeg()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let rgba_bytes = crate::frame::packable_len(w, h).ok_or_else(|| anyhow!("녹화 크기가 잘못됐습니다"))?;
        let frame_bytes = rgba_bytes / 4 * format.bytes();
        let input = match format {
            CaptureFormat::Rgb24 => "rgb24",
            CaptureFormat::Rgba => "rgba",
        };
        cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", input])
            .args(["-s", &format!("{w}x{h}"), "-r", &fps.clamp(1, 100).to_string(), "-i", "pipe:0"])
            .args(["-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2"]);
        enc.configure(&mut cmd, quality, true);
        if faststart {
            cmd.args(["-movflags", "+faststart"]);
        }
        cmd.arg(path).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        // 두 창에서 같은 시각에 녹화해도 다른 창의 영상을 덮어쓰지 않는다.
        let target = RecordingTemp::create(path).context("새 MP4 파일을 만들 수 없습니다")?;
        let child = cmd.spawn().context("ffmpeg 실행 실패")?;
        Self::with_writer(target, child, format, frame_bytes)
    }

    fn with_writer(
        target: RecordingTemp,
        mut child: std::process::Child,
        format: CaptureFormat,
        frame_bytes: usize,
    ) -> Result<Self> {
        let mut stdin = BufWriter::new(child.stdin.take().unwrap());
        // 녹화가 잠깐 밀려도 버틸 만큼만 쌓아 둔다 (너무 밀리면 녹화가 기다린다)
        let (tx, rx) = crossbeam_channel::bounded::<(std::sync::Arc<Vec<u8>>, u32)>(queue_frames(frame_bytes));
        let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = failed.clone();
        let writer = std::thread::Builder::new()
            .name("opencam-mp4".into())
            .spawn(move || {
                for (px, copies) in rx {
                    for _ in 0..copies {
                        if stdin.write_all(&px).is_err() {
                            flag.store(true, std::sync::atomic::Ordering::SeqCst);
                            return;
                        }
                    }
                }
                if stdin.flush().is_err() {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            })
            .inspect_err(|_| stop_encoder(&mut child))
            .context("MP4 기록을 시작할 수 없습니다")?;
        Ok(Mp4Stream {
            target,
            format,
            child,
            frame_bytes,
            tx: Some(tx),
            writer: Some(writer),
            failed,
        })
    }

    pub fn path(&self) -> &Path {
        self.target.path()
    }

    /// GPU 영상은 큰 픽셀 배열과 전송 스레드 없이 이미 준비한 공유 화면을 쓴다.
    pub(crate) fn start_shared(
        path: &Path,
        connect: impl FnOnce(&mut std::process::Child) -> Result<()>,
    ) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let target = RecordingTemp::create(path)?;
        let mut child = opencam_media::gpu_command(path)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let ready = (|| -> Result<()> {
            connect(&mut child)?;
            let mut stdout = child.stdout.take().context("GPU 응답 통로를 열 수 없습니다")?;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new().name("opencam-gpu-ready".into()).spawn(move || {
                let mut ack = [0];
                let _ = tx.send(stdout.read_exact(&mut ack).is_ok() && ack == *b"1");
            })?;
            if !rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap_or(false) {
                bail!("GPU 인코더를 시작할 수 없습니다");
            }
            Ok(())
        })();
        if let Err(err) = ready {
            stop_encoder(&mut child);
            return Err(err);
        }
        Ok(Self {
            target,
            format: CaptureFormat::Rgb24,
            child,
            frame_bytes: 0,
            tx: None,
            writer: None,
            failed: Default::default(),
        })
    }

    /// 공유 화면을 읽을 횟수. 0은 정상 종료다.
    pub(crate) fn shared_frame(&mut self, copies: u32) -> Result<()> {
        self.child.stdin.as_mut().context("GPU 전송이 끝났습니다")?.write_all(&copies.to_le_bytes())?;
        Ok(())
    }

    pub(crate) fn transfer_failed(&self) {
        self.failed.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// 더 저장할 수 없게 됐나 (디스크가 가득 참 등). 녹화하는 쪽이 보고 녹화를 멈춘다.
    pub fn failed(&self) -> bool {
        self.failed.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// 대기열이 찼으면 자리가 날 때까지 기다리되 읽기와 쓰기가 모두 멈추면 녹화를 중단한다.
    pub fn push(&mut self, px: std::sync::Arc<Vec<u8>>, copies: u32) -> Result<()> {
        self.push_with_timeout(px, copies, ENCODER_IDLE)
    }

    fn push_with_timeout(&mut self, px: std::sync::Arc<Vec<u8>>, copies: u32, idle: Duration) -> Result<()> {
        use crossbeam_channel::{SendTimeoutError, TrySendError};

        if copies == 0 {
            return Ok(());
        }
        let tx = self.tx.as_ref().context("MP4 전송 통로가 닫혔습니다")?;
        if px.len() != self.frame_bytes {
            self.transfer_failed();
            bail!("MP4에 넣을 화면 크기가 바뀌었습니다");
        }
        match tx.try_send((px, copies)) {
            Ok(()) => return Ok(()),
            Err(TrySendError::Full(mut pending)) => loop {
                let before = encoder_progress(&self.child, &self.target);
                match tx.send_timeout(pending, idle) {
                    Ok(()) => return Ok(()),
                    Err(SendTimeoutError::Disconnected(_)) => break,
                    Err(SendTimeoutError::Timeout(frame)) => {
                        if encoder_progress(&self.child, &self.target) == before {
                            self.transfer_failed();
                            stop_encoder(&mut self.child);
                            bail!("화면을 보내는 중 MP4 인코더가 응답하지 않습니다");
                        }
                        pending = frame;
                    }
                }
            },
            Err(TrySendError::Disconnected(_)) => {}
        }
        self.transfer_failed();
        bail!("MP4 인코더로 화면을 보낼 수 없습니다")
    }

    pub fn finish(self) -> Result<SavedMp4> {
        self.finish_with_timeout(ENCODER_IDLE)
    }

    fn finish_with_timeout(mut self, idle: Duration) -> Result<SavedMp4> {
        let shared = self.child.stdin.is_some();
        if shared {
            if self.shared_frame(0).is_err() {
                self.transfer_failed();
            }
            drop(self.child.stdin.take());
        }
        drop(self.tx.take());
        // 전송 스레드는 가득 찬 파이프에서 기다릴 수 있다. 인코더가 종료돼야 쓰기도 풀린다.
        let status = wait_for_encoder(&mut self.child, &self.target, idle);
        if let Some(w) = self.writer.take()
            && status.is_ok()
            && w.join().is_err()
        {
            self.transfer_failed();
        }
        if status.as_ref().is_ok_and(|s| s.success()) {
            let partial = self.failed();
            if !partial || (shared && self.target.path().metadata().is_ok_and(|m| m.len() > 0)) {
                return Ok(SavedMp4 { path: self.target.keep(), partial });
            }
        }
        // 기록이 중간에 끊겨도 이미 담은 영상은 복구할 수 있다. 빈 파일만 지운다.
        if !self.target.path().metadata().is_ok_and(|m| m.len() == 0) {
            self.target.keep();
        }
        bail!("MP4 바로 저장 실패 (ffmpeg 종료 코드 {:?})", status?.code())
    }
}

impl Drop for Mp4Stream {
    /// finish 없이 버려졌으면(녹화 시작 실패, 화면이 한 장도 없음) ffmpeg를 끄고 만들던 파일을 지운다.
    /// 그냥 두면 빈 MP4가 저장 폴더에 남았다.
    fn drop(&mut self) {
        if self.tx.is_none() && self.child.stdin.is_none() {
            return; // finish가 이미 마무리했다
        }
        drop(self.tx.take());
        stop_encoder(&mut self.child);
        // 인코더가 파일을 놓은 뒤 target이 정리한다.
    }
}

/// 영상과 같은 폴더에서 이번 녹화에 쓸 빈 파일을 먼저 확보한다.
/// 이전 녹화의 파일이 남아 있으면 다른 이름으로 다시 시도한다.
#[derive(Debug)]
pub(crate) struct RecordingTemp {
    path: PathBuf,
    file: Option<std::fs::File>,
}

impl RecordingTemp {
    fn create(path: &Path) -> std::io::Result<Self> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
            // 코덱이 읽고 쓸 수 있게 하되 이름 바꾸기와 삭제는 파일을 놓을 때까지 막는다.
            // 이름만 기억했다가 취소하면 그 자리에 새로 들어온 다른 파일을 지울 수 있다.
            options.share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0);
        }
        Ok(Self { path: path.to_owned(), file: Some(options.open(path)?) })
    }

    fn reserve(video: &Path, kind: &str) -> Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = video.parent().context("녹화 파일을 저장할 폴더가 없습니다")?;
        std::fs::create_dir_all(dir)?;
        loop {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!(".opencam-{}-{seq}.{kind}", std::process::id());
            let path = dir.join(name);
            match Self::create(&path) {
                Ok(temp) => return Ok(temp),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e).context("녹화용 임시 파일을 만들 수 없습니다"),
            }
        }
    }

    pub(crate) fn audio(video: &Path) -> Result<Self> {
        // 소리를 합치지 못하면 이름을 바꾸거나 복사하지 않고도 열 수 있게 한다.
        Self::reserve(video, "audio.m4a")
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn keep(&mut self) -> PathBuf {
        std::mem::take(&mut self.path)
    }
}

impl Drop for RecordingTemp {
    fn drop(&mut self) {
        drop(self.file.take());
        if !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// 16비트 스테레오 소리를 stdin으로 받아 AAC 파일로 만드는 ffmpeg를 띄운다.
/// 녹화하는 동안 소리를 미리 바꿔 두면, 녹화가 끝났을 때 영상에 붙이기만 하면 된다.
pub(crate) fn aac_encoder(audio: &RecordingTemp, rate: u32) -> Result<std::process::Child> {
    let mut cmd = ffmpeg()?;
    cmd.args(["-y", "-hide_banner", "-loglevel", "error"])
        .args(["-f", "s16le", "-ar", &rate.to_string(), "-ac", "2", "-i", "pipe:0"])
        // AAC는 48000Hz까지가 무난하다
        .args(["-c:a", "aac", "-b:a", "160k", "-ar", &rate.min(48000).to_string(), "-f", "mp4"])
        .arg(audio.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn().context("ffmpeg 실행 실패")
}

/// 녹화가 끝난 직후의 영상이다. 소리 입력을 기다리거나 합치는 사이에 바뀌면 덮어쓰지 않는다.
pub(crate) struct VideoForMux<'a> {
    path: &'a Path,
    original: FileState,
}

impl<'a> VideoForMux<'a> {
    pub(crate) fn new(path: &'a Path) -> Result<Self> {
        let original = file_state(path)?.context("녹화한 영상을 찾을 수 없습니다")?;
        Ok(Self { path, original })
    }
}

/// 소리와 함께 녹화한 MP4를 마무리한다: 소리 파일(`aac_encoder`가 만든 것)이 있으면 넣고,
/// 파일 정보를 앞쪽으로 옮긴다(faststart). 영상도 소리도 다시 만들지 않고 그대로 옮긴다.
/// 소리가 영상보다 조금 길 수 있어 영상 길이(total)에서 자른다. 실패하면 원래 MP4는 그대로 남는다.
pub(crate) fn finish_mp4(input: &VideoForMux<'_>, audio: Option<&Path>, total: std::time::Duration) -> Result<()> {
    let video = input.path;
    check_unchanged(video, Some(input.original))?;
    let mut cmd = ffmpeg()?;
    // 새 파일로 만든 뒤 성공했을 때만 원래 파일과 바꾼다
    let mut tmp = RecordingTemp::reserve(video, "mux.tmp")?;
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-i"]).arg(video);
    if let Some(audio) = audio {
        cmd.arg("-i").arg(audio).args(["-map", "0:v:0", "-map", "1:a:0"]);
    }
    cmd.args(["-c", "copy"])
        .args(["-t", &format!("{:.3}", total.as_secs_f64())])
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(tmp.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().context("ffmpeg 실행 실패")?;
    let status = wait_for_encoder(&mut child, &tmp, ENCODER_IDLE)?;
    if !status.success() {
        bail!("ffmpeg 종료 코드 {:?}", status.code());
    }
    // 막 만든 MP4는 백신 같은 다른 프로그램이 잠깐 잡고 있을 수 있어, 바꾸기를 몇 번 다시 해 본다
    drop(tmp.file.take());
    for attempt in 1..=5 {
        check_unchanged(video, Some(input.original))?;
        match std::fs::rename(tmp.path(), video) {
            Ok(()) => {
                tmp.keep(); // 이동을 끝냈으므로 이전 경로를 지우지 않는다.
                break;
            }
            Err(e) if attempt == 5 => return Err(e).context("마무리한 파일로 바꾸지 못했습니다"),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
        }
    }
    Ok(())
}

/// 투명한 부분을 배경색(RGB, `bgr()`로 바꾼 값) 위에 합성한다 (MP4는 투명을 지원하지 않는다)
fn composite_over(px: &mut [u8], rgb: [u8; 3]) {
    crate::simd::flatten(px, rgb);
}

/// name.png → name_0001.png, name_0002.png ...
pub fn png_sequence_paths(path: &Path, count: usize) -> Vec<PathBuf> {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "frame".into());
    let dir = path.parent().unwrap_or(Path::new("."));
    (1..=count).map(|i| dir.join(format!("{stem}_{i:04}.png"))).collect()
}

fn planned_paths(frames: &[Frame], path: &Path, opt: &ExportOptions, s: &Settings) -> Result<Vec<PathBuf>> {
    if opt.format != Format::Png {
        return Ok(vec![path.to_path_buf()]);
    }
    // 장수만 필요하므로 크기 조절과 진행 막대 그리기는 건너뛴다.
    let mut opt = opt.clone();
    opt.resize_percent = 100;
    opt.embed_progress = false;
    Ok(png_sequence_paths(path, prepare(frames, &opt, s)?.len()))
}

pub fn conflicts(frames: &[Frame], path: &Path, opt: &ExportOptions, s: &Settings) -> Result<Overwrites> {
    existing_files(&planned_paths(frames, path, opt, s)?, check_cancel)
}

pub fn existing_files(paths: &[PathBuf], check: impl Fn() -> Result<()>) -> Result<Overwrites> {
    let mut existing = Overwrites::new();
    for name in paths {
        check()?;
        if let Some(version) = file_version(name)? {
            existing.insert(name.clone(), version);
        }
    }
    Ok(existing)
}

fn png_sequence(
    frames: &[Frame],
    path: &Path,
    confirmed: Option<&Overwrites>,
    progress: Progress,
    check: impl Fn() -> Result<()> + Sync,
) -> Result<SavedFiles> {
    let paths = png_sequence_paths(path, frames.len());
    let done = std::sync::atomic::AtomicUsize::new(0);
    let versions = publish_files(&paths, confirmed, &check, |i, temp| {
        let f = &frames[i];
        write_png(temp, f.width, f.height, &f.rgba())?;
        let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        progress(n as f32 / frames.len() as f32, "PNG 저장 중");
        Ok(())
    })?;
    Ok(SavedFiles { paths, versions })
}

/// 이전 실행에서 남긴 원본이나 다른 저장 작업의 파일을 건드리지 않도록 새 폴더만 쓴다.
fn create_temp_dir(dir: &Path, prefix: &str) -> std::io::Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{prefix}_{}_{n}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// 저장할 곳에 임시 폴더를 만들어 파일을 전부 완성한다. 확장자는 그대로 둔다(동영상 형식 선택).
/// 교체 도중에 잠긴 파일을 만나거나 취소하면 앞의 파일도 되돌린다.
pub(crate) fn write_files(
    paths: &[PathBuf],
    confirmed: Option<&Overwrites>,
    check: impl Fn() -> Result<()> + Sync,
    write: impl Fn(usize, &Path) -> Result<()> + Sync,
) -> Result<()> {
    publish_files(paths, confirmed, check, write).map(|_| ())
}

#[derive(Debug)]
pub(crate) struct UnverifiedMove(pub(crate) PathBuf);

impl std::fmt::Display for UnverifiedMove {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}에 파일을 옮겼지만 저장본을 확인할 수 없습니다. 다시 저장해 주세요", self.0.display())
    }
}

fn publish_files(
    paths: &[PathBuf],
    confirmed: Option<&Overwrites>,
    check: impl Fn() -> Result<()> + Sync,
    write: impl Fn(usize, &Path) -> Result<()> + Sync,
) -> Result<Overwrites> {
    publish_with_check(
        paths,
        confirmed,
        check,
        write,
        #[cfg(windows)]
        FileState::after_move,
    )
}

fn publish_with_check(
    paths: &[PathBuf],
    confirmed: Option<&Overwrites>,
    check: impl Fn() -> Result<()> + Sync,
    write: impl Fn(usize, &Path) -> Result<()> + Sync,
    #[cfg(windows)] verify_move: impl Fn(FileState, &std::fs::File) -> Result<FileState>,
) -> Result<Overwrites> {
    use std::fs;
    let Some(first) = paths.first() else { return Ok(Overwrites::new()) };
    let dir = first.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let originals = paths.iter().map(|path| original(path, confirmed)).collect::<Result<Vec<_>>>()?;
    let stage = create_temp_dir(dir, ".opencam_saving")?;
    let mut keep = false;
    let result = (|| {
        let pending = stage.join("new");
        fs::create_dir(&pending)?;
        let temps = paths
            .iter()
            .map(|p| p.file_name().map(|name| pending.join(name)).context("파일 이름이 없습니다"))
            .collect::<Result<Vec<_>>>()?;
        if let [temp] = temps.as_slice() {
            check()?;
            write(0, temp)?;
        } else {
            temps.par_iter().enumerate().try_for_each(|(i, p)| {
                check()?;
                write(i, p).with_context(|| format!("{}에 저장할 수 없습니다", paths[i].display()))
            })?;
        }
        // 동시에 같은 이름으로 내보내도 복원할 때 서로의 파일이 섞이지 않게 한다.
        static PUBLISH: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = PUBLISH.lock().unwrap_or_else(|e| e.into_inner());
        let mut backups = Vec::with_capacity(paths.len());
        let mut versions = Overwrites::new();
        let result: Result<()> = temps.iter().zip(paths).enumerate().try_for_each(|(index, (src, dst))| {
            check()?;
            let more = index + 1 < paths.len();
            let track = more || confirmed.is_some();
            // 완성한 파일을 열어 둔다. 옮긴 경로를 다시 열면 그 사이에 생긴 다른 파일을 지울 수 있다.
            #[cfg(windows)]
            let written = if track {
                let file = open_for_state(src)?;
                Some((opened_state(&file)?, file))
            } else {
                None
            };
            #[cfg(not(windows))]
            let written = if track { file_state(src)? } else { None };
            // 마지막 파일도 교체한 뒤 확인에 실패할 수 있으므로, 확인할 파일은 모두 원본을 남긴다.
            let backup = replace_file(src, dst, &stage, track, originals[index])
                .with_context(|| format!("{}에 저장할 수 없습니다", dst.display()))?;
            #[cfg(windows)]
            let written = written
                .map(|(state, file)| {
                    verify_move(state, &file).with_context(|| UnverifiedMove(dst.clone())).map_err(|error| {
                        // 옮긴 파일의 번호를 모르면 그 경로를 지우거나 덮어쓸 수 없다.
                        // 이 파일의 원본이 있으면 보관하고 그 앞의 파일들만 복원한다.
                        if backup.is_some() {
                            keep = true;
                            error.context(format!("복구용 원본을 보관한 폴더 {}", stage.display()))
                        } else {
                            error
                        }
                    })
                })
                .transpose()?;
            if let Some(state) = written
                && confirmed.is_some()
            {
                versions.insert(dst.clone(), state.version());
            }
            if more
                && let Some(written) = written
            {
                backups.push((backup, written));
            }
            Ok(())
        });
        if let Err(error) = result {
            // 실제로 교체한 파일까지만 역순으로 되돌린다. 한 곳이 잠겨도 나머지는 계속 복원한다.
            let mut failed = None;
            for (path, (old, written)) in paths.iter().zip(backups).rev() {
                let restore = check_unchanged(path, Some(written)).and_then(|_| match old {
                    Some(old) => Ok(fs::rename(old, path)?),
                    None => Ok(fs::remove_file(path)?),
                });
                if let Err(e) = restore {
                    failed = Some(format!("{}을 되돌릴 수 없습니다 ({e})", path.display()));
                }
            }
            if let Some(problem) = failed {
                keep = true;
                return Err(error.context(format!("{problem}. 복구용 파일을 보관한 폴더 {}", stage.display())));
            }
            return Err(error);
        }
        Ok(versions)
    })();
    if !keep {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

#[cfg(all(test, windows))]
thread_local! {
    /// 테스트용: 이 스레드에서 저장하면 파일을 옮긴 뒤 번호를 읽지 못한 것으로 한다.
    pub(crate) static FAIL_AFTER_MOVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Clone, Copy, PartialEq)]
struct FileState {
    #[cfg(windows)]
    id: (u32, u32, u32),
    len: u64,
    modified: Option<std::time::SystemTime>,
    readonly: bool,
    #[cfg(not(windows))]
    created: Option<std::time::SystemTime>,
}

impl FileState {
    // FAT에서는 폴더를 옮기면 파일 번호가 바뀔 수 있다. 크기와 시각은 옮기기 전 값을 지킨다.
    #[cfg(windows)]
    fn after_move(self, file: &std::fs::File) -> Result<Self> {
        #[cfg(test)]
        if FAIL_AFTER_MOVE.get() {
            bail!("파일 번호 읽기 실패");
        }
        Ok(Self { id: opened_id(file)?, ..self })
    }

    // 웹뷰의 숫자로 왕복하면 나노초 단위의 차이가 사라지므로 문자열로 보낸다.
    fn version(self) -> String {
        let nanos = |time: Option<std::time::SystemTime>| {
            time.map(|t| match t.duration_since(std::time::UNIX_EPOCH) {
                Ok(d) => d.as_nanos() as i128,
                Err(e) => -(e.duration().as_nanos() as i128),
            })
        };
        #[cfg(windows)]
        {
            // | 앞은 저장본을 찾을 드라이브와 파일 번호, 뒤는 변경을 검사할 크기와 시각이다.
            let (volume, high, low) = self.id;
            format!("{volume}-{high}-{low}|{}:{:?}", self.len, nanos(self.modified))
        }
        #[cfg(not(windows))]
        format!("{}:{:?}:{:?}", self.len, nanos(self.created), nanos(self.modified))
    }
}

pub fn file_version(path: &Path) -> Result<Option<String>> {
    Ok(file_state(path)?.map(FileState::version))
}

/// 저장본을 찾을 때만 크기와 시각을 제외한다. 삭제·이름 변경·덮어쓰기는 버전 전체를 비교한다.
pub(crate) fn file_key(version: &str) -> &str {
    // 파일 번호가 없는 형식은 이전처럼 전체 값이 일치해야 한다.
    version.split_once('|').map_or(version, |(id, _)| id)
}

fn original(path: &Path, confirmed: Option<&Overwrites>) -> Result<Option<FileState>> {
    let current = file_state(path)?;
    if let Some(known) = confirmed
        && current.map(FileState::version).as_ref() != known.get(path)
    {
        bail!("덮어쓰기를 확인하는 동안 파일이 바뀌었습니다. 확인 후 다시 저장해 주세요 ({})", path.display());
    }
    Ok(current)
}

#[cfg(windows)]
fn open_for_state(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES};
    std::fs::File::options().access_mode(FILE_READ_ATTRIBUTES.0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)
}

fn file_state(path: &Path) -> Result<Option<FileState>> {
    #[cfg(windows)]
    let file = open_for_state(path);
    #[cfg(not(windows))]
    let file = std::fs::symlink_metadata(path);
    match file {
        #[cfg(windows)]
        Ok(file) => opened_state(&file).map(Some),
        #[cfg(not(windows))]
        Ok(m) if m.is_file() => Ok(Some(FileState {
            len: m.len(),
            modified: m.modified().ok(),
            created: m.created().ok(),
            readonly: m.permissions().readonly(),
        })),
        #[cfg(not(windows))]
        Ok(_) => bail!("원본 파일을 확인할 수 없습니다"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("{}을 확인할 수 없습니다", path.display())),
    }
}

fn check_unchanged(path: &Path, before: Option<FileState>) -> Result<Option<FileState>> {
    let current = file_state(path)?;
    if current != before {
        bail!("저장 중에 원본이 바뀌었습니다. 파일을 확인하고 다시 저장해 주세요");
    }
    Ok(current)
}

/// 새 이름을 검사하고 옮기는 사이에 다른 프로그램이 만든 파일도 보호한다.
fn move_new(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
        // 임시 폴더 이름까지 붙이면 일반 Windows 경로의 길이 한도를 넘을 수 있다.
        let name = |p: &Path| -> Result<HSTRING> {
            use std::ffi::OsString;
            use std::path::{Component, Prefix};
            if p.as_os_str().len() < 248 && p.is_absolute() {
                return Ok(HSTRING::from(p.as_os_str()));
            }
            let full = std::path::absolute(p)?;
            let mut parts = full.components();
            let mut long = OsString::from(r"\\?\");
            match parts.next() {
                Some(Component::Prefix(prefix)) => match prefix.kind() {
                    Prefix::Disk(_) => long.push(full),
                    Prefix::UNC(server, share) => {
                        long.push(r"UNC\");
                        long.push(server);
                        long.push(r"\");
                        long.push(share);
                        long.push(parts.as_path());
                    }
                    _ => long = full.into_os_string(),
                },
                _ => long = full.into_os_string(),
            }
            Ok(HSTRING::from(long.as_os_str()))
        };
        // MoveFileW는 목적지에 파일이 있으면 교체하지 않고 실패한다.
        unsafe { MoveFileW(&name(src)?, &name(dst)?) }?;
    }
    #[cfg(not(windows))]
    std::fs::hard_link(src, dst)?;
    Ok(())
}

/// 되돌리거나 교체 뒤에 확인할 일이 없는 파일만 원본을 따로 보관하지 않는다.
fn replace_file(
    src: &Path,
    dst: &Path,
    stage: &Path,
    needs_backup: bool,
    before: Option<FileState>,
) -> Result<Option<PathBuf>> {
    use std::fs;
    if before.is_none() {
        move_new(src, dst).context("같은 이름의 파일이 생겼거나 파일을 옮길 수 없습니다. 저장할 이름을 확인해 주세요")?;
        return Ok(None);
    }
    let backup = match check_unchanged(dst, before)? {
        Some(state) if state.readonly => bail!("덮어쓸 수 없는 파일이나 폴더입니다"),
        Some(_) if needs_backup => {
            // 이름 변경을 막은 파일도 하드 링크는 생길 수 있다. 잠긴 동안은 그 링크도 지울 수 없다.
            #[cfg(windows)]
            let _can_replace = {
                use std::os::windows::fs::OpenOptionsExt;
                const DELETE: u32 = 0x0001_0000;
                fs::OpenOptions::new().access_mode(DELETE).open(dst)?
            };
            // 하드 링크를 쓸 수 없는 드라이브에서만 원본을 복사한다.
            let old = stage.join(dst.file_name().context("파일 이름이 없습니다")?);
            if fs::hard_link(dst, &old).is_err() {
                fs::copy(dst, &old)?;
                check_unchanged(dst, before)?;
            }
            Some(old)
        }
        _ => None,
    };
    // 원본 위에 직접 복사하면 용량 부족이나 쓰기 오류로 원본과 새 파일을 모두 잃을 수 있다.
    fs::rename(src, dst)?;
    Ok(backup)
}

pub fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<()> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    Ok(())
}

/// 파일 이름 규칙(%Y %m %d %H %M %S ...)을 현재 시각으로 채운다. 잘못된 규칙이면 기본 규칙을 쓴다.
pub fn file_name_from_rule(rule: &str) -> String {
    use std::fmt::Write as _;
    let now = chrono::Local::now();
    let mut s = String::new();
    if write!(s, "{}", now.format(rule)).is_err() || s.trim().is_empty() {
        s = now.format("opencam_%Y%m%d_%H%M%S").to_string();
    }
    // 파일 이름에 쓸 수 없는 글자는 바꾼다
    const BAD: &str = "\\/:*?\"<>|";
    s.chars().map(|c| if BAD.contains(c) { '_' } else { c }).collect()
}

/// 같은 이름 파일이 있으면 뒤에 (2), (3)...을 붙인다
pub fn unique_path(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{name}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..).map(|n| dir.join(format!("{name} ({n}).{ext}"))).find(|p| !p.exists()).unwrap()
}

#[cfg(test)]
pub(crate) struct CompositedGifFrame {
    pub(crate) rect: (u16, u16, u16, u16),
    pub(crate) dispose: gif::DisposalMethod,
    pub(crate) canvas: Vec<u8>,
    pub(crate) size: (u16, u16),
    pub(crate) delay_cs: u16,
}

/// 프레임을 표시한 화면을 모은다. 처분 방법은 그 화면을 모은 뒤 다음 장을 읽기 전에 적용한다.
#[cfg(test)]
pub(crate) fn composite_gif(bytes: &[u8]) -> Vec<CompositedGifFrame> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options.read_info(bytes).unwrap();
    let (w, h) = (usize::from(decoder.width()), usize::from(decoder.height()));
    let mut canvas = vec![0; w * h * 4];
    let mut out = Vec::new();
    while let Some(frame) = decoder.read_next_frame().unwrap() {
        let previous = (frame.dispose == gif::DisposalMethod::Previous).then(|| canvas.clone());
        let (left, top, bw, bh) = (
            usize::from(frame.left), usize::from(frame.top),
            usize::from(frame.width), usize::from(frame.height),
        );
        for y in 0..bh {
            for x in 0..bw {
                let src = (y * bw + x) * 4;
                let dst = ((top + y) * w + left + x) * 4;
                if frame.buffer[src + 3] != 0 {
                    canvas[dst..dst + 4].copy_from_slice(&frame.buffer[src..src + 4]);
                }
            }
        }
        out.push(CompositedGifFrame {
            rect: (frame.left, frame.top, frame.width, frame.height),
            dispose: frame.dispose,
            canvas: canvas.clone(),
            size: (w as u16, h as u16),
            delay_cs: frame.delay,
        });
        match frame.dispose {
            gif::DisposalMethod::Background => {
                for y in top..top + bh {
                    canvas[(y * w + left) * 4..(y * w + left + bw) * 4].fill(0);
                }
            }
            gif::DisposalMethod::Previous => canvas = previous.unwrap(),
            gif::DisposalMethod::Keep | gif::DisposalMethod::Any => {}
        }
    }
    out
}

/// 테스트용: 동영상 파일에 소리 줄기가 있는지, 길이가 몇 초인지 ffmpeg에게 물어본다
#[cfg(test)]
pub fn probe_audio(path: &Path) -> (bool, f64) {
    let out = ffmpeg().unwrap().args(["-hide_banner", "-i"]).arg(path).output().unwrap();
    let text = String::from_utf8_lossy(&out.stderr).to_string();
    // "Duration: 00:00:01.00, ..."
    let ms = text
        .split("Duration: ")
        .nth(1)
        .and_then(|t| t.split(',').next())
        .and_then(crate::import::parse_ffmpeg_timestamp)
        .unwrap_or(0);
    (text.contains("Audio: aac"), ms as f64 / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 프레임 시간들을 동영상으로 옮겼을 때의 전체 길이(ms)
    fn video_length_ms(delays: &[u32]) -> f64 {
        let (num, den) = video_rate(delays.iter().copied());
        let mut written = 0;
        let mut t = 0u64;
        for (i, d) in delays.iter().enumerate() {
            t += *d as u64;
            let mut until = output_frames_until(t, num, den, written);
            if i + 1 == delays.len() && until == 0 {
                until = 1;
            }
            written = until;
        }
        written as f64 * den as f64 * 1000.0 / num as f64
    }

    #[test]
    fn video_keeps_the_original_length() {
        // 600ms 슬라이드 10장 = 6초 (예전에는 1FPS가 되어 10초였다)
        assert_eq!(video_rate([600u32; 10].into_iter()), (5, 3));
        assert!((video_length_ms(&[600; 10]) - 6000.0).abs() < 1.0);
        // 100FPS 녹화(10ms) 300장 = 3초 (예전에는 60FPS로 한 장씩 넣어 5초였다)
        assert_eq!(video_rate([10u32; 300].into_iter()), (60, 1));
        assert!((video_length_ms(&[10; 300]) - 3000.0).abs() < 17.0);
        // 서로 다른 시간이 섞여도 전체 길이는 한 칸 안에서 맞는다
        let mixed = [40, 50, 40, 50, 600, 33, 33, 34, 1500];
        let total: u32 = mixed.iter().sum();
        assert!((video_length_ms(&mixed) - total as f64).abs() < 17.0);
        // 아주 긴 프레임만 있으면 1FPS
        assert_eq!(video_rate([3000u32, 5000].into_iter()), (1, 1));
        assert!((video_length_ms(&[3000, 5000]) - 8000.0).abs() < 1.0);
        // 아주 짧은 한 장도 한 칸은 들어간다
        assert!(video_length_ms(&[10]) > 0.0);
    }

    #[test]
    fn stream_queue_fits_resolution() {
        assert_eq!(queue_frames(1920 * 1080 * 4), 8);
        assert_eq!(queue_frames(3840 * 2160 * 4), 2);
        assert_eq!(queue_frames(7680 * 4320 * 4), 1);
        assert_eq!(queue_frames(1920 * 1080 * 3), 8);
        assert_eq!(queue_frames(3840 * 2160 * 3), 2);
        assert_eq!(queue_frames(7680 * 4320 * 3), 1);
    }

    #[test]
    fn packed_direct_video_decodes_like_rgba_even_at_odd_width() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("opencam_rgb24_{}", std::process::id()));
        let mut decoded = Vec::new();
        for format in [CaptureFormat::Rgba, CaptureFormat::Rgb24] {
            let path = dir.join(format!("{format:?}.mp4"));
            let mut stream = Mp4Stream::start_with(&path, (321, 181), 10, 90, true, H264::Cpu, format)?;
            for i in 0..5 {
                let mut px = Vec::new();
                for y in 0..181 {
                    for x in 0..321 {
                        let color = [(x + i * 8) as u8, (y * 3) as u8, (x ^ y ^ i) as u8, 255];
                        px.extend_from_slice(&color[..format.bytes()]);
                    }
                }
                stream.push(std::sync::Arc::new(px), 2)?;
            }
            stream.finish()?;
            let info = crate::import::probe_video(&path.to_string_lossy())?;
            assert_eq!((info.width, info.height, info.duration_ms), (322, 182, 1000));
            let out = ffmpeg()
                .unwrap()
                .args(["-v", "error", "-i"])
                .arg(&path)
                .args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
                .output()?;
            assert!(out.status.success() && out.stderr.is_empty());
            assert_eq!(out.stdout.len(), 322 * 182 * 3 / 2 * 10);
            decoded.push(out.stdout);
            std::fs::remove_file(&path)?;
        }
        std::fs::remove_dir(dir)?;
        assert!(decoded[0] == decoded[1], "RGB24로 저장한 화면과 RGBA로 저장한 화면이 다릅니다");
        Ok(())
    }

    #[test]
    fn decoder_reuses_memory_across_distinct_frames() {
        let mut px = Vec::new();
        let mut addresses = Vec::new();
        for i in 0..12 {
            let f = Frame::from_rgba(137, 79, &[i, 8, i, 255].repeat(137 * 79), 80);
            f.decode_into(&mut px);
            assert_eq!(px, f.rgba());
            addresses.push(px.as_ptr());
        }
        assert!(addresses.iter().all(|p| *p == addresses[0]));
    }

    #[test]
    fn gpu_preference_round_trips_odd_mp4_and_preserves_existing_file() {
        let dir = std::env::temp_dir().join(format!("opencam_gpu_{}", std::process::id()));
        let path = dir.join("odd.mp4");
        let s = Settings { mp4_gpu: true, ..Settings::default() };
        let f = Frame::from_rgba(321, 181, &[123, 12, 99, 128].repeat(321 * 181), 100);
        let frames = [f.clone(), f.duplicate(), f.duplicate(), f.duplicate()];
        export(&frames, &path, &opts(Format::Mp4), &s, &|_, m| eprintln!("{m}")).unwrap();
        let info = crate::import::probe_video(&path.to_string_lossy()).unwrap();
        assert_eq!((info.width, info.height, info.duration_ms), (322, 182, 400));
        let original = std::fs::read(&path).unwrap();
        assert!(Mp4Stream::start(&path, 321, 181, 10, 90, true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_one_export_runs_and_a_late_stop_cannot_cancel_the_next_one() {
        let mut jobs = Jobs::default();
        jobs.stop(1);
        assert!(jobs.begin(1).is_err());
        assert!(!jobs.cancelled());
        jobs.begin(2).unwrap();
        assert!(jobs.begin(3).is_err());
        jobs.stop(1);
        assert!(!jobs.cancelled());
        jobs.stop(2);
        jobs.stop(1);
        assert!(jobs.cancelled());
        jobs.active = None;
        jobs.begin(3).unwrap();
        jobs.stop(2);
        assert!(!jobs.cancelled());
    }

    #[test]
    fn cancelling_a_video_releases_a_full_pipe_and_a_pending_finish() -> Result<()> {
        use std::time::{Duration, Instant};
        for blocked in [true, false] {
            // 인코더가 표준 입력을 받지 않고 따로 일하는 동안 저장을 취소한다.
            let child = ffmpeg()?
                .args(["-v", "error", "-re", "-f", "lavfi", "-i", "color=black:s=16x16:r=10", "-t", "6", "-f", "null", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()?;
            let start = Instant::now();
            let result = send_video(
                child,
                || start.elapsed() >= Duration::from_millis(150),
                |out| {
                    if blocked {
                        out.write_all(&vec![0; 2 * 1024 * 1024])?;
                    }
                    Ok(())
                },
            );
            assert_eq!(result.unwrap_err().to_string(), CANCEL_MESSAGE);
            assert!(start.elapsed() < Duration::from_secs(3), "취소했는데도 인코더가 끝날 때까지 기다렸습니다");
        }
        Ok(())
    }

    // 실제 GPU 없이 내장 코덱을 작업 프로세스로 쓴다. 화면이나 소리는 수집하지 않는다.
    fn test_shared_encoder(path: &Path, cmd: &mut std::process::Command) -> Result<Mp4Stream> {
        let target = RecordingTemp::create(path)?;
        let child = cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        Ok(Mp4Stream {
            target,
            child,
            format: CaptureFormat::Rgb24,
            frame_bytes: 0,
            tx: None,
            writer: None,
            failed: Default::default(),
        })
    }

    fn busy_encoder(seconds: &str) -> Result<std::process::Command> {
        let mut cmd = ffmpeg()?;
        cmd.args(["-v", "error", "-re", "-f", "lavfi", "-i", "color=black:s=16x16:r=10"])
            .args(["-t", seconds, "-f", "null", "-"]);
        Ok(cmd)
    }

    fn busy_shared_encoder(path: &Path, seconds: &str) -> Result<Mp4Stream> {
        test_shared_encoder(path, &mut busy_encoder(seconds)?)
    }

    fn stalled_pipe(path: &Path, bytes: usize) -> Result<Mp4Stream> {
        let target = RecordingTemp::create(path)?;
        let child = busy_encoder("8")?.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        Mp4Stream::with_writer(target, child, CaptureFormat::Rgb24, bytes)
    }

    #[test]
    fn stalled_pipe_releases_a_full_queue_and_allows_another_recording() -> Result<()> {
        let dir = image_test_dir("full_queue");
        let path = dir.join("다음.mp4");
        let px = std::sync::Arc::new(vec![0; 1024 * 1024 * 3]);
        let mut stream = stalled_pipe(&path, px.len())?;
        let idle = Duration::from_millis(500);
        // 한 장은 쓰다가 막히고 나머지는 대기열을 채운다. 다음 전송이 무한히 기다리면 안 된다.
        for _ in 0..=queue_frames(px.len()) {
            stream.push_with_timeout(px.clone(), 1, idle)?;
        }
        let start = std::time::Instant::now();
        let err = stream.push_with_timeout(px, 1, idle).unwrap_err();
        assert!(err.to_string().contains("응답하지 않습니다"), "{err}");
        assert!(stream.failed() && stream.finish().is_err());
        assert!(start.elapsed() < Duration::from_secs(4));
        assert!(!path.exists());
        let mut next = Mp4Stream::start(&path, 16, 16, 10, 80, true)?;
        next.push(std::sync::Arc::new(vec![0; 16 * 16 * 4]), 1)?;
        assert!(!next.finish()?.partial);
        assert_eq!(crate::import::probe_video(&path.to_string_lossy())?.duration_ms, 100);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn full_queue_waits_while_the_encoder_is_reading_frames() -> Result<()> {
        let dir = image_test_dir("slow_pipe");
        let path = dir.join("늦은 전송.mp4");
        let target = RecordingTemp::create(&path)?;
        let child = ffmpeg()?
            .args(["-y", "-v", "error", "-re", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "128x128"])
            .args(["-r", "20", "-i", "pipe:0", "-c:v", "libx264", "-tune", "zerolatency", "-flush_packets", "1"])
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let px = std::sync::Arc::new(vec![40; 128 * 128 * 3]);
        let mut stream = Mp4Stream::with_writer(target, child, CaptureFormat::Rgb24, px.len())?;
        // 첫 요청의 반복을 끝내기까지 대기열이 비지 않는다. 기다리는 동안 같은 요청을 두 번 넣어도 안 된다.
        let queued = queue_frames(px.len());
        stream.push(px.clone(), 50)?;
        for _ in 0..queued {
            stream.push(px.clone(), 1)?;
        }
        let start = std::time::Instant::now();
        let idle = Duration::from_millis(700);
        stream.push_with_timeout(px, 1, idle)?;
        assert!(start.elapsed() > idle);
        assert!(!stream.finish()?.partial);
        let info = crate::import::probe_video(&path.to_string_lossy())?;
        assert_eq!(info.duration_ms, (51 + queued as u64) * 50);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn stalled_pipe_times_out_during_write_and_after_input_closed() -> Result<()> {
        let dir = image_test_dir("stalled_pipe");
        let path = dir.join("남은 영상.mp4");
        for bytes in [3 * 1024 * 1024, 3] {
            let mut stream = stalled_pipe(&path, bytes)?;
            std::fs::write(&path, b"partial")?;
            stream.push(std::sync::Arc::new(vec![0; bytes]), 1)?;
            let start = std::time::Instant::now();
            let err = stream.finish_with_timeout(Duration::from_millis(500)).unwrap_err();
            assert!(err.to_string().contains("응답하지 않습니다"), "{err}");
            assert!(start.elapsed() < Duration::from_secs(4));
            assert_eq!(std::fs::read(&path)?, b"partial");
            std::fs::remove_file(&path)?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn stalled_shared_encoder_does_not_block_the_next_recording() -> Result<()> {
        use std::time::{Duration, Instant};

        let dir = image_test_dir("stalled_encoder");
        let path = dir.join("중단.mp4");
        let mut stream = busy_shared_encoder(&path, "6")?;
        std::fs::write(&path, b"partial")?;
        stream.shared_frame(1)?;
        stream.transfer_failed();
        let start = Instant::now();
        let err = stream.finish_with_timeout(Duration::from_millis(500)).unwrap_err();
        assert!(err.to_string().contains("응답하지 않습니다"), "{err}");
        assert!(start.elapsed() < Duration::from_secs(3));
        assert_eq!(std::fs::read(&path)?, b"partial");
        std::fs::remove_file(&path)?;

        let mut next = Mp4Stream::start(&path, 16, 16, 10, 80, true)?;
        next.push(std::sync::Arc::new(vec![0; 16 * 16 * 4]), 1)?;
        assert_eq!(next.finish()?.path, path);
        assert!(path.metadata()?.len() > 0);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn healthy_shared_encoder_gets_time_to_finish() -> Result<()> {
        let dir = image_test_dir("finishing_encoder");
        let path = dir.join("정상.mp4");
        let stream = busy_shared_encoder(&path, "1.5")?;
        assert_eq!(stream.finish()?.path, path);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    fn growing_shared_encoder(path: &Path, rate: &str, seconds: u32) -> Result<Mp4Stream> {
        let mut cmd = ffmpeg()?;
        cmd.args(["-y", "-v", "error", "-re", "-f", "lavfi", "-i"])
            .arg(format!("testsrc=size=320x180:rate={rate}:duration={seconds}"))
            .args(["-threads", "1", "-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency"])
            .args(["-crf", "16", "-pix_fmt", "yuv420p"])
            .args(["-flush_packets", "1", "-movflags", "+faststart", "-f", "mp4"])
            .arg(path);
        test_shared_encoder(path, &mut cmd)
    }

    #[test]
    fn failed_transfer_keeps_the_video_already_being_written() -> Result<()> {
        let dir = image_test_dir("finishing_after_transfer_failure");
        let path = dir.join("전송 지연.mp4");
        // 첫 2초에 파일 크기가 그대로여도 그 뒤에 쓰는 화면까지 남아야 한다.
        let stream = growing_shared_encoder(&path, "1/4", 12)?;
        let start = std::time::Instant::now();
        while path.metadata()?.len() == 0 {
            assert!(start.elapsed() < std::time::Duration::from_secs(3));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        stream.transfer_failed();
        let saved = stream.finish()?;
        assert!(saved.partial);
        assert_eq!(saved.path, path);
        assert_eq!(crate::import::probe_video(&path.to_string_lossy())?.duration_ms, 12_000);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    #[ignore = "30초가 지나도 저장 중인 합성 영상은 끝까지 기다린다"]
    fn growing_shared_mp4_survives_the_idle_check() -> Result<()> {
        let dir = image_test_dir("growing_encoder");
        let path = dir.join("저장 중.mp4");
        let stream = growing_shared_encoder(&path, "10", 35)?;
        assert_eq!(stream.finish()?.path, path);
        assert_eq!(crate::import::probe_video(&path.to_string_lossy())?.duration_ms, 35_000);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    #[ignore = "마지막 장에서 멈춘 인코더의 실제 대기 시간(30~60초)을 확인한다"]
    fn stalled_last_shared_frame_times_out_without_another_push() -> Result<()> {
        let dir = image_test_dir("stalled_last_frame");
        let path = dir.join("마지막.mp4");
        let mut stream = busy_shared_encoder(&path, "70")?;
        stream.shared_frame(1)?;
        let err = stream.finish().unwrap_err();
        assert!(err.to_string().contains("응답하지 않습니다"), "{err}");
        assert!(!path.exists());
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn failed_encoder_does_not_leave_an_empty_recording() {
        let dir = image_test_dir("empty_recording");
        let path = dir.join("빈 영상.mp4");
        let mut stream = Mp4Stream::start(&path, 16, 16, 10, 80, true).unwrap();
        // 첫 장을 쓰기 전에 인코더가 종료된 상황을 재현한다.
        stream.child.kill().unwrap();
        assert!(stream.finish().is_err());
        assert!(!path.exists());
        // 도중에 멈춘 경우에는 사용자가 복구할 수 있는 데이터를 남겨 둔다.
        let mut stream = Mp4Stream::start(&path, 16, 16, 10, 80, true).unwrap();
        stream.child.kill().unwrap();
        stream.child.wait().unwrap();
        std::fs::write(&path, b"partial").unwrap();
        assert!(stream.finish().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"partial");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_file_cannot_take_over_a_pending_recording_name() {
        let dir = image_test_dir("recording_names");
        let video = dir.join("영상.mp4");
        let stream = Mp4Stream::start(&video, 16, 16, 10, 80, true).unwrap();
        let temp = RecordingTemp::audio(&video).unwrap();
        let sound = temp.path().to_owned();
        let moved = dir.join("이동");
        let mut replaced = Vec::new();
        for path in [&sound, &video] {
            if std::fs::rename(path, &moved).is_ok() {
                std::fs::File::create_new(path).unwrap().write_all(b"another file").unwrap();
                replaced.push(path);
                let _ = std::fs::remove_file(&moved);
            }
        }
        drop(temp);
        drop(stream);
        for path in [&sound, &video] {
            if replaced.contains(&path) {
                assert_eq!(std::fs::read(path).unwrap(), b"another file");
            } else {
                assert!(!path.exists());
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn abandoned_direct_mp4_leaves_no_file() {
        let dir = std::env::temp_dir().join(format!("opencam_mp4_drop_{}", std::process::id()));
        let path = dir.join("v.mp4");
        let mut stream = Mp4Stream::start(&path, 16, 16, 10, 80, true).unwrap();
        stream.push(std::sync::Arc::new(vec![0; 16 * 16 * 4]), 3).unwrap();
        drop(stream);
        assert!(!path.exists(), "finish 없이 버린 MP4는 지운다");
        // finish한 것은 그대로 남는다
        let mut stream = Mp4Stream::start(&path, 16, 16, 10, 80, true).unwrap();
        stream.push(std::sync::Arc::new(vec![0; 16 * 16 * 4]), 3).unwrap();
        let saved = stream.finish().unwrap();
        assert!(saved.path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sound_is_encoded_while_recording_and_joined_to_the_video_in_sync() {
        let dir = std::env::temp_dir().join(format!("opencam_mux_{}", std::process::id()));
        // 1초짜리 영상 (10fps, 10장). 소리를 넣을 것이라 faststart는 끈다.
        let video = dir.join("v.mp4");
        let mut stream = Mp4Stream::start(&video, 16, 16, 10, 80, false).unwrap();
        for i in 0..10u8 {
            stream.push(std::sync::Arc::new(vec![i * 20; 16 * 16 * 4]), 1).unwrap();
        }
        stream.finish().unwrap();
        assert!(!probe_audio(&video).0);
        let before = std::fs::metadata(&video).unwrap().len();
        // 소리: 0.5초 무음 뒤에 0.9초 동안 440Hz 음 (영상보다 0.4초 길다)
        // 예전 이름으로 남아 있는 파일은 성공·실패 어느 쪽에서도 건드리지 않는다.
        let old_audio = video.with_extension("audio.tmp");
        let old_mux = video.with_extension("mux.tmp");
        std::fs::write(&old_audio, b"old audio").unwrap();
        std::fs::write(&old_mux, b"old mux").unwrap();
        let audio = RecordingTemp::audio(&video).unwrap();
        let other = RecordingTemp::audio(&video).unwrap();
        assert_ne!(audio.path(), other.path());
        assert_eq!(audio.path().parent(), video.parent());
        drop(other);
        let mut encoder = aac_encoder(&audio, 48000).unwrap();
        let pcm: Vec<u8> = (0..48000 * 14 / 10)
            .flat_map(|i| {
                let v = if i < 24000 { 0 } else { ((i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 8000.0) as i16 };
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect();
        encoder.stdin.take().unwrap().write_all(&pcm).unwrap();
        assert!(encoder.wait().unwrap().success());
        let capture = VideoForMux::new(&video).unwrap();
        finish_mp4(&capture, Some(audio.path()), std::time::Duration::from_secs(1)).unwrap();
        drop(audio);
        let (has_audio, secs) = probe_audio(&video);
        assert!(has_audio);
        assert!((secs - 1.0).abs() < 0.1, "영상 길이에서 잘라야 한다: {secs}초");
        assert!(std::fs::metadata(&video).unwrap().len() > before);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        // 소리를 다시 풀어 보면 음이 0.5초에서 시작한다 (변환·붙이기를 거쳐도 화면과 어긋나지 않는다)
        let out = ffmpeg()
            .unwrap()
            .args(["-v", "error", "-i"])
            .arg(&video)
            .args(["-vn", "-f", "s16le", "-ac", "1", "-ar", "48000", "-"])
            .output()
            .unwrap();
        let onset = out.stdout.chunks_exact(2).position(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() > 2000).unwrap();
        assert!((0.46..0.54).contains(&(onset as f64 / 48000.0)), "음이 시작한 때 {}초", onset as f64 / 48000.0);
        // 소리 파일이 없으면 실패하고, 원래 영상은 그대로 남는다
        let kept = std::fs::read(&video).unwrap();
        // 소리를 기다리는 동안 같은 자리에 다른 영상이 들어오면 재시도해도 바꾸지 않는다.
        assert!(finish_mp4(&capture, None, std::time::Duration::from_secs(1)).is_err());
        let updated = VideoForMux::new(&video).unwrap();
        assert!(finish_mp4(&updated, Some(&dir.join("none.tmp")), std::time::Duration::from_secs(1)).is_err());
        assert_eq!(std::fs::read(&video).unwrap(), kept);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        // 소리 없이 마무리만 해도 된다
        finish_mp4(&updated, None, std::time::Duration::from_secs(1)).unwrap();
        assert!(probe_audio(&video).0, "이미 들어 있는 소리는 그대로");
        assert_eq!(std::fs::read(&old_audio).unwrap(), b"old audio");
        assert_eq!(std::fs::read(&old_mux).unwrap(), b"old mux");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    static ESTIMATE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn frames(n: usize, delay: u32) -> Vec<Frame> {
        (0..n).map(|i| Frame::from_rgba(4, 4, &vec![(i * 40) as u8; 64], delay)).collect()
    }

    fn opts(format: Format) -> ExportOptions {
        ExportOptions {
            format,
            quality: 80,
            limit_fps: None,
            skip_similar: None,
            skip_similar_time_limit_ms: None,
            resize_percent: 100,
            embed_progress: false,
            protect_colors: vec![],
            gif_fit_50fps: false,
        }
    }

    fn fit(target_bytes: u64) -> FitOptions {
        FitOptions { target_bytes, allow_quality: true, allow_fps: true, allow_resize: true, min_quality: 50, min_fps: 10, min_resize: 50 }
    }

    #[test]
    fn fit_fps_limits_merge_exactly_n_frames() {
        // FPS 제한은 프레임을 합쳐 지키므로, 고른 제한 값이 정말 n장씩 합치는지 실제 가공으로 본다
        let s = Settings::default();
        for d in [16u32, 20, 33, 40, 50, 100] {
            let input = frames(60, d);
            for n in 2..=4 {
                let mut o = opts(Format::Webp);
                o.limit_fps = Some(limit_for_merge(d, n));
                assert_eq!(prepare(&input, &o, &s).unwrap().len(), 60usize.div_ceil(n as usize), "프레임 {d}ms, {n}장씩");
                assert_eq!(actual_fps(d, limit_for_merge(d, n)), (1000.0 / f64::from(d * n)).round() as u32);
            }
        }
    }

    #[test]
    fn fit_steps_stop_at_user_minimums() {
        let input = frames(10, 33);
        let opt = opts(Format::Webp);
        let low = FitOptions { min_quality: 23, min_fps: 7, min_resize: 25, ..fit(100) };
        let steps = fit_ladder(&input, &opt, &low);
        let last = steps.last().unwrap();
        assert_eq!((last.quality, last.limit_fps, last.resize_percent), (23, Some(8), 25));
        assert!(steps.iter().all(|s| s.quality >= 23 && s.resize_percent >= 25 && s.limit_fps.is_none_or(|f| f >= 7)));
        // 하한이 원래 값 이상이면 그 항목은 낮추지 않는다
        let none_lower = FitOptions { min_quality: 100, min_fps: 60, min_resize: 100, ..fit(100) };
        assert_eq!(fit_ladder(&input, &opt, &none_lower).len(), 1);
    }

    #[test]
    fn fit_steps_follow_limits_and_permissions() {
        let input = frames(10, 33);
        let mut opt = opts(Format::Gif);
        opt.quality = 85;
        opt.limit_fps = Some(15);
        opt.skip_similar = Some(5);
        opt.resize_percent = 60;
        // 바꿔도 되는 항목은 사용자가 정한 값을 무시하고 가장 큰 값(화질 100, 원래 30 FPS, 100%)부터
        let steps = fit_ladder(&input, &opt, &fit(100));
        // 같은 설정은 빼므로 61개 이하, 그래도 잘게 나뉜다
        assert!(steps.len() > 40 && steps.len() <= 61);
        let first = &steps[0];
        assert_eq!((first.quality, first.limit_fps, first.skip_similar, first.resize_percent), (100, None, None, 100));
        // 셋을 함께 같은 비율로 낮춘다: 가운데 단계는 화질·크기 75, FPS는 30과 10의 비율 가운데(약 17)에 가장 가까운 실제 FPS인 15(제한 16)
        assert!(steps.iter().any(|s| (s.quality, s.limit_fps, s.resize_percent) == (75, Some(16), 75)));
        let last = steps.last().unwrap();
        assert_eq!((last.quality, last.limit_fps, last.resize_percent), (50, Some(11), 50));
        // 뒤로 갈수록 모든 항목이 같거나 작다
        let fps = |s: &ExportOptions| s.limit_fps.unwrap_or(30);
        assert!(steps.windows(2).all(|w| w[1].quality <= w[0].quality && w[1].resize_percent <= w[0].resize_percent && fps(&w[1]) <= fps(&w[0])));
        assert!(steps.iter().all(|s| s.skip_similar.is_none()));
        // 바꾸면 안 되는 항목은 사용자가 정한 값 그대로
        let none = FitOptions { allow_quality: false, allow_fps: false, allow_resize: false, ..fit(100) };
        let only = fit_ladder(&input, &opt, &none);
        assert_eq!(only.len(), 1);
        assert_eq!((only[0].quality, only[0].limit_fps, only[0].skip_similar, only[0].resize_percent), (85, Some(15), Some(5), 60));
        let resize_only = fit_ladder(&input, &opt, &FitOptions { allow_resize: true, ..none });
        assert_eq!((resize_only[0].quality, resize_only[0].limit_fps, resize_only[0].resize_percent), (85, Some(15), 100));
        // 크기만 바뀌므로 100~50%의 서로 다른 값 51개
        assert_eq!(resize_only.len(), 51);
        assert!(resize_only.iter().all(|s| s.quality == 85 && s.limit_fps == Some(15)));
        assert_eq!(resize_only.last().unwrap().resize_percent, 50);
    }

    #[test]
    fn fit_jumps_several_steps_from_real_size() {
        // 예상 크기: 단계 하나에 약 12%씩 작아진다
        let probes = [(5, 200.0), (10, 110.0), (15, 60.0)];
        // 목표(100)를 20% 넘으면 한 칸이 아니라 목표의 95%에 닿을 만큼(2칸) 건너뛴다
        assert_eq!(next_fit_index(30, 100, &probes, &[(10, 120)]), Some(12));
        // 목표의 절반이면 위로 여러 칸
        assert_eq!(next_fit_index(30, 100, &probes, &[(10, 50)]), Some(5));
        // 목표의 90% 넘게 찼으면 그만
        assert_eq!(next_fit_index(30, 100, &probes, &[(10, 92)]), None);
        // 넘은 단계와 든 단계 사이에서만 고르고, 실제 저장 두 번의 비율을 쓴다
        assert_eq!(next_fit_index(30, 100, &probes, &[(10, 120), (12, 80)]), Some(11));
        assert_eq!(next_fit_index(30, 100, &probes, &[(10, 120), (11, 85)]), None);
        // 마지막 단계도 넘었으면 더 할 게 없다
        assert_eq!(next_fit_index(20, 100, &probes, &[(19, 120)]), None);
        // 어림할 자료가 없으면 한 칸씩
        assert_eq!(next_fit_index(20, 100, &[], &[(3, 120)]), Some(4));
        assert_eq!(next_fit_index(20, 100, &[], &[(3, 50)]), Some(2));
    }

    #[test]
    fn fit_saves_and_reports_actual_size() {
        let _guard = ESTIMATE_TEST_LOCK.lock().unwrap();
        let input: Vec<Frame> = (0..60).map(|i| {
            let px: Vec<u8> = (0..32 * 24).flat_map(|p| {
                let v = ((p * 73 + i * 41 + (p * i * 17)) % 256) as u8;
                [v, v.wrapping_mul(7), v.wrapping_add(43), 255]
            }).collect();
            Frame::from_rgba(32, 24, &px, 33)
        }).collect();
        let opt = opts(Format::Webp);
        let s = Settings::default();
        let dir = image_test_dir("fit_webp");
        let path = dir.join("fit.webp");
        let (_, generous) = export_fit(&input, &path, &opt, &fit(u64::MAX), &s, None, &|_, _| {}).unwrap();
        assert!(generous.fitted && generous.quality == 100 && generous.resize_percent == 100 && path.exists());
        let largest = std::fs::metadata(&path).unwrap().len();
        let (_, tiny) = export_fit(&input, &path, &opt, &fit(1), &s, None, &|_, _| {}).unwrap();
        let smallest = std::fs::metadata(&path).unwrap().len();
        assert!(!tiny.fitted && tiny.quality == 50 && tiny.resize_percent == 50 && path.exists());
        assert!(smallest < largest);
        let target = (largest + smallest) / 2;
        let (_, medium) = export_fit(&input, &path, &opt, &fit(target), &s, None, &|_, _| {}).unwrap();
        assert!(!medium.fitted || std::fs::metadata(&path).unwrap().len() <= target);
        // 무손실 WebP는 화질을 낮추면 오히려 커진다: 화질은 그대로 두고 크기만 줄인다
        let lossless = Settings { webp_lossless: true, ..Settings::default() };
        let (_, kept) = export_fit(&input, &path, &opt, &fit(1), &lossless, None, &|_, _| {}).unwrap();
        assert_eq!((kept.quality, kept.resize_percent), (opt.quality, 50));
        let prefix = format!("opencam_fit_{}_", std::process::id());
        assert!(!std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(&prefix)));
        // 저장하는 동안 쓰는 임시 파일은 남지 않는다
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn palette_numbers_are_moved_to_the_nearest_color() {
        let c = |r, g, b| imagequant::RGBA::new(r, g, b, 255);
        // 같은 색들이 순서만 다르고 조금 다듬어진 두 팔레트
        let from = [c(250, 0, 0), c(0, 0, 250), c(10, 240, 10)];
        let to = [c(0, 0, 255), c(0, 255, 0), c(255, 0, 0)];
        let table = palette_map(&from, &to);
        assert_eq!(&table[..3], &[2, 0, 1]);
    }

    #[test]
    fn cancel_after_encoding_leaves_single_file_intact() -> Result<()> {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = image_test_dir("cancel_after_write");
        let path = dir.join("clip.final.mp4");
        std::fs::write(&path, b"old")?;
        let cancel = AtomicBool::new(false);
        let result = write_files(
            std::slice::from_ref(&path),
            None,
            || {
                if cancel.load(Ordering::SeqCst) {
                    bail!(CANCEL_MESSAGE);
                }
                Ok(())
            },
            |_, tmp| {
                assert!(tmp.starts_with(&dir));
                assert_eq!(tmp.extension().unwrap(), "mp4");
                assert_ne!(tmp, path);
                std::fs::write(tmp, b"new")?;
                cancel.store(true, Ordering::SeqCst);
                Ok(())
            },
        );
        assert_eq!(result.unwrap_err().to_string(), CANCEL_MESSAGE);
        assert_eq!(std::fs::read(path)?, b"old");
        assert_eq!(std::fs::read_dir(&dir)?.count(), 1);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn fit_gif_and_reject_other_formats() {
        let _guard = ESTIMATE_TEST_LOCK.lock().unwrap();
        let input = frames(4, 100);
        let path = std::env::temp_dir().join(format!("opencam_fit_test_{}.gif", std::process::id()));
        let s = Settings::default();
        let (_, info) = export_fit(&input, &path, &opts(Format::Gif), &fit(1_000_000), &s, None, &|_, _| {}).unwrap();
        assert!(info.fitted && info.quality == 100 && path.exists());
        // 사용자가 낮춰 둔 값(화질 60, 20 FPS, 크기 50%)이 있어도 목표가 넉넉하면 가장 큰 값으로 저장한다
        let mut low = opts(Format::Gif);
        low.quality = 60;
        low.limit_fps = Some(20);
        low.skip_similar = Some(10);
        low.resize_percent = 50;
        let (_, info) = export_fit(&input, &path, &low, &fit(1_000_000), &s, None, &|_, _| {}).unwrap();
        assert_eq!((info.fitted, info.quality, info.limit_fps, info.resize_percent), (true, 100, None, 100));
        assert!(export_fit(&input, &path, &opts(Format::Png), &fit(100), &s, None, &|_, _| {}).is_err());
        std::fs::remove_file(path).unwrap();
    }

    /// WebP를 디코딩해 (RGBA, 시간 ms) 목록으로
    fn decode_webp(data: &[u8]) -> Vec<(Vec<u8>, u32)> {
        use image::AnimationDecoder;
        let d = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(data)).unwrap();
        d.into_frames()
            .map(|f| {
                let f = f.unwrap();
                let (n, dd) = f.delay().numer_denom_ms();
                (f.into_buffer().into_raw(), n / dd)
            })
            .collect()
    }

    #[test]
    fn webp_parts_join_into_same_animation() {
        // 무손실로 저장해 나눠 만든 결과가 원본과 픽셀·시간까지 같은지 본다. 반투명 프레임도 넣는다.
        let input: Vec<Frame> = (0..37)
            .map(|i| {
                let px: Vec<u8> = (0..16 * 12)
                    .flat_map(|p| {
                        let a = if i == 20 && p % 3 == 0 { 128 } else { 255 };
                        [(p * 7 + i * 13) as u8, (p * 3) as u8, (i * 29) as u8, a]
                    })
                    .collect();
                Frame::from_rgba(16, 12, &px, 30 + (i as u32 % 4) * 10)
            })
            .collect();
        for compat in [true, false] {
            let s = Settings { webp_lossless: true, webp_iphone_compat: compat, ..Settings::default() };
            let one = write_webp(&input, 80, &s, 1, &|_, _| {}).unwrap();
            let split = write_webp(&input, 80, &s, 4, &|_, _| {}).unwrap();
            assert!(join_webp_parts(&[one.clone(), one.clone()]).is_some(), "애니메이션끼리는 이어진다");
            let decoded = decode_webp(&split);
            assert_eq!(decoded.len(), input.len(), "아이폰 호환 {compat}");
            // 브라우저와 같은 libwebp 디코더로도 끝까지 읽힌다
            let official = webp_animation::Decoder::new(&split).unwrap().into_iter().count();
            assert_eq!(official, input.len());
            // 부분 프레임을 쓰면(아이폰 호환 끔) 나누지 않아도 무손실 인코더가 색을 1까지 바꾼다
            let tol = if compat { 0 } else { 1 };
            for (f, (px, ms)) in input.iter().zip(&decoded) {
                assert_eq!(*ms, f.delay_ms);
                assert!(px.iter().zip(f.rgba()).all(|(a, b)| a.abs_diff(b) <= tol), "아이폰 호환 {compat}");
            }
            assert_eq!(decode_webp(&one).len(), input.len());
        }
    }

    #[test]
    fn webp_join_rejects_still_image() {
        // 한 장짜리 묶음은 정지 그림(VP8/VP8L)으로 나올 수 있어 잇지 않고 한 번에 다시 만든다
        let s = Settings::default();
        let still = webp_part(&frames(1, 100)[..], 80, &s, &|| {}).unwrap();
        let anim = webp_part(&frames(3, 100), 80, &s, &|| {}).unwrap();
        if riff_chunks(&still).unwrap().iter().all(|(name, _)| name != b"ANMF") {
            assert!(join_webp_parts(&[anim.clone(), still]).is_none());
        }
        assert!(join_webp_parts(&[anim.clone(), b"RIFF".to_vec()]).is_none());
        let joined = join_webp_parts(&[anim.clone(), anim]).unwrap();
        assert_eq!(decode_webp(&joined).len(), 6);
    }

    #[derive(Default)]
    struct FailingWriter {
        bytes: Vec<u8>,
        limit: Option<usize>,
        fail_flush: bool,
        flushed: bool,
    }

    impl Write for FailingWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let n = self.limit.map_or(buf.len(), |limit| buf.len().min(limit.saturating_sub(self.bytes.len())));
            if n == 0 && !buf.is_empty() {
                return Err(std::io::Error::other("마지막 쓰기 실패"));
            }
            self.bytes.extend_from_slice(&buf[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.flushed = true;
            if self.fail_flush {
                Err(std::io::Error::other("마지막 비우기 실패"))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn gif_returns_trailer_write_error() {
        let s = Settings::default();
        let input = vec![Frame::from_rgba(1, 1, &[20, 40, 60, 255], 100)];
        let mut complete = Vec::new();
        write_gif(&input, &mut complete, 80, &[], 0, &s, &|_, _| {}).unwrap();
        assert_eq!(complete.last(), Some(&0x3b));
        // 프레임은 모두 받고 마지막 종료 표시 한 바이트만 거절한다.
        let mut writer = FailingWriter { limit: Some(complete.len() - 1), ..Default::default() };
        let error = write_gif(&input, &mut writer, 80, &[], 0, &s, &|_, _| {}).unwrap_err();
        assert_eq!(error.to_string(), "마지막 쓰기 실패");
        assert_eq!(writer.bytes, complete[..complete.len() - 1]);
        assert!(!writer.flushed);
    }

    #[test]
    fn gif_returns_buffered_flush_error() {
        let s = Settings::default();
        let input = vec![Frame::from_rgba(1, 1, &[20, 40, 60, 255], 100)];
        let mut writer = FailingWriter { fail_flush: true, ..Default::default() };
        let error = write_gif(&input, BufWriter::new(&mut writer), 80, &[], 0, &s, &|_, _| {}).unwrap_err();
        assert_eq!(error.to_string(), "마지막 비우기 실패");
        assert!(writer.flushed);
        assert_eq!(writer.bytes.last(), Some(&0x3b), "종료 표시까지 쓴 뒤 비우기에서 실패한다");
    }

    #[test]
    fn png_sequence_returns_exactly_the_planned_and_created_files() {
        let s = Settings::default();
        let dir = std::env::temp_dir().join(format!("opencam_png_paths_{}", std::process::id()));
        let mut limited = opts(Format::Png);
        limited.limit_fps = Some(20);
        limited.resize_percent = 200;
        limited.embed_progress = true;
        let mut similar = opts(Format::Png);
        similar.skip_similar = Some(0);
        for (case, input, opt, count) in [
            ("single", frames(1, 100), opts(Format::Png), 1),
            ("multiple", frames(3, 100), opts(Format::Png), 3),
            ("limited", frames(6, 20), limited, 2),
            ("similar", vec![Frame::from_rgba(1, 1, &[20, 40, 60, 255], 100); 3], similar, 1),
        ] {
            let folder = dir.join(case);
            std::fs::create_dir_all(&folder).unwrap();
            let path = folder.join("영상.part.png");
            let expected: Vec<PathBuf> = (1..=count).map(|i| folder.join(format!("영상.part_{i:04}.png"))).collect();
            assert_eq!(planned_paths(&input, &path, &opt, &s).unwrap(), expected, "{case}");
            assert!(conflicts(&input, &path, &opt, &s).unwrap().is_empty(), "{case}");
            let actual = export(&input, &path, &opt, &s, &|_, _| {}).unwrap();
            assert_eq!(actual, expected, "{case}");
            let existing = conflicts(&input, &path, &opt, &s).unwrap();
            assert_eq!(existing.len(), actual.len());
            assert!(actual.iter().all(|p| existing.contains_key(p)), "{case}");
            let mut on_disk: Vec<PathBuf> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).collect();
            on_disk.sort();
            assert_eq!(actual, on_disk, "{case}");
            assert!(!path.exists());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn protected_colors_stay_exact() {
        // 비슷한 색이 많아도 보호한 색(정확히 250,10,10)은 그대로 남아야 한다
        let s = Settings::default();
        let mut px = vec![];
        for i in 0..64u32 {
            px.extend_from_slice(&[(i * 4) as u8, (255 - i * 4) as u8, (i * 2) as u8, 255]);
        }
        px[..4].copy_from_slice(&[250, 10, 10, 255]);
        let frames = vec![Frame::from_rgba(8, 8, &px, 100), Frame::from_rgba(8, 8, &px, 100)];
        let p = std::env::temp_dir().join(format!("opencam_protect_{}.gif", std::process::id()));
        let mut o = opts(Format::Gif);
        o.protect_colors = vec![[250, 10, 10]];
        export(&frames, &p, &o, &s, &|_, _| {}).unwrap();
        let mut dec = gif::DecodeOptions::new();
        dec.set_color_output(gif::ColorOutput::RGBA);
        let mut r = dec.read_info(std::fs::File::open(&p).unwrap()).unwrap();
        let f = r.read_next_frame().unwrap().unwrap();
        assert_eq!(&f.buffer[..4], &[250, 10, 10, 255]);
        // 두 번째 프레임은 앞과 같아서 전부 투명(비워 둠)
        let f2 = r.read_next_frame().unwrap().unwrap();
        assert!(f2.buffer.chunks_exact(4).all(|p| p[3] == 0));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn limit_fps_merges_short_frames() {
        let s = Settings::default();
        let mut o = opts(Format::Gif);
        o.limit_fps = Some(20); // 50ms 이상
        let out = prepare(&frames(6, 20), &o, &s).unwrap();
        let total: u32 = out.iter().map(|f| f.delay_ms).sum();
        assert_eq!(total, 120);
        assert!(out.iter().all(|f| f.delay_ms >= 40));
        let big = [out[0].with_delay(10), out[0].with_delay(u32::MAX)];
        let total: u64 = prepare(&big, &o, &s).unwrap().iter().map(|f| u64::from(f.delay_ms)).sum();
        assert_eq!(total, u64::from(u32::MAX) + 10);
    }

    #[test]
    fn resize_and_progress_bar() {
        let mut s = Settings::default();
        s.embed_progress_line_width = 1;
        let mut o = opts(Format::Gif);
        o.resize_percent = 200;
        o.embed_progress = true;
        let out = prepare(&frames(2, 100), &o, &s).unwrap();
        assert_eq!((out[0].width, out[0].height), (8, 8));
        // 마지막 프레임은 막대가 끝까지 찬다(빨강 0x0000ff BGR → RGB 255,0,0)
        let px = out[1].rgba();
        let last_row = (7 * 8) * 4;
        assert_eq!(&px[last_row..last_row + 3], &[255, 0, 0]);
    }

    #[test]
    fn estimate_png_sequence_counts_all_files_and_cleans_up() {
        let _guard = ESTIMATE_TEST_LOCK.lock().unwrap();
        // 예전에는 크기 0으로 나오고 임시 폴더에 PNG가 프레임 수만큼 남았다
        let s = Settings::default();
        let input = frames(3, 100);
        let size = estimate_size(&input, &opts(Format::Png), &s).unwrap();
        let dir = std::env::temp_dir().join(format!("opencam_png_seq_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        export(&input, &dir.join("a.png"), &opts(Format::Png), &s, &|_, _| {}).unwrap();
        let real: u64 = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.metadata().unwrap().len()).sum();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(size, real);
        let prefix = format!("opencam_est_{}_", std::process::id());
        let left = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
            .count();
        assert_eq!(left, 0, "임시 파일이 남지 않는다");
    }

    #[test]
    fn transparent_matte_keeps_red_and_blue() {
        // 설정의 색은 BGR 정수: 0x0000ff = 빨강. 예전에는 파랑으로 합성됐다.
        let mut px = vec![0, 0, 0, 0, 10, 20, 30, 255];
        composite_over(&mut px, bgr(0x0000ff));
        assert_eq!(px, vec![255, 0, 0, 255, 10, 20, 30, 255]);
    }

    #[test]
    fn encode_gif_webp_apng() {
        let s = Settings::default();
        let dir = std::env::temp_dir().join(format!("opencam_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in [Format::Gif, Format::Webp, Format::Apng] {
            let p = dir.join(format!("t.{}", f.ext()));
            let paths = export(&frames(3, 100), &p, &opts(f), &s, &|_, _| {}).unwrap();
            assert_eq!(paths, vec![p.clone()]);
            assert!(std::fs::metadata(&p).unwrap().len() > 0, "{f:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gif_preserves_last_frame_duration() {
        let s = Settings::default();
        for (case, delays) in [("variable", vec![60, 6500, 70]), ("single", vec![230])] {
            let path = std::env::temp_dir().join(format!("opencam_gif_duration_{case}_{}.gif", std::process::id()));
            let input: Vec<Frame> = delays.iter().enumerate().map(|(i, &delay)| {
                let color = [(i * 100) as u8, 30, 80, 255];
                Frame::from_rgba(4, 4, &color.repeat(16), delay)
            }).collect();
            export(&input, &path, &opts(Format::Gif), &s, &|_, _| {}).unwrap();
            let mut decoder = gif::DecodeOptions::new().read_info(std::fs::File::open(&path).unwrap()).unwrap();
            let mut actual = Vec::new();
            while let Some(frame) = decoder.read_next_frame().unwrap() {
                actual.push(u32::from(frame.delay) * 10);
            }
            assert_eq!(actual, delays, "{case}");
            std::fs::remove_file(path).unwrap();
        }
    }

    fn decoded_gif_delays_ms(path: &Path) -> Vec<u32> {
        let mut decoder = gif::DecodeOptions::new().read_info(std::fs::File::open(path).unwrap()).unwrap();
        let mut actual = Vec::new();
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            actual.push(u32::from(frame.delay) * 10);
        }
        actual
    }

    /// 저장한 GIF의 프레임별 (left, top, width, height)
    fn decoded_gif_rects(path: &Path) -> Vec<(u16, u16, u16, u16)> {
        let mut decoder = gif::DecodeOptions::new().read_info(std::fs::File::open(path).unwrap()).unwrap();
        let mut out = Vec::new();
        while let Some(f) = decoder.read_next_frame().unwrap() {
            out.push((f.left, f.top, f.width, f.height));
        }
        out
    }

    fn assert_gif_canvas(actual: &[u8], expected: &[u8]) {
        assert_eq!(actual.len(), expected.len());
        for (k, (a, e)) in actual.chunks_exact(4).zip(expected.chunks_exact(4)).enumerate() {
            assert_eq!(a[3], if e[3] >= 128 { 255 } else { 0 }, "픽셀 {k}의 알파");
            if e[3] >= 128 {
                assert!((0..3).all(|c| a[c].abs_diff(e[c]) <= 2), "픽셀 {k}의 색: {a:?}, 기대: {e:?}");
            }
        }
    }

    #[test]
    fn gif_clears_new_transparency_and_draws_opaque_frames_again() {
        let s = Settings::default();
        let red = [255, 0, 0, 255].repeat(64);
        let mut blue = [255, 0, 0, 0].repeat(64);
        for y in 2..6 {
            for x in 2..6 {
                blue[(y * 8 + x) * 4..(y * 8 + x + 1) * 4].copy_from_slice(&[0, 0, 255, 255]);
            }
        }
        // 알파 127도 완전히 투명한 픽셀과 같이 처리한다.
        blue[3] = 127;
        let input: Vec<Frame> = [&red, &blue, &red].iter().map(|px| Frame::from_rgba(8, 8, px, 100)).collect();
        let mut bytes = Vec::new();
        write_gif(&input, &mut bytes, 80, &[], gif_keep_tolerance(80), &s, &|_, _| {}).unwrap();
        let decoded = composite_gif(&bytes);
        assert_eq!(decoded.len(), 3);
        assert_eq!(decoded[0].dispose, gif::DisposalMethod::Background);
        assert_eq!(decoded[1].dispose, gif::DisposalMethod::Keep);
        assert_eq!(decoded[2].dispose, gif::DisposalMethod::Keep);
        for (frame, expected) in decoded.iter().zip([&red, &blue, &red]) {
            assert_gif_canvas(&frame.canvas, expected);
        }
    }

    #[test]
    fn gif_draws_opaque_pixel_even_when_hidden_rgb_is_the_same() {
        for remove_similar in [false, true] {
            let mut s = Settings::default();
            s.gif_remove_similar_pixels = remove_similar;
            let transparent = [0, 0, 0, 0].repeat(64);
            let mut black = transparent.clone();
            black[(5 * 8 + 3) * 4 + 3] = 255;
            let input = vec![Frame::from_rgba(8, 8, &transparent, 100), Frame::from_rgba(8, 8, &black, 100)];
            let mut bytes = Vec::new();
            write_gif(&input, &mut bytes, 80, &[], gif_keep_tolerance(80), &s, &|_, _| {}).unwrap();
            let decoded = composite_gif(&bytes);
            assert_eq!(decoded.len(), 2);
            assert!(decoded.iter().all(|f| f.dispose == gif::DisposalMethod::Keep));
            assert_eq!(decoded[1].rect, (3, 5, 1, 1));
            assert_gif_canvas(&decoded[0].canvas, &transparent);
            assert_gif_canvas(&decoded[1].canvas, &black);
        }
    }

    #[test]
    fn gif_expands_unchanged_frame_and_redraws_cleared_opaque_pixels() {
        let s = Settings::default();
        let red = [255, 0, 0, 255].repeat(64);
        let mut holes = red.clone();
        holes[(5 * 8 + 5) * 4 + 3] = 0;
        holes[(6 * 8 + 6) * 4 + 3] = 0;
        let input: Vec<Frame> = [&red, &red, &holes, &holes].iter().map(|px| Frame::from_rgba(8, 8, px, 100)).collect();
        let mut bytes = Vec::new();
        write_gif(&input, &mut bytes, 80, &[], gif_keep_tolerance(80), &s, &|_, _| {}).unwrap();
        let decoded = composite_gif(&bytes);
        assert_eq!(decoded.len(), 4);
        assert_eq!(decoded[0].dispose, gif::DisposalMethod::Keep);
        assert_eq!(decoded[1].dispose, gif::DisposalMethod::Background);
        assert_eq!(decoded[1].rect, (5, 5, 2, 2), "빈 프레임도 지워야 할 두 픽셀까지 넓힌다");
        assert_eq!(decoded[2].rect, (5, 5, 2, 2), "사각형 안에서 지워진 나머지 두 빨강 픽셀을 다시 쓴다");
        assert_eq!(decoded[2].dispose, gif::DisposalMethod::Keep);
        assert_eq!(decoded[3].rect, (0, 0, 1, 1));
        assert_eq!(decoded[3].dispose, gif::DisposalMethod::Keep);
        for (frame, expected) in decoded.iter().zip([&red, &red, &holes, &holes]) {
            assert_gif_canvas(&frame.canvas, expected);
        }
    }

    #[test]
    fn gif_checks_transparency_across_parallel_batch_boundary() {
        let s = Settings::default();
        let batch = gif_batch(16, rayon::current_num_threads()) * 2;
        let red = [255, 0, 0, 255].repeat(16);
        let mut holes = red.clone();
        holes[(2 * 4 + 2) * 4 + 3] = 0;
        let mut input = vec![Frame::from_rgba(4, 4, &red, 100); batch];
        input.push(Frame::from_rgba(4, 4, &holes, 100));
        let mut bytes = Vec::new();
        write_gif(&input, &mut bytes, 80, &[], gif_keep_tolerance(80), &s, &|_, _| {}).unwrap();
        let decoded = composite_gif(&bytes);
        assert_eq!(decoded.len(), batch + 1);
        assert!(decoded[..batch - 1].iter().all(|f| f.dispose == gif::DisposalMethod::Keep));
        assert_eq!(decoded[batch - 1].dispose, gif::DisposalMethod::Background);
        assert_eq!(decoded[batch - 1].rect, (2, 2, 1, 1));
        for frame in &decoded[..batch] {
            assert_gif_canvas(&frame.canvas, &red);
        }
        assert_eq!(decoded[batch].dispose, gif::DisposalMethod::Keep);
        assert_eq!(decoded[batch].rect, (0, 0, 1, 1));
        assert_gif_canvas(&decoded[batch].canvas, &holes);
    }

    #[test]
    fn gif_direct_handles_many_colors_and_writes_only_changed_area() {
        let s = Settings::default();
        // 256색이 넘는 프레임 (예전에는 투명 색을 하나 더 붙여 257색이 되어 저장이 실패했다)
        let many: Vec<u8> = (0..32 * 32).flat_map(|i| [(i * 7) as u8, (i * 13) as u8, (i / 4) as u8, 255]).collect();
        let mut second = many.clone();
        for y in 10..14 {
            for x in 20..24 {
                second[(y * 32 + x) * 4] ^= 0xff;
            }
        }
        // 3번째는 모든 픽셀이 조금씩(3)만 다르다: 화질 80(기준 4)이면 바뀌지 않은 것으로 본다
        let third: Vec<u8> = second.chunks_exact(4).flat_map(|p| [p[0].saturating_add(3), p[1], p[2], 255]).collect();
        let input = vec![
            Frame::from_rgba(32, 32, &many, 100),
            Frame::from_rgba(32, 32, &second, 100),
            Frame::from_rgba(32, 32, &third, 100),
        ];
        let path = std::env::temp_dir().join(format!("opencam_gif_direct_{}.gif", std::process::id()));
        gif_direct(&input, &path, 80, &[], gif_keep_tolerance(80), &s, &|_, _| {}).unwrap();
        let rects = decoded_gif_rects(&path);
        assert_eq!(rects[0], (0, 0, 32, 32));
        assert_eq!(rects[1], (20, 10, 4, 4), "바뀐 4×4만 새로 쓴다");
        assert_eq!(rects[2], (0, 0, 1, 1), "거의 같으면 시간만 잇는 빈 프레임");
        let decoded = composite_gif(&std::fs::read(&path).unwrap());
        assert_eq!(decoded.len(), 3);
        assert!(decoded.iter().all(|f| f.dispose == gif::DisposalMethod::Keep));
        assert_eq!(decoded_gif_delays_ms(&path), vec![100, 100, 100]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn gif_parallel_writes_keep_order_delays_and_progress() -> Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let frames: Vec<_> = (0..33)
            .map(|i| {
                // 큰 변화와 작은 변화를 섞어 압축이 끝나는 순서가 달라져도 확인한다.
                let mut px = vec![0; 81 * 37 * 4];
                let n = if i % 4 == 0 { 81 * 37 } else { i * 11 + 1 };
                for p in px[..n * 4].as_chunks_mut::<4>().0 {
                    *p = [i as u8 * 7, 88, 221, 255];
                }
                Frame::from_rgba(81, 37, &px, (i as u32 + 2) * 10)
            })
            .collect();
        for threads in [1, 3, 8] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build()?;
            let calls = AtomicUsize::new(0);
            let mut bytes = Vec::new();
            let progress = |value, _: &str| {
                let n = calls.fetch_add(1, Ordering::Relaxed) + 1;
                assert_eq!(value, n as f32 / frames.len() as f32);
            };
            pool.install(|| write_gif(&frames, &mut bytes, 100, &[], 0, &Settings::default(), &progress))?;
            assert_eq!(calls.load(Ordering::Relaxed), frames.len());
            let decoded = composite_gif(&bytes);
            assert_eq!(decoded.len(), frames.len());
            for (frame, original) in decoded.iter().zip(&frames) {
                assert_eq!(u32::from(frame.delay_cs) * 10, original.delay_ms);
                assert_gif_canvas(&frame.canvas, &original.rgba());
            }
        }
        Ok(())
    }

    #[test]
    fn gif_batches_limit_pixel_buffers_even_with_many_workers() {
        assert_eq!(gif_batch(16, 3), 6);
        assert_eq!(gif_batch(1920 * 1080, 24), 24);
        assert_eq!(gif_batch(3840 * 2160, 24), 6);
        assert_eq!(gif_batch(7680 * 4320, 24), 1);
        assert_eq!(gif_batch(9999 * 9999, 24), 1);
    }

    #[test]
    fn gif_color_limit_skips_only_definitely_distinct_visible_colors() {
        use imagequant::RGBA;
        let mut px: Vec<_> = (0..GIF_COLOR_LIMIT)
            .map(|i| RGBA::new(i as u8, (i >> 8) as u8, 42, 255))
            .collect();
        assert!(!too_many_gif_colors(&px));
        assert!(group_colors(&px).is_some());
        let extra = RGBA::new(255, 255, 0, 255);
        px.push(extra);
        assert!(too_many_gif_colors(&px));
        assert!(group_colors(&px).is_none());
        px[GIF_COLOR_LIMIT].a = 0;
        assert!(!too_many_gif_colors(&px));
        assert!(group_colors(&px).is_some());
        // 빨강·초록이 같고 파랑만 다른 색까지는 원래 검사가 구분한다.
        px[GIF_COLOR_LIMIT] = RGBA::new(0, 0, 43, 255);
        assert!(!too_many_gif_colors(&px));
        assert!(group_colors(&px).is_none());
        px[GIF_COLOR_LIMIT] = px[0];
        px.resize(GIF_PREFIX, px[0]);
        px.push(extra);
        assert!(!too_many_gif_colors(&px));
        assert!(group_colors(&px).is_some());
    }

    #[test]
    fn gif_both_groupings_split_runs_in_the_same_place() {
        use imagequant::RGBA;
        let mut px = Vec::new();
        for span in [1, 2, 4, 5, 8, 64, 65, 4095, 4096, 4097, 12453] {
            px.extend((0..span).map(|i| RGBA::new(i as u8, 22, 33, 0)));
            for alpha in [1, 125, 255] {
                px.extend(std::iter::repeat_n(RGBA::new(span as u8, 40, 53, alpha), span));
            }
        }
        let (a, seq) = collect_runs::<false>(&px).unwrap();
        let (b, batch) = collect_runs::<true>(&px).unwrap();
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| x.color == y.color && x.count == y.count));
        assert_eq!(seq.len(), batch.len());
        assert!(seq.iter().zip(&batch).all(|(x, y)| x.0 == y.0));
        assert_eq!(batch.iter().map(GifRun::len).sum::<usize>(), px.len());
    }

    #[test]
    fn gif_runs_split_long_colors_and_limit_the_color_list() {
        use imagequant::RGBA;
        let limit = GifRun::TRANSPARENT as usize;
        let mut px = vec![RGBA::new(0, 0, 0, 0); GifRun::MAX_LEN + 1];
        px[1].r = 15;
        px.extend(std::iter::repeat_n(RGBA::new(0, 0, 0, 255), GifRun::MAX_LEN * 4 + 1));
        px.extend((1..limit).map(|i| RGBA::new(i as u8, (i >> 8) as u8, (i >> 16) as u8, 255)));
        let (colors, runs) = group_colors(&px).unwrap();
        assert_eq!(colors.len(), limit);
        assert_eq!(colors[0].count as usize, GifRun::MAX_LEN * 4 + 1);
        assert_eq!(runs[0].id(), GifRun::TRANSPARENT);
        assert_eq!(runs[0].len(), GifRun::MAX_LEN);
        assert_eq!(runs[1].len(), 1);
        assert_eq!(runs[2].id(), 0);
        assert_eq!(runs.last().unwrap().id() as usize, limit - 1);
        assert_eq!(runs.iter().map(GifRun::len).sum::<usize>(), px.len());
        px.push(RGBA::new(0, 0, (limit >> 16) as u8, 255));
        assert!(group_colors(&px).is_none());
    }

    #[test]
    fn grouped_and_direct_gif_colors_match_per_pixel_averages() {
        use imagequant::RGBA;
        // 반복 색, 대부분 다른 색, 16비트 번호에 투명 구간까지 넣기 어려운 경우.
        for (width, repeated, grouped) in [(6000, 3, true), (16_384, 1, false), (65_536, 2, true)] {
            let mut px = vec![RGBA::new(44, 55, 66, 0)];
            for i in 0..width {
                px.extend(std::iter::repeat_n(RGBA::new(i as u8, (i >> 8) as u8, (i * 13) as u8, 255), repeated));
            }
            assert_eq!(group_colors(&px).is_some(), grouped);
            let mut palette: Vec<_> = (0..37)
                .map(|i| RGBA::new((i * 33) as u8, (i * 29) as u8, i as u8, if i == 0 { 0 } else { 255 }))
                .collect();
            let mut indices = vec![1; px.len()];
            let fixed = [[33, 29, 1]];
            let mut expected = palette.clone();
            let mut ids = indices.clone();
            for pass in 0..=3 {
                let lookup = crate::simd::Palette::new(
                    expected.iter().enumerate().skip(1).map(|(i, c)| [c.r, c.g, c.b, i as u8]),
                );
                let mut sums = [[0u64; 4]; 37];
                for (c, id) in px.iter().zip(&mut ids) {
                    *id = if c.a == 0 { 0 } else { lookup.nearest(c.r, c.g, c.b) };
                    for (v, add) in sums[*id as usize].iter_mut().zip([c.r, c.g, c.b, 1]) {
                        *v += u64::from(add);
                    }
                }
                if pass < 3 {
                    for (c, [r, g, b, n]) in expected.iter_mut().zip(sums) {
                        if n != 0 && c.a != 0 && !fixed.contains(&[c.r, c.g, c.b]) {
                            let avg = |x: u64| ((x + n / 2) / n) as u8;
                            *c = RGBA::new(avg(r), avg(g), avg(b), 255);
                        }
                    }
                }
            }
            refine_nearest(&px, &mut palette, &mut indices, &fixed, 3);
            assert_eq!(palette, expected);
            assert_eq!(indices, ids);
        }
    }

    #[test]
    fn refine_nearest_picks_closest_color_and_keeps_fixed_and_transparent() {
        let c = |r, g, b, a| imagequant::RGBA::new(r, g, b, a);
        // 투명 픽셀 하나, 검정 근처 둘, 흰색 근처 하나, 보호할 빨강에 가까운 하나
        let px = [c(0, 0, 0, 0), c(10, 10, 10, 255), c(20, 20, 20, 255), c(250, 250, 250, 255), c(240, 10, 10, 255)];
        let mut palette = vec![c(0, 0, 0, 0), c(100, 100, 100, 255), c(200, 200, 200, 255), c(255, 0, 0, 255)];
        // 일부러 틀린 번호에서 시작한다 (libimagequant가 다른 색 공간에서 고른 결과처럼)
        let mut indices = vec![1, 2, 1, 1, 2];
        refine_nearest(&px, &mut palette, &mut indices, &[[255, 0, 0]], 3);
        assert_eq!(indices, vec![0, 1, 1, 2, 3]);
        assert_eq!(palette[1], c(15, 15, 15, 255), "쓰는 픽셀들의 평균으로 옮겨진다");
        assert_eq!(palette[2], c(250, 250, 250, 255));
        assert_eq!(palette[3], c(255, 0, 0, 255), "보호할 색은 그대로");
        assert_eq!(palette[0].a, 0, "투명 색은 그대로");

        // 초록 순 탐색이 모든 색을 보는 방법과 같은 답을 내는지 무작위로 확인
        let pal: Vec<(i32, i32, i32)> = (0..64u32).map(|i| ((i * 37 % 256) as i32, (i * 91 % 256) as i32, (i * 53 % 256) as i32)).collect();
        let search = crate::simd::Palette::new(
            pal.iter().enumerate().map(|(j, &(r, g, b))| [r as u8, g as u8, b as u8, j as u8]),
        );
        let dist = |j: u8, r: i32, g: i32, b: i32| {
            let (pr, pg, pb) = pal[j as usize];
            (pr - r).pow(2) + (pg - g).pow(2) + (pb - b).pow(2)
        };
        for k in 0..2000i32 {
            let (r, g, b) = (k * 17 % 256, k * 29 % 256, k * 43 % 256);
            let brute = (0..64u8).min_by_key(|&j| dist(j, r, g, b)).unwrap();
            assert_eq!(dist(search.nearest(r as u8, g as u8, b as u8), r, g, b), dist(brute, r, g, b));
        }
    }

    #[test]
    fn gif_delays_keep_total_time_and_minimum() {
        let ms = |delays: &[u32]| -> Vec<u32> {
            let input: Vec<Frame> = delays.iter().map(|&d| Frame::from_rgba(1, 1, &[0, 0, 0, 255], d)).collect();
            gif_delays_cs(&input).iter().map(|d| d * 10).collect()
        };
        // 30 FPS: 버리면 30ms씩이 되어 10% 빨라진다
        assert_eq!(ms(&[33, 34, 33, 33, 34, 33]), vec![30, 40, 30, 30, 40, 30]);
        // 60 FPS: GIF는 20ms보다 짧게 못 쓴다
        assert_eq!(ms(&[16, 17, 17]), vec![20, 20, 20]);
        // 짧은 마지막 프레임도 20ms
        assert_eq!(ms(&[60, 6500, 15]), vec![60, 6500, 20]);
    }

    #[test]
    fn gif_fit_50fps_resamples_60fps_to_20ms_steps() {
        let s = Settings::default();
        let mut o = opts(Format::Gif);
        o.gif_fit_50fps = true;
        // 60 FPS 1초 (16·17·17ms 반복 = 50ms마다 3장)
        let delays: Vec<u32> = (0..60).map(|i| [16, 17, 17][i % 3]).collect();
        let input: Vec<Frame> = delays.iter().map(|&d| Frame::from_rgba(1, 1, &[0, 0, 0, 255], d)).collect();
        let out = prepare(&input, &o, &s).unwrap();
        assert_eq!(out.len(), 50);
        assert!(out.iter().all(|f| f.delay_ms == 20));
        assert_eq!(out.last().unwrap().id, input.last().unwrap().id, "끝 화면 유지");
        // GIF가 아니면 그대로
        let mut webp = opts(Format::Webp);
        webp.gif_fit_50fps = true;
        assert_eq!(prepare(&input, &webp, &s).unwrap().len(), 60);
    }

    #[test]
    fn grid_resample_keeps_long_frames_and_last_frame() {
        let ms = |delays: &[u32]| -> Vec<u32> {
            let input: Vec<Frame> = delays.iter().map(|&d| Frame::from_rgba(1, 1, &[0, 0, 0, 255], d)).collect();
            resample_on_grid(&input, 20).iter().map(|f| f.delay_ms).collect()
        };
        assert_eq!(ms(&[100, 6500, 40]), vec![100, 6500, 40]);
        // 마지막 프레임(5ms)이 격자 사이에 끼어도 버리지 않는다
        assert_eq!(ms(&[30, 5]), vec![40, 20]);
        // 격자에 올림하면 u32의 최대 시간을 5ms 넘는다.
        assert_eq!(ms(&[u32::MAX, 40]), vec![4_294_967_280, 20, 35]);
    }

    #[test]
    fn gif_files_use_rounded_delays_with_and_without_protected_colors() {
        let s = Settings::default();
        let delays = [33, 34, 33, 16, 17, 250];
        let input: Vec<Frame> = delays.iter().enumerate().map(|(i, &delay)| {
            Frame::from_rgba(4, 4, &[(i * 40) as u8, 30, 80, 255].repeat(16), delay)
        }).collect();
        // 16·17ms를 20ms로 늘려 생긴 7ms를 마지막 프레임에서 되찾는다 (전체 383ms → 380ms)
        let expected = vec![30, 40, 30, 20, 20, 240];
        for (case, protect) in [("plain", vec![]), ("protected", vec![[255, 0, 0]])] {
            let path = std::env::temp_dir().join(format!("opencam_gif_round_{case}_{}.gif", std::process::id()));
            let mut o = opts(Format::Gif);
            o.protect_colors = protect;
            export(&input, &path, &o, &s, &|_, _| {}).unwrap();
            assert_eq!(decoded_gif_delays_ms(&path), expected, "{case}");
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn cpu_mp4_holds_keep_the_last_frame_and_fractional_rate() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("opencam-holds-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let s = Settings::default();
        let short = dir.join("short.mp4");
        let full = dir.join("full.mp4");
        for step in [16, 33] {
            let frames: Vec<_> = [step, 751, step, 901]
                .into_iter()
                .enumerate()
                .map(|(i, ms)| Frame::from_rgba(65, 33, &[i as u8 * 60, 42, 115, 255].repeat(65 * 33), ms))
                .collect();
            let rate = video_rate(frames.iter().map(|f| f.delay_ms));
            assert_eq!(video_holds(&frames, rate).len(), 2);
            let mut expanded = Vec::new();
            let mut ms = 0;
            for f in &frames {
                ms += u64::from(f.delay_ms);
                let n = output_frames_until(ms, rate.0, rate.1, expanded.len() as u64);
                // 60fps의 한 칸은 16⅔ms이므로 16ms와 17ms를 섞어 원래 시각을 지킨다.
                let at = |k: u64| (k * 1000 * rate.1 + rate.0 / 2) / rate.0;
                for k in expanded.len() as u64..n {
                    expanded.push(f.with_delay((at(k + 1) - at(k)) as u32));
                }
            }
            assert!(video_holds(&expanded, rate).is_empty());
            for (list, path) in [(&frames, &short), (&expanded, &full)] {
                encode_video(list, path, Format::Mp4, 90, &s, &|_, _| {}, H264::Cpu, rate)?;
            }
            assert!(std::fs::read(&short)? == std::fs::read(&full)?);
        }
        std::fs::remove_file(short)?;
        std::fs::remove_file(full)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn encode_video_with_embedded_codecs() {
        let s = Settings::default();
        let dir = std::env::temp_dir().join(format!("opencam_vtest_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 홀수 크기(5x3)도 짝수로 맞춰 저장돼야 한다
        let frames: Vec<Frame> = (0..4).map(|i| Frame::from_rgba(5, 3, &vec![(i * 60) as u8; 60], 50)).collect();
        for f in [Format::Mp4, Format::Webm] {
            let p = dir.join(format!("t.{}", f.ext()));
            export(&frames, &p, &opts(f), &s, &|_, _| {}).unwrap();
            assert!(std::fs::metadata(&p).unwrap().len() > 0, "{f:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stderr_tail_keeps_last_lines() {
        let text: String = (0..1000).map(|i| format!("line {i}\n")).collect();
        let tail = spawn_stderr_tail(std::io::Cursor::new(text.into_bytes()), 100).unwrap().join().unwrap();
        assert!(tail.len() <= 100, "{tail}");
        assert!(tail.ends_with("line 999"), "{tail}");
        // 잘린 첫 줄은 버린다
        assert!(tail.starts_with("line "), "{tail}");
        // 짧으면 그대로
        let short = spawn_stderr_tail(std::io::Cursor::new(b" oops \n".to_vec()), 100).unwrap().join().unwrap();
        assert_eq!(short, "oops");
    }

    #[test]
    fn indexed_apng_keeps_duplicate_images_and_their_delays() -> Result<()> {
        let first = Frame::from_rgba(2, 1, &[254, 0, 0, 255, 0, 0, 0, 0], 32);
        let last = Frame::from_rgba(2, 1, &[0, 0, 255, 255, 0, 0, 0, 0], 50);
        // 작은 그림의 묶음 경계(128장)를 넘어설 때도 앞뒤 복제본을 같은 순서로 쓴다.
        let mut frames = vec![first.clone(), first.duplicate().with_delay(75)];
        for _ in 0..65 {
            frames.extend([last.duplicate(), first.duplicate()]);
        }
        frames.extend([last.clone(), last.duplicate().with_delay(100)]);
        let p = std::env::temp_dir().join(format!("opencam-indexed-{}.png", std::process::id()));
        let s = Settings { apng_256_colors: true, ..Default::default() };
        apng(&frames, &p, &s, &|_, _| {})?;
        let mut dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&p)?));
        dec.set_transformations(png::Transformations::EXPAND);
        let mut reader = dec.read_info()?;
        for frame in frames {
            let mut buf = [0; 8];
            reader.next_frame(&mut buf)?;
            assert_eq!(&buf[..4], &frame.rgba()[..4]);
            assert_eq!(buf[7], 0);
            let ctrl = reader.info().frame_control.unwrap();
            assert_eq!((ctrl.delay_num, ctrl.delay_den), apng_delay(frame.delay_ms));
        }
        drop(reader);
        std::fs::remove_file(p)?;
        Ok(())
    }

    #[test]
    fn apng_256_colors_round_trip() {
        let mut s = Settings::default();
        s.apng_256_colors = true;
        let p = std::env::temp_dir().join(format!("opencam_apng256_{}.png", std::process::id()));
        export(&frames(3, 100), &p, &opts(Format::Apng), &s, &|_, _| {}).unwrap();
        let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&p).unwrap()));
        let r = dec.read_info().unwrap();
        assert_eq!(r.info().color_type, png::ColorType::Indexed);
        assert_eq!(r.info().animation_control.unwrap().num_frames, 3);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn apng_delay_fits_long_frames() {
        // 65.535초까지는 예전과 같은 ms/1000
        assert_eq!(apng_delay(0), (0, 1000));
        assert_eq!(apng_delay(10), (10, 1000));
        assert_eq!(apng_delay(65_535), (65_535, 1000));
        // 더 길면 정확히 담을 수 있는 분수 (예전에는 모두 65.535초로 잘렸다)
        assert_eq!(apng_delay(65_536), (8192, 125));
        assert_eq!(apng_delay(70_004), (17_501, 250));
        assert_eq!(apng_delay(120_000), (120, 1));
        assert_eq!(apng_delay(600_000), (600, 1));
        assert_eq!(apng_delay(600_010), (60_001, 100));
        // 정확히 담을 수 없으면 가장 가까운 값 (70.001초 → 약 70.00093초)
        assert_eq!(apng_delay(70_001), (65_521, 936));
        // 65535초가 넘으면 가장 긴 값
        assert_eq!(apng_delay(65_535_000), (65_535, 1));
        assert_eq!(apng_delay(u32::MAX), (65_535, 1));
        // 화면에서 고를 수 있는 600초까지, 10ms 단위 값은 모두 정확하다
        for ms in (10..=600_000u32).step_by(10) {
            let (num, den) = apng_delay(ms);
            assert_eq!(u64::from(num) * 1000, u64::from(ms) * u64::from(den), "{ms}ms");
        }
    }

    /// 저장한 APNG의 프레임마다 (분자, 분모) 시간을 fcTL 조각에서 바로 읽는다
    fn apng_frame_delays(path: &Path) -> Vec<(u16, u16)> {
        let bytes = std::fs::read(path).unwrap();
        let mut out = vec![];
        let mut i = 8; // PNG 서명 다음부터 조각(길이 4, 이름 4, 내용, CRC 4)이 이어진다
        while i + 8 <= bytes.len() {
            let len = u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
            if &bytes[i + 4..i + 8] == b"fcTL" {
                // 내용: 번호·가로·세로·x·y(각 4바이트) 다음에 분자·분모(각 2바이트)
                let d = &bytes[i + 8..i + 8 + len];
                out.push((u16::from_be_bytes([d[20], d[21]]), u16::from_be_bytes([d[22], d[23]])));
            }
            i += 12 + len;
        }
        out
    }

    #[test]
    fn apng_file_keeps_long_frame_delays() {
        let s = Settings::default();
        let delays = [10, 65_535, 120_000, 600_000, 70_001];
        let input: Vec<Frame> =
            delays.iter().enumerate().map(|(i, &d)| Frame::from_rgba(1, 1, &[(i * 50) as u8, 0, 0, 255], d)).collect();
        let p = std::env::temp_dir().join(format!("opencam_apng_long_{}.png", std::process::id()));
        export(&input, &p, &opts(Format::Apng), &s, &|_, _| {}).unwrap();
        assert_eq!(apng_frame_delays(&p), vec![(10, 1000), (65_535, 1000), (120, 1), (600, 1), (65_521, 936)]);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn prepare_long_total_time_does_not_overflow() {
        // 600초 프레임 7200장 = 43억 2천만 ms (u32를 넘는다). 예전에는 디버그에서 멈췄다
        let mut s = Settings::default();
        s.embed_progress_min_sec = 1;
        let base = Frame::from_rgba(1, 1, &[0, 0, 0, 255], 600_000);
        let input: Vec<Frame> = (0..7200).map(|_| base.duplicate()).collect();
        // 진행 막대: 첫 장은 거의 비어 있고(배경색) 마지막 장은 꽉 찬다(막대 색)
        let mut o = opts(Format::Gif);
        o.embed_progress = true;
        let out = prepare(&input, &o, &s).unwrap();
        assert_eq!(out.len(), 7200);
        assert_eq!(&out[0].rgba()[..3], &bgr(s.embed_progress_bg_color));
        assert_eq!(&out[7199].rgba()[..3], &bgr(s.embed_progress_color));
        // 비슷한 이미지 건너뛰기: 한 프레임 시간(u32)에 다 담을 수 없으면 두 장으로 나눠 전체 시간을 지킨다
        let mut o = opts(Format::Gif);
        o.skip_similar = Some(0);
        let out = prepare(&input, &o, &s).unwrap();
        let delays: Vec<u32> = out.iter().map(|f| f.delay_ms).collect();
        assert_eq!(delays, vec![7158 * 600_000, 42 * 600_000]);
        assert_eq!(delays.iter().map(|&d| u64::from(d)).sum::<u64>(), 7200 * 600_000);
    }

    #[test]
    fn webp_rejects_total_time_beyond_i32() {
        // 15억 ms 두 장 = 30억 ms. WebP 인코더는 시각을 i32로 받아서 담을 수 없다 (예전에는 더하다 넘쳤다)
        let s = Settings::default();
        let input: Vec<Frame> = (0..2).map(|i| Frame::from_rgba(1, 1, &[i * 200, 0, 0, 255], 1_500_000_000)).collect();
        let p = std::env::temp_dir().join(format!("opencam_webp_long_{}.webp", std::process::id()));
        let err = export(&input, &p, &opts(Format::Webp), &s, &|_, _| {}).unwrap_err();
        assert!(err.to_string().contains("24.8일"), "{err}");
        assert!(!p.exists());
    }

    #[test]
    fn avif_and_direct_mp4_with_embedded_codecs() {
        let s = Settings::default();
        let dir = std::env::temp_dir().join(format!("opencam_avif_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fr: Vec<Frame> =
            (0..4).map(|i| Frame::from_rgba(16, 8, &[(i * 60) as u8, 9, 9, 255].repeat(128), 100)).collect();
        let p = dir.join("t.avif");
        export(&fr, &p, &opts(Format::Avif), &s, &|_, _| {}).unwrap();
        assert!(std::fs::metadata(&p).unwrap().len() > 0);
        // 저장한 AVIF를 다시 열 수 있다 (대표 그림 한 장이 아니라 움직이는 영상 4장)
        let path = p.to_string_lossy();
        let info = crate::import::probe_video(&path).unwrap();
        assert_eq!((info.width, info.height, info.fps.round() as u32), (16, 8, 10));
        let back = crate::import::load_video(&path, 0, info.duration_ms, 10.0, 16, 8, usize::MAX, &|_, _| {}).unwrap();
        assert_eq!(back.frames.len(), 4);
        // 바로 저장: 3장을 넣으면(앞 장은 2번) 4프레임짜리 MP4
        let mut m = Mp4Stream::start(&dir.join("d.mp4"), 16, 8, 10, 90, true).unwrap();
        m.push(std::sync::Arc::new(fr[0].rgba()), 2).unwrap();
        m.push(std::sync::Arc::new(fr[1].rgba()), 1).unwrap();
        m.push(std::sync::Arc::new(fr[2].rgba()), 1).unwrap();
        let out = m.finish().unwrap();
        assert!(std::fs::metadata(&out.path).unwrap().len() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_name_rule() {
        assert!(file_name_from_rule("a_%Y").starts_with("a_20"));
        assert_eq!(file_name_from_rule("x:y"), "x_y");
    }

    fn image_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("opencam_{name}_{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[cfg(windows)]
    #[test]
    fn unreadable_moved_id_keeps_backup_and_restores_earlier_files() -> Result<()> {
        use std::fs;
        // 하나뿐인 파일과 마지막 파일도 교체한 뒤 확인에 실패할 수 있다.
        for (failed, total) in [(2, 3), (1, 1), (3, 3)] {
            let dir = image_test_dir(&format!("unverified_move_{failed}_{total}"));
            let paths: Vec<_> = (1..=total).map(|n| dir.join(format!("{n}.png"))).collect();
            for path in &paths {
                fs::write(path, b"old")?;
            }
            let confirmed = existing_files(&paths, || Ok(()))?;
            let count = std::cell::Cell::new(0);
            let error = publish_with_check(
                &paths,
                Some(&confirmed),
                || Ok(()),
                |_, path| Ok(fs::write(path, b"new")?),
                |before, file| {
                    count.set(count.get() + 1);
                    if count.get() == failed {
                        bail!("파일 번호 읽기 실패");
                    }
                    before.after_move(file)
                },
            )
            .unwrap_err();
            assert!(error.is::<UnverifiedMove>());
            for (i, path) in paths.iter().enumerate() {
                // 확인하지 못한 파일은 건드리지 않고 나머지는 원본을 지킨다.
                let expected: &[u8] = if i + 1 == failed { b"new" } else { b"old" };
                assert_eq!(fs::read(path)?, expected, "{failed}/{total}: {}", path.display());
            }
            let backup = fs::read_dir(&dir)?
                .flatten()
                .map(|e| e.path())
                .find(|p| p.is_dir())
                .with_context(|| format!("{failed}/{total}: 복구용 원본이 없습니다"))?;
            assert!(format!("{error:#}").contains(backup.to_str().unwrap()));
            assert_eq!(fs::read(backup.join(format!("{failed}.png")))?, b"old");
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    #[test]
    fn confirmed_overwrite_leaves_no_backup_after_success() -> Result<()> {
        use std::fs;
        for total in [1, 3] {
            let dir = image_test_dir(&format!("verified_move_{total}"));
            let paths: Vec<_> = (1..=total).map(|n| dir.join(format!("{n}.png"))).collect();
            for path in &paths {
                fs::write(path, b"old")?;
            }
            let confirmed = existing_files(&paths, || Ok(()))?;
            write_files(&paths, Some(&confirmed), || Ok(()), |_, path| Ok(fs::write(path, b"new")?))?;
            for path in &paths {
                assert_eq!(fs::read(path)?, b"new");
            }
            assert_eq!(fs::read_dir(&dir)?.count(), total, "임시 폴더나 백업이 남았습니다");
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn after_move_uses_the_open_file_even_when_the_path_was_replaced() -> Result<()> {
        use std::fs;
        let dir = image_test_dir("moved_id");
        let temp = dir.join("임시.png");
        let saved = dir.join("저장.png");
        let moved = dir.join("원본.png");
        fs::write(&temp, b"one")?;
        let file = open_for_state(&temp)?;
        let mut before = opened_state(&file)?;
        // 파일 번호가 이동 전과 다른 경우를 흉내 낸다.
        before.id.2 ^= 1;
        fs::rename(temp, &saved)?;
        fs::rename(&saved, &moved)?;
        fs::write(&saved, b"two")?;
        let original = media_version_at(&moved)?;
        fs::write(&moved, b"changed after moving")?;
        let recorded = before.after_move(&file)?.version();
        drop(file);
        assert_eq!(recorded, original);
        assert_ne!(recorded, media_version_at(&saved)?);
        assert_ne!(recorded, media_version_at(&moved)?);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn single_export_keeps_other_files_even_when_the_old_temp_name_is_taken() -> Result<()> {
        let dir = image_test_dir("save_name");
        let path = dir.join("수정본.gif");
        let old = dir.join(format!("수정본.saving-{}.gif", std::process::id()));
        std::fs::write(&old, b"old")?;
        std::fs::write(&path, b"replace me")?;
        export(&frames(2, 100), &path, &opts(Format::Gif), &Settings::default(), &|_, _| {})?;
        assert_eq!(decoded_gif_delays_ms(&path), [100, 100]);
        assert_eq!(std::fs::read(old)?, b"old");
        assert_eq!(std::fs::read_dir(&dir)?.count(), 2);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn single_export_never_truncates_a_file_that_cannot_be_replaced() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let _guard = ESTIMATE_TEST_LOCK.lock().unwrap();
        let dir = image_test_dir("save_locked");
        let path = dir.join("잠긴 파일.gif");
        std::fs::write(&path, b"original")?;
        // 읽고 쓰기는 허용하지만 이름 변경과 삭제를 금지한다.
        let lock = std::fs::OpenOptions::new().read(true).share_mode(3).open(&path)?;
        let input = frames(2, 100);
        let (opt, s) = (opts(Format::Gif), Settings::default());
        assert!(export(&input, &path, &opt, &s, &|_, _| {}).is_err());
        assert_eq!(std::fs::read(&path)?, b"original");
        assert!(export_fit(&input, &path, &opt, &fit(1000), &s, None, &|_, _| {}).is_err());
        assert_eq!(std::fs::read(&path)?, b"original");
        assert_eq!(std::fs::read_dir(&dir)?.count(), 1);
        drop(lock);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn gif_keeps_a_long_still_on_the_right_frame_and_clears_it_afterwards() -> Result<()> {
        // 화면 변화가 없으면 한 장의 지연시간이 GIF 한 장의 한도(655.35초)를 넘을 수 있다.
        let red = Frame::from_rgba(2, 1, &[255, 0, 0, 255].repeat(2), 655_360);
        let blue = Frame::from_rgba(2, 1, &[0, 0, 0, 0, 0, 0, 255, 255], 100);
        let mut bytes = Vec::new();
        write_gif(&[red.clone(), blue.clone()], &mut bytes, 100, &[], 0, &Settings::default(), &|_, _| {})?;
        let out = composite_gif(&bytes);
        let (last, first) = out.split_last().unwrap();
        assert_eq!(last.delay_cs, 10);
        assert_eq!(last.canvas, blue.rgba());
        assert_eq!(first.iter().map(|f| u32::from(f.delay_cs)).sum::<u32>(), 65_536);
        assert!(first.iter().all(|f| f.canvas == red.rgba() && f.delay_cs >= 2));
        Ok(())
    }

    #[test]
    fn export_checks_scaled_dimensions_before_allocating_or_writing() {
        let mut opt = opts(Format::Png);
        opt.resize_percent = 400;
        assert_eq!(scaled_size(30_000_000, 1, 400), (120_000_000, 4));
        assert_eq!(scaled_size(1, 1, 1), (1, 1));
        assert!(check_export_size(3840, 2160, &opt).is_ok());
        assert!(check_export_size(8192, 8192, &opt).is_err());
        opt.format = Format::Gif;
        assert!(check_export_size(16_383, 1, &opt).is_ok());
        assert!(check_export_size(16_384, 1, &opt).is_err());
        opt.format = Format::Webp;
        assert!(check_export_size(4095, 1, &opt).is_ok());
        let input = [Frame::from_rgba(4096, 1, &vec![0; 4096 * 4], 100)];
        let dir = image_test_dir("scaled_size");
        assert!(Mp4Stream::start(&dir.join("large.mp4"), 32_768, 32_768, 10, 90, true).is_err());
        assert!(dir.read_dir().unwrap().next().is_none());
        let path = dir.join("기존.webp");
        std::fs::write(&path, b"original").unwrap();
        let err = export(&input, &path, &opt, &Settings::default(), &|_, _| panic!("크기 확인이 먼저")).unwrap_err();
        assert!(err.to_string().contains("16383"));
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn gif_rejects_dimensions_that_would_wrap() {
        let input = [Frame::from_rgba(65_536, 1, &[0; 4 * 65_536], 100)];
        let mut bytes = Vec::new();
        let err = write_gif(&input, &mut bytes, 100, &[], 0, &Settings::default(), &|_, _| {}).unwrap_err();
        assert!(err.to_string().contains("65535"));
        assert!(bytes.is_empty());
    }

    #[test]
    fn webp_and_apng_keep_a_still_longer_than_one_frame_can_hold() -> Result<()> {
        for ms in [65_535_001, 72_000_123, u32::MAX] {
            let total: u64 = apng_delays(ms).map(|(n, d)| u64::from(n) * 1000 / u64::from(d)).sum();
            assert_eq!(total, u64::from(ms));
        }
        let input = [
            Frame::from_rgba(2, 2, &[255, 0, 0, 255].repeat(4), 72_000_000),
            Frame::from_rgba(2, 2, &[0, 0, 255, 255].repeat(4), 100),
        ];
        let dir = image_test_dir("long_hold");
        let path = dir.join("동작.png");
        let s = Settings { webp_lossless: true, ..Default::default() };
        export(&input, &path, &opts(Format::Apng), &s, &|_, _| {})?;
        let delays = apng_frame_delays(&path);
        assert_eq!(delays.last(), Some(&(100, 1000)));
        assert_eq!(delays.iter().map(|&(n, d)| u32::from(n) * 1000 / u32::from(d)).sum::<u32>(), 72_000_100);
        let data = write_webp(&input, 100, &s, 1, &|_, _| {})?;
        let frames = decode_webp(&data);
        let (last, first) = frames.split_last().unwrap();
        assert_eq!(*last, (input[1].rgba(), 100));
        assert!(first.iter().all(|(px, _)| px == &input[0].rgba()));
        assert_eq!(first.iter().map(|(_, ms)| ms).sum::<u32>(), 72_000_000);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn only_confirmed_names_can_be_replaced_including_fit_and_numbered_files() -> Result<()> {
        let dir = image_test_dir("confirmed_only");
        let input = frames(2, 100);
        let s = Settings::default();
        let path = dir.join("영상.gif");
        let gif = opts(Format::Gif);
        let none = Overwrites::new();
        std::fs::write(&path, b"other")?;
        assert!(export_checked(&input, &path, &gif, &s, Some(&none), &|_, _| {}).is_err());
        assert!(export_fit(&input, &path, &gif, &fit(1_000_000), &s, Some(&none), &|_, _| {}).is_err());
        assert_eq!(std::fs::read(&path)?, b"other");
        let paths = png_sequence_paths(&path, 2);
        std::fs::write(&paths[0], b"first")?;
        std::fs::write(&paths[1], b"second")?;
        let mut allowed = existing_files(&paths[..1], || Ok(()))?;
        let save = |confirmed: &Overwrites| {
            export_checked(&input, &path, &opts(Format::Png), &s, Some(confirmed), &|_, _| {})
        };
        assert!(save(&allowed).is_err());
        assert_eq!(std::fs::read(&paths[0])?, b"first");
        assert_eq!(std::fs::read(&paths[1])?, b"second");
        allowed.extend(existing_files(&paths[1..], || Ok(()))?);
        std::fs::write(&paths[1], b"changed")?;
        assert!(save(&allowed).is_err());
        assert_eq!(std::fs::read(&paths[0])?, b"first");
        assert_eq!(std::fs::read(&paths[1])?, b"changed");
        let allowed = existing_files(&paths, || Ok(()))?;
        let saved = save(&allowed)?;
        assert_eq!(saved.paths, paths);
        #[cfg(windows)]
        for path in &paths {
            assert_eq!(saved.versions[path], media_version_at(path)?);
        }
        assert_eq!(std::fs::read_dir(&dir)?.count(), 3);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn a_change_while_waiting_for_overwrite_confirmation_is_preserved() -> Result<()> {
        let _guard = ESTIMATE_TEST_LOCK.lock().unwrap();
        let dir = image_test_dir("waiting_for_confirmation");
        let path = dir.join("작업.gif");
        let input = frames(2, 100);
        let gif = opts(Format::Gif);
        let s = Settings::default();
        std::fs::write(&path, b"before")?;
        let confirmed = conflicts(&input, &path, &gif, &s)?;
        let confirmed: Overwrites = serde_json::from_str(&serde_json::to_string(&confirmed)?)?;
        std::fs::write(&path, b"updated before clicking OK")?;
        assert!(export_checked(&input, &path, &gif, &s, Some(&confirmed), &|_, _| {}).is_err());
        assert!(export_fit(&input, &path, &gif, &fit(1_000_000), &s, Some(&confirmed), &|_, _| {}).is_err());
        assert_eq!(std::fs::read(&path)?, b"updated before clicking OK");
        let confirmed = conflicts(&input, &path, &gif, &s)?;
        let saved = export_checked(&input, &path, &gif, &s, Some(&confirmed), &|_, _| {})?;
        assert_eq!(saved.versions[&path], media_version_at(&path)?);
        let (fitted, _) = export_fit(&input, &path, &gif, &fit(1_000_000), &s, Some(&saved.versions), &|_, _| {})?;
        assert_eq!(fitted.versions[&path], media_version_at(&path)?);
        #[cfg(windows)]
        assert_ne!(saved.versions[&path], fitted.versions[&path]);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn matching_size_and_timestamps_do_not_authorize_a_replacement() -> Result<()> {
        use std::fs::{self, File, FileTimes};
        use std::os::windows::fs::FileTimesExt;
        let dir = image_test_dir("same_metadata");
        let path = dir.join("그림.png");
        fs::write(&path, b"old")?;
        let before = fs::metadata(&path)?;
        let confirmed = existing_files(std::slice::from_ref(&path), || Ok(()))?;
        fs::rename(&path, dir.join("원본.png"))?;
        fs::write(&path, b"new")?;
        let times = FileTimes::new().set_created(before.created()?).set_modified(before.modified()?);
        File::options().write(true).open(&path)?.set_times(times)?;
        let result = write_files(
            std::slice::from_ref(&path),
            Some(&confirmed),
            || Ok(()),
            |_, temp| Ok(fs::write(temp, b"exported")?),
        );
        assert_eq!(fs::read(&path)?, b"new");
        assert!(result.is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn changed_file_during_encoding_is_preserved() -> Result<()> {
        // 이 검사도 export_fit에서 예상 크기를 잰다. 다른 검사가 임시 폴더를 세는 동안 겹치지 않게 한다.
        let _guard = ESTIMATE_TEST_LOCK.lock().unwrap();
        let dir = image_test_dir("changed_file");
        let path = dir.join("사진.webp");
        std::fs::write(&path, b"old")?;
        let result = write_files(
            std::slice::from_ref(&path),
            Some(&existing_files(std::slice::from_ref(&path), || Ok(()))?),
            || Ok(()),
            |_, temp| {
                std::fs::write(temp, b"new")?;
                std::fs::write(&path, b"updated elsewhere")?;
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read(&path)?, b"updated elsewhere");
        let result = export_fit(
            &frames(2, 100),
            &path,
            &opts(Format::Webp),
            &fit(1_000_000),
            &Settings::default(),
            Some(&existing_files(std::slice::from_ref(&path), || Ok(()))?),
            &|_, _| std::fs::write(&path, b"also changed during fitting").unwrap(),
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read(path)?, b"also changed during fitting");
        assert_eq!(std::fs::read_dir(&dir)?.count(), 1);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn long_folder_name_does_not_stop_a_new_file_from_being_saved() -> Result<()> {
        let dir = image_test_dir("long_save");
        let path = dir.join("a".repeat(120)).join("b".repeat(120)).join("영상.gif");
        export(&frames(2, 100), &path, &opts(Format::Gif), &Settings::default(), &|_, _| {})?;
        assert!(std::fs::read(path)?.starts_with(b"GIF"));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn late_file_during_encoding_is_kept_and_earlier_replacements_are_rolled_back() -> Result<()> {
        let dir = image_test_dir("late_file");
        let paths = png_sequence_paths(&dir.join("장면.png"), 3);
        std::fs::write(&paths[0], b"original")?;
        let result = write_files(
            &paths,
            None,
            || Ok(()),
            |i, temp| {
                std::fs::write(temp, b"new")?;
                if i == 2 {
                    std::fs::write(&paths[i], b"other program")?;
                }
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read(&paths[0])?, b"original");
        assert!(!paths[1].exists());
        assert_eq!(std::fs::read(&paths[2])?, b"other program");
        assert_eq!(std::fs::read_dir(&dir)?.count(), 2);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn cancellation_keeps_external_changes_to_already_published_images() -> Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = image_test_dir("image_edited");
        let paths = png_sequence_paths(&dir.join("그림.png"), 4);
        std::fs::write(&paths[0], b"first")?;
        std::fs::write(&paths[2], b"third")?;
        let calls = AtomicUsize::new(0);
        let err = write_files(
            &paths,
            None,
            || {
                // 세 장을 내보낸 뒤 다른 프로그램이 첫째와 둘째 그림을 고쳤다.
                if calls.fetch_add(1, Ordering::SeqCst) == paths.len() + 3 {
                    std::fs::write(&paths[0], b"edited first")?;
                    std::fs::write(&paths[1], b"edited second")?;
                    bail!(CANCEL_MESSAGE);
                }
                Ok(())
            },
            |_, temp| Ok(std::fs::write(temp, b"new")?),
        )
        .unwrap_err();
        assert_eq!(std::fs::read(&paths[0])?, b"edited first");
        assert_eq!(std::fs::read(&paths[1])?, b"edited second");
        assert_eq!(std::fs::read(&paths[2])?, b"third");
        assert!(!paths[3].exists());
        let backup = std::fs::read_dir(&dir)?.flatten().find(|e| e.path().is_dir()).unwrap().path();
        assert!(err.to_string().contains(backup.to_str().unwrap()));
        assert_eq!(std::fs::read(backup.join("그림_0001.png"))?, b"first");
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn image_write_error_keeps_originals_and_cleans_up() {
        let dir = image_test_dir("image_no_space");
        let paths = png_sequence_paths(&dir.join("그림.png"), 3);
        std::fs::write(&paths[0], b"original").unwrap();
        let result = write_files(
            &paths,
            None,
            || Ok(()),
            |i, p| {
                std::fs::write(p, b"new")?;
                if i == 1 {
                    return Err(std::io::Error::from_raw_os_error(112).into());
                }
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn png_sequence_restores_originals_and_removes_new_files_on_error() {
        let dir = image_test_dir("png_restore");
        let target = dir.join("한글 그림.png");
        let paths = png_sequence_paths(&target, 4);
        std::fs::write(&paths[0], b"first").unwrap();
        std::fs::create_dir(&paths[2]).unwrap();
        std::fs::write(&paths[3], b"last").unwrap();
        let res = png_sequence(&frames(4, 100), &target, None, &|_, _| {}, check_cancel);
        assert!(res.is_err());
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"first");
        assert!(!paths[1].exists());
        assert!(paths[2].is_dir());
        assert_eq!(std::fs::read(&paths[3]).unwrap(), b"last");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn png_sequence_locked_second_file_preserves_all_and_allows_retry() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = image_test_dir("png_locked");
        let target = dir.join("그림.png");
        let paths = png_sequence_paths(&target, 4);
        for (i, p) in paths.iter().enumerate() {
            std::fs::write(p, [i as u8]).unwrap();
        }
        let lock = std::fs::OpenOptions::new().read(true).share_mode(1).open(&paths[1]).unwrap();
        let images = frames(4, 100);
        let error = png_sequence(&images, &target, None, &|_, _| {}, check_cancel).unwrap_err();
        assert!(format!("{error:#}").contains("그림_0002.png"));
        for (i, p) in paths.iter().enumerate() {
            assert_eq!(std::fs::read(p).unwrap(), [i as u8]);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
        drop(lock);
        assert_eq!(png_sequence(&images, &target, None, &|_, _| {}, check_cancel).unwrap().paths, paths);
        for (f, p) in images.iter().zip(paths) {
            assert_eq!(image::open(p).unwrap().into_rgba8().as_raw(), &f.rgba());
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn cancellation_keeps_backup_if_restore_is_blocked() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = image_test_dir("image_backup");
        let paths = png_sequence_paths(&dir.join("보관.png"), 3);
        for p in &paths {
            std::fs::write(p, b"original").unwrap();
        }
        let calls = AtomicUsize::new(0);
        let lock = std::sync::Mutex::new(None);
        let err = write_files(
            &paths,
            None,
            || {
                // 임시 파일 세 장을 다 만들고 두 장을 교체한 시점에 첫 장이 잠기고 취소된다.
                if calls.fetch_add(1, Ordering::SeqCst) == paths.len() + 2 {
                    let file = std::fs::OpenOptions::new().read(true).share_mode(1).open(&paths[0])?;
                    *lock.lock().unwrap() = Some(file);
                    bail!(CANCEL_MESSAGE);
                }
                Ok(())
            },
            |_, p| Ok(std::fs::write(p, b"new")?),
        )
        .unwrap_err();
        drop(lock);
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"new");
        assert_eq!(std::fs::read(&paths[1]).unwrap(), b"original");
        assert_eq!(std::fs::read(&paths[2]).unwrap(), b"original");
        let backup = std::fs::read_dir(&dir).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().path();
        assert!(err.to_string().contains(backup.to_str().unwrap()));
        assert_eq!(std::fs::read(backup.join("보관_0001.png")).unwrap(), b"original");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cancelled_png_sequence_leaves_no_files() {
        let dir = std::env::temp_dir().join(format!("opencam_png_cancel_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let res = png_sequence(&frames(4, 100), &dir.join("out.png"), None, &|_, _| {}, || {
            if calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 1 {
                bail!(CANCEL_MESSAGE);
            }
            Ok(())
        });
        assert!(res.is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn odd_transparent_webm_keeps_transparent_edge_with_embedded_codecs() {
        let dir = std::env::temp_dir().join(format!("opencam_webm_odd_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fr = vec![Frame::from_rgba(3, 3, &[0, 0, 0, 0].repeat(9), 100)];
        let p = dir.join("odd.webm");
        export(&fr, &p, &opts(Format::Webm), &Settings::default(), &|_, _| {}).unwrap();
        // 디코드해서 오른쪽·아래 패딩 픽셀(3, 3)의 알파가 0인지 확인한다
        let out = ffmpeg()
            .unwrap()
            .args(["-v", "error", "-c:v", "libvpx-vp9", "-i"])
            .arg(&p)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout.len(), 4 * 4 * 4);
        assert_eq!(out.stdout[3 * 4 + 3], 0);
        assert_eq!(out.stdout[(3 * 4 + 3) * 4 + 3], 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
