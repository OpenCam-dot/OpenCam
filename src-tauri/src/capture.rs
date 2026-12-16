//! DXGI Desktop Duplication 화면 캡처.
//!
//! 캡처 방식:
//! - 모니터마다 Duplication을 따로 연다
//! - GPU로 바로 넘길 때는 새 화면이 도착할 때까지 최대 4ms, 그 외에는 첫 장 뒤로 기다리지 않는다
//! - 작은 영역은 GPU에서 먼저 잘라 CPU 읽기용 텍스처로 복사한다
//! - 녹화 영역과 겹치는 부분만 잘라 붙인다
//! - HDR(R16G16B16A16_FLOAT)이면 일반 색으로 바꾼다

mod bgra;
mod gpu;
pub(crate) use gpu::GpuFrame;

use crate::frame::CaptureFormat;
use anyhow::{Context, Result, anyhow};
use bgra::bgra_row_to_rgba;
use std::sync::Arc;
use windows::Win32::Foundation::{HMODULE, POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Interface;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    fn checked_pixels(self) -> Result<usize> {
        if self.w <= 0 || self.h <= 0 || self.x.checked_add(self.w).is_none() || self.y.checked_add(self.h).is_none() {
            return Err(anyhow!("녹화 영역이 잘못됐습니다"));
        }
        crate::frame::packable_len(self.w as u32, self.h as u32)
            .map(|n| n / 4)
            .ok_or_else(|| anyhow!("녹화 영역이 너무 큽니다"))
    }

    fn intersect(&self, o: &Rect) -> Option<Rect> {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (self.x + self.w).min(o.x + o.w);
        let y1 = (self.y + self.h).min(o.y + o.h);
        (x1 > x0 && y1 > y0).then(|| Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
    }
}

struct Output {
    bounds: Rect,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output: IDXGIOutput1,
    dup: Option<IDXGIOutputDuplication>,
    readback: Option<Readback>,
    gpu_copy: Option<GpuCopy>,
    got_first: bool,
    /// 녹화 영역이 옮겨져서, 받아 둔 화면에서 새 자리를 다시 떠 와야 한다
    stale: bool,
    /// 모니터가 돌아간 정도 (90° 단위, 0~3). 돌린 모니터의 화면 이미지는 회전 전 방향으로 온다.
    quarter: u8,
}

struct GpuCopy {
    texture: ID3D11Texture2D,
    // 첫 화면을 기다리다 시간이 지나도 아직 쓰지 않은 텍스처를 읽지 않는다.
    ready: bool,
}

/// 작은 영역은 GPU에서 잘라서 CPU로 보낸다. 녹화 틀을 옮길 때 화면이 멈춰 있어도
/// 바로 새 자리를 읽도록 마지막 원본 한 장은 GPU 안에 남긴다.
struct Readback {
    source: (u32, u32, DXGI_FORMAT),
    size: (u32, u32),
    staging: ID3D11Texture2D,
    snapshot: Option<ID3D11Texture2D>,
    crop_failed: bool,
}

fn crop_box(bounds: Rect, part: Rect, quarter: u8, size: (u32, u32)) -> Option<D3D11_BOX> {
    // 회전한 화면, 크기가 다른 화면은 검증과 회전을 맡는 기존 경로를 쓴다.
    if quarter != 0
        || (bounds.w as u32, bounds.h as u32) != size
        || bounds.intersect(&part) != Some(part)
        || i64::from(part.w) * i64::from(part.h) * 2 > i64::from(bounds.w) * i64::from(bounds.h)
    {
        return None;
    }
    let (left, top) = ((part.x - bounds.x) as u32, (part.y - bounds.y) as u32);
    Some(D3D11_BOX { left, top, front: 0, right: left + part.w as u32, bottom: top + part.h as u32, back: 1 })
}

impl Readback {
    fn create(device: &ID3D11Device, source: (u32, u32, DXGI_FORMAT), crop: Option<&D3D11_BOX>) -> Result<Self> {
        let (w, h, format) = source;
        let texture = |(width, height), cpu: bool| -> Result<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: if cpu { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
                CPUAccessFlags: if cpu { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
                ..Default::default()
            };
            let mut tex = None;
            unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex))? };
            tex.ok_or_else(|| anyhow!("화면을 담을 메모리를 만들 수 없습니다"))
        };
        let size = crop.map_or((w, h), |r| (r.right - r.left, r.bottom - r.top));
        let snapshot = if crop.is_some() { Some(texture((w, h), false)?) } else { None };
        Ok(Self { source, size, staging: texture(size, true)?, snapshot, crop_failed: false })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CursorOptions {
    pub draw: bool,
    pub highlight: bool,
    pub highlight_color: u32,
    pub click_fx: bool,
    pub left_color: u32,
    pub right_color: u32,
}

impl CursorOptions {
    fn draws(&self) -> bool {
        self.draw || self.highlight || self.click_fx
    }
}

pub struct Captured {
    pub pixels: Arc<Vec<u8>>,
    /// 캡처 중 직전 화면과 다른 픽셀을 이미 찾았다.
    pub different: bool,
}

pub struct Capturer {
    region: Rect,
    outputs: Vec<Output>,
    gpu: Option<gpu::Transfer>,
    /// 녹화 영역 크기의 캔버스. 바뀐 모니터 부분만 덮어쓴다.
    canvas: Canvas,
    /// 화면 연결을 잃고(해상도 변경, 관리자 권한 창 등) 아직 다시 잡지 못한 때부터의 시각
    lost_since: Option<std::time::Instant>,
}

/// 화면 연결을 잃은 뒤 이만큼 다시 잡아 보고, 그래도 안 되면 녹화를 멈춘다
const RECONNECT_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// 모든 모니터의 (위치, 크기) 목록
pub fn monitors() -> Result<Vec<Rect>> {
    let mut out = vec![];
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut ai = 0;
        while let Ok(adapter) = factory.EnumAdapters1(ai) {
            let mut oi = 0;
            while let Ok(output) = adapter.EnumOutputs(oi) {
                let d = output.GetDesc()?;
                if d.AttachedToDesktop.as_bool() {
                    out.push(rect_of(&d.DesktopCoordinates));
                }
                oi += 1;
            }
            ai += 1;
        }
    }
    Ok(out)
}

fn rect_of(r: &RECT) -> Rect {
    Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
}

impl Capturer {
    pub fn new(region: Rect, format: CaptureFormat) -> Result<Self> {
        let pixels = region.checked_pixels()?;
        let outputs = Self::open_outputs(region, vec![])?;
        Ok(Capturer { region, outputs, gpu: None, canvas: Canvas::black(pixels, format)?, lost_since: None })
    }

    fn open_outputs(region: Rect, mut previous: Vec<Output>) -> Result<Vec<Output>> {
        let mut outputs = vec![];
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut ai = 0;
            while let Ok(adapter) = factory.EnumAdapters1(ai) {
                ai += 1;
                let mut oi = 0;
                while let Ok(output) = adapter.EnumOutputs(oi) {
                    oi += 1;
                    let desc = output.GetDesc()?;
                    if !desc.AttachedToDesktop.as_bool() {
                        continue;
                    }
                    let bounds = rect_of(&desc.DesktopCoordinates);
                    if bounds.intersect(&region).is_none() {
                        continue;
                    }
                    // 한 모니터를 두 번 열면 DXGI가 거부한다. 경계로 옮길 때 기존 연결과 원본을 이어 쓴다.
                    if let Some(i) = previous.iter().position(|o| {
                        o.bounds == bounds
                            && o.dup.is_some()
                            && o.output.GetDesc().is_ok_and(|d| d.Monitor == desc.Monitor)
                    }) {
                        let mut o = previous.swap_remove(i);
                        o.stale = true;
                        outputs.push(o);
                        continue;
                    }
                    let mut device = None;
                    let mut context = None;
                    D3D11CreateDevice(
                        &adapter,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                    .context("D3D11CreateDevice failed")?;
                    let mut o = Output {
                        bounds,
                        device: device.ok_or_else(|| anyhow!("no d3d device"))?,
                        context: context.ok_or_else(|| anyhow!("no d3d context"))?,
                        output: output.cast()?,
                        dup: None,
                        readback: None,
                        gpu_copy: None,
                        got_first: false,
                        stale: false,
                        quarter: 0,
                    };
                    o.open()?;
                    outputs.push(o);
                }
            }
        }
        if outputs.is_empty() {
            return Err(anyhow!("녹화 영역이 어떤 모니터와도 겹치지 않습니다"));
        }
        Ok(outputs)
    }

    pub fn region(&self) -> Rect {
        self.region
    }

    /// 이미 연결된 모니터는 받아 둔 화면에서 새 위치를 바로 읽고, 새로 걸친 모니터만 연다.
    pub fn set_region(&mut self, region: Rect) -> Result<()> {
        let pixels = region.checked_pixels()?;
        if region.w != self.region.w || region.h != self.region.h {
            if self.gpu.is_some() {
                return Err(anyhow!("MP4 녹화 중에는 화면 크기를 바꿀 수 없습니다"));
            }
            self.canvas = Canvas::black(pixels, self.canvas.format)?;
        } else {
            // 모니터가 없는 부분에 예전 그림이 남지 않게 한다.
            self.canvas.clear();
        }
        self.region = region;
        match Self::open_outputs(region, std::mem::take(&mut self.outputs)) {
            Ok(outputs) => {
                self.outputs = outputs;
                self.lost_since = None;
            }
            Err(_) => {
                // 모니터 구성이 바뀌는 중이면 grab()에서 다시 연결한다.
                self.lost_since.get_or_insert_with(std::time::Instant::now);
            }
        }
        Ok(())
    }

    /// 현재 화면을 녹화 시작 때 정한 픽셀 형식으로 돌려준다.
    pub fn grab(
        &mut self,
        cursor: &CursorOptions,
        spare: &mut Vec<u8>,
        previous: Option<&Arc<Vec<u8>>>,
    ) -> Result<Captured> {
        self.update(cursor, spare, previous)?;
        let frame = self.canvas.publish(self.region, pointer(cursor));
        *spare = std::mem::take(&mut self.canvas.spare);
        Ok(Captured { pixels: frame, different: self.canvas.comparison == Comparison::Different })
    }

    fn update(
        &mut self,
        cursor: &CursorOptions,
        spare: &mut Vec<u8>,
        previous: Option<&Arc<Vec<u8>>>,
    ) -> Result<()> {
        // 화면 연결을 잃은 채 1초가 지나면 모니터 목록부터 새로 만든다 (해상도·회전이 바뀌면 옛 연결로는 다시 열리지 않는다)
        if let Some(t) = self.lost_since
            && t.elapsed() >= std::time::Duration::from_secs(1)
        {
            // 일부 모니터만 끊겼을 때도 나머지 연결을 중복해서 열지 않는다.
            match Self::open_outputs(self.region, std::mem::take(&mut self.outputs)) {
                Ok(outputs) => {
                    // 연결이 끊긴 동안 모니터가 사라지거나 작아졌으면, 이제 덮어쓰지 않는 자리가 생긴다.
                    self.canvas.clear();
                    self.outputs = outputs;
                }
                Err(e) if t.elapsed() >= RECONNECT_LIMIT => return Err(e.context("화면을 다시 잡지 못했습니다")),
                Err(_) => {}
            }
        }
        self.canvas.spare = std::mem::take(spare);
        let region = self.region;
        // 한 모니터에서 한 번만 덮어쓸 때만 직전 원본과 비교한다.
        // 영역 이동, 여러 모니터 조합, 커서 효과는 완성된 화면끼리 비교해야 한다.
        self.canvas.begin_comparison(previous, !cursor.draws() && self.outputs.len() == 1 && !self.outputs[0].stale);
        // set_region에서 새 모니터를 못 열어 목록을 비워 둔 경우도 연결을 잃은 것으로 친다.
        // 아니면 재연결 시각이 매번 지워져 검은 화면만 끝없이 녹화됐다.
        let mut lost = self.outputs.is_empty();
        for o in &mut self.outputs {
            let Some(part) = o.bounds.intersect(&region) else {
                continue;
            };
            // 연결을 잃었으면 다시 열어 본다. 아직 안 되면(관리자 권한 창이 떠 있는 동안 등) 이번에는 건너뛰고
            // 다음에 다시 해 본다. 예전에는 한 번 실패하면 다음 캡처에서 녹화가 끝났다.
            if o.dup.is_none() && o.open().is_err() {
                lost = true;
                continue;
            }
            // 영역이 옮겨졌으면 받아 둔 화면에서 새 자리를 떠 온다. 받아 둔 것이 없으면 새 화면을 기다린다.
            if o.stale {
                o.stale = false;
                if !o.recopy(&region, &part, &mut self.canvas) {
                    o.got_first = false;
                }
            }
            // 첫 화면은 반드시 받아야 한다. 새로 연 직후에는 이미지 없이(LastPresentTime 0) 오는 경우가 있어
            // 진짜 화면이 올 때까지 잠깐(최대 1초) 기다리고, 그래도 없으면 받은 그대로 쓴다.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
            loop {
                let first = !o.got_first;
                let force = first && std::time::Instant::now() >= deadline;
                // 인코더로 바로 보낼 때는 모니터 갱신 직전에 도착해 앞 장을 반복하는 일을 줄인다.
                let timeout = if first { 100 } else if o.gpu_copy.is_some() { 4 } else { 0 };
                match o.acquire(timeout, force, &region, &part, &mut self.canvas) {
                    Ok(copied) => o.got_first |= copied || force,
                    Err(e) => {
                        // 접근 권한을 잃으면(해상도 변경, UAC 화면 등) 다시 연다
                        let code = e.downcast_ref::<windows::core::Error>().map(|e| e.code());
                        if code == Some(DXGI_ERROR_ACCESS_LOST) {
                            o.dup = None;
                            lost |= o.open().is_err();
                            break;
                        } else if code != Some(DXGI_ERROR_WAIT_TIMEOUT) {
                            return Err(e);
                        }
                    }
                }
                if o.got_first || force || o.dup.is_none() {
                    break;
                }
            }
        }
        self.lost_since = if lost { self.lost_since.or(Some(std::time::Instant::now())) } else { None };
        Ok(())
    }
}

#[derive(PartialEq, Eq, Default)]
enum Comparison {
    #[default]
    Skip,
    Ready,
    Different,
}

/// 깨끗한 원본과 커서를 그린 화면을 구분한다. 저장·화면 복사가 읽고 있는 프레임은 건드리지 않는다.
struct Canvas {
    clean: Arc<Vec<u8>>,
    format: CaptureFormat,
    overlay: Option<CursorFrame>,
    older: Option<CursorFrame>,
    spare: Vec<u8>,
    converted: Vec<u8>,
    comparison: Comparison,
}

struct CursorFrame {
    cursor: Pointer,
    pixels: Arc<Vec<u8>>,
    // 강조 원과 아이콘이 덮은 곳. 커서의 기준점이 가운데가 아닐 수도 있다.
    drawn: [Option<Rect>; 2],
}

impl Canvas {
    fn black(pixels: usize, format: CaptureFormat) -> Result<Self> {
        let bytes = pixels.checked_mul(format.bytes()).context("녹화 영역이 너무 큽니다")?;
        let mut px = Vec::new();
        px.try_reserve_exact(bytes).context("녹화 화면을 담을 메모리가 부족합니다")?;
        px.resize(bytes, 0);
        if format == CaptureFormat::Rgba {
            clear_canvas_black(&mut px);
        }
        Ok(Self::new(px, format))
    }

    fn new(px: Vec<u8>, format: CaptureFormat) -> Self {
        Self {
            clean: Arc::new(px),
            format,
            overlay: None,
            older: None,
            spare: Vec::new(),
            converted: Vec::new(),
            comparison: Comparison::Skip,
        }
    }

    fn begin_comparison(&mut self, previous: Option<&Arc<Vec<u8>>>, single: bool) {
        self.comparison =
            if single && self.format == CaptureFormat::Rgba && previous.is_some_and(|p| Arc::ptr_eq(&self.clean, p)) {
                Comparison::Ready
            } else {
                Comparison::Skip
            };
    }

    fn clear(&mut self) {
        match self.format {
            CaptureFormat::Rgba => clear_canvas_black(self.edit(true)),
            CaptureFormat::Rgb24 => self.edit(true).fill(0),
        }
    }

    fn copy_texture(&mut self, tex: &Texture, quarter: u8, bounds: Rect, region: Rect, part: Rect) -> Result<()> {
        if region.checked_pixels()? * self.format.bytes() != self.clean.len() || region.intersect(&part) != Some(part) {
            return Err(anyhow!("녹화 영역이 캔버스와 맞지 않습니다"));
        }
        let monitor = (bounds.w as usize, bounds.h as usize);
        let from = ((part.x - bounds.x) as usize, (part.y - bounds.y) as usize);
        let (w, h) = (part.w as usize, part.h as usize);
        let (tx, ty) = ((part.x - region.x) as usize, (part.y - region.y) as usize);
        let width = region.w as usize;
        let compare = std::mem::take(&mut self.comparison) == Comparison::Ready;
        if compare && region == part && quarter == 0 && !tex.hdr {
            tex.checked_rotation(quarter, monitor, from, (w, h))?;
            let src_row = |y: usize| &tex.px[(from.1 + y) * tex.pitch + from.0 * 4..][..w * 4];
            let first = self
                .clean
                .chunks_exact(w * 4)
                .enumerate()
                .position(|(y, row)| !crate::simd::same_bgra(src_row(y), row));
            let Some(first) = first else {
                // 이전 그림을 그대로 쓴다. 새 버퍼를 만들거나 픽셀을 다시 쓰지 않는다.
                return Ok(());
            };
            self.comparison = Comparison::Different;
            let previous = self.clean.clone();
            let dst = self.edit(true);
            let start = first * w * 4;
            dst[..start].copy_from_slice(&previous[..start]);
            for y in first..h {
                bgra_row_to_rgba(src_row(y), &mut dst[y * w * 4..][..w * 4]);
            }
            return Ok(());
        }
        if self.format == CaptureFormat::Rgba {
            return copy_part(tex, quarter, monitor, from, (w, h), self.edit(region == part), width, (tx, ty));
        }

        let rotation = tex.checked_rotation(quarter, monitor, from, (w, h))?;
        let mut converted = std::mem::take(&mut self.converted);
        let dst = &mut self.edit(region == part)[(ty * width + tx) * 3..];
        if rotation == 0 && !tex.hdr {
            // 보통 화면은 캡처와 동시에 알파를 버린다. 모니터 사이의 빈 부분은 검은색으로 남긴다.
            for row in 0..h {
                let src = &tex.px[(from.1 + row) * tex.pitch + from.0 * 4..][..w * 4];
                crate::simd::pack_rgb(src, &mut dst[row * width * 3..][..w * 3], true);
            }
        } else {
            // 회전·HDR 변환은 편집용과 공유하되 임시 그림은 최대 64줄만 둔다.
            converted.resize(w * h.min(64) * 4, 0);
            for start in (0..h).step_by(64) {
                let rows = (h - start).min(64);
                copy_part(tex, rotation, monitor, (from.0, from.1 + start), (w, rows), &mut converted, w, (0, 0))?;
                for row in 0..rows {
                    let src = &converted[row * w * 4..][..w * 4];
                    crate::simd::pack_rgb(src, &mut dst[(start + row) * width * 3..][..w * 3], false);
                }
            }
        }
        self.converted = converted;
        Ok(())
    }

    fn edit(&mut self, full: bool) -> &mut [u8] {
        self.overlay = None;
        if let Some(old) = self.older.take()
            && self.spare.is_empty()
            && let Ok(buf) = Arc::try_unwrap(old.pixels)
        {
            self.spare = buf;
        }
        if Arc::get_mut(&mut self.clean).is_none() {
            let mut buf = std::mem::take(&mut self.spare);
            if full {
                buf.resize(self.clean.len(), 0);
            } else {
                buf.clone_from(&self.clean);
            }
            self.clean = Arc::new(buf);
        }
        Arc::get_mut(&mut self.clean).unwrap()
    }

    fn publish(&mut self, region: Rect, cursor: Option<Pointer>) -> Arc<Vec<u8>> {
        let Some(cursor) = cursor else {
            self.overlay = None;
            self.older = None;
            return self.clean.clone();
        };
        if let Some(last) = &self.overlay
            && last.cursor == cursor
        {
            return last.pixels.clone();
        }
        // 바탕이 그대로이고 두 장 전 화면을 읽는 곳이 없으면, 그때 커서가 가린 곳만 복원한다.
        let mut buf = if let Some(old) = self.older.take()
            && let Ok(mut buf) = Arc::try_unwrap(old.pixels)
        {
            let bytes = self.format.bytes();
            for r in old.drawn.into_iter().flatten() {
                for y in r.y..r.y + r.h {
                    let start = (y as usize * region.w as usize + r.x as usize) * bytes;
                    let row = start..start + r.w as usize * bytes;
                    buf[row.clone()].copy_from_slice(&self.clean[row]);
                }
            }
            buf
        } else {
            let mut buf = std::mem::take(&mut self.spare);
            buf.clone_from(&self.clean);
            buf
        };
        let drawn = draw_cursor(&mut buf, region, cursor, self.format);
        let frame = Arc::new(buf);
        self.older = self.overlay.replace(CursorFrame { cursor, pixels: frame.clone(), drawn });
        frame
    }
}

impl Output {
    fn open(&mut self) -> Result<()> {
        unsafe {
            // 이미 계산한 잘라낼 위치는 이전 배치 기준이다. 배치가 바뀌었으면 모니터 목록부터 다시 얻는다.
            // 여기서 bounds만 바꾸면 녹화 영역과 겹치지 않게 된 모니터의 마지막 장면이 계속 남는다.
            let desc = self.output.GetDesc()?;
            if !desc.AttachedToDesktop.as_bool() || rect_of(&desc.DesktopCoordinates) != self.bounds {
                return Err(anyhow!("모니터 위치나 크기가 바뀌었습니다"));
            }
            // DuplicateOutput1로 BGRA8만 요청하면 HDR 화면도 OS가 일반 색으로 바꿔 준다
            let dup = match self.output.cast::<IDXGIOutput5>() {
                Ok(o5) => o5
                    .DuplicateOutput1(&self.device, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM])
                    .or_else(|_| self.output.DuplicateOutput(&self.device)),
                Err(_) => self.output.DuplicateOutput(&self.device),
            }
            .context("DuplicateOutput failed")?;
            self.quarter = match dup.GetDesc().Rotation {
                DXGI_MODE_ROTATION_ROTATE90 => 1,
                DXGI_MODE_ROTATION_ROTATE180 => 2,
                DXGI_MODE_ROTATION_ROTATE270 => 3,
                _ => 0,
            };
            self.readback = None;
            // 같은 모니터와 장치로 다시 연결하는 동안에는 직전 원본을 계속 쓸 수 있다.
            if self.quarter != 0 {
                self.gpu_copy = None;
            }
            self.dup = Some(dup);
        }
        self.got_first = false;
        Ok(())
    }

    fn recopy(&mut self, region: &Rect, part: &Rect, canvas: &mut Canvas) -> bool {
        // 같은 모니터 안에서 옮기면 GPU에 보관한 전체 화면에서 새 위치를 자른다.
        // 여러 모니터에 걸치면 원본을 기존 캔버스에 돌려 놓고 합성한다.
        if let Some(copy) = &self.gpu_copy
            && region == part
        {
            return copy.ready;
        }
        if let Some(copy) = self.gpu_copy.take()
            && copy.ready
        {
            let key = (self.bounds.w as u32, self.bounds.h as u32, DXGI_FORMAT_B8G8R8A8_UNORM);
            return self.read(&copy.texture, key, region, part, canvas, false).is_ok();
        }
        if !self.got_first {
            return false;
        }
        let Some(readback) = &self.readback else { return false };
        let source = readback.source;
        if let Some(snapshot) = readback.snapshot.clone() {
            // 새 부분의 크기나 위치가 달라도 이 원본만 있으면 다시 읽을 수 있다.
            return self.read(&snapshot, source, region, part, canvas, true).is_ok();
        }
        unsafe { self.copy_staging(readback, region, part, *part, canvas).is_ok() }
    }

    fn read(
        &mut self,
        tex: &ID3D11Texture2D,
        source: (u32, u32, DXGI_FORMAT),
        region: &Rect,
        part: &Rect,
        canvas: &mut Canvas,
        replay: bool,
    ) -> Result<()> {
        let crop = crop_box(self.bounds, *part, self.quarter, (source.0, source.1));
        let size = (part.w as u32, part.h as u32);
        let replace = self.readback.as_ref().is_none_or(|r| {
            r.source != source
                || (r.snapshot.is_some() && (crop.is_none() || r.size != size))
                || (r.snapshot.is_none() && !r.crop_failed && crop.is_some())
        });
        if replace {
            // GPU 원본을 더 둘 공간이 없으면 전체 읽기로 돌아간다.
            self.readback = Some(match &crop {
                Some(area) => Readback::create(&self.device, source, Some(area)).or_else(|_| -> Result<Readback> {
                    let mut r = Readback::create(&self.device, source, None)?;
                    r.crop_failed = true;
                    Ok(r)
                })?,
                None => Readback::create(&self.device, source, None)?,
            });
        }
        let r = self.readback.as_ref().unwrap();
        unsafe {
            if let (Some(snapshot), Some(area)) = (&r.snapshot, &crop) {
                if !replay || replace {
                    self.context.CopyResource(snapshot, tex);
                }
                self.context.CopySubresourceRegion(&r.staging, 0, 0, 0, 0, tex, 0, Some(area));
            } else {
                self.context.CopyResource(&r.staging, tex);
            }
            self.copy_staging(r, region, part, *part, canvas)
        }
    }

    /// 녹화 틀을 옮겼을 때 쓸 원본도 최신 상태로 유지한다. 바뀐 부분이 넓으면 전체 복사를 쓴다.
    fn read_change(
        &self,
        tex: &ID3D11Texture2D,
        area: D3D11_BOX,
        region: &Rect,
        part: &Rect,
        canvas: &mut Canvas,
    ) -> Result<bool> {
        let Some(r) = &self.readback else { return Ok(false) };
        let dirty = Rect {
            x: self.bounds.x + area.left as i32,
            y: self.bounds.y + area.top as i32,
            w: (area.right - area.left) as i32,
            h: (area.bottom - area.top) as i32,
        };
        let inside = dirty.intersect(part);
        if inside.is_some_and(|a| i64::from(a.w) * i64::from(a.h) * 4 > i64::from(part.w) * i64::from(part.h)) {
            return Ok(false);
        }
        unsafe {
            // 원본은 모니터 좌표, 잘라 둔 텍스처는 녹화 틀의 왼쪽 위가 원점이다.
            let full = r.snapshot.as_ref().unwrap_or(&r.staging);
            self.context.CopySubresourceRegion(full, 0, area.left, area.top, 0, tex, 0, Some(&area));
            if let Some(patch) = inside {
                if r.snapshot.is_some() {
                    let src = D3D11_BOX {
                        left: (patch.x - self.bounds.x) as u32,
                        top: (patch.y - self.bounds.y) as u32,
                        right: (patch.x + patch.w - self.bounds.x) as u32,
                        bottom: (patch.y + patch.h - self.bounds.y) as u32,
                        front: 0,
                        back: 1,
                    };
                    self.context.CopySubresourceRegion(
                        &r.staging,
                        0,
                        (patch.x - part.x) as u32,
                        (patch.y - part.y) as u32,
                        0,
                        tex,
                        0,
                        Some(&src),
                    );
                }
                self.copy_staging(r, region, part, patch, canvas)?;
            }
        }
        Ok(true)
    }

    /// staging 텍스처의 위치는 그대로 두고 바뀐 부분만 캔버스로 옮긴다.
    unsafe fn copy_staging(
        &self,
        r: &Readback,
        region: &Rect,
        part: &Rect,
        patch: Rect,
        canvas: &mut Canvas,
    ) -> Result<()> {
        let staging = &r.staging;
        let (w, h) = r.size;
        let format = r.source.2;
        let bounds = if r.snapshot.is_some() { *part } else { self.bounds };
        unsafe {
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            if map.pData.is_null() {
                self.context.Unmap(staging, 0);
                return Err(anyhow!("화면 이미지를 읽을 수 없습니다"));
            }
            let hdr = format == DXGI_FORMAT_R16G16B16A16_FLOAT;
            let bpp = if hdr { 8 } else { 4 };
            let Some(bytes) = (map.RowPitch as usize).checked_mul(h as usize).filter(|&n| n <= isize::MAX as usize)
            else {
                self.context.Unmap(staging, 0);
                return Err(anyhow!("화면 이미지 크기가 너무 큽니다"));
            };
            let src = std::slice::from_raw_parts(map.pData as *const u8, bytes);
            let copied = canvas.copy_texture(
                &Texture { px: src, pitch: map.RowPitch as usize, w: w as usize, h: h as usize, bpp, hdr },
                self.quarter,
                bounds,
                *region,
                patch,
            );
            self.context.Unmap(staging, 0);
            copied
        }
    }

    /// 새 화면을 받아 캔버스에 옮긴다. 화면 이미지를 실제로 옮겼으면 true.
    /// force면 이미지가 없다고 표시된 프레임이라도 옮긴다.
    fn acquire(&mut self, timeout: u32, force: bool, region: &Rect, part: &Rect, canvas: &mut Canvas) -> Result<bool> {
        let dup = self.dup.as_ref().ok_or_else(|| anyhow!("duplication closed"))?.clone();
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            dup.AcquireNextFrame(timeout, &mut info, &mut res)?;
            let result = (|| -> Result<bool> {
                // 커서만 움직였을 때는 화면 이미지가 바뀌지 않았다 (force여도 자원 없으면 건너뛴다)
                if info.LastPresentTime == 0 && (!force || res.is_none()) {
                    return Ok(false);
                }
                let Some(res) = res else {
                    return Ok(false);
                };
                let tex: ID3D11Texture2D = res.cast()?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let key = (desc.Width, desc.Height, desc.Format);
                if let Some(copy) = &mut self.gpu_copy {
                    if key == (self.bounds.w as u32, self.bounds.h as u32, DXGI_FORMAT_B8G8R8A8_UNORM) {
                        self.context.CopyResource(&copy.texture, &tex);
                        copy.ready = true;
                        return Ok(true);
                    }
                    self.gpu_copy = None;
                }
                if self.got_first
                    && self.quarter == 0
                    && key == (self.bounds.w as u32, self.bounds.h as u32, DXGI_FORMAT_B8G8R8A8_UNORM)
                    && self.readback.as_ref().is_some_and(|r| r.source == key)
                    && let Some(area) = changed_area(&dup, &info, desc.Width, desc.Height)
                    && self.read_change(&tex, area, region, part, canvas)?
                {
                    return Ok(true);
                }
                self.read(&tex, key, region, part, canvas, false).map(|()| true)
            })();
            let _ = dup.ReleaseFrame();
            result
        }
    }
}

/// 목록이 비었거나 길거나 읽기에 실패하면 전체를 읽는다. 이동한 곳도 최종 화면에서 가져온다.
fn changed_area(dup: &IDXGIOutputDuplication, info: &DXGI_OUTDUPL_FRAME_INFO, w: u32, h: u32) -> Option<D3D11_BOX> {
    let bytes = info.TotalMetadataBufferSize;
    if bytes == 0 || bytes > 64 * size_of::<RECT>() as u32 {
        return None;
    }
    let mut dirty = [RECT::default(); 64];
    let mut moved = [DXGI_OUTDUPL_MOVE_RECT::default(); 64];
    let (mut d, mut m) = (0, 0);
    unsafe {
        dup.GetFrameDirtyRects(bytes, dirty.as_mut_ptr(), &mut d).ok()?;
        dup.GetFrameMoveRects(bytes, moved.as_mut_ptr(), &mut m).ok()?;
    }
    if !d.is_multiple_of(size_of::<RECT>() as u32) || !m.is_multiple_of(size_of::<DXGI_OUTDUPL_MOVE_RECT>() as u32) {
        return None;
    }
    let dirty = dirty.get(..d as usize / size_of::<RECT>())?;
    let moved = moved.get(..m as usize / size_of::<DXGI_OUTDUPL_MOVE_RECT>())?;
    if size_of_val(dirty) + size_of_val(moved) != bytes as usize {
        return None;
    }
    dirty_bounds(dirty, moved, w, h)
}

fn dirty_bounds(dirty: &[RECT], moved: &[DXGI_OUTDUPL_MOVE_RECT], w: u32, h: u32) -> Option<D3D11_BOX> {
    let mut out = D3D11_BOX { left: w, top: h, front: 0, right: 0, bottom: 0, back: 1 };
    for r in dirty.iter().chain(moved.iter().map(|m| &m.DestinationRect)) {
        if r.left < 0
            || r.top < 0
            || r.right <= r.left
            || r.bottom <= r.top
            || r.right as u32 > w
            || r.bottom as u32 > h
        {
            return None;
        }
        out.left = out.left.min(r.left as u32);
        out.top = out.top.min(r.top as u32);
        out.right = out.right.max(r.right as u32);
        out.bottom = out.bottom.max(r.bottom as u32);
    }
    (out.left < out.right && out.top < out.bottom).then_some(out)
}

/// Duplication으로 받은 화면 이미지 (회전 전 방향)
struct Texture<'a> {
    px: &'a [u8],
    pitch: usize,
    w: usize,
    h: usize,
    /// 픽셀당 바이트 (HDR이면 8)
    bpp: usize,
    hdr: bool,
}

impl Texture<'_> {
    fn checked_rotation(
        &self,
        quarter: u8,
        (mw, mh): (usize, usize),
        (fx, fy): (usize, usize),
        (w, h): (usize, usize),
    ) -> Result<u8> {
        // 90°·270°라고 하는데 이미지가 이미 화면 방향으로 왔으면 돌리지 않는다
        let quarter = if quarter % 2 == 1 && (self.w, self.h) == (mw, mh) && mw != mh { 0 } else { quarter % 4 };
        let (need_w, need_h) = if quarter % 2 == 1 { (mh, mw) } else { (mw, mh) };
        if self.w < need_w
            || self.h < need_h
            || self.bpp != if self.hdr { 8 } else { 4 }
            || self.w.checked_mul(self.bpp).is_none_or(|n| n > self.pitch)
            || self.pitch.checked_mul(self.h).is_none_or(|n| n > self.px.len())
            || fx.checked_add(w).is_none_or(|n| n > mw)
            || fy.checked_add(h).is_none_or(|n| n > mh)
        {
            return Err(anyhow!("화면 이미지 크기({}×{})가 모니터({mw}×{mh})와 맞지 않습니다", self.w, self.h));
        }
        Ok(quarter)
    }
}

/// 모니터 안 from 위치의 size 부분을 캔버스(canvas_w 폭)의 to 위치로 옮긴다.
/// 돌린 모니터(quarter)는 이미지가 회전 전 방향이라 좌표를 돌려서 읽는다.
/// 이미지 크기가 모니터와 맞지 않으면 범위 밖을 읽지 않고 오류를 돌려준다.
#[allow(clippy::too_many_arguments)]
fn copy_part(
    tex: &Texture,
    quarter: u8,
    (mw, mh): (usize, usize),
    (fx, fy): (usize, usize),
    (w, h): (usize, usize),
    canvas: &mut [u8],
    canvas_w: usize,
    (tx, ty): (usize, usize),
) -> Result<()> {
    let quarter = tex.checked_rotation(quarter, (mw, mh), (fx, fy), (w, h))?;
    if w == 0 || h == 0 {
        return Ok(());
    }
    let last = ty.checked_add(h - 1).and_then(|y| y.checked_mul(canvas_w)).and_then(|n| n.checked_add(tx));
    if canvas_w > usize::MAX / 4
        || tx.checked_add(w).is_none_or(|n| n > canvas_w)
        || last.and_then(|n| n.checked_add(w)).is_none_or(|n| n > canvas.len() / 4)
    {
        return Err(anyhow!("녹화 영역이 캔버스보다 큽니다"));
    }
    let dst = &mut canvas[(ty * canvas_w + tx) * 4..];
    if quarter != 0 {
        // 회전 전 이미지에서 잘라낼 직사각형의 왼쪽 위를 먼저 구한다.
        let (sx, sy) = match quarter {
            1 => (fy, mw - fx - w),
            2 => (mw - fx - w, mh - fy - h),
            _ => (mh - fy - h, fx),
        };
        let src = &tex.px[sy * tex.pitch + sx * tex.bpp..];
        let lut = tex.hdr.then(hdr_srgb_lut);
        if !crate::simd::rotated_screen(src, tex.pitch, dst, canvas_w * 4, (w, h), quarter, lut) {
            return Err(anyhow!("회전한 화면의 줄 간격이나 크기가 맞지 않습니다"));
        }
        return Ok(());
    }
    for row in 0..h {
        let d = &mut dst[row * canvas_w * 4..][..w * 4];
        let src = &tex.px[(fy + row) * tex.pitch + fx * tex.bpp..][..w * tex.bpp];
        if tex.hdr {
            hdr_row_to_rgba(src, d);
        } else {
            bgra_row_to_rgba(src, d);
        }
    }
    Ok(())
}

fn clear_canvas_black(buf: &mut [u8]) {
    crate::simd::fill(buf, [0, 0, 0, 255]);
}

/// 모든 FP16 비트 값(65536개) → sRGB 8비트 변환표
fn hdr_srgb_lut() -> &'static [u8; 65536] {
    static LUT: std::sync::OnceLock<Box<[u8; 65536]>> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        let mut tbl = vec![0u8; 65536].into_boxed_slice();
        for bits in 0..=u16::MAX {
            let v = half::f16::from_bits(bits).to_f32().clamp(0.0, 1.0);
            let g = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            tbl[bits as usize] = (g * 255.0 + 0.5) as u8;
        }
        tbl.try_into().expect("65536-byte LUT")
    })
}

/// scRGB(선형, 1.0 = 80nit 흰색) FP16 → sRGB 8비트 RGBA
fn hdr_row_to_rgba(src: &[u8], dst: &mut [u8]) {
    crate::simd::hdr(src, dst, hdr_srgb_lut());
}

/// 원을 반투명하게 덮는다. ring이면 테두리만.
fn blend_circle(
    buf: &mut [u8],
    region: Rect,
    bytes: usize,
    (cx, cy): (i32, i32),
    r: i32,
    bgr: u32,
    alpha: f32,
    ring: bool,
) {
    let (w, h) = (region.w, region.h);
    // 강조 원은 색이나 위치가 바뀌어도 모양과 세기가 같다. 클릭 테두리는 직접 그릴 때 더 빠르다.
    if !ring && r == 22 && alpha == 0.35 {
        let left = (cx - r).max(0);
        let right = (cx + r + 1).min(w);
        if left >= right {
            return;
        }
        static DISK: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
        let mask = DISK.get_or_init(|| {
            let mut weights = Vec::with_capacity((2 * r as usize + 1).pow(2));
            for y in -r..=r {
                for x in -r..=r {
                    let d = ((x * x + y * y) as f32).sqrt();
                    weights.push(alpha * (r as f32 + 0.5 - d).clamp(0., 1.));
                }
            }
            weights
        });
        let color = [bgr as u8, (bgr >> 8) as u8, (bgr >> 16) as u8].map(f32::from);
        let width = (right - left) as usize;
        for y in (cy - r).max(0)..(cy + r + 1).min(h) {
            let start = (y as usize * w as usize + left as usize) * bytes;
            let offset = ((y - cy + r) * (2 * r + 1) + left - cx + r) as usize;
            let row = &mut buf[start..][..width * bytes];
            for (p, &a) in row.chunks_exact_mut(bytes).zip(&mask[offset..][..width]) {
                if a > 0. {
                    for c in 0..3 {
                        p[c] = (p[c] as f32 * (1. - a) + color[c] * a) as u8;
                    }
                }
            }
        }
        return;
    }
    let (cr, cg, cb) = ((bgr & 0xff) as f32, ((bgr >> 8) & 0xff) as f32, ((bgr >> 16) & 0xff) as f32);
    for y in (cy - r).max(0)..(cy + r + 1).min(h) {
        for x in (cx - r).max(0)..(cx + r + 1).min(w) {
            let d = (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
            let edge = (r as f32 + 0.5 - d).clamp(0.0, 1.0);
            let inner = if ring { (d - (r as f32 - 3.5)).clamp(0.0, 1.0) } else { 1.0 };
            let a = alpha * edge * inner;
            if a <= 0.0 {
                continue;
            }
            let i = (y as usize * w as usize + x as usize) * bytes;
            buf[i] = (buf[i] as f32 * (1.0 - a) + cr * a) as u8;
            buf[i + 1] = (buf[i + 1] as f32 * (1.0 - a) + cg * a) as u8;
            buf[i + 2] = (buf[i + 2] as f32 * (1.0 - a) + cb * a) as u8;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Pointer {
    x: i32,
    y: i32,
    icon: usize,
    left: bool,
    right: bool,
    opt: CursorOptions,
}

fn pointer(opt: &CursorOptions) -> Option<Pointer> {
    if !opt.draws() {
        return None;
    }
    unsafe {
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        GetCursorInfo(&mut ci).ok()?;
        let icon =
            if opt.draw && ci.flags == CURSOR_SHOWING && !ci.hCursor.is_invalid() { ci.hCursor.0 as usize } else { 0 };
        let swap = opt.click_fx && GetSystemMetrics(SM_SWAPBUTTON) != 0;
        let (left_vk, right_vk) = if swap { (VK_RBUTTON, VK_LBUTTON) } else { (VK_LBUTTON, VK_RBUTTON) };
        let left = opt.click_fx && GetAsyncKeyState(left_vk.0 as i32) < 0;
        let right = opt.click_fx && GetAsyncKeyState(right_vk.0 as i32) < 0;
        (icon != 0 || opt.highlight || left || right).then_some(Pointer {
            x: ci.ptScreenPos.x,
            y: ci.ptScreenPos.y,
            icon,
            left,
            right,
            opt: *opt,
        })
    }
}

const CURSOR_TILE: i32 = 128;

struct CursorTile {
    mem: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    bits: *mut core::ffi::c_void,
}

impl CursorTile {
    fn create() -> Option<Self> {
        unsafe {
            let mem = CreateCompatibleDC(None);
            if mem.is_invalid() {
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: CURSOR_TILE,
                    biHeight: -CURSOR_TILE,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(dib) = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(mem);
                return None;
            };
            let old = SelectObject(mem, dib.into());
            let tile = Self { mem, dib, old, bits };
            (!bits.is_null() && !old.is_invalid()).then_some(tile)
        }
    }
}

impl Drop for CursorTile {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.dib.into());
            let _ = DeleteDC(self.mem);
        }
    }
}

fn draw_cursor(canvas: &mut [u8], region: Rect, cursor: Pointer, format: CaptureFormat) -> [Option<Rect>; 2] {
    unsafe {
        let (px, py) = (cursor.x - region.x, cursor.y - region.y);
        let bounds = Rect { x: 0, y: 0, w: region.w, h: region.h };
        let circle = Rect { x: px - 22, y: py - 22, w: 45, h: 45 }.intersect(&bounds);
        let opt = cursor.opt;
        let bytes = format.bytes();
        if opt.highlight {
            blend_circle(canvas, region, bytes, (px, py), 22, opt.highlight_color, 0.35, false);
        }
        if cursor.left {
            blend_circle(canvas, region, bytes, (px, py), 18, opt.left_color, 0.8, true);
        }
        if cursor.right {
            blend_circle(canvas, region, bytes, (px, py), 18, opt.right_color, 0.8, true);
        }
        if cursor.icon == 0 {
            return [circle, None];
        }
        let icon = HICON(cursor.icon as *mut _);
        let mut ii = ICONINFO::default();
        if GetIconInfo(icon, &mut ii).is_err() {
            return [circle, None];
        }
        let hot = POINT { x: ii.xHotspot as i32, y: ii.yHotspot as i32 };
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask.into());
        }

        // 커서 주변 128x128을 GDI 비트맵으로 옮겨 DrawIconEx로 그린 뒤 다시 가져온다
        // (흑백 반전 커서까지 정확하게 그리기 위해)
        const S: i32 = CURSOR_TILE;
        let ox = px - hot.x;
        let oy = py - hot.y;
        let Some(area) = (Rect { x: ox, y: oy, w: S, h: S }).intersect(&bounds) else {
            return [circle, None];
        };

        // 녹화 스레드가 끝날 때 GDI 자원도 반납한다.
        thread_local! {
            static TILE: std::cell::RefCell<Option<CursorTile>> = const { std::cell::RefCell::new(None) };
        }
        TILE.with(|tile| {
            let Ok(mut slot) = tile.try_borrow_mut() else { return };
            if slot.is_none() {
                *slot = CursorTile::create();
            }
            let Some(tile) = slot.as_ref() else { return };
            let mem = tile.mem;
            let bits = tile.bits;
            let len = (S * S * 4) as usize;
            let copy = |tile: &mut [u8], canvas: &mut [u8], to_tile: bool| {
                for y in 0..area.h {
                    let ty = (area.y - oy + y) as usize;
                    let tx = (area.x - ox) as usize;
                    let t = &mut tile[(ty * S as usize + tx) * 4..][..area.w as usize * 4];
                    let start = ((area.y + y) as usize * region.w as usize + area.x as usize) * bytes;
                    let c = &mut canvas[start..][..area.w as usize * bytes];
                    match (format, to_tile) {
                        (CaptureFormat::Rgba, true) => bgra::rgba_row_to_bgra(c, t),
                        (CaptureFormat::Rgba, false) => bgra_row_to_rgba(t, c),
                        (CaptureFormat::Rgb24, false) => crate::simd::pack_rgb(t, c, true),
                        (CaptureFormat::Rgb24, true) => {
                            // MP4용 그림은 커서가 덮는 작은 부분만 GDI의 4바이트 형식으로 바꾼다.
                            crate::simd::unpack_rgb(c, t, true);
                        }
                    }
                }
            };
            copy(std::slice::from_raw_parts_mut(bits.cast::<u8>(), len), canvas, true);
            let _ = DrawIconEx(mem, 0, 0, icon, 0, 0, 0, None, DI_NORMAL);
            let _ = GdiFlush();
            copy(std::slice::from_raw_parts_mut(bits.cast::<u8>(), len), canvas, false);
        });
        [circle, Some(area)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "윈도우의 실제 모니터 연결만 확인한다. 화면 픽셀을 읽지 않는다"]
    fn moving_to_monitor_boundary_reuses_open_output() -> Result<()> {
        // 앱처럼 첫 모니터 조회부터 실제 픽셀을 쓴다. 화면 배율에 따라 연결 전후의 좌표가 달라질 수 있다.
        unsafe {
            let _ = SetProcessDPIAware();
        }
        let screens = monitors()?;
        let mut regions = None;
        for a in &screens {
            for b in &screens {
                let y = a.y.max(b.y);
                if a.x + a.w == b.x && y < (a.y + a.h).min(b.y + b.h) {
                    regions = Some((Rect { x: b.x, y, w: 2, h: 1 }, *b));
                }
            }
        }
        let Some((start, right)) = regions else {
            eprintln!("좌우로 맞닿은 모니터가 없어 경계 검사를 건너뜁니다");
            return Ok(());
        };
        let mut cap = Capturer::new(start, CaptureFormat::Rgb24)?;
        let handle = cap.outputs[0].dup.as_ref().unwrap().as_raw();
        for x in [start.x - 1, start.x, start.x - 1] {
            cap.set_region(Rect { x, ..start })?;
            assert!(cap.lost_since.is_none());
            assert_eq!(cap.outputs.len(), if x < start.x { 2 } else { 1 });
            let reused = cap.outputs.iter().find(|o| o.bounds == right).unwrap();
            assert_eq!(reused.dup.as_ref().unwrap().as_raw(), handle);
            assert!(reused.stale);
        }
        Ok(())
    }

    #[test]
    fn changed_rectangles_include_move_destinations_and_reject_bad_metadata() {
        let area = RECT { left: 2, top: 4, right: 10, bottom: 8 };
        let moved = DXGI_OUTDUPL_MOVE_RECT {
            DestinationRect: RECT { left: 6, top: 2, right: 15, bottom: 5 },
            ..Default::default()
        };
        let b = dirty_bounds(&[area], &[moved], 16, 8).unwrap();
        assert_eq!((b.left, b.top, b.right, b.bottom), (2, 2, 15, 8));
        assert!(dirty_bounds(&[], &[], 16, 8).is_none());
        assert!(dirty_bounds(&[area], &[moved], 12, 8).is_none());
        assert!(dirty_bounds(&[RECT { left: -1, ..area }], &[], 16, 8).is_none());
    }

    #[test]
    #[ignore = "D3D11을 쓸 수 있는 환경에서 합성 텍스처로 검사"]
    fn d3d_crop_and_move_without_a_new_present() -> Result<()> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let adapter = factory.EnumAdapters1(0)?;
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let mut output = Output {
                bounds: Rect { x: -64, y: 10, w: 64, h: 32 },
                device: device.unwrap(),
                context: context.unwrap(),
                output: adapter.EnumOutputs(0)?.cast()?,
                dup: None,
                readback: None,
                gpu_copy: None,
                got_first: true,
                stale: false,
                quarter: 0,
            };
            let pixels: Vec<_> = (0..32).flat_map(|y| (0..64).flat_map(move |x| screen_px(x, y))).collect();
            let desc = D3D11_TEXTURE2D_DESC {
                Width: 64,
                Height: 32,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                ..Default::default()
            };
            let init =
                D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr().cast(), SysMemPitch: 256, SysMemSlicePitch: 0 };
            let mut texture = None;
            output.device.CreateTexture2D(&desc, Some(&init), Some(&mut texture))?;
            let texture = texture.unwrap();
            let a = Rect { x: -57, y: 13, w: 15, h: 7 };
            let mut canvas = Canvas::new(vec![0; 15 * 7 * 4], CaptureFormat::Rgba);
            output.read(&texture, (64, 32, desc.Format), &a, &a, &mut canvas, false)?;
            assert_eq!(output.readback.as_ref().unwrap().size, (15, 7));
            let first = canvas.publish(a, None);
            assert_eq!(first[..4], expected_rgba(7, 3));
            canvas.begin_comparison(Some(&first), true);
            output.read(&texture, (64, 32, desc.Format), &a, &a, &mut canvas, false)?;
            assert!(Arc::ptr_eq(&canvas.clean, &first));
            let mut rgb = Canvas::new(vec![0; 15 * 7 * 3], CaptureFormat::Rgb24);
            output.read(&texture, (64, 32, desc.Format), &a, &a, &mut rgb, false)?;
            assert_eq!(rgb.format.snapshot(rgb.clean.clone()), first);
            let b = Rect { x: -15, y: 35, ..a };
            assert!(output.recopy(&b, &b, &mut rgb));
            assert!(output.recopy(&b, &b, &mut canvas));
            assert_eq!(rgb.format.snapshot(rgb.clean.clone()), canvas.clean);
            assert_eq!(canvas.clean[..4], expected_rgba(49, 25));
            assert_eq!(canvas.clean[104 * 4..], expected_rgba(63, 31));
            // 틀 안팎을 바꾼 뒤 저장해 둔 원본에서도 바뀐 픽셀이 읽혀야 한다.
            let patch = D3D11_BOX { left: 48, right: 51, top: 24, bottom: 26, front: 0, back: 1 };
            let blue = [255u8, 0, 0, 255].repeat(6);
            output.context.UpdateSubresource(&texture, 0, Some(&patch), blue.as_ptr().cast(), 12, 0);
            assert!(output.read_change(&texture, patch, &b, &b, &mut canvas)?);
            assert_eq!(&canvas.clean[..8], &[0, 0, 255, 255, 0, 0, 255, 255]);
            assert_eq!(canvas.clean[8..12], expected_rgba(51, 25));
            let outside = D3D11_BOX { left: 7, right: 10, top: 3, bottom: 5, ..patch };
            output.context.UpdateSubresource(&texture, 0, Some(&outside), blue.as_ptr().cast(), 12, 0);
            let current = canvas.clean.clone();
            assert!(output.read_change(&texture, outside, &b, &b, &mut canvas)?);
            assert!(Arc::ptr_eq(&canvas.clean, &current));
            assert!(output.recopy(&a, &a, &mut canvas));
            assert_eq!(&canvas.clean[..4], &[0, 0, 255, 255]);
            // 화면 끝 너머로 이동하면 겹치는 부분도 줄어든다.
            let c = Rect { x: -3, y: 11, ..a };
            canvas.clear();
            assert!(output.recopy(&c, &output.bounds.intersect(&c).unwrap(), &mut canvas));
            assert_eq!(canvas.clean[..4], expected_rgba(61, 1));
            assert_eq!(canvas.clean[12..16], [0, 0, 0, 255]);
            assert_eq!(first[..4], expected_rgba(7, 3));
        }
        Ok(())
    }

    #[test]
    #[ignore = "정지 화면의 버퍼 전달과 비교 비용만 따로 측정"]
    fn bench_static_frame_sharing() {
        use std::hint::black_box;
        use std::time::Instant;
        let r = Rect { x: 0, y: 0, w: 1920, h: 1080 };
        let mut canvas = Canvas::new(vec![23; 1920 * 1080 * 4], CaptureFormat::Rgba);
        let last = canvas.publish(r, None);
        let mut old = vec![];
        let mut new = vec![];
        for i in 0..8 {
            let start = Instant::now();
            for _ in 0..100 {
                let px = Arc::new(black_box(&*canvas.clean).clone());
                assert!(crate::simd::equal(black_box(&last), black_box(&px)));
            }
            let before = start.elapsed().as_micros();
            let start = Instant::now();
            for _ in 0..100 {
                let px = black_box(&mut canvas).publish(r, None);
                assert!(Arc::ptr_eq(black_box(&last), black_box(&px)));
            }
            let after = start.elapsed().as_micros();
            if i > 0 {
                old.push(before);
                new.push(after);
            }
        }
        old.sort();
        new.sort();
        println!("정지 화면 1920×1080 100회, 복사 및 비교 {old:?} µs, 공유 {new:?} µs");
    }

    #[test]
    #[ignore = "합성 화면에서 새 이미지의 변환·비교 시간만 잰다"]
    fn bench_capture_comparison() -> Result<()> {
        use std::hint::black_box;
        use std::time::Instant;
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let r = Rect { x: 0, y: 0, w: w as i32, h: h as i32 };
            let mut bgra = [20, 30, 40, 0].repeat(w * h);
            let previous = Arc::new([40, 30, 20, 255].repeat(w * h));
            let mut canvas = Canvas::new(Vec::new(), CaptureFormat::Rgba);
            canvas.spare = vec![0; previous.len()];
            for row in [h, h * 9 / 10, 0] {
                if row < h {
                    bgra[row * w * 4] ^= 1;
                }
                let tex = Texture { px: &bgra, pitch: w * 4, w, h, bpp: 4, hdr: false };
                let mut times = [Vec::new(), Vec::new()];
                for i in 0..=40 {
                    for mode in [i % 2, 1 - i % 2] {
                        canvas.clean = previous.clone();
                        let start = Instant::now();
                        canvas.begin_comparison(Some(&previous), mode == 1);
                        canvas.copy_texture(black_box(&tex), 0, r, r, r)?;
                        let same = Arc::ptr_eq(&canvas.clean, &previous)
                            || (canvas.comparison != Comparison::Different
                                && crate::simd::equal(&canvas.clean, &previous));
                        let elapsed = start.elapsed().as_micros();
                        assert_eq!(black_box(same), row == h);
                        if !Arc::ptr_eq(&canvas.clean, &previous) {
                            let frame = std::mem::replace(&mut canvas.clean, previous.clone());
                            canvas.spare = Arc::try_unwrap(frame).unwrap();
                        }
                        if i != 0 {
                            times[mode].push(elapsed);
                        }
                    }
                }
                let [old, new] = times.map(|mut t| {
                    t.sort_unstable();
                    (t[19] + t[20]) as f64 / 2000.
                });
                println!("{w}×{h} 첫 차이 {row}줄(높이와 같으면 정지), 기존 {old:.3}ms, 통합 {new:.3}ms");
            }
        }
        Ok(())
    }

    #[test]
    fn smaller_display_clears_the_old_area_and_keeps_the_last_published_frame() -> Result<()> {
        let region = Rect { x: -2, y: 0, w: 4, h: 1 };
        let part = Rect { w: 2, ..region };
        let tex = Texture { px: &[1, 2, 3, 0, 4, 5, 6, 0], pitch: 8, w: 2, h: 1, bpp: 4, hdr: false };
        for format in [CaptureFormat::Rgba, CaptureFormat::Rgb24] {
            let old = vec![123; 4 * format.bytes()];
            let mut canvas = Canvas::new(old.clone(), format);
            let frame = canvas.publish(region, None);
            canvas.clear();
            canvas.copy_texture(&tex, 0, part, region, part)?;
            let rgba = format.snapshot(canvas.publish(region, None));
            assert_eq!(rgba[..8], [3, 2, 1, 255, 6, 5, 4, 255]);
            assert_eq!(rgba[8..], [0, 0, 0, 255].repeat(2));
            assert_eq!(*frame, old);
        }
        assert!(Canvas::black(usize::MAX, CaptureFormat::Rgba).is_err());
        assert!(Canvas::black(usize::MAX / 4, CaptureFormat::Rgb24).is_err());
        Ok(())
    }

    #[test]
    fn crop_stays_inside_texture_even_on_negative_monitor() {
        let m = Rect { x: -3840, y: -60, w: 3840, h: 2160 };
        let region = Rect { x: -640, y: 300, w: 1280, h: 720 };
        let part = m.intersect(&region).unwrap();
        let crop = crop_box(m, part, 0, (3840, 2160)).unwrap();
        assert_eq!((crop.left, crop.top, crop.right, crop.bottom, crop.back), (3200, 360, 3840, 1080, 1));
        assert!(crop_box(m, region, 0, (3840, 2160)).is_none());
        assert!(crop_box(m, m, 0, (3840, 2160)).is_none());
        assert!(crop_box(m, part, 0, (2160, 3840)).is_none());
        for q in 1..4 {
            assert!(crop_box(m, part, q, (3840, 2160)).is_none());
        }
    }

    #[test]
    fn unchanged_frame_is_shared_and_partial_update_preserves_other_screen() {
        let r = Rect { x: 0, y: 0, w: 2, h: 1 };
        let mut canvas = Canvas::new(vec![5; 8], CaptureFormat::Rgba);
        let first = canvas.publish(r, None);
        assert!(Arc::ptr_eq(&first, &canvas.publish(r, None)));
        canvas.edit(false)[..4].fill(7);
        let second = canvas.publish(r, None);
        assert_eq!(&**first, &[5; 8]);
        assert_eq!(&**second, &[7, 7, 7, 7, 5, 5, 5, 5]);
        canvas.spare = Arc::try_unwrap(first).unwrap();
        let address = canvas.spare.as_ptr();
        canvas.edit(true).fill(9);
        assert_eq!(canvas.publish(r, None).as_ptr(), address);
        assert_eq!(second[0], 7);
    }

    #[test]
    fn moving_cursor_restores_the_background_and_keeps_published_pixels() {
        let r = Rect { x: -200, y: 5, w: 255, h: 145 };
        let cursor = Pointer {
            x: r.x,
            y: r.y,
            icon: unsafe { LoadCursorW(None, IDC_ARROW).unwrap().0 as usize },
            left: false,
            right: false,
            opt: CursorOptions {
                draw: true,
                highlight: true,
                highlight_color: 0xff00,
                click_fx: true,
                left_color: 0xff,
                right_color: 0xff0000,
            },
        };
        for format in [CaptureFormat::Rgba, CaptureFormat::Rgb24] {
            let bg: Vec<_> = (0..255 * 145 * format.bytes()).map(|i| (i % 251) as u8).collect();
            let mut canvas = Canvas::new(bg.clone(), format);
            let mut last = None;
            let mut saved = None;
            for n in 0..18 {
                let pos = Pointer {
                    x: r.x + n * 71 % 300 - 10,
                    y: r.y + n * 47 % 190 - 20,
                    left: n % 3 == 0,
                    right: n % 3 == 1,
                    ..cursor
                };
                let mut expected = bg.clone();
                draw_cursor(&mut expected, r, pos, format);
                let now = canvas.publish(r, Some(pos));
                assert!(expected == *now);
                if n == 3 {
                    saved = Some((now.clone(), expected));
                }
                last = Some(now);
            }
            let (kept, expected) = saved.unwrap();
            assert!(*kept == expected);
            assert!(*canvas.publish(r, None) == bg);
            drop(last);
        }
    }

    #[test]
    fn cursor_overlay_is_reused_without_leaving_a_trail() {
        let r = Rect { x: 0, y: 0, w: 80, h: 4 };
        let mut canvas = Canvas::new(vec![0; 80 * 4 * 4], CaptureFormat::Rgba);
        let mut cursor = Pointer {
            x: 1,
            y: 1,
            icon: 0,
            left: false,
            right: false,
            opt: CursorOptions {
                draw: false,
                highlight: true,
                highlight_color: 255,
                click_fx: true,
                left_color: 255,
                right_color: 0,
            },
        };
        let first = canvas.publish(r, Some(cursor));
        assert!(first[0] > 0);
        assert!(Arc::ptr_eq(&first, &canvas.publish(r, Some(cursor))));
        cursor.x = 70;
        let moved = canvas.publish(r, Some(cursor));
        assert_eq!(moved[0], 0);
        cursor.left = true;
        let clicked = canvas.publish(r, Some(cursor));
        assert!(!Arc::ptr_eq(&moved, &clicked));
        canvas.edit(true).fill(10);
        assert_eq!(canvas.publish(r, Some(cursor))[0], 10);
        assert!(canvas.publish(r, None).iter().all(|&c| c == 10));
    }

    /// 화면(mw×mh)의 픽셀 (x, y)를 알아볼 수 있는 값으로 채운 BGRA
    fn screen_px(x: usize, y: usize) -> [u8; 4] {
        [x as u8, y as u8, 7, 255]
    }

    fn expected_rgba(x: usize, y: usize) -> [u8; 4] {
        let [b, g, r, _] = screen_px(x, y);
        [r, g, b, 255]
    }

    #[test]
    fn copies_odd_width_from_padded_rows_into_part_of_canvas() {
        // 화면은 12픽셀 폭이지만 각 줄은 64바이트 간격으로 시작한다.
        let mut px = [0u8; 64 * 3];
        for y in 0..3 {
            for x in 0..12 {
                px[y * 64 + x * 4..][..4].copy_from_slice(&screen_px(x, y));
            }
        }
        let tex = Texture { px: &px, pitch: 64, w: 12, h: 3, bpp: 4, hdr: false };
        let mut canvas = [0x5a; 13 * 4 * 4];
        copy_part(&tex, 0, (12, 3), (1, 1), (9, 2), &mut canvas, 13, (2, 1)).unwrap();
        let mut expected = [0x5a; 13 * 4 * 4];
        for y in 1..3 {
            for x in 2..11 {
                expected[(y * 13 + x) * 4..][..4].copy_from_slice(&expected_rgba(x - 1, y));
            }
        }
        assert_eq!(canvas, expected);
    }

    /// 모니터를 quarter만큼 돌렸을 때 Duplication이 주는 이미지(회전 전 방향)를 만든다.
    /// Microsoft의 Desktop Duplication 예제가 이미지 → 화면으로 옮길 때 쓰는 식을 그대로 따른다.
    fn rotated_texture(mw: usize, mh: usize, quarter: u8) -> (usize, usize, Vec<u8>) {
        let (tw, th) = if quarter % 2 == 1 { (mh, mw) } else { (mw, mh) };
        let mut px = vec![0u8; tw * th * 4];
        for ty in 0..th {
            for tx in 0..tw {
                let (x, y) = match quarter {
                    1 => (mw - 1 - ty, tx),
                    2 => (mw - 1 - tx, mh - 1 - ty),
                    3 => (ty, mh - 1 - tx),
                    _ => (tx, ty),
                };
                px[(ty * tw + tx) * 4..][..4].copy_from_slice(&screen_px(x, y));
            }
        }
        (tw, th, px)
    }

    #[test]
    fn rotated_monitors_are_read_upright() {
        // 세로 모니터(가로 3, 세로 5)의 (1, 1)부터 2×3 부분
        let (mw, mh) = (3, 5);
        for quarter in 0..4 {
            let (tw, th, px) = rotated_texture(mw, mh, quarter);
            let tex = Texture { px: &px, pitch: tw * 4, w: tw, h: th, bpp: 4, hdr: false };
            let mut canvas = vec![0u8; 2 * 3 * 4];
            copy_part(&tex, quarter, (mw, mh), (1, 1), (2, 3), &mut canvas, 2, (0, 0)).unwrap();
            for y in 0..3 {
                for x in 0..2 {
                    assert_eq!(&canvas[(y * 2 + x) * 4..][..4], &expected_rgba(1 + x, 1 + y), "회전 {quarter}");
                }
            }
        }
    }

    #[test]
    fn compare_during_capture_reuses_only_an_unchanged_full_frame() -> Result<()> {
        let bounds = Rect { x: -55, y: 10, w: 49, h: 25 };
        let region = Rect { x: -52, y: 11, w: 41, h: 19 };
        let mut canvas = Canvas::new(vec![0; region.checked_pixels()? * 4], CaptureFormat::Rgba);
        let mut reference = Canvas::new(vec![0; region.checked_pixels()? * 4], CaptureFormat::Rgba);
        let pitch = 211;
        let mut raw = vec![31; pitch * 25];
        let mut update = |first: bool, changed: bool, src: &[u8], single: bool| -> Result<()> {
            let tex = Texture { px: src, pitch, w: 49, h: 25, bpp: 4, hdr: false };
            let previous = canvas.publish(region, None);
            canvas.begin_comparison((!first).then_some(&previous), single);
            canvas.copy_texture(&tex, 0, bounds, region, region)?;
            reference.copy_texture(&tex, 0, bounds, region, region)?;
            assert_eq!(canvas.clean, reference.clean);
            assert_eq!(canvas.comparison == Comparison::Different, single && changed && !first);
            assert_eq!(Arc::ptr_eq(&canvas.clean, &previous), single && !first && !changed);
            Ok(())
        };
        update(true, true, &raw, true)?;
        raw[0] ^= 1;
        raw[pitch + 3 * 4 + 3] ^= 1;
        update(false, false, &raw, true)?;
        update(false, false, &raw, false)?;
        for i in [19 * pitch + 43 * 4 + 2, pitch + 3 * 4, 10 * pitch + 21 * 4 + 1] {
            raw[i] ^= 1;
            update(false, true, &raw, true)?;
            update(false, false, &raw, true)?;
        }
        // 1픽셀만 갱신하거나 직전 화면을 공유하지 않으면 완성 후의 비교에 맡긴다.
        let last = canvas.clean.clone();
        canvas.begin_comparison(Some(&reference.clean), true);
        assert!(canvas.comparison == Comparison::Skip);
        canvas.begin_comparison(Some(&last), true);
        let part = Rect { w: 1, h: 1, ..region };
        let tex = Texture { px: &raw, pitch, w: 49, h: 25, bpp: 4, hdr: false };
        canvas.copy_texture(&tex, 0, bounds, region, part)?;
        assert!(canvas.comparison == Comparison::Skip);
        assert_eq!(canvas.clean, last);
        assert!(!Arc::ptr_eq(&canvas.clean, &last));
        Ok(())
    }

    #[test]
    fn highlight_matches_circle_at_clipped_edges() {
        let region = Rect { x: 0, y: 0, w: 51, h: 49 };
        for bytes in [3, 4] {
            for (cx, cy) in [(-22, -2), (0, 0), (25, 25), (48, 51), (73, 11)] {
                let mut got: Vec<_> = (0..51 * 49 * bytes).map(|i| (i * 113) as u8).collect();
                let mut expected = got.clone();
                blend_circle(&mut got, region, bytes, (cx, cy), 22, 0x1d9fee, 0.35, false);
                for (i, p) in expected.chunks_exact_mut(bytes).enumerate() {
                    let dx = i as i32 % 51 - cx;
                    let dy = i as i32 / 51 - cy;
                    let a = (22.5 - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0., 1.) * 0.35;
                    for (v, color) in p.iter_mut().zip([238., 159., 29.]) {
                        *v = (*v as f32 * (1. - a) + color * a) as u8;
                    }
                }
                assert!(got == expected, "강조 원 ({cx}, {cy}), {bytes}바이트");
            }
        }
    }

    #[test]
    fn rgb24_cursor_and_click_effects_match_rgba() {
        assert_eq!(CaptureFormat::for_mp4(false), CaptureFormat::Rgba);
        assert_eq!(CaptureFormat::for_mp4(true), CaptureFormat::Rgb24);
        let region = Rect { x: -21, y: 10, w: 145, h: 87 };
        let icon = unsafe { LoadCursorW(None, IDC_ARROW) }.map_or(0, |handle| handle.0 as usize);
        let mut rgb = Canvas::new([20, 72, 37].repeat(145 * 87), CaptureFormat::Rgb24);
        let mut rgba = Canvas::new([20, 72, 37, 255].repeat(145 * 87), CaptureFormat::Rgba);
        for (x, y) in [(-24, 9), (28, 49), (121, 93), (200, 100)] {
            for (left, right) in [(false, false), (true, false), (false, true)] {
                let cursor = Pointer {
                    x,
                    y,
                    icon,
                    left,
                    right,
                    opt: CursorOptions {
                        draw: true,
                        highlight: true,
                        highlight_color: 0x3366cc,
                        click_fx: true,
                        left_color: 0x5544ff,
                        right_color: 0xaa9944,
                    },
                };
                let frame = rgb.publish(region, Some(cursor));
                assert!(Arc::ptr_eq(&frame, &rgb.publish(region, Some(cursor))));
                assert_eq!(CaptureFormat::Rgb24.snapshot(frame), rgba.publish(region, Some(cursor)));
            }
        }
        assert_eq!(CaptureFormat::Rgb24.snapshot(rgb.publish(region, None)), rgba.publish(region, None));
    }

    #[test]
    fn rotated_crop_respects_padding_and_canvas_offsets_in_hdr_and_bgra() {
        let (mw, mh) = (41, 93);
        let (w, h) = (27, 73);
        let (fx, fy) = (9, 4);
        let (tx, ty, stride) = (3, 2, 35);
        for quarter in 0..4 {
            let (tw, th, bgra) = rotated_texture(mw, mh, quarter);
            for hdr in [false, true] {
                let bpp = if hdr { 8 } else { 4 };
                let pitch = tw * bpp + 24;
                let mut px = vec![0x99; pitch * th];
                let fp = |v: u8| half::f16::from_f32(v as f32 / 100.0);
                for (i, p) in bgra.chunks_exact(4).enumerate() {
                    let d = &mut px[i / tw * pitch + i % tw * bpp..][..bpp];
                    if hdr {
                        for (pair, &v) in d.chunks_exact_mut(2).zip([&p[2], &p[1], &p[0], &p[3]]) {
                            pair.copy_from_slice(&fp(v).to_le_bytes());
                        }
                    } else {
                        d.copy_from_slice(p);
                    }
                }
                let tex = Texture { px: &px, pitch, w: tw, h: th, bpp, hdr };
                let mut canvas = vec![0x5a; ((ty + h - 1) * stride + tx + w) * 4];
                let mut expected = canvas.clone();
                assert!(
                    copy_part(&tex, quarter, (mw, mh), (fx, fy), (w, h), &mut canvas[1..], stride, (tx, ty)).is_err()
                );
                copy_part(&tex, quarter, (mw, mh), (fx, fy), (w, h), &mut canvas, stride, (tx, ty)).unwrap();
                for y in 0..h {
                    for x in 0..w {
                        let mut rgba = expected_rgba(fx + x, fy + y);
                        if hdr {
                            for v in &mut rgba[..3] {
                                *v = hdr_srgb_lut()[fp(*v).to_bits() as usize];
                            }
                        }
                        expected[((ty + y) * stride + tx + x) * 4..][..4].copy_from_slice(&rgba);
                    }
                }
                assert_eq!(canvas, expected, "회전 {quarter}, HDR {hdr}");

                // 두 번째 모니터 쪽은 남겨 두고 첫 모니터만 갱신한다. 64줄 경계 양쪽을 확인한다.
                let bounds = Rect { x: -60, y: -2, w: mw as i32, h: mh as i32 };
                let part = Rect { x: bounds.x + fx as i32, y: bounds.y + fy as i32, w: w as i32, h: h as i32 };
                let region =
                    Rect { x: part.x - tx as i32, y: part.y - ty as i32, w: stride as i32, h: (ty + h) as i32 };
                let mut rgb = Canvas::new(vec![0x5a; (ty + h) * stride * 3], CaptureFormat::Rgb24);
                let first = rgb.clean.clone();
                rgb.copy_texture(&tex, quarter, bounds, region, part).unwrap();
                assert!(first.iter().all(|&v| v == 0x5a));
                let rgba = rgb.format.snapshot(rgb.clean.clone());
                expected.resize(rgba.len(), 0x5a);
                for p in expected.chunks_exact_mut(4) {
                    p[3] = 255;
                }
                assert_eq!(rgba.as_slice(), expected, "MP4 회전 {quarter}, HDR {hdr}");
                assert!(rgb.converted.len() <= w * 64 * 4);
                rgb.clear();
                assert!(rgb.clean.iter().all(|&v| v == 0));
            }
        }
    }

    #[test]
    fn size_mismatch_is_an_error_not_a_crash() {
        let large = Rect { x: 0, y: 0, w: 32_768, h: 32_768 };
        assert!(large.checked_pixels().is_err());
        // 예전에는 세로 모니터에서 가로 방향 이미지를 세로 크기로 읽어 범위를 벗어나 프로그램이 꺼졌다
        let (tw, th, px) = rotated_texture(3, 5, 1);
        let tex = Texture { px: &px, pitch: tw * 4, w: tw, h: th, bpp: 4, hdr: false };
        let mut canvas = vec![0u8; 4 * 4 * 4];
        assert!(copy_part(&tex, 0, (4, 4), (0, 0), (4, 4), &mut canvas, 4, (0, 0)).is_err());
        // 회전 정보가 있어도 이미지가 이미 화면 방향이면 그대로 읽는다
        let (tw, th, px) = rotated_texture(3, 5, 0);
        let tex = Texture { px: &px, pitch: tw * 4, w: tw, h: th, bpp: 4, hdr: false };
        let mut canvas = vec![0u8; 3 * 5 * 4];
        copy_part(&tex, 1, (3, 5), (0, 0), (3, 5), &mut canvas, 3, (0, 0)).unwrap();
        assert_eq!(&canvas[(4 * 3 + 2) * 4..][..4], &expected_rgba(2, 4));
    }

    #[test]
    fn hdr_lut_matches_exact_srgb_conversion() {
        let samples = [0.0f32, 0.001, 0.0031308, 0.2, 0.5, 1.0, 2.5, -0.1];
        let mut src = Vec::with_capacity(samples.len() * 8);
        let mut expected = Vec::with_capacity(samples.len() * 4);
        for v in samples {
            let f = half::f16::from_f32(v);
            src.extend_from_slice(&f.to_le_bytes());
            src.extend_from_slice(&half::f16::from_f32(0.5).to_le_bytes());
            src.extend_from_slice(&half::f16::from_f32(1.0).to_le_bytes());
            src.extend_from_slice(&[0, 0]);
            let x = f.to_f32().clamp(0.0, 1.0);
            let g = if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
            expected.extend_from_slice(&[(g * 255.0 + 0.5) as u8, 188, 255, 255]);
        }
        let mut dst = vec![0u8; samples.len() * 4];
        hdr_row_to_rgba(&src, &mut dst);
        assert_eq!(dst, expected);
    }
}
