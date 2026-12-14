//! DXGI Desktop Duplication 화면 캡처.
//!
//! 캡처 방식:
//! - 모니터마다 Duplication을 따로 연다
//! - AcquireNextFrame(timeout 0): 기다리지 않고 새 화면만 받는다
//! - GPU 텍스처를 STAGING 텍스처로 복사해서 읽는다 (STAGING은 한 번 만들고 재사용)
//! - 녹화 영역과 겹치는 부분만 잘라 붙인다
//! - HDR(R16G16B16A16_FLOAT)이면 일반 색으로 바꾼다

mod bgra;

use anyhow::{Context, Result, anyhow};
use bgra::bgra_row_to_rgba;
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
    staging: Option<ID3D11Texture2D>,
    staging_desc: Option<(u32, u32, DXGI_FORMAT)>,
    got_first: bool,
    /// 녹화 영역이 옮겨져서, 받아 둔 화면에서 새 자리를 다시 떠 와야 한다
    stale: bool,
    /// 모니터가 돌아간 정도 (90° 단위, 0~3). 돌린 모니터의 화면 이미지는 회전 전 방향으로 온다.
    quarter: u8,
}

pub struct CursorOptions {
    pub draw: bool,
    pub highlight: bool,
    pub highlight_color: u32,
    pub click_fx: bool,
    pub left_color: u32,
    pub right_color: u32,
}

pub struct Capturer {
    region: Rect,
    outputs: Vec<Output>,
    /// 녹화 영역 크기의 RGBA 캔버스. 바뀐 모니터 부분만 덮어쓴다.
    canvas: Vec<u8>,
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
    pub fn new(region: Rect) -> Result<Self> {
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
                        staging: None,
                        staging_desc: None,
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
        let mut canvas = vec![0u8; (region.w * region.h * 4) as usize];
        clear_canvas_black(&mut canvas);
        Ok(Capturer { region, outputs, canvas, lost_since: None })
    }

    pub fn region(&self) -> Rect {
        self.region
    }

    /// 영역만 옮길 때(크기 그대로) 쓰는 빠른 경로. 모니터 구성이 바뀌면 새로 만든다.
    pub fn set_region(&mut self, region: Rect) -> Result<()> {
        if region.w != self.region.w || region.h != self.region.h {
            *self = Capturer::new(region)?;
            return Ok(());
        }
        let covered = self.outputs.iter().filter(|o| o.bounds.intersect(&region).is_some()).count();
        let needed = monitors()?.iter().filter(|m| m.intersect(&region).is_some()).count();
        if covered != needed {
            if let Ok(fresh) = Capturer::new(region) {
                *self = fresh;
                return Ok(());
            }
            // 모니터 구성 변경 직후 등 일시적으로 못 열면 grab()의 10초 재연결에 맡긴다.
            self.region = region;
            self.canvas.resize((region.w * region.h * 4) as usize, 0);
            clear_canvas_black(&mut self.canvas);
            self.outputs.clear();
            self.lost_since = Some(std::time::Instant::now());
        } else {
            self.region = region;
            // 새 자리의 그림은 이미 받아 둔 화면에서 다시 떠 온다. 예전에는 새 화면이 올 때까지 기다리게 해서,
            // 화면이 멈춰 있으면 틀을 옮길 때마다 1초씩 끊겼다. 모니터가 없는 자리에 옛 그림이 남지 않게 캔버스도 비운다.
            clear_canvas_black(&mut self.canvas);
            for o in &mut self.outputs {
                o.stale = true;
            }
        }
        Ok(())
    }

    /// 현재 화면을 캔버스에 갱신하고 RGBA로 돌려준다.
    pub fn grab(&mut self, cursor: &CursorOptions) -> Result<Vec<u8>> {
        // 화면 연결을 잃은 채 1초가 지나면 모니터 목록부터 새로 만든다 (해상도·회전이 바뀌면 옛 연결로는 다시 열리지 않는다)
        if let Some(t) = self.lost_since
            && t.elapsed() >= std::time::Duration::from_secs(1)
        {
            match Capturer::new(self.region) {
                Ok(mut fresh) => {
                    // 새 화면이 오기 전까지는 마지막 그림을 그대로 보여 준다
                    std::mem::swap(&mut fresh.canvas, &mut self.canvas);
                    *self = fresh;
                }
                Err(e) if t.elapsed() >= RECONNECT_LIMIT => return Err(e.context("화면을 다시 잡지 못했습니다")),
                Err(_) => {}
            }
        }
        let region = self.region;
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
                let timeout = if first { 100 } else { 0 };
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
        let mut rgba = self.canvas.clone();
        if cursor.draw || cursor.highlight || cursor.click_fx {
            draw_cursor(&mut rgba, region, cursor);
        }
        Ok(rgba)
    }
}

impl Output {
    fn open(&mut self) -> Result<()> {
        unsafe {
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
            self.dup = Some(dup);
            // 해상도가 바뀌었으면 모니터 자리·크기도 달라졌다
            if let Ok(d) = self.output.GetDesc() {
                self.bounds = rect_of(&d.DesktopCoordinates);
            }
        }
        self.got_first = false;
        Ok(())
    }

    /// 마지막으로 받아 둔 화면(staging)에서 part 부분을 캔버스로 다시 옮긴다. 받아 둔 화면이 없거나 실패하면 false.
    fn recopy(&mut self, region: &Rect, part: &Rect, canvas: &mut [u8]) -> bool {
        let (Some(staging), Some((w, h, format))) = (self.staging.as_ref(), self.staging_desc) else {
            return false;
        };
        if !self.got_first {
            return false;
        }
        unsafe { self.copy_staging(staging, (w, h, format), region, part, canvas).is_ok() }
    }

    /// staging 텍스처의 part 부분을 캔버스로 옮긴다
    unsafe fn copy_staging(
        &self,
        staging: &ID3D11Texture2D,
        (w, h, format): (u32, u32, DXGI_FORMAT),
        region: &Rect,
        part: &Rect,
        canvas: &mut [u8],
    ) -> Result<()> {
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
            let copied = copy_part(
                &Texture { px: src, pitch: map.RowPitch as usize, w: w as usize, h: h as usize, bpp, hdr },
                self.quarter,
                (self.bounds.w as usize, self.bounds.h as usize),
                ((part.x - self.bounds.x) as usize, (part.y - self.bounds.y) as usize),
                (part.w as usize, part.h as usize),
                canvas,
                region.w as usize,
                ((part.x - region.x) as usize, (part.y - region.y) as usize),
            );
            self.context.Unmap(staging, 0);
            copied
        }
    }

    /// 새 화면을 받아 캔버스에 옮긴다. 화면 이미지를 실제로 옮겼으면 true.
    /// force면 이미지가 없다고 표시된 프레임이라도 옮긴다.
    fn acquire(&mut self, timeout: u32, force: bool, region: &Rect, part: &Rect, canvas: &mut [u8]) -> Result<bool> {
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
                if self.staging_desc != Some(key) {
                    let sdesc = D3D11_TEXTURE2D_DESC {
                        Width: desc.Width,
                        Height: desc.Height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: desc.Format,
                        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                    };
                    let mut st = None;
                    self.device.CreateTexture2D(&sdesc, None, Some(&mut st))?;
                    self.staging = st;
                    self.staging_desc = Some(key);
                }
                let staging = self.staging.as_ref().unwrap();
                self.context.CopyResource(staging, &tex);
                self.copy_staging(staging, key, region, part, canvas).map(|()| true)
            })();
            let _ = dup.ReleaseFrame();
            result
        }
    }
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
    // 90°·270°라고 하는데 이미지가 이미 화면 방향으로 왔으면 돌리지 않는다
    let quarter = if quarter % 2 == 1 && (tex.w, tex.h) == (mw, mh) && mw != mh { 0 } else { quarter % 4 };
    let (need_w, need_h) = if quarter % 2 == 1 { (mh, mw) } else { (mw, mh) };
    if tex.w < need_w
        || tex.h < need_h
        || tex.bpp != if tex.hdr { 8 } else { 4 }
        || tex.w.checked_mul(tex.bpp).is_none_or(|n| n > tex.pitch)
        || tex.pitch.checked_mul(tex.h).is_none_or(|n| n > tex.px.len())
        || fx.checked_add(w).is_none_or(|n| n > mw)
        || fy.checked_add(h).is_none_or(|n| n > mh)
    {
        return Err(anyhow!("화면 이미지 크기({}×{})가 모니터({mw}×{mh})와 맞지 않습니다", tex.w, tex.h));
    }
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

/// 원을 반투명하게 덮는다(RGBA 캔버스). ring이면 테두리만.
fn blend_circle(buf: &mut [u8], w: i32, h: i32, cx: i32, cy: i32, r: i32, bgr: u32, alpha: f32, ring: bool) {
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
            let i = ((y * w + x) * 4) as usize;
            buf[i] = (buf[i] as f32 * (1.0 - a) + cr * a) as u8;
            buf[i + 1] = (buf[i + 1] as f32 * (1.0 - a) + cg * a) as u8;
            buf[i + 2] = (buf[i + 2] as f32 * (1.0 - a) + cb * a) as u8;
        }
    }
}

fn draw_cursor(canvas: &mut [u8], region: Rect, opt: &CursorOptions) {
    unsafe {
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        if GetCursorInfo(&mut ci).is_err() {
            return;
        }
        let px = ci.ptScreenPos.x - region.x;
        let py = ci.ptScreenPos.y - region.y;

        if opt.highlight {
            blend_circle(canvas, region.w, region.h, px, py, 22, opt.highlight_color, 0.35, false);
        }
        if opt.click_fx {
            let swap = GetSystemMetrics(SM_SWAPBUTTON) != 0;
            let (left_vk, right_vk) = if swap { (VK_RBUTTON, VK_LBUTTON) } else { (VK_LBUTTON, VK_RBUTTON) };
            if GetAsyncKeyState(left_vk.0 as i32) as u16 & 0x8000 != 0 {
                blend_circle(canvas, region.w, region.h, px, py, 18, opt.left_color, 0.8, true);
            }
            if GetAsyncKeyState(right_vk.0 as i32) as u16 & 0x8000 != 0 {
                blend_circle(canvas, region.w, region.h, px, py, 18, opt.right_color, 0.8, true);
            }
        }
        if !opt.draw || ci.flags != CURSOR_SHOWING || ci.hCursor.is_invalid() {
            return;
        }

        let mut ii = ICONINFO::default();
        if GetIconInfo(HICON(ci.hCursor.0), &mut ii).is_err() {
            return;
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
        const S: i32 = 128;
        let ox = px - hot.x;
        let oy = py - hot.y;
        let Some(area) = (Rect { x: ox, y: oy, w: S, h: S }).intersect(&Rect { x: 0, y: 0, w: region.w, h: region.h })
        else {
            return;
        };

        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: S,
                biHeight: -S,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return;
        };
        // 버퍼를 못 받았으면(메모리 부족 등) 그리지 않는다. 빈 주소로 픽셀을 읽으면 프로그램이 꺼진다.
        if bits.is_null() {
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return;
        }
        let old = SelectObject(mem, dib.into());
        let tile = std::slice::from_raw_parts_mut(bits as *mut u8, (S * S * 4) as usize);
        let copy = |tile: &mut [u8], canvas: &mut [u8], to_tile: bool| {
            for y in 0..area.h {
                let ty = (area.y - oy + y) as usize;
                let tx = (area.x - ox) as usize;
                let t = &mut tile[(ty * S as usize + tx) * 4..][..area.w as usize * 4];
                let c = &mut canvas[(((area.y + y) * region.w + area.x) * 4) as usize..][..area.w as usize * 4];
                if to_tile {
                    bgra::rgba_row_to_bgra(c, t);
                } else {
                    bgra_row_to_rgba(t, c);
                }
            }
        };
        copy(tile, canvas, true);
        let _ = DrawIconEx(mem, 0, 0, HICON(ci.hCursor.0), 0, 0, 0, None, DI_NORMAL);
        let _ = GdiFlush();
        copy(tile, canvas, false);
        SelectObject(mem, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            }
        }
    }

    #[test]
    fn size_mismatch_is_an_error_not_a_crash() {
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
