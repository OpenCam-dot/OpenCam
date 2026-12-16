//! 작업 자동 저장·복구.
//! 편집 중인 프레임을 압축된 그대로 `%LOCALAPPDATA%\OpenCam\recovery\current`에 써 둔다.
//! 정상 종료하면 지우므로, 켤 때 남아 있으면 비정상 종료한 것이다. 그 폴더는 시각 이름으로 옮겨 복구 목록에 보여 준다.

use crate::frame::Frame;
use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const MANIFEST: &str = "manifest.json";
const TEMP_LIST: &str = "manifest.tmp";
const CURRENT: &str = "current";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    app_version: String,
    /// 픽셀 파일 이름 앞의 실행 이름 (0.1.4에는 없음)
    #[serde(default)]
    session: String,
    /// 마지막으로 저장한 시각 (Unix ms)
    saved_at: i64,
    frames: Vec<FrameEntry>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct FrameEntry {
    /// `frames/<session>-<file>.lz4`
    file: u64,
    /// 압축은 풀려도 그림이 달라지는 손상을 가려낸다. 예전 목록에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    crc32: Option<u32>,
    width: u32,
    height: u32,
    delay_ms: u32,
    /// 입힌 효과 종류 (`frame::tag`). 예전 파일에는 없다.
    #[serde(default)]
    tags: u8,
}

/// 복구할 수 있는 작업 하나 (화면에 보여 줄 정보)
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub saved_at: i64,
    pub frames: usize,
    pub width: u32,
    pub height: u32,
    pub total_ms: u64,
}

/// 이번 실행의 이름. 픽셀 파일 이름 앞에 붙인다. 프레임 번호는 켤 때마다 1부터라서,
/// 지난 실행에서 지우지 못한 같은 번호 파일을 이번 프레임으로 잘못 쓰지 않게 한다.
fn session() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| format!("{}-{}", std::process::id(), chrono::Local::now().timestamp_millis()))
}

/// 픽셀 파일 이름(확장자 빼고). 0.1.4가 저장한 작업은 실행 이름 없이 프레임 번호뿐이다.
fn frame_stem(session: &str, id: u64) -> String {
    if session.is_empty() { id.to_string() } else { format!("{session}-{id}") }
}

pub fn root() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("OpenCam").join("recovery")
}

pub fn current(root: &Path) -> PathBuf {
    root.join(CURRENT)
}

#[cfg(test)]
pub fn save(dir: &Path, frames: &[Frame], stop: &AtomicBool) -> Result<()> {
    save_with_limit(dir, frames, 0, stop)
}

/// 프레임 목록을 dir에 저장한다. 픽셀 파일은 프레임 번호마다 한 번만 쓰고,
/// 목록 파일은 다 쓴 뒤 바꿔치기해서 쓰다가 끊겨도 이전 목록이 남는다. 그다음 안 쓰는 픽셀 파일을 지운다.
/// 쓰다 실패하면(디스크 가득 참 등) 이번에 새로 쓴 파일은 지운다. 이전 목록은 그 파일들을 쓰지 않는다.
/// stop이 켜지면 프레임 사이에서 그만두고 오류를 돌려준다 (실패와 같이 정리한다).
pub fn save_with_limit(dir: &Path, frames: &[Frame], min_free: u64, stop: &AtomicBool) -> Result<()> {
    let previous = own_manifest(dir)?;
    let first = frames.first().context("자동 저장할 프레임이 없습니다")?;
    if frames.iter().any(|f| (f.width, f.height) != (first.width, first.height)) {
        bail!("프레임 크기가 달라 이전 자동 저장본을 유지합니다");
    }
    let fdir = dir.join("frames");
    let pending = check_frames(&fdir, frames, previous, stop)?;
    if !has_room(crate::storage::free_space(dir), pending.bytes, min_free) {
        bail!("디스크 공간이 모자랍니다. 자동 저장 뒤에도 1GB는 남아야 합니다");
    }
    std::fs::create_dir_all(&fdir)?;
    let mut written = vec![];
    if let Err(e) = write_frames(dir, &fdir, frames, pending, stop, &mut written) {
        for p in written {
            let _ = std::fs::remove_file(p);
        }
        return Err(e);
    }
    let used: HashSet<String> =
        frames.iter().map(|f| format!("{}.lz4", frame_stem(session(), f.pixels_id()))).collect();
    // 목록 교체까지 끝났으므로 옛 파일 정리가 실패해도 저장은 끝난 상태다.
    let Ok(entries) = fs::read_dir(&fdir) else { return Ok(()) };
    for e in entries.flatten() {
        if !used.contains(&*e.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(())
}

struct Pending<'a> {
    bytes: u64,
    pictures: Vec<&'a Frame>,
    checksums: HashMap<u64, u32>,
    previous: HashSet<u64>,
}

/// 크기와 수정 시각이 같아도 내용이 다를 수 있다. 큰 그림도 작은 조각으로 나눠 비교한다.
fn matches_picture(path: &Path, packed: &[u8], buf: &mut [u8], stop: &AtomicBool) -> Result<bool> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if file.metadata()?.len() != packed.len() as u64 {
        return Ok(false);
    }
    for part in packed.chunks(buf.len()) {
        check_stop(stop)?;
        let chunk = &mut buf[..part.len()];
        file.read_exact(chunk)?;
        if chunk != part {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 중복된 그림은 한 번만 확인하고, 손상된 그림을 고칠 때 필요한 임시 공간도 포함한다.
fn check_frames<'a>(
    fdir: &Path,
    frames: &'a [Frame],
    previous: Option<Manifest>,
    stop: &AtomicBool,
) -> Result<Pending<'a>> {
    let previous = previous.into_iter().flat_map(|m| m.frames).map(|e| e.file).collect();
    let mut pending = Pending { bytes: 0, pictures: Vec::new(), checksums: HashMap::new(), previous };
    let mut buf = vec![0; 64 * 1024];
    for f in frames {
        check_stop(stop)?;
        let id = f.pixels_id();
        if pending.checksums.contains_key(&id) {
            continue;
        }
        pending.checksums.insert(id, crc32fast::hash(f.packed()));
        let path = fdir.join(format!("{}.lz4", frame_stem(session(), id)));
        if !matches_picture(&path, f.packed(), &mut buf, stop)
            .with_context(|| format!("자동 저장한 그림을 확인하지 못했습니다 ({id})"))?
        {
            pending.bytes = pending.bytes.saturating_add(f.packed_bytes() as u64);
            pending.pictures.push(f);
        }
    }
    Ok(pending)
}

/// 남은 공간 free에 pending만큼 쓰고도 min_free가 남는가. 남은 공간을 모르면 쓴다.
fn has_room(free: Option<u64>, pending: u64, min_free: u64) -> bool {
    free.is_none_or(|f| f >= pending.saturating_add(min_free))
}

/// 이전 목록이 사용하는 그림을 복원했다면 다음 파일을 쓰다 실패하더라도 그대로 둔다.
fn write_frames(
    dir: &Path,
    fdir: &Path,
    frames: &[Frame],
    pending: Pending<'_>,
    stop: &AtomicBool,
    written: &mut Vec<PathBuf>,
) -> Result<()> {
    let Pending { pictures, checksums, previous, .. } = pending;
    for f in pictures {
        check_stop(stop)?;
        let stem = frame_stem(session(), f.pixels_id());
        let path = fdir.join(format!("{stem}.lz4"));
        let tmp = fdir.join(format!("{stem}.tmp"));
        written.push(tmp.clone());
        fs::write(&tmp, f.packed())?;
        fs::rename(&tmp, &path)?;
        if !previous.contains(&f.pixels_id()) {
            written.push(path);
        }
    }
    let m = Manifest {
        app_version: env!("CARGO_PKG_VERSION").into(),
        session: session().into(),
        saved_at: chrono::Local::now().timestamp_millis(),
        frames: frames
            .iter()
            .map(|f| FrameEntry {
                file: f.pixels_id(),
                crc32: Some(checksums[&f.pixels_id()]),
                width: f.width,
                height: f.height,
                delay_ms: f.delay_ms,
                tags: f.tags,
            })
            .collect(),
    };
    let tmp = dir.join(TEMP_LIST);
    written.push(tmp.clone());
    std::fs::write(&tmp, serde_json::to_vec(&m)?)?;
    if stop.load(Ordering::SeqCst) {
        bail!("자동 저장을 멈췄습니다");
    }
    std::fs::rename(&tmp, dir.join(MANIFEST))?;
    Ok(())
}

fn clear(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

/// 한 파일이라도 잠겨 있으면 폴더를 옮길 수 없다. 목록이나 그림만 먼저 지워지는 일을 막는다.
fn retire(dir: &Path) -> Result<()> {
    let root = dir.parent().context("복구 폴더를 찾지 못했습니다")?;
    let trash = unused_path(root, &format!(".removing-{}", session()))?;
    fs::rename(dir, &trash)
        .context("복구 파일을 정리하지 못했습니다. 다른 프로그램에서 열어 두었는지 확인해 주세요")?;
    clear(&trash);
    Ok(())
}

fn unused_path(root: &Path, name: &str) -> Result<PathBuf> {
    let mut path = root.join(name);
    let mut n = 2;
    while path.try_exists()? {
        path = root.join(format!("{name}-{n}"));
        n += 1;
    }
    Ok(path)
}

/// 종료할 때나 녹화 틀로 돌아갈 때는 이번 실행에서 저장한 작업만 지운다.
pub fn clear_current(dir: &Path) -> Result<()> {
    match read_manifest(dir) {
        Ok(m) if m.session == session() => retire(dir),
        Err(e) if !missing(&e) => Err(e),
        _ => Ok(()),
    }
}

pub enum Adoption {
    Unchanged,
    Added,
    Damaged(PathBuf),
}

/// 켤 때 남은 작업을 옮긴다. 새 작업의 저장이 막히지 않도록 오래된 복구본 정리는 따로 처리한다.
pub fn adopt_leftover(root: &Path) -> Result<Adoption> {
    // 이전 프로세스가 폴더를 옮긴 다음 정리 도중 끝난 경우에만 남는다.
    if let Ok(entries) = fs::read_dir(root) {
        for item in entries.flatten() {
            let name = item.file_name();
            let name = name.to_string_lossy();
            if temporary_folder(&name, ".removing-") && item.file_type().is_ok_and(|t| t.is_dir()) {
                clear(&item.path());
            }
        }
    }
    adopt(root, false, &AtomicBool::new(false))
}

fn temporary_folder(name: &str, prefix: &str) -> bool {
    let Some(rest) = name.strip_prefix(prefix) else { return false };
    let mut parts = rest.split('-');
    let number = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    parts.next().is_some_and(number)
        && parts.next().is_some_and(number)
        && parts.next().is_none_or(number)
        && parts.next().is_none()
}

/// 자동 저장이 잠금을 다시 확인하는 사이 풀렸다면 이번 실행의 목록을 옮기지 않는다.
pub fn retry_leftover(root: &Path, stop: &AtomicBool) -> Result<Adoption> {
    adopt(root, true, stop)
}

/// 목록을 읽지 못한 이유를 구분한다. 일시적인 잠금은 재시도하고 손상된 자료는 따로 보존한다.
fn adopt(root: &Path, during_edit: bool, stop: &AtomicBool) -> Result<Adoption> {
    let cur = current(root);
    if cur.is_file() {
        return preserve(root, &cur);
    }
    let m = match recover_manifest(&cur, stop) {
        Ok(m) if during_edit && m.session == session() && !m.frames.is_empty() => return Ok(Adoption::Unchanged),
        Ok(m) if !m.frames.is_empty() => m,
        Ok(_) => return preserve(root, &cur),
        Err(e) if missing(&e) && !has_remnants(&cur)? => {
            let _ = fs::remove_dir(cur.join("frames"));
            let _ = fs::remove_dir(&cur);
            return Ok(Adoption::Unchanged);
        }
        Err(e) if missing(&e) || e.downcast_ref::<std::io::Error>().is_none() || cur.join(MANIFEST).is_dir() => {
            return preserve(root, &cur);
        }
        Err(e) => return Err(e.context("지난 작업을 읽지 못했습니다. 잠시 후 다시 시도합니다")),
    };
    let name = chrono::DateTime::from_timestamp_millis(m.saved_at)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y%m%d-%H%M%S").to_string())
        .unwrap_or_else(|| "unknown".into());

    // 복사 직후 종료했거나 잠금이 그대로면 원본도 남는다. 시각이 같아도 목록이 다른 작업은 구별한다.
    for item in fs::read_dir(root)? {
        let item = item?;
        let id = item.file_name();
        let id = id.to_string_lossy();
        // 복사 도중 꺼지면 이전 자료는 아직 원본에 있다. 원본을 확인한 뒤에만 사본을 치운다.
        if temporary_folder(&id, ".copying-") && item.file_type()?.is_dir() {
            if check_pictures(&cur, &m, stop).is_ok() {
                clear(&item.path());
            }
            continue;
        }
        // 시간대가 바뀌면 같은 목록도 폴더 이름의 시각이 달라질 수 있다.
        if entry_dir(root, &id).is_err() || !item.file_type()?.is_dir() {
            continue;
        }
        match read_manifest(&item.path()) {
            Ok(other) if other == m => {
                // 잠금이 풀릴 때까지 몇 초마다 큰 복구본 전체를 다시 풀지 않는다.
                check_removable(&cur, &m)?;
                if let Err(e) = check_pictures(&item.path(), &other, stop) {
                    if missing(&e) || e.downcast_ref::<std::io::Error>().is_none() {
                        check_pictures(&cur, &m, stop)?;
                        preserve(root, &item.path())?;
                        continue;
                    }
                    return Err(e);
                }
                retire(&cur)?;
                return Ok(Adoption::Added);
            }
            // 잠긴 복사본이 같은 작업인지 알 수 없을 때는 더 만들지 않는다.
            Err(e) if id.starts_with(&name) && !missing(&e) && e.downcast_ref::<std::io::Error>().is_some() => {
                return Err(e);
            }
            _ => {}
        }
    }
    let to = unused_path(root, &name)?;
    if fs::rename(&cur, &to).is_err() {
        // 복사하는 동안에는 목록에 보이지 않게 한다. 원본은 다음에 폴더째 옮길 수 있을 때 정리한다.
        let stage = unused_path(root, &format!(".copying-{}", session()))?;
        fs::create_dir(&stage)?;
        if let Err(e) = copy_entry(&cur, &stage, &m, stop).and_then(|_| Ok(fs::rename(&stage, &to)?)) {
            clear(&stage);
            return Err(e.context("지난 작업을 복구 목록으로 옮기지 못했습니다"));
        }
    }
    Ok(Adoption::Added)
}

fn check_removable(dir: &Path, m: &Manifest) -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::DELETE;

    let check = |path: PathBuf| -> Result<()> {
        match fs::File::options().access_mode(DELETE.0).open(path) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).context("복구 파일이 잠겨 있습니다. 잠시 후 다시 시도합니다"),
        }
    };
    check(dir.join(MANIFEST))?;
    let mut seen = HashSet::new();
    for e in &m.frames {
        if seen.insert(e.file) {
            check(dir.join("frames").join(format!("{}.lz4", frame_stem(&m.session, e.file))))?;
        }
    }
    Ok(())
}

fn preserve(root: &Path, cur: &Path) -> Result<Adoption> {
    let dir = unused_path(root, &format!(".damaged-{}", session()))?;
    fs::rename(cur, &dir).context("손상된 작업을 따로 보관하지 못했습니다. 잠시 후 다시 시도합니다")?;
    Ok(Adoption::Damaged(dir))
}

/// 첫 저장 도중 목록만 바꿔 놓기 직전에 꺼졌을 수 있다.
/// 이미 확정된 목록이 있다면 항상 그쪽을 우선한다.
fn recover_manifest(dir: &Path, stop: &AtomicBool) -> Result<Manifest> {
    let tmp = dir.join(TEMP_LIST);
    match read_manifest(dir) {
        Err(e) if missing(&e) && tmp.is_file() => {
            let m = parse_manifest(&fs::read(&tmp)?)?;
            check_pictures(dir, &m, stop)?;
            fs::rename(tmp, dir.join(MANIFEST))?;
            Ok(m)
        }
        other => other,
    }
}

fn check_stop(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::SeqCst) {
        return Err(std::io::Error::from(ErrorKind::Interrupted).into());
    }
    Ok(())
}

fn check_pictures(dir: &Path, m: &Manifest, stop: &AtomicBool) -> Result<()> {
    let mut seen = HashSet::new();
    for e in &m.frames {
        check_stop(stop)?;
        if seen.insert(e.file) {
            read_picture(dir, &m.session, e)?;
        }
    }
    Ok(())
}

/// 목록에 없는 임시 파일이나 이전 저장에서 남은 파일은 복사하지 않는다.
fn copy_entry(from: &Path, to: &Path, m: &Manifest, stop: &AtomicBool) -> Result<()> {
    let fdir = to.join("frames");
    fs::create_dir(&fdir)?;
    let mut seen = HashSet::new();
    for e in &m.frames {
        check_stop(stop)?;
        if seen.insert(e.file) {
            let name = format!("{}.lz4", frame_stem(&m.session, e.file));
            fs::copy(from.join("frames").join(&name), fdir.join(name))?;
        }
    }
    fs::copy(from.join(MANIFEST), to.join(MANIFEST))?;
    if read_manifest(to)? != *m {
        bail!("복사하는 동안 이전 작업의 내용이 바뀌었습니다");
    }
    check_pictures(to, m, stop)
}

/// 복구본을 버릴 때 잠긴 원본이 남아 있으면 다시 나타날 수 있다.
pub fn discard(root: &Path, id: &str) -> Result<()> {
    let dir = entry_dir(root, id)?;
    let m = read_manifest(&dir)?;
    let cur = current(root);
    match read_manifest(&cur) {
        Ok(other) if other == m && other.session != session() => retire(&cur)?,
        Err(e) if !missing(&e) => return Err(e),
        _ => {}
    }
    retire(&dir)
}

/// 복구할 수 있는 작업들 (최근 것부터)
pub fn list(root: &Path) -> Vec<Entry> {
    let Ok(rd) = std::fs::read_dir(root) else { return vec![] };
    let mut out: Vec<Entry> = rd
        .flatten()
        .filter(|e| {
            e.file_type().is_ok_and(|t| t.is_dir()) && entry_dir(root, &e.file_name().to_string_lossy()).is_ok()
        })
        .filter_map(|e| {
            let m = read_manifest(&e.path()).ok()?;
            let first = m.frames.first()?;
            Some(Entry {
                id: e.file_name().to_string_lossy().into_owned(),
                saved_at: m.saved_at,
                frames: m.frames.len(),
                width: first.width,
                height: first.height,
                total_ms: m.frames.iter().map(|f| f.delay_ms as u64).sum(),
            })
        })
        .collect();
    out.sort_by(|a, b| b.saved_at.cmp(&a.saved_at).then(b.id.len().cmp(&a.id.len())).then(b.id.cmp(&a.id)));
    out
}

/// 복구 목록의 작업 폴더. 이름에 경로가 섞여 있으면 거절한다.
pub fn entry_dir(root: &Path, id: &str) -> Result<PathBuf> {
    let label = id.strip_prefix("unknown").unwrap_or(id);
    if id.is_empty() || !label.bytes().all(|c| c.is_ascii_digit() || c == b'-') {
        bail!("잘못된 복구 작업 이름입니다");
    }
    Ok(root.join(id))
}

/// 저장해 둔 프레임을 읽는다. 하나라도 깨졌으면 오류.
pub fn load(dir: &Path) -> Result<Vec<Frame>> {
    let m = read_manifest(dir)?;
    let first = m.frames.first().context("복구할 프레임이 없습니다")?;
    let bytes = crate::frame::packable_len(first.width, first.height).context("프레임 크기가 잘못됐습니다")?;
    // 파일마다 한 번만 읽고, 같은 파일을 쓰는 프레임은 그림을 함께 쓴다 (파일마다 처음 나온 항목으로 읽는다)
    let mut firsts: Vec<&FrameEntry> = vec![];
    let mut seen = HashSet::new();
    for e in &m.frames {
        if seen.insert(e.file) {
            firsts.push(e);
        }
    }
    let pictures: HashMap<u64, Frame> = firsts
        .par_iter()
        .with_min_len(crate::frame::min_chunk_len(firsts.len(), bytes))
        .map(|e| Ok((e.file, read_picture(dir, &m.session, e)?)))
        .collect::<Result<_>>()?;
    m.frames
        .iter()
        .map(|e| {
            let base = &pictures[&e.file];
            let mut f = base.duplicate().with_delay(e.delay_ms);
            f.tags = e.tags;
            Ok(f)
        })
        .collect()
}

/// dir에 다른 실행이 남긴 작업(아직 복구 목록으로 옮기지 못한 것)이 있는가.
/// 있으면 자동 저장이 이 폴더를 지우거나 덮어쓰면 안 된다.
pub fn holds_leftover(dir: &Path) -> bool {
    own_manifest(dir).is_err()
}

fn own_manifest(dir: &Path) -> Result<Option<Manifest>> {
    match read_manifest(dir) {
        Ok(m) if !m.frames.is_empty() && m.session == session() => Ok(Some(m)),
        Err(e) if missing(&e) && !has_remnants(dir)? => Ok(None),
        _ => bail!("이전 작업을 보호하기 위해 자동 저장을 보류했습니다"),
    }
}

fn missing(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == ErrorKind::NotFound)
}

/// 목록을 쓰기 직전에 비정상 종료했다면 목록이 없어도 그림이 남아 있을 수 있다.
fn has_remnants(dir: &Path) -> Result<bool> {
    if !dir.try_exists()? {
        return Ok(false);
    }
    if !dir.is_dir() {
        return Ok(true);
    }
    for item in fs::read_dir(dir)? {
        let item = item?;
        if item.file_name() != "frames" || !item.file_type()?.is_dir() || fs::read_dir(item.path())?.next().is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 첫 프레임 (미리보기용)
pub fn first_frame(dir: &Path) -> Result<Frame> {
    let m = read_manifest(dir)?;
    let e = m.frames.first().context("프레임이 없습니다")?;
    read_picture(dir, &m.session, e)
}

fn read_picture(dir: &Path, session: &str, e: &FrameEntry) -> Result<Frame> {
    let name = format!("{}.lz4", frame_stem(session, e.file));
    let data = fs::read(dir.join("frames").join(name))
        .with_context(|| format!("프레임 파일을 읽지 못했습니다 ({})", e.file))?;
    if e.crc32.is_some_and(|sum| sum != crc32fast::hash(&data)) {
        bail!("프레임 파일의 내용이 바뀌었습니다 ({})", e.file);
    }
    Frame::from_packed(e.width, e.height, e.delay_ms, e.tags, data)
        .with_context(|| format!("프레임 파일이 깨졌습니다 ({})", e.file))
}

fn read_manifest(dir: &Path) -> Result<Manifest> {
    parse_manifest(&fs::read(dir.join(MANIFEST))?)
}

fn parse_manifest(bytes: &[u8]) -> Result<Manifest> {
    let m: Manifest = serde_json::from_slice(bytes)?;
    if !m.session.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
        bail!("복구 목록에 잘못된 실행 이름이 있습니다");
    }
    if let Some(first) = m.frames.first()
        && (crate::frame::packable_len(first.width, first.height).is_none()
            || m.frames.iter().any(|e| (e.width, e.height) != (first.width, first.height)))
    {
        bail!("복구 목록의 프레임 크기가 잘못됐습니다");
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    static GO: AtomicBool = AtomicBool::new(false);

    fn frame(v: u8, delay: u32) -> Frame {
        Frame::from_rgba(2, 1, &[v, 0, 0, 255, v, 0, 0, 255], delay)
    }

    fn file_of(dir: &Path, f: &Frame) -> PathBuf {
        dir.join("frames").join(format!("{}.lz4", frame_stem(session(), f.pixels_id())))
    }

    fn pending_bytes(dir: &Path, frames: &[Frame]) -> u64 {
        check_frames(&dir.join("frames"), frames, own_manifest(dir).unwrap(), &GO).unwrap().bytes
    }

    #[test]
    fn frames_sharing_a_picture_use_one_file_and_load_shared() {
        let root = temp_root("shared");
        let dir = root.join("w");
        let a = frame(7, 100);
        let mut tagged = a.duplicate().with_delay(40);
        tagged.tags = 2;
        // 같은 그림 3장(번호는 서로 다름) + 다른 그림 1장
        let frames = vec![a.clone(), tagged, a.duplicate(), frame(9, 10)];
        save(&dir, &frames, &GO).unwrap();
        assert_eq!(std::fs::read_dir(dir.join("frames")).unwrap().count(), 2);
        let back = load(&dir).unwrap();
        assert_eq!(back.iter().map(|f| (f.delay_ms, f.tags)).collect::<Vec<_>>(), [(100, 0), (40, 2), (100, 0), (10, 0)]);
        assert_eq!(back[0].packed_key(), back[1].packed_key());
        assert_eq!(back[0].packed_key(), back[2].packed_key());
        assert_ne!(back[0].packed_key(), back[3].packed_key());
        assert_eq!(back[0].rgba(), a.rgba());
        // 이번 실행이 쓴 것은 "남은 작업"이 아니다
        assert!(!holds_leftover(&dir));
        clear(&root);
    }

    fn temp_root(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opencam_recovery_{name}_{}", std::process::id()));
        clear(&d);
        d
    }

    #[test]
    fn save_and_load_round_trip_and_cleanup() {
        let root = temp_root("roundtrip");
        let cur = current(&root);
        let a = frame(1, 10);
        let b = frame(2, 20);
        // 효과 이름표도 함께 남는다
        let tags = crate::frame::tag::FILTER | crate::frame::tag::ZOOM;
        save(&cur, &[a.clone(), b.tagged(tags), a.with_delay(30)], &GO).unwrap();
        // 같은 픽셀(시간만 바꾼 복사본)은 파일 하나
        assert_eq!(std::fs::read_dir(cur.join("frames")).unwrap().count(), 2);
        let back = load(&cur).unwrap();
        assert_eq!(back.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), vec![10, 20, 30]);
        assert_eq!(back[1].rgba(), b.rgba());
        assert_eq!(back.iter().map(|f| f.tags).collect::<Vec<_>>(), vec![0, tags, 0]);
        // b를 빼면 b 파일도 지운다
        save(&cur, std::slice::from_ref(&a), &GO).unwrap();
        assert_eq!(std::fs::read_dir(cur.join("frames")).unwrap().count(), 1);
        clear(&root);
    }

    #[test]
    fn leftover_entries_stay_until_the_user_discards_one() {
        let root = temp_root("leftover");
        // 비정상 종료로 남은 작업 5개
        for i in 0..5 {
            let cur = current(&root);
            save(&cur, &[frame(i, 100), frame(i + 1, 50)], &GO).unwrap();
            adopt_leftover(&root).unwrap();
            assert!(!cur.exists());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let entries = list(&root);
        assert_eq!(entries.len(), 5);
        assert_eq!((entries[0].frames, entries[0].total_ms, entries[0].width), (2, 150, 2));
        assert!(entries.windows(2).all(|w| w[0].saved_at >= w[1].saved_at));
        let dir = entry_dir(&root, &entries[0].id).unwrap();
        assert_eq!(load(&dir).unwrap().len(), 2);
        assert_eq!(first_frame(&dir).unwrap().rgba()[0], 4);
        // 비어 있는 작업 폴더는 남기지 않는다
        std::fs::create_dir_all(current(&root)).unwrap();
        adopt_leftover(&root).unwrap();
        assert!(!current(&root).exists());
        assert_eq!(list(&root).len(), 5);
        discard(&root, &entries[2].id).unwrap();
        let left: Vec<_> = list(&root).iter().map(|e| load(&root.join(&e.id)).unwrap()[0].rgba()[0]).collect();
        assert_eq!(left, [4, 3, 1, 0]);
        clear(&root);
    }

    #[test]
    fn files_left_by_an_earlier_run_are_not_taken_for_new_frames() {
        // 프레임 번호는 켤 때마다 1부터라, 지난 실행에서 지우지 못한 같은 번호 파일이 있을 수 있다.
        // 그 파일을 이번 프레임으로 잘못 쓰면 복구할 때 옛 그림이 나온다.
        let root = temp_root("stale");
        let cur = current(&root);
        let a = frame(10, 100);
        std::fs::create_dir_all(cur.join("frames")).unwrap();
        std::fs::write(cur.join("frames").join(format!("{}.lz4", a.pixels_id())), frame(200, 100).packed()).unwrap();
        assert!(save(&cur, std::slice::from_ref(&a), &GO).is_err());
        let Adoption::Damaged(kept) = adopt_leftover(&root).unwrap() else { panic!("옛 그림 보존 실패") };
        save(&cur, std::slice::from_ref(&a), &GO).unwrap();
        assert_eq!(load(&cur).unwrap()[0].rgba()[0], 10);
        assert_eq!(fs::read_dir(kept.join("frames")).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(cur.join("frames")).unwrap().count(), 1);
        clear(&root);
    }

    #[test]
    fn work_saved_by_0_1_4_still_loads() {
        // 0.1.4는 목록에 session이 없고 픽셀 파일 이름이 프레임 번호뿐이었다
        let root = temp_root("old");
        let cur = current(&root);
        let a = frame(7, 100);
        save(&cur, std::slice::from_ref(&a), &GO).unwrap();
        let mut m: serde_json::Value = serde_json::from_slice(&std::fs::read(cur.join(MANIFEST)).unwrap()).unwrap();
        m.as_object_mut().unwrap().remove("session");
        m["frames"][0].as_object_mut().unwrap().remove("crc32");
        std::fs::write(cur.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
        std::fs::rename(file_of(&cur, &a), cur.join("frames").join(format!("{}.lz4", a.pixels_id()))).unwrap();
        assert_eq!(load(&cur).unwrap()[0].rgba()[0], 7);
        assert_eq!(first_frame(&cur).unwrap().rgba()[0], 7);
        clear(&root);
    }

    #[test]
    fn leftover_is_kept_even_if_it_cannot_be_moved() {
        // 켤 때 남은 작업 폴더를 옮기지 못하면(안의 파일을 다른 프로그램이 열고 있음 등) 지우지 말고 복사해 둔다
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("locked");
        let cur = current(&root);
        let a = frame(3, 100);
        save(&cur, std::slice::from_ref(&a), &GO).unwrap();
        // 읽기만 함께 쓰게 열어 두면 폴더를 옮길 수 없다
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(file_of(&cur, &a)).unwrap();
        adopt_leftover(&root).unwrap();
        let entries = list(&root);
        assert_eq!(entries.len(), 1);
        assert_eq!(load(&entry_dir(&root, &entries[0].id).unwrap()).unwrap()[0].rgba()[0], 3);
        drop(held);
        clear(&root);
    }

    #[test]
    fn locked_manifest_keeps_every_picture_until_retry() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("locked_manifest");
        let cur = current(&root);
        let frames = [frame(1, 10), frame(2, 20), frame(3, 30)];
        save(&cur, &frames, &GO).unwrap();
        let lock = std::fs::File::options().read(true).share_mode(0).open(cur.join(MANIFEST)).unwrap();
        assert!(adopt_leftover(&root).is_err());
        assert!(holds_leftover(&cur));
        assert!(save(&cur, &[frame(4, 10)], &GO).is_err());
        assert!(clear_current(&cur).is_err());
        drop(lock);
        adopt_leftover(&root).unwrap();
        let back = load(&root.join(&list(&root)[0].id)).unwrap();
        assert_eq!(back.iter().map(|f| f.rgba()[0]).collect::<Vec<_>>(), [1, 2, 3]);
        clear(&root);
    }

    #[test]
    fn exit_keeps_unmoved_previous_session_and_unreadable_list() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("exit_previous");
        let cur = current(&root);
        let f = frame(7, 50);
        save(&cur, std::slice::from_ref(&f), &GO).unwrap();
        let path = cur.join(MANIFEST);
        let mut m = read_manifest(&cur).unwrap();
        m.session = "previous".into();
        let old = cur.join("frames").join(format!("previous-{}.lz4", f.pixels_id()));
        std::fs::rename(file_of(&cur, &f), &old).unwrap();
        std::fs::write(&path, serde_json::to_vec(&m).unwrap()).unwrap();
        let lock = std::fs::File::options().read(true).share_mode(0).open(&old).unwrap();
        assert!(adopt_leftover(&root).is_err());
        assert!(holds_leftover(&cur));
        drop(lock);
        clear_current(&cur).unwrap();
        assert_eq!(load(&cur).unwrap()[0].rgba()[0], 7);
        std::fs::write(&path, b"{").unwrap();
        assert!(holds_leftover(&cur));
        let Adoption::Damaged(kept) = adopt_leftover(&root).unwrap() else { panic!("보존 실패") };
        clear_current(&cur).unwrap();
        assert_eq!(fs::read(kept.join(MANIFEST)).unwrap(), b"{");
        assert_eq!(fs::read(kept.join("frames").join(old.file_name().unwrap())).unwrap(), f.packed());
        assert!(!holds_leftover(&cur));
        save(&cur, &[f], &GO).unwrap();
        assert_eq!(load(&cur).unwrap()[0].rgba()[0], 7);
        clear_current(&cur).unwrap();
        assert!(!cur.exists());
        assert!(kept.exists() && list(&root).is_empty());
        clear(&root);
    }

    #[test]
    fn corrupted_or_missing_frames_are_errors_not_crashes() {
        let root = temp_root("corrupt");
        let cur = current(&root);
        let a = frame(1, 10);
        save(&cur, std::slice::from_ref(&a), &GO).unwrap();
        std::fs::write(file_of(&cur, &a), b"garbage").unwrap();
        assert!(load(&cur).is_err());
        std::fs::remove_file(file_of(&cur, &a)).unwrap();
        assert!(load(&cur).is_err());
        clear(&root);
    }

    #[test]
    fn failed_save_removes_only_the_files_it_just_wrote() {
        // 디스크가 차서 쓰다 실패하면, 이번에 새로 쓴 파일은 지워 공간을 돌려준다 (예전 저장본은 그대로)
        let root = temp_root("failed");
        let cur = current(&root);
        let (old, a, b) = (frame(1, 10), frame(2, 10), frame(3, 10));
        save(&cur, std::slice::from_ref(&old), &GO).unwrap();
        // b를 쓸 자리에 폴더를 만들어 두어 쓰기가 실패하게 한다
        std::fs::create_dir_all(cur.join("frames").join(format!("{}.tmp", frame_stem(session(), b.pixels_id())))).unwrap();
        assert!(save(&cur, &[old.clone(), a.clone(), b.clone()], &GO).is_err());
        assert!(!file_of(&cur, &a).exists());
        assert!(file_of(&cur, &old).exists());
        assert_eq!(load(&cur).unwrap().len(), 1);
        clear(&root);
    }

    #[test]
    fn cancelled_save_stops_without_leaving_new_files() {
        // 끝내기·녹화 틀로 돌아가기가 큰 자동 저장을 끝까지 기다리지 않게, 멈춤 신호를 보면 바로 그만둔다
        let root = temp_root("cancel");
        let cur = current(&root);
        let old = frame(1, 10);
        save(&cur, std::slice::from_ref(&old), &GO).unwrap();
        let new: Vec<Frame> = (2..50).map(|v| frame(v, 10)).collect();
        let stop = AtomicBool::new(true);
        assert!(save(&cur, &[vec![old.clone()], new.clone()].concat(), &stop).is_err());
        assert!(new.iter().all(|f| !file_of(&cur, f).exists()));
        assert_eq!(load(&cur).unwrap().len(), 1);
        clear(&root);
    }

    #[test]
    fn room_check_counts_what_is_still_to_be_written() {
        let root = temp_root("room");
        let cur = current(&root);
        let (a, b) = (frame(1, 10), frame(2, 10));
        save(&cur, std::slice::from_ref(&a), &GO).unwrap();
        // 이미 쓴 a와, 시간만 바꾼 b 복사본은 세지 않는다
        assert_eq!(pending_bytes(&cur, &[a.clone(), b.clone(), b.with_delay(50)]), b.packed_bytes() as u64);
        clear(&root);
        const GB: u64 = 1024 * 1024 * 1024;
        // 남은 공간이 1.5GB라도 1GB를 써야 하면 1GB 여유가 안 남으니 쓰지 않는다
        assert!(!has_room(Some(GB * 3 / 2), GB, GB));
        assert!(has_room(Some(GB * 3), GB, GB));
        assert!(has_room(None, GB, GB));
    }

    // 다른 실행이 저장한 것처럼 이름을 바꾼다. 시각을 같은 초 안에 맞춰 폴더 이름 충돌도 검사한다.
    fn leave_work(root: &Path, color: u8) -> Vec<PathBuf> {
        let cur = current(root);
        let frames = [frame(color, 10), frame(color + 1, 20), frame(color + 2, 30)];
        save(&cur, &frames, &GO).unwrap();
        let mut m = read_manifest(&cur).unwrap();
        m.session = format!("previous-{color}");
        m.saved_at = 1_700_000_000_000 + i64::from(color);
        let paths = frames
            .iter()
            .map(|f| {
                let path = cur.join("frames").join(format!("{}.lz4", frame_stem(&m.session, f.pixels_id())));
                fs::rename(file_of(&cur, f), &path).unwrap();
                path
            })
            .collect();
        fs::write(cur.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
        paths
    }

    fn colors(root: &Path) -> Vec<u8> {
        list(root)
            .iter()
            .map(|item| {
                let dir = entry_dir(root, &item.id).unwrap();
                let frames = load(&dir).unwrap();
                let first = first_frame(&dir).unwrap().rgba()[0];
                assert_eq!(frames.iter().map(|f| f.rgba()[0]).collect::<Vec<_>>(), [first, first + 1, first + 2]);
                assert_eq!(frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [10, 20, 30]);
                first
            })
            .collect()
    }

    #[test]
    fn retries_with_manifest_and_each_picture_locked_keep_three_distinct_jobs() {
        use std::os::windows::fs::OpenOptionsExt;
        for manifest in [None, Some(0), Some(1)] {
            for picture in 0..=6 {
                let root = temp_root("retry");
                for color in [40, 80] {
                    leave_work(&root, color);
                    adopt_leftover(&root).unwrap();
                }
                let cur = current(&root);
                let paths = leave_work(&root, 120);
                let lock = |path: &Path, mode| fs::File::options().read(true).share_mode(mode).open(path).unwrap();
                let a = manifest.map(|mode| lock(&cur.join(MANIFEST), mode));
                let b = (picture > 0).then(|| lock(&paths[(picture - 1) / 2], ((picture - 1) % 2) as u32));
                let readable = manifest != Some(0) && picture % 2 == 0;
                for _ in 0..4 {
                    let _ = retry_leftover(&root, &GO);
                    assert_eq!(colors(&root), if readable { vec![120, 80, 40] } else { vec![80, 40] });
                    let _ = clear_current(&cur);
                }
                if manifest.is_some() || picture > 0 {
                    assert!(cur.join(MANIFEST).exists() && paths.iter().all(|p| p.exists()));
                    assert!(save(&cur, &[frame(1, 10)], &GO).is_err());
                    if readable {
                        assert!(discard(&root, &list(&root)[0].id).is_err());
                    }
                }
                drop((a, b));
                retry_leftover(&root, &GO).unwrap();
                assert_eq!(colors(&root), [120, 80, 40]);
                assert!(!cur.exists());
                save(&cur, &[frame(3, 10)], &GO).unwrap();
                retry_leftover(&root, &GO).unwrap();
                assert_eq!(load(&cur).unwrap()[0].rgba()[0], 3);
                assert_eq!(colors(&root), [120, 80, 40]);
                clear(&root);
            }
        }
    }

    #[test]
    fn broken_list_is_kept_separate_from_all_later_jobs() {
        for variant in 0..6 {
            let root = temp_root("bad_list");
            let cur = current(&root);
            let paths = leave_work(&root, 30);
            let path = cur.join(MANIFEST);
            let original = fs::read(&paths[0]).unwrap();
            let mut m = read_manifest(&cur).unwrap();
            match variant {
                0 => fs::remove_file(&path).unwrap(),
                1 => fs::write(&path, b"{").unwrap(),
                _ => {
                    match variant {
                        2 => m.frames.clear(),
                        3 => m.frames[1].width += 1,
                        4 => m.session = "../previous".into(),
                        _ => m.frames[0].height = 0,
                    }
                    fs::write(&path, serde_json::to_vec(&m).unwrap()).unwrap();
                }
            }
            assert!(load(&cur).is_err());
            let Adoption::Damaged(kept) = adopt_leftover(&root).unwrap() else { panic!("보존 실패") };
            assert!(!holds_leftover(&cur));
            for i in 1..=5 {
                leave_work(&root, i);
                retry_leftover(&root, &GO).unwrap();
            }
            assert_eq!(colors(&root), [5, 4, 3, 2, 1]);
            assert_eq!(fs::read(kept.join("frames").join(paths[0].file_name().unwrap())).unwrap(), original);
            assert!(entry_dir(&root, kept.file_name().unwrap().to_str().unwrap()).is_err());
            clear(&root);
        }
    }

    #[test]
    fn an_incomplete_or_locked_backup_never_pushes_out_a_working_one() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("keep_all");
        for color in [1, 2, 3, 4] {
            leave_work(&root, color);
            adopt_leftover(&root).unwrap();
        }
        let newest = root.join(&list(&root)[0].id);
        let file = fs::read_dir(newest.join("frames")).unwrap().next().unwrap().unwrap().path();
        let good = fs::read(&file).unwrap();
        let lock = fs::File::options().read(true).share_mode(0).open(&file).unwrap();
        assert!(load(&newest).is_err());
        leave_work(&root, 5);
        adopt_leftover(&root).unwrap();
        drop(lock);
        fs::write(&file, b"broken").unwrap();
        assert!(load(&newest).is_err());
        leave_work(&root, 6);
        adopt_leftover(&root).unwrap();
        fs::remove_file(&file).unwrap();
        assert!(load(&newest).is_err());
        leave_work(&root, 7);
        adopt_leftover(&root).unwrap();
        fs::write(&file, good).unwrap();
        assert_eq!(colors(&root), [7, 6, 5, 4, 3, 2, 1]);
        clear(&root);
    }

    #[test]
    fn locked_current_and_discard_never_remove_only_some_pictures() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("atomic_clear");
        let cur = current(&root);
        let frames = [frame(1, 10), frame(2, 20), frame(3, 30)];
        save(&cur, &frames, &GO).unwrap();
        let lock = fs::File::options().read(true).share_mode(1).open(file_of(&cur, &frames[2])).unwrap();
        assert!(clear_current(&cur).is_err());
        assert_eq!(load(&cur).unwrap().len(), 3);
        drop(lock);
        adopt_leftover(&root).unwrap();
        let id = &list(&root)[0].id;
        let locked = fs::File::options().read(true).share_mode(1).open(root.join(id).join(MANIFEST)).unwrap();
        assert!(discard(&root, id).is_err());
        assert_eq!(colors(&root), [1]);
        drop(locked);
        discard(&root, id).unwrap();
        assert!(list(&root).is_empty());
        clear(&root);
    }

    #[test]
    fn checksum_catches_changed_pixels_even_when_the_picture_still_decodes() {
        let root = temp_root("checksum");
        let cur = current(&root);
        let old = frame(10, 100);
        let other = frame(42, 100);
        assert_eq!(old.packed_bytes(), other.packed_bytes());
        save(&cur, &[old.clone(), old.duplicate()], &GO).unwrap();
        let file = file_of(&cur, &old);
        let stamp = file.metadata().unwrap().modified().unwrap();
        fs::write(&file, other.packed()).unwrap();
        fs::File::options().write(true).open(&file).unwrap().set_modified(stamp).unwrap();
        assert!(load(&cur).is_err() && first_frame(&cur).is_err());
        // 크기·시각을 유지한 채 내용만 바꿨다. 한 장의 시간을 바꾸고 새 그림을 추가한다.
        let next = [old.with_delay(250), old.duplicate(), other];
        assert_eq!(pending_bytes(&cur, &next), 2 * old.packed_bytes() as u64);
        assert!(save_with_limit(&cur, &next, u64::MAX, &GO).is_err());
        assert_eq!(read_manifest(&cur).unwrap().frames.len(), 2);
        save(&cur, &next, &GO).unwrap();
        let back = load(&cur).unwrap();
        assert_eq!(back.iter().map(|f| (f.rgba()[0], f.delay_ms)).collect::<Vec<_>>(), [(10, 250), (10, 100), (42, 100)]);
        assert_eq!(back[0].packed_key(), back[1].packed_key());
        assert_eq!(first_frame(&cur).unwrap().rgba(), old.rgba());
        assert_eq!(pending_bytes(&cur, &next), 0);
        // 0바이트나 길이가 다른 파일은 다음 편집에서 다시 쓴다.
        fs::write(&file, b"").unwrap();
        assert_eq!(pending_bytes(&cur, std::slice::from_ref(&old)), old.packed_bytes() as u64);
        save(&cur, &[old.with_delay(60)], &GO).unwrap();
        let back = load(&cur).unwrap();
        assert_eq!(back[0].rgba()[0], 10);
        assert_eq!(back[0].delay_ms, 60);
        clear(&root);
    }

    #[test]
    fn locked_corruption_retries_and_failed_commit_keeps_repaired_pictures() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("repair");
        let cur = current(&root);
        let a = frame(10, 100);
        let b = frame(12, 120);
        let new = frame(55, 50);
        save(&cur, &[a.clone(), b.clone()], &GO).unwrap();
        let first = file_of(&cur, &a);
        let mut changed = a.packed().to_vec();
        changed[5] ^= 32;
        fs::write(&first, changed).unwrap();
        fs::remove_file(file_of(&cur, &b)).unwrap();
        let next = [a.with_delay(250), b.clone(), new.clone()];
        let lock = |path: &Path, mode| fs::File::options().read(true).share_mode(mode).open(path).unwrap();
        for share in [0, 1] {
            let _blocked = lock(&first, share);
            assert!(save(&cur, &next, &GO).is_err());
            assert_eq!(read_manifest(&cur).unwrap().frames[0].delay_ms, 100);
            assert!(!file_of(&cur, &new).exists());
        }
        let blocked = lock(&cur.join(MANIFEST), 1);
        assert!(save(&cur, &next, &GO).is_err());
        drop(blocked);
        assert!(!file_of(&cur, &new).exists());
        assert_eq!(load(&cur).unwrap().iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [100, 120]);
        save(&cur, &next, &GO).unwrap();
        adopt_leftover(&root).unwrap();
        let back = load(&root.join(&list(&root)[0].id)).unwrap();
        assert_eq!(back.iter().map(|f| f.rgba()[0]).collect::<Vec<_>>(), [10, 12, 55]);
        assert_eq!(back[0].delay_ms, 250);
        clear(&root);
    }

    #[test]
    fn last_byte_of_large_picture_is_checked_and_unchanged_file_is_not_rewritten() {
        let root = temp_root("large");
        let cur = current(&root);
        let mut x = 1u32;
        let pixels: Vec<u8> = (0..256 * 256 * 4)
            .map(|_| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                (x >> 24) as u8
            })
            .collect();
        let f = Frame::from_rgba(256, 256, &pixels, 100);
        let file = file_of(&cur, &f);
        assert!(f.packed_bytes() > 64 * 1024);
        save(&cur, std::slice::from_ref(&f), &GO).unwrap();
        let mut data = f.packed().to_vec();
        *data.last_mut().unwrap() ^= 1;
        fs::write(&file, data).unwrap();
        save(&cur, &[f.with_delay(200)], &GO).unwrap();
        assert_eq!(load(&cur).unwrap()[0].rgba(), pixels);
        let before = crate::export::media_version_at(&file).unwrap();
        save(&cur, &[f.with_delay(300)], &GO).unwrap();
        assert_eq!(crate::export::media_version_at(&file).unwrap(), before);
        clear(&root);
    }

    #[test]
    fn interrupted_first_save_needs_a_complete_list_and_every_picture() {
        for complete in [false, true] {
            let root = temp_root("first_save");
            let paths = leave_work(&root, 70);
            let cur = current(&root);
            fs::rename(cur.join(MANIFEST), cur.join(TEMP_LIST)).unwrap();
            if !complete {
                fs::remove_file(&paths[2]).unwrap();
            }
            let adopted = adopt_leftover(&root).unwrap();
            if complete {
                assert_eq!(colors(&root), [70]);
            } else {
                let Adoption::Damaged(dir) = adopted else { panic!("미완성 작업 보존 실패") };
                assert_eq!(fs::read_dir(dir.join("frames")).unwrap().count(), 2);
                assert!(list(&root).is_empty());
            }
            assert!(!holds_leftover(&cur));
            clear(&root);
        }
    }

    #[test]
    fn interrupted_copy_and_cleanup_keep_unrelated_folders_and_the_committed_list() {
        let root = temp_root("interrupted");
        let paths = leave_work(&root, 15);
        fs::write(current(&root).join(TEMP_LIST), b"{").unwrap();
        let stage = root.join(".copying-123-456");
        let trash = root.join(".removing-123-456-2");
        let keep = root.join(".damaged-123-456");
        let other = root.join(".copying-not-ours");
        for dir in [&stage, &trash, &keep, &other] {
            fs::create_dir_all(dir).unwrap();
            fs::copy(&paths[0], dir.join("test.lz4")).unwrap();
        }
        adopt_leftover(&root).unwrap();
        assert_eq!(colors(&root), [15]);
        assert!(!stage.exists() && !trash.exists());
        assert!(keep.exists() && other.exists());
        clear(&root);
    }

    #[test]
    fn damaged_copy_is_not_a_reason_to_drop_the_original_on_retry() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = temp_root("broken_copy");
        let paths = leave_work(&root, 60);
        let lock = fs::File::options().read(true).share_mode(1).open(&paths[0]).unwrap();
        adopt_leftover(&root).unwrap();
        let copy = root.join(&list(&root)[0].id);
        fs::write(copy.join("frames").join(paths[1].file_name().unwrap()), b"broken").unwrap();
        drop(lock);
        retry_leftover(&root, &GO).unwrap();
        assert_eq!(colors(&root), [60]);
        assert!(!current(&root).exists());
        assert!(
            fs::read_dir(&root).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".damaged-"))
        );
        clear(&root);
    }

    #[test]
    fn entry_names_cannot_escape_the_folder() {
        let root = PathBuf::from("r");
        for bad in ["", "current", "CURRENT", "current.", "current ", "..", "../x", "a\\b", "c:x", ".hidden"] {
            assert!(entry_dir(&root, bad).is_err(), "{bad}");
        }
        assert!(entry_dir(&root, "20261030-101500").is_ok());
    }
}
