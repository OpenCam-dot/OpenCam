//! 버퍼의 왼쪽과 오른쪽을 차례로 접근 금지 영역에 붙여 읽기와 쓰기의 경계를 검사한다.
//! 실제로 범위를 넘으면 이 별도 실행 파일이 바로 멈춘다.
#![allow(dead_code, unused_imports)]
#[path = "../../src-tauri/src/capture/bgra.rs"]
mod bgra;
#[path = "../../src-tauri/src/simd/mod.rs"]
mod simd;

use std::ffi::c_void;

const PAGE: usize = 65536;

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn mmap(
        addr: *mut c_void,
        length: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        offset: i64,
    ) -> *mut c_void;
    fn mprotect(addr: *mut c_void, length: usize, prot: i32) -> i32;
    fn munmap(addr: *mut c_void, length: usize) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(addr: *mut c_void, size: usize, kind: u32, protection: u32) -> *mut c_void;
    fn VirtualFree(addr: *mut c_void, size: usize, kind: u32) -> i32;
}

struct TestPage(*mut u8);

impl TestPage {
    fn new() -> Self {
        // 처음에 3칸을 모두 막고 가운데 1칸만 읽고 쓸 수 있게 한다.
        unsafe {
            #[cfg(target_os = "linux")]
            {
                let p = mmap(std::ptr::null_mut(), 3 * PAGE, 0, 0x22, -1, 0).cast::<u8>();
                assert_ne!(p as usize, usize::MAX);
                assert!(!p.is_null());
                assert_eq!(mprotect(p.add(PAGE).cast(), PAGE, 3), 0);
                Self(p)
            }
            #[cfg(windows)]
            {
                let p = VirtualAlloc(std::ptr::null_mut(), 3 * PAGE, 0x2000, 1).cast::<u8>();
                assert!(!p.is_null());
                let middle = p.add(PAGE).cast();
                assert_eq!(VirtualAlloc(middle, PAGE, 0x1000, 4), middle);
                Self(p)
            }
        }
    }

    fn buffer(&mut self, n: usize, left: bool) -> &mut [u8] {
        assert!(n <= PAGE);
        let offset = if left { PAGE } else { PAGE * 2 - n };
        // 이 슬라이스는 가운데 칸에만 있고, 빌려 쓰는 동안 다른 곳에서 접근할 수 없다.
        unsafe { std::slice::from_raw_parts_mut(self.0.add(offset), n) }
    }

    fn floats(&mut self, n: usize, left: bool) -> &mut [f32] {
        let bytes = self.buffer(n.checked_mul(4).unwrap(), left);
        // 양 끝이 모두 4바이트 경계이고 f32는 모든 비트 모양을 허용한다.
        unsafe { std::slice::from_raw_parts_mut(bytes.as_mut_ptr().cast(), n) }
    }
}

impl Drop for TestPage {
    fn drop(&mut self) {
        // 할당 때 받은 시작 주소 전체를 한 번만 반환한다.
        unsafe {
            #[cfg(target_os = "linux")]
            assert_eq!(munmap(self.0.cast(), PAGE * 3), 0);
            #[cfg(windows)]
            assert_ne!(VirtualFree(self.0.cast(), 0, 0x8000), 0);
        }
    }
}

fn main() {
    let (mut a, mut b, mut c, mut d) = (
        TestPage::new(),
        TestPage::new(),
        TestPage::new(),
        TestPage::new(),
    );
    let lut = [[0u8; 256]; 3];
    let mut cases = 0usize;
    for left in [true, false] {
        let tbl: &[u8; 65536] = (&*d.buffer(65536, left)).try_into().unwrap();
        for i in (0..=520).chain([1023, 1024, 4095, 4096, 4097, 8192, 8193, 12353, 16383]) {
            let x = a.buffer(i, left);
            let y = b.buffer(i, left);
            simd::spread_row(c.buffer(i + 8, left), y);
            let z = c.buffer(i * 2, left);
            for (j, v) in x.iter_mut().enumerate() {
                *v = (j * 419 + 247) as u8;
            }
            y.copy_from_slice(x);
            std::hint::black_box(simd::equal(x, y));
            std::hint::black_box(simd::changed_pixels(x, y, 5, 7, usize::MAX));
            for step in [1, 2, 3, 7, 12, 29, 127] {
                std::hint::black_box(simd::sampled_changes(x, y, step));
            }
            std::hint::black_box(simd::visible_span(x));
            std::hint::black_box(simd::compare::disposal_span(x, y));
            std::hint::black_box(simd::sum(x, simd::Weight::Alpha));
            std::hint::black_box(simd::sum(x, simd::Weight::Visible));
            std::hint::black_box(simd::sum(x, simd::Weight::All));
            std::hint::black_box(simd::has_alpha(x));
            std::hint::black_box(simd::luminance(x));
            std::hint::black_box(simd::rgb_on_white(x));
            // HDR용으로 두 배 길게 잡은 버퍼에서도 다음 줄을 검사할 경계에 붙인다.
            let next = if left { &z[..i] } else { &z[i..] };
            std::hint::black_box(simd::gif_update(x, y, 0, Some(next)));
            std::hint::black_box(simd::gif_update(x, y, 0, None));
            simd::chroma(x, [124, 174, 99], 33., Some([255, 127, 0]));
            simd::fill(y, [0, 255, 1, 255]);
            simd::flatten(x, [140, 150, 255]);
            simd::hdr(z, y, tbl);
            if i % 4 == 0 {
                let out = c.buffer(i / 4 * 3, left);
                simd::pack_rgb(x, out, true);
                simd::pack_rgb(x, out, false);
                simd::unpack_rgb(out, y, true);
                simd::unpack_rgb(out, y, false);
                let w = i / 4;
                if w >= 2 {
                    simd::corner_rows(x, y, w / 2, 0);
                    simd::corner_rows(x, y, w / 2, w / 2 - 1);
                }
                if w > 0 && w <= 200 {
                    let block = c.buffer(3 * i + 6, left);
                    for weight in [simd::Weight::All, simd::Weight::Alpha] {
                        std::hint::black_box(simd::cell_sum(block, i + 3, w, 3, weight));
                    }
                }
                x.fill(0);
                let colors = x.as_chunks::<4>().0;
                std::hint::black_box(simd::prefer_gif_edges(colors));
                assert_eq!(simd::gif_edges(colors).last().unwrap_or(0), colors.len());
                std::hint::black_box(simd::palette_map(
                    x.as_chunks::<4>().0,
                    y.as_chunks::<4>().0,
                ));
                for k in [2, 3, 4] {
                    let size = (w as u32, 1);
                    let large = (w as u32 * k, k);
                    if i * k as usize * k as usize <= PAGE {
                        let src = c.buffer(i * k as usize * k as usize, left);
                        let _ = std::hint::black_box(simd::reduce_pixels(src, large, size));
                    }
                }
                simd::lens_row(x, c.buffer(3 * i, left));
                simd::glyph_row(x, c.buffer(w, left), [42, 127, 255]);
                std::hint::black_box(simd::key_mask(x, [5, 19, 65], 11.));
                simd::smooth_row([x, x, x], y, 0..w);
                let dx = c.floats(w, left);
                dx.fill(0.3);
                simd::restore_color(y, dx);
                simd::shade_row(y, None, dx, 0.2, simd::Shade::Vignette(1., 0.6));
                simd::shade_row(y, Some(x), dx, 0.8, simd::Shade::Iris(0.35));
                simd::shade_row(y, None, dx, 0.1, simd::Shade::Shadow(5., 0.23));
            }
            bgra::bgra_row_to_rgba(x, y);
            assert_eq!(simd::same_bgra(x, y), i % 4 == 0);
            bgra::rgba_row_to_bgra(y, x);
            simd::over(x, y);
            simd::overlay(x, y, 1.0);
            simd::overlay(x, y, 0.5);
            simd::premultiply(x);
            simd::unpremultiply(x);
            simd::invert(x);
            simd::grayscale(x, None);
            simd::grayscale(x, Some(123.));
            simd::table(x, &lut);
            simd::stereo16(x, &mut vec![1]);
            for (bytes, float) in [(2, false), (3, false), (4, false), (4, true)] {
                for channels in 1..=8 {
                    simd::pcm_blocks(x, channels, bytes, float, &mut vec![1]);
                }
            }
            for m in [
                simd::Mix::Fade(255),
                simd::Mix::Rgb(y),
                simd::Mix::Rgba(y),
                simd::Mix::Trail(y),
                simd::Mix::Bloom(y, true),
                simd::Mix::Bloom(y, false),
            ] {
                simd::mix(x, m, 0.17);
            }
            for t in [
                simd::Tone::Saturation(1.31),
                simd::Tone::Sepia(0.76),
                simd::Tone::Duo([10, 72, 3], [120, 10, 15]),
            ] {
                simd::tone(x, t);
            }
            if i % 4 == 0 {
                simd::reverse(x, y);
            }
            if i > 0 && i % 4 == 0 {
                x.fill(0);
                y.fill(127);
                assert_eq!(simd::visible_span(x), None);
                x[3] = 255;
                assert_eq!(simd::compare::disposal_span(x, y), Some((0, 0)));
                x[3] = 0;
                x[i - 1] = 255;
                assert_eq!(
                    simd::compare::disposal_span(x, y),
                    Some((i / 4 - 1, i / 4 - 1))
                );
            }
            cases += 1;
        }
        for w in 0..=86 {
            for h in [0, 1, 7, 8, 9, 15, 16, 17, 27] {
                let i = w * h * 4;
                let src = a.buffer(i, left);
                let output = b.buffer(i, left);
                simd::transpose(src, output, w, h, true, false);
                simd::transpose(src, output, w, h, false, true);
                simd::median(src, output, w, h);
                simd::blur(output, w, h, 3, 1);
                let size = (w as u32, h as u32);
                simd::scale_overlay(
                    src,
                    size,
                    output,
                    size,
                    (w as f32 / 2., h as f32 / 2.),
                    1.7,
                    0.375,
                );
                simd::rotate_overlay(
                    src,
                    size,
                    output,
                    size,
                    (w as f32 / 2., h as f32 / 2.),
                    1.9,
                    -0.17,
                    0.625,
                );
                let mask = c.floats(w * h, left);
                mask.fill(0.5);
                simd::mask_rgb(output, Some(src), mask);
                simd::mask_rgb(output, None, mask);
                simd::outline(mask, output, w, h, 32.);
                cases += 6;
                for turn in 1..=3 {
                    let pitch = if turn == 2 { w } else { h };
                    let hdr = c.buffer(i * 2, left);
                    assert!(simd::rotated_screen(
                        src,
                        pitch * 4,
                        output,
                        w * 4,
                        (w, h),
                        turn,
                        None
                    ));
                    assert!(simd::rotated_screen(
                        hdr,
                        pitch * 8,
                        output,
                        w * 4,
                        (w, h),
                        turn,
                        Some(tbl)
                    ));
                    cases += 2;
                }
            }
        }
        for (cin, cout) in [(64, 32), (32, 16), (32, 9), (32, 4)] {
            for w in [3, 4, 5, 32, 64, 155] {
                let acc = a.floats(w * cout, left);
                let input = b.floats(w * cin, left);
                let kernel = c.floats(cin * cout * 3, left);
                input.fill(1.);
                kernel.fill(1.);
                acc.fill(0.);
                if simd::conv_three(acc, input, kernel, cin, cout) {
                    assert_eq!(acc[0], (cin * 2) as f32);
                    assert_eq!(acc[cout], (cin * 3) as f32);
                    assert_eq!(acc[w * cout - 1], (cin * 2) as f32);
                }
                cases += 1;
            }
        }
        for channels in [1, 2, 3, 4, 5, 32, 64, 96, 192] {
            for width in [4, 9, 16, 32, 64] {
                let acc = a.floats(width, left);
                let input = b.floats(channels, left);
                let weight = c.floats(width * channels, left);
                input.fill(1.0);
                weight.fill(1.0);
                acc.fill(0.0);
                simd::accumulate(acc, input, weight);
                assert!(acc.iter().all(|&v| v == channels as f32));
                cases += 1;
            }
        }
    }
    println!("보호 페이지 양쪽 경계 검사 통과 {}건", cases);
}
