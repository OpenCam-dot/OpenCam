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
    pub max_rec_sec: u32,
    pub rec_no_time_limit: bool,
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
    pub max_edit_memory_mb: u32,
    /// 녹화 중 MP4로 바로 저장
    pub rec_direct_save: bool,
    /// MP4 인코더는 사용자가 선택하면 GPU부터 시험한다.
    pub mp4_gpu: bool,
    /// 편집용 압축 프레임을 쌓지 않고 파일만 만든다.
    pub rec_direct_only: bool,
    /// 바로 저장하는 MP4에 PC에서 나는 소리도 넣는다 (편집 창으로 가는 프레임에는 소리가 없다)
    pub rec_direct_save_audio: bool,
    pub rec_direct_save_quality: u8,
    pub rec_direct_save_open_folder: bool,
    /// 메모리 한도에 닿으면 편집용 프레임은 버리고 MP4 저장은 계속
    pub rec_direct_save_drop_frames: bool,
    pub rec_direct_save_no_time_limit: bool,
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

impl Settings {
    /// MP4로 바로 저장할 때만 일반 녹화의 시간 제한을 따로 풀 수 있다.
    pub fn recording_limit_ms(&self, direct: bool) -> Option<u64> {
        let unlimited = self.rec_no_time_limit || (direct && self.rec_direct_save_no_time_limit);
        (!unlimited).then(|| u64::from(self.max_rec_sec.clamp(1, 3600)) * 1000)
    }

    /// 편집 메모리 한도 (바이트). 너무 작게 적어도 64MB는 쓴다.
    pub fn max_edit_bytes(&self) -> usize {
        self.max_edit_memory_mb.max(64) as usize * 1024 * 1024
    }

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
            max_rec_sec: 60,
            rec_no_time_limit: false,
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
            max_edit_memory_mb: 4096,
            rec_direct_save: false,
            mp4_gpu: false,
            rec_direct_only: false,
            rec_direct_save_audio: false,
            rec_direct_save_quality: 90,
            rec_direct_save_open_folder: true,
            rec_direct_save_drop_frames: true,
            rec_direct_save_no_time_limit: true,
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

// 예전 앱은 사용자가 건드리지 않아도 60초와 MP4 제한 켜짐을 파일에 썼다.
// 파일에만 표시를 남겨, 새 버전에서 직접 선택한 60초는 다음 실행에도 그대로 둔다.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedSettings {
    #[serde(default)]
    mp4_unlimited_by_default: bool,
    #[serde(flatten)]
    settings: Settings,
}

fn decode(text: &str) -> serde_json::Result<Settings> {
    let SavedSettings { mut settings, mp4_unlimited_by_default } = serde_json::from_str(text)?;
    if !mp4_unlimited_by_default && settings.max_rec_sec == 60 {
        settings.rec_direct_save_no_time_limit = true;
    }
    Ok(settings)
}

fn encode(settings: &Settings) -> serde_json::Result<String> {
    serde_json::to_string_pretty(&SavedSettings { mp4_unlimited_by_default: true, settings: settings.clone() })
}

pub fn load() -> Settings {
    std::fs::read_to_string(settings_path()).ok().and_then(|s| decode(&s).ok()).unwrap_or_default()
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
    std::fs::write(&tmp, encode(s)?)?;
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
    fn mp4_default_and_saved_time_limits() {
        for s in [
            Settings::default(),
            decode("{}").unwrap(),
            decode(r#"{"maxRecSec":60,"recDirectSaveNoTimeLimit":false}"#).unwrap(),
        ] {
            assert_eq!(s.recording_limit_ms(true), None);
            assert_eq!(s.recording_limit_ms(false), Some(60_000));
            assert!(!s.rec_direct_only && !s.rec_direct_save && s.rec_direct_save_drop_frames);
        }
        let mut s = decode(r#"{"maxRecSec":3600,"recDirectSaveNoTimeLimit":false,"fps":30}"#).unwrap();
        assert_eq!(s.recording_limit_ms(true), Some(3_600_000));
        assert_eq!(s.fps, 30);
        s.max_rec_sec = 60;
        let saved = encode(&s).unwrap();
        assert_eq!(decode(&saved).unwrap().recording_limit_ms(true), Some(60_000));
        // 설정 화면 및 이전 버전에서 보던 필드도 그대로다.
        assert_eq!(serde_json::from_str::<Settings>(&saved).unwrap().fps, 30);
        s.rec_no_time_limit = true;
        assert_eq!(s.recording_limit_ms(false), None);
        assert_eq!(s.recording_limit_ms(true), None);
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
