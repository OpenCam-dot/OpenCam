//! 편집 중인 프레임 목록과 편집 명령, 되돌리기.

use crate::effects::{self, Filter, Overlay, TransitionKind, ZoomFx};
use crate::frame::{tag, Frame};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// 요약·덧씌우기 동안만 쓰는 작업본. 픽셀은 공유하고 되돌리기 기록은 복사하지 않는다.
pub struct FrameWork {
    generation: u64,
    revision: u64,
    pub project: Project,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FrameInfo {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub delay_ms: u32,
    /// 입힌 효과 종류 (`frame::tag`)
    pub tags: u8,
}

#[derive(Default)]
pub struct Project {
    pub frames: Vec<Frame>,
    undo: Vec<Vec<Frame>>,
    /// 되돌린 상태들. 새 편집을 하면 비운다.
    redo: Vec<Vec<Frame>>,
    /// 처음 상태 (Ctrl+Alt+S로 바꿀 수 있음)
    initial: Vec<Frame>,
    clipboard: Vec<Frame>,
    pub undo_enabled: bool,
    pub dirty: bool,
    /// 프레임 목록이 바뀔 때마다 늘어나는 번호 (작업 자동 저장이 바뀐 것을 알아챈다)
    pub revision: u64,
    /// 복구 직후에는 목록에 원본이 있으므로 첫 편집 전까지 따로 복사하지 않는다.
    restored_revision: Option<u64>,
    /// 마지막으로 저장하거나 불러온 파일들. 파일 이름을 바꿔도 같은 파일인지 확인한다.
    saved_files: std::collections::HashSet<String>,
    /// 새로 열기·녹화·비우기로 작업 전체가 바뀔 때만 늘어나는 번호
    pub generation: u64,
    /// 영상 요약용 "앞 프레임과 얼마나 다른가" 점수. 프레임 id 목록이 같을 때만 다시 쓴다.
    change_scores: Option<(Vec<u64>, Vec<f32>)>,
}

/// 영상 요약 옵션. 기본값: 요약률 50%, 프레임당 최대 300ms, 프레임 시간 20%로
#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SummaryOptions {
    /// 남길 프레임 비율(%)
    pub rate: u32,
    /// 프레임당 최대 시간(ms). 없으면 제한 안 함
    pub limit_ms: Option<u32>,
    /// 없으면 총 재생 시간 유지, 있으면 프레임 시간을 이 비율(%)로
    pub time_percent: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryPreview {
    pub frames: usize,
    pub total_ms: u64,
}

const MAX_UNDO: usize = 50;

fn apply_steps(px: &mut [u8], w: u32, h: u32, steps: &[Filter]) {
    for f in steps {
        effects::apply_filter(px, w, h, f);
    }
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum ReduceMode {
    Even,
    Odd,
    Nth,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Rotate {
    Left,
    Right,
    Half,
    FlipH,
    FlipV,
}

impl Project {
    pub fn frame_work(&self) -> FrameWork {
        FrameWork {
            generation: self.generation,
            revision: self.revision,
            project: Project {
                frames: self.frames.clone(),
                change_scores: self.change_scores.clone(),
                ..Default::default()
            },
        }
    }

    /// 계산 도중 다른 편집이 끝나거나 새 영상을 열었으면 예전 결과를 버린다.
    pub fn finish_work(&mut self, work: FrameWork) -> bool {
        if (self.generation, self.revision) != (work.generation, work.revision) {
            return false;
        }
        if work.project.dirty {
            self.checkpoint();
            self.frames = work.project.frames;
        } else {
            self.change_scores = work.project.change_scores;
        }
        true
    }

    pub fn load(&mut self, frames: Vec<Frame>) {
        self.generation = self.generation.wrapping_add(1);
        self.initial = frames.clone();
        self.frames = frames;
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
        self.restored_revision = None;
        self.saved_files.clear();
        self.revision += 1;
    }

    pub fn mark_saved(&mut self, revision: u64, versions: impl IntoIterator<Item = String>) {
        if self.revision == revision {
            self.saved_files = versions
                .into_iter()
                .filter(|v| !v.is_empty())
                .map(|v| crate::export::file_key(&v).to_owned())
                .collect();
            self.dirty = false;
        }
    }

    pub fn is_saved_file(&self, version: &str) -> bool {
        self.saved_files.contains(crate::export::file_key(version))
    }

    pub fn renamed_file(&mut self, old: &str, new: &str) {
        if self.saved_files.remove(crate::export::file_key(old)) {
            self.saved_files.insert(crate::export::file_key(new).to_owned());
        }
    }

    /// 삭제를 확인한 뒤 원본이 바뀌어 삭제가 실패해도 편집본은 보호한다.
    pub fn deleting_file(&mut self, version: &str) {
        if self.is_saved_file(version) {
            self.dirty = true;
        }
    }

    pub fn load_recovered(&mut self, frames: Vec<Frame>) {
        self.load(frames);
        self.dirty = true;
        self.restored_revision = Some(self.revision);
    }

    pub fn frames_for_autosave(&self) -> &[Frame] {
        if self.restored_revision == Some(self.revision) {
            return &[];
        }
        // 전체 삭제 직후 비정상 종료해도 되돌릴 수 있던 마지막 작업은 복구할 수 있게 한다.
        if self.frames.is_empty() {
            return self.undo.last().map_or(&[], Vec::as_slice);
        }
        &self.frames
    }

    pub fn infos(&self) -> Vec<FrameInfo> {
        self.frames
            .iter()
            .map(|f| FrameInfo { id: f.id, width: f.width, height: f.height, delay_ms: f.delay_ms, tags: f.tags })
            .collect()
    }

    /// 편집에 쓰는 메모리(압축된 픽셀). 지금 프레임·되돌리기/다시 실행 기록·처음 상태·복사해 둔 것을 합치되,
    /// 같은 버퍼는 한 번만 센다.
    pub fn memory_bytes(&self) -> u64 {
        let mut seen = std::collections::HashSet::new();
        let history = self.undo.iter().chain(&self.redo).flatten();
        let all = self.frames.iter().chain(history).chain(&self.initial).chain(&self.clipboard);
        all.filter(|f| seen.insert(f.packed_key())).map(|f| f.packed_bytes() as u64).sum()
    }

    pub fn find(&self, id: u64) -> Option<&Frame> {
        self.frames.iter().find(|f| f.id == id)
    }

    /// 되돌리기 사용을 켜고 끈다. 끄면 쌓아 둔 기록은 버린다 (메모리를 돌려받고, 끈 뒤의 편집을 건너뛰어 되돌리지 않게).
    /// 타임라인을 비운 상태라면 비우기 직전 작업은 여기에만 있으므로 그 한 단계만 남긴다.
    /// 사용 여부가 실제로 바뀌었으면 true.
    pub fn set_undo_enabled(&mut self, on: bool) -> bool {
        // 다른 설정만 바꿔 저장했을 때는 남겨 둔 한 단계를 그대로 둔다.
        if self.undo_enabled == on {
            return false;
        }
        self.undo_enabled = on;
        if !on {
            let last = if self.frames.is_empty() { self.undo.pop() } else { None };
            self.undo.clear();
            self.undo.extend(last.filter(|frames| !frames.is_empty()));
            self.redo.clear();
        }
        true
    }

    /// 지금 지우면 되돌리기로 복구할 수 없는 전체 삭제인가
    pub fn clears_without_undo(&self, sel: &[usize]) -> bool {
        !self.undo_enabled && !self.frames.is_empty() && self.sel(sel).len() == self.frames.len()
    }

    /// 편집하기 직전에 부른다
    fn checkpoint(&mut self) {
        // 되돌리기를 껐어도 남겨 둔 작업이 있는 빈 화면에 붙일 때는 이어서 기록해, 잘못 붙여도 그 작업을 잃지 않게 한다.
        if self.undo_enabled || (self.frames.is_empty() && self.can_undo()) {
            self.undo.push(self.frames.clone());
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
        } else {
            // 기록하지 않는 편집을 건너뛰어 옛 상태로 돌아가지 않게 한다.
            self.undo.clear();
        }
        self.redo.clear();
        self.dirty = true;
        self.revision += 1;
    }

    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(&mut self.frames, prev));
                self.dirty = true;
                self.revision += 1;
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(&mut self.frames, next));
                self.dirty = true;
                self.revision += 1;
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 되돌리면 타임라인이 비는가 (빈 화면에 붙여 넣은 직후 등)
    pub fn undo_clears(&self) -> bool {
        self.undo.last().is_some_and(Vec::is_empty)
    }

    /// 다시 실행하면 타임라인이 비는가 (전체 삭제를 되돌린 직후 등)
    pub fn redo_clears(&self) -> bool {
        self.redo.last().is_some_and(Vec::is_empty)
    }

    pub fn set_initial(&mut self) {
        self.initial = self.frames.clone();
    }

    pub fn restore_initial(&mut self) {
        self.checkpoint();
        self.frames = self.initial.clone();
    }

    fn sel(&self, sel: &[usize]) -> Vec<usize> {
        let mut s: Vec<usize> = sel.iter().copied().filter(|&i| i < self.frames.len()).collect();
        s.sort_unstable();
        s.dedup();
        s
    }

    pub(crate) fn sel_or_all(&self, sel: &[usize]) -> Vec<usize> {
        let s = self.sel(sel);
        if s.is_empty() { (0..self.frames.len()).collect() } else { s }
    }

    // ---------- 프레임 목록 편집 ----------

    pub fn delete(&mut self, sel: &[usize]) {
        let s = self.sel(sel);
        if s.is_empty() {
            return;
        }
        self.checkpoint();
        if s.len() == self.frames.len() {
            self.frames.clear();
            return;
        }
        // 앞쪽을 많이 지울 때 뒤에 남은 장들을 매번 옮기지 않고 한 번만 훑는다.
        let mut remove = s.into_iter().peekable();
        let mut index = 0;
        self.frames.retain(|_| {
            let keep = remove.next_if_eq(&index).is_none();
            index += 1;
            keep
        });
    }

    pub fn delete_unselected(&mut self, sel: &[usize]) {
        let s = self.sel(sel);
        if s.is_empty() {
            return;
        }
        self.checkpoint();
        self.frames = s.iter().map(|&i| self.frames[i].clone()).collect();
    }

    /// 프레임 잘라내기: [begin, end] 구간만 남긴다
    pub fn cut_range(&mut self, begin: usize, end: usize) {
        let n = self.frames.len();
        if n == 0 || begin > end || end >= n {
            return;
        }
        self.checkpoint();
        self.frames = self.frames[begin..=end].to_vec();
    }

    /// 선택한 프레임들의 순서를 거꾸로 (선택이 없으면 전체)
    pub fn reverse(&mut self, sel: &[usize]) {
        let s = self.sel_or_all(sel);
        self.checkpoint();
        let picked: Vec<Frame> = s.iter().map(|&i| self.frames[i].clone()).collect();
        for (k, &i) in s.iter().enumerate() {
            self.frames[i] = picked[picked.len() - 1 - k].clone();
        }
    }

    /// 역재생 프레임을 선택 뒤에 붙인다 (반복 재생, yoyo)
    pub fn yoyo(&mut self, sel: &[usize]) {
        let s = self.sel_or_all(sel);
        if s.len() < 2 {
            return;
        }
        self.checkpoint();
        // 끝 프레임은 두 번 보이지 않게 빼고, 처음 프레임도 빼서 이어 붙였을 때 자연스럽게
        let back: Vec<Frame> = s[1..s.len() - 1].iter().rev().map(|&i| self.frames[i].duplicate()).collect();
        let at = s[s.len() - 1] + 1;
        self.frames.splice(at..at, back);
    }

    /// 선택한 프레임을 첫 프레임 하나로 합친다 (시간은 더해진다)
    pub fn merge(&mut self, sel: &[usize]) {
        let s = self.sel(sel);
        if s.len() < 2 {
            return;
        }
        self.checkpoint();
        // 첫 프레임이 나머지의 시간과 효과 이름표를 모두 물려받는다
        self.frames[s[0]] = s[1..].iter().fold(self.frames[s[0]].clone(), |m, &i| m.absorb(&self.frames[i]));
        for &i in s[1..].iter().rev() {
            self.frames.remove(i);
        }
    }

    pub fn set_delay(&mut self, sel: &[usize], ms: u32) {
        let s = self.sel_or_all(sel);
        self.checkpoint();
        for i in s {
            self.frames[i] = self.frames[i].with_delay(ms.max(10));
        }
    }

    /// factor 0.9 = 10% 빠르게, 1.1 = 10% 느리게
    pub fn scale_speed(&mut self, sel: &[usize], factor: f64) {
        let s = self.sel_or_all(sel);
        self.checkpoint();
        for i in s {
            let d = (self.frames[i].delay_ms as f64 * factor).round().max(10.0) as u32;
            self.frames[i] = self.frames[i].with_delay(d);
        }
    }

    /// 선택한 프레임을 한 칸 앞(-1) 또는 뒤(+1)로
    pub fn move_by(&mut self, sel: &[usize], dir: i32) -> Vec<usize> {
        let s = self.sel(sel);
        if s.is_empty() {
            return s;
        }
        let n = self.frames.len();
        if (dir < 0 && s[0] == 0) || (dir > 0 && *s.last().unwrap() == n - 1) {
            return s;
        }
        self.checkpoint();
        if dir < 0 {
            for &i in &s {
                self.frames.swap(i, i - 1);
            }
            s.iter().map(|i| i - 1).collect()
        } else {
            for &i in s.iter().rev() {
                self.frames.swap(i, i + 1);
            }
            s.iter().map(|i| i + 1).collect()
        }
    }

    /// 맨 앞/맨 뒤로 이동 또는 복사
    pub fn move_to_end(&mut self, sel: &[usize], to_front: bool, copy: bool) {
        let s = self.sel(sel);
        if s.is_empty() {
            return;
        }
        self.checkpoint();
        let picked: Vec<Frame> =
            s.iter().map(|&i| if copy { self.frames[i].duplicate() } else { self.frames[i].clone() }).collect();
        if !copy {
            for &i in s.iter().rev() {
                self.frames.remove(i);
            }
        }
        if to_front {
            self.frames.splice(0..0, picked);
        } else {
            self.frames.extend(picked);
        }
    }

    pub fn copy(&mut self, sel: &[usize]) {
        let s = self.sel(sel);
        self.clipboard = s.iter().map(|&i| self.frames[i].clone()).collect();
    }

    pub fn cut(&mut self, sel: &[usize]) {
        self.copy(sel);
        self.delete(sel);
    }

    /// 붙여넣기. 크기가 다르면 붙이지 않는다.
    pub fn paste(&mut self, at: usize) -> bool {
        if self.clipboard.is_empty() {
            return false;
        }
        if let Some(f) = self.frames.first()
            && self.clipboard.iter().any(|c| c.width != f.width || c.height != f.height)
        {
            return false;
        }
        self.checkpoint();
        let at = at.min(self.frames.len());
        let items: Vec<Frame> = self.clipboard.iter().map(|f| f.duplicate()).collect();
        self.frames.splice(at..at, items);
        true
    }

    /// 짝/홀/N번째 프레임 지우기. keep_speed면 지운 시간을 앞 프레임에 더한다.
    pub fn reduce(&mut self, sel: &[usize], mode: ReduceMode, n: usize, keep_speed: bool) {
        let s = self.sel_or_all(sel);
        let n = n.max(2);
        // 선택 안에서 몇 번째인지(1부터)로 판단
        let drop: Vec<usize> = s
            .iter()
            .enumerate()
            .filter(|(k, _)| {
                let k = k + 1;
                match mode {
                    ReduceMode::Even => k % 2 == 0,
                    ReduceMode::Odd => k % 2 == 1,
                    ReduceMode::Nth => k % n == 0,
                }
            })
            .map(|(_, &i)| i)
            .collect();
        self.drop_frames(&drop, keep_speed);
    }

    fn drop_frames(&mut self, drop: &[usize], keep_speed: bool) {
        if drop.is_empty() || drop.len() >= self.frames.len() {
            return;
        }
        self.checkpoint();
        let mut gone = vec![false; self.frames.len()];
        for &i in drop {
            gone[i] = true;
        }
        let mut out: Vec<Frame> = Vec::with_capacity(self.frames.len() - drop.len());
        // 앞에 남길 프레임이 없을 때 첫 남는 프레임에 넘길, 지운 프레임들을 합친 것
        let mut carry: Option<Frame> = None;
        for (i, f) in self.frames.iter().enumerate() {
            if gone[i] {
                // 시간을 물려받는 프레임은 효과 이름표도 물려받는다 (그 시간에 효과가 있었으므로)
                if keep_speed {
                    match out.last_mut() {
                        Some(prev) => *prev = prev.absorb(f),
                        None => carry = Some(carry.take().map_or_else(|| f.clone(), |c| c.absorb(f))),
                    }
                }
            } else {
                out.push(carry.take().map_or_else(|| f.clone(), |c| f.absorb(&c)));
            }
        }
        self.frames = out;
    }

    /// 비슷한 프레임 지우기.
    /// - similarity_pct: 바뀐 픽셀이 전체의 몇 % 이하면 비슷 (0이면 완전히 같을 때만)
    /// - tolerance: 채널 차이 허용치 (0~30)
    /// - time_limit_ms: 합쳐진 시간이 이 값을 넘으면 새 기준 프레임으로 끊는다
    pub fn reduce_similar(
        &mut self,
        sel: &[usize],
        similarity_pct: u32,
        tolerance: u32,
        time_limit_ms: Option<u32>,
        keep_speed: bool,
    ) -> usize {
        let s = self.sel_or_all(sel);
        let drop = find_similar(&self.frames, &s, similarity_pct, tolerance, time_limit_ms);
        let n = drop.len();
        self.drop_frames(&drop, keep_speed);
        n
    }

    // ---------- 픽셀 편집 (전체 프레임) ----------

    /// 선택 구간(처음~끝을 잇는 범위). 선택이 없으면 전체.
    fn span(&self, sel: &[usize]) -> Vec<usize> {
        let s = self.sel(sel);
        match (s.first(), s.last()) {
            (Some(&a), Some(&b)) => (a..=b).collect(),
            _ => (0..self.frames.len()).collect(),
        }
    }

    /// 고른 프레임들의 픽셀을 제자리에서 바꾸고 효과 이름표(tag)를 붙인다.
    /// f(픽셀, 가로, 세로, 구간 안에서 이 프레임 가운데 시각 ms, 구간 전체 시간 ms)
    fn map_timed(&mut self, idx: &[usize], tag: u8, f: impl Fn(&mut [u8], u32, u32, f32, f32) + Sync) {
        if idx.is_empty() {
            return;
        }
        self.checkpoint();
        self.map_timed_now(idx, tag, f);
    }

    /// `map_timed`에서 되돌리기 지점 만들기를 뺀 것 (한 번의 편집 안에서 여러 번 부를 때).
    /// 픽셀이 바뀌지 않은 프레임은 그대로 둔다: 이름표도 붙이지 않고 다시 압축하지도 않는다.
    /// (0.5초 페이드를 넣으면 효과가 닿지 않는 나머지 프레임까지 이름표가 붙고 다시 압축됐다.)
    fn map_timed_now(&mut self, idx: &[usize], tag: u8, f: impl Fn(&mut [u8], u32, u32, f32, f32) + Sync) {
        let mut mids = Vec::with_capacity(idx.len());
        let mut t = 0.0f32;
        for &i in idx {
            let d = self.frames[i].delay_ms as f32;
            mids.push(t + d / 2.0);
            t += d;
        }
        let total = t;
        let changed: Vec<Frame> = idx
            .par_iter()
            .zip(mids.par_iter())
            .map(|(&i, &tm)| {
                let fr = &self.frames[i];
                let before = fr.rgba();
                let mut px = before.clone();
                f(&mut px, fr.width, fr.height, tm, total);
                if px == before { fr.clone() } else { fr.with_pixels(fr.width, fr.height, &px).tagged(tag) }
            })
            .collect();
        for (&i, fr) in idx.iter().zip(changed) {
            self.frames[i] = fr;
        }
    }

    // ---------- 2단계 효과 ----------

    /// 선택이 띄엄띄엄 있어도 실제로 잔상을 섞는 순서로 앞 장면을 가져온다.
    pub fn preview_history(&self, i: usize, sel: &[usize]) -> Vec<Frame> {
        if sel.is_empty() {
            return self.frames[i.saturating_sub(12)..i].to_vec();
        }
        let selected = self.sel(sel);
        let Ok(pos) = selected.binary_search(&i) else { return Vec::new() };
        selected[pos.saturating_sub(12)..pos].iter().map(|&j| self.frames[j].clone()).collect()
    }

    /// 필터를 차례로 적용 (선택한 프레임, 없으면 전체)
    pub fn apply_filters(&mut self, sel: &[usize], filters: &[Filter]) {
        if filters.is_empty() {
            return;
        }
        let idx = self.sel_or_all(sel);
        if idx.is_empty() {
            return;
        }
        // 목록의 순서대로 적용한다. 잔상은 앞 프레임의 결과가 필요해 프레임을 차례로 돌아야 하므로,
        // 잔상을 만나면 그 앞까지의 필터를 먼저 적용하고 잔상을 넣은 뒤 나머지를 이어 간다.
        let has_afterimage = filters.iter().any(|f| matches!(f, Filter::Afterimage { .. }));
        if !has_afterimage {
            self.independent_filter(&idx, |px, w, h| apply_steps(px, w, h, filters));
            return;
        }
        self.checkpoint();
        // 잔상이 있어도 전체 원본 크기가 메모리 한도 안이면 중간 LZ4 압축/해제를 건너뛰고 메모리에서 이어서 계산한다
        let total_rgba = idx
            .iter()
            .try_fold(0usize, |acc, &i| {
                acc.checked_add(crate::frame::rgba_len(self.frames[i].width, self.frames[i].height)?)
            })
            .unwrap_or(usize::MAX);
        if total_rgba <= crate::frame::MAX_FRAME_BYTES {
            let origs = self.decode_unique(&idx);
            let mut bufs: Vec<Vec<u8>> = idx.par_iter().map(|&i| (*origs[&self.frames[i].packed_key()]).clone()).collect();
            let mut rest = filters;
            while !rest.is_empty() {
                let cut = rest.iter().position(|f| matches!(f, Filter::Afterimage { .. })).unwrap_or(rest.len());
                let (plain, tail) = rest.split_at(cut);
                if !plain.is_empty() {
                    bufs.par_iter_mut().zip(idx.par_iter()).for_each(|(px, &i)| {
                        let fr = &self.frames[i];
                        apply_steps(px, fr.width, fr.height, plain);
                    });
                }
                rest = tail;
                if let Some((Filter::Afterimage { strength }, after)) = rest.split_first() {
                    for k in 1..bufs.len() {
                        let (head, tail) = bufs.split_at_mut(k);
                        crate::filters::afterimage(&mut tail[0], &head[k - 1], *strength);
                    }
                    rest = after;
                }
            }
            let updated: Vec<Frame> = idx
                .par_iter()
                .zip(bufs.into_par_iter())
                .map(|(&i, px)| {
                    let fr = &self.frames[i];
                    if px == *origs[&fr.packed_key()] {
                        fr.clone()
                    } else {
                        fr.with_pixels(fr.width, fr.height, &px).tagged(tag::FILTER)
                    }
                })
                .collect();
            for (&i, fr) in idx.iter().zip(updated) {
                self.frames[i] = fr;
            }
            return;
        }
        let mut rest = filters;
        while !rest.is_empty() {
            let cut = rest.iter().position(|f| matches!(f, Filter::Afterimage { .. })).unwrap_or(rest.len());
            let (plain, tail) = rest.split_at(cut);
            if !plain.is_empty() {
                self.map_unique(&idx, tag::FILTER, |px, w, h| apply_steps(px, w, h, plain));
            }
            rest = tail;
            if let Some((Filter::Afterimage { strength }, after)) = rest.split_first() {
                let mut prev: Option<Vec<u8>> = None;
                for &i in &idx {
                    let fr = &self.frames[i];
                    let mut px = fr.rgba();
                    if let Some(p) = &prev {
                        crate::filters::afterimage(&mut px, p, *strength);
                        self.frames[i] = fr.with_pixels(fr.width, fr.height, &px).tagged(tag::FILTER);
                    }
                    prev = Some(px);
                }
                rest = after;
            }
        }
    }

    fn decode_unique(&self, idx: &[usize]) -> std::collections::HashMap<usize, std::sync::Arc<Vec<u8>>> {
        let mut uniq: std::collections::HashMap<usize, &Frame> = std::collections::HashMap::new();
        for &i in idx {
            let fr = &self.frames[i];
            uniq.entry(fr.packed_key()).or_insert(fr);
        }
        let reps: Vec<(usize, &Frame)> = uniq.into_iter().collect();
        reps.par_iter().map(|&(k, fr)| (k, std::sync::Arc::new(fr.rgba()))).collect()
    }

    /// 다른 장면을 참조하지 않는 필터는 원본마다 한 번 처리하고 한 번에 되돌린다.
    pub(crate) fn independent_filter(&mut self, idx: &[usize], apply: impl Fn(&mut [u8], u32, u32) + Sync) {
        self.checkpoint();
        self.map_unique(idx, tag::FILTER, apply);
    }

    /// 시각과 무관한 효과는 같은 원본 픽셀마다 한 번만 계산한다. 되돌리기 지점은 호출자가 만든다.
    fn map_unique(&mut self, idx: &[usize], tag: u8, apply: impl Fn(&mut [u8], u32, u32) + Sync) {
        let mut uniq: std::collections::HashMap<usize, &Frame> = std::collections::HashMap::new();
        for &i in idx {
            let fr = &self.frames[i];
            uniq.entry(fr.packed_key()).or_insert(fr);
        }
        let reps: Vec<(usize, &Frame)> = uniq.into_iter().collect();
        let out: std::collections::HashMap<usize, Option<Frame>> = reps
            .par_iter()
            .map(|&(key, fr)| {
                let before = fr.rgba();
                let mut px = before.clone();
                apply(&mut px, fr.width, fr.height);
                let res = (px != before).then(|| fr.with_pixels(fr.width, fr.height, &px));
                (key, res)
            })
            .collect();
        for &i in idx {
            let fr = &self.frames[i];
            if let Some(changed) = out.get(&fr.packed_key()).and_then(|o| o.as_ref()) {
                self.frames[i] = fr.share_pixels_from(changed).tagged(tag);
            }
        }
    }

    /// 화면 전환 (선택 구간, 없으면 전체)
    pub fn transition(&mut self, sel: &[usize], kind: TransitionKind, ms: u32) {
        let idx = self.span(sel);
        let Some(&first) = idx.first() else { return };
        let first_px = self.frames[first].rgba();
        self.map_timed(&idx, tag::TRANSITION, |px, _, _, tm, total| {
            effects::apply_transition(px, kind, tm, total, ms as f32, &first_px);
        });
    }

    /// 줌 애니메이션: start 프레임부터 효과 시간만큼의 프레임에 넣는다
    pub fn zoom_fx(&mut self, start: usize, z: &ZoomFx) {
        let mut idx = vec![];
        let mut t = 0u64;
        for i in start..self.frames.len() {
            if t >= u64::from(z.total_ms) {
                break;
            }
            idx.push(i);
            t += u64::from(self.frames[i].delay_ms);
        }
        let limit = z.total_ms as f32;
        self.map_timed(&idx, tag::ZOOM, |px, w, h, tm, total| {
            // 녹화가 효과보다 짧으면 남은 길이에 맞춘다
            let p = z.progress(tm, total.min(limit));
            effects::draw_zoom(px, w, h, z, p);
        });
    }

    /// 프레임마다 앞 프레임과 다른 정도(0 ~ 1). 첫 프레임은 1.
    fn scores(&mut self) -> Vec<f32> {
        let ids: Vec<u64> = self.frames.iter().map(|f| f.id).collect();
        if let Some((cached, s)) = &self.change_scores
            && *cached == ids
        {
            return s.clone();
        }
        let s: Vec<f32> = (0..self.frames.len())
            .into_par_iter()
            .map(|i| {
                if i == 0 {
                    return 1.0;
                }
                let (a, b) = (&self.frames[i - 1], &self.frames[i]);
                if (a.width, a.height) != (b.width, b.height) {
                    return 1.0;
                }
                change_ratio(&a.rgba(), &b.rgba(), b.width, b.height)
            })
            .collect();
        self.change_scores = Some((ids, s.clone()));
        s
    }

    /// 영상 요약 결과: (남길 프레임 번호, 새 시간) 목록
    fn summary_plan(&mut self, o: SummaryOptions) -> Vec<(usize, u32)> {
        let n = self.frames.len();
        if n == 0 {
            return vec![];
        }
        let scores = self.scores();
        let keep_n = ((n as f64 * o.rate.clamp(1, 100) as f64 / 100.0).ceil() as usize).clamp(1, n);
        // 첫 프레임은 항상 남기고, 나머지는 많이 바뀐 순서로 고른다
        let mut order: Vec<usize> = (1..n).collect();
        order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
        let mut keep: Vec<usize> = std::iter::once(0).chain(order.into_iter().take(keep_n - 1)).collect();
        keep.sort_unstable();
        keep.iter()
            .enumerate()
            .map(|(k, &i)| {
                // 지운 프레임들의 시간은 앞에 남은 프레임이 이어받는다
                let next = keep.get(k + 1).copied().unwrap_or(n);
                // 비율까지 u64로 계산한 뒤 한 프레임 시간(u32 ms)에 맞춘다
                let acc: u64 = self.frames[i..next].iter().map(|f| u64::from(f.delay_ms)).sum();
                let scaled = o.time_percent.map_or(acc, |p| acc * u64::from(p.clamp(1, 100)) / 100);
                let mut d = u32::try_from(scaled).unwrap_or(u32::MAX);
                if let Some(lim) = o.limit_ms {
                    d = d.min(lim);
                }
                (i, d.max(10))
            })
            .collect()
    }

    pub fn summary_preview(&mut self, o: SummaryOptions) -> SummaryPreview {
        let plan = self.summary_plan(o);
        SummaryPreview { frames: plan.len(), total_ms: plan.iter().map(|&(_, d)| d as u64).sum() }
    }

    /// 영상 요약 (전체 프레임)
    pub fn summarize(&mut self, o: SummaryOptions) {
        let plan = self.summary_plan(o);
        if plan.is_empty() {
            return;
        }
        self.checkpoint();
        // 남은 프레임은 시간을 이어받은 (지운) 프레임들의 효과 이름표도 이어받는다
        let n = self.frames.len();
        self.frames = plan
            .iter()
            .enumerate()
            .map(|(k, &(i, d))| {
                let next = plan.get(k + 1).map_or(n, |p| p.0);
                let tags = self.frames[i..next].iter().fold(0, |t, f| t | f.tags);
                self.frames[i].with_delay(d).tagged(tags)
            })
            .collect();
    }

    /// 그림·텍스트·이미지 여러 개를 선택 구간(없으면 전체)에 순서대로(뒤의 것이 위에) 덧씌운다. 되돌리기는 한 번.
    /// tag는 효과 기록에 남길 종류 (그리기 `tag::DRAW`, 텍스트·이미지 `tag::INSERT`)
    pub fn overlays(&mut self, sel: &[usize], ovs: &[Overlay], tag: u8) {
        let idx = self.span(sel);
        if idx.is_empty() || ovs.is_empty() {
            return;
        }
        let layers: Vec<_> = ovs.iter().map(Overlay::prepare).filter(|layer| layer.visible()).collect();
        if layers.is_empty() {
            return;
        }
        self.checkpoint();
        let draw = |px: &mut [u8], w, h, tm, total| {
            for ov in &layers {
                ov.draw(px, w, h, tm, total);
            }
        };
        if layers.iter().all(|layer| layer.is_static()) {
            self.map_unique(&idx, tag, |px, w, h| draw(px, w, h, 0.0, 0.0));
        } else {
            self.map_timed_now(&idx, tag, draw);
        }
    }

    fn map_all(&mut self, target: Option<(u32, u32)>, f: impl Fn(u32, u32, Vec<u8>) -> (u32, u32, Vec<u8>) + Sync) {
        self.checkpoint();
        let mut uniq: std::collections::HashMap<usize, &Frame> = std::collections::HashMap::new();
        for fr in &self.frames {
            uniq.entry(fr.packed_key()).or_insert(fr);
        }
        let reps: Vec<(usize, &Frame)> = uniq.into_iter().collect();
        let original = self.frames.first().map(|fr| (fr.width, fr.height));
        let bytes = original.into_iter().chain(target).filter_map(|(w, h)| crate::frame::rgba_len(w, h)).max().unwrap_or(0);
        let done: std::collections::HashMap<usize, Frame> = reps
            .par_iter()
            .with_min_len(crate::frame::min_chunk_len(reps.len(), bytes))
            .map(|&(k, fr)| (k, fr.map_pixels(&f)))
            .collect();
        self.frames = self.frames.iter().map(|fr| fr.share_pixels_from(&done[&fr.packed_key()])).collect();
    }

    pub fn crop(&mut self, x: u32, y: u32, w: u32, h: u32) {
        let Some(f0) = self.frames.first() else {
            return;
        };
        let (fw, fh) = (f0.width, f0.height);
        let x = x.min(fw.saturating_sub(1));
        let y = y.min(fh.saturating_sub(1));
        let w = w.clamp(1, fw - x);
        let h = h.clamp(1, fh - y);
        self.map_all(None, move |sw, _sh, px| {
            let mut out = vec![0u8; (w * h * 4) as usize];
            for row in 0..h {
                let src = (((y + row) * sw + x) * 4) as usize;
                out[(row * w * 4) as usize..][..(w * 4) as usize].copy_from_slice(&px[src..src + (w * 4) as usize]);
            }
            (w, h, out)
        });
    }

    /// 모든 프레임에서 바깥쪽 투명 픽셀을 걷어낸 영역
    /// 프레임 목록만으로 계산한다 (프로젝트 잠금을 쥐지 않고 돌릴 수 있게)
    pub fn bounds_of(frames: &[Frame]) -> Option<(u32, u32, u32, u32)> {
        let f0 = frames.first()?;
        let (w, h) = (f0.width, f0.height);
        let b = frames
            .par_iter()
            .filter_map(|f| {
                let px = f.rgba();
                let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
                for y in 0..h {
                    let start = y as usize * w as usize * 4;
                    if let Some((left, right)) = crate::simd::visible_span(&px[start..][..w as usize * 4]) {
                        x0 = x0.min(left as u32);
                        y0 = y0.min(y);
                        x1 = x1.max(right as u32);
                        y1 = y1.max(y);
                    }
                }
                (x1 >= x0 && y1 >= y0).then_some((x0, y0, x1, y1))
            })
            .reduce(|| (w, h, 0, 0), |a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        (b.2 >= b.0 && b.3 >= b.1).then(|| (b.0, b.1, b.2 - b.0 + 1, b.3 - b.1 + 1))
    }

    pub fn resize(&mut self, w: u32, h: u32, smooth: bool) {
        let (w, h) = (w.max(1), h.max(1));
        self.map_all(Some((w, h)), move |sw, sh, px| (w, h, resize_rgba(sw, sh, &px, w, h, smooth)));
    }

    /// 2·3·4배 초해상도 (학습된 ESPCN 모델, `superres.rs`)
    /// 결과가 너무 크거나 편집 메모리 한도(max_bytes)를 넘으면 아무것도 바꾸지 않고 까닭을 돌려준다.
    ///
    /// 프레임은 한 장씩 차례로 키운다(한 장 안에서는 여러 코어를 쓴다). 여러 장을 동시에 키우면
    /// 장마다 수백 MB씩 잡아 메모리가 모자랐다. 같은 그림을 함께 쓰는 프레임(빈 영상, 복제한 프레임)은 한 번만 키운다.
    pub fn upscale(&mut self, factor: u32, max_bytes: usize) -> Result<(), String> {
        let k = factor.clamp(2, 4);
        let Some(f0) = self.frames.first() else { return Ok(()) };
        let max = crate::superres::MAX_SIDE;
        if f0.width.saturating_mul(k) > max || f0.height.saturating_mul(k) > max {
            return Err(format!(
                "확대한 크기({} × {})가 너무 큽니다. 한 변이 {max}픽셀을 넘지 않게 배율을 낮추거나 먼저 크기를 줄여 주세요",
                f0.width as u64 * k as u64,
                f0.height as u64 * k as u64
            ));
        }
        let mut done: std::collections::HashMap<usize, Frame> = std::collections::HashMap::new();
        let mut bytes = 0usize;
        let mut out = Vec::with_capacity(self.frames.len());
        for f in &self.frames {
            let big = match done.get(&f.packed_key()) {
                Some(b) => b.clone(),
                None => {
                    let b = f.map_pixels(|w, h, px| crate::superres::upscale_rgba(w, h, &px, k));
                    bytes += b.packed_bytes();
                    if bytes > max_bytes {
                        return Err("확대한 결과가 편집 메모리 한도를 넘어 확대하지 않았습니다 (설정에서 한도를 바꾸거나 프레임 수·배율을 줄여 주세요)".into());
                    }
                    done.insert(f.packed_key(), b.clone());
                    b
                }
            };
            // 그림은 함께 쓰고, 시간·이름표는 프레임마다 제 것으로
            let mut nf = big.duplicate().with_delay(f.delay_ms);
            nf.tags = f.tags;
            out.push(nf);
        }
        self.checkpoint();
        self.frames = out;
        Ok(())
    }

    /// 프레임 전체를 새것으로 바꾼다 (콜라주처럼 지금 영상으로 새 영상을 만들 때). 되돌리기 한 번으로 돌아온다.
    pub fn replace(&mut self, frames: Vec<Frame>) {
        self.checkpoint();
        self.frames = frames;
    }

    /// 맨 뒤에 프레임을 붙인다 (파일 끌어 놓기, 되돌리기 한 번). 붙인 프레임의 번호들.
    /// 붙일 것이 없거나 크기가 다른 프레임이 있으면 붙이지 않고 None.
    pub fn append(&mut self, items: Vec<Frame>) -> Option<Vec<usize>> {
        let (w, h) = match (self.frames.first(), items.first()) {
            (_, None) => return None,
            (Some(f), _) | (None, Some(f)) => (f.width, f.height),
        };
        if items.iter().any(|f| (f.width, f.height) != (w, h)) {
            return None;
        }
        self.checkpoint();
        let start = self.frames.len();
        self.frames.extend(items);
        Some((start..self.frames.len()).collect())
    }

    pub fn rotate(&mut self, r: Rotate) {
        self.map_all(None, move |w, h, px| rotate_rgba(w, h, &px, r));
    }

    /// 크기 변경과 회전을 한 번에 수행해 되돌리기도 한 단계로 남긴다.
    pub fn resize_rotate(&mut self, w: Option<u32>, h: Option<u32>, smooth: bool, r: Option<Rotate>) {
        if (w.is_none() || h.is_none()) && r.is_none() {
            return;
        }
        let target = w.zip(h).map(|(tw, th)| (tw.max(1), th.max(1)));
        self.map_all(target, move |sw, sh, px| {
            let (cw, ch, mut cur) = match target {
                Some((tw, th)) => (tw, th, resize_rgba(sw, sh, &px, tw, th, smooth)),
                None => (sw, sh, px),
            };
            if let Some(rot) = r {
                return rotate_rgba(cw, ch, &cur, rot);
            }
            (cw, ch, std::mem::take(&mut cur))
        });
    }
}

/// 두 이미지에서 바뀐 픽셀 비율 (0 ~ 1). 빠르게 하려고 약 4만 곳만 골라 본다.
pub fn change_ratio(a: &[u8], b: &[u8], w: u32, h: u32) -> f32 {
    if a.len() != b.len() {
        return 1.0;
    }
    let step = ((w as f64 * h as f64 / 40_000.0).sqrt() as u32).max(1);
    if step == 1 {
        // 모든 픽셀을 볼 때는 네 채널 각각만 비교한다. 차이 합은 1020을 넘을 수 없다.
        let n = w as usize * h as usize;
        let changed = crate::simd::changed_pixels(&a[..n * 4], &b[..n * 4], 20, 1020, usize::MAX);
        return changed as f32 / n.max(1) as f32;
    }
    let mut changed = 0;
    let pitch = w as usize * 4;
    let total = w.div_ceil(step) * h.div_ceil(step);
    for y in (0..h as usize).step_by(step as usize) {
        let range = y * pitch..(y + 1) * pitch;
        changed += crate::simd::sampled_changes(&a[range.clone()], &b[range], step as usize);
    }
    changed as f32 / total.max(1) as f32
}

/// 두 이미지가 비슷한지 판정
pub fn is_similar(a: &[u8], b: &[u8], w: u32, h: u32, ratio: f32, t: i32) -> bool {
    if a.len() != b.len() {
        return false;
    }
    if ratio <= 0.0 {
        return crate::simd::equal(a, b);
    }
    let limit = ((w * h) as f32 * ratio) as u32 as usize;
    if t < 0 {
        return a.len() / 4 <= limit;
    }
    crate::simd::changed_pixels(a, b, t.min(255) as u8, t.saturating_mul(2), limit) <= limit
}

/// 기준 프레임과 비교해 비슷한 프레임들의 번호를 돌려준다
pub fn find_similar(
    frames: &[Frame],
    sel: &[usize],
    similarity_pct: u32,
    tolerance: u32,
    time_limit_ms: Option<u32>,
) -> Vec<usize> {
    find_similar_until(frames, sel, similarity_pct, tolerance, time_limit_ms, || false).unwrap()
}

/// 저장 준비 중 취소하면 그때까지 비교한 결과도 쓰지 않는다.
pub fn find_similar_until(
    frames: &[Frame],
    sel: &[usize],
    similarity_pct: u32,
    tolerance: u32,
    time_limit_ms: Option<u32>,
    stop: impl Fn() -> bool,
) -> Option<Vec<usize>> {
    let ratio = similarity_pct.min(50) as f32 / 100.0;
    let t = tolerance.min(30) as i32;
    let mut drop = vec![];
    let Some(&first) = sel.first() else {
        return Some(drop);
    };
    let mut anchor = frames[first].rgba();
    let mut anchor_size = (frames[first].width, frames[first].height);
    // 합친 시간은 u32를 넘을 수 있어 u64로 센다
    let mut merged = u64::from(frames[first].delay_ms);
    for &i in &sel[1..] {
        if stop() {
            return None;
        }
        let f = &frames[i];
        let px = f.rgba();
        let similar = (f.width, f.height) == anchor_size && is_similar(&anchor, &px, f.width, f.height, ratio, t);
        let within_time = time_limit_ms.is_none_or(|lim| merged + u64::from(f.delay_ms) <= u64::from(lim));
        if similar && within_time {
            drop.push(i);
            merged += u64::from(f.delay_ms);
        } else {
            anchor = px;
            anchor_size = (f.width, f.height);
            merged = u64::from(f.delay_ms);
        }
    }
    Some(drop)
}

pub fn resize_rgba(sw: u32, sh: u32, px: &[u8], w: u32, h: u32, smooth: bool) -> Vec<u8> {
    use fast_image_resize::{
        FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
        images::{Image, ImageRef},
    };
    if (sw, sh) == (w, h) {
        return px.to_vec();
    }
    if !smooth && let Some(out) = crate::simd::reduce_pixels(px, (sw, sh), (w, h)) {
        return out;
    }
    // 부드럽게 바꿀 때는 세로부터 계산해 원본 폭 × 새 높이만큼 중간 그림을 만든다.
    // 아주 넓은 그림을 세로로 길게 늘릴 때는 가로부터 줄여 이 중간 그림을 피한다.
    if smooth && sw > w && sh < h && crate::frame::import_rgba_len(sw, h).is_none() {
        let narrow = resize_rgba(sw, sh, px, w, sh, true);
        return resize_rgba(w, sh, &narrow, w, h, true);
    }
    // 크기 변경은 원본을 읽기만 하므로 한 장을 통째로 복사할 필요가 없다.
    let src = ImageRef::new(sw, sh, px, PixelType::U8x4).expect("bad source image");
    let mut dst = Image::new(w, h, PixelType::U8x4);
    let alg = if smooth { ResizeAlg::Convolution(FilterType::Lanczos3) } else { ResizeAlg::Nearest };
    Resizer::new().resize(&src, &mut dst, &ResizeOptions::new().resize_alg(alg)).expect("resize failed");
    dst.into_vec()
}

pub fn rotate_rgba(w: u32, h: u32, px: &[u8], r: Rotate) -> (u32, u32, Vec<u8>) {
    let (nw, nh) = match r {
        Rotate::Left | Rotate::Right => (h, w),
        _ => (w, h),
    };
    let mut out = vec![0u8; px.len()];
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 {
        return (nw, nh, out);
    }
    match r {
        Rotate::Right => crate::simd::transpose(px, &mut out, w, h, true, false),
        Rotate::Left => crate::simd::transpose(px, &mut out, w, h, false, true),
        Rotate::Half => crate::simd::reverse(px, &mut out),
        Rotate::FlipH => {
            for (s, d) in px.chunks_exact(w * 4).zip(out.chunks_exact_mut(w * 4)) {
                crate::simd::reverse(s, d);
            }
        }
        Rotate::FlipV => {
            for (s, d) in px.chunks_exact(w * 4).rev().zip(out.chunks_exact_mut(w * 4)) {
                d.copy_from_slice(s);
            }
        }
    }
    (nw, nh, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, v: u8, delay: u32) -> Frame {
        Frame::from_rgba(w, h, &vec![v; (w * h * 4) as usize], delay)
    }

    #[test]
    fn similar_threshold() {
        let a = vec![100u8; 10 * 10 * 4];
        let mut b = a.clone();
        // 픽셀 10개(10%)만 크게 바꾼다
        for p in 0..10 {
            b[p * 4] = 200;
        }
        assert!(is_similar(&a, &b, 10, 10, 0.20, 20));
        assert!(!is_similar(&a, &b, 10, 10, 0.05, 20));
        // 허용치 안의 작은 차이는 바뀐 픽셀로 세지 않는다
        let c: Vec<u8> = a.iter().map(|v| v + 5).collect();
        assert!(is_similar(&a, &c, 10, 10, 0.01, 20));
        // 비율 0이면 완전히 같을 때만
        assert!(!is_similar(&a, &c, 10, 10, 0.0, 20));
    }

    #[test]
    fn upscale_shares_pictures_and_refuses_what_is_too_big() {
        let mut p = Project::default();
        p.set_undo_enabled(true);
        let a = solid(8, 6, 10, 100);
        let mut tagged = a.with_delay(50);
        tagged.tags = 3;
        p.load(vec![a.clone(), tagged, solid(8, 6, 200, 70)]);
        p.upscale(2, usize::MAX).unwrap();
        assert!(p.frames.iter().all(|f| (f.width, f.height) == (16, 12)));
        // 같은 그림을 쓰던 두 장은 키운 뒤에도 그림을 함께 쓰고, 시간·이름표는 제 것 그대로
        assert_eq!(p.frames[0].packed_key(), p.frames[1].packed_key());
        assert_ne!(p.frames[0].packed_key(), p.frames[2].packed_key());
        assert_eq!(p.frames.iter().map(|f| (f.delay_ms, f.tags)).collect::<Vec<_>>(), [(100, 0), (50, 3), (70, 0)]);
        assert!(p.undo());
        assert_eq!(p.frames[0].width, 8);
        // 메모리 한도를 넘으면 바꾸지 않는다 (되돌리기 기록도 늘지 않는다)
        assert!(p.upscale(2, 1).is_err());
        assert_eq!(p.frames[0].width, 8);
        assert!(!p.can_undo());
        // 한 변이 너무 커지면 바꾸지 않는다
        p.load(vec![solid(4000, 1, 0, 100)]);
        assert!(p.upscale(4, usize::MAX).is_err());
        assert_eq!(p.frames[0].width, 4000);
    }

    #[test]
    fn short_transition_leaves_the_other_frames_alone() {
        let mut p = Project::default();
        // 100ms 프레임 10장(1초)에 0.2초 페이드 인: 앞의 두 장만 바뀐다
        p.load((0..10).map(|_| solid(4, 4, 100, 100)).collect());
        let keys: Vec<usize> = p.frames.iter().map(|f| f.packed_key()).collect();
        p.transition(&[], TransitionKind::FadeInBlack, 200);
        let tagged: Vec<bool> = p.frames.iter().map(|f| f.tags & tag::TRANSITION != 0).collect();
        assert_eq!(tagged, [true, true, false, false, false, false, false, false, false, false]);
        // 안 바뀐 프레임은 다시 압축하지 않고 같은 버퍼를 그대로 쓴다
        assert!(p.frames[2..].iter().zip(&keys[2..]).all(|(f, k)| f.packed_key() == *k));
    }

    #[test]
    fn afterimage_runs_in_the_listed_order() {
        // 감마 → 잔상과 잔상 → 감마는 결과가 다르다 (예전에는 잔상을 늘 맨 뒤에 넣어 둘이 같았다)
        let make = || {
            let mut p = Project::default();
            p.load(vec![solid(2, 2, 0, 100), solid(2, 2, 200, 100)]);
            p
        };
        let after = Filter::Afterimage { strength: 50.0 };
        let (mut a, mut b) = (make(), make());
        let gamma = Filter::Gamma { value: 2.5 };
        a.apply_filters(&[], &[gamma.clone(), after.clone()]);
        b.apply_filters(&[], &[after, gamma]);
        assert_ne!(a.frames[1].rgba(), b.frames[1].rgba());
        // 바뀐 프레임에는 이름표가 붙는다 (검은 첫 장은 감마로도 잔상으로도 바뀌지 않아 그대로다)
        assert!(a.frames[1].tags & tag::FILTER != 0 && a.frames[0].tags == 0);
    }

    #[test]
    fn replace_can_be_undone() {
        let mut p = Project::default();
        p.set_undo_enabled(true);
        p.load(vec![solid(8, 8, 10, 100)]);
        p.replace(vec![solid(20, 10, 1, 30), solid(20, 10, 2, 30)]);
        assert_eq!(p.frames.len(), 2);
        assert!(p.undo());
        assert_eq!((p.frames.len(), p.frames[0].width), (1, 8));
    }

    #[test]
    fn memory_counts_shared_buffers_once() {
        let mut p = Project::default();
        let a = solid(8, 8, 10, 100);
        let one = a.packed_bytes() as u64;
        // 같은 버퍼를 쓰는 시간만 바꾼 복사본
        p.load(vec![a.clone(), a.with_delay(50), solid(8, 8, 200, 100)]);
        let two = one + p.frames[2].packed_bytes() as u64;
        assert_eq!(p.memory_bytes(), two);
    }

    #[test]
    fn reduce_similar_keeps_speed() {
        let mut p = Project::default();
        p.load(vec![solid(4, 4, 0, 100), solid(4, 4, 0, 100), solid(4, 4, 255, 100), solid(4, 4, 255, 100)]);
        let n = p.reduce_similar(&[], 0, 20, None, true);
        assert_eq!(n, 2);
        assert_eq!(p.frames.len(), 2);
        assert_eq!(p.frames[0].delay_ms, 200);
        assert_eq!(p.frames[1].delay_ms, 200);
    }

    #[test]
    fn drop_long_frames_keeps_speed_without_overflow() {
        let mut p = Project::default();
        let base = solid(1, 1, 0, 3_000_000_000);
        // 앞 프레임에 더하기, 첫 프레임 전에 모으기, 모은 시간을 넘기기를 각각 확인한다
        // 예전에는 세 경우 모두 u32 덧셈이 넘쳐 디버그에서 멈췄다
        for (drop, expected) in [
            (vec![1, 2], vec![u32::MAX]),
            (vec![0, 1], vec![u32::MAX]),
            (vec![0], vec![u32::MAX, 3_000_000_000]),
        ] {
            p.load((0..3).map(|_| base.duplicate()).collect());
            p.drop_frames(&drop, true);
            let delays: Vec<u32> = p.frames.iter().map(|f| f.delay_ms).collect();
            assert_eq!(delays, expected);
        }
    }

    #[test]
    fn merge_long_frames_does_not_overflow() {
        let mut p = Project::default();
        // 600초 프레임 3장은 그대로 더한다
        let base = solid(1, 1, 0, 600_000);
        p.load((0..3).map(|_| base.duplicate()).collect());
        p.merge(&[0, 1, 2]);
        assert_eq!(p.frames.len(), 1);
        assert_eq!(p.frames[0].delay_ms, 1_800_000);
        // 600초 프레임 7200장 = 43억 2천만 ms. u32를 넘으니 한 프레임에 담을 수 있는 가장 긴 값이 된다
        // (예전에는 u32로 더하다 디버그에서 멈췄다)
        p.load((0..7200).map(|_| base.duplicate()).collect());
        let all: Vec<usize> = (0..7200).collect();
        p.merge(&all);
        assert_eq!(p.frames.len(), 1);
        assert_eq!(p.frames[0].delay_ms, u32::MAX);
    }

    #[test]
    fn cancelling_similar_frames_discards_partial_results() {
        let frames = vec![solid(2, 2, 7, 60); 10];
        let sel: Vec<usize> = (0..frames.len()).collect();
        let checked = std::cell::Cell::new(0);
        let result = find_similar_until(&frames, &sel, 0, 0, None, || {
            checked.set(checked.get() + 1);
            checked.get() == 3
        });
        assert!(result.is_none());
        assert_eq!(checked.get(), 3);
        assert_eq!(find_similar(&frames, &sel, 0, 0, None), sel[1..]);
    }

    #[test]
    fn similar_frames_with_long_total_time() {
        // 같은 그림 600초 7200장. 합친 시간이 u32를 넘어도 비슷한 프레임 찾기가 멈추지 않는다
        let base = solid(1, 1, 5, 600_000);
        let frames: Vec<Frame> = (0..7200).map(|_| base.duplicate()).collect();
        let sel: Vec<usize> = (0..7200).collect();
        assert_eq!(find_similar(&frames, &sel, 0, 0, None).len(), 7199);
        // 시간 제한이 있으면 그 안에서만 합친다 (u32 최대값 제한이면 7158장씩)
        let drop = find_similar(&frames, &sel, 0, 0, Some(u32::MAX));
        assert_eq!(drop.len(), 7200 - 2);
        assert!(!drop.contains(&7158));
    }

    #[test]
    fn similar_time_limit_splits() {
        let mut p = Project::default();
        p.load((0..5).map(|_| solid(2, 2, 7, 60)).collect());
        // 100ms 제한: 60 + 60 > 100 이라 합치지 않고 계속 새 기준이 된다
        assert_eq!(p.reduce_similar(&[], 20, 20, Some(100), true), 0);
        assert_eq!(p.reduce_similar(&[], 20, 20, Some(130), true), 2);
    }

    #[test]
    fn deleting_every_frame_is_one_undo_step_and_keeps_crash_recovery() {
        for count in [1, 6] {
            let mut p = Project { undo_enabled: true, ..Default::default() };
            p.load((0..count).map(|i| solid(2, 2, i, 10 + i as u32)).collect());
            let before = p.frames.clone();
            let revision = p.revision;
            let all = (0..before.len()).rev().chain([0, usize::MAX]).collect::<Vec<_>>();
            p.delete(&all);
            assert!(p.frames.is_empty() && p.can_undo() && p.dirty);
            assert_eq!(p.revision, revision + 1);
            assert_eq!(p.frames_for_autosave().len(), before.len());
            p.delete(&all);
            assert!(p.undo() && !p.can_undo() && p.can_redo());
            assert_eq!(p.frames.len(), before.len());
            for (restored, original) in p.frames.iter().zip(&before) {
                assert_eq!((restored.id, restored.delay_ms), (original.id, original.delay_ms));
            }
            assert!(p.redo() && p.frames.is_empty());
            assert_eq!(p.frames_for_autosave().len(), before.len());
            assert!(p.undo());
            p.cut(&all);
            assert!(p.frames.is_empty() && p.paste(0));
            assert_eq!(p.frames.len(), before.len());
            assert!(p.undo() && p.frames.is_empty());
            assert!(p.undo() && !p.frames.is_empty());
            p.load(Vec::new());
            assert!(p.frames_for_autosave().is_empty() && !p.undo());
        }
    }

    #[test]
    fn partial_delete_keeps_original_order_and_ignores_repeated_indices() {
        let mut p = Project { undo_enabled: true, ..Default::default() };
        p.load((0..6).map(|i| solid(1, 1, i, 10 + i as u32)).collect());
        p.delete(&[4, 2, 0, 2, 6]);
        assert_eq!(p.frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [11, 13, 15]);
        p.delete(&[0, 2]);
        assert_eq!(p.frames.len(), 1);
        assert_eq!(p.frames[0].delay_ms, 13);
    }

    #[test]
    fn redo_after_undo_and_cleared_by_new_edit() {
        let mut p = Project { undo_enabled: true, ..Default::default() };
        p.load((0..4).map(|i| solid(1, 1, i, 10)).collect());
        assert!(!p.redo());
        p.delete(&[0]);
        p.delete(&[0]);
        assert_eq!(p.frames.len(), 2);
        assert!(p.undo());
        assert!(p.undo());
        assert_eq!(p.frames.len(), 4);
        assert!(p.redo());
        assert_eq!(p.frames.len(), 3);
        assert!(p.can_undo() && p.can_redo());
        // 되돌린 뒤 새로 편집하면 다시 실행할 것이 없어진다
        p.set_delay(&[], 50);
        assert!(!p.can_redo());
        assert!(!p.redo());
        assert!(p.undo());
        assert_eq!(p.frames.len(), 3);
        assert!(p.frames.iter().all(|f| f.delay_ms == 10));
        // 처음 상태로도 되돌리고 다시 실행할 수 있다
        p.restore_initial();
        assert_eq!(p.frames.len(), 4);
        assert!(p.undo());
        assert_eq!(p.frames.len(), 3);
        assert!(p.redo());
        assert_eq!(p.frames.len(), 4);
        // 새로 불러오면 두 기록 모두 비운다
        assert!(p.undo());
        p.load(vec![solid(1, 1, 0, 10)]);
        assert!(!p.can_undo() && !p.can_redo());
    }

    #[test]
    fn undo_and_redo_after_saving_are_unsaved_changes() {
        // 저장한 뒤 되돌리거나 다시 실행하면 저장한 파일과 달라지므로, 닫을 때 물어야 한다
        let mut p = Project { undo_enabled: true, ..Default::default() };
        p.load((0..3).map(|i| solid(1, 1, i, 10)).collect());
        p.delete(&[0]);
        p.dirty = false;
        assert!(p.undo());
        assert!(p.dirty);
        p.dirty = false;
        assert!(p.redo());
        assert!(p.dirty);
        // 되돌릴 것이 없으면 그대로
        p.dirty = false;
        assert!(!p.redo());
        assert!(!p.dirty);
    }

    #[test]
    fn turning_undo_off_drops_history() {
        // 편집 중에 되돌리기를 끄면 예전 기록을 버려 메모리를 돌려받고,
        // Ctrl+Z가 끈 뒤의 편집을 건너뛰어 옛 상태로 돌아가지 않게 한다
        let mut p = Project { undo_enabled: true, ..Default::default() };
        p.load((0..4).map(|i| solid(64, 64, i, 10)).collect());
        // 픽셀을 바꾸는 편집 두 번: 가운데 상태는 기록에만 있는 픽셀이다
        p.rotate(Rotate::Half);
        p.rotate(Rotate::Half);
        p.delete(&[0]);
        assert!(p.undo());
        let with_history = p.memory_bytes();
        p.set_undo_enabled(false);
        assert!(!p.can_undo() && !p.can_redo());
        assert!(p.memory_bytes() < with_history);
        p.delete(&[0]);
        assert!(!p.undo());
        assert_eq!(p.frames.len(), 3);
        // 다시 켜면 그때부터 기록한다
        p.set_undo_enabled(true);
        p.delete(&[0]);
        assert!(p.undo());
        assert_eq!(p.frames.len(), 3);
    }

    #[test]
    fn turning_undo_off_on_an_empty_timeline_keeps_the_deleted_work() {
        let all = [0, 1, 2];
        let delays = |frames: &[Frame]| frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>();
        let mut p = Project { undo_enabled: true, ..Default::default() };
        p.load((0..3).map(|i| solid(2, 2, i, 10)).collect());
        p.copy(&[0]);
        p.set_delay(&[], 50);
        p.delete(&all);
        assert!(p.set_undo_enabled(false));
        // 마지막 한 단계만 남고 자동 복구에도 그대로 쓴다. 다른 설정을 저장해도 사라지지 않는다.
        assert!(!p.set_undo_enabled(false));
        assert!(p.can_undo() && !p.can_redo() && p.dirty);
        assert_eq!(delays(p.frames_for_autosave()), [50, 50, 50]);
        assert!(p.undo() && !p.can_undo());
        assert_eq!(delays(&p.frames), [50, 50, 50]);
        assert!(p.redo_clears() && p.redo() && p.frames.is_empty());

        // 빈 화면에 붙인 것까지는 차례로 되돌릴 수 있다.
        assert!(p.paste(0) && p.undo_clears());
        assert!(p.undo() && p.frames.is_empty());
        assert!(p.undo());
        assert_eq!(delays(&p.frames), [50, 50, 50]);
        assert!(p.redo() && p.redo());
        assert_eq!(p.frames.len(), 1);

        // 그다음 편집부터는 끈 설정대로 기록하지 않고 옛 상태로 건너뛰지도 않는다.
        p.set_delay(&[], 80);
        assert!(!p.can_undo() && !p.can_redo());
        p.delete(&[0]);
        assert!(!p.undo() && p.frames_for_autosave().is_empty());

        // 새 작업을 열면 남겨 둔 기록도 없다.
        p.set_undo_enabled(true);
        p.load(vec![solid(2, 2, 0, 10)]);
        p.delete(&[0]);
        p.set_undo_enabled(false);
        p.load(vec![solid(2, 2, 9, 10)]);
        assert!(!p.can_undo() && !p.can_redo());
    }

    #[test]
    fn append_is_one_undo_step() {
        let mut p = Project { undo_enabled: true, ..Default::default() };
        p.load((1..=2).map(|d| solid(4, 4, 0, d * 10)).collect());
        let order = |p: &Project| p.frames.iter().map(|f| f.delay_ms / 10).collect::<Vec<_>>();
        assert_eq!(p.append((3..=5).map(|d| solid(4, 4, 0, d * 10)).collect()), Some(vec![2, 3, 4]));
        assert_eq!(order(&p), vec![1, 2, 3, 4, 5]);
        assert!(p.dirty);
        // 한 번 되돌리면 붙이기 전으로
        assert!(p.undo());
        assert_eq!(order(&p), vec![1, 2]);
        assert!(!p.can_undo());
        // 크기가 다르거나 붙일 것이 없으면 그대로
        assert_eq!(p.append(vec![solid(2, 2, 0, 10)]), None);
        assert_eq!(p.append(vec![]), None);
        assert_eq!(order(&p), vec![1, 2]);
        assert!(p.can_redo());
    }

    #[test]
    fn background_edit_keeps_undo_and_rejects_outdated_results() {
        let mut p = Project::default();
        p.set_undo_enabled(true);
        p.load(vec![Frame::from_rgba(1, 1, &[5, 6, 7, 255], 100)]);
        let rev = p.revision;
        let mut summary = p.frame_work();
        summary.project.summary_preview(SummaryOptions { rate: 50, limit_ms: None, time_percent: None });
        assert!(p.finish_work(summary));
        assert!(p.change_scores.is_some());
        assert_eq!(p.revision, rev);
        let mut work = p.frame_work();
        let layer = Overlay {
            rgba: vec![10, 20, 30, 255],
            w: 1,
            h: 1,
            x: 0.,
            y: 0.,
            anim_in: effects::Anim::None,
            anim_out: effects::Anim::None,
            in_ms: 0.,
            out_ms: 0.,
        };
        work.project.overlays(&[], &[layer], tag::INSERT);
        let stale = p.frame_work();
        assert!(p.finish_work(work));
        assert!(!p.finish_work(stale));
        assert_eq!(p.revision, rev + 1);
        assert_eq!(p.frames[0].rgba(), [10, 20, 30, 255]);
        assert!(p.undo());
        assert_eq!(p.frames[0].rgba(), [5, 6, 7, 255]);
        assert!(!p.undo());
        assert!(p.redo());
        let prev = p.frame_work();
        p.load(Vec::new());
        assert!(!p.finish_work(prev));
        assert!(p.frames.is_empty());
    }

    #[test]
    fn static_overlays_share_pixels_but_keep_each_frames_history_and_timing() {
        let mut p = Project { undo_enabled: true, ..Default::default() };
        let frame = solid(24, 3, 0, 10);
        p.load(vec![frame.clone(), frame.duplicate().tagged(tag::FILTER), frame.duplicate().with_delay(30)]);
        let layer = |rgba: [u8; 4]| Overlay {
            rgba: rgba.repeat(20),
            w: 20,
            h: 1,
            x: 0.0,
            y: 1.0,
            anim_in: effects::Anim::None,
            anim_out: effects::Anim::None,
            in_ms: 300.0,
            out_ms: 300.0,
        };
        p.overlays(&[1, 2], &[layer([255, 0, 0, 255]), layer([0, 0, 255, 128])], tag::INSERT);
        assert_eq!(p.frames[0].id, frame.id);
        assert_eq!(p.frames[1].pixels_id(), p.frames[2].pixels_id());
        assert_ne!(p.frames[1].id, p.frames[2].id);
        assert_eq!(p.frames[1].tags, tag::FILTER | tag::INSERT);
        assert_eq!(p.frames[2].tags, tag::INSERT);
        assert_eq!((p.frames[1].delay_ms, p.frames[2].delay_ms), (10, 30));
        assert_eq!(&p.frames[1].rgba()[96..100], &[127, 0, 128, 255]);
        assert!(p.undo() && !p.can_undo());
        assert!(p.frames.iter().all(|f| f.pixels_id() == frame.pixels_id()));
        let revision = p.revision;
        // 지우개로 모두 지운 그림을 적용해도 방금 되돌린 편집을 다시 실행할 수 있어야 한다.
        p.overlays(&[], &[layer([255, 212, 5, 0])], tag::DRAW);
        assert_eq!(p.revision, revision);
        assert!(!p.can_undo() && p.can_redo());
        assert!(p.redo());
        let ids: Vec<_> = p.frames.iter().map(|f| f.id).collect();
        p.overlays(&[], &[layer([255, 212, 5, 0])], tag::DRAW);
        assert_eq!(ids, p.frames.iter().map(|f| f.id).collect::<Vec<_>>());

        // 같은 원본이라도 등장 효과가 있으면 구간 안의 시각에 따라 따로 그린다.
        let mut fade = layer([0, 255, 0, 255]);
        fade.anim_in = effects::Anim::Fade;
        fade.in_ms = 40.0;
        p.overlays(&[1, 2], &[fade], tag::INSERT);
        assert_eq!(p.frames[1].rgba()[97], 32);
        assert_eq!(p.frames[2].rgba()[97], 159);
    }

    #[test]
    fn effect_tags_follow_frames() {
        let mut p = Project { undo_enabled: true, ..Default::default() };
        p.load((0..6).map(|i| solid(2, 2, i * 10, 10)).collect());
        let tags = |p: &Project| p.frames.iter().map(|f| f.tags).collect::<Vec<_>>();
        // 효과를 입힌 프레임에만 그 종류 이름표가 붙는다
        p.apply_filters(&[1, 2], &[Filter::Invert]);
        let dot = Overlay {
            rgba: vec![255; 4],
            w: 1,
            h: 1,
            x: 0.0,
            y: 0.0,
            anim_in: Default::default(),
            anim_out: Default::default(),
            in_ms: 0.0,
            out_ms: 0.0,
        };
        p.overlays(&[2, 4], &[dot], tag::INSERT);
        let (f, i) = (tag::FILTER, tag::INSERT);
        assert_eq!(tags(&p), vec![0, f, f | i, i, i, 0]);
        // 옮기고 지워도 이름표는 프레임과 같이 다니고, 되돌리면 같이 되돌아간다
        p.move_to_end(&[1], false, false);
        assert_eq!(tags(&p), vec![0, f | i, i, i, 0, f]);
        p.delete(&[0]);
        assert_eq!(tags(&p), vec![f | i, i, i, 0, f]);
        assert!(p.undo() && p.undo());
        assert_eq!(tags(&p), vec![0, f, f | i, i, i, 0]);
        // 합치면 합쳐진 프레임들의 이름표를 모두 가진다
        p.merge(&[0, 1]);
        assert_eq!(tags(&p), vec![f, f | i, i, i, 0]);
        assert!(p.undo());
        // 속도를 지키며 지우면 시간을 이어받는 앞 프레임이 이름표도 이어받는다
        p.reduce(&[], ReduceMode::Even, 2, true);
        assert_eq!(tags(&p), vec![f, f | i, i]);
        assert!(p.undo());
        // 줌·화면 전환도 남는다
        let z = ZoomFx {
            region: effects::Region { x: 0, y: 0, w: 1, h: 1, ellipse: false },
            scale: effects::ZoomScale::Full,
            to_center: true,
            shadow: false,
            spread: 0.0,
            total_ms: 10,
            intro_ms: 0,
            outro_ms: 0,
        };
        p.zoom_fx(5, &z);
        p.transition(&[0, 1], TransitionKind::Flash, 10);
        assert_eq!(tags(&p)[5], tag::ZOOM);
        assert_eq!(tags(&p)[0], tag::TRANSITION);
    }

    #[test]
    fn even_odd_and_yoyo() {
        let mut p = Project { undo_enabled: true, ..Default::default() };
        p.load((0..6).map(|i| solid(1, 1, i, 10)).collect());
        p.reduce(&[], ReduceMode::Even, 2, true);
        assert_eq!(p.frames.len(), 3);
        assert!(p.frames.iter().all(|f| f.delay_ms == 20));
        p.yoyo(&[]);
        // 0 1 2 + 1 = 4장
        assert_eq!(p.frames.len(), 4);
        assert!(p.undo());
        assert_eq!(p.frames.len(), 3);
    }

    #[test]
    fn video_summary() {
        let mut p = Project { undo_enabled: true, ..Default::default() };
        // 0,0,0,9,9,9 → 바뀐 곳은 3번(0→9) 하나뿐
        p.load([0u8, 0, 0, 200, 200, 200].iter().map(|&v| solid(4, 4, v, 100)).collect());
        let o = SummaryOptions { rate: 34, limit_ms: None, time_percent: None };
        // 6장의 34% → 3장: 첫 프레임, 바뀐 3번, 그리고 점수가 같은 것 중 앞쪽(1번)
        assert_eq!(p.summary_preview(o).frames, 3);
        p.summarize(o);
        let delays: Vec<u32> = p.frames.iter().map(|f| f.delay_ms).collect();
        assert_eq!(delays, vec![100, 200, 300]); // 총 재생 시간 유지
        assert!(p.undo());
        let o = SummaryOptions { rate: 34, limit_ms: Some(150), time_percent: Some(50) };
        p.summarize(o);
        let delays: Vec<u32> = p.frames.iter().map(|f| f.delay_ms).collect();
        assert_eq!(delays, vec![50, 100, 150]); // 50%로 줄이고 150ms에서 자른다
    }

    #[test]
    fn summary_long_frames_does_not_overflow() {
        let mut p = Project::default();
        p.load((0..3).map(|_| solid(1, 1, 0, 3_000_000_000)).collect());
        let o = SummaryOptions { rate: 1, limit_ms: None, time_percent: None };
        // 90억 ms를 한 장으로 요약한다. 예전에는 시간을 더하다 디버그에서 멈췄다
        assert_eq!(p.summary_plan(o), vec![(0, u32::MAX)]);
        // 최대값으로 자르기 전에 비율을 적용해야 22억 5천만 ms가 된다
        let quarter = SummaryOptions { time_percent: Some(25), ..o };
        assert_eq!(p.summary_plan(quarter), vec![(0, 2_250_000_000)]);
        // 50%인 45억 ms도 u32를 넘으므로 가장 긴 값이 된다 (단순 as u32 변환은 값이 잘린다)
        assert_eq!(p.summary_plan(SummaryOptions { time_percent: Some(50), ..o }), vec![(0, u32::MAX)]);
        assert_eq!(p.summary_plan(SummaryOptions { limit_ms: Some(300), ..o }), vec![(0, 300)]);
        assert_eq!(p.summary_plan(SummaryOptions { limit_ms: Some(0), ..o }), vec![(0, 10)]);
        // 여러 장을 남기면 미리보기 총 시간은 u32보다 길어도 그대로 센다
        let preview = p.summary_preview(SummaryOptions { rate: 100, ..o });
        assert_eq!(preview.frames, 3);
        assert_eq!(preview.total_ms, 9_000_000_000);
        p.summarize(quarter);
        assert_eq!(p.frames.len(), 1);
        assert_eq!(p.frames[0].delay_ms, 2_250_000_000);
    }

    #[test]
    fn zoom_long_frames_stops_at_effect_end() {
        let mut p = Project::default();
        // 왼쪽 위 한 픽셀은 빨강, 나머지는 파랑인 2×2 그림
        let px = [255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255];
        p.load([10, 3_000_000_000, 3_000_000_000, 10].iter().map(|&d| Frame::from_rgba(2, 2, &px, d)).collect());
        let z = ZoomFx {
            region: effects::Region { x: 0, y: 0, w: 1, h: 1, ellipse: false },
            scale: effects::ZoomScale::Full,
            to_center: true,
            shadow: false,
            spread: 0.0,
            total_ms: u32::MAX,
            intro_ms: 0,
            outro_ms: 0,
        };
        // 1번부터 60억 ms를 더하면 효과가 끝난다. 예전에는 더하다 넘치거나 3번까지 효과를 넣었다
        p.zoom_fx(1, &z);
        for i in [1, 2] {
            assert!(p.frames[i].rgba().chunks_exact(4).all(|p| p == [255, 0, 0, 255]));
            assert_eq!(p.frames[i].delay_ms, 3_000_000_000);
        }
        for i in [0, 3] {
            assert_eq!(p.frames[i].rgba(), px.to_vec());
            assert_eq!(p.frames[i].delay_ms, 10);
        }
    }

    #[test]
    fn rotate_and_crop() {
        let px: Vec<u8> = (0..6u8).flat_map(|i| [i, 0, 0, 255]).collect(); // 3x2
        let (w, h, out) = rotate_rgba(3, 2, &px, Rotate::Right);
        assert_eq!((w, h), (2, 3));
        // 오른쪽으로 돌리면 왼쪽 아래(3)가 맨 위 왼쪽으로 온다
        assert_eq!(out[0], 3);
        let mut p = Project::default();
        p.load(vec![Frame::from_rgba(3, 2, &px, 10)]);
        p.crop(1, 0, 2, 2);
        assert_eq!((p.frames[0].width, p.frames[0].height), (2, 2));
        assert_eq!(p.frames[0].rgba()[0], 1);
    }

    #[test]
    fn stretching_a_wide_strip_does_not_need_a_giant_intermediate_image() {
        let px = [72, 89, 185, 255].repeat(16_384);
        let out = resize_rgba(16_384, 1, &px, 32, 16_384, true);
        assert_eq!(out.len(), 32 * 16_384 * 4);
        assert!(out.as_chunks::<4>().0.iter().all(|&p| p == [72, 89, 185, 255]));
    }

    #[test]
    fn resize_and_rotate_are_one_undo_step() {
        let mut p = Project { undo_enabled: true, ..Default::default() };
        p.load(vec![solid(4, 2, 10, 100)]);
        p.resize_rotate(Some(8), Some(4), false, Some(Rotate::Right));
        assert_eq!((p.frames[0].width, p.frames[0].height), (4, 8));
        assert!(p.undo());
        assert_eq!((p.frames[0].width, p.frames[0].height), (4, 2));
        assert!(!p.can_undo());
    }

    #[test]
    fn map_all_and_plain_filters_preserve_shared_pixel_buffers() {
        let f0 = solid(4, 4, 20, 50);
        let f1 = f0.duplicate().with_delay(80).tagged(crate::frame::tag::DRAW);
        let mut p = Project::default();
        p.load(vec![f0, f1]);
        p.resize(8, 8, false);
        assert_eq!(p.frames[0].packed_key(), p.frames[1].packed_key());
        assert_ne!(p.frames[0].id, p.frames[1].id);
        assert_eq!(p.frames[1].delay_ms, 80);
        assert_eq!(p.frames[1].tags, crate::frame::tag::DRAW);

        p.apply_filters(&[], &[Filter::Brightness { value: 20.0 }]);
        assert_eq!(p.frames[0].packed_key(), p.frames[1].packed_key());
        assert_eq!(p.frames[0].rgba()[0], 71);
        assert!(p.frames[0].tags & crate::frame::tag::FILTER != 0);
        assert!(p.frames[1].tags & crate::frame::tag::DRAW != 0);
    }

    #[test]
    fn apply_filters_with_afterimage_keeps_pipeline_order() {
        let f0 = solid(2, 2, 100, 50);
        let f1 = solid(2, 2, 0, 50);
        let mut p = Project::default();
        p.load(vec![f0, f1]);
        p.apply_filters(&[], &[Filter::Brightness { value: 20.0 }, Filter::Afterimage { strength: 50.0 }, Filter::Invert]);
        // 밝게(+51) -> 잔상 -> 반전. 첫 프레임은 잔상이 없어 (100+51)=151 -> 255-151=104
        assert_eq!(p.frames[0].rgba()[0], 104);
        // 둘째 프레임은 밝기 후 51, 첫 프레임(151) 잔상 50% 섞임, 그 뒤 반전
        assert_ne!(p.frames[1].rgba()[0], 255 - 51);
    }
}
