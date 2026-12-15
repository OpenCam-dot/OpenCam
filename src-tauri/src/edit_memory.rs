//! 녹화·불러오기·확대를 시작할 때 이번 작업의 편집용 메모리 한도를 한 번 정한다.

use crate::settings::Settings;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const MIB: u64 = 1024 * 1024;

fn suggested_mb(total: u64, available: u64) -> u32 {
    // 다른 앱이 메모리를 많이 쓰고 있으면 남은 양의 절반까지만 잡는다.
    let bytes = (total / 8).min(available / 2);
    (bytes / MIB).clamp(64, 65536) as u32
}

pub fn automatic_mb() -> u32 {
    let mut state = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut state) }.is_ok() {
        suggested_mb(state.ullTotalPhys, state.ullAvailPhys)
    } else {
        // Windows에서 메모리 정보를 받지 못해도 녹화할 수 있게 한다.
        1024
    }
}

pub fn limit_bytes(settings: &Settings) -> usize {
    let mb = if settings.auto_edit_memory { automatic_mb() } else { settings.max_edit_memory_mb.clamp(64, 65536) };
    mb as usize * MIB as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_limit_uses_physical_memory_and_current_headroom() {
        let gib = 1024 * MIB;
        for gb in [8, 16, 32, 64] {
            assert_eq!(suggested_mb(gb * gib, gb * gib / 2), gb as u32 * 128);
        }
        assert_eq!(suggested_mb(16 * gib, 2 * gib), 1024);
        assert_eq!(suggested_mb(32 * gib, 1025 * MIB), 512);
        assert_eq!(suggested_mb(8 * gib, 0), 64);
        assert_eq!(suggested_mb(u64::MAX, u64::MAX), 65536);
    }

    #[test]
    fn manual_limit_is_independent_of_available_memory() {
        let mut s = Settings { auto_edit_memory: false, max_edit_memory_mb: 768, ..Settings::default() };
        assert_eq!(limit_bytes(&s), 768 * MIB as usize);
        s.max_edit_memory_mb = 0;
        assert_eq!(limit_bytes(&s), 64 * MIB as usize);
        s.auto_edit_memory = true;
        assert!((64..=65536).contains(&(limit_bytes(&s) / MIB as usize)));
    }
}
