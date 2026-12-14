//! 렌더 시퀀스 묶기: 같은 폴더 · 같은 앞부분 · 같은 확장자 · 연속 번호 이미지

use crate::store::{Index, NONE};
use std::collections::HashMap;

/// 묶을 확장자 (렌더·이미지)
pub const SEQ_EXTS: &[&[u8]] = &[b"png", b"exr", b"jpg", b"jpeg", b"tif", b"tiff", b"tga", b"bmp", b"dpx", b"hdr", b"webp", b"psd", b"cin", b"rla", b"rpf", b"vrimg", b"iff", b"sgi", b"rgb", b"pic", b"dds"];

/// 이 개수 이상이면 묶음
pub const MIN_FRAMES: usize = 5;

#[derive(Clone, Debug, Default)]
pub struct SeqInfo {
    pub parent: u32,
    /// 대표 항목 (가장 작은 번호)
    pub rep: u32,
    pub first: u32,
    pub last: u32,
    pub count: u32,
    /// 첫~끝 사이 빠진 번호 개수 (윈도우 "(N)" 번호는 0)
    pub missing: u32,
    /// 0 이면 "이름 (N)" 형식
    pub digits: u8,
    pub prefix_len: u16,
    pub total_size: u64,
    pub max_mtime: u64,
}

/// 소문자 이름 → (앞부분 길이, 번호, 자리 수, 확장자 시작)
pub fn split_frame(lower: &[u8]) -> Option<(usize, u32, u8, usize)> {
    let dot = memchr::memrchr(b'.', lower)?;
    if dot == 0 {
        return None;
    }
    let ext = &lower[dot + 1..];
    if !SEQ_EXTS.contains(&ext) {
        return None;
    }
    let stem = &lower[..dot];
    if stem.ends_with(b")") {
        let open = memchr::memrchr(b'(', stem)?;
        let num = &stem[open + 1..stem.len() - 1];
        if open >= 1 && stem[open - 1] == b' ' && !num.is_empty() && num.len() <= 6 && num.iter().all(|b| b.is_ascii_digit()) {
            let n: u32 = std::str::from_utf8(num).ok()?.parse().ok()?;
            return Some((open + 1, n, 0, dot + 1));
        }
        return None;
    }
    let digits = stem.iter().rev().take_while(|b| b.is_ascii_digit()).count();
    if !(3..=8).contains(&digits) {
        return None;
    }
    let p = stem.len() - digits;
    let n: u32 = std::str::from_utf8(&stem[p..]).ok()?.parse().ok()?;
    Some((p, n, digits as u8, dot + 1))
}

pub fn is_frame_candidate(lower: &[u8]) -> bool {
    split_frame(lower).is_some()
}

/// 시퀀스 계산 결과 (읽기 잠금으로 계산 → 쓰기 잠금으로 짧게 반영)
pub struct Plan {
    seqs: Vec<SeqInfo>,
    assign: Vec<(u32, u32)>,
}

pub fn rebuild(ix: &mut Index) {
    let p = compute(ix);
    apply(ix, p);
}

pub fn compute(ix: &Index) -> Plan {
    let mut groups: HashMap<(u32, &[u8], &[u8], u8), Vec<(u32, u32)>> = HashMap::new();
    for (id, e) in ix.entries.iter().enumerate() {
        if !e.alive() || e.is_dir() {
            continue;
        }
        let lower = &ix.lower[e.name_off as usize..e.name_off as usize + e.name_len as usize];
        if let Some((p, n, d, x)) = split_frame(lower) {
            groups.entry((e.parent, &lower[..p], &lower[x..], d)).or_default().push((n, id as u32));
        }
    }
    let mut seqs = vec![];
    let mut assign: Vec<(u32, u32)> = vec![];
    for ((parent, prefix, _ext, digits), mut members) in groups {
        if members.len() < MIN_FRAMES {
            continue;
        }
        members.sort_unstable();
        members.dedup_by_key(|m| m.0);
        let first = members[0].0;
        let last = members[members.len() - 1].0;
        let span = (last - first + 1) as u64;
        let sid = seqs.len() as u32;
        let mut total = 0u64;
        let mut mt = 0u64;
        for &(_, id) in &members {
            let e = &ix.entries[id as usize];
            total += e.size;
            mt = mt.max(e.mtime);
            assign.push((id, sid));
        }
        seqs.push(SeqInfo {
            parent,
            rep: members[0].1,
            first,
            last,
            count: members.len() as u32,
            missing: if digits == 0 { 0 } else { (span - members.len() as u64) as u32 },
            digits,
            prefix_len: prefix.len() as u16,
            total_size: total,
            max_mtime: mt,
        });
    }
    Plan { seqs, assign }
}

pub fn apply(ix: &mut Index, p: Plan) {
    for e in ix.entries.iter_mut() {
        e.seq = NONE;
    }
    // 같은 번호가 두 번 있으면(대소문자만 다른 이름) 하나만 묶음에 들어감
    for (id, sid) in p.assign {
        if let Some(e) = ix.entries.get_mut(id as usize) {
            e.seq = sid;
        }
    }
    ix.seqs = p.seqs;
    ix.seq_dirty = false;
}

/// 화면에 보일 묶음 이름: "003_261202_[0000-0119].png", "new ([1-1874]).png"
pub fn display_name(ix: &Index, sid: u32) -> String {
    let s = &ix.seqs[sid as usize];
    let name = ix.name(s.rep);
    let pre = &name[..(s.prefix_len as usize).min(name.len())];
    let ext = name.rsplit('.').next().unwrap_or("");
    if s.digits == 0 {
        format!("{pre}[{}-{}]).{ext}", s.first, s.last)
    } else {
        let w = s.digits as usize;
        format!("{pre}[{:0w$}-{:0w$}].{ext}", s.first, s.last)
    }
}

/// 묶음 안 특정 번호의 파일 이름
pub fn frame_name(ix: &Index, sid: u32, n: u32) -> String {
    let s = &ix.seqs[sid as usize];
    let name = ix.name(s.rep);
    let pre = &name[..(s.prefix_len as usize).min(name.len())];
    let ext = name.rsplit('.').next().unwrap_or("");
    if s.digits == 0 {
        format!("{pre}{n}).{ext}")
    } else {
        format!("{pre}{n:0w$}.{ext}", w = s.digits as usize)
    }
}

/// 묶음의 프레임 항목들 (번호순)
pub fn members(ix: &Index, sid: u32) -> Vec<(u32, u32)> {
    let s = &ix.seqs[sid as usize];
    let mut v: Vec<(u32, u32)> = ix
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.seq == sid && e.parent == s.parent && e.alive())
        .filter_map(|(id, _)| split_frame(ix.lower_name(id as u32)).map(|(_, n, _, _)| (n, id as u32)))
        .collect();
    v.sort_unstable();
    v
}

/// 빠진 번호 목록 (최대 limit 개)
pub fn missing_list(ix: &Index, sid: u32, limit: usize) -> Vec<u32> {
    let s = &ix.seqs[sid as usize];
    if s.digits == 0 || s.missing == 0 {
        return vec![];
    }
    let have: std::collections::HashSet<u32> = members(ix, sid).into_iter().map(|x| x.0).collect();
    (s.first..=s.last).filter(|n| !have.contains(n)).take(limit).collect()
}
