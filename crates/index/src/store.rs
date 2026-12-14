//! 항목 저장소: 이름 저장소(원본·소문자), 부모 연결, 볼륨별 MFT 번호 → 항목 번호

use crate::fold_into;

pub const NONE: u32 = u32::MAX;

pub const F_DIR: u16 = 1;
pub const F_DELETED: u16 = 2;
pub const F_HIDDEN: u16 = 4;
pub const F_SYSTEM: u16 = 8;
pub const F_ROOT: u16 = 16;
/// 윈도우 내부 시스템 영역($Extend\$Deleted 등) — 보이지 않음. 아래 항목을 가려내려고 번호는 남겨 둠
pub const F_SYSMETA: u16 = 32;

/// NTFS 시스템 파일 번호 0~15 (뿌리 5 는 빼고)
fn is_metafile(frn: u64) -> bool {
    frn < 16 && frn != ROOT_FRN
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entry {
    pub parent: u32,
    pub name_off: u32,
    pub size: u64,
    /// FILETIME
    pub mtime: u64,
    /// 시퀀스 묶음 번호 (없으면 NONE)
    pub seq: u32,
    pub name_len: u16,
    pub flags: u16,
    pub vol: u16,
    pub _pad: u16,
    /// 볼륨 안의 MFT 레코드 번호 (변경 반영용)
    pub frn: u32,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.flags & F_DIR != 0
    }
    pub fn alive(&self) -> bool {
        self.flags & F_DELETED == 0
    }
}

/// MFT 등에서 읽은 날것의 항목 (부모는 MFT 번호로)
#[derive(Clone, Debug)]
pub struct RawRecord {
    pub frn: u64,
    pub parent_frn: u64,
    pub name: String,
    pub dir: bool,
    pub hidden: bool,
    pub system: bool,
    pub size: u64,
    pub mtime: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Volume {
    /// "C:" 또는 폴더 경로(폴더 색인일 때)
    pub label: String,
    pub root: u32,
    /// MFT 레코드 번호 → 항목 번호
    pub frn_map: Vec<u32>,
    pub journal_id: u64,
    pub next_usn: i64,
    pub serial: u64,
}

#[derive(Default)]
pub struct Index {
    pub entries: Vec<Entry>,
    pub names: Vec<u8>,
    pub lower: Vec<u8>,
    pub vols: Vec<Volume>,
    /// 살아 있는 항목의 이름순 (소문자 이름, 그다음 번호)
    pub by_name: Vec<u32>,
    pub seqs: Vec<crate::seq::SeqInfo>,
    /// 실시간 변경을 한꺼번에 반영하는 중 (이름순 목록을 끝에 한 번만 고침)
    pub(crate) batch: Option<Batch>,
    /// 폴더 전체 경로 (경로 검색할 때 한 번 만들어 재사용)
    pub(crate) dirp: Option<DirPaths>,
    pub(crate) seq_dirty: bool,
    pub alive_count: usize,
    /// 이름 저장소 안 버려진 바이트 (이름 바뀐 항목) — 저장할 때 정리
    pub garbage: usize,
}

const ROOT_FRN: u64 = 5;

impl Index {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn name(&self, id: u32) -> &str {
        let e = &self.entries[id as usize];
        // 저장할 때 항상 올바른 UTF-8 만 넣음
        unsafe { std::str::from_utf8_unchecked(&self.names[e.name_off as usize..e.name_off as usize + e.name_len as usize]) }
    }
    pub fn lower_name(&self, id: u32) -> &[u8] {
        let e = &self.entries[id as usize];
        &self.lower[e.name_off as usize..e.name_off as usize + e.name_len as usize]
    }

    fn push_name(&mut self, name: &str) -> (u32, u16) {
        let name = if name.len() > u16::MAX as usize { &name[..name.char_indices().take_while(|(i, _)| *i < 60000).last().map(|x| x.0).unwrap_or(0)] } else { name };
        let off = self.names.len() as u32;
        self.names.extend_from_slice(name.as_bytes());
        fold_into(name, &mut self.lower);
        debug_assert_eq!(self.names.len(), self.lower.len());
        (off, name.len() as u16)
    }

    /// 볼륨(드라이브) 또는 색인할 폴더를 추가하고 뿌리 항목을 만든다
    pub fn add_volume(&mut self, label: &str) -> u16 {
        let vol = self.vols.len() as u16;
        let (off, len) = self.push_name(label.trim_end_matches('\\'));
        let id = self.entries.len() as u32;
        self.entries.push(Entry { parent: NONE, name_off: off, name_len: len, flags: F_DIR | F_ROOT, vol, frn: ROOT_FRN as u32, seq: NONE, ..Default::default() });
        let mut v = Volume { label: label.to_string(), root: id, ..Default::default() };
        v.frn_map = vec![NONE; 6];
        v.frn_map[ROOT_FRN as usize] = id;
        self.vols.push(v);
        self.alive_count += 1;
        vol
    }

    fn map_set(map: &mut Vec<u32>, frn: u64, id: u32) {
        let i = frn as usize;
        if i >= map.len() {
            map.resize(i + 1, NONE);
        }
        map[i] = id;
    }

    /// 한 볼륨의 전체 목록을 한꺼번에 넣는다 (부모가 뒤에 와도 됨). 끝나면 finish() 호출.
    pub fn bulk_load(&mut self, vol: u16, recs: &[RawRecord]) {
        let root = self.vols[vol as usize].root;
        let start = self.entries.len();
        self.entries.reserve(recs.len());
        let est: usize = recs.iter().map(|r| r.name.len()).sum();
        self.names.reserve(est);
        self.lower.reserve(est);
        let max_frn = recs.iter().map(|r| r.frn).max().unwrap_or(0) as usize;
        {
            let m = &mut self.vols[vol as usize].frn_map;
            if m.len() <= max_frn {
                m.resize(max_frn + 1, NONE);
            }
        }
        for r in recs {
            if r.frn == ROOT_FRN {
                continue;
            }
            let (off, len) = self.push_name(&r.name);
            let id = self.entries.len() as u32;
            let mut flags = 0;
            if r.dir {
                flags |= F_DIR;
            }
            if r.hidden {
                flags |= F_HIDDEN;
            }
            if r.system {
                flags |= F_SYSTEM;
            }
            self.entries.push(Entry { parent: NONE, name_off: off, name_len: len, flags, vol, frn: r.frn as u32, size: if r.dir { 0 } else { r.size }, mtime: r.mtime, seq: NONE, _pad: 0 });
            self.vols[vol as usize].frn_map[r.frn as usize] = id;
        }
        // 부모 연결
        let map = &self.vols[vol as usize].frn_map;
        let mut k = 0;
        for r in recs {
            if r.frn == ROOT_FRN {
                continue;
            }
            let id = start + k;
            k += 1;
            let p = map.get(r.parent_frn as usize).copied().unwrap_or(NONE);
            self.entries[id].parent = if p == NONE { root } else { p };
            // 부모가 시스템 파일이거나 색인에 없음(시스템 영역 안쪽) → 표시
            if is_metafile(r.parent_frn) || (p == NONE && r.parent_frn != ROOT_FRN) {
                self.entries[id].flags |= F_SYSMETA;
            }
        }
        // 시스템 영역 아래는 모두 시스템 영역 (예: $Extend\$Deleted\지워진 파일들)
        let n = self.entries.len();
        let mut state = vec![0u8; n - start]; // 0 모름, 1 보통, 2 시스템
        let mut chain: Vec<usize> = Vec::new();
        for i in start..n {
            chain.clear();
            let mut cur = i;
            let verdict = loop {
                if cur < start {
                    break if self.entries[cur].flags & F_SYSMETA != 0 { 2 } else { 1 };
                }
                if state[cur - start] != 0 {
                    break state[cur - start];
                }
                if self.entries[cur].flags & F_SYSMETA != 0 {
                    break 2;
                }
                chain.push(cur);
                let p = self.entries[cur].parent;
                if p == NONE || p == root || chain.len() > 512 {
                    break 1;
                }
                cur = p as usize;
            };
            for &c in &chain {
                state[c - start] = verdict;
            }
            if verdict == 2 {
                state[i - start] = 2;
            }
        }
        let mut hidden = 0;
        for i in start..n {
            if state[i - start] == 2 || self.entries[i].flags & F_SYSMETA != 0 {
                self.entries[i].flags |= F_SYSMETA | F_DELETED;
                hidden += 1;
            }
        }
        // 부모가 없는(지워진 폴더 밑) 항목, 순환은 뿌리로
        self.alive_count += recs.iter().filter(|r| r.frn != ROOT_FRN).count() - hidden;
    }

    /// 대량 적재 뒤: 이름순 정렬, 시퀀스 계산
    pub fn finish(&mut self) {
        self.rebuild_order();
        crate::seq::rebuild(self);
    }

    pub fn rebuild_order(&mut self) {
        let mut v: Vec<u32> = (0..self.entries.len() as u32).filter(|&i| self.entries[i as usize].alive()).collect();
        let lower = &self.lower;
        let ents = &self.entries;
        let key = |i: &u32| {
            let e = &ents[*i as usize];
            &lower[e.name_off as usize..e.name_off as usize + e.name_len as usize]
        };
        // 병렬 정렬: 조각마다 정렬 후 병합
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
        if v.len() > 200_000 && threads > 1 {
            let chunk = v.len().div_ceil(threads);
            std::thread::scope(|s| {
                for part in v.chunks_mut(chunk) {
                    s.spawn(move || part.sort_unstable_by(|a, b| key(a).cmp(key(b)).then(a.cmp(b))));
                }
            });
            // k-way 병합
            let parts: Vec<&[u32]> = v.chunks(chunk).collect();
            let mut out = Vec::with_capacity(v.len());
            let mut pos = vec![0usize; parts.len()];
            let mut heap = std::collections::BinaryHeap::new();
            for (pi, p) in parts.iter().enumerate() {
                if !p.is_empty() {
                    heap.push(std::cmp::Reverse((key(&p[0]), p[0], pi)));
                }
            }
            while let Some(std::cmp::Reverse((_, id, pi))) = heap.pop() {
                out.push(id);
                pos[pi] += 1;
                if let Some(n) = parts[pi].get(pos[pi]) {
                    heap.push(std::cmp::Reverse((key(n), *n, pi)));
                }
            }
            v = out;
        } else {
            v.sort_unstable_by(|a, b| key(a).cmp(key(b)).then(a.cmp(b)));
        }
        self.by_name = v;
        self.dirp = None;
    }

    fn order_pos(&self, id: u32) -> usize {
        let k = self.lower_name(id);
        self.by_name.partition_point(|&o| {
            let ko = self.lower_name(o);
            ko < k || (ko == k && o < id)
        })
    }

    fn order_insert(&mut self, id: u32) {
        if let Some(b) = &mut self.batch {
            b.add.push(id);
            return;
        }
        let p = self.order_pos(id);
        self.by_name.insert(p, id);
    }

    fn order_remove(&mut self, id: u32) {
        if self.batch.is_some() {
            // 이번 묶음에서 넣은 것이면 넣기만 취소
            let b = self.batch.as_mut().unwrap();
            if let Some(i) = b.add.iter().position(|&x| x == id) {
                b.add.swap_remove(i);
                return;
            }
            // 묶음 동안 이름순 목록은 그대로이므로 지금 위치가 끝까지 유효
            let p = self.order_pos(id);
            let hit = self.by_name.get(p) == Some(&id);
            let b = self.batch.as_mut().unwrap();
            if hit {
                b.del_pos.push(p);
            } else {
                b.del_slow.insert(id);
            }
            return;
        }
        let p = self.order_pos(id);
        if self.by_name.get(p) == Some(&id) {
            self.by_name.remove(p);
        } else if let Some(i) = self.by_name.iter().position(|&x| x == id) {
            self.by_name.remove(i);
        }
    }

    // ───────── 실시간 변경 ─────────

    pub fn id_of(&self, vol: u16, frn: u64) -> u32 {
        self.vols[vol as usize].frn_map.get(frn as usize).copied().unwrap_or(NONE)
    }

    /// 새 항목 (이미 있으면 이름·부모·속성 갱신)
    pub fn upsert(&mut self, vol: u16, r: &RawRecord) -> u32 {
        let existing = self.id_of(vol, r.frn);
        if existing != NONE && (self.entries[existing as usize].alive() || self.entries[existing as usize].flags & F_SYSMETA != 0) {
            self.rename(vol, r.frn, r.parent_frn, &r.name);
            self.update(vol, r.frn, r.size, r.mtime);
            return existing;
        }
        let (off, len) = self.push_name(&r.name);
        let id = self.entries.len() as u32;
        let root = self.vols[vol as usize].root;
        let p = self.id_of(vol, r.parent_frn);
        let mut flags = 0;
        if r.dir {
            flags |= F_DIR;
        }
        if r.hidden {
            flags |= F_HIDDEN;
        }
        if r.system {
            flags |= F_SYSTEM;
        }
        // 시스템 영역 안에 생긴 것 (예: 지운 파일이 $Extend\$Deleted 로 옮겨짐) → 번호만 기억, 안 보임
        if self.in_sysmeta(r.parent_frn, p) {
            self.entries.push(Entry { parent: if p == NONE { root } else { p }, name_off: off, name_len: len, flags: flags | F_SYSMETA | F_DELETED, vol, frn: r.frn as u32, size: 0, mtime: r.mtime, seq: NONE, _pad: 0 });
            Self::map_set(&mut self.vols[vol as usize].frn_map, r.frn, id);
            return id;
        }
        self.entries.push(Entry { parent: if p == NONE { root } else { p }, name_off: off, name_len: len, flags, vol, frn: r.frn as u32, size: if r.dir { 0 } else { r.size }, mtime: r.mtime, seq: NONE, _pad: 0 });
        Self::map_set(&mut self.vols[vol as usize].frn_map, r.frn, id);
        if r.dir {
            self.add_dir_path(id); // 새 폴더 → 경로표에 하나만 덧붙임 (전체를 다시 만들지 않음)
        }
        self.order_insert(id);
        self.alive_count += 1;
        self.touched(id);
        id
    }

    pub fn remove(&mut self, vol: u16, frn: u64) {
        let id = self.id_of(vol, frn);
        if id == NONE || !self.entries[id as usize].alive() || self.entries[id as usize].flags & F_ROOT != 0 {
            return;
        }
        self.touched(id);
        self.order_remove(id);
        self.entries[id as usize].flags |= F_DELETED;
        self.garbage += self.entries[id as usize].name_len as usize;
        self.vols[vol as usize].frn_map[frn as usize] = NONE;
        self.alive_count -= 1;
    }

    pub fn rename(&mut self, vol: u16, frn: u64, parent_frn: u64, name: &str) {
        let id = self.id_of(vol, frn);
        if id == NONE {
            return;
        }
        let root = self.vols[vol as usize].root;
        let p = self.id_of(vol, parent_frn);
        let newp = if p == NONE { root } else { p };
        if self.name(id) == name && self.entries[id as usize].parent == newp {
            return;
        }
        // 시스템 영역으로 들어감(지운 파일이 $Deleted 로) / 시스템 영역에서 나옴
        let into = self.in_sysmeta(parent_frn, p);
        let was = self.entries[id as usize].flags & F_SYSMETA != 0;
        if into && !was {
            self.remove(vol, frn);
            self.vols[vol as usize].frn_map[frn as usize] = id; // 번호는 기억
            let e = &mut self.entries[id as usize];
            e.flags |= F_SYSMETA;
            e.parent = newp;
            return;
        }
        if was {
            if into {
                self.entries[id as usize].parent = newp;
                return;
            }
            // 보통 위치로 나옴 → 다시 보이게
            let (off, len) = self.push_name(name);
            let e = &mut self.entries[id as usize];
            e.flags &= !(F_SYSMETA | F_DELETED);
            e.name_off = off;
            e.name_len = len;
            e.parent = newp;
            self.order_insert(id);
            self.alive_count += 1;
            self.touched(id);
            return;
        }
        self.touched(id);
        self.order_remove(id);
        if self.name(id) != name {
            self.garbage += self.entries[id as usize].name_len as usize;
            let (off, len) = self.push_name(name);
            let e = &mut self.entries[id as usize];
            e.name_off = off;
            e.name_len = len;
        }
        self.entries[id as usize].parent = newp;
        self.order_insert(id);
        self.touched(id);
        if self.entries[id as usize].is_dir() {
            self.dirp = None; // 폴더 이름·위치가 바뀌면 아래 경로가 모두 바뀜
        }
    }

    /// 부모(번호 parent_frn, 색인 번호 p)가 시스템 영역인지
    fn in_sysmeta(&self, parent_frn: u64, p: u32) -> bool {
        if is_metafile(parent_frn) {
            return true;
        }
        if p == NONE {
            return parent_frn != ROOT_FRN;
        }
        self.entries[p as usize].flags & F_SYSMETA != 0
    }

    pub fn update(&mut self, vol: u16, frn: u64, size: u64, mtime: u64) {
        let id = self.id_of(vol, frn);
        if id == NONE {
            return;
        }
        let e = &mut self.entries[id as usize];
        if !e.is_dir() {
            e.size = size;
        }
        if mtime != 0 {
            e.mtime = mtime;
        }
        if e.seq != NONE {
            self.seq_dirty = true;
        }
    }

    fn touched(&mut self, id: u32) {
        if crate::seq::is_frame_candidate(self.lower_name(id)) || self.entries[id as usize].seq != NONE {
            self.seq_dirty = true;
        }
    }

    /// 변경이 쌓였으면 시퀀스를 다시 계산 (화면 쪽에서 몇 초마다 호출)
    pub fn seq_dirty(&self) -> bool {
        self.seq_dirty
    }

    pub fn refresh_if_dirty(&mut self) -> bool {
        if self.seq_dirty {
            crate::seq::rebuild(self);
            return true;
        }
        false
    }

    /// 실시간 변경 여러 개를 반영하기 전에 부름 (가운데 끼워 넣기를 매번 하지 않음)
    pub fn begin_batch(&mut self) {
        if self.batch.is_none() {
            self.batch = Some(Batch::default());
        }
    }

    /// 모아 둔 넣기·빼기를 이름순 목록에 한 번에 반영 (병합)
    pub fn end_batch(&mut self) {
        let Some(mut b) = self.batch.take() else { return };
        if b.add.is_empty() && b.del_pos.is_empty() && b.del_slow.is_empty() {
            return;
        }
        fn key(ix: &Index, i: u32) -> &[u8] {
            let e = &ix.entries[i as usize];
            &ix.lower[e.name_off as usize..e.name_off as usize + e.name_len as usize]
        }
        let mut cur = std::mem::take(&mut self.by_name);
        // 1) 빼기: 위치를 알고 있으니 덩어리째 복사
        if !b.del_pos.is_empty() {
            b.del_pos.sort_unstable();
            b.del_pos.dedup();
            let mut out = Vec::with_capacity(cur.len());
            let mut last = 0;
            for &p in &b.del_pos {
                out.extend_from_slice(&cur[last..p]);
                last = p + 1;
            }
            out.extend_from_slice(&cur[last..]);
            cur = out;
        }
        if !b.del_slow.is_empty() {
            cur.retain(|x| !b.del_slow.contains(x));
        }
        // 2) 넣기: 정렬해 두고 이진 탐색으로 자리를 찾아 덩어리째 복사
        if !b.add.is_empty() {
            b.add.sort_unstable_by(|&a, &c| key(self, a).cmp(key(self, c)).then(a.cmp(&c)));
            b.add.dedup();
            let mut out = Vec::with_capacity(cur.len() + b.add.len());
            let mut last = 0;
            for &a in &b.add {
                let ka = key(self, a);
                let p = last + cur[last..].partition_point(|&o| {
                    let ko = key(self, o);
                    ko < ka || (ko == ka && o < a)
                });
                out.extend_from_slice(&cur[last..p]);
                out.push(a);
                last = p;
            }
            out.extend_from_slice(&cur[last..]);
            cur = out;
        }
        self.by_name = cur;
    }

    // ───────── 경로 ─────────

    /// 새 폴더 하나를 경로표에 덧붙이기. 부모를 표에서 못 찾으면 표를 버림(다음에 새로 만듦)
    fn add_dir_path(&mut self, id: u32) {
        let Some(d) = self.dirp.as_mut() else { return };
        let e = self.entries[id as usize];
        let ps = match d.slot.get(e.parent as usize) {
            Some(&s) if s != NONE => s,
            _ => {
                self.dirp = None;
                return;
            }
        };
        let r = e.name_off as usize..e.name_off as usize + e.name_len as usize;
        let name = if d.case { &self.names[r] } else { &self.lower[r] };
        let (pa, pl) = d.span[ps as usize];
        let start = d.buf.len();
        d.buf.extend_from_within(pa as usize..(pa + pl) as usize);
        d.buf.push(b'\\');
        d.buf.extend_from_slice(name);
        let s = d.span.len() as u32;
        d.span.push((start as u32, (d.buf.len() - start) as u32));
        if d.slot.len() <= id as usize {
            d.slot.resize(id as usize + 1, NONE);
        }
        d.slot[id as usize] = s;
        // 경로순 목록에 끼워 넣기 (순위 숫자는 경로순 정렬할 때 다시 매김)
        let key = |x: u32| {
            let (a, l) = d.span[x as usize];
            &d.buf[a as usize..(a + l) as usize]
        };
        let k = key(s);
        let pos = d.order.partition_point(|&o| (key(o), o) < (k, s));
        d.order.insert(pos, s);
        d.rank_dirty = true;
    }

    /// 경로순 순위 다시 매기기 (폴더 수만큼, 빠름)
    pub(crate) fn refresh_dir_rank(&mut self) {
        if let Some(d) = self.dirp.as_mut() {
            if d.rank_dirty {
                d.rank.resize(d.span.len(), 0);
                for (r, &s) in d.order.iter().enumerate() {
                    d.rank[s as usize] = r as u32;
                }
                d.rank_dirty = false;
            }
        }
    }

    /// 모든 폴더의 전체 경로를 한 저장소에 만들어 둠 (case=false 면 소문자)
    pub(crate) fn build_dir_paths(&mut self, case: bool) {
        if matches!(&self.dirp, Some(d) if d.case == case) {
            return;
        }
        let n = self.entries.len();
        let mut slot = vec![NONE; n];
        let mut span: Vec<(u32, u32)> = Vec::new();
        let mut buf: Vec<u8> = Vec::new();
        let mut stack: Vec<u32> = Vec::new();
        for id in 0..n {
            let e = &self.entries[id];
            // 지워진 폴더도 포함 (아래 파일이 아직 남아 있을 수 있음)
            if !e.is_dir() || slot[id] != NONE {
                continue;
            }
            stack.clear();
            let mut cur = id as u32;
            while cur != NONE && slot[cur as usize] == NONE && stack.len() < 256 {
                stack.push(cur);
                cur = self.entries[cur as usize].parent;
            }
            for &d in stack.iter().rev() {
                let de = &self.entries[d as usize];
                let start = buf.len();
                if de.parent != NONE && slot[de.parent as usize] != NONE {
                    let (a, l) = span[slot[de.parent as usize] as usize];
                    buf.extend_from_within(a as usize..(a + l) as usize);
                    buf.push(b'\\');
                }
                let r = de.name_off as usize..de.name_off as usize + de.name_len as usize;
                buf.extend_from_slice(if case { &self.names[r] } else { &self.lower[r] });
                slot[d as usize] = span.len() as u32;
                span.push((start as u32, (buf.len() - start) as u32));
            }
        }
        // 경로순 정렬용: 폴더 경로 순위
        let mut order: Vec<u32> = (0..span.len() as u32).collect();
        {
            let p = |s: u32| {
                let (a, l) = span[s as usize];
                &buf[a as usize..(a + l) as usize]
            };
            order.sort_unstable_by(|&a, &b| p(a).cmp(p(b)).then(a.cmp(&b)));
        }
        let mut rank = vec![0u32; span.len()];
        for (r, &s) in order.iter().enumerate() {
            rank[s as usize] = r as u32;
        }
        self.dirp = Some(DirPaths { case, slot, span, buf, rank, order, rank_dirty: false });
    }

    pub fn path_into(&self, id: u32, out: &mut String) {
        out.clear();
        let mut chain: [u32; 256] = [NONE; 256];
        let mut n = 0;
        let mut cur = id;
        while cur != NONE && n < 256 {
            chain[n] = cur;
            n += 1;
            cur = self.entries[cur as usize].parent;
        }
        for i in (0..n).rev() {
            out.push_str(self.name(chain[i]));
            if i > 0 || self.entries[chain[i] as usize].flags & F_ROOT != 0 {
                out.push('\\');
            }
        }
        if n > 1 && out.ends_with('\\') {
            out.pop();
        }
    }

    pub fn path(&self, id: u32) -> String {
        let mut s = String::new();
        self.path_into(id, &mut s);
        s
    }

    /// 항목이 들어 있는 폴더 경로 (Everything 의 "경로" 열)
    pub fn dir_path(&self, id: u32) -> String {
        let p = self.entries[id as usize].parent;
        if p == NONE {
            String::new()
        } else {
            self.path(p)
        }
    }

    /// 소문자 전체 경로 (검색용)
    pub fn lower_path_into(&self, id: u32, out: &mut Vec<u8>) {
        out.clear();
        let mut chain: [u32; 256] = [NONE; 256];
        let mut n = 0;
        let mut cur = id;
        while cur != NONE && n < 256 {
            chain[n] = cur;
            n += 1;
            cur = self.entries[cur as usize].parent;
        }
        for i in (0..n).rev() {
            out.extend_from_slice(self.lower_name(chain[i]));
            if i > 0 {
                out.push(b'\\');
            }
        }
    }


    pub fn memory_bytes(&self) -> usize {
        self.entries.capacity() * std::mem::size_of::<Entry>()
            + self.names.capacity()
            + self.lower.capacity()
            + self.by_name.capacity() * 4
            + self.vols.iter().map(|v| v.frn_map.capacity() * 4).sum::<usize>()
            + self.seqs.capacity() * std::mem::size_of::<crate::seq::SeqInfo>()
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DirPaths {
    pub case: bool,
    /// 항목 번호 → 폴더 칸 (폴더가 아니거나 나중에 생긴 폴더는 NONE)
    pub slot: Vec<u32>,
    pub span: Vec<(u32, u32)>,
    pub buf: Vec<u8>,
    /// 폴더 칸 → 경로순 순위
    pub rank: Vec<u32>,
    /// 경로순으로 늘어선 폴더 칸
    pub order: Vec<u32>,
    /// 새 폴더가 들어와 순위를 다시 매겨야 함
    pub rank_dirty: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Batch {
    pub add: Vec<u32>,
    /// 뺄 항목의 이름순 목록 위치
    pub del_pos: Vec<usize>,
    /// 위치를 못 찾은 것 (드묾)
    pub del_slow: std::collections::HashSet<u32>,
}

impl DirPaths {
    #[inline]
    pub fn of(&self, id: u32) -> Option<u32> {
        match self.slot.get(id as usize) {
            Some(&s) if s != NONE => Some(s),
            _ => None,
        }
    }
    #[inline]
    pub fn path(&self, s: u32) -> &[u8] {
        let (a, l) = self.span[s as usize];
        &self.buf[a as usize..(a + l) as usize]
    }
}
