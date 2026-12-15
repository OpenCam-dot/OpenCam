use super::prefix;

#[derive(Clone, Copy)]
pub enum Weight {
    All,
    Visible,
    Alpha,
}

/// 모자이크와 아스키 아트의 한 칸은 최대 200×200이다. 줄 사이의 여백은 더하지 않는다.
pub fn cell_sum(px: &[u8], pitch: usize, w: usize, h: usize, weight: Weight) -> [u64; 4] {
    assert!((1..=200).contains(&w) && (1..=200).contains(&h) && w * 4 <= pitch);
    let last = (h - 1).checked_mul(pitch).and_then(|v| v.checked_add(w * 4)).unwrap();
    assert!(last <= px.len());
    avx2!({
        if !matches!(weight, Weight::Visible) {
            let total = if matches!(weight, Weight::All) { super::x64::oc_cell_all } else { super::x64::oc_cell_alpha };
            let mut out = [0u32; 4];
            // 마지막 줄 끝까지 읽을 수 있고, 각 채널은 200 × 200 × 255² 이하다.
            unsafe { total(px.as_ptr(), w * 4, out.as_mut_ptr(), h, pitch) };
            return out.map(u64::from);
        }
    });
    let mut result = [0; 4];
    for row in px[..last].chunks(pitch) {
        for (s, v) in result.iter_mut().zip(sum(&row[..w * 4], weight)) {
            *s += v;
        }
    }
    result
}

/// 채널별 가중합과 가중치 합. 아스키 아트는 전부, 화이트밸런스는 보이는 픽셀만,
/// 모자이크는 픽셀마다 불투명도만큼 더한다.
pub fn sum(px: &[u8], weight: Weight) -> [u64; 4] {
    let n = prefix::<8>(px.len());
    let mut totals = [0u64; 4];
    avx2!({
        for chunk in px[..n].chunks(65536 * 4) {
            let mut out = [0u32; 4];
            // chunk는 8바이트의 배수다. 채널별 합은 65536 × 255 × 255 이하다.
            unsafe {
                use super::x64::*;
                let total = match weight {
                    Weight::All => oc_sum_all,
                    Weight::Visible => oc_sum_visible,
                    Weight::Alpha => oc_sum_alpha,
                };
                total(chunk.as_ptr(), chunk.len(), out.as_mut_ptr());
            }
            for (d, s) in totals.iter_mut().zip(out) {
                *d += u64::from(s);
            }
        }
    });
    for p in px[n..].chunks_exact(4) {
        let k = match weight {
            Weight::All => 1,
            Weight::Visible => u64::from(p[3] != 0),
            Weight::Alpha => u64::from(p[3]),
        };
        for c in 0..3 {
            totals[c] += u64::from(p[c]) * k;
        }
        totals[3] += k;
    }
    totals
}

#[inline]
pub fn key_distance(p: &[u8], key: [u8; 3]) -> f32 {
    let d: f32 = (0..3).map(|c| (p[c] as f32 - key[c] as f32).powi(2)).sum();
    d.sqrt()
}

/// 연결된 색을 찾기 전에 각 칸의 색을 한 번만 검사한다.
pub fn key_mask(px: &[u8], key: [u8; 3], radius: f32) -> Vec<u8> {
    let mut mask = vec![0; px.len() / 4];
    let n = prefix::<8>(mask.len());
    avx2!({
        if n > 0 {
            let [r, g, b] = key;
            let packed = u32::from_le_bytes([r, g, b, 0]);
            // 입력 32바이트마다 판정 여덟 개를 쓴다. 끝부분은 아래에서 따로 계산한다.
            unsafe { super::x64::oc_key_mask(px.as_ptr(), n * 4, packed, radius, mask.as_mut_ptr()) };
        }
    });
    for (m, p) in mask[n..].iter_mut().zip(px[n * 4..].as_chunks::<4>().0) {
        *m = if key_distance(p, key) <= radius { 255 } else { 0 };
    }
    mask
}

/// 배경을 지울 때는 색을 남기고 알파만 0으로 바꾼다.
pub fn chroma(px: &mut [u8], key: [u8; 3], radius: f32, replace: Option<[u8; 3]>) {
    let n = prefix::<32>(px.len());
    avx2!({
        if n > 0 {
            let [r, g, b] = key;
            let key = u32::from_le_bytes([r, g, b, 0]);
            let color = replace.map_or(0, |[r, g, b]| u32::from_le_bytes([r, g, b, 255]));
            // 입력과 출력 모두 같은 n바이트다. 대체색의 알파는 항상 255라서 0과 구별된다.
            unsafe { super::x64::oc_chroma(px.as_mut_ptr(), n, key, radius, color) };
        }
    });
    for p in px[n..].chunks_exact_mut(4) {
        if key_distance(p, key) <= radius {
            if let Some(c) = replace {
                p[..3].copy_from_slice(&c);
                p[3] = 255;
            } else {
                p[3] = 0;
            }
        }
    }
}

pub fn hdr(src: &[u8], dst: &mut [u8], lut: &[u8; 65536]) {
    let n = prefix::<4>((src.len() / 8).min(dst.len() / 4));
    avx2!({
        if n > 0 {
            // 입력 8바이트가 출력 4바이트에 대응한다. 16비트 인덱스 전체가 표 안에 든다.
            unsafe { super::x64::oc_hdr(src.as_ptr(), dst.as_mut_ptr(), 8 * n, lut.as_ptr()) };
        }
    });
    for (s, d) in src[8 * n..].chunks_exact(8).zip(dst[4 * n..].chunks_exact_mut(4)) {
        for c in 0..3 {
            d[c] = lut[u16::from_le_bytes([s[2 * c], s[2 * c + 1]]) as usize];
        }
        d[3] = 255;
    }
}
