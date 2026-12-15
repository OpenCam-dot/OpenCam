//! 프레임 한 장. 메모리를 아끼려고 RGBA 픽셀을 LZ4로 압축해서 들고 있다.
//! (1080p 프레임 하나가 8MB인데, 화면 녹화 내용은 보통 10~30배 줄어든다)

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// 녹화 한 번 동안 캡처, 현재 화면 저장, MP4 전송이 공유하는 픽셀 형식.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureFormat {
    Rgba,
    Rgb24,
}

impl CaptureFormat {
    pub fn for_mp4(direct_only: bool) -> Self {
        if direct_only { Self::Rgb24 } else { Self::Rgba }
    }

    pub fn bytes(self) -> usize {
        match self {
            Self::Rgba => 4,
            Self::Rgb24 => 3,
        }
    }

    /// 현재 화면을 요청할 때만 PNG용 알파를 채운다.
    pub fn snapshot(self, pixels: Arc<Vec<u8>>) -> Arc<Vec<u8>> {
        if self == Self::Rgba {
            return pixels;
        }
        let n = pixels.len() / 3;
        let mut rgba = vec![0; n * 4];
        crate::simd::unpack_rgb(&pixels[..n * 3], &mut rgba, false);
        Arc::new(rgba)
    }
}

// 불러올 한 장은 image 크레이트의 기본 메모리 한도와 같은 512MiB까지 허용한다.
pub(crate) const MAX_FRAME_BYTES: usize = 512 * 1024 * 1024;

/// RGBA 버퍼 크기. 계산 중 정수 범위를 넘으면 None을 돌려준다.
pub fn rgba_len(width: u32, height: u32) -> Option<usize> {
    usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?.checked_mul(4)
}

/// 프레임 압축 파일의 첫 네 바이트에 원본 크기가 들어간다. 4GiB부터는 0으로 돌아간다.
pub fn packable_len(width: u32, height: u32) -> Option<usize> {
    rgba_len(width, height).filter(|&n| n != 0 && n <= u32::MAX as usize)
}

/// 큰 그림은 동시에 처리하는 수를 줄인다. 한 장이 한도보다 크면 한 번에 한 장씩 처리한다.
pub fn min_chunk_len(count: usize, frame_bytes: usize) -> usize {
    let parallel = (MAX_FRAME_BYTES / frame_bytes.max(1)).max(1);
    count.div_ceil(parallel).max(1)
}

/// 불러올 RGBA 버퍼 크기. 빈 그림이나 메모리 한도를 넘는 그림은 받지 않는다.
pub fn import_rgba_len(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 {
        return None;
    }
    let len = rgba_len(width, height)?;
    (len <= MAX_FRAME_BYTES).then_some(len)
}

/// 화면에 보여줄 때 쓰는 고유 번호. 픽셀이 바뀌면 새 번호를 받는다(브라우저 캐시용).
pub fn new_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// 프레임에 입힌 효과 종류 (효과 기록 타임라인용). 비트마다 한 종류.
/// 효과는 픽셀에 바로 박히므로 이건 "여기에 입혔다"는 이름표일 뿐이다. 프레임과 같이 다녀서
/// 지우기·옮기기·복사·되돌리기를 해도 저절로 맞는다.
pub mod tag {
    pub const FILTER: u8 = 1;
    pub const DRAW: u8 = 2;
    pub const INSERT: u8 = 4;
    pub const TRANSITION: u8 = 8;
    pub const ZOOM: u8 = 16;
}

#[derive(Clone)]
pub struct Frame {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    /// 이 프레임을 보여주는 시간(ms)
    pub delay_ms: u32,
    /// 입힌 효과 종류 (`tag`의 비트를 합친 것)
    pub tags: u8,
    /// 픽셀 버퍼의 번호. 같은 그림을 함께 쓰는 프레임(시간만 바꾼 복사본, 복제, 빈 영상)은 번호가 같다.
    /// 작업 자동 저장이 같은 그림을 파일 하나로만 쓰는 데 쓴다.
    pixels: u64,
    packed: Arc<Vec<u8>>,
}

impl Frame {
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8], delay_ms: u32) -> Self {
        debug_assert_eq!(rgba_len(width, height), Some(rgba.len()), "프레임 크기와 픽셀 데이터가 맞지 않습니다");
        Frame {
            id: new_id(),
            width,
            height,
            delay_ms,
            tags: 0,
            pixels: new_id(),
            packed: Arc::new(lz4_flex::compress_prepend_size(rgba)),
        }
    }

    pub fn rgba(&self) -> Vec<u8> {
        lz4_flex::decompress_size_prepended(&self.packed).expect("frame data is corrupted")
    }

    /// 동영상 저장 중 같은 크기의 다음 그림은 이미 확보한 메모리에 푼다.
    pub fn decode_into(&self, out: &mut Vec<u8>) {
        let size = rgba_len(self.width, self.height).expect("프레임 크기가 잘못됐습니다");
        out.resize(size, 0);
        let n = lz4_flex::block::decompress_into(&self.packed[4..], out).expect("프레임이 손상됐습니다");
        assert_eq!(n, size);
    }

    /// 픽셀은 그대로 두고 시간만 바꾼 복사본
    pub fn with_delay(&self, delay_ms: u32) -> Self {
        Frame { delay_ms, ..self.clone() }
    }

    /// 같은 픽셀을 다른 프레임으로 복제(붙여넣기·yoyo용). id만 새로 받는다.
    pub fn duplicate(&self) -> Self {
        Frame { id: new_id(), ..self.clone() }
    }

    /// 작업 자동 저장 파일에서 읽은 압축 픽셀로 만든다. 깨진 데이터면 None (나중에 풀다가 꺼지지 않게 미리 풀어 본다).
    pub fn from_packed(width: u32, height: u32, delay_ms: u32, tags: u8, packed: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let len = rgba_len(width, height)?;
        let stored_len = u32::from_le_bytes(packed.get(..4)?.try_into().ok()?) as usize;
        if stored_len != len {
            return None;
        }
        let px = lz4_flex::decompress_size_prepended(&packed).ok()?;
        (px.len() == len).then(|| Frame { id: new_id(), width, height, delay_ms, tags, pixels: new_id(), packed: Arc::new(packed) })
    }

    /// 픽셀 버퍼의 번호 (같은 그림을 함께 쓰는 프레임은 같다)
    pub fn pixels_id(&self) -> u64 {
        self.pixels
    }

    /// 압축된 픽셀 (작업 자동 저장용)
    pub fn packed(&self) -> &[u8] {
        &self.packed
    }

    pub fn packed_bytes(&self) -> usize {
        self.packed.len()
    }

    /// 픽셀 버퍼가 같은지 알아보는 값. 시간만 바꾼 복사본·되돌리기 기록은 같은 버퍼를 함께 쓴다.
    pub fn packed_key(&self) -> usize {
        Arc::as_ptr(&self.packed) as usize
    }

    /// 픽셀을 바꾼 새 프레임 (시간·효과 이름표는 유지)
    pub fn map_pixels(&self, f: impl FnOnce(u32, u32, Vec<u8>) -> (u32, u32, Vec<u8>)) -> Self {
        let (w, h, px) = f(self.width, self.height, self.rgba());
        self.with_pixels(w, h, &px)
    }

    /// 픽셀만 새것으로 바꾼 프레임 (시간·효과 이름표는 유지)
    pub fn with_pixels(&self, width: u32, height: u32, rgba: &[u8]) -> Self {
        Frame { tags: self.tags, ..Frame::from_rgba(width, height, rgba, self.delay_ms) }
    }

    /// 효과 이름표를 더한 복사본 (픽셀은 함께 쓴다)
    pub fn tagged(&self, tags: u8) -> Self {
        Frame { tags: self.tags | tags, ..self.clone() }
    }

    /// 이미 계산한 결과 프레임과 같은 압축 픽셀을 함께 쓰면서, 이 프레임의 시간·이름표만 유지한다
    pub fn share_pixels_from(&self, src: &Frame) -> Self {
        Frame {
            id: new_id(),
            width: src.width,
            height: src.height,
            delay_ms: self.delay_ms,
            tags: self.tags,
            pixels: src.pixels,
            packed: src.packed.clone(),
        }
    }

    /// 다른 프레임을 지우며 그 시간과 효과 이름표를 이 프레임이 물려받은 복사본 (합치기·속도 지키며 지우기).
    /// 한 프레임 시간은 u32(ms)라서 넘치면(약 49.7일) 가장 긴 값으로 둔다.
    pub fn absorb(&self, other: &Frame) -> Self {
        let total = u64::from(self.delay_ms) + u64::from(other.delay_ms);
        Frame { delay_ms: u32::try_from(total).unwrap_or(u32::MAX), tags: self.tags | other.tags, ..self.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_size_is_checked_without_import_limits() {
        assert_eq!(rgba_len(1920, 1080), Some(1920 * 1080 * 4));
        assert_eq!(rgba_len(0, 1), Some(0));
        assert_eq!(rgba_len(1, 0), Some(0));
        assert_eq!(rgba_len(u32::MAX, u32::MAX), None);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(rgba_len(65535, 65535), Some(65535usize * 65535 * 4));
        #[cfg(target_pointer_width = "32")]
        assert_eq!(rgba_len(65535, 65535), None);
    }

    #[test]
    fn packed_frames_must_fit_in_the_length_field() {
        assert_eq!(packable_len(32_768, 32_768), None);
        assert_eq!(packable_len(32_768, 32_767), Some(32_768 * 32_767 * 4));
        assert_eq!(packable_len(0, 1), None);
        assert_eq!(packable_len(u32::MAX, u32::MAX), None);
        assert_eq!(min_chunk_len(15, 1024), 1);
        assert_eq!(min_chunk_len(15, MAX_FRAME_BYTES / 2), 8);
        assert_eq!(min_chunk_len(15, MAX_FRAME_BYTES * 2), 15);
    }

    #[test]
    fn import_rgba_size_limits() {
        assert_eq!(import_rgba_len(1920, 1080), Some(1920 * 1080 * 4));
        assert_eq!(import_rgba_len(7680, 4320), Some(7680 * 4320 * 4));
        assert_eq!(import_rgba_len(16384, 8192), Some(MAX_FRAME_BYTES));
        assert_eq!(import_rgba_len(65535, 1), Some(65535 * 4));
        for (w, h) in [(16384, 8193), (32768, 32768), (65535, 65535), (u32::MAX, u32::MAX), (0, 1), (1, 0), (0, 0)] {
            assert_eq!(import_rgba_len(w, h), None, "{w}×{h}");
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "프레임 크기와 픽셀 데이터가 맞지 않습니다")]
    fn mismatched_rgba_is_rejected() {
        Frame::from_rgba(1, 1, &[0; 3], 100);
    }

    #[test]
    fn packed_size_is_checked_before_unpacking() {
        let frame = Frame::from_rgba(1, 1, &[1, 2, 3, 255], 100);
        assert_eq!(Frame::from_packed(1, 1, 100, 0, frame.packed().to_vec()).unwrap().rgba(), [1, 2, 3, 255]);
        assert!(Frame::from_packed(65535, 65535, 100, 0, vec![]).is_none());
        assert!(Frame::from_packed(1, 1, 100, 0, u32::MAX.to_le_bytes().to_vec()).is_none());
        assert!(Frame::from_packed(0, 1, 100, 0, lz4_flex::compress_prepend_size(&[])).is_none());
    }

    #[test]
    fn wide_frame_can_be_created_and_recovered() {
        let px = [1, 2, 3, 255].repeat(65535);
        let frame = Frame::from_rgba(65535, 1, &px, 100);
        let recovered = Frame::from_packed(65535, 1, 100, 0, frame.packed().to_vec()).unwrap();
        assert_eq!(recovered.rgba(), px);
    }
}
