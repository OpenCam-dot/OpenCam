//! 독립된 함수는 RCX, RDX, R8, R9 순서로 인자를 받는다. 호출자가 보관할 필요 없는 레지스터만 쓴다.
//! 스택을 옮기거나 다른 함수를 부르지 않으며 AVX 연산은 vzeroupper로 끝낸다.
use std::arch::global_asm;

global_asm!(include_str!("compare.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_equal(a: *const u8, b: *const u8, bytes: usize) -> u32;
    pub(super) fn oc_sampled(a: *const u8, b: *const u8, count: usize, step: usize) -> usize;
    pub(super) fn oc_changed(a: *const u8, b: *const u8, bytes: usize, channel: u32, sum: i32, limit: usize) -> usize;
    pub(super) fn oc_visible(row: *const u8, bytes: usize, next: *const u8) -> u64;
    pub(super) fn oc_gif_update(px: *mut u8, sent: *mut u8, next: *const u8, bytes: usize, tol: u32) -> u64;
}

global_asm!(include_str!("alpha.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_has_alpha(px: *const u8, bytes: usize) -> u32;
    pub(super) fn oc_unpremultiply(px: *mut u8, bytes: usize);
    pub(super) fn oc_premultiply(px: *mut u8, bytes: usize);
    pub(super) fn oc_over(src: *const u8, dst: *mut u8, bytes: usize, bias: u32);
    pub(super) fn oc_overlay_fade(src: *const u8, dst: *mut u8, bytes: usize, opacity: f32);
    pub(super) fn oc_overlay_quads(src: *const super::scale::Quad, dst: *mut u8, bytes: usize, opacity: f32);
    pub(super) fn oc_scale_line(
        src: *const [u8; 4],
        cols: *const super::scale::Column,
        out: *mut [f32; 4],
        count: usize,
    );
    pub(super) fn oc_overlay_rows(
        top: *const [f32; 4],
        dst: *mut u8,
        bytes: usize,
        bottom: *const [f32; 4],
        ty: f32,
        opacity: f32,
    );
    pub(super) fn oc_flatten(src: *const u8, dst: *mut u8, bytes: usize, bg: u32);
    pub(super) fn oc_rgb(src: *const u8, dst: *mut u8, bytes: usize, bg: u32);
}

global_asm!(include_str!("color.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_invert(px: *mut u8, bytes: usize);
    pub(super) fn oc_glyph(px: *mut u8, mask: *const u8, pixels: usize, rgb: u32);
    pub(super) fn oc_corners(top: *mut u8, bottom: *mut u8, bytes: usize, params: *const f32, count: usize);
    pub(super) fn oc_fill(px: *mut u8, bytes: usize, rgba: u32);
    pub(super) fn oc_color_table(px: *mut u8, bytes: usize, table: *const u32);
    pub(super) fn oc_gray(px: *mut u8, bytes: usize);
    pub(super) fn oc_print(px: *mut u8, bytes: usize, threshold: f32);
    pub(super) fn oc_luma(px: *const u8, bytes: usize, out: *mut f32);
    pub(super) fn oc_outline(
        above: *const f32,
        row: *const f32,
        below: *const f32,
        dst: *mut u8,
        bytes: usize,
        threshold: f32,
    );
}

global_asm!(include_str!("compute.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_stereo16(src: *const u8, dst: *mut u8, bytes: usize);
    pub(super) fn oc_pcm_int(
        src: *const u8,
        dst: *mut u8,
        frames: usize,
        offsets: *const [i32; 8],
        stride: usize,
        shift: u32,
        surround: u32,
    );
    pub(super) fn oc_pcm_float(
        src: *const u8,
        dst: *mut u8,
        frames: usize,
        offsets: *const [i32; 8],
        stride: usize,
        shift: u32,
        surround: u32,
    );
    pub(super) fn oc_conv32(acc: *mut f32, src: *const f32, weights: *const f32, channels: usize);
    pub(super) fn oc_conv16(acc: *mut f32, src: *const f32, weights: *const f32, channels: usize);
    pub(super) fn oc_conv9(acc: *mut f32, src: *const f32, weights: *const f32, channels: usize);
    pub(super) fn oc_conv4(acc: *mut f32, src: *const f32, weights: *const f32, channels: usize);
}

global_asm!(include_str!("mix.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_fade(px: *mut u8, bytes: usize, gray: u32, t: f32);
    pub(super) fn oc_mix_rgb(px: *mut u8, bytes: usize, other: *const u8, t: f32);
    pub(super) fn oc_mix_rgba(px: *mut u8, bytes: usize, other: *const u8, t: f32);
    pub(super) fn oc_mask_rgb(px: *mut u8, bytes: usize, other: *const u8, weights: *const f32);
    pub(super) fn oc_mask_gain(px: *mut u8, bytes: usize, weights: *const f32);
    pub(super) fn oc_trail(px: *mut u8, bytes: usize, other: *const u8, t: f32);
    pub(super) fn oc_bloom(px: *mut u8, bytes: usize, other: *const u8, t: f32);
    pub(super) fn oc_shine(px: *mut u8, bytes: usize, other: *const u8, t: f32);
}

global_asm!(include_str!("screen.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_pack_rgb(src: *const u8, dst: *mut u8, bytes: usize, bgra: u32);
    pub(super) fn oc_unpack_rgb(src: *const u8, dst: *mut u8, bytes: usize, bgra: u32);
    pub(super) fn oc_lens(src: *const u8, dst: *mut u8, bytes: usize);
    pub(super) fn oc_reduce(src: *const u8, dst: *mut u8, bytes: usize, step: usize);
    pub(super) fn oc_same_bgra(src: *const u8, previous: *const u8, bytes: usize) -> u32;
}

global_asm!(include_str!("reverse.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_reverse(src: *const u8, dst_end: *mut u8, bytes: usize);
    pub(super) fn oc_reverse_bgra(src: *const u8, dst_end: *mut u8, bytes: usize);
}

// 인라인 어셈블리에는 바꾸는 레지스터를 모두 알려 Windows 호출 규약에 맞게 컴파일러가 보관한다.
#[target_feature(enable = "avx2")]
pub(super) unsafe fn transpose_tiles<const BGRA: bool>(
    src: &[u8],
    dst: &mut [u8],
    (w, h): (usize, usize),
    (pitch, stride): (usize, usize),
    (flip_y, flip_x): (bool, bool),
) {
    const ORDER: [u8; 16] = [2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15];
    let read = pitch as isize * if flip_y { -1 } else { 1 };
    let write = stride as isize * if flip_x { -1 } else { 1 };
    for y in (0..h / 8 * 8).step_by(8) {
        let sy = if flip_y { h - 1 - y } else { y };
        for x in (0..w / 8 * 8).step_by(8) {
            let dy = if flip_x { w - 1 - x } else { x };
            // 양쪽 모두 온전한 8줄이 있다. 뒤집을 때는 마지막 줄부터 거꾸로 8줄이다.
            unsafe {
                std::arch::asm!(
                    include_str!("transpose.s"),
                    bgra = const BGRA as usize, in("r11") ORDER.as_ptr(),
                    in("rcx") src.as_ptr().add(sy * pitch + x * 4), in("rdx") read,
                    in("r8") dst.as_mut_ptr().add(dy * stride + y * 4), in("r9") write, out("r10") _,
                    out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
                    out("ymm4") _, out("ymm5") _, out("ymm6") _, out("ymm7") _,
                    out("ymm8") _, out("ymm9") _, out("ymm10") _, out("ymm11") _,
                    options(nostack, preserves_flags),
                );
            }
        }
    }
}

#[target_feature(enable = "avx2")]
pub(super) unsafe fn median_row(above: &[u8], row: &[u8], below: &[u8], dst: &mut [u8], bytes: usize) {
    // 매번 32바이트와 양옆의 4바이트를 읽고 가운데 32바이트를 쓴다.
    unsafe {
        std::arch::asm!(
            include_str!("median.s"),
            inout("rcx") above.as_ptr() => _, inout("rdx") row.as_ptr() => _,
            inout("r8") below.as_ptr() => _, inout("r9") dst.as_mut_ptr() => _, inout("rax") bytes => _,
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
            out("ymm4") _, out("ymm5") _, out("ymm6") _, out("ymm7") _,
            out("ymm8") _, out("ymm9") _, out("ymm10") _, out("ymm11") _,
            options(raw, nostack),
        );
    }
}

#[target_feature(enable = "avx2")]
pub(super) unsafe fn blur_vertical(src: &[u8], dst: &mut [u8], sums: &mut [u16], pitch: usize, radius: usize) {
    let n = (2 * radius + 1) as u16;
    let reciprocal = 65536 / u32::from(n);
    let h = src.len() / pitch;
    let line = |y: usize| &src[y * pitch..(y + 1) * pitch];
    let sums = &mut sums[..pitch];
    for (s, &x) in sums.iter_mut().zip(line(0)) {
        *s = u16::from(x) * (radius + 1) as u16;
    }
    for i in 1..=radius {
        for (s, &x) in sums.iter_mut().zip(line(i.min(h - 1))) {
            *s += u16::from(x);
        }
    }
    let bytes = pitch / 16 * 16;
    for (y, row) in dst.chunks_exact_mut(pitch).enumerate() {
        let add = line((y + radius + 1).min(h - 1));
        let sub = line(y.saturating_sub(radius));
        // 호출자가 가로·세로 모두 8 이상인지 확인했다. 줄마다 16바이트씩 읽고 쓰고 합은 16칸씩 쓴다.
        unsafe {
            std::arch::asm!(
                include_str!("blur.s"),
                inout("rcx") sums.as_mut_ptr() => _, inout("rdx") add.as_ptr() => _,
                inout("r8") sub.as_ptr() => _, inout("r9") row.as_mut_ptr() => _,
                inout("rax") bytes => _, in("r10") u32::from(n), in("r11") reciprocal,
                out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _, out("ymm4") _, out("ymm5") _,
                options(raw, nostack),
            );
        }
        for i in bytes..pitch {
            row[i] = (sums[i] / n) as u8;
            sums[i] = sums[i] - u16::from(sub[i]) + u16::from(add[i]);
        }
    }
}

global_asm!(include_str!("scan.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_smooth(a: *const u8, b: *const u8, c: *const u8, dst: *mut u8, bytes: usize);
    pub(super) fn oc_spread(src: *const u8, dst: *mut u8, bytes: usize);
    pub(super) fn oc_sum_all(src: *const u8, bytes: usize, out: *mut u32);
    pub(super) fn oc_cell_all(src: *const u8, bytes: usize, out: *mut u32, h: usize, pitch: usize);
    pub(super) fn oc_cell_alpha(src: *const u8, bytes: usize, out: *mut u32, h: usize, pitch: usize);
    pub(super) fn oc_sum_visible(src: *const u8, bytes: usize, out: *mut u32);
    pub(super) fn oc_sum_alpha(src: *const u8, bytes: usize, out: *mut u32);
    pub(super) fn oc_chroma(px: *mut u8, bytes: usize, key: u32, radius: f32, replace: u32);
    pub(super) fn oc_key_mask(px: *const u8, bytes: usize, key: u32, radius: f32, mask: *mut u8);
    pub(super) fn oc_hdr(src: *const u8, dst: *mut u8, bytes: usize, lut: *const u8);
    pub(super) fn oc_reverse_hdr(src: *const u8, dst_end: *mut u8, bytes: usize, lut: *const u8);
}

global_asm!(include_str!("tone.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_saturation(px: *mut u8, bytes: usize, saturation: f32);
    pub(super) fn oc_sepia(px: *mut u8, bytes: usize, amount: f32);
    pub(super) fn oc_duotone(px: *mut u8, bytes: usize, dark: u32, light: u32);
}

global_asm!(include_str!("palette.s"), options(raw));

unsafe extern "win64" {
    pub(super) fn oc_nearest(blocks: *const u32, count: usize, grb: u64, start4: u32) -> u32;
    pub(super) fn oc_nearest_table(rb: *const u32, row: *const i32, count: usize, query: u32) -> u32;
    pub(super) fn oc_gif_edges(px: *const [u8; 4]) -> u64;
    pub(super) fn oc_rgba_nearest(blocks: *const [u32; 24], count: usize, color: u64) -> u32;
}

/// 한 칸의 입력 채널을 한 번 읽어 서로 이웃한 세 칸에 반영한다.
#[target_feature(enable = "avx2")]
pub(super) unsafe fn conv_three_inner<const C: usize>(dst: &mut [f32], src: &[f32], kernel: &[f32], n: usize) {
    unsafe {
        std::arch::asm!(
            include_str!("conv_three.s"),
            width = const C, stride = const (if C == 32 { 64 } else { 32 }) * C * 4,
            inout("rcx") dst.as_mut_ptr() => _, inout("rdx") src.as_ptr() => _,
            in("r8") kernel.as_ptr(), inout("r9") n => _, out("r10") _,
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _, out("ymm4") _,
            out("ymm5") _, out("ymm6") _, out("ymm7") _, out("ymm8") _, out("ymm9") _,
            out("ymm10") _, out("ymm11") _, out("ymm12") _, out("ymm13") _,
            options(nostack),
        );
    }
}

/// 첫 층의 출력 64개를 레지스터에 두고 입력 위치별로 같은 순서로 누적한다.
#[target_feature(enable = "avx2")]
pub(super) unsafe fn conv64(acc: &mut [f32], src: &[f32], weights: &[f32]) {
    unsafe {
        std::arch::asm!(
            include_str!("conv64.s"),
            in("rcx") acc.as_mut_ptr(), inout("rdx") src.as_ptr() => _,
            inout("r8") weights.as_ptr() => _, inout("r9") src.len() => _,
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _, out("ymm4") _,
            out("ymm5") _, out("ymm6") _, out("ymm7") _, out("ymm8") _, out("ymm9") _,
            options(raw, nostack),
        );
    }
}

#[target_feature(enable = "avx2")]
pub(super) unsafe fn restore_line(px: &mut [u8], light: &[f32]) {
    const K: [f32; 12] = [255., 0.299, 0.587, 0.114, 0.713, 0.564, 1.403, 0.714, 0.344, 1.773, 1., 0.5];
    unsafe {
        std::arch::asm!(
            include_str!("restore.s"),
            inout("rcx") px.as_mut_ptr() => _, inout("rdx") light.as_ptr() => _,
            inout("r8") light.len() => _, in("r9") K.as_ptr(),
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _, out("ymm4") _,
            out("ymm5") _, out("ymm6") _, out("ymm7") _, out("ymm8") _, out("ymm9") _,
            out("ymm10") _, out("ymm11") _,
            options(raw, nostack),
        );
    }
}

/// 회전할 때 이웃 네 곳과 섞는 비율을 구한다. 전부 그림 밖이면 합성을 건너뛴다.
#[target_feature(enable = "avx2")]
pub(super) unsafe fn rotation_points(
    x: i32,
    params: &[f32; 9],
    src: &[[u8; 4]],
    out: &mut [super::scale::Quad],
) -> bool {
    let valid: u32;
    const STEPS: [i32; 8] = [0, 1, 2, 3, 4, 5, 6, 7];
    unsafe {
        std::arch::asm!(
            include_str!("rotation.s"),
            inout("ecx") x => _, in("rdx") params.as_ptr(), inout("r8") out.as_mut_ptr() => _, in("r9") src.as_ptr(),
            in("r10") STEPS.as_ptr(), inout("r11") out.len() => _, out("eax") valid,
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _, out("ymm4") _,
            out("ymm5") _, out("ymm6") _, out("ymm7") _, out("ymm8") _, out("ymm9") _, out("ymm10") _,
            out("ymm11") _, out("ymm12") _, out("ymm13") _, out("ymm14") _, out("ymm15") _,
            options(raw, nostack),
        );
    }
    valid != 0
}

#[target_feature(enable = "avx2")]
pub(super) unsafe fn shade_line<const MODE: u32>(
    px: &mut [u8],
    other: Option<&[u8]>,
    dx2: &[f32],
    dy2: f32,
    radius: f32,
    strength: f32,
) {
    let params = [dy2, radius, strength, 1., 0.35, 0.65, 3., 0.5];
    unsafe {
        std::arch::asm!(
            include_str!("shade.s"),
            mode = const MODE, in("r11") params.as_ptr(), out("eax") _,
            inout("rcx") px.as_mut_ptr() => _, inout("rdx") dx2.as_ptr() => _,
            inout("r8") dx2.len() => _, inout("r9") other.map_or(std::ptr::null(), <[u8]>::as_ptr) => _,
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _, out("ymm4") _,
            out("ymm5") _, out("ymm6") _, out("ymm7") _, out("ymm8") _, out("ymm9") _,
            out("ymm10") _, out("ymm11") _, out("ymm12") _, out("ymm13") _, out("ymm14") _, out("ymm15") _,
            options(nostack),
        );
    }
}
