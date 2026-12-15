//! 픽셀·소리 계산. 원본과 출력이 겹치지 않는지, 몇 바이트까지 읽을 수 있는지는 여기서 정한다.
//! x64 어셈블리는 Windows 호출 규약을 쓴다. 같은 코드를 Linux에서도 직접 시험한다.
//! 지원하지 않는 CPU와 한 묶음이 안 되는 나머지에는 Rust 계산을 쓴다.

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux"), not(feature = "force-rust")))]
mod x64;

macro_rules! avx2 {
    ($body:block) => {
        #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux"), not(feature = "force-rust")))]
        if std::is_x86_feature_detected!("avx2") $body
    };
}

/// 어셈블리에 맡길 수 있는 온전한 묶음의 길이. Rust로만 계산할 때는 0이다.
#[inline]
fn prefix<const BLOCK: usize>(_len: usize) -> usize {
    avx2!({
        return _len / BLOCK * BLOCK;
    });
    0
}

mod alpha;
pub use alpha::{flatten, has_alpha, over, overlay, premultiply, rgb_on_white, unpremultiply};

mod scale;
pub use scale::{rotate_overlay, scale_overlay};

mod color;
pub use color::{Tone, fill, glyph_row, grayscale, invert, luma, luminance, table, tone};

pub(crate) mod compare;
pub use compare::{changed_pixels, equal, gif_update, sampled_changes, visible_span};

mod compute;
pub use compute::{accumulate, conv_three, pcm_blocks, pcm16, restore_color, stereo16};

mod mix;
pub use mix::{Mix, mask_rgb, mix};

mod shade;
pub use shade::{Shade, corner_rows, shade_row};

mod geometry;
pub use geometry::{reverse, transpose};

mod screen;
pub use screen::{lens_row, pack_rgb, reduce_pixels, rotated_screen, same_bgra, unpack_rgb};

mod neighbors;
pub use neighbors::{blur, median, outline, smooth_row, spread_row};

mod scan;
pub use scan::{Weight, cell_sum, chroma, hdr, key_mask, sum};

mod palette;
pub use palette::{Palette, gif_edges, palette_map, prefer_gif_edges};

#[cfg(test)]
mod tests;
