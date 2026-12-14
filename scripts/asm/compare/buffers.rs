// 두 버전의 capture.rs와 audio.rs에서 장치와 분리한 함수 바로 뒤에 붙인다.
pub fn screen(
    input: &[u8],
    (mw, mh): (usize, usize),
    turn: u8,
    padded: bool,
    hdr: bool,
    cropped: bool,
) -> Vec<u8> {
    let (w, h) = if turn % 2 == 1 { (mh, mw) } else { (mw, mh) };
    let bpp = if hdr { 8 } else { 4 };
    let pitch = w * bpp + if padded { 32 } else { 0 };
    let tex = Texture {
        px: &input[3..3 + pitch * h],
        pitch,
        w,
        h,
        bpp,
        hdr,
    };
    let (x, y) = if cropped { (mw / 5, mh / 7) } else { (0, 0) };
    let size = (mw - x - x / 3, mh - y - y / 2);
    let stride = size.0 + 7;
    let mut out = vec![0x31; stride * (size.1 + 4) * 4];
    clear_canvas_black(&mut out);
    copy_part(&tex, turn, (mw, mh), (x, y), size, &mut out, stride, (3, 2)).unwrap();
    out
}

pub fn audio(input: &[u8], sample: usize, channels: usize) -> Vec<u8> {
    let sample = [Sample::F32, Sample::I16, Sample::I24, Sample::I32][sample];
    let format = Format {
        sample,
        channels,
        rate: 48000,
    };
    let mut out = vec![0, 1, 2, 3];
    if format.is_stereo16() {
        out.extend_from_slice(&input[..input.len() / 4 * 4]);
    } else {
        to_stereo16(&format, input, &mut out);
    }
    out
}
