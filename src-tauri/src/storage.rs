//! 저장 폴더가 있는 드라이브에서 실제로 쓸 수 있는 공간을 확인한다.

use parking_lot::Mutex;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

const MIB: u64 = 1024 * 1024;

pub fn free_space(dir: &Path) -> Option<u64> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::HSTRING;
    // 아직 저장 폴더가 없으면 가장 가까운 상위 폴더에서 확인한다.
    let mut p = dir;
    while !p.as_os_str().is_empty() && !p.exists() {
        p = p.parent()?;
    }
    let p = if p.as_os_str().is_empty() { Path::new(".") } else { p };
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(p.as_os_str()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Warning {
    pub urgent: bool,
    pub message: String,
}

/// 소리를 합칠 때 원본을 남긴 채 완성 파일을 하나 더 만든다.
/// 실제로 남은 양과 마무리에 쓸 예상량을 구별해서 안내한다.
fn warning(free: u64, reserve: u64) -> Option<Warning> {
    let left = free.saturating_sub(reserve);
    if left >= 1024 * MIB {
        return None;
    }
    let urgent = left < 256 * MIB;
    let amount = if left < MIB { "1MB 미만".into() } else { format!("{}MB", left / MIB) };
    let message = if reserve > 0 && free <= reserve {
        "공간 부족 · 소리를 합치려면 저장 공간을 확보해 주세요".into()
    } else {
        let note = if reserve > 0 { "소리 합칠 공간 제외, 약 " } else { "" };
        let title = if urgent { "저장 공간 매우 부족" } else { "저장 공간 주의" };
        format!("{title} · {note}{amount} 남음")
    };
    Some(Warning { urgent, message })
}

pub struct MuxFiles {
    pub video: PathBuf,
    pub audio: PathBuf,
}

impl MuxFiles {
    fn bytes(&self) -> u64 {
        let size = |p: &Path| p.metadata().map(|m| m.len()).unwrap_or(0);
        size(&self.video).saturating_add(size(&self.audio))
    }
}

pub fn check(dir: &Path, with_audio: Option<&MuxFiles>) -> Option<Warning> {
    warning(free_space(dir)?, with_audio.map_or(0, MuxFiles::bytes))
}

/// 네트워크 드라이브의 응답이 늦어도 화면과 녹화가 기다리지 않는다.
/// 감시가 끝나면 송신자가 없어져 기다리던 스레드도 바로 깨어난다.
pub struct Watch {
    latest: Arc<Mutex<Option<Warning>>>,
    _stop: mpsc::Sender<()>,
}

impl Watch {
    pub fn start(dir: PathBuf, with_audio: Option<MuxFiles>) -> Option<Self> {
        let (stop, rx) = mpsc::channel();
        let latest = Arc::new(Mutex::new(None));
        let out = latest.clone();
        std::thread::Builder::new()
            .name("opencam-space".into())
            .spawn(move || {
                loop {
                    let value = check(&dir, with_audio.as_ref());
                    *out.lock() = value;
                    if rx.recv_timeout(Duration::from_secs(2)) != Err(mpsc::RecvTimeoutError::Timeout) {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { latest, _stop: stop })
    }

    pub fn current(&self) -> Option<Warning> {
        self.latest.lock().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_reserve_room_for_muxing_and_never_wrap() {
        assert!(warning(1024 * MIB, 0).is_none());
        assert!(warning(3024 * MIB, 2000 * MIB).is_none());
        let low = warning(3023 * MIB, 2000 * MIB).unwrap();
        assert!(!low.urgent && low.message.contains("1023MB") && low.message.contains("소리"));
        assert!(!warning(256 * MIB, 0).unwrap().urgent);
        assert!(warning(255 * MIB, 0).unwrap().urgent);
        assert!(warning(0, 0).unwrap().urgent);
        assert!(warning(MIB, u64::MAX).unwrap().message.contains("확보"));
    }

    #[test]
    fn mux_estimate_follows_both_files_while_open() -> std::io::Result<()> {
        use std::fs::{self, File};
        let dir = std::env::temp_dir().join(format!("opencam_mux_space_{}", std::process::id()));
        fs::create_dir(&dir)?;
        let files = MuxFiles { video: dir.join("녹화.1.mp4"), audio: dir.join(".opencam-2-3.audio.tmp") };
        let old = files.video.with_extension("audio.tmp");
        fs::write(&old, b"unrelated")?;
        let v = File::create_new(&files.video)?;
        v.set_len(1024)?;
        assert_eq!(files.bytes(), 1024);
        let a = File::create_new(&files.audio)?;
        a.set_len(256)?;
        let free = 1024 * MIB + 1280;
        assert_eq!(files.bytes(), 1280);
        assert!(warning(free, files.bytes()).is_none());
        a.set_len(512)?;
        v.set_len(2048)?;
        assert_eq!(files.bytes(), 2560);
        assert!(warning(free, files.bytes()).is_some());
        drop((a, v));
        fs::remove_file(old)?;
        fs::remove_file(files.audio)?;
        fs::remove_file(files.video)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn missing_subdirectory_uses_parent_volume() {
        let dir = std::env::temp_dir().join(format!("opencam_unused_dir_{}", std::process::id()));
        assert!(free_space(&dir).is_some());
    }
}
