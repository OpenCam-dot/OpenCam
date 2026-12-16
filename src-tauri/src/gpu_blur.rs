//! 큰 영상 전체를 흐리게 할 때만 D3D11을 시험한다. 미리보기와 영역 지정에는 CPU를 쓴다.
use crate::effects::{self, Filter};
use crate::project::Project;
use anyhow::{Context, Result, ensure};
use parking_lot::Mutex;
use std::time::Instant;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, Fxc::D3DCompile};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{PCSTR, s};

pub fn apply(p: &mut Project, sel: &[usize], filters: &[Filter]) {
    let [Filter::Blur { radius: radius @ 1..=8, region: None }] = filters else {
        return p.apply_filters(sel, filters);
    };
    if cfg!(feature = "force-rust") || p.frames.len() < 24 || (!sel.is_empty() && sel.len() < 24) {
        return p.apply_filters(sel, filters);
    }
    let idx = p.sel_or_all(sel);
    let Some(device) = prepare(p, &idx, *radius) else {
        return p.apply_filters(sel, filters);
    };
    // 프레임 압축과 해제는 계속 병렬로 한다. GPU의 명령 큐만 한 번에 한 곳에서 쓴다.
    let active = Mutex::new(Some(device));
    p.independent_filter(&idx, |px, w, h| {
        let mut slot = active.lock();
        if let Some(gpu) = slot.as_mut() {
            if gpu.run(px, *radius).is_ok() {
                return;
            }
            // 연결이 끊긴 경우에도 원본을 덮어쓰기 전이라 CPU로 이어서 계산할 수 있다.
            *slot = None;
        }
        drop(slot);
        effects::box_blur(px, w, h, *radius, 3);
    });
}

fn prepare(p: &Project, idx: &[usize], radius: u32) -> Option<Blur> {
    // 4K에서 서로 다른 24장 이상일 때만 장치 준비 시간을 만회했다.
    if idx.len() < 24 {
        return None;
    }
    let first = &p.frames[idx[0]];
    let (w, h) = (first.width, first.height);
    if u64::from(w) * u64::from(h) < 3840 * 2160 || w > 4096 || h > 4096 {
        return None;
    }
    let mut unique = std::collections::HashSet::new();
    for &i in idx {
        let f = &p.frames[i];
        if (f.width, f.height) != (w, h) {
            return None;
        }
        unique.insert(f.pixels_id());
    }
    if unique.len() < 24 {
        return None;
    }
    // 첫 장으로 이 PC의 색과 속도도 검증한다. CPU는 여러 장을 나란히 처리하므로
    // 측정한 일괄 처리 속도(한 장씩 처리할 때의 약 3배)와 GPU 준비 비용을 함께 고려한다.
    let start = Instant::now();
    let (device, (expected, cpu)) = rayon::join(
        || Blur::new(w, h).ok(),
        || {
            let mut px = first.rgba();
            let t = Instant::now();
            effects::box_blur(&mut px, w, h, radius, 3);
            (px, t.elapsed())
        },
    );
    let mut device = device?;
    let mut px = first.rgba();
    // 느린 장치에서 4K 한 장을 두 번 계산한 뒤에야 CPU로 돌아가는 일을 피한다.
    // 첫 실행에만 준비 시간이 들 수 있어 일부 행도 한 장의 예산을 넘으면 한 번 더 잰다.
    let rows = h.div_ceil(8);
    let mut sample = px[..(rows * w * 4) as usize].to_vec();
    let mut probe = || {
        let t = Instant::now();
        device.run_rows(&mut sample, rows, radius).ok()?;
        Some(t.elapsed() * 3 < cpu)
    };
    if !probe()? && !probe()? {
        return None;
    }
    // 일부 행의 결과는 버린다. 원본 한 장 전체의 픽셀과 전송 포함 시간을 확인한다.
    let setup = start.elapsed();
    let t = Instant::now();
    device.run(&mut px, radius).ok()?;
    let per_frame = t.elapsed();
    if (setup / unique.len() as u32 + per_frame) * 3 >= cpu || px != expected {
        return None;
    }
    Some(device)
}

struct Surface {
    texture: ID3D11Texture2D,
    read: ID3D11ShaderResourceView,
    write: ID3D11UnorderedAccessView,
}

struct Blur {
    w: u32,
    h: u32,
    context: ID3D11DeviceContext,
    params: ID3D11Buffer,
    pair: [Surface; 2],
    output: ID3D11Texture2D,
}

impl Blur {
    fn new(w: u32, h: u32) -> Result<Self> {
        unsafe {
            let mut dev = None;
            let mut ctx = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )?;
            let dev = dev.context("GPU 준비 실패")?;
            let context = ctx.context("GPU 명령 큐 준비 실패")?;
            let src = include_bytes!("blur.hlsl");
            let mut code = None;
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
                &mut code,
                None,
            )?;
            let code = code.context("흐림 계산 준비 실패")?;
            let bytes = std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
            let mut shader = None;
            dev.CreateComputeShader(bytes, None, Some(&mut shader))?;
            context.CSSetShader(&shader.context("흐림 계산 준비 실패")?, None);
            let mut params = None;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: 16,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            dev.CreateBuffer(&desc, None, Some(&mut params))?;
            let params = params.context("흐림 설정 준비 실패")?;
            context.CSSetConstantBuffers(0, Some(&[Some(params.clone())]));
            let texture = |cpu: bool| -> Result<ID3D11Texture2D> {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_R8G8B8A8_UINT,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: if cpu { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
                    BindFlags: if cpu {
                        0
                    } else {
                        (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32
                    },
                    CPUAccessFlags: if cpu { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
                    ..Default::default()
                };
                let mut tex = None;
                dev.CreateTexture2D(&desc, None, Some(&mut tex))?;
                tex.context("흐림 그림 준비 실패")
            };
            let surface = || -> Result<Surface> {
                let texture = texture(false)?;
                let (mut read, mut write) = (None, None);
                dev.CreateShaderResourceView(&texture, None, Some(&mut read))?;
                dev.CreateUnorderedAccessView(&texture, None, Some(&mut write))?;
                Ok(Surface {
                    texture,
                    read: read.context("흐림 입력 준비 실패")?,
                    write: write.context("흐림 출력 준비 실패")?,
                })
            };
            Ok(Self { w, h, context, params, pair: [surface()?, surface()?], output: texture(true)? })
        }
    }

    fn run(&mut self, px: &mut [u8], radius: u32) -> Result<()> {
        self.run_rows(px, self.h, radius)
    }

    fn run_rows(&mut self, px: &mut [u8], h: u32, radius: u32) -> Result<()> {
        let w = self.w;
        let bytes = (w * 4) as usize;
        ensure!(h > 0 && h <= self.h && px.len() == bytes * h as usize);
        let area = D3D11_BOX { right: w, bottom: h, back: 1, ..Default::default() };
        let ctx = &self.context;
        unsafe {
            ctx.UpdateSubresource(&self.pair[0].texture, 0, Some(&area), px.as_ptr().cast(), w * 4, 0);
            for i in 0..6 {
                let data = [w, h, radius, i as u32];
                ctx.UpdateSubresource(&self.params, 0, None, data.as_ptr().cast(), 0, 0);
                let src = Some(self.pair[i % 2].read.clone());
                let dst = Some(self.pair[1 - i % 2].write.clone());
                ctx.CSSetShaderResources(0, Some(&[src]));
                ctx.CSSetUnorderedAccessViews(0, 1, Some(&dst), None);
                ctx.Dispatch(w.div_ceil(16), h.div_ceil(16), 1);
                ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
                ctx.CSSetShaderResources(0, Some(&[None]));
            }
            ctx.CopySubresourceRegion(&self.output, 0, 0, 0, 0, &self.pair[0].texture, 0, Some(&area));
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&self.output, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let pitch = map.RowPitch as usize;
            let valid = !map.pData.is_null() && pitch >= bytes && pitch <= isize::MAX as usize / h as usize;
            if valid {
                for (y, row) in px.chunks_exact_mut(bytes).enumerate() {
                    let src = map.pData.cast::<u8>().add(y * pitch);
                    row.copy_from_slice(std::slice::from_raw_parts(src, bytes));
                }
            }
            ctx.Unmap(&self.output, 0);
            ensure!(valid);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Frame, tag};

    #[test]
    fn selected_or_repeated_small_frames_use_the_same_cpu_filter() {
        let f = Frame::from_rgba(3, 1, &[255, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 255], 100);
        let mut p = Project::default();
        p.load((0..28).map(|_| f.duplicate()).collect());
        p.set_undo_enabled(true);
        let filter = Filter::Blur { radius: 5, region: None };
        let mut expected = f.rgba();
        effects::apply_filter(&mut expected, 3, 1, &filter);
        apply(&mut p, &[5, 2, 5], &[filter]);
        for (i, fr) in p.frames.iter().enumerate() {
            if i == 2 || i == 5 {
                assert_eq!(fr.rgba(), expected);
                assert_eq!(fr.tags, tag::FILTER);
            } else {
                assert_eq!(fr.pixels_id(), f.pixels_id());
            }
        }
        assert_eq!(p.frames[2].pixels_id(), p.frames[5].pixels_id());
        assert!(p.undo());
        assert!(!p.undo());
        assert!(p.frames.iter().all(|fr| fr.pixels_id() == f.pixels_id()));
    }

    #[test]
    #[ignore = "합성 4K 24장에 CPU와 자동 선택을 각각 적용한다. 메모리를 많이 쓴다"]
    fn large_batch_keeps_timing_tags_and_undo() {
        let (w, h) = (3840u32, 2160u32);
        let mut px = vec![0; (w * h * 4) as usize];
        for (i, p) in px.chunks_exact_mut(4).enumerate() {
            let x = i % w as usize;
            let y = i / w as usize;
            p.copy_from_slice(&[(x / 16) as u8, (y / 16) as u8, 40, if x % 173 < 12 { 0 } else { 255 }]);
        }
        let mut frames = Vec::new();
        for i in 0..24 {
            for row in px.chunks_exact_mut(w as usize * 4) {
                row[i * 320..][..320].fill(150 + i as u8);
            }
            frames.push(Frame::from_rgba(w, h, &px, 17 + i as u32));
        }
        frames.push(frames[0].duplicate().with_delay(1000));
        let mut p = Project::default();
        p.set_undo_enabled(true);
        p.load(frames.clone());
        let filter = [Filter::Blur { radius: 5, region: None }];
        let t = Instant::now();
        p.apply_filters(&[], &filter);
        let cpu = t.elapsed();
        let expected = p.frames.clone();
        assert!(p.undo());
        let t = Instant::now();
        apply(&mut p, &[], &filter);
        println!("CPU {cpu:?}, 자동 선택 {:?}", t.elapsed());
        for (a, b) in expected.iter().zip(&p.frames) {
            assert_eq!((a.delay_ms, a.tags), (b.delay_ms, b.tags));
            assert!(a.rgba() == b.rgba());
        }
        assert_eq!(p.frames[0].pixels_id(), p.frames[24].pixels_id());
        assert!(p.undo());
        assert!(!p.undo());
        assert!(p.frames.iter().zip(&frames).all(|(a, b)| a.id == b.id));
    }

    #[test]
    #[ignore = "D3D11 하드웨어에서 투명 경계와 홀수 폭을 포함해 직접 비교한다"]
    fn hardware_blur_matches_cpu() -> Result<()> {
        for (w, h) in [(37, 29), (1920, 1080), (3840, 2160)] {
            let mut gpu = Blur::new(w, h)?;
            let data: Vec<_> = (0..w * h)
                .flat_map(|i| [i as u8, (i / 71) as u8, (i % 251) as u8, if i % 73 < 19 { 0 } else { (i / 13) as u8 }])
                .collect();
            // 같은 장치에서 일부 행만 시험한 뒤 전체를 처리해도 이전 픽셀이 섞이지 않아야 한다.
            let rows = h.div_ceil(8);
            let mut sample = data[..(rows * w * 4) as usize].to_vec();
            let mut expected = sample.clone();
            gpu.run_rows(&mut sample, rows, 5)?;
            effects::box_blur(&mut expected, w, rows, 5, 3);
            assert!(sample == expected, "{w}×{rows} 일부 행");
            assert!(gpu.run_rows(&mut sample, h, 5).is_err());
            for radius in 1..=8 {
                let mut actual = data.clone();
                let mut expected = data.clone();
                if radius == 1 {
                    for px in expected.chunks_exact_mut(4) {
                        px[3] = 255;
                    }
                    actual.clone_from(&expected);
                }
                gpu.run(&mut actual, radius)?;
                effects::box_blur(&mut expected, w, h, radius, 3);
                assert!(actual == expected, "{w}×{h}, 반경 {radius}");
            }
        }
        Ok(())
    }
}
