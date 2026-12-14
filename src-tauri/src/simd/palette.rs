//! GIF 팔레트에서 가장 가까운 색을 고른다. 거리가 같으면 원래 초록 순 탐색에서 먼저 만나는 색이 이긴다.
pub struct Palette {
    by_g: Vec<(i32, i32, i32, u8)>,
    starts: [u16; 256],
    blocks: Vec<[u32; 24]>,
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
        let mut search = Self { by_g, starts, blocks: Vec::new() };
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

    pub fn nearest(&self, r: u8, g: u8, b: u8) -> u8 {
        let start = self.starts[g as usize] as usize;
        avx2!({
            if !self.blocks.is_empty() {
                let grb = u64::from(g) | (u64::from(r) << 16) | (u64::from(b) << 32);
                // 한 묶음은 96바이트다. 4*시작을 빼고 절댓값을 반으로 나누면
                // 시작, 시작-1, 시작+1, 시작-2, … 순으로 0부터 511까지 번호가 붙는다.
                let rank = unsafe {
                    super::x64::oc_nearest(self.blocks.as_ptr().cast(), self.blocks.len(), grb, (start * 4) as u32)
                } as usize;
                let pos = if rank % 2 == 0 { start + rank / 2 } else { start - rank.div_ceil(2) };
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
