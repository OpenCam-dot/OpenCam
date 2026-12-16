//! MP4만 저장할 때 같은 GPU에서 캡처한 화면을 NV12로 바꿔 영상 작업 프로세스로 넘긴다.
use super::*;
use crate::export::Mp4Stream;
use crate::h264::{Encoder, quantizer};
use anyhow::ensure;
use std::io::Write;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, S_OK};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{PCSTR, PCWSTR, s};

impl Capturer {
    pub fn start_video(
        &mut self,
        path: &Path,
        fps: u32,
        quality: u8,
        faststart: bool,
        encoder: Encoder,
    ) -> Result<Mp4Stream> {
        let r = self.region;
        let size = (r.w as u32, r.h as u32);
        let fps = fps.clamp(1, 100);
        if encoder == Encoder::Nvidia
            && self.canvas.format == CaptureFormat::Rgb24
            && let [output] = &mut self.outputs[..]
            && output.quarter == 0
            && output.bounds.intersect(&r) == Some(r)
            && eligible(size, fps)
            && let Ok((gpu, stream)) = Transfer::start(output, size, path, fps, quality, faststart)
        {
            self.gpu = Some(gpu);
            return Ok(stream);
        }
        Mp4Stream::start_with(path, size, fps, quality, faststart, encoder, self.canvas.format)
    }

    pub(crate) fn grab_gpu(&mut self, cursor: &CursorOptions) -> Result<Option<Arc<GpuFrame>>> {
        if self.gpu.is_none() {
            return Ok(None);
        }
        self.update(cursor, &mut Vec::new(), None)?;
        let gpu = self.gpu.as_mut().unwrap();
        let frame = gpu.next()?;
        let r = self.region;
        let mouse = pointer(cursor);
        if let [output] = &self.outputs[..]
            && let Some(full) = &output.gpu_copy
            && full.ready
        {
            frame.crop(&full.texture, output.bounds, r);
            if let Some(mouse) = mouse {
                frame.draw(r, mouse, &mut gpu.tile)?;
            }
        } else {
            // 녹화 틀이 다른 모니터에 걸치거나 화면을 다시 연결하면 원래 합성 경로를 쓴다.
            let pixels = self.canvas.publish(r, mouse);
            gpu.upload.resize((r.w * r.h) as usize * 4, 0);
            crate::simd::unpack_rgb(&pixels, &mut gpu.upload, true);
            unsafe {
                gpu.converter.ctx.UpdateSubresource(
                    &frame.texture,
                    0,
                    None,
                    gpu.upload.as_ptr().cast(),
                    r.w as u32 * 4,
                    0,
                );
            }
        }
        Ok(Some(frame))
    }
}

fn eligible((w, h): (u32, u32), fps: u32) -> bool {
    w.is_multiple_of(2)
        && h.is_multiple_of(2)
        && (1920 * 1080..=3840 * 2160).contains(&(u64::from(w) * u64::from(h)))
        && fps == 60
}

fn texture(dev: &ID3D11Device, w: u32, h: u32, bind: u32, staging: bool, shared: bool) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        Format: if shared { DXGI_FORMAT_NV12 } else { DXGI_FORMAT_B8G8R8A8_UNORM },
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        MipLevels: 1,
        ArraySize: 1,
        Usage: if staging { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
        CPUAccessFlags: if staging { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
        BindFlags: bind,
        MiscFlags: if shared {
            (D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX).0 as u32
        } else {
            0
        },
        ..Default::default()
    };
    let mut tex = None;
    unsafe {
        dev.CreateTexture2D(&desc, None, Some(&mut tex))?;
    }
    tex.context("GPU 화면을 준비할 수 없습니다")
}

struct Pass {
    shader: ID3D11ComputeShader,
    view: ID3D11UnorderedAccessView,
}

impl Pass {
    fn new(dev: &ID3D11Device, nv: &ID3D11Texture2D, y: bool) -> Result<Self> {
        let code = include_str!("nv12.hlsl");
        let src = if y { format!("#define Y 1\n{code}") } else { code.to_owned() };
        let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: if y { DXGI_FORMAT_R8_UINT } else { DXGI_FORMAT_R8G8_UINT },
            ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let (mut blob, mut shader, mut view) = (None, None, None);
        unsafe {
            dev.CreateUnorderedAccessView(nv, Some(&desc), Some(&mut view))?;
            D3DCompile(
                src.as_ptr().cast(),
                src.len(),
                PCSTR::null(),
                None,
                None,
                s!("main"),
                s!("cs_5_0"),
                0,
                0,
                &mut blob,
                None,
            )?;
            let blob = blob.context("색 변환 준비 실패")?;
            let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
            dev.CreateComputeShader(bytes, None, Some(&mut shader))?;
        }
        let shader = shader.context("색 변환 준비 실패")?;
        let view = view.context("NV12 화면 준비 실패")?;
        Ok(Self { shader, view })
    }
}

struct Converter {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    w: u32,
    h: u32,
    passes: [Pass; 2],
    key: IDXGIKeyedMutex,
}

pub(super) struct Transfer {
    converter: Arc<Converter>,
    pool: Vec<Arc<GpuFrame>>,
    tile: Option<ID3D11Texture2D>,
    upload: Vec<u8>,
}

impl Transfer {
    fn start(
        output: &mut Output,
        size: (u32, u32),
        path: &Path,
        fps: u32,
        quality: u8,
        fast: bool,
    ) -> Result<(Self, Mp4Stream)> {
        let full = texture(&output.device, output.bounds.w as u32, output.bounds.h as u32, 0, false, false)?;
        let result = Self::connect(&output.device, &output.context, size, path, fps, quality, fast)?;
        output.gpu_copy = Some(GpuCopy { texture: full, ready: false });
        Ok(result)
    }

    fn connect(
        dev: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        (w, h): (u32, u32),
        path: &Path,
        fps: u32,
        quality: u8,
        fast: bool,
    ) -> Result<(Self, Mp4Stream)> {
        // 현재 장 저장은 녹화 스레드 밖에서도 호출한다.
        unsafe {
            ensure!(dev.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.VendorId == 0x10de);
            let guard = ctx.cast::<ID3D11Multithread>()?;
            let _ = guard.SetMultithreadProtected(true);
            ensure!(guard.GetMultithreadProtected().as_bool());
        }
        let nv = texture(dev, w, h, D3D11_BIND_UNORDERED_ACCESS.0 as u32, false, true)?;
        let converter = Arc::new(Converter {
            device: dev.clone(),
            ctx: ctx.clone(),
            w,
            h,
            passes: [Pass::new(dev, &nv, true)?, Pass::new(dev, &nv, false)?],
            key: nv.cast()?,
        });
        let pool = vec![GpuFrame::new(&converter)?, GpuFrame::new(&converter)?];
        let stream = Mp4Stream::start_shared(path, |child| {
            // 이름 없는 공유 핸들을 이번에 만든 작업 프로세스에만 복제한다.
            let mut remote = HANDLE::default();
            unsafe {
                let resource: IDXGIResource1 = nv.cast()?;
                let handle = resource.CreateSharedHandle(
                    None,
                    DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
                    PCWSTR::null(),
                )?;
                let result = DuplicateHandle(
                    GetCurrentProcess(),
                    handle,
                    HANDLE(child.as_raw_handle()),
                    &mut remote,
                    0,
                    false,
                    DUPLICATE_SAME_ACCESS,
                );
                let _ = CloseHandle(handle);
                result?;
            }
            let pipe = child.stdin.as_mut().context("GPU 전송 준비 실패")?;
            pipe.write_all(&(remote.0 as usize).to_le_bytes())?;
            for word in [fps, quantizer(quality), u32::from(fast)] {
                pipe.write_all(&word.to_le_bytes())?;
            }
            Ok(())
        })?;
        Ok((Self { converter, pool, tile: None, upload: vec![] }, stream))
    }

    fn next(&mut self) -> Result<Arc<GpuFrame>> {
        // 전송과 현재 장 저장이 끝난 화면만 다시 쓴다.
        if let Some(frame) = self.pool.iter().find(|f| Arc::strong_count(f) == 1) {
            return Ok(frame.clone());
        }
        GpuFrame::new(&self.converter)
    }
}

pub(crate) struct GpuFrame {
    converter: Arc<Converter>,
    texture: ID3D11Texture2D,
    input: ID3D11ShaderResourceView,
}

impl GpuFrame {
    fn new(c: &Arc<Converter>) -> Result<Arc<Self>> {
        let texture = texture(&c.device, c.w, c.h, D3D11_BIND_SHADER_RESOURCE.0 as u32, false, false)?;
        let mut input = None;
        unsafe {
            c.device.CreateShaderResourceView(&texture, None, Some(&mut input))?;
        }
        Ok(Arc::new(Self { converter: c.clone(), texture, input: input.context("화면 입력 준비 실패")? }))
    }

    fn crop(&self, full: &ID3D11Texture2D, bounds: Rect, region: Rect) {
        let area = box_at(bounds, region);
        unsafe {
            self.converter.ctx.CopySubresourceRegion(&self.texture, 0, 0, 0, 0, full, 0, Some(&area));
        }
    }

    pub(crate) fn push(&self, stream: &mut Mp4Stream, copies: u32) -> Result<()> {
        let c = &self.converter;
        let ctx = &c.ctx;
        unsafe {
            // 대기 시간 초과도 양수라서 성공 코드와 정확히 비교한다.
            let hr = (Interface::vtable(&c.key).AcquireSync)(c.key.as_raw(), 0, 5000);
            ensure!(hr == S_OK, "GPU 인코더가 화면을 받지 못했습니다 ({hr:?})");
            ctx.CSSetShaderResources(0, Some(&[Some(self.input.clone())]));
            for (shift, pass) in c.passes.iter().enumerate() {
                ctx.CSSetShader(&pass.shader, None);
                ctx.CSSetUnorderedAccessViews(0, 1, Some(&Some(pass.view.clone())), None);
                ctx.Dispatch((c.w >> shift).div_ceil(16), (c.h >> shift).div_ceil(16), 1);
            }
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            ctx.CSSetShaderResources(0, Some(&[None]));
            c.key.ReleaseSync(1)?;
        }
        stream.shared_frame(copies)
    }

    pub(crate) fn snapshot(&self) -> Result<Arc<Vec<u8>>> {
        let c = &self.converter;
        let staging = texture(&c.device, c.w, c.h, 0, true, false)?;
        self.read(&staging, D3D11_BOX { right: c.w, bottom: c.h, back: 1, ..Default::default() }).map(Arc::new)
    }

    fn read(&self, staging: &ID3D11Texture2D, area: D3D11_BOX) -> Result<Vec<u8>> {
        let ctx = &self.converter.ctx;
        let bytes = (area.right - area.left) as usize * 4;
        let height = (area.bottom - area.top) as usize;
        let mut rgba = vec![0; bytes * height];
        unsafe {
            ctx.CopySubresourceRegion(staging, 0, 0, 0, 0, &self.texture, 0, Some(&area));
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let pitch = map.RowPitch as usize;
            if pitch < bytes || map.pData.is_null() {
                ctx.Unmap(staging, 0);
                anyhow::bail!("GPU 화면의 너비가 맞지 않습니다");
            }
            for (y, row) in rgba.chunks_exact_mut(bytes).enumerate() {
                let src = std::slice::from_raw_parts(map.pData.cast::<u8>().add(y * pitch), bytes);
                bgra_row_to_rgba(src, row);
            }
            ctx.Unmap(staging, 0);
        }
        Ok(rgba)
    }

    fn draw(&self, r: Rect, mouse: Pointer, tile: &mut Option<ID3D11Texture2D>) -> Result<()> {
        // 아이콘의 기준점이 모서리에 있어도 강조 원과 128×128 아이콘을 모두 포함한다.
        let side = 2 * CURSOR_TILE;
        let square = Rect { x: mouse.x - CURSOR_TILE, y: mouse.y - CURSOR_TILE, w: side, h: side };
        let Some(part) = r.intersect(&square) else { return Ok(()) };
        if tile.is_none() {
            *tile = Some(texture(&self.converter.device, side as u32, side as u32, 0, true, false)?);
        }
        let area = box_at(r, part);
        let mut rgba = self.read(tile.as_ref().unwrap(), area)?;
        draw_cursor(&mut rgba, part, mouse, CaptureFormat::Rgba);
        for pixel in rgba.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        unsafe {
            self.converter.ctx.UpdateSubresource(
                &self.texture,
                0,
                Some(&area),
                rgba.as_ptr().cast(),
                part.w as u32 * 4,
                0,
            );
        }
        Ok(())
    }
}

fn box_at(bounds: Rect, part: Rect) -> D3D11_BOX {
    let left = (part.x - bounds.x) as u32;
    let top = (part.y - bounds.y) as u32;
    D3D11_BOX { left, top, right: left + part.w as u32, bottom: top + part.h as u32, front: 0, back: 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_shared_video_to_tested_sizes_and_rate() {
        for size in [(1920, 1080), (2560, 1440), (3840, 2160)] {
            assert!(eligible(size, 60));
            assert!(!eligible(size, 30));
            assert!(!eligible(size, 100));
        }
        for size in [(1280, 720), (2561, 1440), (2560, 1439), (7680, 4320)] {
            assert!(!eligible(size, 60));
        }
    }

    #[test]
    fn failed_handshake_frees_the_file_for_normal_recording() -> Result<()> {
        let path = std::env::temp_dir().join(format!("opencam-공유실패-{}.mp4", std::process::id()));
        let failed = Mp4Stream::start_shared(&path, |_| anyhow::bail!("공유 핸들 복제 실패"));
        assert!(failed.is_err() && !path.exists());
        let mut stream = Mp4Stream::start_with(&path, (64, 32), 60, 90, true, Encoder::Cpu, CaptureFormat::Rgb24)?;
        stream.push(Arc::new(vec![32; 64 * 32 * 3]), 2)?;
        assert_eq!(stream.finish()?.path, path);
        std::fs::remove_file(path)?;
        Ok(())
    }

    fn decoded(path: &Path, size: (u32, u32)) -> Result<Vec<u8>> {
        let video = crate::import::probe_video(&path.to_string_lossy())?;
        assert_eq!((video.width, video.height, video.duration_ms), (size.0, size.1, 100));
        let out = opencam_media::command()?
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
            .output()?;
        ensure!(out.status.success() && out.stderr.is_empty());
        assert_eq!(out.stdout.len(), (size.0 * size.1) as usize * 3 / 2 * 6);
        Ok(out.stdout)
    }

    #[test]
    #[ignore = "NVIDIA 장치에서 합성 화면만 사용해 공유, 커서, 현재 장과 영상 전체를 비교한다"]
    fn shared_nv12_matches_rgb24_video() -> Result<()> {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let dev = device.unwrap();
        let ctx = context.unwrap();
        let dir = std::env::temp_dir().join(format!("opencam-화면 공유-{}", std::process::id()));
        let icon = unsafe { LoadCursorW(None, IDC_ARROW)? }.0 as usize;
        for (w, h) in [(1920, 1080), (2560, 1440), (3840, 2160)] {
            let size = (w, h);
            let r = Rect { x: -28, y: 36, w: w as i32, h: h as i32 };
            let a = dir.join("기존 경로.mp4");
            let b = dir.join("직접 전달.mp4");
            let (mut gpu, mut stream) = Transfer::connect(&dev, &ctx, size, &b, 60, 90, true)?;
            let mut rgb = vec![0; (w * h * 3) as usize];
            let mut bgra = vec![0; (w * h * 4) as usize];
            let mut expected = vec![];
            for (i, (x, y)) in [(-26, 42), (112, 191), (r.x + r.w - 2, r.y + r.h - 3)].into_iter().enumerate() {
                for (k, px) in rgb.chunks_exact_mut(3).enumerate() {
                    let (x, y) = (k % w as usize, k / w as usize);
                    px.copy_from_slice(&[
                        (x / 9 + i * 70) as u8,
                        (y / 5) as u8,
                        if (x ^ y ^ i) & 1 == 0 { 205 } else { 68 },
                    ]);
                }
                let mouse = Pointer {
                    x,
                    y,
                    icon,
                    left: i == 1,
                    right: i == 2,
                    opt: CursorOptions {
                        draw: true,
                        highlight: true,
                        highlight_color: 0x00ffff,
                        click_fx: true,
                        left_color: 0xff,
                        right_color: 0xff0000,
                    },
                };
                crate::simd::unpack_rgb(&rgb, &mut bgra, true);
                let frame = gpu.next()?;
                unsafe {
                    ctx.UpdateSubresource(&frame.texture, 0, None, bgra.as_ptr().cast(), w * 4, 0);
                }
                frame.draw(r, mouse, &mut gpu.tile)?;
                draw_cursor(&mut rgb, r, mouse, CaptureFormat::Rgb24);
                let pixels = Arc::new(rgb.clone());
                ensure!(frame.snapshot()? == CaptureFormat::Rgb24.snapshot(pixels.clone()), "현재 장 차이 {w}×{h}");
                frame.push(&mut stream, 2)?;
                expected.push(pixels);
            }
            stream.finish()?;
            let mut reference = Mp4Stream::start_with(&a, size, 60, 90, true, Encoder::Nvidia, CaptureFormat::Rgb24)?;
            for pixels in expected {
                reference.push(pixels, 2)?;
            }
            reference.finish()?;
            ensure!(decoded(&a, size)? == decoded(&b, size)?, "복원한 영상 차이 {w}×{h}");
            std::fs::remove_file(&a)?;
            std::fs::remove_file(&b)?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
