//! GIF와 APNG의 색 묶기와 팔레트 검색.

/// 이웃한 64쌍 중 색이 달라진 곳을 표시한다. 마지막 묶음은 프레임 끝도 표시한다.
fn edge_bits(px: &[[u8; 4]]) -> u64 {
    avx2!({
        if px.len() >= 65 {
            // 처음 64칸과 한 칸씩 옮긴 64칸을 비교한다. 마지막 읽기는 65번째 픽셀까지다.
            return unsafe { super::x64::oc_gif_edges(px.as_ptr()) };
        }
    });
    let mut bits = if (1..=64).contains(&px.len()) { 1 << (px.len() - 1) } else { 0 };
    for (i, pair) in px.windows(2).take(64).enumerate() {
        if pair[0] != pair[1] && (pair[0][3] | pair[1][3]) != 0 {
            bits |= 1 << i;
        }
    }
    bits
}

/// 짧은 구간이 많으면 직접 찾는 쪽이 빠르다. 여덟 곳에서 평균 다섯 칸 이상 이어지는지 살핀다.
pub fn prefer_gif_edges(px: &[[u8; 4]]) -> bool {
    if super::prefix::<256>(px.len()) == 0 {
        return false;
    }
    let step = (px.len() - 65) / 7;
    let mut changes = 0;
    for k in 0..8 {
        changes += edge_bits(&px[k * step..]).count_ones();
        if changes > 8 * 64 / 5 {
            return false;
        }
    }
    true
}

/// 같은 색 구간마다 끝 다음 위치를 돌려준다. 긴 구간도 표시용 정수 하나만 쓴다.
pub fn gif_edges(px: &[[u8; 4]]) -> impl Iterator<Item = usize> + '_ {
    let mut start = 0;
    let mut bits = 0u64;
    std::iter::from_fn(move || {
        while bits == 0 {
            if start >= px.len() {
                return None;
            }
            bits = edge_bits(&px[start..]);
            start += 64;
        }
        let end = start - 64 + bits.trailing_zeros() as usize + 1;
        bits &= bits - 1;
        Some(end)
    })
}

/// APNG는 투명도 차이에 가중치 2를 주고, 거리가 같으면 앞에 있는 색을 고른다.
pub fn palette_map(from: &[[u8; 4]], to: &[[u8; 4]]) -> [u8; 256] {
    let mut result = [0; 256];
    avx2!({
        if (8..=256).contains(&to.len()) && from.len() >= 8 {
            let mut blocks = [[0u32; 24]; 32];
            for (k, group) in to.chunks(8).enumerate() {
                let block = &mut blocks[k];
                // 마지막 묶음에서 모자란 칸은 어떤 거리보다도 큰 값으로 표시한다.
                block[16..].fill(u32::MAX);
                for (i, &[r, g, b, a]) in group.iter().enumerate() {
                    block[i] = u32::from(r) | (u32::from(g) << 16);
                    block[i + 8] = u32::from(b) | (u32::from(a) << 16);
                    block[i + 16] = (8 * k + i) as u32;
                }
            }
            for (d, &c) in result.iter_mut().zip(from) {
                let key = c.into_iter().rev().fold(0u64, |v, n| (v << 16) | u64::from(n));
                // 색 8개당 96바이트가 준비되어 있고, 묶음 수는 1~32다.
                *d = unsafe { super::x64::oc_rgba_nearest(blocks.as_ptr(), to.len().div_ceil(8), key) } as u8;
            }
            return result;
        }
    });
    for (d, c) in result.iter_mut().zip(from) {
        let dist = |t: &[u8; 4]| {
            let delta = |i: usize| (i32::from(c[i]) - i32::from(t[i])).pow(2);
            delta(0) + delta(1) + delta(2) + delta(3) * 2
        };
        *d = to.iter().enumerate().min_by_key(|(_, t)| dist(t)).map_or(0, |(k, _)| k as u8);
    }
    result
}

/// GIF는 거리가 같으면 원래 초록 순 탐색에서 먼저 만나는 색이 이긴다.
pub struct Palette {
    by_g: Vec<(i32, i32, i32, u8)>,
    starts: [u16; 256],
    blocks: Vec<[u32; 24]>,
    rb: Vec<u32>,
    terms: Vec<i32>,
}

impl Palette {
    /// 입력은 빨강·초록·파랑·팔레트 번호 순서다. 투명 색은 미리 뺀다.
    pub fn new(colors: impl IntoIterator<Item = [u8; 4]>) -> Self {
        let mut by_g: Vec<_> =
            colors.into_iter().map(|[r, g, b, i]| (i32::from(g), i32::from(r), i32::from(b), i)).collect();
        assert!(by_g.len() <= 256);
        by_g.sort_unstable();
        let mut starts = [0; 256];
        let mut j = 0;
        for (g, start) in starts.iter_mut().enumerate() {
            while j < by_g.len() && by_g[j].0 < g as i32 {
                j += 1;
            }
            *start = j as u16;
        }
        let mut search = Self { by_g, starts, blocks: Vec::new(), rb: Vec::new(), terms: Vec::new() };
        if super::prefix::<8>(search.by_g.len()) > 0 {
            for (base, colors) in search.by_g.chunks(8).enumerate() {
                let mut block = [0u32; 24];
                // 남는 칸은 네 번째 성분에 512를 넣는다. 512²은 RGB 최대 거리 3×255²보다 크다.
                block[8..16].fill(512 << 16);
                for (k, &(g, r, b, _)) in colors.iter().enumerate() {
                    block[k] = g as u32 | ((r as u32) << 16);
                    block[8 + k] = b as u32;
                    block[16 + k] = 4 * (base * 8 + k) as u32 + 1;
                }
                search.blocks.push(block);
            }
        }
        search
    }

    /// 같은 표를 충분히 많이 쓸 때만 최대 256KiB의 계산표를 만든다.
    pub fn prepare(&mut self, queries: usize) {
        if self.blocks.is_empty() || self.by_g.len() < 32 || queries < 4096 || !self.terms.is_empty() {
            return;
        }
        let n = self.by_g.len().next_multiple_of(32);
        // 남는 칸의 곱은 0이고 비교 값은 가장 커서 선택되지 않는다.
        self.rb.resize(n, 0);
        self.terms.resize(n * 256, i32::MAX);
        for (i, &(_, r, b, _)) in self.by_g.iter().enumerate() {
            self.rb[i] = r as u32 | ((b as u32) << 16);
        }
        for (g, row) in self.terms.chunks_exact_mut(n).enumerate() {
            let start = i32::from(self.starts[g]);
            for (i, &(cg, r, b, _)) in self.by_g.iter().enumerate() {
                // 거리 제곱에서 찾을 색의 빨강²과 파랑²은 모든 후보에 같아서 생략한다.
                // 나머지는 음수도 가능하다. 아래 9비트는 거리가 같을 때의 순서다.
                let rank = (4 * (i as i32 - start) + 1).abs() >> 1;
                row[i] = (((g as i32 - cg).pow(2) + r * r + b * b) << 9) | rank;
            }
        }
    }

    pub fn nearest(&self, r: u8, g: u8, b: u8) -> u8 {
        let start = self.starts[g as usize] as usize;
        avx2!({
            if !self.blocks.is_empty() {
                let grb = u64::from(g) | (u64::from(r) << 16) | (u64::from(b) << 32);
                // 한 묶음은 96바이트다. 4*시작을 빼고 절댓값을 반으로 나누면
                // 시작, 시작-1, 시작+1, 시작-2, … 순으로 0부터 511까지 번호가 붙는다.
                let rank = if self.terms.is_empty() {
                    unsafe {
                        super::x64::oc_nearest(self.blocks.as_ptr().cast(), self.blocks.len(), grb, (start * 4) as u32)
                    }
                } else {
                    let n = self.rb.len();
                    let row = &self.terms[g as usize * n..][..n];
                    let query = u32::from(r) | (u32::from(b) << 16);
                    // 두 입력은 모두 n개이며 n은 32의 배수다.
                    unsafe { super::x64::oc_nearest_table(self.rb.as_ptr(), row.as_ptr(), n / 32, query) }
                } as usize;
                let pos = if rank.is_multiple_of(2) { start + rank / 2 } else { start - rank.div_ceil(2) };
                return self.by_g[pos].3;
            }
        });
        self.walk(start, i32::from(r), i32::from(g), i32::from(b))
    }

    /// 초록 차이만으로 이미 더 멀어지는 곳까지만 양옆을 번갈아 찾는다.
    fn walk(&self, start: usize, r: i32, g: i32, b: i32) -> u8 {
        let by_g = &self.by_g;
        let (mut best_d, mut best) = (i32::MAX, by_g.first().map_or(0, |e| e.3));
        let (mut lo, mut hi) = (start, start);
        loop {
            let mut moved = false;
            if hi < by_g.len() {
                let (cg, cr, cb, j) = by_g[hi];
                let dg = (cg - g).pow(2);
                if dg < best_d {
                    let d = dg + (cr - r).pow(2) + (cb - b).pow(2);
                    if d < best_d {
                        (best_d, best) = (d, j);
                    }
                    hi += 1;
                    moved = true;
                } else {
                    hi = by_g.len();
                }
            }
            if lo > 0 {
                let (cg, cr, cb, j) = by_g[lo - 1];
                let dg = (cg - g).pow(2);
                if dg < best_d {
                    let d = dg + (cr - r).pow(2) + (cb - b).pow(2);
                    if d < best_d {
                        (best_d, best) = (d, j);
                    }
                    lo -= 1;
                    moved = true;
                } else {
                    lo = 0;
                }
            }
            if !moved {
                return best;
            }
        }
    }
}
