//! 설정.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    // 일반
    pub always_on_top: bool,
    pub output_dir: String,
    pub file_name_rule: String,
    pub do_not_ask_discard_recording: bool,
    pub do_not_ask_gif_50fps: bool,
    pub delete_to_recycle_bin: bool,
    /// 켤 때 GitHub 릴리스에서 새 버전을 확인한다
    pub check_updates: bool,
    /// 편집 중인 작업을 자동으로 저장해 두고, 비정상 종료 뒤 켤 때 복구를 묻는다
    pub auto_recovery: bool,
    pub recent_files: Vec<String>,

    // 녹화
    pub fps: u32,
    pub capture_cursor: bool,
    pub cursor_highlight: bool,
    pub cursor_highlight_color: u32,
    pub cursor_click_fx: bool,
    pub left_click_color: u32,
    pub right_click_color: u32,
    pub skip_same_frame: bool,
    pub rec_global_snapshot_hotkey: bool,
    pub use_magnifier: bool,
    pub use_semi_transparency: bool,
    pub rec_toolbar_bottom: bool,
    pub rec_arrow_key_accel: bool,
    pub ignore_arrow_keys_while_recording: bool,
    pub goto_edit_after_recording: bool,
    pub size_presets: Vec<[u32; 2]>,
    pub saved_positions: Vec<Option<[i32; 4]>>,
    pub hotkey_record: String,
    pub hotkey_pause: String,
    pub hotkey_ctrl_prtsc: bool,
    /// 자동일 때도 마지막으로 직접 입력한 값은 보관한다.
    pub auto_edit_memory: bool,
    pub max_edit_memory_mb: u32,
    /// 녹화 중 MP4로 바로 저장
    pub rec_direct_save: bool,
    /// MP4는 기본으로 GPU부터 시험하고 사용할 수 없으면 CPU를 쓴다.
    pub mp4_gpu: bool,
    /// 편집용 압축 프레임을 쌓지 않고 파일만 만든다.
    pub rec_direct_only: bool,
    /// 바로 저장하는 MP4에 PC에서 나는 소리도 넣는다 (편집 창으로 가는 프레임에는 소리가 없다)
    pub rec_direct_save_audio: bool,
    pub rec_direct_save_quality: u8,
    pub rec_direct_save_open_folder: bool,
    /// 메모리 한도에 닿으면 편집용 프레임은 버리고 MP4 저장은 계속
    pub rec_direct_save_drop_frames: bool,
    pub rec_countdown_sec: u32,

    // 편집
    pub enable_undo: bool,
    pub frame_time_3digit: bool,
    pub jpg_export_quality: u8,
    pub thumb_size: String,

    // GIF
    pub gif_quality: u8,
    pub gif_dither: bool,
    pub gif_remove_similar_pixels: bool,
    pub gif_finite_loop: bool,
    pub gif_loop_count: u16,

    // WebP
    pub webp_quality: u8,
    pub webp_method: u8,
    pub webp_lossless: bool,
    pub webp_finite_loop: bool,
    pub webp_loop_count: u16,
    /// 아이폰 호환: 모든 프레임을 통째로(키프레임) 저장해 아이폰 사파리에서 깨지지 않게
    pub webp_iphone_compat: bool,

    // APNG
    pub apng_finite_loop: bool,
    pub apng_loop_count: u16,
    /// 최적화된 256색으로 저장 (끄면 24비트 전체 색)
    pub apng_256_colors: bool,

    // AVIF
    pub avif_quality: u8,

    // WebM / MP4
    pub webm_quality: u8,
    pub mp4_quality: u8,
    pub mp4_replace_transparent: bool,
    pub transparent_replace_color: u32,

    // 저장 시 파일 크기 줄이기
    pub fit_by_size: bool,
    pub fit_target_mb: u32,
    pub fit_allow_quality: bool,
    pub fit_allow_fps: bool,
    pub fit_allow_resize: bool,
    /// 용량에 맞추기가 내려가도 되는 가장 낮은 화질·FPS·이미지 크기(%)
    pub fit_min_quality: u8,
    pub fit_min_fps: u32,
    pub fit_min_resize: u32,
    pub limit_fps: bool,
    pub limit_fps_value: u32,
    pub skip_similar: bool,
    pub skip_similar_percent: u32,
    pub skip_similar_time_limit: bool,
    pub skip_similar_time_limit_ms: u32,
    pub resize_percent: u32,

    // 재생 진행 막대
    pub embed_progress: bool,
    pub embed_progress_color: u32,
    pub embed_progress_bg_color: u32,
    pub embed_progress_line_width: u32,
    pub embed_progress_min_sec: u32,

    // 프레임 줄이기 대화상자
    pub reduce_similarity: u32,
    pub reduce_tolerance: u32,
    pub reduce_time_limit: bool,
    pub reduce_time_limit_ms: u32,
    pub reduce_keep_speed: bool,
}

const OLD_EDIT_MEMORY_MB: u32 = 4096;

impl Settings {
    pub fn push_recent(&mut self, path: &str) {
        let p = path.trim();
        if p.is_empty() {
            return;
        }
        self.recent_files.retain(|x| !x.eq_ignore_ascii_case(p));
        self.recent_files.insert(0, p.to_string());
        self.recent_files.truncate(8);
    }
}

impl Default for Settings {
    fn default() -> Self {
        let pictures =
            dirs::picture_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from(".")).join("OpenCam");
        Settings {
            always_on_top: true,
            output_dir: pictures.to_string_lossy().into_owned(),
            file_name_rule: "opencam_%Y%m%d_%H%M%S".into(),
            do_not_ask_discard_recording: false,
            do_not_ask_gif_50fps: false,
            delete_to_recycle_bin: true,
            check_updates: true,
            auto_recovery: true,
            recent_files: vec![],

            fps: 60,
            capture_cursor: false,
            cursor_highlight: false,
            cursor_highlight_color: 0x00ffff, // BGR: 노랑
            cursor_click_fx: false,
            left_click_color: 0x0000ff,  // 빨강
            right_click_color: 0xff0000, // 파랑
            skip_same_frame: true,
            rec_global_snapshot_hotkey: false,
            use_magnifier: true,
            use_semi_transparency: true,
            rec_toolbar_bottom: false,
            rec_arrow_key_accel: true,
            ignore_arrow_keys_while_recording: false,
            goto_edit_after_recording: false,
            size_presets: vec![
                [320, 240],
                [400, 300],
                [480, 360],
                [640, 360],
                [640, 480],
                [800, 450],
                [800, 600],
                [1024, 576],
                [1280, 720],
            ],
            saved_positions: vec![None; 4],
            hotkey_record: "F2".into(),
            hotkey_pause: "F3".into(),
            hotkey_ctrl_prtsc: false,
            auto_edit_memory: true,
            max_edit_memory_mb: OLD_EDIT_MEMORY_MB,
            rec_direct_save: false,
            mp4_gpu: true,
            rec_direct_only: false,
            rec_direct_save_audio: false,
            rec_direct_save_quality: 90,
            rec_direct_save_open_folder: true,
            rec_direct_save_drop_frames: true,
            rec_countdown_sec: 0,

            enable_undo: true,
            frame_time_3digit: false,
            jpg_export_quality: 90,
            thumb_size: "medium".into(),

            gif_quality: 80,
            // 켜면 같은 화질에서 GIF가 커진다(가까운 색 고르기가 더 낫다, TODO.md).
            gif_dither: false,
            gif_remove_similar_pixels: true,
            gif_finite_loop: false,
            gif_loop_count: 1,

            webp_quality: 80,
            webp_method: 4,
            webp_lossless: false,
            webp_finite_loop: false,
            webp_loop_count: 1,
            webp_iphone_compat: true,

            apng_finite_loop: false,
            apng_loop_count: 1,
            apng_256_colors: true,

            avif_quality: 80,

            webm_quality: 80,
            mp4_quality: 80,
            mp4_replace_transparent: false,
            transparent_replace_color: 0xffffff,

            fit_by_size: false,
            fit_target_mb: 20,
            fit_allow_quality: true,
            fit_allow_fps: true,
            fit_allow_resize: true,
            fit_min_quality: 25,
            fit_min_fps: 10,
            fit_min_resize: 25,
            limit_fps: false,
            limit_fps_value: 20,
            skip_similar: false,
            skip_similar_percent: 20,
            skip_similar_time_limit: true,
            skip_similar_time_limit_ms: 100,
            resize_percent: 100,

            embed_progress: false,
            embed_progress_color: 0x0000ff,
            embed_progress_bg_color: 0x404040,
            embed_progress_line_width: 3,
            embed_progress_min_sec: 0,

            reduce_similarity: 20,
            reduce_tolerance: 20,
            reduce_time_limit: true,
            reduce_time_limit_ms: 100,
            reduce_keep_speed: true,
        }
    }
}

fn settings_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("OpenCam").join("settings.json")
}

/// 앱 시작과 설정 가져오기에서 예전 설정을 똑같이 해석한다.
pub fn from_json(text: &str) -> serde_json::Result<Settings> {
    let value: serde_json::Value = serde_json::from_str(text)?;
    let legacy = value.get("autoEditMemory").is_none();
    let mut s: Settings = serde_json::from_value(value)?;
    // 예전 설정을 읽은 뒤 MP4만 켰을 때 소리까지 켜지지 않도록 한다.
    s.rec_direct_save_audio &= s.rec_direct_save;
    // 이전 기본값은 자동으로 전환하고, 기본값과 다르게 저장한 한도는 직접 입력으로 유지한다.
    if legacy {
        s.auto_edit_memory = s.max_edit_memory_mb == OLD_EDIT_MEMORY_MB;
    }
    Ok(s)
}

pub fn load() -> Settings {
    std::fs::read_to_string(settings_path()).ok().and_then(|s| from_json(&s).ok()).unwrap_or_default()
}

pub fn save(s: &Settings) -> anyhow::Result<()> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let p = settings_path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // 옆에 다 쓴 뒤 바꿔 넣는다. 바로 덮어쓰면 쓰는 도중에 프로그램이 꺼졌을 때 반쯤 쓴 파일이 남아
    // 다음에 켤 때 모든 설정이 기본값으로 돌아갔다. 동시 호출이 겹치지 않게 고유한 임시 이름을 쓴다.
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = p.with_file_name(format!("settings.{}.{seq}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_string_pretty(s)?)?;
    for i in 0..5 {
        match std::fs::rename(&tmp, &p) {
            Ok(()) => return Ok(()),
            Err(_) if i < 4 => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_and_upgraded_settings_choose_memory_and_gpu_without_enabling_recording() {
        for s in [Settings::default(), from_json("{}").unwrap(), from_json(r#"{"maxEditMemoryMb":4096}"#).unwrap()] {
            assert!(s.auto_edit_memory && s.mp4_gpu);
            assert!(!s.rec_direct_save && !s.rec_direct_save_audio && !s.rec_direct_only);
        }
        let old = from_json(r#"{"maxEditMemoryMb":1536,"mp4Gpu":false,"recDirectSave":true}"#).unwrap();
        assert_eq!(old.max_edit_memory_mb, 1536);
        assert!(!old.auto_edit_memory && !old.mp4_gpu && old.rec_direct_save);
    }

    #[test]
    fn explicit_modes_survive_saving_and_importing_settings() {
        for (auto, mb) in [(false, 4096), (true, 1536)] {
            let s = Settings { auto_edit_memory: auto, max_edit_memory_mb: mb, mp4_gpu: false, ..Settings::default() };
            let copy = from_json(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!((copy.auto_edit_memory, copy.max_edit_memory_mb), (auto, mb));
            assert!(!copy.mp4_gpu);
        }
    }

    #[test]
    fn old_recording_limits_are_ignored_without_losing_other_settings() {
        let old = r#"{"maxRecSec":60,"recNoTimeLimit":false,"recDirectSaveNoTimeLimit":false,
                      "mp4UnlimitedByDefault":true,"fps":30,"recDirectSave":true,"recCountdownSec":3}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(s.fps, 30);
        assert!(s.rec_direct_save && s.rec_direct_save_drop_frames && !s.rec_direct_only);
        assert_eq!(s.rec_countdown_sec, 3);
        let saved = serde_json::to_value(s).unwrap();
        for key in ["maxRecSec", "recNoTimeLimit", "recDirectSaveNoTimeLimit", "mp4UnlimitedByDefault", "timerSec"] {
            assert!(saved.get(key).is_none());
        }
    }

    #[test]
    fn recent_files_dedup_and_cap() {
        let mut s = Settings::default();
        for i in 0..10 {
            s.push_recent(&format!(r"C:\out\file_{i}.gif"));
        }
        assert_eq!(s.recent_files.len(), 8);
        assert_eq!(s.recent_files[0], r"C:\out\file_9.gif");
        s.push_recent(r"c:\out\FILE_5.gif");
        assert_eq!(s.recent_files.len(), 8);
        assert_eq!(s.recent_files[0], r"c:\out\FILE_5.gif");
        s.push_recent("   ");
        assert_eq!(s.recent_files.len(), 8);
    }
}
