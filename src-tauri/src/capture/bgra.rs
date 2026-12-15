//! 화면에서 읽을 때는 알파를 255로, 커서를 그릴 타일에 옮길 때는 원래 알파로 둔다.

pub fn bgra_pixel_to_rgba(s: &[u8], d: &mut [u8]) {
    d[0] = s[2];
    d[1] = s[1];
    d[2] = s[0];
    d[3] = 255;
}

fn row_rust(src: &[u8], dst: &mut [u8]) {
    for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        bgra_pixel_to_rgba(s, d);
    }
}

pub fn bgra_row_to_rgba(src: &[u8], dst: &mut [u8]) {
    swap_row::<true>(src, dst);
}

pub fn rgba_row_to_bgra(src: &[u8], dst: &mut [u8]) {
    swap_row::<false>(src, dst);
}

fn swap_row<const OPAQUE: bool>(src: &[u8], dst: &mut [u8]) {
    #[allow(unused_mut)]
    let mut done = 0;
    #[cfg(all(target_arch = "x86_64", not(feature = "force-rust")))]
    {
        let bytes = src.len().min(dst.len()) / 32 * 32;
        if bytes != 0 && std::is_x86_feature_detected!("avx2") {
            // CPU와 운영체제가 AVX2를 지원할 때만 8픽셀씩 처리한다.
            unsafe { blocks_avx2::<OPAQUE>(&src[..bytes], &mut dst[..bytes]) };
            done = bytes;
        }
    }
    if OPAQUE {
        row_rust(&src[done..], &mut dst[done..]);
    } else {
        for (s, d) in src[done..].chunks_exact(4).zip(dst[done..].chunks_exact_mut(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
        }
    }
}

#[cfg(all(target_arch = "x86_64", not(feature = "force-rust")))]
#[target_feature(enable = "avx2")]
unsafe fn blocks_avx2<const OPAQUE: bool>(src: &[u8], dst: &mut [u8]) {
    use std::arch::x86_64::{_mm256_set1_epi32, _mm256_setr_epi8};

    // vpshufb는 앞뒤 16바이트를 따로 섞으므로 같은 순서를 두 번 쓴다.
    let order = _mm256_setr_epi8(
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, 2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15,
    );
    let alpha = _mm256_set1_epi32(if OPAQUE { 0xff000000u32 as i32 } else { 0 });
    for (s, d) in src.chunks_exact(32).zip(dst.chunks_exact_mut(32)) {
        // 두 조각은 겹치지 않고 각각 정확히 32바이트다. vmovdqu는 시작 주소가 정렬되지 않아도 된다.
        unsafe {
            std::arch::asm!(
                "vmovdqu {px}, [{src}]",
                "vpshufb {px}, {px}, {order}",
                "vpor {px}, {px}, {alpha}",
                "vmovdqu [{dst}], {px}",
                src = in(reg) s.as_ptr(),
                dst = in(reg) d.as_mut_ptr(),
                order = in(ymm_reg) order,
                alpha = in(ymm_reg) alpha,
                px = out(ymm_reg) _,
                options(nostack, preserves_flags),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_red_and_blue_and_forces_opaque_alpha() {
        // 8픽셀 묶음과 남은 1픽셀에 같은 규칙이 적용되어야 한다.
        let src = [17, 83, 235, 0].repeat(9);
        let mut dst = [0; 36];
        bgra_row_to_rgba(&src, &mut dst);
        assert_eq!(dst.as_slice(), [235, 83, 17, 255].repeat(9));
    }

    #[test]
    fn cursor_keeps_the_original_alpha() {
        let source: Vec<u8> = (0..=255).flat_map(|a| [17, 83, 235, a]).collect();
        for n in 0..=source.len() {
            let mut result = vec![0x41; n + 3];
            rgba_row_to_bgra(&source[..n], &mut result);
            for (i, p) in result[..n].chunks_exact(4).enumerate() {
                assert_eq!(p, [235, 83, 17, i as u8]);
            }
            assert!(result[n / 4 * 4..].iter().all(|&v| v == 0x41));
        }
    }

    #[test]
    fn matches_rust_for_unaligned_rows_and_leaves_padding_untouched() {
        let src: Vec<u8> = (0..3840 * 4 + 64).map(|i| (i * 113 + i / 7) as u8).collect();
        for width in (0..=33).chain([127, 1919, 1920, 3840]) {
            for offset in 0..32 {
                let start = 32 - offset;
                let end = start + width * 4;
                let mut dst = vec![0x5a; width * 4 + 64];
                let mut expected = dst.clone();
                let row = &src[offset..offset + width * 4];
                row_rust(row, &mut expected[start..end]);
                bgra_row_to_rgba(row, &mut dst[start..end]);
                assert_eq!(dst, expected, "폭 {width}, 시작 위치 {offset}");
            }
        }
    }

    #[test]
    fn stops_at_last_whole_pixel_in_shorter_slice() {
        let src = [1, 2, 3, 4].repeat(16);
        for (read, write) in [(31, 64), (64, 31), (39, 64), (64, 39), (63, 63)] {
            let mut dst = [0x5a; 64];
            let mut expected = dst;
            row_rust(&src[..read], &mut expected[..write]);
            bgra_row_to_rgba(&src[..read], &mut dst[..write]);
            assert_eq!(dst, expected);
        }
    }

    #[cfg(all(target_arch = "x86_64", not(feature = "force-rust")))]
    #[test]
    #[ignore = "최적화 빌드에서만 따로 실행하는 속도 비교"]
    fn compare_bgra_speed() {
        use std::hint::black_box;
        use std::time::Instant;

        assert!(std::is_x86_feature_detected!("avx2"), "속도 비교에는 AVX2가 필요합니다");
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let src: Vec<u8> = (0..w * h * 4).map(|i| (i * 113 + i / 7) as u8).collect();
            let mut dst = vec![0; src.len()];
            let mut measure = |convert: fn(&[u8], &mut [u8])| {
                let convert = black_box(convert);
                let start = Instant::now();
                for (s, d) in src.chunks_exact(w * 4).zip(dst.chunks_exact_mut(w * 4)) {
                    convert(s, d);
                }
                black_box(&dst);
                start.elapsed()
            };
            // 두 경로를 한 번씩 실행한 뒤, 순서를 번갈아 바꿔 가며 한 장 걸리는 시간의 중앙값을 잰다.
            measure(row_rust);
            measure(bgra_row_to_rgba);
            let mut rust = Vec::new();
            let mut asm = Vec::new();
            for _ in 0..10 {
                rust.push(measure(row_rust));
                asm.push(measure(bgra_row_to_rgba));
                asm.push(measure(bgra_row_to_rgba));
                rust.push(measure(row_rust));
            }
            rust.sort_unstable();
            asm.sort_unstable();
            println!("{w}×{h}  Rust {:?}  AVX2 {:?}", (rust[9] + rust[10]) / 2, (asm[9] + asm[10]) / 2);
        }
    }
}
