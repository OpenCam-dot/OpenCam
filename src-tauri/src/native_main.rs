//! 기본 앱과 같은 녹화 엔진을 쓰는 별도 Win32 창. 실행만으로는 화면이나 소리를 수집하지 않는다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// 공유 모듈에 있는 편집·저장 기능 일부는 이 실행 파일에서 쓰지 않는다.
#![allow(dead_code)]

mod audio;
mod capture;
mod collage;
mod edit_memory;
mod effects;
mod export;
mod filters;
mod frame;
mod h264;
mod import;
mod project;
mod recorder;
mod settings;
#[allow(unused_imports)]
mod simd;
mod storage;
mod superres;

use anyhow::{Result, anyhow, bail};
use capture::{CursorOptions, Rect};
use recorder::{RecordOptions, Recorder};
use settings::Settings;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const START: usize = 101;
const PAUSE: usize = 102;
const STOP: usize = 103;
const CLOSE: usize = 104;
const REFRESH: usize = 105;
const ACTION: u32 = WM_APP + 1;
const RATES: [u32; 5] = [15, 24, 30, 50, 60];
const TIMERS: [(&str, u32); 10] = [
    ("10초", 10),
    ("30초", 30),
    ("1분", 60),
    ("3분", 180),
    ("5분", 300),
    ("10분", 600),
    ("15분", 900),
    ("30분", 1800),
    ("1시간", 3600),
    ("2시간", 7200),
];

fn parse_timer(text: &str) -> Result<Option<u64>> {
    let text = text.trim();
    if text == "무제한" {
        return Ok(None);
    }
    if let Some(&(_, sec)) = TIMERS.iter().find(|(name, _)| *name == text) {
        return recorder::timer_ms(Some(sec));
    }
    let fields: Vec<_> = text.split(':').collect();
    let invalid = || anyhow!("녹화 타이머를 목록에서 고르거나 0:05:00처럼 시:분:초로 입력해 주세요.");
    let (h, m, s) = match fields.as_slice() {
        [m, s] => ("0", *m, *s),
        [h, m, s] => (*h, *m, *s),
        _ => return Err(invalid()),
    };
    let number = |v: &str| {
        if v.len() > 2 || !v.bytes().all(|c| c.is_ascii_digit()) {
            return Err(invalid());
        }
        v.parse::<u32>().map_err(|_| invalid())
    };
    let (h, m, s) = (number(h)?, number(m)?, number(s)?);
    if m > 59 || s > 59 {
        return Err(invalid());
    }
    recorder::timer_ms(Some(h * 3600 + m * 60 + s))
}

#[derive(Default)]
struct Control {
    stop: AtomicBool,
    pause: AtomicBool,
    status: Mutex<Option<(u64, &'static str, Option<storage::Warning>)>>,
}

struct Job {
    timer_ms: Option<u64>,
    control: Arc<Control>,
    worker: JoinHandle<Result<String>>,
}

struct Options {
    timer_ms: Option<u64>,
    region: Rect,
    fps: u32,
    sound: bool,
    cursor: bool,
    gpu: bool,
}

fn record(s: Settings, opt: Options, control: &Control) -> Result<String> {
    let r = opt.region;
    let quality = s.rec_direct_save_quality;
    let encoder = h264::choose(opt.gpu, r.w as u32, r.h as u32, (opt.fps as u64, 1), quality, true, || {
        control.stop.load(SeqCst)
    });
    if control.stop.load(SeqCst) {
        return Ok("녹화 준비를 취소했습니다.".into());
    }
    if !capture::monitors()?.contains(&r) {
        bail!("모니터 구성이 바뀌었습니다. 목록을 새로 고쳐 주세요.");
    }
    let name = export::file_name_from_rule(&s.file_name_rule);
    let path = export::unique_path(Path::new(&s.output_dir), &name, "mp4");
    let stream = export::Mp4Stream::start_with(
        &path,
        (r.w as u32, r.h as u32),
        opt.fps,
        quality,
        !opt.sound,
        encoder,
        frame::CaptureFormat::Rgb24,
    )?;
    if control.stop.load(SeqCst) {
        return Ok("녹화 준비를 취소했습니다.".into());
    }
    // 소리를 선택한 경우 녹음을 시작할 수 없으면 먼저 알린다.
    let audio = if opt.sound { Some(audio::AudioCapture::start(&path)?) } else { None };
    if control.stop.load(SeqCst) {
        return Ok("녹화 준비를 취소했습니다.".into());
    }
    let opts = RecordOptions {
        region: r,
        fps: opt.fps,
        skip_same_frame: true,
        timer_ms: opt.timer_ms,
        max_bytes: edit_memory::limit_bytes(&s),
        direct_only: true,
        direct: Some(stream),
        audio,
        drop_frames_after_limit: true,
        cursor: CursorOptions {
            draw: opt.cursor,
            highlight: opt.cursor && s.cursor_highlight,
            highlight_color: s.cursor_highlight_color,
            click_fx: opt.cursor && s.cursor_click_fx,
            left_color: s.left_click_color,
            right_color: s.right_click_color,
        },
    };
    let rec = Recorder::start(opts, |_| {})?;
    while !control.stop.load(SeqCst) {
        let status = rec.status();
        if !status.recording {
            break;
        }
        *control.status.lock().unwrap() = Some((status.elapsed_ms, encoder.name(), status.space_warning));
        rec.set_paused(control.pause.load(SeqCst));
        thread::sleep(Duration::from_millis(30));
    }
    let result = rec.stop();
    let reason = result.stop_reason.unwrap_or_default();
    let saved =
        result.direct.ok_or_else(|| anyhow!("녹화 결과를 받지 못했습니다"))?.map_err(|e| anyhow!("{reason} {e}"))?;
    Ok(format!("저장 완료  {}\r\n{reason} {}", saved.display(), result.audio_warning.unwrap_or_default()))
}

// 창 함수에서는 명령만 전달한다. 녹화 준비와 파일 마무리는 작업 스레드가 맡는다.
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND if wp.0 >> 16 == 0 => {
                let _ = PostMessageW(Some(hwnd), ACTION, wp, LPARAM(0));
            }
            WM_CLOSE => {
                let _ = PostMessageW(Some(hwnd), ACTION, WPARAM(CLOSE), LPARAM(0));
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

struct Panel {
    hwnd: HWND,
    font: HFONT,
    display: HWND,
    refresh: HWND,
    rate: HWND,
    timer: HWND,
    cursor: HWND,
    sound: HWND,
    gpu: HWND,
    start: HWND,
    pause: HWND,
    stop: HWND,
    message: HWND,
    space_label: HWND,
    idle_space: Option<storage::Watch>,
    last_warning: Option<storage::Warning>,
    monitors: Vec<Rect>,
    settings: Settings,
    job: Option<Job>,
    closing: bool,
}

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

fn set_text(hwnd: HWND, text: &str) {
    unsafe {
        let _ = SetWindowTextW(hwnd, &HSTRING::from(text));
    }
}

fn add_item(hwnd: HWND, text: &str) {
    let text = HSTRING::from(text);
    send(hwnd, CB_ADDSTRING, 0, text.as_ptr() as isize);
}

fn enabled(hwnd: HWND, on: bool) {
    unsafe {
        let _ = EnableWindow(hwnd, on);
    }
}

impl Panel {
    fn create(settings: Settings) -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let class = w!("OpenCamNativeRecorder");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
                hIcon: LoadIconW(None, IDI_APPLICATION)?,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(windows::core::Error::from_thread().into());
            }
            let dc = GetDC(None);
            let dpi = GetDeviceCaps(Some(dc), LOGPIXELSX).max(96);
            ReleaseDC(None, dc);
            let scale = |n: i32| (n * dpi + 48) / 96;
            let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
            let mut area = RECT { right: scale(540), bottom: scale(384), ..Default::default() };
            AdjustWindowRect(&mut area, style, false)?;
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!("OpenCam  ·  MP4 녹화"),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                area.right - area.left,
                area.bottom - area.top,
                None,
                None,
                Some(instance),
                None,
            )?;
            let font = CreateFontW(
                -scale(15),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("맑은 고딕"),
            );
            let child = |kind: PCWSTR, label: &str, id: usize, styles: WINDOW_STYLE, x, y, w, h| -> Result<HWND> {
                let c = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    kind,
                    &HSTRING::from(label),
                    WS_CHILD | WS_VISIBLE | styles,
                    scale(x),
                    scale(y),
                    scale(w),
                    scale(h),
                    Some(hwnd),
                    Some(HMENU(id as *mut _)),
                    Some(instance),
                    None,
                )?;
                send(c, WM_SETFONT, font.0 as usize, 1);
                Ok(c)
            };
            let label = |text: &str, y, height| child(w!("STATIC"), text, 0, WINDOW_STYLE(0x80), 20, y, 500, height);
            let button = |text, id, x, width| child(w!("BUTTON"), text, id, WS_TABSTOP, x, 213, width, 38);
            let check = |text, x, width, checked: bool| -> Result<HWND> {
                let c =
                    child(w!("BUTTON"), text, 0, WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32), x, 87, width, 28)?;
                send(c, BM_SETCHECK, checked as usize, 0);
                Ok(c)
            };
            label("녹화할 전체 화면과 초당 프레임 수", 16, 22)?;
            let combo = WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32);
            let display = child(w!("COMBOBOX"), "", 0, combo, 20, 46, 277, 230)?;
            let rate = child(w!("COMBOBOX"), "", 0, combo, 307, 46, 99, 200)?;
            let refresh = child(w!("BUTTON"), "새로 고침", REFRESH, WS_TABSTOP, 416, 43, 104, 31)?;
            for fps in RATES {
                add_item(rate, &format!("{fps} FPS"));
            }
            send(rate, CB_SETCURSEL, RATES.iter().position(|&v| v == settings.fps).unwrap_or(2), 0);
            let cursor = check("커서 표시", 20, 135, settings.capture_cursor)?;
            let sound = check("PC 소리 녹음", 164, 156, false)?;
            let gpu = check("GPU 우선 사용", 336, 175, settings.mp4_gpu)?;
            child(w!("STATIC"), "녹화 타이머", 0, WINDOW_STYLE(0), 20, 128, 86, 24)?;
            let edit_combo = WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE((CBS_DROPDOWN | CBS_AUTOHSCROLL) as u32);
            let timer = child(w!("COMBOBOX"), "", 0, edit_combo, 110, 124, 116, 285)?;
            add_item(timer, "무제한");
            for (label, _) in TIMERS {
                add_item(timer, label);
            }
            send(timer, CB_SETCURSEL, 0, 0);
            let info = format!("시:분:초 직접 입력 가능  ·  MP4만 저장  ·  품질 {}", settings.rec_direct_save_quality);
            child(w!("STATIC"), &info, 0, WINDOW_STYLE(0), 236, 128, 290, 24)?;
            label(&format!("저장 폴더  {}", settings.output_dir), 158, 48)?;
            let start = button("녹화 시작", START, 20, 162)?;
            let pause = button("일시정지", PAUSE, 190, 160)?;
            let stop = button("정지 및 저장", STOP, 358, 162)?;
            let message = label("", 265, 68)?;
            let space_label = label("", 333, 46)?;
            if SetTimer(Some(hwnd), 1, 125, None) == 0 {
                bail!("녹화 창의 타이머를 시작할 수 없습니다.");
            }
            Ok(Self {
                hwnd,
                font,
                display,
                refresh,
                rate,
                timer,
                cursor,
                sound,
                gpu,
                start,
                pause,
                stop,
                message,
                space_label,
                idle_space: None,
                last_warning: None,
                monitors: vec![],
                settings,
                job: None,
                closing: false,
            })
        }
    }

    fn load_displays(&mut self, screens: Vec<Rect>) {
        send(self.display, CB_RESETCONTENT, 0, 0);
        for (i, r) in screens.iter().enumerate() {
            add_item(self.display, &format!("화면 {}   {}×{}   ({}, {})", i + 1, r.w, r.h, r.x, r.y));
        }
        self.monitors = screens;
        send(self.display, CB_SETCURSEL, 0, 0);
        self.buttons();
    }

    fn reload(&mut self) {
        self.idle_space = storage::Watch::start(self.settings.output_dir.clone().into(), None);
        self.load_displays(capture::monitors().unwrap_or_default());
        set_text(
            self.message,
            if self.monitors.is_empty() {
                "연결된 모니터가 없습니다. 화면을 연결한 뒤 새로 고침을 누르세요."
            } else {
                "녹화 시작을 누르면 선택한 모니터의 전체 화면을 녹화합니다."
            },
        );
    }

    fn buttons(&self) {
        let idle = self.job.is_none();
        for hwnd in [self.display, self.rate, self.timer, self.refresh, self.sound, self.gpu, self.cursor] {
            enabled(hwnd, idle);
        }
        enabled(self.start, idle && !self.monitors.is_empty());
        let active = self.job.as_ref().is_some_and(|j| !j.control.stop.load(SeqCst));
        enabled(self.stop, active);
        enabled(self.pause, active && self.job.as_ref().is_some_and(|j| j.control.status.lock().unwrap().is_some()));
        let paused = self.job.as_ref().is_some_and(|j| j.control.pause.load(SeqCst));
        set_text(self.pause, if paused { "계속 녹화" } else { "일시정지" });
    }

    fn options(&self) -> Result<Options> {
        let index = send(self.display, CB_GETCURSEL, 0, 0) as usize;
        let rate = send(self.rate, CB_GETCURSEL, 0, 0) as usize;
        let checked = |h| send(h, BM_GETCHECK, 0, 0) == 1;
        let mut text = [0u16; 32];
        let len = unsafe { GetWindowTextW(self.timer, &mut text) } as usize;
        if len >= text.len() - 1 {
            bail!("녹화 타이머는 시:분:초로 입력해 주세요.");
        }
        Ok(Options {
            timer_ms: parse_timer(&String::from_utf16_lossy(&text[..len]))?,
            region: *self.monitors.get(index).ok_or_else(|| anyhow!("녹화할 모니터를 선택해 주세요."))?,
            fps: *RATES.get(rate).ok_or_else(|| anyhow!("초당 프레임 수를 선택해 주세요."))?,
            sound: checked(self.sound),
            cursor: checked(self.cursor),
            gpu: checked(self.gpu),
        })
    }

    fn start(&mut self) -> Result<()> {
        let options = self.options()?;
        let timer_ms = options.timer_ms;
        // 녹화 버튼과 상태가 영상에 찍히는 일을 막는다.
        unsafe {
            let mut affinity = 0;
            SetWindowDisplayAffinity(self.hwnd, WDA_EXCLUDEFROMCAPTURE)?;
            GetWindowDisplayAffinity(self.hwnd, &mut affinity)?;
            if affinity != WDA_EXCLUDEFROMCAPTURE.0 {
                bail!("이 PC에서 녹화 창을 화면에서 제외할 수 없습니다.");
            }
        }
        let control = Arc::new(Control::default());
        let copy = control.clone();
        let settings = self.settings.clone();
        let worker =
            thread::Builder::new().name("opencam-native".into()).spawn(move || record(settings, options, &copy))?;
        self.job = Some(Job { timer_ms, control, worker });
        self.idle_space = None;
        set_text(self.message, "녹화 준비 중…");
        self.buttons();
        Ok(())
    }

    fn action(&mut self, id: usize) -> bool {
        match id {
            CLOSE if self.job.is_none() => return false,
            STOP | CLOSE => {
                self.closing |= id == CLOSE;
                if let Some(job) = &self.job {
                    job.control.stop.store(true, SeqCst);
                    set_text(self.message, "녹화를 마무리하고 있습니다…");
                    self.buttons();
                }
            }
            PAUSE => {
                if let Some(job) = &self.job
                    && !job.control.stop.load(SeqCst)
                {
                    job.control.pause.fetch_xor(true, SeqCst);
                    self.buttons();
                }
            }
            START if self.job.is_none() => {
                if let Err(e) = self.start() {
                    set_text(self.message, &format!("녹화 시작 실패  {e:#}"));
                }
            }
            REFRESH if self.job.is_none() => self.reload(),
            _ => {}
        }
        true
    }

    fn show_space(&mut self, warning: Option<storage::Warning>) {
        if warning != self.last_warning {
            set_text(self.space_label, warning.as_ref().map_or("", |w| &w.message));
            self.last_warning = warning;
        }
    }

    fn tick(&mut self) -> bool {
        let Some(job) = &self.job else {
            self.show_space(self.idle_space.as_ref().and_then(storage::Watch::current));
            return true;
        };
        if job.worker.is_finished() {
            if job.control.status.lock().unwrap().is_some() {
                send(self.timer, CB_SETCURSEL, 0, 0);
            }
            let result =
                self.job.take().unwrap().worker.join().unwrap_or_else(|_| Err(anyhow!("녹화가 중단되었습니다.")));
            self.buttons();
            match result {
                Ok(msg) => set_text(self.message, &msg),
                Err(e) => {
                    self.closing = false;
                    set_text(self.message, &format!("저장 실패  {e:#}"));
                }
            }
            self.show_space(None);
            if !self.closing {
                self.idle_space = storage::Watch::start(self.settings.output_dir.clone().into(), None);
            }
            return !self.closing;
        }
        let status = job.control.status.lock().unwrap().clone();
        if !job.control.stop.load(SeqCst)
            && let Some((ms, enc, warning)) = status
        {
            let label = if job.control.pause.load(SeqCst) { "일시정지" } else { "녹화 중" };
            let (kind, sec) = match job.timer_ms {
                Some(end) => ("남은 시간", end.saturating_sub(ms).div_ceil(1000)),
                None => ("녹화 시간", ms / 1000),
            };
            enabled(self.pause, true);
            let clock = format!("{:02}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60);
            set_text(self.message, &format!("{label}   {kind} {clock}   ·   {enc}"));
            self.show_space(warning);
        }
        true
    }

    fn run(mut self) -> Result<()> {
        self.reload();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let mut msg = MSG::default();
            loop {
                let state = GetMessageW(&mut msg, None, 0, 0).0;
                if state <= 0 {
                    break;
                }
                if msg.hwnd == self.hwnd && msg.message == ACTION {
                    if !self.action(msg.wParam.0) {
                        break;
                    }
                } else if msg.hwnd == self.hwnd && msg.message == WM_TIMER {
                    if !self.tick() {
                        break;
                    }
                } else if !IsDialogMessageW(self.hwnd, &msg).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        Ok(())
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.control.stop.store(true, SeqCst);
            let _ = job.worker.join();
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), 1);
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(self.font.into());
        }
    }
}

fn main() {
    opencam_media::run_if_worker();
    unsafe {
        let _ = SetProcessDPIAware();
    }
    if let Err(e) = Panel::create(settings::load()).and_then(Panel::run) {
        unsafe {
            MessageBoxW(None, &HSTRING::from(format!("녹화 창을 열 수 없습니다. {e:#}")), w!("OpenCam"), MB_ICONERROR);
        }
    }
}

#[cfg(test)]
mod native_tests {
    use super::*;
    use std::time::Instant;
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

    #[test]
    fn cancelled_start_skips_monitor_and_sound_setup() {
        let control = Control::default();
        control.stop.store(true, SeqCst);
        let opt = Options {
            region: Rect { x: 0, y: 0, w: 16, h: 16 },
            timer_ms: None,
            fps: 60,
            sound: false,
            cursor: false,
            gpu: true,
        };
        let result = record(Settings::default(), opt, &control).unwrap();
        assert_eq!(result, "녹화 준비를 취소했습니다.");
    }

    #[test]
    fn timer_choices_and_custom_times() {
        assert_eq!(parse_timer("무제한").unwrap(), None);
        assert_eq!(parse_timer("5분").unwrap(), Some(300_000));
        assert_eq!(parse_timer("05:00").unwrap(), Some(300_000));
        assert_eq!(parse_timer("1:02:03").unwrap(), Some(3_723_000));
        for text in ["", "0:00", "60:00", "0:60", "1:2:", "+1:1", "100:00:00"] {
            assert!(parse_timer(text).is_err());
        }
    }

    #[test]
    #[ignore = "Win32 창을 만들 수 있는 환경에서만 실행"]
    fn controls_handle_pause_and_close_without_recording_the_desktop() {
        let mut panel = Panel::create(Settings::default()).unwrap();
        let enabled = |hwnd| unsafe { IsWindowEnabled(hwnd).as_bool() };
        panel.load_displays(vec![]);
        assert!(!enabled(panel.start));
        let left = Rect { x: -1920, y: 0, w: 1920, h: 1080 };
        let main = Rect { x: 0, y: 0, w: 2560, h: 1440 };
        panel.load_displays(vec![left, main]);
        assert!(enabled(panel.start) && !enabled(panel.stop));
        assert!(!panel.options().unwrap().sound);
        assert_eq!(panel.options().unwrap().region, left);
        assert_eq!(panel.options().unwrap().timer_ms, None);
        send(panel.timer, CB_SETCURSEL, 5, 0);
        assert_eq!(panel.options().unwrap().timer_ms, Some(300_000));
        set_text(panel.timer, "0:60");
        assert!(panel.options().is_err());
        set_text(panel.timer, "0:01:30");
        assert_eq!(panel.options().unwrap().timer_ms, Some(90_000));
        send(panel.display, CB_SETCURSEL, 1, 0);
        send(panel.rate, CB_SETCURSEL, 2, 0);
        send(panel.gpu, BM_SETCHECK, 1, 0);
        let opt = panel.options().unwrap();
        assert_eq!((opt.region, opt.fps, opt.gpu), (main, 30, true));
        // 창과 버튼은 실제 객체이고 녹화 작업만 모의 객체다.
        let control = Arc::new(Control::default());
        let copy = control.clone();
        let worker = thread::spawn(move || {
            while !copy.stop.load(SeqCst) {
                thread::sleep(Duration::from_millis(10));
            }
            Ok("저장 완료".to_owned())
        });
        panel.job = Some(Job { timer_ms: opt.timer_ms, control: control.clone(), worker });
        panel.buttons();
        assert!(!enabled(panel.start) && enabled(panel.stop) && !enabled(panel.pause));
        assert!(!enabled(panel.timer));
        let warning = storage::Warning { urgent: true, message: "저장 공간 매우 부족".to_owned() };
        *control.status.lock().unwrap() = Some((3456, "libx264", Some(warning)));
        assert!(panel.tick() && enabled(panel.pause));
        let mut text = [0u16; 100];
        let n = unsafe { GetWindowTextW(panel.message, &mut text) };
        assert!(String::from_utf16_lossy(&text[..n as usize]).contains("남은 시간 00:01:27"));
        let n = unsafe { GetWindowTextW(panel.space_label, &mut text) };
        assert!(String::from_utf16_lossy(&text[..n as usize]).contains("저장 공간 매우 부족"));
        *control.status.lock().unwrap() = Some((4567, "libx264", None));
        assert!(panel.tick());
        assert_eq!(unsafe { GetWindowTextW(panel.space_label, &mut text) }, 0);
        for paused in [true, false] {
            send(panel.pause, BM_CLICK, 0, 0);
            let mut msg = MSG::default();
            assert!(unsafe { PeekMessageW(&mut msg, Some(panel.hwnd), ACTION, ACTION, PM_REMOVE) }.as_bool());
            assert!(panel.action(msg.wParam.0));
            assert_eq!(control.pause.load(SeqCst), paused);
        }
        assert!(panel.action(CLOSE));
        assert!(control.stop.load(SeqCst));
        let start = Instant::now();
        while panel.tick() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(10));
        }
        assert!(panel.job.is_none());
        assert!(enabled(panel.timer));
        assert_eq!(panel.options().unwrap().timer_ms, None);
    }
}
