//! 녹화 스레드. FPS 간격으로 화면을 받아 프레임 목록에 쌓는다.
//!
//! - "화면 변화 없으면 프레임 합치기": 새 화면이 직전과 완전히 같으면 직전 프레임 시간만 늘린다
//! - 프레임 시간은 실제로 흐른 시간으로 정한다(캡처가 밀려도 재생 속도가 실제와 같게)

use crate::audio::{self, AudioCapture};
use crate::capture::{Captured, Capturer, CursorOptions, GpuFrame, Rect};
use crate::export::{Mp4Stream, SavedMp4};
use crate::frame::{CaptureFormat, Frame};
use crate::storage;
use parking_lot::Mutex;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// 타이머는 이번 녹화에만 쓴다. 직접 입력은 시·분·초 두 자리씩 받는다.
pub fn timer_ms(seconds: Option<u32>) -> anyhow::Result<Option<u64>> {
    match seconds {
        None => Ok(None),
        Some(sec @ 1..=359_999) => Ok(Some(u64::from(sec) * 1000)),
        _ => anyhow::bail!("녹화 타이머는 1초부터 99시간 59분 59초까지 선택할 수 있습니다."),
    }
}

pub struct RecordOptions {
    pub fps: u32,
    pub skip_same_frame: bool,
    pub timer_ms: Option<u64>,
    pub max_bytes: usize,
    pub cursor: CursorOptions,
    /// 녹화하면서 MP4로 바로 저장
    pub direct: Option<Mp4Stream>,
    pub direct_only: bool,
    /// 바로 저장하는 MP4에 넣을 PC 소리 (direct와 함께 준다)
    pub audio: Option<AudioCapture>,
    /// 바로 저장 중 메모리 한도에 닿으면 편집용 프레임만 그만 모으고 녹화는 계속
    pub drop_frames_after_limit: bool,
}

/// 녹화 결과
pub struct RecordResult {
    pub frames: Vec<Frame>,
    /// 마지막 캡처나 파일 마무리 중에 정해진 이유까지 녹화 스레드를 기다린 뒤 읽는다.
    pub stop_reason: Option<String>,
    /// MP4 바로 저장 결과 (저장한 파일 또는 오류)
    pub direct: Option<Result<PathBuf, String>>,
    /// 소리를 넣다가 생긴 문제 (MP4는 저장됐지만 소리가 없거나 일부만 있음)
    pub audio_warning: Option<String>,
    /// 메모리 한도 때문에 편집용 프레임을 중간부터 버렸으면 true
    pub dropped: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecStatus {
    pub recording: bool,
    pub paused: bool,
    pub frames: usize,
    pub elapsed_ms: u64,
    pub timer_ms: Option<u64>,
    pub memory_mb: u64,
    pub space_warning: Option<storage::Warning>,
    pub stop_reason: Option<String>,
}

/// 화면이 늦게 도착하더라도 단추를 누른 시각에 영상과 소리의 시간을 함께 멈춘다.
#[derive(Default)]
struct RecordingClock {
    elapsed: Duration,
    since: Option<Instant>,
    paused: bool,
    stopped: bool,
    audio: Option<audio::AudioClock>,
}

impl RecordingClock {
    fn time(&self, now: Instant) -> Duration {
        self.elapsed + self.since.map_or(Duration::ZERO, |since| now.saturating_duration_since(since))
    }

    /// 처음 또는 일시정지 뒤에 화면을 받기 시작할 때만 새 구간을 연다.
    fn begin_frame(&mut self, now: Instant) -> Option<Duration> {
        if self.stopped || self.paused {
            return None;
        }
        if self.since.is_none() {
            self.since = Some(now);
            if let Some(audio) = &self.audio {
                audio.mark(true);
            }
        }
        Some(self.time(now))
    }

    fn end_interval(&mut self, now: Instant) {
        if let Some(since) = self.since.take() {
            self.elapsed += now.saturating_duration_since(since);
            if let Some(audio) = &self.audio {
                audio.mark(false);
            }
        }
    }

    fn set_paused(&mut self, paused: bool, now: Instant) {
        if paused {
            self.end_interval(now);
        }
        self.paused = paused;
    }

    fn stop(&mut self, now: Instant) -> Duration {
        self.end_interval(now);
        self.stopped = true;
        self.elapsed
    }
}

#[derive(Clone)]
enum Picture {
    Pixels(Arc<Vec<u8>>),
    Gpu(Arc<GpuFrame>),
}

impl Picture {
    fn pixels(&self) -> Option<&Arc<Vec<u8>>> {
        match self {
            Self::Pixels(px) => Some(px),
            Self::Gpu(_) => None,
        }
    }

    fn push(&self, stream: &mut Mp4Stream, copies: u32, written: &mut u64) -> anyhow::Result<()> {
        if copies > 0 {
            match self {
                Self::Pixels(px) => stream.push(px.clone(), copies)?,
                Self::Gpu(frame) if !stream.failed() => {
                    frame.push(stream, copies).inspect_err(|_| stream.transfer_failed())?;
                }
                Self::Gpu(_) => anyhow::bail!("GPU 화면 전송이 중단됐습니다"),
            }
            // 이전 화면의 반복은 성공하고 다음 화면만 실패할 수 있다.
            *written += u64::from(copies);
        }
        Ok(())
    }
}

struct Shared {
    frames: Mutex<Vec<Frame>>,
    latest: Mutex<Option<(u32, u32, Picture)>>,
    status: Mutex<RecStatus>,
    clock: Mutex<RecordingClock>,
    region: Mutex<Option<Rect>>,
    direct_result: Mutex<Option<Result<PathBuf, String>>>,
    audio_warning: Mutex<Option<String>>,
    dropped: AtomicBool,
}

pub struct Recorder {
    shared: Arc<Shared>,
    format: CaptureFormat,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    pub fn start(
        capturer: Capturer,
        opts: RecordOptions,
        on_status: impl Fn(RecStatus) + Send + 'static,
    ) -> anyhow::Result<Self> {
        Self::spawn(capturer, opts, on_status)
    }

    fn spawn(
        screen: impl Screen + Send + 'static,
        opts: RecordOptions,
        on_status: impl Fn(RecStatus) + Send + 'static,
    ) -> anyhow::Result<Self> {
        let format = opts.direct.as_ref().map_or(CaptureFormat::Rgba, |d| d.format);
        if format == CaptureFormat::Rgb24 && !opts.direct_only {
            anyhow::bail!("편집용 프레임에는 RGBA 화면이 필요합니다");
        }
        let shared = Arc::new(Shared {
            frames: Mutex::new(vec![]),
            latest: Mutex::new(None),
            status: Mutex::new(RecStatus {
                recording: true,
                paused: false,
                frames: 0,
                elapsed_ms: 0,
                timer_ms: opts.timer_ms,
                memory_mb: 0,
                space_warning: None,
                stop_reason: None,
            }),
            clock: Mutex::new(RecordingClock {
                audio: opts.audio.as_ref().map(AudioCapture::clock),
                ..Default::default()
            }),
            region: Mutex::new(None),
            direct_result: Mutex::new(None),
            audio_warning: Mutex::new(None),
            dropped: AtomicBool::new(false),
        });
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("opencam-recorder".into())
            .spawn(move || run(screen, opts, s, on_status))?;
        Ok(Recorder { shared, format, thread: Some(thread) })
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.clock.lock().set_paused(paused, Instant::now());
    }

    pub fn is_paused(&self) -> bool {
        self.shared.clock.lock().paused
    }

    /// 녹화 중 녹화 틀이 움직였을 때
    pub fn move_region(&self, region: Rect) {
        *self.shared.region.lock() = Some(region);
    }

    pub fn status(&self) -> RecStatus {
        self.shared.status.lock().clone()
    }

    /// 편집 프레임 수집을 중단했더라도 마지막으로 캡처한 화면을 반환한다.
    pub fn latest_image(&self) -> Option<(u32, u32, Arc<Vec<u8>>)> {
        let (w, h, px) = self.shared.latest.lock().clone()?;
        let rgba = match px {
            Picture::Pixels(px) => self.format.snapshot(px),
            Picture::Gpu(frame) => frame.snapshot().ok()?,
        };
        Some((w, h, rgba))
    }

    /// 파일 마무리를 맡을 스레드가 바빠도 캡처는 바로 멈춘다.
    pub fn request_stop(&self) {
        self.shared.clock.lock().stop(Instant::now());
    }

    /// 녹화를 끝내고 결과를 돌려준다
    pub fn stop(mut self) -> RecordResult {
        self.request_stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        RecordResult {
            frames: std::mem::take(&mut *self.shared.frames.lock()),
            stop_reason: self.shared.status.lock().stop_reason.take(),
            direct: self.shared.direct_result.lock().take(),
            audio_warning: self.shared.audio_warning.lock().take(),
            dropped: self.shared.dropped.load(Ordering::SeqCst),
        }
    }
}

/// 녹화할 화면. 실제로는 `Capturer`이고, 테스트에서는 가짜 화면을 넣는다.
trait Screen {
    fn grab_gpu(&mut self, _cursor: &CursorOptions) -> anyhow::Result<Option<Arc<GpuFrame>>> {
        Ok(None)
    }
    fn region(&self) -> Rect;
    fn set_region(&mut self, region: Rect) -> anyhow::Result<()>;
    fn grab(
        &mut self,
        cursor: &CursorOptions,
        spare: &mut Vec<u8>,
        previous: Option<&Arc<Vec<u8>>>,
    ) -> anyhow::Result<Captured>;
}

impl Screen for Capturer {
    fn grab_gpu(&mut self, cursor: &CursorOptions) -> anyhow::Result<Option<Arc<GpuFrame>>> {
        Capturer::grab_gpu(self, cursor)
    }
    fn region(&self) -> Rect {
        Capturer::region(self)
    }
    fn set_region(&mut self, region: Rect) -> anyhow::Result<()> {
        Capturer::set_region(self, region)
    }
    fn grab(
        &mut self,
        cursor: &CursorOptions,
        spare: &mut Vec<u8>,
        previous: Option<&Arc<Vec<u8>>>,
    ) -> anyhow::Result<Captured> {
        Capturer::grab(self, cursor, spare, previous)
    }
}

/// 옮겨 갈 영역 to의 크기를 지금 영역 now의 크기로 맞춘다 (가운데 자리는 그대로)
fn keep_size(to: Rect, now: Rect) -> Rect {
    if to.w == now.w && to.h == now.h {
        return to;
    }
    Rect { x: to.x + (to.w - now.w) / 2, y: to.y + (to.h - now.h) / 2, w: now.w, h: now.h }
}

/// 직전 프레임이 화면에 보인 시간만큼 delay를 늘린다
fn extend_last(s: &Shared, dt: Duration, carry: &mut Duration) {
    add_time(&mut s.frames.lock(), dt, carry);
}

/// 흐른 시간 dt를 1ms 단위인 delay에 더한다. 1ms가 안 되는 자투리는 버리지 않고 carry에 남겨 다음에 더한다.
/// 캡처할 때마다 자투리를 버리면 60FPS(한 칸 16.7ms)에서 16ms씩만 쌓여, 편집 창의 녹화가 실제보다 3~4% 짧아진다.
fn add_time(frames: &mut Vec<Frame>, dt: Duration, carry: &mut Duration) {
    let Some(prev) = frames.last_mut() else { return };
    *carry += dt;
    let ms = carry.as_millis() as u64;
    *carry -= Duration::from_millis(ms);
    let mut total = u64::from(prev.delay_ms) + ms;
    // 무제한 녹화에서 같은 화면 한 장이 약 49.7일을 넘기면 같은 픽셀을 공유하는 다음 장으로 잇는다.
    while total > u64::from(u32::MAX) {
        let last = frames.last_mut().unwrap();
        last.delay_ms = u32::MAX;
        let next = last.duplicate();
        frames.push(next);
        total -= u64::from(u32::MAX);
    }
    frames.last_mut().unwrap().delay_ms = total as u32;
}

fn run(mut cap: impl Screen, mut opts: RecordOptions, s: Arc<Shared>, on_status: impl Fn(RecStatus)) {
    let fps = opts.fps.clamp(1, 100);
    let interval = Duration::from_secs_f64(1.0 / fps as f64);
    let timer = opts.timer_ms.map(Duration::from_millis);
    let timer_frames = opts.timer_ms.map(|ms| (ms * u64::from(fps)).div_ceil(1000));
    let mut next = Instant::now();
    let mut spare = Vec::new();
    let mut last: Option<Picture> = None;
    let mut direct = opts.direct.take();
    // MP4에 넣을 소리. 녹화 시간이 흐르기 시작한 때와 멈춘 때를 알려 줘 영상과 맞춘다.
    let audio = opts.audio.take();
    let space = direct.as_ref().and_then(|out| {
        let files =
            audio.as_ref().map(|a| storage::MuxFiles { video: out.path().to_owned(), audio: a.path().to_owned() });
        storage::Watch::start(out.path().parent()?.to_owned(), files)
    });
    // MP4에 넣은 프레임 수. 녹화 시간 × FPS만큼 되도록 맞춰 넣는다.
    let mut written = 0u64;
    // 메모리 한도 뒤로는 편집용 프레임을 모으지 않는다 (바로 저장일 때)
    let mut keep = !opts.direct_only || direct.is_none();
    // 마지막으로 받은 프레임의 시작 시각. 일시정지 시간은 뺀다.
    let mut recorded = Duration::ZERO;
    let mut carry = Duration::ZERO; // 편집용 프레임 시간에 아직 못 넣은 1ms 미만의 자투리
    let mut bytes = 0usize;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let mut stop_reason = None;
    // 편집용 마지막 프레임이 아직 지금 화면인가. 편집용 프레임을 그만 모은 뒤로는 그 프레임 시간을 늘리지 않는다.
    let mut extend = keep;

    while !s.clock.lock().stopped {
        // 녹화 도중에는 크기를 바꾸지 않고 자리만 옮긴다. 배율이 다른 모니터로 틀을 옮기면 같은 틀이라도
        // 픽셀 크기가 달라지는데, 그대로 따라가면 MP4에는 크기가 다른 화면이 섞여 찢어지고
        // 편집용 프레임도 크기가 섞여 저장할 때 앱이 꺼졌다.
        let requested = s.region.lock().take();
        if let Some(r) = requested.map(|r| keep_size(r, cap.region()))
            && r != cap.region()
            && let Err(e) = cap.set_region(r)
        {
            stop_reason = Some(format!("녹화 영역 변경 실패: {e}"));
            break;
        }

        // 다음 캡처 시각을 기다리는 중에도 타이머를 확인한다. 일시정지 중에는 시간이 흐르지 않는다.
        let now = Instant::now();
        let (elapsed, paused) = {
            let clock = s.clock.lock();
            (clock.time(now), clock.paused)
        };
        if timer.is_some_and(|end| elapsed >= end) {
            stop_reason = Some("녹화 타이머가 끝났습니다".into());
            break;
        }
        if paused {
            std::thread::sleep(Duration::from_millis(15));
            next = Instant::now();
            report(&s, &on_status, &mut last_report, true, elapsed, bytes, space.as_ref());
            continue;
        }

        if now < next {
            std::thread::sleep((next - now).min(Duration::from_millis(5)));
            continue;
        }
        // 첫 캡처는 오래 걸릴 수 있으므로 기다리기 전에 소리도 시작한다.
        let Some(tick) = s.clock.lock().begin_frame(Instant::now()) else { continue };
        next += interval;
        if next < now {
            next = now + interval; // 밀렸으면 따라잡지 말고 다음 칸부터
        }

        let last_px = last.as_ref().and_then(Picture::pixels);
        let compare = if keep && opts.skip_same_frame { last_px } else { None };
        let (picture, different) = match cap.grab_gpu(&opts.cursor).and_then(|gpu| match gpu {
            Some(frame) => Ok((Picture::Gpu(frame), true)),
            None => cap.grab(&opts.cursor, &mut spare, compare).map(|f| (Picture::Pixels(f.pixels), f.different)),
        }) {
            Ok(frame) => frame,
            Err(e) => {
                stop_reason = Some(format!("화면 캡처 실패: {e}"));
                break;
            }
        };
        {
            let clock = s.clock.lock();
            // 기다리는 사이 일시정지했다가 다시 시작한 경우에도 이 화면은 쓰지 않는다.
            if clock.since.is_none() {
                continue;
            }
            if timer.is_some_and(|end| clock.time(Instant::now()) >= end) {
                stop_reason = Some("녹화 타이머가 끝났습니다".into());
                break;
            }
        }
        let r = cap.region();
        *s.latest.lock() = Some((r.w as u32, r.h as u32, picture.clone()));
        if last.is_some() {
            if extend {
                extend_last(&s, tick - recorded, &mut carry);
            }
            recorded = tick;
        }
        if let Some(d) = &mut direct {
            if d.failed() {
                stop_reason = Some("MP4를 더 저장할 수 없어 녹화를 멈췄습니다 (디스크 공간을 확인해 주세요)".into());
                break;
            }
            let target = (recorded.as_secs_f64() * fps as f64).round() as u64 + 1;
            // 끝나기 직전의 반올림으로 MP4에 한 장이 더 들어가지 않게 한다.
            let target = timer_frames.map_or(target, |frames| target.min(frames));
            let copies = target.saturating_sub(written) as u32;
            // 캡처가 밀려 여러 칸을 한꺼번에 채울 때, 지난 칸들은 그때 보이던 앞 화면으로 채우고 지금 화면은 한 칸만 넣는다.
            // 모두 지금 화면으로 채우면 화면이 실제보다 일찍 바뀐 것처럼 저장된다.
            let pushed = match &last {
                Some(prev) if copies > 1 => {
                    prev.push(d, copies - 1, &mut written).and_then(|()| picture.push(d, 1, &mut written))
                }
                _ => picture.push(d, copies, &mut written),
            };
            if let Err(e) = pushed {
                stop_reason = Some(format!("MP4 전송 실패: {e}"));
                break;
            }
        }
        if keep && let Picture::Pixels(px) = &picture {
            let unchanged = last_px.is_some_and(|last| Arc::ptr_eq(last, px));
            let merge = compare.is_some_and(|last| unchanged || (!different && crate::simd::equal(last, px)));
            if !merge {
                // 합치기가 꺼져 있으면 번호와 시간은 따로 두되 같은 화면을 또 압축하지 않는다.
                let duplicate = if unchanged { s.frames.lock().last().map(Frame::duplicate) } else { None };
                let f = match duplicate {
                    Some(mut f) => {
                        f.delay_ms = 0;
                        f
                    }
                    None => {
                        let f = Frame::from_rgba(r.w as u32, r.h as u32, px, 0);
                        bytes += f.packed_bytes();
                        f
                    }
                };
                bytes += std::mem::size_of::<Frame>();
                s.frames.lock().push(f);
            }
        }
        // 다른 스레드가 다 읽은 버퍼 딱 한 장만 다음 캡처에 돌려준다.
        if let Some(Picture::Pixels(prev)) = last.replace(picture)
            && let Ok(buf) = Arc::try_unwrap(prev)
        {
            spare = buf;
        }
        // 이번 화면까지는 편집용 프레임에 담겼다 (아래에서 한도에 닿아도 다음 캡처까지는 보인 시간이다)
        extend = keep;

        if keep && bytes >= opts.max_bytes {
            if direct.is_some() && opts.drop_frames_after_limit {
                // MP4에는 계속 저장하고, 편집용 프레임만 더 모으지 않는다
                keep = false;
                s.dropped.store(true, Ordering::SeqCst);
            } else {
                stop_reason =
                    Some("메모리가 부족해 녹화를 멈췄습니다 (설정에서 편집 메모리 한도를 바꿀 수 있습니다)".into());
                break;
            }
        }
        report(&s, &on_status, &mut last_report, false, recorded, bytes, space.as_ref());
    }

    let elapsed = s.clock.lock().stop(Instant::now());
    drop(space);
    // 캡처나 저장이 늦어져도 마지막 화면은 타이머가 끝난 시점까지만 넣는다.
    let total = timer.map_or(elapsed, |end| elapsed.min(end));
    if extend {
        extend_last(&s, total.saturating_sub(recorded), &mut carry);
    }
    recorded = total;
    if let Some(mut d) = direct {
        // 마지막 화면을 멈춘 시점까지 채우고 파일을 마무리한다
        let saved = if let Some(px) = &last {
            let target = (recorded.as_secs_f64() * fps as f64).round() as u64;
            if !d.failed()
                && let Err(e) = px.push(&mut d, target.saturating_sub(written) as u32, &mut written)
            {
                stop_reason = Some(format!("MP4 전송 실패: {e}"));
            }
            d.finish().map_err(|e| format!("{e:#}"))
        } else {
            // 화면을 한 장도 못 받았다(첫 캡처부터 실패 등): 빈 MP4를 남기지 않는다 (버리면 파일을 지운다)
            drop(d);
            Err("녹화된 화면이 없어 MP4를 만들지 않았습니다".to_string())
        };
        let total = Duration::from_secs_f64(written as f64 / fps as f64);
        let (result, warning) = finish_direct(saved, audio, total);
        *s.audio_warning.lock() = warning;
        *s.direct_result.lock() = Some(result);
    }
    if timer != Some(recorded)
        && let Some(last) = s.frames.lock().last_mut()
    {
        last.delay_ms = last.delay_ms.max(interval.as_millis() as u32);
    }

    let mut st = s.status.lock();
    st.recording = false;
    st.elapsed_ms = recorded.as_millis() as u64;
    st.space_warning = None;
    st.paused = false;
    st.stop_reason = stop_reason;
    st.frames = s.frames.lock().len();
    // 알림 쪽에서 녹화기 잠금을 잡는다. 상태 조회는 반대 순서라 상태 잠금을 먼저 놓는다.
    let done = st.clone();
    drop(st);
    on_status(done);
}

/// 일부만 저장됐어도 인코더가 파일을 완성했다면 소리까지 넣고 전송 실패를 알린다.
fn finish_direct(
    saved: Result<SavedMp4, String>,
    audio: Option<AudioCapture>,
    total: Duration,
) -> (Result<PathBuf, String>, Option<String>) {
    let saved = match saved {
        Ok(saved) => saved,
        Err(mut e) => {
            // 영상 인코더가 실패했어도 따로 만든 녹음은 살아 있을 수 있다.
            let warning = audio.and_then(|a| match a.finish(total) {
                Ok(file) if file.frames > 0 => Some(format!("소리는 따로 저장했습니다 ({})", file.keep().display())),
                Ok(_) => None,
                Err(err) => Some(format!("소리 마무리 중 문제 발생 ({err:#})")),
            });
            if let Some(w) = &warning {
                e.push_str(&format!(" · {w}"));
            }
            return (Err(e), warning);
        }
    };
    let warning = audio.and_then(|a| finish_sound(a, &saved, total));
    if saved.partial {
        let mut message = format!("GPU 전송이 중단돼 받은 화면까지만 MP4로 저장했습니다 ({})", saved.path.display());
        if let Some(w) = &warning {
            message.push_str(&format!(" · {w}"));
        }
        (Err(message), warning)
    } else {
        (Ok(saved.path), warning)
    }
}

/// 소리 길이를 영상 길이(total)에 맞춰 마무리하고 MP4에 넣는다. 문제가 있었으면 사용자에게 알릴 말을 돌려준다.
/// 소리와 함께 녹화한 MP4는 마무리(faststart)를 미뤄 두었으므로, 소리를 못 넣어도 여기서 마무리한다.
fn finish_sound(audio: AudioCapture, saved: &SavedMp4, total: Duration) -> Option<String> {
    let video = crate::export::VideoForMux::new(&saved.path);
    let mut file = match audio.finish(total) {
        Ok(file) => file,
        Err(e) => {
            if let Ok(video) = video {
                let _ = crate::export::finish_mp4(&video, None, total);
            }
            return Some(format!("소리를 녹음하지 못했습니다 ({e:#})"));
        }
    };
    let sound = (file.frames > 0).then_some(file.path());
    let result = video.and_then(|video| crate::export::finish_mp4(&video, sound, total));
    match result {
        Ok(()) => file.warning.take(),
        Err(e) if file.frames > 0 => {
            // 영상이 잠겼거나 남은 공간이 부족해도 이미 완성한 소리는 보존한다.
            let path = file.keep();
            Some(format!("소리를 영상에 넣지 못해 따로 저장했습니다 ({e:#}) · {}", path.display()))
        }
        Err(e) => Some(format!("소리 없는 영상을 마무리하지 못했습니다 ({e:#})")),
    }
}

fn report(
    s: &Shared,
    on_status: &impl Fn(RecStatus),
    last: &mut Instant,
    paused: bool,
    recorded: Duration,
    bytes: usize,
    space: Option<&storage::Watch>,
) {
    if last.elapsed() < Duration::from_millis(200) {
        return;
    }
    *last = Instant::now();
    let st = {
        let mut st = s.status.lock();
        st.paused = paused;
        st.frames = s.frames.lock().len();
        st.elapsed_ms = recorded.as_millis() as u64;
        st.memory_mb = (bytes / (1024 * 1024)) as u64;
        st.space_warning = space.and_then(storage::Watch::current);
        st.clone()
    };
    on_status(st);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 캡처할 때마다 색이 바뀌는 4×4 가짜 화면
    struct FakeScreen(u8);

    impl Screen for FakeScreen {
        fn region(&self) -> Rect {
            Rect { x: 0, y: 0, w: 4, h: 4 }
        }
        fn set_region(&mut self, _: Rect) -> anyhow::Result<()> {
            Ok(())
        }
        fn grab(&mut self, _: &CursorOptions, _: &mut Vec<u8>, _: Option<&Arc<Vec<u8>>>) -> anyhow::Result<Captured> {
            self.0 = self.0.wrapping_add(1);
            Ok(Captured { pixels: Arc::new(vec![self.0; 64]), different: false })
        }
    }

    struct StaticScreen(Arc<Vec<u8>>);

    impl Screen for StaticScreen {
        fn region(&self) -> Rect {
            Rect { x: 0, y: 0, w: 4, h: 4 }
        }
        fn set_region(&mut self, _: Rect) -> anyhow::Result<()> {
            Ok(())
        }
        fn grab(&mut self, _: &CursorOptions, _: &mut Vec<u8>, _: Option<&Arc<Vec<u8>>>) -> anyhow::Result<Captured> {
            Ok(Captured { pixels: self.0.clone(), different: false })
        }
    }

    fn test_options(skip: bool, direct: Option<Mp4Stream>, timer_ms: Option<u64>) -> RecordOptions {
        RecordOptions {
            fps: 50,
            skip_same_frame: skip,
            timer_ms,
            direct_only: true,
            direct,
            max_bytes: 1 << 20,
            audio: None,
            drop_frames_after_limit: true,
            cursor: CursorOptions {
                draw: false,
                highlight: false,
                highlight_color: 0,
                click_fx: false,
                left_color: 0,
                right_color: 0,
            },
        }
    }

    pub(crate) fn start_static(skip: bool, direct: Option<Mp4Stream>, timer_ms: Option<u64>) -> Recorder {
        let rgb = direct.as_ref().is_some_and(|s| s.format == CaptureFormat::Rgb24);
        let screen = StaticScreen(Arc::new(if rgb { [23, 76, 118].repeat(16) } else { [23, 76, 118, 255].repeat(16) }));
        let opts = test_options(skip, direct, timer_ms);
        Recorder::spawn(screen, opts, |_| {}).unwrap()
    }

    fn static_record(skip: bool, direct: Option<Mp4Stream>) -> RecordResult {
        let rec = start_static(skip, direct, Some(180));
        let start = Instant::now();
        while rec.status().recording && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!rec.status().recording);
        assert_eq!(rec.status().elapsed_ms, 180);
        let (w, h, px) = rec.latest_image().unwrap();
        assert_eq!((w, h), (4, 4));
        assert_eq!(px.as_slice(), [23, 76, 118, 255].repeat(16));
        rec.stop()
    }

    #[test]
    fn timer_is_optional_and_checks_the_input_range() {
        assert_eq!(timer_ms(None).unwrap(), None);
        assert_eq!(timer_ms(Some(300)).unwrap(), Some(300_000));
        assert_eq!(timer_ms(Some(359_999)).unwrap(), Some(359_999_000));
        assert!(timer_ms(Some(0)).is_err());
        assert!(timer_ms(Some(360_000)).is_err());
    }

    #[test]
    fn clock_stops_during_capture_and_resumes_at_the_next_frame() {
        let mut clock = RecordingClock::default();
        let t = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(clock.begin_frame(t), Some(ms(0)));
        assert_eq!(clock.begin_frame(t + ms(20)), Some(ms(20)));
        clock.set_paused(true, t + ms(27));
        clock.set_paused(true, t + ms(50));
        assert_eq!(clock.begin_frame(t + ms(70)), None);
        clock.set_paused(false, t + ms(500));
        assert!(clock.since.is_none());
        assert_eq!(clock.begin_frame(t + ms(650)), Some(ms(27)));
        assert_eq!(clock.stop(t + ms(690)), ms(67));
        assert_eq!(clock.begin_frame(t + ms(700)), None);
        assert_eq!(clock.stop(t + ms(1200)), ms(67));
    }

    #[test]
    fn late_pixels_after_stop_or_pause_are_not_recorded() {
        use std::sync::mpsc::{Receiver, Sender, channel};
        struct SlowScreen(u8, Sender<()>, Receiver<()>);
        impl Screen for SlowScreen {
            fn region(&self) -> Rect {
                Rect { x: 0, y: 0, w: 4, h: 4 }
            }
            fn set_region(&mut self, _: Rect) -> anyhow::Result<()> {
                Ok(())
            }
            fn grab(
                &mut self,
                _: &CursorOptions,
                _: &mut Vec<u8>,
                _: Option<&Arc<Vec<u8>>>,
            ) -> anyhow::Result<Captured> {
                self.0 += 1;
                if self.0 == 2 {
                    self.1.send(())?;
                    self.2.recv_timeout(Duration::from_secs(5))?;
                }
                Ok(Captured { pixels: Arc::new(vec![self.0; 64]), different: true })
            }
        }
        for pause in [false, true] {
            let (entered, ready) = channel();
            let (resume, wait) = channel();
            let dir = std::env::temp_dir().join(format!("opencam_late_frame_{}", std::process::id()));
            let path = dir.join("정지.mp4");
            let direct = Mp4Stream::start(&path, 4, 4, 50, 80, true).unwrap();
            let mut options = test_options(false, Some(direct), None);
            options.direct_only = false;
            let rec = Recorder::spawn(SlowScreen(0, entered, wait), options, |_| {}).unwrap();
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            if pause {
                rec.set_paused(true);
            } else {
                rec.request_stop();
            }
            let end = rec.shared.clock.lock().elapsed;
            // 정지 단추를 누르고 나서야 두 번째 화면이 도착한다.
            std::thread::sleep(Duration::from_millis(160));
            resume.send(()).unwrap();
            if pause {
                let start = Instant::now();
                while !rec.status().paused && start.elapsed() < Duration::from_secs(3) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert!(rec.status().paused);
                assert_eq!(rec.latest_image().unwrap().2[0], 1);
            }
            let result = rec.stop();
            assert_eq!(result.frames.len(), 1, "정지 뒤 받은 화면을 넣었습니다");
            assert_eq!(result.frames[0].rgba()[0], 1);
            assert_eq!(result.frames[0].delay_ms, (end.as_millis() as u32).max(20));
            assert_eq!(result.direct.unwrap().unwrap(), path);
            let info = crate::import::probe_video(&path.to_string_lossy()).unwrap();
            let count = (end.as_secs_f64() * 50.0).round().max(1.0) as u64;
            assert_eq!(info.duration_ms, count * 20);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn stopping_during_the_last_capture_keeps_its_error() {
        use std::sync::mpsc::{Receiver, Sender, channel};
        struct SlowFailure(Sender<()>, Receiver<()>);
        impl Screen for SlowFailure {
            fn region(&self) -> Rect {
                Rect { x: 0, y: 0, w: 4, h: 4 }
            }
            fn set_region(&mut self, _: Rect) -> anyhow::Result<()> {
                Ok(())
            }
            fn grab(
                &mut self,
                _: &CursorOptions,
                _: &mut Vec<u8>,
                _: Option<&Arc<Vec<u8>>>,
            ) -> anyhow::Result<Captured> {
                self.0.send(())?;
                self.1.recv_timeout(Duration::from_secs(5))?;
                anyhow::bail!("모니터 연결 끊김")
            }
        }
        let (entered, ready) = channel();
        let (resume, wait) = channel();
        let rec = Recorder::spawn(SlowFailure(entered, wait), test_options(true, None, None), |_| {}).unwrap();
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(rec.status().stop_reason.is_none());
        rec.request_stop();
        resume.send(()).unwrap();
        assert!(rec.stop().stop_reason.unwrap().contains("모니터 연결 끊김"));
    }

    #[test]
    fn timer_does_not_count_paused_time() {
        let rec = start_static(true, None, timer_ms(Some(1)).unwrap());
        let start = Instant::now();
        while rec.latest_image().is_none() && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        rec.set_paused(true);
        std::thread::sleep(Duration::from_millis(1100));
        let paused = rec.status();
        assert!(paused.recording && paused.paused);
        assert_eq!(paused.timer_ms, Some(1000));
        rec.set_paused(false);
        while rec.status().recording && start.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let done = rec.status();
        assert!(!done.recording);
        assert_eq!(done.elapsed_ms, 1000);
        let result = rec.stop();
        assert_eq!(result.frames[0].delay_ms, 1000);
        assert_eq!(result.stop_reason.as_deref(), Some("녹화 타이머가 끝났습니다"));
    }

    #[test]
    fn static_screen_shares_pixels_and_only_merges_when_enabled() {
        let all = static_record(false, None).frames;
        assert!(all.len() > 1);
        assert_eq!(all.iter().map(|f| f.delay_ms).sum::<u32>(), 180);
        assert!(all.windows(2).all(|p| p[0].id != p[1].id && p[0].pixels_id() == p[1].pixels_id()));
        let merged = static_record(true, None).frames;
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].delay_ms, 180);
    }

    #[test]
    fn direct_only_writes_mp4_without_edit_buffers() {
        let dir = std::env::temp_dir().join(format!("opencam_direct_only_{}", std::process::id()));
        for format in [CaptureFormat::Rgba, CaptureFormat::Rgb24] {
            let path = dir.join(format!("{format:?}.mp4"));
            let stream = Mp4Stream::start_with(&path, (4, 4), 50, 80, true, crate::h264::Encoder::Cpu, format).unwrap();
            let result = static_record(false, Some(stream));
            assert!(result.frames.is_empty());
            assert!(!result.dropped);
            let path = result.direct.unwrap().unwrap();
            let info = crate::import::probe_video(&path.to_string_lossy()).unwrap();
            assert_eq!(info.duration_ms, 180);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore = "합성 화면을 실제 시간으로 62초 녹화한다."]
    fn default_mp4_keeps_recording_past_one_minute() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("opencam_long_{}", std::process::id()));
        let path = dir.join("long.mp4");
        let stream =
            Mp4Stream::start_with(&path, (4, 4), 50, 80, true, crate::h264::Encoder::Cpu, CaptureFormat::Rgb24)?;
        let rec = start_static(true, Some(stream), timer_ms(None)?);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(62) && rec.status().recording {
            std::thread::sleep(Duration::from_millis(50));
        }
        let status = rec.status();
        let result = rec.stop();
        assert!(status.recording && status.elapsed_ms > 60_000, "{:?}", status.stop_reason);
        assert!(result.frames.is_empty() && !result.dropped);
        assert_eq!(result.direct.unwrap().unwrap(), path);
        let info = crate::import::probe_video(&path.to_string_lossy())?;
        eprintln!("MP4 녹화 {}ms, 편집용 {}장", info.duration_ms, status.frames);
        assert!(info.duration_ms > 60_000);
        std::fs::remove_file(path)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    /// 60FPS로 10초: 한 칸(16.667ms)씩 600번 더하면 10초가 돼야 한다.
    /// 예전에는 매번 16ms로 잘라 넣어 9.6초가 됐다.
    #[test]
    fn frame_time_keeps_the_part_shorter_than_a_millisecond() {
        let mut frames = vec![Frame::from_rgba(1, 1, &[0; 4], 0)];
        let mut carry = Duration::ZERO;
        for _ in 0..600 {
            add_time(&mut frames, Duration::from_micros(16_667), &mut carry);
        }
        let delay = frames[0].delay_ms;
        assert!((9_999..=10_001).contains(&delay), "{delay}ms");
        assert!(carry < Duration::from_millis(1));
        add_time(&mut frames, Duration::from_millis(u64::from(u32::MAX)), &mut carry);
        assert_eq!(frames.len(), 2);
        assert_eq!((frames[0].delay_ms, frames[1].delay_ms), (u32::MAX, delay));
        assert_eq!(frames[0].pixels_id(), frames[1].pixels_id());
        assert_ne!(frames[0].id, frames[1].id);
    }

    #[test]
    fn moving_while_recording_keeps_the_size() {
        let now = Rect { x: 0, y: 0, w: 800, h: 600 };
        // 크기가 같으면 그대로 옮긴다
        let same = Rect { x: 100, y: 50, w: 800, h: 600 };
        assert_eq!(keep_size(same, now), same);
        // 배율이 1.5배인 모니터로 옮겨 픽셀 크기가 커져도, 가운데에 원래 크기로
        let bigger = Rect { x: 2000, y: 100, w: 1200, h: 900 };
        assert_eq!(keep_size(bigger, now), Rect { x: 2200, y: 250, w: 800, h: 600 });
    }

    #[test]
    fn frames_kept_before_memory_limit_do_not_absorb_the_rest_of_direct_recording() {
        let dir = std::env::temp_dir().join(format!("opencam_direct_limit_{}", std::process::id()));
        let opts = RecordOptions {
            fps: 50,
            skip_same_frame: false,
            timer_ms: Some(600),
            direct_only: false,
            max_bytes: 1, // 첫 프레임에서 바로 한도
            cursor: CursorOptions {
                draw: false,
                highlight: false,
                highlight_color: 0,
                click_fx: false,
                left_color: 0,
                right_color: 0,
            },
            direct: Some(Mp4Stream::start(&dir.join("d.mp4"), 4, 4, 50, 80, true).unwrap()),
            audio: None,
            drop_frames_after_limit: true,
        };
        let rec = Recorder::spawn(FakeScreen(0), opts, |_| {}).unwrap();
        // 타이머가 끝나 스스로 멈출 때까지 기다린다
        let t = Instant::now();
        while rec.status().recording && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let result = rec.stop();
        assert!(result.dropped);
        assert!(matches!(result.direct, Some(Ok(_))));
        assert_eq!(result.frames.len(), 1);
        // 예전에는 편집용 프레임을 그만 모은 뒤의 녹화 시간(약 0.6초)이 모두 이 프레임에 더해졌다
        assert!(result.frames[0].delay_ms < 300, "{}ms", result.frames[0].delay_ms);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_recording_keeps_the_sound_and_reports_the_saved_path() -> anyhow::Result<()> {
        let path = std::env::temp_dir().join(format!("opencam-partial-{}.mp4", std::process::id()));
        let mut stream = Mp4Stream::start(&path, 16, 16, 10, 80, false)?;
        let mut written = 0;
        let picture = Picture::Pixels(Arc::new(vec![20; 16 * 16 * 4]));
        picture.push(&mut stream, 1, &mut written)?;
        picture.push(&mut stream, 9, &mut written)?;
        assert_eq!(written, 10);
        // GPU 없이도 일부 저장된 1초 영상에 더 긴 소리를 합쳐 본다.
        let mut saved = stream.finish()?;
        saved.partial = true;
        let (capture, tx, mut file) = audio::pending_capture();
        let temp = file.path().to_owned();
        file.encode_tone(72_000)?;
        tx.send(Ok(file)).unwrap();
        let (result, warning) = finish_direct(Ok(saved), Some(capture), Duration::from_millis(written * 100));
        let notice = result.unwrap_err();
        assert!(notice.contains("받은 화면까지만") && notice.contains(path.to_string_lossy().as_ref()));
        assert_eq!(warning, None);
        assert!(!temp.exists());
        let (has_audio, secs) = crate::export::probe_audio(&path);
        assert!(has_audio && (secs - 1.0).abs() < 0.05);
        let out = opencam_media::command()?
            .args(["-v", "error", "-xerror", "-i"])
            .arg(&path)
            .args(["-map", "0:a:0", "-ac", "1", "-ar", "48000", "-f", "s16le", "-"])
            .output()?;
        assert!(out.status.success());
        assert!((47_000..50_000).contains(&(out.stdout.len() / 2)));
        assert!(out.stdout.as_chunks::<2>().0.iter().any(|s| i16::from_le_bytes(*s).unsigned_abs() > 2000));
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn failed_video_preserves_completed_audio_and_reports_it() -> anyhow::Result<()> {
        let (capture, tx, mut file) = audio::pending_capture();
        let path = file.path().to_owned();
        file.encode_tone(48_000)?;
        tx.send(Ok(file)).unwrap();
        let (video, warning) = finish_direct(Err("영상 실패".into()), Some(capture), Duration::from_secs(1));
        let notice = video.unwrap_err();
        assert!(notice.contains("영상 실패") && notice.contains(&warning.unwrap()));
        assert!(notice.contains(path.to_string_lossy().as_ref()) && crate::export::probe_audio(&path).0);
        std::fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn partial_recording_reports_audio_failure_too() {
        let (capture, tx, file) = audio::pending_capture();
        let saved = SavedMp4 { path: file.path().to_owned(), partial: true };
        tx.send(Err(anyhow::anyhow!("소리 장치 중단"))).unwrap();
        let (result, warning) = finish_direct(Ok(saved), Some(capture), Duration::from_secs(1));
        let notice = result.unwrap_err();
        assert!(notice.contains("받은 화면까지만") && notice.contains("소리 장치 중단"));
        assert!(notice.contains(&warning.unwrap()));
    }

    #[test]
    fn locked_video_keeps_the_original_and_a_separate_sound_file() -> anyhow::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

        let path = std::env::temp_dir().join(format!("opencam-locked-{}.mp4", std::process::id()));
        let mut stream = Mp4Stream::start(&path, 16, 16, 10, 80, false)?;
        stream.push(Arc::new(vec![0; 16 * 16 * 4]), 10)?;
        let mut saved = stream.finish()?;
        saved.partial = true;
        let original = std::fs::read(&path)?;
        let locked = std::fs::File::options()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .open(&path)?;
        let (capture, tx, mut file) = audio::pending_capture();
        let sound = file.path().to_owned();
        file.encode_tone(48_000)?;
        tx.send(Ok(file)).unwrap();
        let (result, warning) = finish_direct(Ok(saved), Some(capture), Duration::from_secs(1));
        let notice = result.unwrap_err();
        assert!(notice.contains(path.to_string_lossy().as_ref()) && notice.contains(&warning.unwrap()));
        assert!(notice.contains(sound.to_string_lossy().as_ref()) && sound.extension().unwrap() == "m4a");
        assert_eq!(std::fs::read(&path)?, original);
        assert!(crate::export::probe_audio(&sound).0);
        drop(locked);
        std::fs::remove_file(path)?;
        std::fs::remove_file(sound)?;
        Ok(())
    }

    /// 소리와 함께 바로 저장: 일시정지를 섞어도 MP4에 소리가 들어가고 길이가 영상과 같다.
    /// 소리 장치가 없으면 건너뛴다.
    #[test]
    fn direct_recording_with_sound_has_an_audio_track_as_long_as_the_video() {
        let dir = std::env::temp_dir().join(format!("opencam_direct_audio_{}", std::process::id()));
        let direct = Mp4Stream::start(&dir.join("d.mp4"), 4, 4, 50, 80, false).unwrap();
        let Ok(sound) = AudioCapture::start(&dir.join("d.mp4")) else {
            eprintln!("소리 장치가 없어 건너뜀");
            let _ = direct.finish();
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let audio_path = sound.path().to_owned();
        let opts = RecordOptions {
            fps: 50,
            skip_same_frame: false,
            timer_ms: None,
            direct_only: false,
            max_bytes: usize::MAX,
            cursor: CursorOptions {
                draw: false,
                highlight: false,
                highlight_color: 0,
                click_fx: false,
                left_color: 0,
                right_color: 0,
            },
            direct: Some(direct),
            audio: Some(sound),
            drop_frames_after_limit: true,
        };
        let rec = Recorder::spawn(FakeScreen(0), opts, |_| {}).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        rec.set_paused(true);
        std::thread::sleep(Duration::from_millis(400));
        rec.set_paused(false);
        std::thread::sleep(Duration::from_millis(500));
        let result = rec.stop();
        assert_eq!(result.audio_warning, None);
        let path = result.direct.unwrap().unwrap();
        let (has_audio, secs) = crate::export::probe_audio(&path);
        assert!(has_audio);
        // 일시정지 0.4초는 빠지고 약 1초
        assert!((0.8..1.3).contains(&secs), "{secs}초");
        assert!(!audio_path.exists(), "소리 임시 파일을 남기지 않는다");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
