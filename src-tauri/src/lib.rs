//! OpenCam 본체: 창 두 개(녹화 틀 "recorder", 편집 "main")와 화면에서 부르는 명령들.

mod audio;
mod capture;
mod collage;
mod edit_memory;
mod effects;
#[cfg(test)]
mod e2e_tests;
mod export;
mod file_actions;
mod filters;
mod frame;
mod gpu_blur;
mod h264;
mod import;
mod legacy_notices;
mod magnifier;
mod project;
mod recorder;
mod recovery;
mod settings;
mod simd;
mod storage;
mod superres;
mod window_picker;

use capture::{CursorOptions, Rect};
use effects::{Anim, Filter, Overlay, TransitionKind, ZoomFx};
use export::ExportOptions;
use parking_lot::Mutex;
use project::{FrameInfo, Project, ReduceMode, Rotate, SummaryOptions, SummaryPreview};
use recorder::{RecStatus, RecordOptions, Recorder};
use serde::{Deserialize, Serialize};
use settings::Settings;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

struct AppState {
    settings: Mutex<Settings>,
    project: Mutex<Project>,
    append_busy: AtomicBool,
    recorder: Mutex<Option<Recorder>>,
    /// 끝난 녹화를 마무리하는 중 (파일 정리부터 편집 창으로 넘어갈 때까지). 그동안은 새 녹화를 시작하지 않는다.
    finishing: AtomicBool,
    preparing: Mutex<Preparation>,
    // 녹화 틀을 닫거나 준비를 취소하기 전에 보낸 시작 명령을 구별한다.
    start_epoch: AtomicU32,
    /// 녹화 틀 창 안에서 뚫린 구멍의 위치 (물리 픽셀, 창 왼쪽 위 기준)
    hole: Mutex<Rect>,
    full_capture: Mutex<Option<Rect>>,
    /// 등록된 단축키 (녹화/정지, 일시정지)
    hotkeys: Mutex<(Option<Shortcut>, Option<Shortcut>)>,
    ctrl_prtsc_hotkey: Mutex<Option<Shortcut>>,
    /// 시작할 때 생긴 문제(단축키 등록 실패 등). 녹화 틀이 뜨면 한 번 보여 준다.
    startup_notice: Mutex<Option<String>>,
    snapshot_hotkey: Mutex<bool>,
    /// 작업 자동 저장 파일을 쓰는 동안 잡는다. true면 프로그램을 끝내는 중이라 더 쓰지 않는다.
    recovery_io: Mutex<bool>,
    /// 쓰고 있는 자동 저장을 그만두라는 신호. 끝내기·녹화 틀로 돌아가기가 큰 저장을 끝까지 기다리지 않게 한다.
    recovery_stop: std::sync::atomic::AtomicBool,
}

impl AppState {
    fn new(settings: Settings) -> Self {
        let mut project = Project::default();
        project.undo_enabled = settings.enable_undo;
        Self {
            project: Mutex::new(project),
            append_busy: AtomicBool::new(false),
            settings: Mutex::new(settings),
            recorder: Mutex::new(None),
            finishing: AtomicBool::new(false),
            preparing: Mutex::default(),
            start_epoch: AtomicU32::new(0),
            hole: Mutex::new(Rect { x: 0, y: 0, w: 0, h: 0 }),
            full_capture: Mutex::new(None),
            hotkeys: Mutex::new((None, None)),
            ctrl_prtsc_hotkey: Mutex::new(None),
            startup_notice: Mutex::new(None),
            snapshot_hotkey: Mutex::new(false),
            recovery_io: Mutex::new(false),
            recovery_stop: AtomicBool::new(false),
        }
    }
}

type CmdResult<T> = Result<T, String>;

/// 오류·취소로 끝나도 붙이기 처리 중 표시를 푼다. 프로젝트 잠금은 기다리는 동안 잡지 않는다.
struct AppendPermit<'a>(&'a AtomicBool);

impl<'a> AppendPermit<'a> {
    fn acquire(busy: &'a AtomicBool) -> CmdResult<Self> {
        busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map_err(|_| "파일을 붙이는 중입니다. 끝난 뒤 다시 해 주세요".to_string())?;
        Ok(Self(busy))
    }
}

impl Drop for AppendPermit<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn check_append_generation(started: u64, current: u64) -> CmdResult<()> {
    if started == current {
        Ok(())
    } else {
        Err("붙이는 동안 다른 작업으로 바뀌어 붙이지 않았습니다".into())
    }
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn recorder_window(app: &AppHandle) -> CmdResult<WebviewWindow> {
    app.get_webview_window("recorder").ok_or_else(|| "녹화 창이 없습니다".into())
}

// ---------- 녹화 틀 ----------

/// 화면 좌표로 본 녹화 영역 (창 위치 + 구멍 위치)
fn capture_rect(app: &AppHandle) -> CmdResult<Rect> {
    if let Some(full) = *app.state::<AppState>().full_capture.lock() {
        return Ok(full);
    }
    let w = recorder_window(app)?;
    let pos = w.inner_position().map_err(err)?;
    let hole = *app.state::<AppState>().hole.lock();
    if hole.w < 1 || hole.h < 1 {
        return Err("녹화 영역 크기가 0입니다".into());
    }
    Ok(Rect { x: pos.x + hole.x, y: pos.y + hole.y, ..hole })
}

/// 최소화한 녹화 틀을 원래 자리로 되살린다. 최소화한 동안에는 녹화할 자리를 알 수 없고 안내도 보이지 않는다.
/// 녹화하려는 창의 초점은 빼앗지 않고, 숨겨 둔 틀은 띄우지 않는다.
fn restore_recorder(app: &AppHandle) -> CmdResult<()> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNOACTIVATE, ShowWindow};
    let w = recorder_window(app)?;
    if w.is_visible().map_err(err)? && w.is_minimized().map_err(err)? {
        let hwnd = HWND(w.hwnd().map_err(err)?.0);
        // 반환값은 성공 여부가 아니라 앞서 보였는지다.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    }
    Ok(())
}

/// 녹화 틀을 최소화하거나 되살릴 때의 움직임을 끈다. 틀이 녹화 영역 위를 지나가며 영상에 찍힌다.
fn disable_transitions(w: &WebviewWindow) -> CmdResult<()> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
    let hwnd = HWND(w.hwnd().map_err(err)?.0);
    let on = 1i32; // Win32 BOOL
    unsafe { DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, (&raw const on).cast(), 4) }.map_err(err)
}

/// 창에 구멍을 뚫는다. 구멍 부분은 마우스 클릭도 아래 창으로 그대로 넘어간다.
#[cfg(windows)]
/// keep: 창에서 남길 부분(툴바, 틀). 비어 있으면 창 전체를 남긴다.
/// above: 구멍 위에 겹쳐도 남길 부분 (녹화 영역 위에 띄운 툴바).
fn apply_hole(w: &WebviewWindow, hole: Rect, keep: &[Rect], above: &[Rect]) -> CmdResult<()> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, RGN_DIFF, RGN_OR, SetWindowRgn};
    let hwnd = HWND(w.hwnd().map_err(err)?.0);
    // 창 테두리(비클라이언트) 두께만큼 구멍을 옮긴다. 테두리 없는 창이면 0.
    let inner = w.inner_position().map_err(err)?;
    let outer = w.outer_position().map_err(err)?;
    let (ox, oy) = (inner.x - outer.x, inner.y - outer.y);
    unsafe {
        let all = if keep.is_empty() {
            CreateRectRgn(0, 0, 30000, 30000)
        } else {
            // 틀이 툴바보다 좁으면 창 오른쪽에 남는 곳이 생긴다. 그곳도 잘라내 아래가 보이고 클릭되게 한다.
            let all = CreateRectRgn(0, 0, 0, 0);
            for r in keep {
                let part = CreateRectRgn(ox + r.x, oy + r.y, ox + r.x + r.w, oy + r.y + r.h);
                CombineRgn(Some(all), Some(all), Some(part), RGN_OR);
                let _ = DeleteObject(part.into());
            }
            all
        };
        let hole_rgn = CreateRectRgn(ox + hole.x, oy + hole.y, ox + hole.x + hole.w, oy + hole.y + hole.h);
        CombineRgn(Some(all), Some(all), Some(hole_rgn), RGN_DIFF);
        let _ = DeleteObject(hole_rgn.into());
        for r in above {
            let part = CreateRectRgn(ox + r.x, oy + r.y, ox + r.x + r.w, oy + r.y + r.h);
            CombineRgn(Some(all), Some(all), Some(part), RGN_OR);
            let _ = DeleteObject(part.into());
        }
        // 성공하면 영역은 시스템 것이 되므로 지우지 않는다
        if SetWindowRgn(hwnd, Some(all), true) == 0 {
            let _ = DeleteObject(all.into());
        }
    }
    Ok(())
}

#[tauri::command]
fn set_hole(
    app: AppHandle,
    state: State<AppState>,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    keep: Option<Vec<Rect>>,
    above: Option<Vec<Rect>>,
) -> CmdResult<()> {
    let hole = Rect { x, y, w: w.max(1), h: h.max(1) };
    *state.hole.lock() = hole;
    apply_hole(&recorder_window(&app)?, hole, &keep.unwrap_or_default(), &above.unwrap_or_default())
}

#[tauri::command]
fn monitors() -> CmdResult<Vec<Rect>> {
    capture::monitors().map_err(err)
}

/// OS가 크기 조절 드래그를 처리하는 동안에도 마우스 버튼의 현재 상태를 확인한다.
#[tauri::command]
fn resize_mouse_down(window: WebviewWindow) -> CmdResult<bool> {
    if window.label() != "recorder" { return Err("녹화 창에서만 사용할 수 있습니다".into()); }
    Ok(magnifier::primary_button_down())
}

/// 시작할 때 생긴 문제를 한 번 꺼내 간다 (녹화 틀이 뜰 때 알림으로 보여 준다)
#[tauri::command]
fn take_startup_notice(state: State<AppState>) -> Option<String> {
    state.startup_notice.lock().take()
}

/// 녹화 틀 크기 조절을 시작할 때 부른다. 주 마우스 버튼을 떼면 돋보기가 스스로 닫힌다.
#[tauri::command]
fn start_magnifier(window: WebviewWindow, scale: f64) -> CmdResult<()> {
    if window.label() != "recorder" { return Err("녹화 창에서만 사용할 수 있습니다".into()); }
    magnifier::start(scale);
    Ok(())
}

#[tauri::command]
fn get_full_capture(state: State<AppState>) -> Option<Rect> {
    *state.full_capture.lock()
}

#[tauri::command]
fn set_full_capture(app: AppHandle, window: WebviewWindow, state: State<AppState>, monitor: Option<Rect>) -> CmdResult<()> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowDisplayAffinity, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};
    if window.label() != "recorder" { return Err("녹화 창에서만 전체 화면을 설정할 수 있습니다".into()); }
    let recording = state.recorder.lock();
    if recording.is_some() { return Err("녹화 중에는 영역을 변경할 수 없습니다".into()); }
    if let Some(r) = monitor {
        if !capture::monitors().map_err(err)?.contains(&r) { return Err("선택한 모니터를 찾을 수 없습니다".into()); }
    }
    let hwnd = HWND(recorder_window(&app)?.hwnd().map_err(err)?.0);
    unsafe {
        let previous = if state.full_capture.lock().is_some() { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        let affinity = if monitor.is_some() { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        SetWindowDisplayAffinity(hwnd, affinity).map_err(err)?;
        let mut actual = 0u32;
        if let Err(e) = GetWindowDisplayAffinity(hwnd, &mut actual) {
            let _ = SetWindowDisplayAffinity(hwnd, previous);
            return Err(format!("캡처 제외 상태 확인 실패: {e}"));
        }
        if actual != affinity.0 {
            let _ = SetWindowDisplayAffinity(hwnd, previous);
            return Err("이 Windows에서는 녹화 틀을 캡처에서 제외할 수 없습니다".into());
        }
    }
    *state.full_capture.lock() = monitor;
    Ok(())
}

/// 녹화 틀 창을 캡처에서 빼거나 다시 넣는다. 창에 맞추기에서 툴바가 녹화 영역 위에 떠 있을 때
/// 툴바가 같이 찍히지 않게 쓴다. 전체 화면은 set_full_capture가 따로 맡는다.
#[tauri::command]
fn set_capture_excluded(app: AppHandle, window: WebviewWindow, state: State<AppState>, excluded: bool) -> CmdResult<()> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowDisplayAffinity, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE};
    if window.label() != "recorder" { return Err("녹화 창에서만 사용할 수 있습니다".into()); }
    if state.recorder.lock().is_some() { return Err("녹화 중에는 바꿀 수 없습니다".into()); }
    if state.full_capture.lock().is_some() { return Ok(()); }
    let hwnd = HWND(recorder_window(&app)?.hwnd().map_err(err)?.0);
    let affinity = if excluded { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    unsafe {
        SetWindowDisplayAffinity(hwnd, affinity).map_err(err)?;
        let mut actual = 0u32;
        GetWindowDisplayAffinity(hwnd, &mut actual).map_err(|e| format!("캡처 제외 상태 확인 실패: {e}"))?;
        if actual != affinity.0 {
            return Err("이 Windows에서는 녹화 틀을 캡처에서 제외할 수 없습니다".into());
        }
    }
    Ok(())
}

#[tauri::command]
fn capture_windows() -> CmdResult<Vec<window_picker::CaptureWindow>> {
    window_picker::list()
}

#[tauri::command]
fn capture_window_bounds(id: String, pid: u32) -> CmdResult<window_picker::SelectedWindow> {
    window_picker::select(&id, pid)
}

fn virtual_desktop() -> CmdResult<Rect> {
    let monitors = capture::monitors().map_err(err)?;
    let first = monitors.first().ok_or("모니터를 찾을 수 없습니다")?;
    let (mut x1, mut y1) = (i64::from(first.x), i64::from(first.y));
    let (mut x2, mut y2) = (x1 + i64::from(first.w), y1 + i64::from(first.h));
    for m in &monitors[1..] {
        x1 = x1.min(i64::from(m.x));
        y1 = y1.min(i64::from(m.y));
        x2 = x2.max(i64::from(m.x) + i64::from(m.w));
        y2 = y2.max(i64::from(m.y) + i64::from(m.h));
    }
    let cv = |n: i64| i32::try_from(n).map_err(|_| "화면 크기가 너무 큽니다".to_string());
    Ok(Rect { x: cv(x1)?, y: cv(y1)?, w: cv(x2 - x1)?, h: cv(y2 - y1)? })
}

#[tauri::command]
fn begin_area_selection(app: AppHandle, window: WebviewWindow, state: State<AppState>) -> CmdResult<()> {
    if window.label() != "recorder" { return Err("녹화 창에서만 영역을 선택할 수 있습니다".into()); }
    if state.recorder.lock().is_some() { return Err("녹화 중에는 영역을 선택할 수 없습니다".into()); }
    // 녹화를 마무리하는 동안(MP4 마무리 1~3초)에도 막는다. 이때 선택 창을 띄우면 곧 편집 창이 뜨면서
    // 화면 전체를 덮는 투명한 선택 창이 남을 수 있다.
    if state.finishing.load(Ordering::SeqCst) { return Err("녹화를 마무리하는 중입니다. 잠시 뒤에 다시 해 주세요".into()); }
    let r = virtual_desktop()?;
    let selector = app.get_webview_window("selector").ok_or("영역 선택 창이 없습니다")?;
    let recorder = recorder_window(&app)?;
    let run = || -> CmdResult<()> {
        selector.set_position(tauri::PhysicalPosition::new(r.x, r.y)).map_err(err)?;
        selector.set_size(tauri::PhysicalSize::new(r.w as u32, r.h as u32)).map_err(err)?;
        let pos = selector.inner_position().map_err(err)?;
        let size = selector.inner_size().map_err(err)?;
        if pos.x != r.x || pos.y != r.y || size.width != r.w as u32 || size.height != r.h as u32 {
            return Err("화면 전체에 선택 창을 표시할 수 없습니다. 모니터 배치와 배율을 확인하세요".into());
        }
        recorder.hide().map_err(err)?;
        selector.show().map_err(err)?;
        selector.set_focus().map_err(err)?;
        Ok(())
    };
    if let Err(e) = run() {
        let _ = selector.hide();
        let _ = recorder.show();
        let _ = recorder.set_focus();
        return Err(e);
    }
    Ok(())
}

fn restore_after_area(app: &AppHandle, rect: Option<Rect>) {
    if let Some(selector) = app.get_webview_window("selector") { let _ = selector.hide(); }
    if let Ok(recorder) = recorder_window(app) {
        let _ = recorder.show();
        let _ = recorder.set_focus();
        if let Some(r) = rect { let _ = recorder.emit("area-selected", r); }
    }
}

fn area_inside_desktop(r: Rect, screen: Rect) -> bool {
    r.w >= 16 && r.h >= 16
        && i64::from(r.x) >= i64::from(screen.x) && i64::from(r.y) >= i64::from(screen.y)
        && i64::from(r.x) + i64::from(r.w) <= i64::from(screen.x) + i64::from(screen.w)
        && i64::from(r.y) + i64::from(r.h) <= i64::from(screen.y) + i64::from(screen.h)
}

/// 영역이 모니터들로 빈틈없이 덮이는지. 크기가 다른 모니터를 나란히 두면 전체 사각형 안에도
/// 화면이 없는 구석이 생기고, 그곳은 검게 녹화된다. 모니터끼리는 겹치지 않으므로(복제 화면은 같은 사각형)
/// 겹친 넓이의 합이 영역 넓이와 같으면 다 덮인 것이다.
fn area_on_monitors(r: Rect, monitors: &[Rect]) -> bool {
    let (rx1, ry1) = (i64::from(r.x), i64::from(r.y));
    let (rx2, ry2) = (rx1 + i64::from(r.w), ry1 + i64::from(r.h));
    let mut seen: Vec<Rect> = vec![];
    let mut covered = 0i64;
    for m in monitors {
        if seen.contains(m) { continue; }
        seen.push(*m);
        let w = (rx2.min(i64::from(m.x) + i64::from(m.w)) - rx1.max(i64::from(m.x))).max(0);
        let h = (ry2.min(i64::from(m.y) + i64::from(m.h)) - ry1.max(i64::from(m.y))).max(0);
        covered += w * h;
    }
    covered == (rx2 - rx1) * (ry2 - ry1)
}

#[tauri::command]
fn finish_area_selection(app: AppHandle, window: WebviewWindow, rect: Option<Rect>) -> CmdResult<()> {
    if window.label() != "selector" { return Err("영역 선택 창이 아닙니다".into()); }
    if !window.is_visible().map_err(err)? { return Err("영역 선택이 이미 종료되었습니다".into()); }
    let mut problem = "선택한 영역이 너무 작거나 화면 밖입니다";
    let valid = rect.filter(|r| {
        let (Ok(screen), Ok(monitors)) = (virtual_desktop(), capture::monitors()) else { return false; };
        if !area_inside_desktop(*r, screen) { return false; }
        if !area_on_monitors(*r, &monitors) {
            problem = "선택한 영역에 화면이 없는 부분(모니터 사이 빈 곳)이 있습니다";
            return false;
        }
        true
    });
    restore_after_area(&app, valid);
    if rect.is_some() && valid.is_none() {
        let _ = app.emit("notice", problem.to_string());
        return Err(problem.into());
    }
    Ok(())
}

/// GPU 확인 중에 정지하거나 창을 닫으면, 확인이 늦게 끝나도 녹화하지 않는다.
#[derive(Default, PartialEq)]
enum Preparation {
    #[default]
    Idle,
    Checking,
    Cancelled,
}

impl Preparation {
    fn cancel(&mut self) -> bool {
        if *self == Self::Idle {
            return false;
        }
        *self = Self::Cancelled;
        true
    }
}

impl AppState {
    fn cancel_start(&self) {
        let mut preparing = self.preparing.lock();
        self.start_epoch.fetch_add(1, Ordering::SeqCst);
        preparing.cancel();
    }

    /// 이미 취소된 요청이면 None. 앞선 준비를 아직 정리하는 중이면 조용히 넘기지 않고 까닭을 돌려준다.
    fn begin_start(&self, epoch: u32) -> CmdResult<Option<StartPermit<'_>>> {
        let current = || epoch == self.start_epoch.load(Ordering::SeqCst);
        match StartPermit::acquire(&self.preparing) {
            Some(permit) => Ok(current().then_some(permit)),
            None if current() => Err(START_CLEANUP.into()),
            None => Ok(None),
        }
    }

    /// 녹화 단축키를 누른 순간의 준비 상태를 돌려준다. 준비 중이었으면 취소한다.
    fn press_record_key(&self) -> Preparation {
        let mut phase = self.preparing.lock();
        let before = std::mem::take(&mut *phase);
        if before != Preparation::Idle {
            *phase = Preparation::Cancelled;
        }
        before
    }
}

/// 취소한 준비가 장치를 정리하는 동안 다시 시작하려 할 때의 안내 (Recorder.tsx의 CANCELING과 같게)
const START_CLEANUP: &str = "앞선 녹화 준비를 정리하는 중이라 시작하지 않았습니다. 잠시 뒤 다시 눌러 주세요";

struct StartPermit<'a>(&'a Mutex<Preparation>);

impl<'a> StartPermit<'a> {
    fn acquire(state: &'a Mutex<Preparation>) -> Option<Self> {
        let mut phase = state.lock();
        if *phase != Preparation::Idle {
            return None;
        }
        *phase = Preparation::Checking;
        Some(Self(state))
    }
}

impl Drop for StartPermit<'_> {
    fn drop(&mut self) {
        *self.0.lock() = Preparation::Idle;
    }
}

/// 장치와 파일만 미리 준비한다. 창과 설정을 다시 확인한 뒤에만 녹화 시계를 시작한다.
struct PreparedVideo {
    settings: Settings,
    encoder: h264::Encoder,
    capturer: capture::Capturer,
    direct: Option<export::Mp4Stream>,
    audio: Option<audio::AudioCapture>,
    audio_warning: Option<String>,
}

fn prepare_video(
    mut capturer: capture::Capturer,
    s: Settings,
    encoder: h264::Encoder,
) -> CmdResult<PreparedVideo> {
    // 영상 준비까지 실패하면 시작 오류가 소리 안내에 가려지지 않도록 안내를 미룬다.
    let mut audio_warning = None;
    // MP4 바로 저장: 저장 폴더에 파일 이름 규칙대로
    let (direct, audio) = if s.rec_direct_save {
        let name = export::file_name_from_rule(&s.file_name_rule);
        let path = export::unique_path(Path::new(&s.output_dir), &name, "mp4");
        // PC 소리도 넣기로 했으면 소리부터 받기 시작한다. 소리 장치를 못 열면 알리고 소리 없이 녹화한다.
        let audio = if s.rec_direct_save_audio {
            audio::AudioCapture::start(&path)
                .inspect_err(|e| audio_warning = Some(format!("소리를 녹음할 수 없어 소리 없이 녹화합니다 ({e:#})")))
                .ok()
        } else {
            None
        };
        // 소리를 넣을 때는 녹화 끝에 파일을 다시 쓰므로, 영상만 만들 때의 마무리(faststart)는 그때 한 번만 한다
        let stream = capturer
            .start_video(&path, s.fps, s.rec_direct_save_quality, audio.is_none(), encoder)
            .map_err(|e| format!("{e:#}"))?;
        (Some(stream), audio)
    } else {
        (None, None)
    };
    Ok(PreparedVideo { settings: s, encoder, capturer, direct, audio, audio_warning })
}

// 녹화 버튼을 누를 때 보인 소리 설정을 장치 준비 전과 실제 시작 직전에 모두 확인한다.
fn check_recording_audio(s: &Settings, expected_audio: bool) -> CmdResult<()> {
    if (s.rec_direct_save && s.rec_direct_save_audio) != expected_audio {
        return Err("소리 설정이 바뀌었습니다. 확인한 뒤 다시 녹화해 주세요".into());
    }
    Ok(())
}

fn start_recording(
    app: &AppHandle,
    prepared: Option<PreparedVideo>,
    timer_ms: Option<u64>,
    expected_audio: bool,
) -> CmdResult<()> {
    // 준비하는 동안 최소화했을 수 있다. 되살리면 창 이동 알림이 녹화 잠금을 기다리므로 잠그기 전에 한다.
    restore_recorder(app)?;
    let state = app.state::<AppState>();
    let mut slot = state.recorder.lock();
    if slot.is_some() || *state.preparing.lock() != Preparation::Checking {
        return Ok(());
    }
    // 앞 녹화를 마무리하는 중에는 시작하지 않는다. 이때는 녹화 틀이 아직 보여서, 끝내려고 단축키를
    // 연달아 두 번 누르면 새 녹화가 시작되고, 곧 녹화 틀이 숨겨진 뒤에도 그 녹화가 보이지 않게 계속됐다.
    if state.finishing.load(Ordering::SeqCst) || !recorder_window(app)?.is_visible().map_err(err)? {
        return Ok(());
    }
    let region = capture_rect(app)?;
    if state.full_capture.lock().is_some() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE};
        if !capture::monitors().map_err(err)?.contains(&region) {
            return Err("전체 화면으로 선택한 모니터가 변경됐습니다. 다시 선택해 주세요".into());
        }
        let hwnd = HWND(recorder_window(app)?.hwnd().map_err(err)?.0);
        let mut affinity = 0u32;
        unsafe { GetWindowDisplayAffinity(hwnd, &mut affinity).map_err(err)?; }
        if affinity != WDA_EXCLUDEFROMCAPTURE.0 {
            return Err("녹화 틀의 캡처 제외가 해제됐습니다. 전체 화면을 다시 선택해 주세요".into());
        }
    }
    let s = state.settings.lock().clone();
    check_recording_audio(&s, expected_audio)?;
    let ready = if let Some(ready) = prepared {
        let before = &ready.settings;
        if ready.capturer.region() != region
            || before.fps != s.fps
            || before.rec_direct_save_quality != s.rec_direct_save_quality
            || before.rec_direct_only != s.rec_direct_only
            || before.rec_direct_save_audio != s.rec_direct_save_audio
            || before.output_dir != s.output_dir
            || before.file_name_rule != s.file_name_rule
            || !s.rec_direct_save
            || !s.mp4_gpu
        {
            return Err("준비 중에 녹화 영역이나 설정이 바뀌었습니다. 다시 시작해 주세요".into());
        }
        ready
    } else {
        let format = frame::CaptureFormat::for_mp4(s.rec_direct_save && s.rec_direct_only);
        let capturer = capture::Capturer::new(region, format).map_err(err)?;
        prepare_video(capturer, s.clone(), h264::Encoder::Cpu)?
    };
    let PreparedVideo { encoder, capturer, direct, audio, audio_warning, .. } = ready;
    let opts = RecordOptions {
        fps: s.fps.clamp(1, 100),
        skip_same_frame: s.skip_same_frame,
        timer_ms,
        direct,
        direct_only: s.rec_direct_only,
        audio,
        drop_frames_after_limit: s.rec_direct_save_drop_frames,
        max_bytes: edit_memory::limit_bytes(&s),
        cursor: CursorOptions {
            draw: s.capture_cursor,
            highlight: s.cursor_highlight,
            highlight_color: s.cursor_highlight_color,
            click_fx: s.cursor_click_fx,
            left_color: s.left_click_color,
            right_color: s.right_click_color,
        },
    };
    let handle = app.clone();
    let rec = Recorder::start(capturer, opts, move |status: RecStatus| {
        if status.recording {
            let _ = handle.emit("rec-status", &status);
        } else {
            // 멈춤 알림은 마무리를 끝낸 쪽에서 한 번만 보낸다.
            request_finish(&handle);
        }
    })
    .map_err(err)?;
    // 첫 캡처가 늦어도 녹화가 시작된 뒤에는 메뉴가 녹화 틀을 숨기지 않게 한다.
    let status = rec.status();
    *slot = Some(rec);
    if status.recording {
        let _ = app.emit("rec-status", &status);
    }
    if let Some(message) = audio_warning {
        let _ = app.emit("notice", message);
    } else if s.rec_direct_save && s.mp4_gpu {
        let _ = app.emit("notice", format!("MP4 인코더로 {} 사용 중", encoder.name()));
    }
    if s.rec_global_snapshot_hotkey {
        if let Err(e) = set_snapshot_hotkey(app, true) {
            let _ = app.emit("notice", format!("Ctrl+S 등록 실패: {e}. 화면 저장 버튼을 사용하세요."));
        }
    }
    drop(slot);
    let _ = recorder_window(app)?.set_resizable(false);
    Ok(())
}

/// 정지 단추와 타이머가 겹쳐도 지금 녹화만 한 번 꺼낸다.
/// 꺼내는 일까지 새 스레드에 맡기면 늦게 도착한 정지 요청이 다음 녹화를 끝낼 수 있다.
fn request_finish(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut slot = state.recorder.lock();
    let Some(rec) = slot.take() else {
        state.cancel_start();
        return;
    };
    // 마무리가 끝날 때까지(이 함수가 어떻게 끝나든) 새 녹화를 막는다. 잠금을 쥔 채 켜서 시작 쪽과 엇갈리지 않게 한다.
    state.finishing.store(true, Ordering::SeqCst);
    rec.request_stop();
    drop(slot);
    let h = app.clone();
    // 녹화 스레드 자신이나 UI 스레드에서는 종료를 기다리지 않는다.
    tauri::async_runtime::spawn_blocking(move || finish_recording(&h, rec));
}

fn finish_recording(app: &AppHandle, rec: Recorder) {
    let state = app.state::<AppState>();
    let _finishing = Finishing(&state.finishing);
    // 단축키 해제는 메인 스레드가 처리한다. 여기서 잠금을 쥔 채 기다리면, 같은 잠금을 기다리는
    // 메인 스레드(단축키·창 이벤트)와 서로 기다리며 멈춘다. 그사이 새 녹화가 시작됐으면 그대로 둔다.
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        if h.state::<AppState>().recorder.lock().is_none() {
            let _ = set_snapshot_hotkey(&h, false);
        }
    });
    let result = rec.stop();
    let reason = result.stop_reason;
    let frames = result.frames;
    // 알릴 것들. 알림은 한 번에 하나만 보이므로 한 줄로 모아, 사용자가 보게 될 창이 뜬 뒤에 보낸다.
    let mut notes: Vec<String> = vec![];
    // MP4 바로 저장으로 만든 파일
    let saved = match result.direct {
        Some(Ok(path)) => {
            record_recent(app, &path);
            // 소리에 문제가 있었으면 함께 알린다
            notes.push(match &result.audio_warning {
                Some(w) => format!("MP4로 저장했습니다. {w}: {}", path.display()),
                None => format!("MP4로 저장했습니다: {}", path.display()),
            });
            Some(path)
        }
        Some(Err(e)) => {
            notes.push(e);
            None
        }
        None => None,
    };
    if result.dropped {
        notes.push("메모리 한도에 닿아 편집 창에는 앞부분만 있습니다.".into());
    }
    notes.extend(reason.clone());
    if let Ok(w) = recorder_window(app) {
        let _ = w.set_resizable(true);
    }
    let _ = app.emit(
        "rec-status",
        RecStatus {
            recording: false,
            paused: false,
            frames: frames.len(),
            elapsed_ms: 0,
            timer_ms: None,
            memory_mb: 0,
            space_warning: None,
            stop_reason: reason,
        },
    );
    if !frames.is_empty() {
        let version = saved.as_deref().and_then(|path| export::media_version_at(path).ok());
        {
            let mut p = state.project.lock();
            p.set_undo_enabled(state.settings.lock().enable_undo);
            p.load(frames);
            if let Some(version) = version {
                let revision = p.revision;
                p.mark_saved(revision, [version]);
            } else {
                p.dirty = true;
            }
        }
        show_editor(app);
        if saved.is_none() {
            let _ = app.emit("recorded", ());
        }
    }
    if !notes.is_empty() {
        let _ = app.emit("notice", notes.join(" · "));
    }
    // 저장한 MP4가 있는 폴더는 편집 창을 띄운 다음에 연다. 먼저 열면 편집 창에 가려져,
    // 녹화가 편집 창으로만 넘어가고 저장은 안 된 것처럼 보인다.
    if let Some(path) = saved
        && state.settings.lock().rec_direct_save_open_folder
    {
        // 편집 창을 앞으로 가져오는 일은 메인 스레드에 줄을 서서 처리된다. 폴더 열기도 그 줄 뒤에 세운다.
        // 여기서 바로 열면, 이미 열려 있던 탐색기 창은 금방 앞으로 왔다가 뒤늦게 앞으로 오는 편집 창에 다시 가려질 수 있다.
        // 탐색기를 부르는 일 자체는 오래 걸릴 수 있어 메인 스레드를 붙잡지 않게 따로 돌린다.
        let _ = app.run_on_main_thread(move || {
            std::thread::spawn(move || {
                let _ = tauri_plugin_opener::reveal_item_in_dir(path);
            });
        });
    }
}

/// 녹화를 마무리하는 동안 켜 두는 표시. 버려질 때 끈다.
struct Finishing<'a>(&'a AtomicBool);

impl Drop for Finishing<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn show_editor(app: &AppHandle) {
    if let Ok(r) = recorder_window(app) {
        let _ = r.hide();
    }
    if let Some(m) = app.get_webview_window("main") {
        let _ = m.emit("project-changed", ());
        let _ = m.show();
        let _ = m.unminimize();
        let _ = m.set_focus();
    }
}

#[tauri::command]
fn rec_start_epoch(state: State<AppState>) -> u32 {
    state.start_epoch.load(Ordering::SeqCst)
}

#[tauri::command]
async fn rec_start(app: AppHandle, timer_sec: Option<u32>, expected_audio: bool, epoch: u32) -> CmdResult<()> {
    let timer_ms = recorder::timer_ms(timer_sec).map_err(err)?;
    let state = app.state::<AppState>();
    let Some(_preparing) = state.begin_start(epoch)? else { return Ok(()) };
    if state.recorder.lock().is_some() || state.finishing.load(Ordering::SeqCst)
        || !recorder_window(&app)?.is_visible().map_err(err)?
    {
        return Ok(());
    }
    let s = state.settings.lock().clone();
    check_recording_audio(&s, expected_audio)?;
    // 카운트다운 중에 최소화했을 수 있다.
    restore_recorder(&app)?;
    let prepared = if s.rec_direct_save && s.mp4_gpu {
        // 장치 확인을 기다리는 동안 창과 단축키를 막지 않는다. 소리도 검사 뒤부터 받는다.
        let r = capture_rect(&app)?;
        let format = frame::CaptureFormat::for_mp4(s.rec_direct_only);
        let fps = s.fps.clamp(1, 100);
        let quality = s.rec_direct_save_quality;
        let handle = app.clone();
        // 한 장을 시험하는 동안 모니터 연결도 준비한다. 아직 화면을 읽지는 않는다.
        let capture = tauri::async_runtime::spawn_blocking(move || capture::Capturer::new(r, format));
        let enc = tauri::async_runtime::spawn_blocking(move || {
            let state = handle.state::<AppState>();
            h264::choose(true, r.w as u32, r.h as u32, (fps as u64, 1), quality, true, || {
                *state.preparing.lock() != Preparation::Checking
            })
        })
        .await
        .map_err(err)?;
        let capturer = capture.await.map_err(err)?;
        if *state.preparing.lock() != Preparation::Checking {
            return Ok(());
        }
        check_recording_audio(&state.settings.lock(), expected_audio)?;
        let capturer = capturer.map_err(err)?;
        let ready = tauri::async_runtime::spawn_blocking(move || prepare_video(capturer, s, enc))
            .await
            .map_err(err)?;
        if *state.preparing.lock() != Preparation::Checking {
            return Ok(());
        }
        Some(ready?)
    } else {
        None
    };
    // 창 위치 조회·단축키 등록은 녹화 잠금을 쥔 채 UI 스레드를 기다리지 않도록 한곳에서 처리한다.
    let handle = app.clone();
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    app.run_on_main_thread(move || {
        let _ = tx.try_send(start_recording(&handle, prepared, timer_ms, expected_audio));
    })
    .map_err(err)?;
    rx.recv().await.ok_or_else(|| "녹화 시작 결과를 받지 못했습니다".to_string())?
}

#[tauri::command]
fn rec_stop(app: AppHandle) {
    request_finish(&app);
}

#[tauri::command]
fn rec_pause(state: State<AppState>) -> bool {
    match state.recorder.lock().as_ref() {
        Some(r) => {
            r.set_paused(!r.is_paused());
            r.is_paused()
        }
        None => false,
    }
}

#[tauri::command]
fn rec_status(state: State<AppState>) -> Option<RecStatus> {
    state.recorder.lock().as_ref().map(|r| r.status())
}

#[tauri::command]
async fn rec_space_warning(state: State<'_, AppState>) -> CmdResult<Option<storage::Warning>> {
    let dir = state.settings.lock().output_dir.clone();
    tauri::async_runtime::spawn_blocking(move || storage::check(Path::new(&dir), None)).await.map_err(err)
}

#[tauri::command]
fn rec_snapshot_global_active(state: State<AppState>) -> bool {
    *state.snapshot_hotkey.lock()
}

/// 녹화 중 마지막으로 캡처한 화면을 PNG로 저장한다.
#[tauri::command]
async fn rec_save_image(app: AppHandle) -> CmdResult<String> {
    let (image, settings) = {
        let state = app.state::<AppState>();
        let image = state.recorder.lock().as_ref().and_then(Recorder::latest_image)
            .ok_or("아직 저장할 녹화 화면이 없습니다")?;
        let settings = state.settings.lock().clone();
        (image, settings)
    };
    tauri::async_runtime::spawn_blocking(move || -> CmdResult<String> {
        let dir = Path::new(&settings.output_dir);
        std::fs::create_dir_all(dir).map_err(err)?;
        let name = export::file_name_from_rule(&settings.file_name_rule);
        let path = export::unique_path(dir, &name, "png");
        // 기존 파일을 덮어쓰지 않는다. 이름 결정 후 다른 프로세스가 만들었으면 오류를 알린다.
        write_new_recording_png(&path, image.0, image.1, &image.2)?;
        Ok(path.to_string_lossy().into_owned())
    }).await.map_err(err)?
}

fn write_new_recording_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> CmdResult<()> {
    // 현재 화면도 다 쓴 뒤 빈 이름으로만 옮긴다. 쓰기 실패 때 원래 경로의 파일을 지우지 않는다.
    export::write_files(
        &[path.to_owned()],
        Some(&export::Overwrites::new()),
        || Ok(()),
        |_, tmp| export::write_png(tmp, width, height, rgba),
    )
    .map_err(|e| format!("{e:#}"))
}

fn prepare_quit(state: &AppState, expected: OpenTarget) -> CmdResult<()> {
    let p = state.project.lock();
    expected.check(&p)?;
    state.recovery_stop.store(true, Ordering::SeqCst);
    Ok(())
}

/// 프로그램 끝내기 (편집 창을 닫을 때)
#[tauri::command]
fn quit_app(app: AppHandle, state: State<AppState>, expected: OpenTarget) -> CmdResult<()> {
    prepare_quit(&state, expected)?;
    // 정상 종료: 자동 저장해 둔 작업은 지운다 (남아 있으면 다음에 켤 때 비정상 종료로 본다)
    {
        let mut stopped = state.recovery_io.lock();
        *stopped = true;
        if let Err(e) = recovery::clear_current(&recovery::current(&recovery::root())) {
            eprintln!("잠긴 복구 자료를 그대로 두었습니다: {e:#}");
        }
    }
    app.exit(0);
    Ok(())
}

/// 창을 띄우는 동안 잠금을 잡지 않는다. 그사이 작업이 바뀌면 편집본과 복구본을 그대로 둔다.
fn switch_to_recorder(
    state: &AppState,
    expected: OpenTarget,
    show: impl FnOnce() -> CmdResult<()>,
    hide: impl FnOnce(),
) -> CmdResult<u64> {
    expected.check(&state.project.lock())?;
    show()?;
    let mut p = state.project.lock();
    if let Err(e) = expected.check(&p) {
        drop(p);
        hide();
        return Err(e);
    }
    state.recovery_stop.store(true, Ordering::SeqCst);
    p.load(vec![]);
    Ok(p.revision)
}

/// 편집 창을 닫고 녹화 틀로 돌아간다 (편집 중인 프레임은 버린다)
#[tauri::command]
fn show_recorder(app: AppHandle, state: State<AppState>, expected: OpenTarget) -> CmdResult<u64> {
    let r = recorder_window(&app)?;
    let revision = switch_to_recorder(&state, expected, || r.show().map_err(err), || {
        let _ = r.hide();
    })?;
    // 최소화한 채 녹화를 끝냈으면 다시 띄워도 최소화된 그대로다.
    let _ = restore_recorder(&app);
    {
        let _io = state.recovery_io.lock();
        if let Err(e) = recovery::clear_current(&recovery::current(&recovery::root())) {
            let _ = app.emit("notice", format!("잠긴 복구 자료를 그대로 두었습니다. {e:#}"));
        }
        state.recovery_stop.store(false, Ordering::SeqCst);
    }
    if let Some(m) = app.get_webview_window("main") {
        let _ = m.hide();
    }
    let _ = r.set_focus();
    Ok(revision)
}

// ---------- 설정 ----------

#[tauri::command]
fn get_settings(state: State<AppState>) -> Settings {
    state.settings.lock().clone()
}

#[tauri::command]
fn auto_edit_memory_mb() -> u32 {
    edit_memory::automatic_mb()
}

/// 화면에서 바꾼 항목만 담은 설정
type SettingsPatch = serde_json::Map<String, serde_json::Value>;

fn merge_settings(current: &Settings, patch: SettingsPatch) -> CmdResult<Settings> {
    let mut merged = serde_json::to_value(current).map_err(err)?;
    for (key, value) in patch {
        // 이름이 틀린 항목을 조용히 버리면 저장된 것으로 보인다.
        let slot = merged.get_mut(&key).ok_or_else(|| format!("알 수 없는 설정입니다: {key}"))?;
        *slot = value;
    }
    serde_json::from_value(merged).map_err(err)
}

fn commit_settings(
    current: &Mutex<Settings>,
    next: Settings,
    save: impl FnOnce(&Settings) -> anyhow::Result<()>,
) -> CmdResult<()> {
    change_settings(current, |_| Ok(next), save)
}

/// 지금 설정을 읽고 바꿔 저장할 때까지 잠금을 놓지 않는다. 그사이 다른 창이 바꾼 값을 되돌리지 않는다.
fn change_settings(
    current: &Mutex<Settings>,
    change: impl FnOnce(&Settings) -> CmdResult<Settings>,
    save: impl FnOnce(&Settings) -> anyhow::Result<()>,
) -> CmdResult<()> {
    let mut guard = current.lock();
    let mut next = change(&guard)?;
    // 나중에 MP4 저장만 켰는데 소리까지 들어가는 일이 없도록 한다.
    next.rec_direct_save_audio &= next.rec_direct_save;
    // 목록은 저장·열기 때만 바꾼다. 가져온 설정이나 다른 창의 옛 목록으로 덮지 않는다.
    next.recent_files = guard.recent_files.clone();
    save(&next).map_err(err)?;
    *guard = next;
    Ok(())
}

/// 반환값은 update_settings와 같다.
#[tauri::command]
fn set_settings(app: AppHandle, state: State<AppState>, settings: Settings) -> CmdResult<Option<String>> {
    commit_settings(&state.settings, settings, settings::save)?;
    Ok(apply_settings(&app, &state))
}

/// 화면에서 바꾼 항목만 지금 설정에 합친다. 그 화면이 아직 못 읽은 다른 창의 변경은 그대로 둔다.
/// Err는 아무것도 저장하지 않았다는 뜻이다. 저장했지만 단축키를 등록하지 못했으면 Ok(Some(까닭))을 돌려준다.
#[tauri::command]
fn update_settings(app: AppHandle, state: State<AppState>, patch: SettingsPatch) -> CmdResult<Option<String>> {
    change_settings(&state.settings, |now| merge_settings(now, patch), settings::save)?;
    Ok(apply_settings(&app, &state))
}

/// 저장한 설정을 편집 기록·창·단축키에 적용하고 다른 창에 알린다. 단축키를 등록하지 못하면 까닭을 돌려준다.
fn apply_settings(app: &AppHandle, state: &AppState) -> Option<String> {
    let (on_top, enable_undo) = {
        let s = state.settings.lock();
        (s.always_on_top, s.enable_undo)
    };
    let undo_changed = state.project.lock().set_undo_enabled(enable_undo);
    if let Ok(r) = recorder_window(app) {
        let _ = r.set_always_on_top(on_top);
    }
    // 단축키 등록이 실패해도 설정은 이미 바뀌었으므로 다른 창에 먼저 알린다.
    // 알리지 않으면 다른 창이 옛 설정을 들고 있다가 통째로 저장해 방금 바꾼 값을 되돌렸다.
    let hotkey_error = register_hotkeys(app).err();
    // 편집 창은 되돌리기 사용 여부가 바뀐 때만 기록 상태를 다시 읽는다.
    let _ = app.emit("settings-changed", undo_changed);
    hotkey_error
}

fn register_hotkeys(app: &AppHandle) -> CmdResult<()> {
    let state = app.state::<AppState>();
    // 시작/정리와 단축키 재등록이 동시에 실행되어 등록 상태가 어긋나지 않게 한다.
    let recorder = state.recorder.lock();
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    *state.snapshot_hotkey.lock() = false;
    let (rec, pause, ctrl_prtsc) = {
        let s = state.settings.lock();
        (s.hotkey_record.clone(), s.hotkey_pause.clone(), s.hotkey_ctrl_prtsc)
    };
    let mut problems = vec![];
    let mut parse = |key: &str| -> Option<Shortcut> {
        if key.trim().is_empty() {
            return None;
        }
        match key.parse::<Shortcut>() {
            Ok(sc) => match gs.register(sc) {
                Ok(()) => Some(sc),
                Err(e) => {
                    let why = if e.to_string().contains("already registered") {
                        "다른 프로그램이 이미 쓰고 있습니다".to_string()
                    } else {
                        e.to_string()
                    };
                    problems.push(format!("{key}: {why}"));
                    None
                }
            },
            Err(_) => {
                problems.push(format!("{key}: 알 수 없는 키 이름입니다"));
                None
            }
        }
    };
    let r = parse(&rec);
    let p = parse(&pause);
    let prtsc = if ctrl_prtsc {
        let shortcut: Shortcut = "Ctrl+PrintScreen".parse().map_err(err)?;
        if Some(shortcut) == r {
            Some(shortcut)
        } else if Some(shortcut) == p {
            problems.push("Ctrl+PrtSc: 일시정지 단축키와 겹칩니다".into());
            None
        } else {
            parse("Ctrl+PrintScreen")
        }
    } else { None };
    *state.hotkeys.lock() = (r, p);
    *state.ctrl_prtsc_hotkey.lock() = prtsc;
    if state.settings.lock().rec_global_snapshot_hotkey && recorder.is_some() {
        if let Err(e) = set_snapshot_hotkey(app, true) {
            problems.push(format!("Ctrl+S: {e}"));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("단축키를 등록하지 못했습니다: {}", problems.join(", ")))
    }
}

fn set_snapshot_hotkey(app: &AppHandle, enabled: bool) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let mut active = state.snapshot_hotkey.lock();
    if *active == enabled { return Ok(()); }
    let shortcut: Shortcut = "Ctrl+S".parse().map_err(err)?;
    if enabled {
        let (rec, pause) = *state.hotkeys.lock();
        if Some(shortcut) == rec || Some(shortcut) == pause {
            return Err("녹화 또는 일시정지 단축키와 겹칩니다".into());
        }
        app.global_shortcut().register(shortcut).map_err(err)?;
        *active = true;
    } else {
        app.global_shortcut().unregister(shortcut).map_err(err)?;
        *active = false;
    }
    Ok(())
}

fn on_hotkey(app: &AppHandle, sc: &Shortcut) {
    let state = app.state::<AppState>();
    let (rec, pause) = *state.hotkeys.lock();
    // 녹화 틀이 보일 때만 반응한다
    let visible = recorder_window(app).ok().and_then(|w| w.is_visible().ok()).unwrap_or(false);
    let recording = state.recorder.lock().is_some();
    if !visible && !recording {
        return;
    }
    let snapshot: Shortcut = "Ctrl+S".parse().expect("valid shortcut");
    if *sc == snapshot && recording && *state.snapshot_hotkey.lock() {
        let h = app.clone();
        tauri::async_runtime::spawn(async move {
            let message = match rec_save_image(h.clone()).await {
                Ok(path) => format!("이미지를 저장했습니다: {path}"),
                Err(e) => e,
            };
            let _ = h.emit("notice", message);
        });
    } else if Some(*sc) == rec || Some(*sc) == *state.ctrl_prtsc_hotkey.lock() {
        if recording {
            request_finish(app);
        } else if visible && !state.finishing.load(Ordering::SeqCst) {
            // 카운트다운이나 시작하지 못한 까닭이 최소화한 틀 안에만 뜨지 않게 한다.
            let _ = restore_recorder(app);
            let _ = match state.press_record_key() {
                // 단축키로 시작해도 녹화창에서 고른 타이머와 시작 카운트다운을 함께 적용한다.
                Preparation::Idle => app.emit("rec-start-request", ()),
                // 녹화 창도 "취소 중"으로 바꾼다.
                Preparation::Checking => app.emit("rec-cancel-countdown", ()),
                // 정리가 막 끝났어도 이 키로 시작하지 않도록 시작 요청 대신 안내만 보낸다.
                Preparation::Cancelled => app.emit("notice", START_CLEANUP),
            };
        }
    } else if Some(*sc) == pause
        && let Some(r) = state.recorder.lock().as_ref()
    {
        r.set_paused(!r.is_paused());
    }
}

// ---------- 편집 ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectView {
    revision: u64,
    frames: Vec<FrameInfo>,
    can_undo: bool,
    can_redo: bool,
    /// 되돌리기·다시 실행을 누르면 타임라인이 비는가 (열린 도구를 닫기 전에 묻는다)
    undo_clears: bool,
    redo_clears: bool,
    dirty: bool,
    /// 편집 뒤 바뀐 선택 (앞뒤 이동 등)
    selection: Option<Vec<usize>>,
    message: Option<String>,
    /// 편집에 쓰는 메모리(되돌리기 기록 포함)
    memory_bytes: u64,
}

fn view(p: &Project, selection: Option<Vec<usize>>, message: Option<String>) -> ProjectView {
    ProjectView {
        revision: p.revision,
        frames: p.infos(),
        can_undo: p.can_undo(),
        can_redo: p.can_redo(),
        undo_clears: p.undo_clears(),
        redo_clears: p.redo_clears(),
        dirty: p.dirty,
        selection,
        message,
        memory_bytes: p.memory_bytes(),
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum EditOp {
    /// permanent: 되돌릴 수 없는 전체 삭제에 사용자가 동의했다
    Delete { sel: Vec<usize>, #[serde(default)] permanent: bool },
    DeleteUnselected { sel: Vec<usize> },
    CutRange { begin: usize, end: usize },
    Reverse { sel: Vec<usize> },
    Yoyo { sel: Vec<usize> },
    Merge { sel: Vec<usize> },
    SetDelay { sel: Vec<usize>, ms: u32 },
    ScaleSpeed { sel: Vec<usize>, factor: f64 },
    Move { sel: Vec<usize>, dir: i32 },
    MoveToEnd { sel: Vec<usize>, to_front: bool, copy: bool },
    Copy { sel: Vec<usize> },
    Cut { sel: Vec<usize>, #[serde(default)] permanent: bool },
    Paste { at: usize },
    Reduce { sel: Vec<usize>, mode: ReduceMode, n: usize, keep_speed: bool },
    ReduceSimilar { sel: Vec<usize>, similarity: u32, tolerance: u32, time_limit_ms: Option<u32>, keep_speed: bool },
    Crop { x: u32, y: u32, w: u32, h: u32 },
    Resize { w: u32, h: u32, smooth: bool },
    Rotate { r: Rotate },
    ResizeRotate { w: Option<u32>, h: Option<u32>, smooth: bool, r: Option<Rotate> },
    Undo,
    Redo,
    RestoreInitial,
    SetInitial,
    Filters { sel: Vec<usize>, filters: Vec<Filter> },
    Transition { sel: Vec<usize>, kind: TransitionKind, ms: u32 },
    Zoom { start: usize, zoom: ZoomFx },
    Summarize { options: SummaryOptions },
    Upscale { factor: u32 },
}

#[tauri::command]
fn project_view(state: State<AppState>) -> ProjectView {
    view(&state.project.lock(), None, None)
}

#[tauri::command]
fn project_dirty(state: State<AppState>) -> bool {
    state.project.lock().dirty
}

/// 지금 편집에 실제로 적용된 되돌리기 사용 여부. 화면이 가진 설정은 늦거나 아직 못 읽었을 수 있다.
#[tauri::command]
fn undo_enabled(state: State<AppState>) -> bool {
    state.project.lock().undo_enabled
}

/// 화면에서 확인한 뒤 되돌리기 설정이 바뀌었어도 동의 없이 되돌릴 수 없는 전체 삭제를 하지 않는다.
fn check_edit(p: &Project, op: &EditOp) -> CmdResult<()> {
    if let EditOp::Delete { sel, permanent: false } | EditOp::Cut { sel, permanent: false } = op
        && p.clears_without_undo(sel)
    {
        return Err("되돌리기가 꺼져 있어 전체 삭제를 멈췄습니다. 다시 시도하면 삭제할지 묻습니다".into());
    }
    Ok(())
}

#[tauri::command]
async fn edit(app: AppHandle, op: EditOp) -> CmdResult<ProjectView> {
    // 화면에서 확인한 크기를 실제로 메모리를 잡기 전에도 검사한다.
    if let EditOp::Resize { w, h, .. } | EditOp::ResizeRotate { w: Some(w), h: Some(h), .. } = &op
        && (!(1..=16384).contains(w) || !(1..=16384).contains(h))
    {
        return Err("가로와 세로는 각각 1~16384픽셀로 입력해 주세요".into());
    }
    // 크기 바꾸기 같은 무거운 편집이 화면을 멈추지 않게 따로 돌린다
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut p = state.project.lock();
        check_edit(&p, &op)?;
        let mut selection = None;
        let mut message = None;
        match op {
            EditOp::Delete { sel, .. } => p.delete(&sel),
            EditOp::DeleteUnselected { sel } => p.delete_unselected(&sel),
            EditOp::CutRange { begin, end } => p.cut_range(begin, end),
            EditOp::Reverse { sel } => p.reverse(&sel),
            EditOp::Yoyo { sel } => p.yoyo(&sel),
            EditOp::Merge { sel } => p.merge(&sel),
            EditOp::SetDelay { sel, ms } => p.set_delay(&sel, ms),
            EditOp::ScaleSpeed { sel, factor } => p.scale_speed(&sel, factor),
            EditOp::Move { sel, dir } => selection = Some(p.move_by(&sel, dir)),
            EditOp::MoveToEnd { sel, to_front, copy } => p.move_to_end(&sel, to_front, copy),
            EditOp::Copy { sel } => p.copy(&sel),
            EditOp::Cut { sel, .. } => p.cut(&sel),
            EditOp::Paste { at } => {
                if !p.paste(at) {
                    message = Some("붙여넣을 프레임이 없거나 크기가 다릅니다".into());
                }
            }
            EditOp::Reduce { sel, mode, n, keep_speed } => p.reduce(&sel, mode, n, keep_speed),
            EditOp::ReduceSimilar { sel, similarity, tolerance, time_limit_ms, keep_speed } => {
                let n = p.reduce_similar(&sel, similarity, tolerance, time_limit_ms, keep_speed);
                message = Some(format!("비슷한 프레임 {n}개를 지웠습니다"));
            }
            EditOp::Crop { x, y, w, h } => p.crop(x, y, w, h),
            EditOp::Resize { w, h, smooth } => p.resize(w, h, smooth),
            EditOp::Rotate { r } => p.rotate(r),
            EditOp::ResizeRotate { w, h, smooth, r } => p.resize_rotate(w, h, smooth, r),
            EditOp::Undo => {
                if !p.undo() {
                    message = Some("되돌릴 작업이 없습니다".into());
                }
            }
            EditOp::Redo => {
                if !p.redo() {
                    message = Some("다시 실행할 작업이 없습니다".into());
                }
            }
            EditOp::RestoreInitial => p.restore_initial(),
            EditOp::SetInitial => p.set_initial(),
            EditOp::Filters { sel, filters } => gpu_blur::apply(&mut p, &sel, &filters),
            EditOp::Transition { sel, kind, ms } => p.transition(&sel, kind, ms),
            EditOp::Zoom { start, zoom } => p.zoom_fx(start, &zoom),
            EditOp::Summarize { options } => p.summarize(options),
            EditOp::Upscale { factor } => {
                let max = edit_memory::limit_bytes(&state.settings.lock());
                // 실패를 정상 적용과 구분해야 편집 창이 배율 입력을 보존한다.
                p.upscale(factor, max)?;
            }
        }
        Ok(view(&p, selection, message))
    })
    .await
    .map_err(err)?
}

/// 바깥쪽 투명 테두리를 걷어낸 영역 (자르기의 "자동 맞춤")
// 메인 스레드가 아닌 곳에서 돌리고, 프로젝트 잠금은 프레임 목록을 복사하는 동안만 잡는다.
// 큰 녹화에서는 모든 프레임을 풀어 보느라 오래 걸려, 그동안 창이 "응답 없음"이 되고 다른 명령도 기다렸다.
#[tauri::command(async)]
fn trim_bounds(app: AppHandle) -> Option<(u32, u32, u32, u32)> {
    let frames = app.state::<AppState>().project.lock().frames.clone();
    Project::bounds_of(&frames)
}

// ---------- 저장 ----------

#[tauri::command]
fn default_save_path(state: State<AppState>, ext: String) -> String {
    let s = state.settings.lock();
    let name = export::file_name_from_rule(&s.file_name_rule);
    export::unique_path(Path::new(&s.output_dir), &name, &ext).to_string_lossy().into_owned()
}

#[tauri::command(async)]
fn pick_save_path(app: AppHandle, window: WebviewWindow, current: String, ext: String) -> Option<SaveChoice> {
    pick_save_file(app, window, current, vec![(ext.to_uppercase(), vec![ext])])
}

#[tauri::command(async)]
fn pick_folder(app: AppHandle, current: String) -> Option<String> {
    app.dialog()
        .file()
        .set_directory(current)
        .blocking_pick_folder()?
        .into_path()
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

#[derive(Serialize, Clone)]
struct ExportProgress {
    progress: f32,
    message: String,
}

#[derive(Serialize)]
struct ExportResult {
    paths: Vec<PathBuf>,
    versions: export::Overwrites,
    size: u64,
    fit: Option<export::FitInfo>,
}

/// 저장에 쓸 프레임 목록과 설정을 복사해 온다 (픽셀은 함께 쓰므로 복사가 싸다). 잠금은 바로 푼다.
/// 저장 창에서 이번 저장에만 쓰는 설정 값들 (형식별 옵션). 설정 파일은 바꾸지 않는다.
type SettingOverrides = Option<serde_json::Map<String, serde_json::Value>>;

/// 저장에 쓸 프레임과 설정, 그리고 그때의 편집 번호(저장하는 동안 편집했는지 알아보려고)
fn snapshot(app: &AppHandle, fmt: SettingOverrides) -> (Vec<frame::Frame>, Settings, u64) {
    let state = app.state::<AppState>();
    let (frames, revision) = {
        let p = state.project.lock();
        (p.frames.clone(), p.revision)
    };
    let s = state.settings.lock().clone();
    (frames, with_overrides(s, fmt), revision)
}

/// 설정에 저장 창의 값을 덮어쓴 사본. 모르는 이름이나 틀린 값이 섞여 있으면 원래 설정 그대로.
fn with_overrides(s: Settings, fmt: SettingOverrides) -> Settings {
    let Some(fmt) = fmt else { return s };
    let Ok(serde_json::Value::Object(mut all)) = serde_json::to_value(&s) else { return s };
    for (k, v) in fmt {
        if all.contains_key(&k) {
            all.insert(k, v);
        }
    }
    serde_json::from_value(serde_json::Value::Object(all)).unwrap_or(s)
}

/// 교체 뒤에는 파일 번호가 달라진다. 쓰기 전에 확인한 원본 중 지금도 이 작업의 저장본인 것만 보호한다.
fn write_protected<T>(
    project: &Mutex<Project>,
    confirmed: &export::Overwrites,
    write: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let (revision, originals) = {
        let p = project.lock();
        let originals: Vec<_> = confirmed.iter().filter(|(_, version)| p.is_saved_file(version)).collect();
        (p.revision, originals)
    };
    let result = write();
    if result.as_ref().is_err_and(|e| e.is::<export::UnverifiedMove>()) {
        let mut p = project.lock();
        if p.revision == revision && !p.frames.is_empty() {
            p.dirty = true;
        }
    }
    for (path, version) in originals {
        // 실패해도 원본을 되돌리지 못했을 수 있다. 그대로 남아 있으면 상태를 바꾸지 않는다.
        if result.is_ok() || export::media_version_at(path).as_ref().ok() != Some(version) {
            project.lock().deleting_file(version);
        }
    }
    result
}

/// 진행 중인 저장을 멈춘다 (저장 창의 "취소")
#[tauri::command]
fn cancel_export(job_id: u64) {
    export::Job::stop(job_id);
}

/// 이번 저장으로 덮어쓰게 될 파일을 찾는다.
#[tauri::command]
async fn export_conflicts(
    app: AppHandle,
    opts: ExportOptions,
    path: String,
    fmt: SettingOverrides,
    job_id: u64,
) -> CmdResult<export::Overwrites> {
    let job = export::Job::begin(job_id).map_err(err)?;
    let (frames, s, _) = snapshot(&app, fmt);
    tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        export::conflicts(&frames, Path::new(&path), &opts, &s).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(err)?
}

/// 저장한 파일 목록과 전체 크기를 돌려준다.
#[tauri::command]
async fn export_project(
    app: AppHandle,
    opts: ExportOptions,
    path: String,
    fmt: SettingOverrides,
    confirmed: export::Overwrites,
    job_id: u64,
) -> CmdResult<ExportResult> {
    let job = export::Job::begin(job_id).map_err(err)?;
    let (frames, s, revision) = snapshot(&app, fmt);
    let h = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        let state = h.state::<AppState>();
        let saved = write_protected(&state.project, &confirmed, || {
            export::export_checked(&frames, Path::new(&path), &opts, &s, Some(&confirmed), &|progress, msg| {
                let _ = h.emit("export-progress", ExportProgress { progress, message: msg.into() });
            })
        })?;
        state.project.lock().mark_saved(revision, saved.versions.values().cloned());
        Ok::<_, anyhow::Error>(saved)
    })
    .await;
    let export::SavedFiles { paths, versions } = result.map_err(err)?.map_err(|e| format!("{e:#}"))?;
    let size = paths.iter().map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)).sum();
    if let Some(first) = paths.first() {
        record_recent(&app, first);
    }
    Ok(ExportResult { paths, versions, size, fit: None })
}

#[tauri::command]
async fn export_project_fit(
    app: AppHandle,
    opts: ExportOptions,
    fit: export::FitOptions,
    path: String,
    fmt: SettingOverrides,
    confirmed: export::Overwrites,
    job_id: u64,
) -> CmdResult<ExportResult> {
    let job = export::Job::begin(job_id).map_err(err)?;
    let (frames, s, revision) = snapshot(&app, fmt);
    let h = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        let state = h.state::<AppState>();
        let (saved, fit) = write_protected(&state.project, &confirmed, || {
            export::export_fit(&frames, Path::new(&path), &opts, &fit, &s, Some(&confirmed), &|progress, msg| {
                let _ = h.emit("export-progress", ExportProgress { progress, message: msg.into() });
            })
        })?;
        state.project.lock().mark_saved(revision, saved.versions.values().cloned());
        Ok::<_, anyhow::Error>((saved, fit))
    })
    .await;
    let (export::SavedFiles { paths, versions }, fit) = result.map_err(err)?.map_err(|e| format!("{e:#}"))?;
    let size = paths.iter().map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)).sum();
    if let Some(first) = paths.first() {
        record_recent(&app, first);
    }
    Ok(ExportResult { paths, versions, size, fit: Some(fit) })
}

#[tauri::command]
async fn estimate_size(app: AppHandle, opts: ExportOptions, fmt: SettingOverrides, job_id: u64) -> CmdResult<u64> {
    let job = export::Job::begin(job_id).map_err(err)?;
    let (frames, s, _) = snapshot(&app, fmt);
    tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        export::estimate_size(&frames, &opts, &s)
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn reveal_file(path: String) -> CmdResult<()> {
    tauri_plugin_opener::reveal_item_in_dir(path).map_err(err)
}

/// 파일 관리 명령(지우기·이름 바꾸기·미리보기)이 다뤄도 되는 파일인지 확인한다:
/// 전체 경로로 적힌, 이 프로그램이 다루는 그림·동영상 파일 하나.
/// 화면 쪽이 잘못된 경로를 보내도 폴더나 다른 종류의 파일을 지우거나 읽지 않게 한다.
/// (상대 경로를 휴지통 함수에 넘기면 휴지통을 거치지 않고 바로 지워질 수 있고, `*`는 여러 파일로 풀린다.)
fn managed_file(path: &str) -> CmdResult<PathBuf> {
    let p = PathBuf::from(path);
    let ext = import::ext_of(&p);
    let media = import::IMAGE_EXTS.contains(&ext.as_str()) || import::VIDEO_EXTS.contains(&ext.as_str());
    if !p.is_absolute() || path.contains(['*', '?', '\0']) || !media {
        return Err("다룰 수 없는 파일입니다 (그림·동영상 파일의 전체 경로만 됩니다)".into());
    }
    if !p.is_file() {
        return Err("파일이 없습니다".into());
    }
    Ok(p)
}

/// 저장한 파일 지우기 (설정에 따라 휴지통으로).
/// 영구 삭제 경고 창이 떠 있는 동안 편집 창이 멈추지 않게 창 스레드 밖에서 실행한다.
#[tauri::command(async)]
fn delete_file(app: AppHandle, state: State<AppState>, path: String, version: String) -> CmdResult<()> {
    let to_bin = state.settings.lock().delete_to_recycle_bin;
    // 경고가 편집 창 뒤에 숨지 않게 한다
    let owner = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize);
    delete_project_file(&state.project, &path, &version, to_bin, |path| recycle(path, owner))
}

fn delete_project_file(
    project: &Mutex<Project>,
    path: &str,
    version: &str,
    to_bin: bool,
    recycle: impl FnOnce(&str) -> CmdResult<()>,
) -> CmdResult<()> {
    let result = managed_file(path).and_then(|file| file_actions::delete(&file, version, to_bin, recycle));
    // Windows에서 취소하고 같은 파일이 그대로 남은 경우만 건너뛴다.
    // 앞선 파일을 지웠거나 이미 편집 중이었다면 기존 보호를 풀지 않는다.
    let unchanged = matches!(&result, Err(e) if e.is_empty())
        && export::media_version_at(Path::new(path)).as_deref().ok() == Some(version);
    if !unchanged {
        project.lock().deleting_file(version);
    }
    result
}

/// 평소에는 묻지 않고 휴지통으로 보낸다. 휴지통을 쓸 수 없는 드라이브나 너무 큰 파일이라 영구 삭제될 때만
/// Windows가 경고한다. 이 값이 없으면 경고 없이 지워진다.
#[cfg(windows)]
const RECYCLE_FLAGS: u16 = {
    use windows::Win32::UI::Shell::{FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FOF_WANTNUKEWARNING};
    (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_WANTNUKEWARNING.0) as u16
};

#[cfg(windows)]
fn recycle(path: &str, owner: Option<isize>) -> CmdResult<()> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{FO_DELETE, SHFILEOPSTRUCTW, SHFileOperationW};
    use windows::core::PCWSTR;
    // 경로 목록은 \0\0으로 끝나야 한다
    let wide: Vec<u16> = path.encode_utf16().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: HWND(owner.unwrap_or_default() as *mut _),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(wide.as_ptr()),
        fFlags: RECYCLE_FLAGS,
        ..Default::default()
    };
    let r = unsafe { SHFileOperationW(&mut op) };
    recycle_result(r, op.fAnyOperationsAborted.as_bool())
}

/// 경고에서 취소하면 빈 오류를 돌려준다. 화면은 지운 뒤의 처리를 멈추지만 오류 글은 띄우지 않는다.
fn recycle_result(code: i32, aborted: bool) -> CmdResult<()> {
    const ERROR_CANCELLED: i32 = 0x4C7;
    const DE_OPCANCELLED: i32 = 0x75;
    match (code, aborted) {
        (0, false) => Ok(()),
        (0 | ERROR_CANCELLED | DE_OPCANCELLED, true) => Err(String::new()),
        _ => Err(format!("휴지통으로 옮기지 못했습니다 (코드 {code})")),
    }
}

fn build_dropfiles_payload(paths: &[&Path]) -> Vec<u8> {
    // DROPFILES(20바이트): pFiles=20, pt=(0,0), fNC=0, fWide=1
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&20u32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    for p in paths {
        for unit in p.to_string_lossy().encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(windows)]
fn copy_dropfiles_windows(payload: &[u8]) -> CmdResult<()> {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    const CF_HDROP: u32 = 15;
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, payload.len()).map_err(err)?;
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return Err("클립보드 메모리를 잠그지 못했습니다".into());
        }
        std::ptr::copy_nonoverlapping(payload.as_ptr(), ptr as *mut u8, payload.len());
        let _ = GlobalUnlock(hmem);
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !opened {
            let _ = GlobalFree(Some(hmem));
            return Err("다른 프로그램이 클립보드를 쓰고 있습니다. 잠시 뒤 다시 해 주세요".into());
        }
        if let Err(e) = EmptyClipboard() {
            let _ = CloseClipboard();
            let _ = GlobalFree(Some(hmem));
            return Err(err(e));
        }
        if let Err(e) = SetClipboardData(CF_HDROP, Some(HANDLE(hmem.0))) {
            let _ = CloseClipboard();
            let _ = GlobalFree(Some(hmem));
            return Err(err(e));
        }
        let _ = CloseClipboard();
        Ok(())
    }
}

#[cfg(not(windows))]
fn copy_dropfiles_windows(_payload: &[u8]) -> CmdResult<()> {
    Err("파일 클립보드 복사는 Windows에서만 지원합니다".into())
}

#[tauri::command]
fn copy_files_to_clipboard(paths: Vec<String>) -> CmdResult<()> {
    if paths.is_empty() {
        return Err("복사할 파일이 없습니다".into());
    }
    let valid: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    for p in &valid {
        if !p.exists() {
            return Err(format!("파일을 찾을 수 없습니다: {}", p.display()));
        }
    }
    let refs: Vec<&Path> = valid.iter().map(|p| p.as_path()).collect();
    let payload = build_dropfiles_payload(&refs);
    copy_dropfiles_windows(&payload)
}

fn record_recent(app: &AppHandle, path: &Path) {
    let state = app.state::<AppState>();
    let mut s = state.settings.lock();
    s.push_recent(&path.to_string_lossy());
    let _ = settings::save(&s);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecentItem {
    path: String,
    name: String,
    size: u64,
    modified_ms: u64,
}

#[tauri::command]
fn recent_list(state: State<AppState>) -> Vec<RecentItem> {
    let paths = state.settings.lock().recent_files.clone();
    paths
        .into_iter()
        .filter_map(|p| {
            let meta = std::fs::metadata(&p).ok()?;
            if !meta.is_file() {
                return None;
            }
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            Some(RecentItem { name: file_name(&p), path: p, size: meta.len(), modified_ms })
        })
        .collect()
}

#[tauri::command]
fn remove_recent_file(state: State<AppState>, path: String) -> CmdResult<()> {
    let mut s = state.settings.lock();
    s.recent_files.retain(|x| !x.eq_ignore_ascii_case(path.trim()));
    settings::save(&s).map_err(err)
}

#[tauri::command]
fn clear_recent_files(state: State<AppState>) -> CmdResult<()> {
    let mut s = state.settings.lock();
    s.recent_files.clear();
    settings::save(&s).map_err(err)
}

/// 프로젝트 잠금을 기다리는 이미지 요청이 편집에 필요한 Rayon 스레드를 막지 않게 따로 돌린다.
fn spawn_frame_job(job: impl FnOnce() + Send + 'static) {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(4);
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("frame-{i}"))
            .build()
            .expect("프레임 이미지용 스레드를 만들지 못했습니다")
    })
    .spawn(job);
}

/// 편집 창 미리보기용 프레임 이미지: frame://localhost/<id> (원본), /<id>/t (썸네일)
fn frame_png(app: &AppHandle, path: &str) -> Option<Vec<u8>> {
    frame_png_from(&app.state::<AppState>().project, path)
}

fn frame_png_from(project: &Mutex<Project>, path: &str) -> Option<Vec<u8>> {
    let mut parts = path.trim_start_matches('/').split('/');
    let id: u64 = parts.next()?.parse().ok()?;
    let mode = parts.next();
    let arg = parts.next();
    let f = project.lock().find(id)?.clone();
    let (mut w, mut h, mut px) = (f.width, f.height, f.rgba());
    if mode == Some("t") {
        let (tw, th) = thumb_size(w, h);
        px = project::resize_rgba(w, h, &px, tw, th, true);
        (w, h) = (tw, th);
    } else if mode == Some("w") {
        let max_w: u32 = arg?.parse().ok()?;
        let (pw, ph) = preview_dims(w, h, Some(max_w));
        if pw != w || ph != h {
            px = project::resize_rgba(w, h, &px, pw, ph, true);
            (w, h) = (pw, ph);
        }
    }
    encode_png(w, h, &px)
}

fn preview_dims(w: u32, h: u32, max_w: Option<u32>) -> (u32, u32) {
    let Some(mw) = max_w.filter(|&m| m > 0) else { return (w, h) };
    if w <= mw || w == 0 {
        return (w, h);
    }
    let nh = ((u64::from(h) * u64::from(mw) + u64::from(w) / 2) / u64::from(w)).max(1) as u32;
    (mw, nh)
}

fn scale_region(r: effects::Region, sx: f32, sy: f32) -> effects::Region {
    effects::Region {
        x: (r.x as f32 * sx).round() as i32,
        y: (r.y as f32 * sy).round() as i32,
        w: ((r.w as f32 * sx).round() as i32).max(1),
        h: ((r.h as f32 * sy).round() as i32).max(1),
        ellipse: r.ellipse,
    }
}

fn scale_filter(f: &Filter, sx: f32, sy: f32) -> Filter {
    let s = sx.min(sy);
    let len = |v: u32, min: u32| ((v as f32 * s).round() as u32).max(min);
    match f.clone() {
        Filter::Blur { radius, region } => {
            Filter::Blur { radius: len(radius, 1), region: region.map(|r| scale_region(r, sx, sy)) }
        }
        Filter::Mosaic { size, region } => {
            Filter::Mosaic { size: len(size, 2), region: region.map(|r| scale_region(r, sx, sy)) }
        }
        Filter::Scanline { gap, strength } => Filter::Scanline { gap: len(gap, 1), strength },
        Filter::TiltShift { center, band, radius } => Filter::TiltShift { center, band, radius: len(radius, 1) },
        Filter::IrisBlur { cx, cy, rx, ry, radius, feather } => {
            Filter::IrisBlur { cx, cy, rx, ry, radius: len(radius, 1), feather }
        }
        Filter::Bloom { radius, amount, shiny } => Filter::Bloom { radius: len(radius, 1), amount, shiny },
        Filter::Ascii { cell, color } => Filter::Ascii { cell: len(cell, 2), color },
        Filter::Eraser { region } => Filter::Eraser { region: region.map(|r| scale_region(r, sx, sy)) },
        other => other,
    }
}

fn scale_zoom(z: &ZoomFx, ow: u32, oh: u32, pw: u32, ph: u32) -> ZoomFx {
    if ow == pw && oh == ph {
        return z.clone();
    }
    let sx = pw as f32 / ow.max(1) as f32;
    let sy = ph as f32 / oh.max(1) as f32;
    ZoomFx { region: scale_region(z.region, sx, sy), ..z.clone() }
}

/// 썸네일 크기: 160×120 안에 비율을 지켜 넣는다 (키우지는 않는다)
fn thumb_size(w: u32, h: u32) -> (u32, u32) {
    let scale = (160.0 / w as f32).min(120.0 / h as f32).min(1.0);
    (((w as f32 * scale) as u32).max(1), ((h as f32 * scale) as u32).max(1))
}

/// 화면에 보여줄 용도의 빠른 PNG
fn encode_png(w: u32, h: u32, px: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fastest);
    let mut wr = enc.write_header().ok()?;
    wr.write_image_data(px).ok()?;
    wr.finish().ok()?;
    Some(out)
}

/// 앞 장면은 잔상을 섞는 단계까지만 계산한다. 뒤의 크로마키 등은 다음 잔상에 섞지 않는다.
fn filter_pixels(f: &frame::Frame, before: &[frame::Frame], filters: &[Filter], w: u32, h: u32) -> Vec<u8> {
    let pixels = |fr: &frame::Frame| {
        let px = fr.rgba();
        if (fr.width, fr.height) == (w, h) { px } else { project::resize_rgba(fr.width, fr.height, &px, w, h, true) }
    };
    let mut history = vec![None::<Vec<u8>>; filters.len()];
    let last = filters.iter().rposition(|x| matches!(x, Filter::Afterimage { .. }));
    if let Some(last) = last {
        for b in before.iter().filter(|b| (b.width, b.height) == (f.width, f.height)) {
            let mut px = pixels(b);
            for (i, step) in filters[..=last].iter().enumerate() {
                if let Filter::Afterimage { strength } = step {
                    if let Some(p) = &history[i] {
                        filters::afterimage(&mut px, p, *strength);
                    }
                    history[i] = Some(if i == last { std::mem::take(&mut px) } else { px.clone() });
                } else {
                    effects::apply_filter(&mut px, w, h, step);
                }
            }
        }
    }
    let mut px = pixels(f);
    for (i, step) in filters.iter().enumerate() {
        if let Filter::Afterimage { strength } = step {
            if let Some(p) = &history[i] {
                filters::afterimage(&mut px, p, *strength);
            }
        } else {
            effects::apply_filter(&mut px, w, h, step);
        }
    }
    px
}

#[tauri::command]
async fn filter_preview(
    app: AppHandle,
    id: u64,
    filters: Vec<Filter>,
    sel: Vec<usize>,
    max_w: Option<u32>,
) -> CmdResult<tauri::ipc::Response> {
    let (f, before) = {
        let state = app.state::<AppState>();
        let p = state.project.lock();
        let i = p.frames.iter().position(|x| x.id == id).ok_or("프레임이 없습니다")?;
        let before = if filters.iter().any(|f| matches!(f, Filter::Afterimage { .. })) {
            p.preview_history(i, &sel)
        } else {
            Vec::new()
        };
        (p.frames[i].clone(), before)
    };
    tauri::async_runtime::spawn_blocking(move || {
        let (pw, ph) = preview_dims(f.width, f.height, max_w);
        let filters = if (pw, ph) != (f.width, f.height) {
            let (sx, sy) = (pw as f32 / f.width.max(1) as f32, ph as f32 / f.height.max(1) as f32);
            filters.iter().map(|flt| scale_filter(flt, sx, sy)).collect()
        } else {
            filters
        };
        let px = filter_pixels(&f, &before, &filters, pw, ph);
        encode_png(pw, ph, &px).map(tauri::ipc::Response::new).ok_or_else(|| "PNG 변환 실패".to_string())
    })
    .await
    .map_err(err)?
}

// ---------- 열기 ----------

#[tauri::command(async)]
fn pick_open_files(app: AppHandle, window: WebviewWindow) -> Option<Vec<String>> {
    let all: Vec<&str> = import::IMAGE_EXTS.iter().chain(import::VIDEO_EXTS).copied().collect();
    let picked = app
        .dialog()
        .file()
        .set_parent(&window)
        .add_filter("지원하는 파일", &all)
        .add_filter("움직이는 그림·이미지", import::IMAGE_EXTS)
        .add_filter("동영상", import::VIDEO_EXTS)
        .blocking_pick_files()?;
    Some(picked.into_iter().filter_map(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()).collect())
}

#[tauri::command]
async fn probe_video(path: String) -> CmdResult<import::VideoInfo> {
    tauri::async_runtime::spawn_blocking(move || import::probe_video(&path))
        .await
        .map_err(err)?
        .map_err(|e| format!("{e:#}"))
}

// ---------- 새로 만들기·콜라주 ----------

fn memory_limit(app: &AppHandle) -> usize {
    edit_memory::limit_bytes(&app.state::<AppState>().settings.lock())
}

/// 한 색(또는 투명) 배경의 빈 영상
#[tauri::command]
fn new_blank(
    app: AppHandle,
    expected: OpenTarget,
    width: u32,
    height: u32,
    fps: f32,
    sec: f32,
    color: [u8; 3],
    transparent: bool,
) -> CmdResult<ProjectView> {
    let state = app.state::<AppState>();
    begin_open(&state, expected, false)?;
    let [r, g, b] = color;
    let frames = collage::blank(width, height, fps, sec, [r, g, b, if transparent { 0 } else { 255 }]).map_err(err)?;
    start_editing(&state, expected, frames, None, OpenKind::New)
}

/// 콜라주 재료 하나 불러오기. 동영상은 앞 10초를 15FPS, 가로 640 이하로.
fn load_clip(path: &str, max: usize) -> anyhow::Result<Vec<frame::Frame>> {
    if import::is_video(std::path::Path::new(path)) {
        let info = import::probe_video(path)?;
        let s = (640.0 / info.width as f32).min(1.0);
        let (w, h) = (((info.width as f32 * s) as u32).max(1), ((info.height as f32 * s) as u32).max(1));
        Ok(import::load_video(path, 0, info.duration_ms.min(10_000), 15.0, w, h, max, &|_, _| {})?.frames)
    } else {
        Ok(import::load_files(&[path.to_string()], 100, import::Fit::Contain, max, &|_, _| {})?.frames)
    }
}

#[tauri::command]
async fn make_collage(
    app: AppHandle,
    expected: OpenTarget,
    paths: Vec<String>,
    use_current: bool,
    background_image: Option<String>,
    options: collage::CollageOptions,
) -> CmdResult<ProjectView> {
    let state = app.state::<AppState>();
    let current = begin_open(&state, expected, use_current)?;
    let max = memory_limit(&app);
    let progress = import_progress(&app, Some(expected.revision));
    let frames = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Vec<frame::Frame>> {
        let mut clips = vec![];
        if !current.is_empty() {
            clips.push(current);
        }
        for (k, p) in paths.iter().enumerate() {
            progress(k as f32 / paths.len().max(1) as f32 * 0.5, "콜라주 재료 불러오는 중");
            clips.push(load_clip(p, max)?);
        }
        let bg = match background_image {
            Some(p) => {
                let img = image::open(&p)?;
                if frame::import_rgba_len(img.width(), img.height()).is_none() {
                    anyhow::bail!("배경 그림이 너무 커서 불러올 수 없습니다 ({}×{})", img.width(), img.height());
                }
                let img = img.into_rgba8();
                Some((img.width(), img.height(), img.into_raw()))
            }
            None => None,
        };
        progress(0.6, "콜라주 만드는 중");
        collage::make(&clips, &options, bg, max)
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("{e:#}"))?;
    let kind = if use_current { OpenKind::Edit } else { OpenKind::New };
    start_editing(&state, expected, frames, None, kind)
}

// ---------- 파일 관리 ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FileEntry {
    name: String,
    path: String,
    version: Option<String>,
    in_project: bool,
    size: u64,
    modified_ms: u64,
}

/// 저장 폴더의 움짤·동영상·이미지 목록
#[tauri::command(async)]
fn list_files(dir: String, state: State<AppState>) -> CmdResult<Vec<FileEntry>> {
    let mut files = read_media_files(dir)?;
    let p = state.project.lock();
    for f in &mut files {
        f.in_project = f.version.as_deref().is_some_and(|v| p.is_saved_file(v));
    }
    Ok(files)
}

fn read_media_files(dir: String) -> CmdResult<Vec<FileEntry>> {
    let rd = match std::fs::read_dir(&dir) {
        Ok(rd) => rd,
        // 아직 한 번도 저장하지 않아 폴더가 없을 수 있다
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(err(e)),
    };
    let mut out = vec![];
    for e in rd.flatten() {
        let p = e.path();
        let ext = import::ext_of(&p);
        if !(import::IMAGE_EXTS.contains(&ext.as_str()) || import::VIDEO_EXTS.contains(&ext.as_str())) {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file() {
            continue;
        }
        let modified_ms = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        out.push(FileEntry {
            name: e.file_name().to_string_lossy().into_owned(),
            path: p.to_string_lossy().into_owned(),
            version: export::media_version_at(&p).ok(),
            in_project: false,
            size: m.len(),
            modified_ms,
        });
    }
    Ok(out)
}

/// 같은 폴더 안에서 이름만 바꾼다. 움짤·동영상·이미지 확장자로 끝나지 않으면 원래 확장자를 붙인다
/// ("2026.10.29"의 ".29"는 확장자가 아니다).
#[tauri::command]
fn rename_file(state: State<AppState>, path: String, new_name: String, version: String) -> CmdResult<String> {
    rename_project_file(&state.project, path, new_name, version)
}

fn rename_project_file(project: &Mutex<Project>, path: String, new_name: String, version: String) -> CmdResult<String> {
    let new_name = new_name.trim();
    const BAD: &str = "\\/:*?\"<>|";
    if new_name.is_empty() || new_name.chars().any(|c| BAD.contains(c) || c.is_control()) {
        return Err("파일 이름에 쓸 수 없는 글자가 있습니다 (\\ / : * ? \" < > |)".into());
    }
    let old = managed_file(&path)?;
    let mut name = new_name.to_string();
    let typed = import::ext_of(std::path::Path::new(&name));
    if !(import::IMAGE_EXTS.contains(&typed.as_str()) || import::VIDEO_EXTS.contains(&typed.as_str()))
        && let Some(ext) = old.extension()
    {
        name = format!("{name}.{}", ext.to_string_lossy());
    }
    let new = old.with_file_name(name);
    let renamed = file_actions::rename(&old, &new, &version)?;
    track_renamed_file(&mut project.lock(), &version, renamed.as_deref())?;
    Ok(new.to_string_lossy().into_owned())
}

fn track_renamed_file(p: &mut Project, old: &str, renamed: Option<&str>) -> CmdResult<()> {
    let Some(version) = renamed else {
        p.deleting_file(old);
        return Err("이름은 바뀌었지만 파일 정보를 확인할 수 없습니다. 목록을 새로 고쳐 주세요".into());
    };
    p.renamed_file(old, version);
    Ok(())
}

/// 관리 화면 미리보기용 파일 내용 (100MB 이하)
#[tauri::command]
async fn file_bytes(path: String) -> CmdResult<tauri::ipc::Response> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = managed_file(&path)?;
        let len = std::fs::metadata(&path).map_err(err)?.len();
        if len > 100 * 1024 * 1024 {
            return Err("파일이 너무 커서 미리 볼 수 없습니다".to_string());
        }
        std::fs::read(&path).map(tauri::ipc::Response::new).map_err(err)
    })
    .await
    .map_err(err)?
}

// ---------- 클립보드·이미지로 저장 ----------

/// i번 프레임을 클립보드에 그림으로 복사
#[tauri::command]
fn copy_frame_image(state: State<AppState>, index: usize) -> CmdResult<()> {
    let f = state.project.lock().frames.get(index).cloned().ok_or("프레임이 없습니다")?;
    let mut cb = arboard::Clipboard::new().map_err(err)?;
    cb.set_image(arboard::ImageData {
        width: f.width as usize,
        height: f.height as usize,
        bytes: std::borrow::Cow::Owned(f.rgba()),
    })
    .map_err(err)
}

fn clipboard_rgba() -> CmdResult<(u32, u32, Vec<u8>)> {
    let mut cb = arboard::Clipboard::new().map_err(err)?;
    let img = cb.get_image().map_err(|_| "클립보드에 이미지가 없습니다!".to_string())?;
    Ok((img.width as u32, img.height as u32, img.bytes.into_owned()))
}

/// 클립보드 그림 PNG (삽입 화면에서 이미지로 쓰기)
#[tauri::command]
fn clipboard_image_png() -> CmdResult<tauri::ipc::Response> {
    let (w, h, px) = clipboard_rgba()?;
    encode_png(w, h, &px).map(tauri::ipc::Response::new).ok_or_else(|| "PNG 변환 실패".into())
}

/// 프레임 한 장을 이미지 파일로. 확장자로 형식을 고른다 (png·jpg·bmp·webp).
fn write_image(path: &std::path::Path, w: u32, h: u32, rgba: &[u8], jpg_quality: u8) -> anyhow::Result<()> {
    use image::ExtendedColorType::{Rgb8, Rgba8};
    use image::codecs::{bmp::BmpEncoder, jpeg::JpegEncoder, webp::WebPEncoder};
    use std::io::Write;
    let ext = import::ext_of(path);
    if !matches!(ext.as_str(), "jpg" | "jpeg" | "bmp" | "webp") {
        return export::write_png(path, w, h, rgba);
    }
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    // JPG·BMP는 투명을 못 쓰므로 흰 바탕에 합성
    let opaque = || crate::simd::rgb_on_white(rgba);
    match ext.as_str() {
        "jpg" | "jpeg" => {
            JpegEncoder::new_with_quality(&mut file, jpg_quality.clamp(1, 100)).encode(&opaque(), w, h, Rgb8)?;
        }
        "bmp" => BmpEncoder::new(&mut file).encode(&opaque(), w, h, Rgb8)?,
        _ => WebPEncoder::new_lossless(&mut file).encode(rgba, w, h, Rgba8)?,
    }
    file.flush()?;
    Ok(())
}

// 경로나 덮어쓰기를 고르는 동안 작업이 바뀌었으면 같은 번호의 다른 프레임을 저장하지 않는다.
fn frames_for_export(p: &Project, revision: u64, indices: &[usize]) -> CmdResult<Vec<frame::Frame>> {
    if p.revision != revision {
        return Err("편집 내용이 바뀌었습니다. 저장할 프레임을 다시 골라 주세요".into());
    }
    indices.iter().map(|&i| p.frames.get(i).cloned().ok_or_else(|| "프레임이 없습니다".into())).collect()
}

#[tauri::command]
fn save_frame_image(
    state: State<AppState>,
    index: usize,
    path: String,
    version: Option<String>,
    revision: u64,
) -> CmdResult<()> {
    let frames = frames_for_export(&state.project.lock(), revision, &[index])?;
    let f = &frames[0];
    let q = state.settings.lock().jpg_export_quality;
    write_chosen(&state.project, path.into(), version, |p| write_image(p, f.width, f.height, &f.rgba(), q))
        .map_err(|e| format!("{e:#}"))
}

#[derive(serde::Serialize)]
#[serde(untagged)]
enum FrameExport {
    Saved(usize),
    #[serde(rename_all = "camelCase")]
    Confirm {
        prefix: String,
        conflicts: export::Overwrites,
        in_project: bool,
    },
}

/// 고른 프레임들을 이미지로 저장한다. 같은 이름이 있으면 실제 이름과 겹치는 파일 수를 먼저 알린다.
#[tauri::command]
async fn export_frames(
    app: AppHandle,
    indices: Vec<usize>,
    dir: String,
    prefix: String,
    format: String,
    revision: u64,
    confirmed: Option<export::Overwrites>,
) -> CmdResult<FrameExport> {
    let (frames, q) = {
        let state = app.state::<AppState>();
        let frames = frames_for_export(&state.project.lock(), revision, &indices)?;
        let q = state.settings.lock().jpg_export_quality;
        (frames, q)
    };
    let ext = if matches!(format.as_str(), "jpg" | "bmp" | "webp") { format } else { "png".into() };
    let prefix = if confirmed.is_some() {
        // 확인하는 사이에 시간이 바뀌어도 이미 보여 준 이름을 그대로 쓴다.
        export::file_name_from_rule(&prefix.replace('%', "%%"))
    } else {
        export::file_name_from_rule(if prefix.trim().is_empty() { "frame" } else { prefix.trim() })
    };
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<FrameExport> {
        let dir = PathBuf::from(dir);
        let paths: Vec<_> = (1..=frames.len()).map(|n| dir.join(format!("{prefix}_{n:04}.{ext}"))).collect();
        let state = app.state::<AppState>();
        if confirmed.is_none() {
            let conflicts = export::existing_files(&paths, || Ok(()))?;
            if !conflicts.is_empty() {
                let p = state.project.lock();
                let in_project = conflicts.values().any(|v| p.is_saved_file(v));
                return Ok(FrameExport::Confirm { prefix, conflicts, in_project });
            }
        }
        let confirmed = confirmed.unwrap_or_default();
        write_protected(&state.project, &confirmed, || {
            export::write_files(
                &paths,
                Some(&confirmed),
                || Ok(()),
                |i, path| {
                    let f = &frames[i];
                    write_image(path, f.width, f.height, &f.rgba(), q)
                },
            )
        })?;
        Ok(FrameExport::Saved(frames.len()))
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("{e:#}"))
}

type SaveChoice = (String, Option<String>, bool);

/// 저장 대화상자에서 고른 경로, 파일 정보, 현재 작업의 저장본인지 여부.
#[tauri::command(async)]
fn pick_save_file(
    app: AppHandle,
    window: WebviewWindow,
    current: String,
    filters: Vec<(String, Vec<String>)>,
) -> Option<SaveChoice> {
    let cur = PathBuf::from(&current);
    let mut d = app.dialog().file().set_parent(&window);
    for (name, exts) in &filters {
        let e: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
        d = d.add_filter(name, &e);
    }
    if let Some(dir) = cur.parent().filter(|p| !p.as_os_str().is_empty()) {
        d = d.set_directory(dir);
    }
    if let Some(name) = cur.file_name() {
        d = d.set_file_name(name.to_string_lossy());
    }
    let path = d.blocking_save_file()?.into_path().ok()?;
    // 파일 정보를 읽을 수 없으면 기존 파일의 덮어쓰기를 허용하지 않는다.
    let version = export::file_version(&path).ok().flatten();
    let in_project = version.as_deref().is_some_and(|v| app.state::<AppState>().project.lock().is_saved_file(v));
    Some((path.to_string_lossy().into_owned(), version, in_project))
}

/// 저장 창에서 고른 파일이 그 사이에 바뀌지 않았을 때만 교체한다.
fn write_chosen(
    project: &Mutex<Project>,
    path: PathBuf,
    version: Option<String>,
    write: impl Fn(&Path) -> anyhow::Result<()> + Sync,
) -> anyhow::Result<()> {
    let mut confirmed = export::Overwrites::new();
    if let Some(v) = version {
        confirmed.insert(path.clone(), v);
    }
    write_protected(project, &confirmed, || {
        export::write_files(&[path], Some(&confirmed), || Ok(()), |_, tmp| write(tmp))
    })
}

/// 설정과 안내 문서는 편집본을 담지 않는다. 저장이 어떻게 끝나도 편집본의 저장 상태는 바꾸지 않는다.
fn write_document(project: &Mutex<Project>, path: PathBuf, version: Option<String>, text: &str) -> anyhow::Result<()> {
    // 쓰는 사이에 현재 작업의 저장본이 됐을 수도 있어 교체 직전에도 확인한다.
    let not_saved_work = || {
        if version.as_deref().is_some_and(|v| project.lock().is_saved_file(v)) {
            anyhow::bail!("현재 작업의 저장본입니다. 다른 이름으로 저장해 주세요");
        }
        Ok(())
    };
    let confirmed: export::Overwrites = version.iter().map(|v| (path.clone(), v.clone())).collect();
    export::write_files(std::slice::from_ref(&path), Some(&confirmed), not_saved_work, |_, tmp| {
        Ok(std::fs::write(tmp, text)?)
    })
}

/// 파일 하나 고르기
#[tauri::command(async)]
fn pick_file(app: AppHandle, filters: Vec<(String, Vec<String>)>) -> Option<String> {
    let mut d = app.dialog().file();
    for (name, exts) in &filters {
        let e: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
        d = d.add_filter(name, &e);
    }
    d.blocking_pick_file()?.into_path().ok().map(|p| p.to_string_lossy().into_owned())
}

// 외부 파일이 없어도 설정에서 배포 문서를 읽고 저장할 수 있다.
#[tauri::command(async)]
fn readme_text() -> CmdResult<String> {
    use std::io::Read;
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/README.txt.gz"));
    let mut text = String::new();
    flate2::read::GzDecoder::new(&bytes[..])
        .read_to_string(&mut text)
        .map_err(|e| format!("내장 문서를 읽지 못했습니다. {e}"))?;
    Ok(text)
}

fn write_readme(project: &Mutex<Project>, path: Option<PathBuf>) -> CmdResult<bool> {
    let Some(path) = path else { return Ok(false) };
    let version = export::file_version(&path).map_err(err)?;
    let text = readme_text()?;
    write_document(project, path, version, &text).map_err(|e| format!("문서를 저장하지 못했습니다. {e:#}"))?;
    Ok(true)
}

#[tauri::command(async)]
fn save_readme(app: AppHandle) -> CmdResult<bool> {
    let path = app.dialog().file()
        .set_file_name("README.txt")
        .add_filter("텍스트 문서", &["txt"])
        .blocking_save_file()
        .map(|p| p.into_path().map_err(err))
        .transpose()?;
    write_readme(&app.state::<AppState>().project, path)
}

// ---------- 설정 내보내기·가져오기 ----------

/// 설정 창에서 고치고 있는 값(settings)을 파일로 쓴다. 지금 쓰는 설정은 바꾸지 않는다.
#[tauri::command]
fn export_settings(state: State<AppState>, path: String, version: Option<String>, settings: Settings) -> CmdResult<()> {
    write_settings(&state.project, path, version, settings)
}

fn write_settings(
    project: &Mutex<Project>,
    path: String,
    version: Option<String>,
    mut settings: Settings,
) -> CmdResult<()> {
    // 최근 파일 경로는 내 PC에만 의미가 있고 남에게 줄 파일에 들어가면 안 된다
    settings.recent_files.clear();
    let text = serde_json::to_string_pretty(&settings).map_err(err)?;
    write_document(project, path.into(), version, &text).map_err(|e| format!("설정 정보를 내보내지 못했습니다. {e:#}"))
}

/// 가져와서 이미 쓰고 있는 설정
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportedSettings {
    settings: Settings,
    /// 설정은 적용했지만 단축키를 등록하지 못한 까닭
    hotkey_error: Option<String>,
}

/// 설정 파일을 읽어 지금 설정으로 쓴다. 없는 항목은 기본값. Err면 지금 설정을 바꾸지 않았다.
#[tauri::command]
fn import_settings(app: AppHandle, state: State<AppState>, path: String) -> CmdResult<ImportedSettings> {
    let text = std::fs::read_to_string(&path).map_err(err)?;
    let s = settings::from_json(&text).map_err(|e| format!("OpenCam 설정 파일이 아닙니다: {e}"))?;
    let hotkey_error = set_settings(app, state.clone(), s)?;
    // 소리 설정과 최근 파일 목록은 적용 과정에서 달라질 수 있다.
    Ok(ImportedSettings { settings: get_settings(state), hotkey_error })
}

/// 동영상 구간 고르기용 장면 미리보기
#[tauri::command]
async fn video_frame(path: String, at_ms: u64) -> CmdResult<tauri::ipc::Response> {
    tauri::async_runtime::spawn_blocking(move || import::video_frame_png(&path, at_ms, 480))
        .await
        .map_err(err)?
        .map(tauri::ipc::Response::new)
        .map_err(|e| format!("{e:#}"))
}

/// 편집 창에서 버릴지 확인한 작업. 저장본을 지우면 프레임 판은 그대로여도 다시 보호해야 한다.
#[derive(Clone, Copy, Deserialize)]
struct OpenTarget {
    revision: u64,
    dirty: bool,
}

impl OpenTarget {
    fn check(self, p: &Project) -> CmdResult<()> {
        if self.revision != p.revision || (p.dirty && !self.dirty) {
            return Err("편집 내용이 바뀌어 작업을 전환하지 않았습니다. 다시 시도해 주세요".into());
        }
        Ok(())
    }
}

/// 녹화 시작·정지와 같은 순서로 잠근다. 확인과 프레임 교체 사이에 녹화나 편집이 끼어들 수 없다.
fn with_idle_project<T>(state: &AppState, expected: OpenTarget, f: impl FnOnce(&mut Project) -> T) -> CmdResult<T> {
    let recorder = state.recorder.lock();
    let preparing = state.preparing.lock();
    // 취소된 준비는 정리가 끝나기 전에도 녹화를 시작할 수 없으므로 열기를 허용한다.
    if recorder.is_some() || *preparing == Preparation::Checking || state.finishing.load(Ordering::SeqCst) {
        return Err("녹화가 끝난 뒤 다시 열어 주세요".into());
    }
    let mut p = state.project.lock();
    if state.recovery_stop.load(Ordering::SeqCst) || state.append_busy.load(Ordering::SeqCst) {
        return Err("진행 중인 작업이 끝난 뒤 다시 열어 주세요".into());
    }
    expected.check(&p)?;
    Ok(f(&mut p))
}

/// 명령이 늦게 도착했을 때도 먼저 확인한다. 파일을 읽는 동안에는 잠그지 않는다.
fn begin_open(state: &AppState, expected: OpenTarget, use_current: bool) -> CmdResult<Vec<frame::Frame>> {
    with_idle_project(state, expected, |p| if use_current { p.frames.clone() } else { vec![] })
}

/// 불러온 원본들. 번호를 읽지 못한 파일은 조용히 빼지 않고 이름을 남긴다.
/// 그 파일은 지우거나 덮어써도 현재 작업의 원본인지 알 수 없다.
#[derive(Default)]
struct Originals {
    versions: Vec<String>,
    unverified: Vec<String>,
}

impl Originals {
    fn read(paths: &[String]) -> Self {
        let mut out = Self::default();
        for path in paths {
            match export::media_version_at(Path::new(path)) {
                Ok(version) => out.versions.push(version),
                Err(_) => out.unverified.push(file_name(path)),
            }
        }
        out
    }

    /// 확인하지 못한 원본이 있을 때의 안내
    fn notice(&self) -> Option<String> {
        let first = self.unverified.first()?;
        let more = match self.unverified.len() - 1 {
            0 => String::new(),
            n => format!(" 외 {n}개"),
        };
        Some(format!(
            "원본 파일을 확인하지 못했습니다 ({first}{more}). 원본이 지워지거나 바뀌어도 알 수 없어 저장하지 않은 작업으로 보호합니다"
        ))
    }
}

enum OpenKind {
    Files(Originals),
    New,
    Edit,
}

/// 열기는 이미 보이는 편집 창에서만 요청한다. 늦은 결과로 창을 다시 띄우거나 녹화 틀을 숨기지 않는다.
fn start_editing(
    state: &AppState,
    expected: OpenTarget,
    frames: Vec<frame::Frame>,
    warning: Option<String>,
    kind: OpenKind,
) -> CmdResult<ProjectView> {
    with_idle_project(state, expected, |p| {
        let mut messages: Vec<String> = warning.into_iter().collect();
        match kind {
            // 지금 영상을 넣은 콜라주는 한 번에 되돌릴 수 있게 한다.
            OpenKind::Edit => p.replace(frames),
            OpenKind::New | OpenKind::Files(_) => {
                p.set_undo_enabled(state.settings.lock().enable_undo);
                p.load(frames);
                if let OpenKind::Files(originals) = kind {
                    let notice = originals.notice();
                    // 번호를 읽은 원본은 계속 추적하고, 하나라도 읽지 못했으면 전체를 저장할 때까지 보호한다.
                    p.mark_saved(p.revision, originals.versions);
                    p.dirty = notice.is_some();
                    messages.extend(notice);
                } else {
                    p.dirty = true;
                }
            }
        }
        view(p, Some(vec![]), (!messages.is_empty()).then(|| messages.join("\n")))
    })
}

// ---------- 작업 자동 저장·복구 ----------

/// 자동 저장한 뒤에도 디스크 공간이 이만큼은 남아야 한다 (모자라면 쓰지 않는다)
const AUTOSAVE_MIN_FREE: u64 = 1024 * 1024 * 1024;

/// 자동 저장(또는 비우기)할 때인가. key는 지금의 (프레임 목록 판, 작업 자동 저장 설정),
/// saved는 마지막으로 저장하거나 비운 때의 key, still은 지금 판이 더 바뀌지 않고 지난 시간.
/// 설정만 바뀌어도 다시 따진다 (켜면 바로 저장하고, 끄면 바로 지운다).
fn autosave_due(saved: Option<(u64, bool)>, key: (u64, bool), still: std::time::Duration) -> bool {
    saved != Some(key) && still >= std::time::Duration::from_secs(3)
}

/// 실패한 판은 저장 완료로 치지 않는다. 쓰기 실패가 반복돼도 매초 큰 파일을 다시 쓰지 않는다.
#[derive(Default)]
struct Autosave {
    saved: Option<(u64, bool)>,
    failed: Option<((u64, bool), std::time::Instant)>,
}

impl Autosave {
    fn due(&self, key: (u64, bool), still: std::time::Duration, now: std::time::Instant) -> bool {
        autosave_due(self.saved, key, still)
            && !self
                .failed
                .is_some_and(|(last, at)| last == key && now.duration_since(at) < std::time::Duration::from_secs(5))
    }

    fn finish(&mut self, key: (u64, bool), success: bool, now: std::time::Instant) {
        self.saved = success.then_some(key);
        self.failed = (!success).then_some((key, now));
    }
}

fn save_work(
    dir: &Path,
    frames: &[frame::Frame],
    enabled: bool,
    min_free: u64,
    stop: &AtomicBool,
) -> anyhow::Result<()> {
    if recovery::holds_leftover(dir) {
        anyhow::bail!("지난 작업이 아직 잠겨 있습니다. 잠금이 풀리면 다시 자동 저장합니다");
    }
    if frames.is_empty() || !enabled {
        return recovery::clear_current(dir);
    }
    recovery::save_with_limit(dir, frames, min_free, stop)
}

fn damaged_notice(path: &Path) -> String {
    format!("복구 목록이 손상되거나 없어 이전 자료를 따로 보관했습니다. 보관 위치 {}", path.display())
}

/// 프레임 목록이 바뀌고 3초 동안 더 바뀌지 않으면 자동 저장한다
fn autosave_loop(app: AppHandle) {
    use std::time::{Duration, Instant};

    let state = app.state::<AppState>();
    let root = recovery::root();
    let dir = recovery::current(&root);
    let mut schedule = Autosave::default();
    let mut seen = (0u64, Instant::now());
    let mut warned = None;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if state.recovery_stop.load(Ordering::SeqCst) && *state.recovery_io.lock() {
            return;
        }
        let rev = state.project.lock().revision;
        if rev != seen.0 {
            seen = (rev, Instant::now());
            continue;
        }
        let key = (rev, state.settings.lock().auto_recovery);
        if !schedule.due(key, seen.1.elapsed(), Instant::now()) {
            continue;
        }
        let stopped = state.recovery_io.lock();
        if *stopped {
            return;
        }
        let result = (|| -> anyhow::Result<bool> {
            if recovery::holds_leftover(&dir) {
                match recovery::retry_leftover(&root, &state.recovery_stop)? {
                    recovery::Adoption::Added => {
                        let _ = app.emit("recovery-changed", ());
                    }
                    recovery::Adoption::Damaged(path) => {
                        let _ = app.emit("notice", damaged_notice(&path));
                    }
                    recovery::Adoption::Unchanged => {}
                }
            }
            // 복구를 기다리는 사이 다른 작업을 열었거나 자동 저장 설정을 바꿨을 수 있다.
            let frames = {
                let p = state.project.lock();
                if p.revision != rev || state.settings.lock().auto_recovery != key.1 {
                    return Ok(false);
                }
                p.frames_for_autosave().to_vec()
            };
            save_work(&dir, &frames, key.1, AUTOSAVE_MIN_FREE, &state.recovery_stop)?;
            Ok(true)
        })();
        if state.recovery_stop.load(Ordering::SeqCst) || matches!(result, Ok(false)) {
            continue;
        }
        schedule.finish(key, result.is_ok(), Instant::now());
        if let Err(e) = result {
            let msg = format!("작업 자동 저장을 잠시 멈췄습니다. {e:#}");
            if warned.as_ref() != Some(&msg) {
                let _ = app.emit("notice", msg.clone());
                warned = Some(msg);
            }
        } else if warned.take().is_some() && key.1 && !state.project.lock().frames.is_empty() {
            let _ = app.emit("notice", "작업 자동 저장을 다시 시작했습니다");
        }
    }
}

/// 비정상 종료로 남은 작업들 (최근 것부터)
#[tauri::command(async)]
fn recovery_list() -> Vec<recovery::Entry> {
    recovery::list(&recovery::root())
}

/// 복구할 작업의 첫 프레임 썸네일 (PNG)
#[tauri::command]
async fn recovery_thumb(id: String) -> CmdResult<tauri::ipc::Response> {
    tauri::async_runtime::spawn_blocking(move || {
        let f = recovery::first_frame(&recovery::entry_dir(&recovery::root(), &id)?)?;
        let (tw, th) = thumb_size(f.width, f.height);
        let px = project::resize_rgba(f.width, f.height, &f.rgba(), tw, th, true);
        encode_png(tw, th, &px).ok_or_else(|| anyhow::anyhow!("썸네일을 만들지 못했습니다"))
    })
    .await
    .map_err(err)?
    .map(tauri::ipc::Response::new)
    .map_err(|e| format!("{e:#}"))
}

/// 읽는 동안 편집 창에 다른 작업이 들어왔으면 덮어쓰지 않는다.
fn accept_recovery(p: &mut Project, expected: u64, frames: Vec<frame::Frame>, undo: bool) -> CmdResult<ProjectView> {
    if p.revision != expected || !p.frames.is_empty() {
        return Err("편집 중인 작업이 바뀌어 복구를 중단했습니다. 복구 목록에 원본이 남아 있습니다".into());
    }
    p.set_undo_enabled(undo);
    p.load_recovered(frames);
    Ok(view(p, Some(vec![]), Some("작업을 복구했습니다 (되돌리기 기록은 없습니다)".into())))
}

/// 목록의 원본은 사용자가 직접 버리기 전까지 그대로 둔다.
#[tauri::command]
async fn recovery_open(app: AppHandle, id: String) -> CmdResult<ProjectView> {
    let expected = app.state::<AppState>().project.lock().revision;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let stopped = state.recovery_io.lock();
        if *stopped || state.recovery_stop.load(Ordering::SeqCst) {
            return Err("편집을 끝내는 중입니다".into());
        }
        let root = recovery::root();
        let dir = recovery::entry_dir(&root, &id).map_err(err)?;
        let frames = recovery::load(&dir).map_err(|e| format!("복구하지 못했습니다: {e:#}"))?;
        let undo = state.settings.lock().enable_undo;
        accept_recovery(&mut state.project.lock(), expected, frames, undo)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
fn recovery_discard(state: State<AppState>, id: String) -> CmdResult<()> {
    let stopped = state.recovery_io.try_lock().ok_or("복구 자료를 처리 중입니다. 잠시 후 다시 시도해 주세요")?;
    if *stopped {
        return Err("편집을 끝내는 중입니다".into());
    }
    recovery::discard(&recovery::root(), &id).map_err(|e| format!("지우지 못했습니다: {e:#}"))
}

fn import_progress(app: &AppHandle, revision: Option<u64>) -> impl Fn(f32, &str) + Sync + use<> {
    #[derive(Clone, Serialize)]
    struct ImportProgress {
        revision: Option<u64>,
        progress: f32,
        message: String,
    }
    let h = app.clone();
    move |progress, msg| {
        let _ = h.emit("import-progress", ImportProgress { revision, progress, message: msg.into() });
    }
}

/// GIF·WebP·APNG·이미지 여러 장 열기. 크기가 다르면 첫 그림에 맞춘다.
#[tauri::command]
async fn import_files(
    app: AppHandle,
    expected: OpenTarget,
    paths: Vec<String>,
    still_ms: u32,
    fit: import::Fit,
) -> CmdResult<ProjectView> {
    let state = app.state::<AppState>();
    begin_open(&state, expected, false)?;
    let only_path = (paths.len() == 1).then(|| paths[0].clone());
    let max = memory_limit(&app);
    let progress = import_progress(&app, Some(expected.revision));
    let (loaded, originals) = tauri::async_runtime::spawn_blocking(move || {
        let originals = Originals::read(&paths);
        import::load_files(&paths, still_ms, fit, max, &progress).map(|loaded| (loaded, originals))
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("{e:#}"))?;
    let v = start_editing(&state, expected, loaded.frames, loaded.warning, OpenKind::Files(originals))?;
    if let Some(p) = only_path {
        record_recent(&app, Path::new(&p));
    }
    Ok(v)
}

/// 동영상의 구간을 프레임으로 불러온다
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn import_video(
    app: AppHandle,
    expected: OpenTarget,
    path: String,
    start_ms: u64,
    end_ms: u64,
    fps: f32,
    width: u32,
    height: u32,
) -> CmdResult<ProjectView> {
    let state = app.state::<AppState>();
    begin_open(&state, expected, false)?;
    let recent_path = path.clone();
    let max = memory_limit(&app);
    let progress = import_progress(&app, Some(expected.revision));
    let (loaded, originals) = tauri::async_runtime::spawn_blocking(move || {
        let originals = Originals::read(std::slice::from_ref(&path));
        import::load_video(&path, start_ms, end_ms, fps, width, height, max, &progress)
            .map(|loaded| (loaded, originals))
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("{e:#}"))?;
    let v = start_editing(&state, expected, loaded.frames, loaded.warning, OpenKind::Files(originals))?;
    record_recent(&app, Path::new(&recent_path));
    Ok(v)
}

/// 붙이지 못하고 건너뛴 파일
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Skipped {
    name: String,
    reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppendResult {
    view: ProjectView,
    skipped: Vec<Skipped>,
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

/// 오류를 알림 창에 보여줄 짧은 글로 (경로는 빼고, ffmpeg 출력처럼 긴 것은 자른다)
fn short_reason(e: &anyhow::Error, path: &str) -> String {
    let text = format!("{e}").replace(&format!(": {path}"), "").replace(path, "");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        "읽을 수 없는 파일입니다".into()
    } else if text.chars().count() > 120 {
        format!("{}…", text.chars().take(120).collect::<String>())
    } else {
        text
    }
}

/// 파일 하나를 (w, h) 크기로 불러온다. 비율을 지키고 남는 곳은 투명하게.
/// 정지 이미지는 한 장에 100ms, 동영상은 전체를 fps(원본보다 높지 않게)로.
fn load_for_append(
    path: &str,
    size: (u32, u32),
    fps: f32,
    max: usize,
    progress: export::Progress,
) -> anyhow::Result<import::Loaded> {
    let p = Path::new(path);
    if import::is_video(p) {
        import::load_video_contain(path, fps, size.0, size.1, max, progress)
    } else if import::IMAGE_EXTS.contains(&import::ext_of(p).as_str()) {
        import::load_files_sized(&[path.to_string()], 100, import::Fit::Contain, Some(size), max, progress)
    } else {
        anyhow::bail!("지원하지 않는 형식입니다")
    }
}

/// 파일별 결과를 모은다. 메모리 한도에 닿았을 때만 뒤 파일을 건너뛴다.
fn collect_append_files(
    paths: &[String],
    max: usize,
    mut load: impl FnMut(usize, &str, usize) -> anyhow::Result<import::Loaded>,
) -> (Vec<frame::Frame>, Vec<Skipped>, Option<String>) {
    let mut frames = vec![];
    let mut skipped = vec![];
    let mut warnings = vec![];
    let mut left = max;
    for (k, path) in paths.iter().enumerate() {
        let name = file_name(path);
        if left == 0 {
            skipped.push(Skipped { name, reason: "편집 메모리 한도에 닿았습니다".into() });
            continue;
        }
        match load(k, path, left) {
            Ok(l) => {
                left = left.saturating_sub(l.frames.iter().map(|f| f.packed_bytes()).sum::<usize>());
                if l.memory_limited {
                    left = 0;
                }
                if let Some(w) = l.warning {
                    warnings.push(format!("{name}: {w}"));
                }
                frames.extend(l.frames);
            }
            Err(e) => skipped.push(Skipped { reason: short_reason(&e, path), name }),
        }
    }
    let warning = if warnings.is_empty() { None } else { Some(warnings.join("\n")) };
    (frames, skipped, warning)
}

/// 끌어 놓은 파일들을 편집 중인 프레임 맨 뒤에 붙인다 (되돌리기 한 번). 순서는 화면이 정해서 보낸다.
/// 읽지 못한 파일은 건너뛰고 skipped로 알린다. 모두 못 읽었으면 아무것도 바꾸지 않는다.
#[tauri::command]
async fn append_files(app: AppHandle, paths: Vec<String>) -> CmdResult<AppendResult> {
    let state = app.state::<AppState>();
    let _permit = AppendPermit::acquire(&state.append_busy)?;
    let (size, used, generation) = {
        let p = state.project.lock();
        let f = p.frames.first().ok_or("편집 중인 프레임이 없습니다")?;
        ((f.width, f.height), p.memory_bytes() as usize, p.generation)
    };
    let fps = app.state::<AppState>().settings.lock().fps as f32;
    // 편집 메모리 한도에서 이미 쓰는 만큼을 뺀 만큼만 더 불러온다 (대략)
    let max = memory_limit(&app).saturating_sub(used);
    let progress = import_progress(&app, None);
    let (frames, skipped, warning, memory_limited) = tauri::async_runtime::spawn_blocking(move || {
        let n = paths.len().max(1);
        let mut memory_limited = false;
        let (frames, skipped, warning) = collect_append_files(&paths, max, |k, path, left| {
            // 파일별 EOF가 와도 전체 성공을 확인하기 전에는 100%를 보내지 않는다.
            let sub = |v: f32, m: &str| progress(((k as f32 + v) / n as f32).min(0.99), m);
            let loaded = load_for_append(path, size, fps, left, &sub)?;
            memory_limited |= loaded.memory_limited;
            Ok(loaded)
        });
        (frames, skipped, warning, memory_limited)
    })
    .await
    .map_err(err)?;
    let mut p = state.project.lock();
    check_append_generation(generation, p.generation)?;
    let selection = if frames.is_empty() {
        None
    } else {
        Some(p.append(frames).ok_or("편집 중인 프레임의 크기가 바뀌어 붙이지 못했습니다")?)
    };
    if selection.is_some() && skipped.is_empty() && warning.is_none() && !memory_limited {
        import_progress(&app, None)(1.0, "파일 붙이기 완료");
    }
    Ok(AppendResult { view: view(&p, selection, warning), skipped })
}

/// 줌 미리보기: 가장 크게 확대된 순간의 모습
#[tauri::command]
async fn zoom_preview(
    app: AppHandle,
    id: u64,
    zoom: ZoomFx,
    max_w: Option<u32>,
) -> CmdResult<tauri::ipc::Response> {
    let f = app.state::<AppState>().project.lock().find(id).cloned().ok_or("프레임이 없습니다")?;
    tauri::async_runtime::spawn_blocking(move || {
        let (pw, ph) = preview_dims(f.width, f.height, max_w);
        let mut px = f.rgba();
        if (pw, ph) != (f.width, f.height) {
            px = project::resize_rgba(f.width, f.height, &px, pw, ph, true);
        }
        let scaled = scale_zoom(&zoom, f.width, f.height, pw, ph);
        effects::draw_zoom(&mut px, pw, ph, &scaled, 1.0);
        encode_png(pw, ph, &px).map(tauri::ipc::Response::new).ok_or_else(|| "PNG 변환 실패".to_string())
    })
    .await
    .map_err(err)?
}

/// 영상 요약 미리보기: 남는 프레임 수와 총 시간
#[tauri::command]
async fn summary_preview(app: AppHandle, options: SummaryOptions) -> CmdResult<SummaryPreview> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut work = state.project.lock().frame_work();
        let preview = work.project.summary_preview(options);
        if !state.project.lock().finish_work(work) {
            return Err("요약을 계산하는 동안 편집 내용이 바뀌었습니다. 다시 시도해 주세요".into());
        }
        Ok(preview)
    })
    .await
    .map_err(err)?
}

/// 덧씌우기 정보. 그림 픽셀(RGBA)은 요청 본문으로 따로 온다.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OverlayMeta {
    sel: Vec<usize>,
    w: u32,
    h: u32,
    x: f32,
    y: f32,
    #[serde(default)]
    anim_in: Anim,
    #[serde(default)]
    anim_out: Anim,
    #[serde(default)]
    in_ms: f32,
    #[serde(default)]
    out_ms: f32,
    /// 어느 도구에서 왔나 (효과 기록에 남길 종류)
    #[serde(default)]
    kind: OverlayKind,
}

/// 덧씌우기를 보낸 도구
#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "camelCase")]
enum OverlayKind {
    Draw,
    #[default]
    Insert,
}

/// 덧씌우기 본문을 정보(JSON 글)와 픽셀로 나눈다. 본문은 [정보 길이 4바이트][정보][픽셀] 순서다.
/// 정보를 요청 머리말(헤더)에 넣으면, 적용할 프레임이 수천 장이거나 레이어가 많을 때 머리말 크기 한도를 넘는다.
fn split_overlay_body(body: &[u8]) -> CmdResult<(&str, &[u8])> {
    let bad = || "덧씌우기 정보가 없습니다".to_string();
    let len = u32::from_le_bytes(body.get(..4).ok_or_else(bad)?.try_into().map_err(|_| bad())?) as usize;
    let end = 4usize.checked_add(len).filter(|&e| e <= body.len()).ok_or_else(bad)?;
    let raw = std::str::from_utf8(&body[4..end]).map_err(|_| bad())?;
    Ok((raw, &body[end..]))
}

/// 각 레이어의 크기를 확인한 뒤 합성할 픽셀만 차례대로 나눈다.
fn decode_overlays(body: &[u8]) -> CmdResult<(Vec<usize>, Vec<Overlay>, u8)> {
    let (raw, mut rgba) = split_overlay_body(body)?;
    // 하나면 객체, 여러 개(레이어)면 배열. 픽셀은 순서대로 이어 붙어 온다.
    let metas: Vec<OverlayMeta> = match serde_json::from_str::<Vec<OverlayMeta>>(raw) {
        Ok(v) => v,
        Err(_) => vec![serde_json::from_str::<OverlayMeta>(raw).map_err(err)?],
    };
    let bad_size = || "그림 크기가 맞지 않습니다".to_string();
    let first = metas.first().ok_or_else(bad_size)?;
    let sel = first.sel.clone();
    let tag = match first.kind {
        OverlayKind::Draw => frame::tag::DRAW,
        OverlayKind::Insert => frame::tag::INSERT,
    };
    let mut ovs = Vec::with_capacity(metas.len());
    for m in metas {
        let len = frame::rgba_len(m.w, m.h).filter(|&n| n != 0).ok_or_else(bad_size)?;
        let (pixels, rest) = rgba.split_at_checked(len).ok_or_else(bad_size)?;
        rgba = rest;
        ovs.push(Overlay {
            rgba: pixels.to_vec(),
            w: m.w,
            h: m.h,
            x: m.x,
            y: m.y,
            anim_in: m.anim_in,
            anim_out: m.anim_out,
            in_ms: m.in_ms,
            out_ms: m.out_ms,
        });
    }
    if !rgba.is_empty() {
        return Err(bad_size());
    }
    Ok((sel, ovs, tag))
}

/// 그리기·텍스트·이미지 덧씌우기. 큰 픽셀 데이터를 JSON 없이 그대로 받는다.
#[tauri::command]
async fn apply_overlay(app: AppHandle, request: tauri::ipc::Request<'_>) -> CmdResult<ProjectView> {
    let tauri::ipc::InvokeBody::Raw(body) = request.body() else {
        return Err("그림 데이터가 없습니다".into());
    };
    let (sel, ovs, tag) = decode_overlays(body)?;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut work = state.project.lock().frame_work();
        work.project.overlays(&sel, &ovs, tag);
        let mut p = state.project.lock();
        if !p.finish_work(work) {
            return Err("그림을 덧씌우는 동안 편집 내용이 바뀌어 적용하지 않았습니다. 다시 시도해 주세요".into());
        }
        Ok(view(&p, None, None))
    })
    .await
    .map_err(err)?
}

/// 영역 선택 중에는 녹화 틀이 숨으므로 선택 창을 먼저 찾는다. 보이는 창이 없으면 편집 창을 띄운다.
fn instance_target<W>(get: impl Fn(&'static str) -> Option<W>, visible: impl Fn(&W) -> bool) -> Option<W> {
    ["selector", "recorder", "main"].into_iter().find_map(|label| get(label).filter(&visible)).or_else(|| get("main"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    opencam_media::run_if_worker();
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if mode.as_deref() == Some(std::ffi::OsStr::new("--opencam-check-notice")) {
        // 설치 프로그램이 일반 종료와 원본 확인을 구분하도록 전용 번호를 쓴다.
        let original = args.next().is_some_and(|path| legacy_notices::check_previous(std::path::Path::new(&path)));
        std::process::exit(if original { 42 } else { 1 });
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--opencam-upgrade-notices")) {
        legacy_notices::after_install();
        return;
    }
    tauri::Builder::default()
        // 이미 켜져 있으면 새로 띄우지 않고 지금 보이는 창을 앞으로 가져온다 (가장 먼저 등록해야 한다)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let target = instance_target(|label| app.get_webview_window(label), |w| w.is_visible().unwrap_or(false));
            if let Some(w) = target {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, sc, ev| {
                    if ev.state == ShortcutState::Pressed {
                        on_hotkey(app, sc);
                    }
                })
                .build(),
        )
        .manage(AppState::new(settings::load()))
        .register_asynchronous_uri_scheme_protocol("frame", |ctx, req, responder| {
            let app = ctx.app_handle().clone();
            let path = req.uri().path().to_string();
            spawn_frame_job(move || {
                let resp = match frame_png(&app, &path) {
                    Some(png) => tauri::http::Response::builder()
                        .header("Content-Type", "image/png")
                        // 픽셀이 바뀌면 id가 바뀌므로 오래 캐시해도 된다
                        .header("Cache-Control", "max-age=31536000, immutable")
                        .header("Access-Control-Allow-Origin", "*")
                        .body(png),
                    None => tauri::http::Response::builder().status(404).body(vec![]),
                };
                responder.respond(resp.unwrap());
            });
        })
        .setup(|app| {
            let h = app.handle().clone();
            if let Err(e) = register_hotkeys(&h) {
                // 이 시점에는 화면이 아직 알림을 받을 준비가 안 됐으니 기억해 둔다
                eprintln!("{e}");
                *h.state::<AppState>().startup_notice.lock() = Some(e);
            }
            let on_top = h.state::<AppState>().settings.lock().always_on_top;
            if let Ok(r) = recorder_window(&h) {
                let _ = r.set_always_on_top(on_top);
                // 끄지 못해도 움직임이 잠깐 찍힐 뿐 녹화는 된다.
                let _ = disable_transitions(&r);
            }
            let root = recovery::root();
            let notice = match recovery::adopt_leftover(&root) {
                Ok(recovery::Adoption::Damaged(path)) => Some(damaged_notice(&path)),
                Err(e) => Some(format!("지난 작업을 보존했습니다. 복구를 다시 시도합니다. {e:#}")),
                _ => None,
            };
            if let Some(msg) = notice {
                let state = h.state::<AppState>();
                let mut startup = state.startup_notice.lock();
                *startup = Some(match startup.take() {
                    Some(prev) => format!("{prev}\n{msg}"),
                    None => msg,
                });
            }
            let a = h.clone();
            std::thread::Builder::new().name("opencam-autosave".into()).spawn(move || autosave_loop(a))?;
            Ok(())
        })
        .on_window_event(|window, event| {
            let app = window.app_handle();
            match (window.label(), event) {
                // 녹화 중에 틀을 옮기면 녹화 영역도 따라간다. 최소화하면 창이 화면 밖(-32000)으로 옮겨지므로 있던 자리를 계속 녹화한다.
                ("recorder", tauri::WindowEvent::Moved(_)) if !window.is_minimized().unwrap_or(false) => {
                    let state = app.state::<AppState>();
                    if let Some(r) = state.recorder.lock().as_ref()
                        && let Ok(rect) = capture_rect(app)
                    {
                        r.move_region(rect);
                    }
                }
                // 녹화 틀을 닫으면 편집 창으로 돌아간다 (녹화 중에는 닫지 않는다)
                ("recorder", tauri::WindowEvent::CloseRequested { api, .. }) => {
                    api.prevent_close();
                    let state = app.state::<AppState>();
                    if state.recorder.lock().is_none() && !state.finishing.load(Ordering::SeqCst) {
                        state.cancel_start();
                        let _ = window.emit("rec-cancel-countdown", ());
                        show_editor(app);
                    }
                }
                ("selector", tauri::WindowEvent::CloseRequested { api, .. }) => {
                    api.prevent_close();
                    restore_after_area(app, None);
                }
                // 편집 창을 닫으면 화면에 물어보고(저장 안 한 내용) 프로그램을 끝낸다
                ("main", tauri::WindowEvent::CloseRequested { api, .. }) => {
                    api.prevent_close();
                    let _ = window.emit("close-requested", ());
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            set_hole,
            monitors,
            resize_mouse_down,
            start_magnifier,
            take_startup_notice,
            recovery_list,
            recovery_thumb,
            recovery_open,
            recovery_discard,
            get_full_capture,
            set_full_capture,
            set_capture_excluded,
            capture_windows,
            capture_window_bounds,
            begin_area_selection,
            finish_area_selection,
            rec_start_epoch,
            rec_start,
            rec_stop,
            rec_pause,
            rec_status,
            rec_space_warning,
            rec_snapshot_global_active,
            rec_save_image,
            show_recorder,
            quit_app,
            get_settings,
            auto_edit_memory_mb,
            set_settings,
            update_settings,
            project_view,
            project_dirty,
            undo_enabled,
            edit,
            trim_bounds,
            default_save_path,
            pick_save_path,
            pick_folder,
            export_conflicts,
            export_project,
            export_project_fit,
            estimate_size,
            reveal_file,
            delete_file,
            filter_preview,
            apply_overlay,
            zoom_preview,
            pick_open_files,
            probe_video,
            video_frame,
            import_files,
            import_video,
            append_files,
            new_blank,
            make_collage,
            cancel_export,
            list_files,
            rename_file,
            file_bytes,
            copy_frame_image,
            clipboard_image_png,
            save_frame_image,
            export_frames,
            pick_save_file,
            pick_file,
            readme_text,
            save_readme,
            export_settings,
            import_settings,
            summary_preview,
            copy_files_to_clipboard,
            recent_list,
            remove_recent_file,
            clear_recent_files,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_frames(v: u8) -> Vec<frame::Frame> {
        vec![frame::Frame::from_rgba(1, 1, &[v, 0, 0, 255], 100)]
    }

    fn open_target(state: &AppState) -> OpenTarget {
        let p = state.project.lock();
        OpenTarget { revision: p.revision, dirty: p.dirty }
    }

    /// 번호를 모두 읽은 원본
    fn opened_files(versions: &[&str]) -> OpenKind {
        OpenKind::Files(Originals { versions: versions.iter().map(|v| v.to_string()).collect(), unverified: vec![] })
    }

    #[test]
    fn quit_requires_the_same_project_and_discard_decision() {
        let state = AppState::new(Settings::default());
        let empty = open_target(&state);
        state.project.lock().load(open_frames(1));
        let clean = open_target(&state);
        state.project.lock().dirty = true;
        for stale in [empty, clean] {
            assert!(prepare_quit(&state, stale).is_err());
            assert!(!state.recovery_stop.load(Ordering::SeqCst));
            assert_eq!(state.project.lock().frames_for_autosave().len(), 1);
        }
        prepare_quit(&state, open_target(&state)).unwrap();
        assert!(state.recovery_stop.load(Ordering::SeqCst));
    }

    #[test]
    fn export_rejects_matching_indices_after_switching_projects() {
        let mut p = Project::default();
        p.load(open_frames(1));
        let before = p.revision;
        p.load(open_frames(2));
        for indices in [&[0][..], &[0, 0]] {
            assert!(frames_for_export(&p, before, indices).is_err());
            assert_eq!(frames_for_export(&p, p.revision, indices).unwrap()[0].rgba()[0], 2);
        }
        assert!(frames_for_export(&p, p.revision, &[0, 1]).is_err());
    }

    #[test]
    fn imported_settings_preserve_recent_files_and_only_commit_after_saving() {
        let current = Mutex::new(Settings { recent_files: vec!["최근.gif".into()], ..Settings::default() });
        let imported = settings::from_json(
            r#"{"fps":24,"recentFiles":["옛 파일.gif"],"recDirectSave":false,"recDirectSaveAudio":true}"#,
        )
        .unwrap();
        let old_fps = current.lock().fps;
        assert!(commit_settings(&current, imported.clone(), |_| anyhow::bail!("저장 실패")).is_err());
        assert_eq!(current.lock().fps, old_fps);
        commit_settings(&current, imported, |saved| {
            assert_eq!(saved.recent_files, ["최근.gif"]);
            assert!(!saved.rec_direct_save_audio);
            Ok(())
        })
        .unwrap();
        let actual = current.lock();
        assert_eq!(actual.fps, 24);
        assert_eq!(actual.recent_files, ["최근.gif"]);
        assert!(!actual.rec_direct_save_audio);
    }

    #[test]
    fn imported_settings_report_the_hotkey_problem_beside_the_applied_values() {
        let result = ImportedSettings {
            settings: Settings { fps: 24, ..Settings::default() },
            hotkey_error: Some("단축키를 등록하지 못했습니다".into()),
        };
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(json["settings"]["fps"], 24);
        assert_eq!(json["hotkeyError"], "단축키를 등록하지 못했습니다");
        let json = serde_json::to_value(ImportedSettings { hotkey_error: None, ..result }).unwrap();
        assert!(json["hotkeyError"].is_null());
    }

    #[test]
    fn recorder_changes_only_its_own_fields_on_the_latest_settings() {
        let patch = |json: &str| serde_json::from_str::<SettingsPatch>(json).unwrap();
        let current = Mutex::new(Settings {
            fps: 30,
            rec_direct_save: true,
            rec_direct_save_audio: true,
            recent_files: vec!["최근.gif".into()],
            ..Settings::default()
        });
        // 설정 창이 소리를 끈 뒤, 이를 아직 모르는 녹화 창이 커서와 FPS를 바꾼다.
        current.lock().rec_direct_save_audio = false;
        for change in [r#"{"captureCursor":true}"#, r#"{"fps":24,"recentFiles":[]}"#] {
            change_settings(&current, |now| merge_settings(now, patch(change)), |_| Ok(())).unwrap();
        }
        let expected = Settings {
            fps: 24,
            capture_cursor: true,
            rec_direct_save: true,
            recent_files: vec!["최근.gif".into()],
            ..Settings::default()
        };
        let json = |s: &Settings| serde_json::to_value(s).unwrap();
        assert_eq!(json(&current.lock()), json(&expected));
        assert!(check_recording_audio(&current.lock(), true).is_err());

        // 이름·값이 틀리거나 파일에 쓰지 못하면 아무것도 바꾸지 않는다.
        for bad in [r#"{"captureCursor":false,"없는설정":1}"#, r#"{"captureCursor":false,"fps":"빠르게"}"#] {
            let result = change_settings(&current, |now| merge_settings(now, patch(bad)), |_| unreachable!());
            assert!(result.is_err());
        }
        let failed = change_settings(
            &current,
            |now| merge_settings(now, patch(r#"{"recDirectSaveAudio":true}"#)),
            |_| anyhow::bail!("저장 실패"),
        );
        assert!(failed.is_err());
        assert_eq!(json(&current.lock()), json(&expected));

        // MP4 저장을 끄면 소리도 꺼지고, 다시 MP4만 켜도 소리는 돌아오지 않는다.
        for change in [r#"{"recDirectSaveAudio":true}"#, r#"{"recDirectSave":false}"#, r#"{"recDirectSave":true}"#] {
            change_settings(&current, |now| merge_settings(now, patch(change)), |_| Ok(())).unwrap();
        }
        let actual = current.lock();
        assert!(actual.rec_direct_save && !actual.rec_direct_save_audio);
    }

    #[test]
    fn recording_audio_must_match_the_display_even_after_import() {
        let mut s = settings::from_json(r#"{"recDirectSave":false,"recDirectSaveAudio":true}"#).unwrap();
        assert!(!s.rec_direct_save_audio);
        s.rec_direct_save = true;
        assert!(check_recording_audio(&s, false).is_ok());
        assert!(check_recording_audio(&s, true).is_err());
        s.rec_direct_save_audio = true;
        assert!(check_recording_audio(&s, false).is_err());
        assert!(check_recording_audio(&s, true).is_ok());
    }

    #[test]
    fn unreadable_saved_id_protects_the_exported_revision_only() {
        for changed in [true, false] {
            let project = Mutex::new(Project::default());
            project.lock().load(open_frames(1));
            let result = write_protected(&project, &export::Overwrites::new(), || {
                if changed {
                    project.lock().load(open_frames(2));
                }
                Err::<(), _>(anyhow::anyhow!("파일 번호 읽기 실패").context(export::UnverifiedMove("저장.png".into())))
            });
            assert!(result.is_err());
            assert_eq!(project.lock().dirty, !changed);
        }
    }

    #[cfg(windows)]
    #[test]
    fn unverified_document_keeps_the_project_state_but_an_unverified_image_protects_it() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("opencam_unverified_document_{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        for (n, kind) in ["설정", "안내 문서", "그림"].into_iter().enumerate() {
            for existing in [true, false] {
                let state = AppState::new(Settings::default());
                let work = dir.join(format!("작업_{n}_{existing}.png"));
                fs::write(&work, b"work").unwrap();
                {
                    let mut p = state.project.lock();
                    p.load(open_frames(1));
                    let revision = p.revision;
                    p.mark_saved(revision, [export::media_version_at(&work).unwrap()]);
                }
                let shown = open_target(&state);
                let folder = dir.join(format!("{n}_{existing}"));
                fs::create_dir(&folder).unwrap();
                let path = folder.join("파일.png");
                if existing {
                    fs::write(&path, b"old").unwrap();
                }
                let version = export::file_version(&path).unwrap();
                let name = path.to_string_lossy().into_owned();
                // 실제 저장 경로를 그대로 쓰고, 옮긴 파일의 번호를 읽는 단계만 실패시킨다.
                export::FAIL_AFTER_MOVE.set(true);
                let error = match kind {
                    "설정" => write_settings(&state.project, name, version, Settings::default()).unwrap_err(),
                    "안내 문서" => write_readme(&state.project, Some(path.clone())).unwrap_err(),
                    _ => write_chosen(&state.project, path.clone(), version, |tmp| write_image(tmp, 1, 1, &[1, 2, 3, 255], 90))
                        .map_err(|e| format!("{e:#}"))
                        .unwrap_err(),
                };
                export::FAIL_AFTER_MOVE.set(false);
                assert!(error.contains("확인할 수 없습니다"), "{error}");
                let backup = fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).find(|p| p.is_dir());
                assert_eq!(backup.is_some(), existing, "{kind}");
                if let Some(backup) = backup {
                    assert!(error.contains(backup.to_str().unwrap()), "{error}");
                    assert_eq!(fs::read(backup.join("파일.png")).unwrap(), b"old");
                }
                // 화면은 저장된 상태로 알고 있다. 문서 때문에 새 녹화와 종료가 막히면 안 된다.
                let image = kind == "그림";
                assert_eq!(state.project.lock().dirty, image, "{kind}");
                assert_eq!(switch_to_recorder(&state, shown, || Err("창 표시 중단".into()), || {}).unwrap_err() == "창 표시 중단", !image);
                assert_eq!(prepare_quit(&state, shown).is_ok(), !image, "{kind}");
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn permanent_clear_needs_consent_only_when_undo_is_really_off() {
        let op = |json: &str| serde_json::from_str::<EditOp>(json).unwrap();
        let mut p = Project::default();
        p.load([open_frames(1), open_frames(2)].concat());
        for name in ["delete", "cut"] {
            let all = op(&format!(r#"{{"op":"{name}","sel":[0,1]}}"#));
            let one = op(&format!(r#"{{"op":"{name}","sel":[1]}}"#));
            let agreed = op(&format!(r#"{{"op":"{name}","sel":[0,1],"permanent":true}}"#));
            p.set_undo_enabled(false);
            assert!(check_edit(&p, &all).is_err());
            assert!(check_edit(&p, &one).is_ok() && check_edit(&p, &agreed).is_ok());
            p.set_undo_enabled(true);
            assert!(check_edit(&p, &all).is_ok());
        }
    }

    #[test]
    fn view_reports_history_that_would_clear_the_timeline() {
        let mut p = Project::default();
        p.set_undo_enabled(true);
        p.load(open_frames(1));
        p.cut(&[0]);
        p.set_undo_enabled(false);
        let shown = view(&p, None, None);
        assert!(shown.can_undo && !shown.undo_clears && !shown.can_redo && !shown.redo_clears);
        assert!(p.undo());
        let shown = view(&p, None, None);
        assert!(!shown.can_undo && shown.can_redo && shown.redo_clears);
        assert!(p.redo() && p.paste(0));
        let shown = view(&p, None, None);
        assert!(shown.can_undo && shown.undo_clears && !shown.can_redo);
    }

    #[test]
    fn unverified_rename_protects_only_the_current_save() {
        let mut p = Project::default();
        p.mark_saved(p.revision, ["old".into()]);
        assert!(track_renamed_file(&mut p, "other", None).is_err());
        assert!(!p.dirty);
        assert!(track_renamed_file(&mut p, "old", None).is_err());
        assert!(p.dirty);
    }

    #[test]
    fn cancelled_recycle_keeps_original_state_only_for_unchanged_files() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("opencam_cancel_recycle_{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let files = ["1.png", "2.png"].map(|name| dir.join(name));
        let versions = files.each_ref().map(|path| {
            fs::write(path, b"original").unwrap();
            export::media_version_at(path).unwrap()
        });
        let project = Mutex::new(Project::default());
        project.lock().mark_saved(0, versions.clone());
        let cancel = || {
            delete_project_file(&project, files[1].to_str().unwrap(), &versions[1], true, |_| recycle_result(0, true))
        };
        assert_eq!(cancel(), Err(String::new()));
        assert!(!project.lock().dirty);
        delete_project_file(&project, files[0].to_str().unwrap(), &versions[0], false, |_| unreachable!()).unwrap();
        assert_eq!(cancel(), Err(String::new()));
        assert!(project.lock().dirty);
        project.lock().mark_saved(0, versions.clone());
        let changed = delete_project_file(&project, files[1].to_str().unwrap(), &versions[1], true, |path| {
            fs::rename(path, dir.join("moved.png")).unwrap();
            fs::write(path, b"changed").unwrap();
            recycle_result(0, true)
        });
        assert_eq!(changed, Err(String::new()));
        assert!(project.lock().dirty);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn switch_second_launch_only_focuses_a_visible_window() {
        let target = |shown: &[&str]| instance_target(Some, |label| shown.contains(label));
        assert_eq!(target(&["selector"]), Some("selector"));
        assert_eq!(target(&["selector", "recorder"]), Some("selector"));
        assert_eq!(target(&["recorder"]), Some("recorder"));
        assert_eq!(target(&["main"]), Some("main"));
        // 창을 띄우지 못해 모두 숨었어도 다시 실행하면 편집 창으로 돌아올 수 있다.
        assert_eq!(target(&[]), Some("main"));
    }

    #[test]
    fn closing_recorder_invalidates_waiting_and_in_flight_starts() {
        let state = AppState::new(Settings::default());
        let first = state.start_epoch.load(Ordering::SeqCst);
        state.cancel_start();
        assert!(state.begin_start(first).unwrap().is_none());
        let second = state.start_epoch.load(Ordering::SeqCst);
        let permit = state.begin_start(second).unwrap().unwrap();
        state.cancel_start();
        assert!(*state.preparing.lock() == Preparation::Cancelled);
        // 창을 닫았다 다시 열어 새로 누른 시작은 까닭을 알리고, 취소된 옛 요청은 조용히 끝낸다.
        let third = state.start_epoch.load(Ordering::SeqCst);
        assert_eq!(state.begin_start(third).err().as_deref(), Some(START_CLEANUP));
        assert!(state.begin_start(second).unwrap().is_none());
        assert!(*state.preparing.lock() == Preparation::Cancelled);
        drop(permit);
        assert!(state.begin_start(second).unwrap().is_none());
        assert!(state.begin_start(third).unwrap().is_some());
    }

    #[test]
    fn record_key_cancels_once_and_never_requests_a_start_during_cleanup() {
        let state = AppState::new(Settings::default());
        assert!(state.press_record_key() == Preparation::Idle);
        assert!(*state.preparing.lock() == Preparation::Idle);
        let permit = state.begin_start(0).unwrap().unwrap();
        assert!(state.press_record_key() == Preparation::Checking);
        for _ in 0..2 {
            assert!(state.press_record_key() == Preparation::Cancelled);
            assert!(*state.preparing.lock() == Preparation::Cancelled);
        }
        drop(permit);
        assert!(state.press_record_key() == Preparation::Idle);
        assert!(state.begin_start(0).unwrap().is_some());
    }

    #[test]
    fn switch_open_after_cancelling_preparation_does_not_wait_for_cleanup() {
        let state = AppState::new(Settings::default());
        let target = open_target(&state);
        let _permit = StartPermit::acquire(&state.preparing).unwrap();
        assert!(*state.preparing.lock() == Preparation::Checking);
        assert!(begin_open(&state, target, false).is_err());
        assert!(start_editing(&state, target, open_frames(1), None, OpenKind::New).is_err());
        assert!(state.preparing.lock().cancel());
        assert!(*state.preparing.lock() == Preparation::Cancelled);
        begin_open(&state, target, false).unwrap();
        let opened = start_editing(&state, target, open_frames(2), None, OpenKind::New).unwrap();
        assert!(opened.dirty);
        assert_eq!(state.project.lock().frames[0].rgba()[0], 2);
        assert!(*state.preparing.lock() == Preparation::Cancelled);
        assert!(StartPermit::acquire(&state.preparing).is_none());
    }

    #[test]
    fn switch_to_recorder_rechecks_edits_after_showing_the_window() {
        let state = AppState::new(Settings::default());
        state.project.lock().load(open_frames(1));
        let expected = open_target(&state);
        let mut hidden = false;
        let result = switch_to_recorder(&state, expected, || {
            // 창을 띄우는 동안 다른 편집이 먼저 끝난다.
            state.project.try_lock().unwrap().set_delay(&[0], 250);
            Ok(())
        }, || hidden = true);
        assert!(result.is_err() && hidden);
        assert!(!state.recovery_stop.load(Ordering::SeqCst));
        let p = state.project.lock();
        assert!(p.dirty && p.can_undo());
        assert_eq!(p.frames_for_autosave()[0].delay_ms, 250);
    }

    #[test]
    fn late_open_cannot_replace_recording_undo_or_autosave() {
        let state = AppState::new(Settings::default());
        let before = open_target(&state);
        let (reading, wait) = std::sync::mpsc::channel();
        let (finish, resume) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let s = &state;
            let job = scope.spawn(move || {
                begin_open(s, before, false).unwrap();
                reading.send(()).unwrap();
                resume.recv().unwrap();
                start_editing(s, before, open_frames(1), None, opened_files(&["old"]))
            });
            wait.recv().unwrap();
            {
                let mut p = state.project.lock();
                p.load(vec![]); // 녹화 틀로 복귀
                p.load(open_frames(2));
                let revision = p.revision;
                p.mark_saved(revision, ["new".into()]);
                p.set_delay(&[0], 200);
            }
            let now = open_target(&state);
            finish.send(()).unwrap();
            assert!(job.join().unwrap().is_err());
            assert!(begin_open(&state, before, false).is_err());
            let mut p = state.project.lock();
            assert_eq!(p.revision, now.revision);
            assert!(p.dirty && p.is_saved_file("new") && !p.is_saved_file("old"));
            assert_eq!(p.frames_for_autosave()[0].rgba()[0], 2);
            assert_eq!(p.frames_for_autosave()[0].delay_ms, 200);
            assert!(p.undo());
            assert_eq!(p.frames[0].delay_ms, 100);
        });
    }

    #[test]
    fn open_rechecks_recording_and_recovery_before_commit() {
        let state = AppState::new(Settings::default());
        let before = open_target(&state);
        begin_open(&state, before, false).unwrap();
        let blocked = || {
            assert!(begin_open(&state, before, false).is_err());
            assert!(start_editing(&state, before, open_frames(1), None, OpenKind::New).is_err());
            assert!(state.project.lock().frames.is_empty());
        };
        let preparing = StartPermit::acquire(&state.preparing).unwrap();
        blocked();
        drop(preparing);
        // 4×4 합성 화면만 쓰고 장치와 파일은 열지 않는다.
        *state.recorder.lock() = Some(recorder::tests::start_static(true, None, Some(180)));
        blocked();
        let rec = state.recorder.lock().take().unwrap();
        rec.stop();
        for flag in [&state.finishing, &state.recovery_stop, &state.append_busy] {
            flag.store(true, Ordering::SeqCst);
            blocked();
            flag.store(false, Ordering::SeqCst);
        }
        accept_recovery(&mut state.project.lock(), before.revision, open_frames(3), true).unwrap();
        assert!(start_editing(&state, before, open_frames(1), None, OpenKind::New).is_err());
        let p = state.project.lock();
        assert!(p.dirty && p.frames_for_autosave().is_empty());
        assert_eq!(p.frames[0].rgba()[0], 3);
    }

    #[test]
    fn open_respects_saved_file_protection_and_collage_undo() {
        let state = AppState::new(Settings::default());
        let first = open_target(&state);
        let opened = start_editing(&state, first, open_frames(1), None, opened_files(&["a"])).unwrap();
        assert!(!opened.dirty && !opened.can_undo);
        let saved = open_target(&state);
        assert_eq!(begin_open(&state, saved, true).unwrap()[0].rgba()[0], 1);
        state.project.lock().deleting_file("a");
        assert!(start_editing(&state, saved, open_frames(2), None, OpenKind::Edit).is_err());
        let target = open_target(&state);
        let collage = start_editing(&state, target, open_frames(2), None, OpenKind::Edit).unwrap();
        assert!(collage.dirty && collage.can_undo);
        assert!(start_editing(&state, target, open_frames(3), None, OpenKind::New).is_err());
        assert_eq!(state.project.lock().frames[0].rgba()[0], 2);
        assert!(state.project.lock().undo());
        assert_eq!(state.project.lock().frames[0].rgba()[0], 1);
        let blank = start_editing(&state, open_target(&state), open_frames(4), None, OpenKind::New).unwrap();
        assert!(blank.dirty && !blank.can_undo && !blank.can_redo);
    }

    #[test]
    fn unverified_originals_protect_the_opened_work_until_a_full_save() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("opencam_unverified_original_{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        // 만들지 않은 파일은 번호를 읽을 수 없다. 프레임은 정상으로 읽힌 것으로 한다.
        let cases: [(&[&str], &[&str]); 6] = [
            (&["그림.webp"], &["그림.webp"]),
            (&["1.png", "2.png", "3.png"], &["2.png"]),
            (&["1.png", "2.png", "3.png"], &["1.png", "2.png", "3.png"]),
            (&["영상.mp4"], &["영상.mp4"]),
            (&["1.png", "2.png"], &[]),
            (&["영상.mp4"], &[]),
        ];
        for (names, missing) in cases {
            let paths: Vec<_> = names.iter().map(|n| path(n)).collect();
            for name in names.iter().filter(|n| !missing.contains(n)) {
                fs::write(dir.join(name), name.as_bytes()).unwrap();
            }
            for warning in [None, Some("앞쪽만 불러왔습니다".to_string())] {
                let state = AppState::new(Settings::default());
                let originals = Originals::read(&paths);
                assert_eq!(originals.unverified, missing);
                let kind = OpenKind::Files(originals);
                let opened = start_editing(&state, open_target(&state), open_frames(1), warning.clone(), kind).unwrap();
                assert_eq!(opened.dirty, !missing.is_empty());
                let message = opened.message.unwrap_or_default();
                assert!(message.starts_with(warning.as_deref().unwrap_or_default()));
                match missing {
                    [] => assert_eq!(message, warning.unwrap_or_default()),
                    [first, ..] => assert!(message.contains(first) && message.contains("보호합니다"), "{message}"),
                }
                assert_eq!(message.contains("외 2개"), missing.len() == 3);

                // 화면이 저장된 작업으로 잘못 알고 있어도 버리지 못한다.
                let clean = OpenTarget { revision: opened.revision, dirty: false };
                assert_eq!(begin_open(&state, clean, false).is_ok(), missing.is_empty());
                // 번호를 읽은 다른 원본은 그대로 찾고, 지우면 보호한다.
                for name in names.iter().filter(|n| !missing.contains(n)) {
                    let version = export::media_version_at(&dir.join(name)).unwrap();
                    assert!(state.project.lock().is_saved_file(&version));
                    state.project.lock().deleting_file(&version);
                    assert!(state.project.lock().dirty);
                }
                // 전체를 저장하면 풀린다.
                state.project.lock().mark_saved(opened.revision, ["saved".into()]);
                begin_open(&state, clean, false).unwrap();
            }
            for name in names.iter().filter(|n| !missing.contains(n)) {
                fs::remove_file(dir.join(name)).unwrap();
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn afterimage_preview_matches_the_selected_frames_and_filter_order() {
        let trail = Filter::Afterimage { strength: 50.0 };
        let key = Filter::ChromaKey { color: [0, 255, 0], range: 10.0, adjacent: false, replace: None };
        let check = |i: usize, sel: &[usize], filters: &[Filter], expected: [u8; 4]| {
            let mut p = Project::default();
            p.load(
                [[0, 255, 0, 255], [255, 255, 255, 255], [255, 0, 0, 255], [0, 0, 0, 255]]
                    .iter()
                    .map(|color| frame::Frame::from_rgba(4, 4, &color.repeat(16), 100))
                    .collect(),
            );
            let preview = filter_pixels(&p.frames[i], &p.preview_history(i, sel), filters, 4, 4);
            p.apply_filters(sel, filters);
            assert_eq!(preview, p.frames[i].rgba());
            assert_eq!(preview, expected.repeat(16));
        };
        let one = std::slice::from_ref(&trail);
        check(0, &[], one, [0, 255, 0, 255]);
        check(3, &[3], one, [0, 0, 0, 255]);
        check(3, &[3, 1, 1], one, [128, 128, 128, 255]);
        check(2, &[0, 2], &[trail.clone(), key.clone()], [128, 128, 0, 255]);
        check(2, &[0, 2], &[key, trail], [128, 128, 0, 128]);
    }

    #[test]
    fn embedded_readme_matches_distribution_and_saved_copy() {
        let bundled = include_str!("../target/distribution/README.txt");
        assert_eq!(readme_text().unwrap().as_bytes(), bundled.as_bytes());
        let project = Mutex::default();
        assert!(!write_readme(&project, None).unwrap());
        let path = std::env::temp_dir().join(format!("OpenCam 안내 {}.txt", std::process::id()));
        assert!(write_readme(&project, Some(path.clone())).unwrap());
        let saved = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(saved, bundled.as_bytes());
    }

    #[test]
    fn frame_export_keeps_alpha_or_uses_white_background() {
        let dir = std::env::temp_dir().join(format!("opencam_frame_export_{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let pixels = [5, 20, 90, 0].repeat(16 * 16);
        for ext in ["png", "jpg", "bmp", "webp"] {
            let path = dir.join(format!("시험 그림_0001.{ext}"));
            export::write_files(std::slice::from_ref(&path), None, || Ok(()), |_, p| write_image(p, 16, 16, &pixels, 95))
                .unwrap();
            let image = image::open(path).unwrap().into_rgba8();
            assert_eq!(image.dimensions(), (16, 16));
            if matches!(ext, "jpg" | "bmp") {
                assert!(image.pixels().all(|p| p.0 == [255; 4]));
            } else {
                assert!(image.pixels().all(|p| p.0[3] == 0));
            }
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn overlay_body_splits_layers_and_checks_the_exact_size() {
        let body =
            |info: &str, pixels: &[u8]| [&(info.len() as u32).to_le_bytes()[..], info.as_bytes(), pixels].concat();
        let first = r#"{"sel":[1,3],"w":1,"h":2,"x":0,"y":1,"kind":"draw"}"#;
        let second = r#"{"sel":[],"w":1,"h":1,"x":-0.5,"y":0}"#;
        let info = format!("[{first},{second}]");
        let rgba: Vec<u8> = (0..12).collect();
        let (sel, layers, tag) = decode_overlays(&body(&info, &rgba)).unwrap();
        assert_eq!(sel, [1, 3]);
        assert_eq!(tag, frame::tag::DRAW);
        assert_eq!(layers[0].rgba, rgba[..8]);
        assert_eq!(layers[1].rgba, rgba[8..]);
        assert_eq!(decode_overlays(&body(second, &rgba[..4])).unwrap().2, frame::tag::INSERT);
        assert!(decode_overlays(&body(&info, &rgba[..11])).is_err());
        assert!(decode_overlays(&body(first, &rgba)).is_err());
        for (w, h) in [(0, 2), (1, 0), (65536, 65536), (u32::MAX, u32::MAX)] {
            let invalid = format!(r#"{{"sel":[],"w":{w},"h":{h},"x":0,"y":0}}"#);
            assert!(decode_overlays(&body(&invalid, &[])).is_err());
        }
    }

    #[test]
    fn save_dialog_overrides_change_only_the_copy() {
        let s = Settings::default();
        let mut fmt = serde_json::Map::new();
        fmt.insert("webpLossless".into(), serde_json::Value::Bool(!s.webp_lossless));
        fmt.insert("없는이름".into(), serde_json::Value::Bool(true));
        let changed = with_overrides(s.clone(), Some(fmt));
        assert_eq!(changed.webp_lossless, !s.webp_lossless);
        assert_eq!(changed.fps, s.fps);
        // 값의 종류가 틀리면 원래 설정 그대로
        let mut bad = serde_json::Map::new();
        bad.insert("webpLossless".into(), serde_json::Value::String("예".into()));
        assert_eq!(with_overrides(s.clone(), Some(bad)).webp_lossless, s.webp_lossless);
    }

    #[test]
    fn dropfiles_payload_is_utf16_double_null_terminated() {
        let p = Path::new(r"C:\out\a.gif");
        let buf = build_dropfiles_payload(&[p]);
        assert_eq!(&buf[0..4], &20u32.to_le_bytes());
        assert_eq!(&buf[16..20], &1u32.to_le_bytes());
        let tail: Vec<u16> = buf[20..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let expected: Vec<u16> = r"C:\out\a.gif".encode_utf16().chain([0, 0]).collect();
        assert_eq!(tail, expected);
    }

    #[test]
    fn frame_request_does_not_block_parallel_edit() {
        use std::sync::{Arc, mpsc};
        use std::time::Duration;

        let timeout = Duration::from_secs(20);
        // 전역 풀을 바꾸지 않고 Rayon 스레드가 하나뿐인 상황을 만든다.
        let edit_pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap());
        let mut p = Project::default();
        let px = [20, 40, 60, 255].repeat(320 * 240);
        p.load((0..3).map(|_| frame::Frame::from_rgba(320, 240, &px, 100)).collect());
        // 첫 장은 편집하지 않아 이미지 요청의 id가 그대로 남는다.
        let path = format!("/{}/t", p.frames[0].id);
        let project = Arc::new(Mutex::new(p));
        let (locked_tx, locked_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        let (edited_tx, edited_rx) = mpsc::channel();
        let edit_project = Arc::clone(&project);
        let pool = Arc::clone(&edit_pool);
        // 실패해도 이 스레드와 지역 풀만 남고, 다른 테스트의 전역 풀은 막지 않는다.
        let editor = std::thread::spawn(move || {
            let mut guard = edit_project.lock();
            let _ = locked_tx.send(());
            go_rx.recv_timeout(timeout).expect("편집 시작 신호를 받지 못했습니다");
            // 스레드 사이로 잠금 가드를 옮기지 않고 Project만 빌려 준다.
            let p = &mut *guard;
            pool.install(|| p.apply_filters(&[1, 2], &[Filter::Invert]));
            let pixel = p.frames[1].rgba()[..4].to_vec();
            drop(guard);
            let _ = edited_tx.send(pixel);
        });

        locked_rx.recv_timeout(timeout).expect("편집이 프로젝트 잠금을 잡지 못했습니다");
        let (started_tx, started_rx) = mpsc::channel();
        let (png_tx, png_rx) = mpsc::channel();
        edit_pool.install(|| {
            spawn_frame_job(move || {
                let _ = started_tx.send(());
                let png = frame_png_from(&project, &path);
                let _ = png_tx.send(png);
            });
        });
        started_rx.recv_timeout(timeout).expect("프레임 이미지 요청이 시작되지 않았습니다");
        std::thread::sleep(Duration::from_millis(200));
        go_tx.send(()).expect("편집 시작 신호를 보내지 못했습니다");

        let pixel = edited_rx
            .recv_timeout(timeout)
            .expect("이미지 요청이 Rayon 스레드를 막아 편집이 끝나지 않았습니다");
        assert_eq!(pixel, [235, 215, 195, 255]);
        let png = png_rx
            .recv_timeout(timeout)
            .expect("편집 뒤에도 프레임 이미지 요청이 끝나지 않았습니다")
            .expect("편집하지 않은 프레임의 PNG가 없습니다");
        let image = image::load_from_memory(&png).expect("프레임 이미지를 PNG로 읽지 못했습니다").into_rgba8();
        assert_eq!(image.dimensions(), (160, 120));
        assert_eq!(image.get_pixel(80, 60).0, [20, 40, 60, 255]);
        editor.join().expect("편집 스레드가 끝나지 못했습니다");
    }

    #[test]
    fn append_memory_limit_skips_following_files() {
        let paths = ["동영상/먼저.mp4", "그림/다음.png", "마지막.webm"].map(str::to_string);
        // 경고 문구가 없어도 메모리 한도 표시를 따른다.
        for message in [Some("메모리 한도에 걸렸습니다"), None] {
            let mut calls = 0;
            let (frames, skipped, warning) = collect_append_files(&paths, usize::MAX, |k, path, left| {
                calls += 1;
                assert_eq!(k, 0);
                assert_eq!(path, paths[0].as_str());
                assert_eq!(left, usize::MAX);
                Ok(import::Loaded {
                    frames: vec![frame::Frame::from_rgba(1, 1, &[255; 4], 100)],
                    warning: message.map(str::to_string),
                    memory_limited: true,
                })
            });
            assert_eq!(calls, 1);
            assert_eq!(frames.len(), 1);
            assert_eq!(skipped.len(), 2);
            assert_eq!(skipped[0].name, "다음.png");
            assert_eq!(skipped[1].name, "마지막.webm");
            assert!(skipped.iter().all(|s| s.reason == "편집 메모리 한도에 닿았습니다"));
            assert_eq!(warning, message.map(|m| format!("먼저.mp4: {m}")));
        }
    }

    #[test]
    fn append_exhausted_bytes_skips_following_files() {
        let paths = ["먼저.png", "다음.png"].map(str::to_string);
        let f = frame::Frame::from_rgba(1, 1, &[255; 4], 100);
        let max = f.packed_bytes();
        let mut calls = 0;
        let (frames, skipped, warning) = collect_append_files(&paths, max, |_, _, left| {
            calls += 1;
            assert_eq!(left, max);
            Ok(import::Loaded { frames: vec![f.clone()], warning: None, memory_limited: false })
        });
        assert_eq!(calls, 1);
        assert_eq!(frames.len(), 1);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].name, "다음.png");
        assert_eq!(skipped[0].reason, "편집 메모리 한도에 닿았습니다");
        assert!(warning.is_none());
    }

    #[test]
    fn append_partial_warnings_keep_all_files_and_messages() {
        let paths = ["동영상/먼저.mp4", "동영상/다음.webm", "그림/마지막.png"].map(str::to_string);
        let messages = [
            Some("동영상을 끝까지 읽지 못해 앞쪽 1장만 불러왔습니다: 데이터가 끊겼습니다"),
            Some("일부 장면이 빠지거나 깨졌을 수 있습니다"),
            None,
        ];
        let f = frame::Frame::from_rgba(1, 1, &[255; 4], 100);
        let max = f.packed_bytes() * 4;
        let mut calls = 0;
        let (frames, skipped, warning) = collect_append_files(&paths, max, |k, path, left| {
            assert_eq!(k, calls);
            assert_eq!(path, paths[k].as_str());
            assert_eq!(left, max - f.packed_bytes() * k);
            calls += 1;
            Ok(import::Loaded {
                frames: vec![f.clone()],
                warning: messages[k].map(str::to_string),
                memory_limited: false,
            })
        });
        assert_eq!(calls, 3);
        assert_eq!(frames.len(), 3);
        assert!(skipped.is_empty());
        assert_eq!(
            warning.as_deref(),
            Some("먼저.mp4: 동영상을 끝까지 읽지 못해 앞쪽 1장만 불러왔습니다: 데이터가 끊겼습니다\n다음.webm: 일부 장면이 빠지거나 깨졌을 수 있습니다")
        );
    }

    #[test]
    fn append_rejects_results_from_another_project() {
        let mut p = Project::default();
        p.load(vec![]);
        let started = p.generation;
        assert!(check_append_generation(started, p.generation).is_ok());
        // 내용·크기가 같아도 새로 연 작업이면 지난 결과를 받지 않는다. 비우기도 같다.
        p.load(vec![]);
        assert!(check_append_generation(started, p.generation).is_err());
        let next = p.generation;
        p.load(vec![]);
        assert!(check_append_generation(next, p.generation).is_err());
    }

    #[test]
    fn append_rejects_overlapping_calls_and_releases_on_error() {
        let busy = AtomicBool::new(false);
        let permit = AppendPermit::acquire(&busy).unwrap();
        assert!(AppendPermit::acquire(&busy).is_err());
        drop(permit);
        let fail = || -> CmdResult<()> {
            let _permit = AppendPermit::acquire(&busy)?;
            Err("파일을 읽지 못했습니다".into())
        };
        assert!(fail().is_err());
        assert!(!busy.load(Ordering::SeqCst));
        assert!(AppendPermit::acquire(&busy).is_ok());
    }

    #[test]
    fn ctrl_prtsc_shortcut_parses_and_is_disabled_for_old_settings() {
        let shortcut: Shortcut = "Ctrl+PrintScreen".parse().unwrap();
        let alternate: Shortcut = "Control+PrintScreen".parse().unwrap();
        assert_eq!(shortcut, alternate);
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.hotkey_ctrl_prtsc);
    }

    #[test]
    fn selection_bounds_handle_negative_monitors_and_overflow() {
        let desktop = Rect { x: -1920, y: -200, w: 4480, h: 1640 };
        assert!(area_inside_desktop(Rect { x: -1800, y: -100, w: 400, h: 300 }, desktop));
        assert!(area_inside_desktop(Rect { x: -100, y: 0, w: 300, h: 200 }, desktop));
        assert!(!area_inside_desktop(Rect { x: -1921, y: 0, w: 20, h: 20 }, desktop));
        assert!(!area_inside_desktop(Rect { x: 2550, y: 0, w: 20, h: 20 }, desktop));
        assert!(!area_inside_desktop(Rect { x: 0, y: 0, w: 15, h: 20 }, desktop));
        assert!(!area_inside_desktop(Rect { x: i32::MAX, y: 0, w: i32::MAX, h: 20 }, desktop));
    }

    #[test]
    fn selection_must_not_reach_gaps_between_monitors() {
        // 왼쪽 1920×1080, 오른쪽에 더 큰 2560×1440: 왼쪽 모니터 아래(y 1080~1440)는 화면이 없다
        let monitors = [Rect { x: 0, y: 0, w: 1920, h: 1080 }, Rect { x: 1920, y: 0, w: 2560, h: 1440 }];
        assert!(area_on_monitors(Rect { x: 100, y: 100, w: 400, h: 300 }, &monitors));
        assert!(area_on_monitors(Rect { x: 1800, y: 100, w: 400, h: 300 }, &monitors), "두 모니터에 걸쳐도 다 덮임");
        assert!(!area_on_monitors(Rect { x: 100, y: 1000, w: 400, h: 300 }, &monitors), "빈 구석에 걸침");
        // 복제 화면(같은 사각형 두 번)은 한 번만 센다
        let mirrored = [monitors[0], monitors[0]];
        assert!(!area_on_monitors(Rect { x: 1800, y: 0, w: 400, h: 300 }, &mirrored));
    }

    #[test]
    fn cancelling_a_slow_start_keeps_it_cancelled_until_it_returns() {
        let state = Mutex::default();
        let first = StartPermit::acquire(&state).unwrap();
        assert!(state.lock().cancel());
        assert!(StartPermit::acquire(&state).is_none());
        assert!(state.lock().cancel());
        assert!(*state.lock() == Preparation::Cancelled);
        drop(first);
        assert!(!state.lock().cancel());
        let _next = StartPermit::acquire(&state).unwrap();
        assert!(*state.lock() == Preparation::Checking);
    }

    #[test]
    fn recording_png_preserves_pixels_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("opencam_snapshot_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("snapshot.png");
        let rgba = [12, 34, 56, 78, 90, 123, 145, 255];
        assert!(write_new_recording_png(&path, 2, 1, &rgba[..4]).is_err());
        assert!(!path.exists());
        write_new_recording_png(&path, 2, 1, &rgba).unwrap();
        assert_eq!(image::open(&path).unwrap().to_rgba8().as_raw(), &rgba);
        assert!(write_new_recording_png(&path, 2, 1, &[0; 8]).is_err());
        assert_eq!(image::open(&path).unwrap().to_rgba8().as_raw(), &rgba);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn autosave_retries_without_an_edit_after_the_lock_or_space_problem_is_gone() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::time::{Duration, Instant};

        let root = std::env::temp_dir().join(format!("opencam_retry_{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let cur = recovery::current(&root);
        let stop = AtomicBool::new(false);
        let new = |color| frame::Frame::from_rgba(1, 1, &[color, 1, 2, 255], 100);
        let (a, b) = ([new(1)], [new(2)]);
        let mut schedule = Autosave::default();
        let now = Instant::now();
        let still = Duration::from_secs(6);
        save_work(&cur, &a, true, 0, &stop).unwrap();
        schedule.finish((1, true), true, now);
        assert!(!schedule.due((1, true), still, now));
        assert!(schedule.due((2, true), still, now));
        assert!(save_work(&cur, &b, true, u64::MAX, &stop).is_err());
        assert_eq!(recovery::load(&cur).unwrap()[0].rgba()[0], 1);

        // 1차 저장은 읽을 수 있지만 목록 교체는 거부된다.
        let lock = std::fs::File::options().read(true).share_mode(1).open(cur.join("manifest.json")).unwrap();
        assert!(save_work(&cur, &b, true, 0, &stop).is_err());
        schedule.finish((2, true), false, now);
        assert!(!schedule.due((2, true), still, now + Duration::from_secs(1)));
        assert!(schedule.due((2, false), still, now));
        assert!(schedule.due((3, true), still, now));
        assert_eq!(recovery::load(&cur).unwrap()[0].rgba()[0], 1);
        assert_eq!(std::fs::read_dir(cur.join("frames")).unwrap().count(), 1);
        assert!(!cur.join("manifest.tmp").exists());
        assert!(save_work(&cur, &[], false, 0, &stop).is_err());
        drop(lock);
        assert!(schedule.due((2, true), still, now + still));
        save_work(&cur, &b, true, 0, &stop).unwrap();
        schedule.finish((2, true), true, now + still);
        assert_eq!(recovery::load(&cur).unwrap()[0].rgba()[0], 2);
        assert!(!schedule.due((2, true), still, now + still));
        save_work(&cur, &b, false, 0, &stop).unwrap();
        assert!(!cur.exists());
        save_work(&cur, &b, true, 0, &stop).unwrap();
        save_work(&cur, &[], true, 0, &stop).unwrap();
        assert!(!cur.exists());
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn recovery_cannot_replace_an_intervening_edit_or_another_recovery() {
        let mut p = Project::default();
        let make = |v| vec![frame::Frame::from_rgba(1, 1, &[v, 0, 0, 255], 100)];
        let before = p.revision;
        p.load(make(1));
        assert!(accept_recovery(&mut p, before, make(2), true).is_err());
        let now = p.revision;
        assert!(accept_recovery(&mut p, now, make(3), true).is_err());
        assert_eq!(p.frames[0].rgba()[0], 1);
        p.load(vec![]);
        assert!(accept_recovery(&mut p, before, make(4), true).is_err());
        let empty = p.revision;
        let loaded = accept_recovery(&mut p, empty, make(5), true).unwrap();
        assert!(loaded.dirty && !loaded.can_undo && !loaded.can_redo);
        assert!(accept_recovery(&mut p, empty, make(6), true).is_err());
        assert_eq!(p.frames[0].rgba()[0], 5);
    }

    #[test]
    fn recovery_keeps_the_original_until_discard_and_saves_edits_separately() {
        let root = std::env::temp_dir().join(format!("opencam_restore_{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let cur = recovery::current(&root);
        let stop = AtomicBool::new(false);
        let img = frame::Frame::from_rgba(1, 1, &[5, 10, 15, 255], 100);
        save_work(&cur, &[img.duplicate(), img.with_delay(60)], true, 0, &stop).unwrap();
        recovery::adopt_leftover(&root).unwrap();
        let id = &recovery::list(&root)[0].id;
        let dir = root.join(id);
        let mut p = Project::default();
        for _ in 0..3 {
            let rev = p.revision;
            accept_recovery(&mut p, rev, recovery::load(&dir).unwrap(), true).unwrap();
            for enabled in [true, false, true] {
                save_work(&cur, p.frames_for_autosave(), enabled, 0, &stop).unwrap();
                assert!(!cur.exists());
            }
            p.load(vec![]);
            recovery::adopt_leftover(&root).unwrap();
            assert_eq!(recovery::list(&root).len(), 1);
        }
        let rev = p.revision;
        accept_recovery(&mut p, rev, recovery::load(&dir).unwrap(), true).unwrap();
        p.set_delay(&[1], 250);
        assert!(save_work(&cur, p.frames_for_autosave(), true, u64::MAX, &stop).is_err());
        assert!(!cur.exists());
        save_work(&cur, p.frames_for_autosave(), true, 0, &stop).unwrap();
        assert_eq!(recovery::load(&cur).unwrap()[1].delay_ms, 250);
        recovery::clear_current(&cur).unwrap();
        let back = recovery::load(&dir).unwrap();
        assert_eq!(back[0].rgba(), [5, 10, 15, 255]);
        assert_eq!(back[1].delay_ms, 60);
        assert_eq!(back[0].packed_key(), back[1].packed_key());
        save_work(&cur, p.frames_for_autosave(), true, 0, &stop).unwrap();
        recovery::adopt_leftover(&root).unwrap();
        assert_eq!(recovery::list(&root).len(), 2);
        recovery::discard(&root, id).unwrap();
        let left = recovery::list(&root);
        assert_eq!(left.len(), 1);
        assert_eq!(recovery::load(&root.join(&left[0].id)).unwrap()[1].delay_ms, 250);
        recovery::discard(&root, &left[0].id).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn autosave_follows_the_setting_without_waiting_for_an_edit() {
        use std::time::Duration;
        let long = Duration::from_secs(10);
        // 바뀐 판은 3초 동안 더 안 바뀌어야 저장
        assert!(!autosave_due(Some((4, true)), (5, true), Duration::from_secs(1)));
        assert!(autosave_due(Some((4, true)), (5, true), long));
        assert!(!autosave_due(Some((5, true)), (5, true), long));
        // 꺼 둔 채 편집하다가 켜면, 다음 편집을 기다리지 않고 지금 작업을 저장한다
        assert!(autosave_due(Some((5, false)), (5, true), long));
        // 끄면 바로 지운다
        assert!(autosave_due(Some((5, true)), (5, false), long));
    }

    #[test]
    fn export_settings_writes_the_given_values() {
        // 설정 창에서 저장하지 않고 고친 값을 내보낸다 (지금 쓰는 설정을 거치지 않는다)
        let path = std::env::temp_dir().join(format!("opencam_export_settings_{}.json", std::process::id()));
        let s = Settings { fps: 23, recent_files: vec![r"C:\me\a.gif".into()], ..Settings::default() };
        std::fs::write(&path, b"old").unwrap();
        let before = export::file_version(&path).unwrap();
        std::fs::write(&path, b"other change").unwrap();
        let project = Mutex::default();
        assert!(write_settings(&project, path.to_string_lossy().into_owned(), before, s.clone()).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"other change");
        write_settings(&project, path.to_string_lossy().into_owned(), export::file_version(&path).unwrap(), s).unwrap();
        let back: Settings = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(back.fps, 23);
        // 최근 파일 경로는 내보낸 파일에 넣지 않는다
        assert!(back.recent_files.is_empty());
    }

    #[test]
    fn rename_keeps_extension_and_refuses_bad_names() {
        let rename_file = |path: String, name: String| {
            let version = export::media_version_at(Path::new(&path)).unwrap();
            rename_project_file(&Mutex::default(), path, name, version)
        };
        let dir = std::env::temp_dir().join(format!("opencam_rename_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.gif");
        std::fs::write(&a, b"x").unwrap();
        // 확장자를 안 쓰면 원래 확장자를 붙인다
        let b = rename_file(a.to_string_lossy().into_owned(), "새 이름".into()).unwrap();
        assert!(b.ends_with("새 이름.gif"));
        assert!(!a.exists());
        // 이름에 점이 있어도 확장자가 아니면 원래 확장자를 붙인다 (예전에는 확장자 없는 파일이 되어 목록에서 사라졌다)
        let dated = rename_file(b.clone(), "2026.10.29".into()).unwrap();
        assert!(dated.ends_with("2026.10.29.gif"));
        let b = rename_file(dated, "새 이름".into()).unwrap();
        // 쓸 수 없는 글자, 이미 있는 이름은 거절
        assert!(rename_file(b.clone(), "a/b".into()).is_err());
        std::fs::write(dir.join("c.gif"), b"y").unwrap();
        assert!(rename_file(b.clone(), "c".into()).is_err());
        // 대소문자만 바꾸는 것은 된다 (Windows에서는 같은 파일이라 "이미 있음"으로 보였다)
        let upper = rename_file(b.clone(), "새 이름.GIF".into()).unwrap();
        assert!(upper.ends_with("새 이름.GIF"));
        let b = rename_file(upper, "새 이름.gif".into()).unwrap();
        // 그림·동영상이 아닌 파일, 폴더, 상대 경로, 별표가 든 경로는 다루지 않는다
        std::fs::write(dir.join("memo.txt"), b"z").unwrap();
        assert!(managed_file(&dir.join("memo.txt").to_string_lossy()).is_err());
        assert!(managed_file(&dir.to_string_lossy()).is_err());
        assert!(managed_file("a.gif").is_err());
        assert!(managed_file(&dir.join("*.gif").to_string_lossy()).is_err());
        assert!(managed_file(&b).is_ok());
        assert!(rename_file(dir.join("memo.txt").to_string_lossy().into_owned(), "x".into()).is_err());
        // 목록에는 지원하는 파일만
        let names: Vec<String> =
            read_media_files(dir.to_string_lossy().into_owned()).unwrap().into_iter().map(|f| f.name).collect();
        assert_eq!(names.len(), 2);
        assert!(names.iter().all(|n| n.ends_with(".gif")));
        // 없는 폴더는 빈 목록
        assert!(read_media_files(dir.join("없음").to_string_lossy().into_owned()).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn recycling_warns_before_permanent_deletion_and_cancel_is_not_a_failure() {
        use windows::Win32::UI::Shell::FOF_WANTNUKEWARNING;
        // 실제 경고 창은 자동 검사에서 띄우지 않는다. 확인한 답은 취소 0x4C7·중단, 잠긴 파일 0x20이다.
        assert_ne!(RECYCLE_FLAGS & FOF_WANTNUKEWARNING.0 as u16, 0);
        assert_eq!(recycle_result(0, false), Ok(()));
        for code in [0, 0x4C7, 0x75] {
            assert_eq!(recycle_result(code, true), Err(String::new()));
        }
        for (code, aborted) in [(0x20, false), (0x20, true), (0x4C7, false)] {
            assert!(recycle_result(code, aborted).unwrap_err().contains("옮기지 못했습니다"));
        }
    }
}
