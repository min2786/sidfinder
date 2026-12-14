//! 검색: 이름순 목록을 여러 스레드로 나눠 훑는다 (결과는 처음부터 이름순)

use crate::query::{Kind, Matcher, Query};
use crate::store::{DirPaths, Index, NONE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Path,
    Size,
    Date,
}

#[derive(Default)]
pub struct Results {
    /// 화면에 보일 줄 (묶기가 켜져 있으면 시퀀스는 대표 한 줄)
    pub rows: Vec<u32>,
    /// 묶기 전 맞은 개수
    pub matched: usize,
    pub micros: u128,
}

fn ext_of(lower_name: &[u8]) -> &[u8] {
    match memchr::memrchr(b'.', lower_name) {
        Some(i) if i > 0 => &lower_name[i + 1..],
        _ => &[],
    }
}

struct Ctx<'a> {
    ix: &'a Index,
    q: &'a Query,
    need_path: bool,
    dirp: Option<&'a DirPaths>,
    /// 경로 부분일치 항목마다: 폴더 칸별로 "폴더 경로에 이미 있음" 비트
    dir_hits: Vec<Vec<Option<Vec<u64>>>>,
}

#[inline]
fn bit(v: &[u64], i: u32) -> bool {
    v[(i >> 6) as usize] >> (i & 63) & 1 == 1
}

impl<'a> Ctx<'a> {
    #[inline]
    fn test(&self, id: u32, pathbuf: &mut Vec<u8>) -> bool {
        let ix = self.ix;
        let e = &ix.entries[id as usize];
        if !e.alive() || e.parent == NONE {
            return false;
        }
        let q = self.q;
        match q.kind {
            Kind::File if e.is_dir() => return false,
            Kind::Folder if !e.is_dir() => return false,
            _ => {}
        }
        if let Some((a, b)) = q.size {
            if e.size < a || e.size > b {
                return false;
            }
        }
        if let Some((a, b)) = q.date {
            if e.mtime < a || e.mtime >= b {
                return false;
            }
        }
        let r = e.name_off as usize..e.name_off as usize + e.name_len as usize;
        let lname = &ix.lower[r.clone()];
        if let Some(exts) = &q.exts {
            let x = ext_of(lname);
            if !exts.iter().any(|e2| e2.as_slice() == x) {
                return false;
            }
        }
        if q.terms.is_empty() {
            return true;
        }
        let name: &[u8] = if q.case { &ix.names[r] } else { lname };
        let mut path_ready = false;
        let pdir = self.dirp.and_then(|d| d.of(e.parent).map(|s| (d, s)));
        for (ti, t) in q.terms.iter().enumerate() {
            let mut hit = false;
            for (ai, a) in t.alts.iter().enumerate() {
                let ok = if a.path && self.need_path {
                    match (&a.m, pdir) {
                        // 폴더 경로에 이미 있으면 끝, 아니면 "폴더 끝 + \ + 이름" 만 확인
                        (Matcher::Sub(f), Some((d, slot))) => {
                            if let Some(h) = &self.dir_hits[ti][ai] {
                                if bit(h, slot) {
                                    true
                                } else {
                                    let dp = d.path(slot);
                                    let keep = f.needle().len().saturating_sub(1).min(dp.len());
                                    pathbuf.clear();
                                    pathbuf.extend_from_slice(&dp[dp.len() - keep..]);
                                    pathbuf.push(b'\\');
                                    pathbuf.extend_from_slice(name);
                                    path_ready = false;
                                    f.find(pathbuf).is_some()
                                }
                            } else {
                                false
                            }
                        }
                        _ => {
                            if !path_ready {
                                pathbuf.clear();
                                match pdir {
                                    Some((d, slot)) => {
                                        pathbuf.extend_from_slice(d.path(slot));
                                        pathbuf.push(b'\\');
                                        pathbuf.extend_from_slice(name);
                                    }
                                    None if q.case => {
                                        let mut s = String::new();
                                        ix.path_into(id, &mut s);
                                        pathbuf.extend_from_slice(s.as_bytes());
                                    }
                                    None => ix.lower_path_into(id, pathbuf),
                                }
                                path_ready = true;
                            }
                            a.m.is_match(pathbuf)
                        }
                    }
                } else {
                    a.m.is_match(name)
                };
                if ok {
                    hit = true;
                    break;
                }
            }
            if hit == t.neg {
                return false;
            }
        }
        true
    }
}

fn threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16)
}

/// 비트 배열을 여러 스레드로 채우기: f(번호) 가 참이면 1
fn fill_bits(n: usize, f: &(dyn Fn(u32, &mut Vec<u8>) -> bool + Sync)) -> Vec<u64> {
    let words = n.div_ceil(64);
    let mut bits = vec![0u64; words];
    let th = threads();
    let per = if n < 50_000 || th == 1 { words.max(1) } else { words.div_ceil(th * 4).max(1) };
    std::thread::scope(|s| {
        for (ci, part) in bits.chunks_mut(per).enumerate() {
            s.spawn(move || {
                let mut buf = Vec::new();
                let base = ci * per * 64;
                for (wi, w) in part.iter_mut().enumerate() {
                    let lo = base + wi * 64;
                    let hi = (lo + 64).min(n);
                    let mut x = 0u64;
                    for i in lo..hi {
                        if f(i as u32, &mut buf) {
                            x |= 1 << (i - lo);
                        }
                    }
                    *w = x;
                }
            });
        }
    });
    bits
}

/// 검색 전에 필요한 준비(폴더 경로·순위 캐시)가 이미 돼 있는지 — 안 됐으면 쓰기 잠금으로 prepare
pub fn needs_prepare(ix: &Index, q: &Query, sort: SortKey) -> bool {
    let need = q.needs_path() || sort == SortKey::Path;
    match &ix.dirp {
        Some(d) if d.case == q.case => sort == SortKey::Path && d.rank_dirty,
        _ => need,
    }
}

pub fn prepare(ix: &mut Index, q: &Query, sort: SortKey) {
    if q.needs_path() || sort == SortKey::Path {
        ix.build_dir_paths(q.case);
    }
    if sort == SortKey::Path {
        ix.refresh_dir_rank();
    }
}

/// 준비 + 검색 (시험·측정용)
pub fn search(ix: &mut Index, q: &Query, sort: SortKey, desc: bool, group: bool) -> Results {
    let t0 = std::time::Instant::now();
    prepare(ix, q, sort);
    let mut r = search_ro(ix, q, sort, desc, group);
    r.micros = t0.elapsed().as_micros();
    r
}

/// 읽기만 하는 검색 (여러 스레드가 동시에 읽어도 됨). prepare 가 먼저 돼 있어야 경로 검색·경로순이 빠름
pub fn search_ro(ix: &Index, q: &Query, sort: SortKey, desc: bool, group: bool) -> Results {
    let t0 = std::time::Instant::now();
    let need_path = q.needs_path();
    let dirp = if need_path { ix.dirp.as_ref().filter(|d| d.case == q.case) } else { None };
    // 경로 부분일치: 폴더마다 한 번만 확인
    let dir_hits = q
        .terms
        .iter()
        .map(|t| {
            t.alts
                .iter()
                .map(|a| match (&a.m, dirp) {
                    (Matcher::Sub(f), Some(d)) if a.path => Some(fill_bits(d.span.len(), &|s, _| f.find(d.path(s)).is_some())),
                    _ => None,
                })
                .collect()
        })
        .collect();
    let ctx = Ctx { ix, q, need_path, dirp, dir_hits };
    // 1) 저장된 순서대로 훑어 비트로 표시 (메모리를 차례로 읽어 빠름)
    let bits = fill_bits(ix.entries.len(), &|id, buf| ctx.test(id, buf));
    // 2) 이름순 목록에서 표시된 것만
    let mut rows: Vec<u32> = ix.by_name.iter().copied().filter(|&id| bit(&bits, id)).collect();
    let matched = rows.len();
    match sort {
        SortKey::Name => {}
        SortKey::Path => {
            // 이름순인 결과를 폴더 경로 순위로 안정 정렬 → (폴더 경로, 이름) 순
            let d = ix.dirp.as_ref();
            let rank = |id: u32| -> u32 {
                let p = ix.entries[id as usize].parent;
                d.and_then(|d| d.of(p).and_then(|s| d.rank.get(s as usize).copied())).unwrap_or(u32::MAX)
            };
            let mut k: Vec<(u32, u32)> = rows.iter().enumerate().map(|(i, &id)| (rank(id), i as u32)).collect();
            k.sort_unstable();
            rows = k.into_iter().map(|(_, i)| rows[i as usize]).collect();
        }
        SortKey::Size | SortKey::Date => {
            // 정렬 값을 먼저 뽑아 두고 정렬 (항목을 이리저리 읽지 않게). 같으면 이름순 유지
            let size = sort == SortKey::Size;
            let mut k: Vec<(u64, u32)> = rows
                .iter()
                .enumerate()
                .map(|(i, &id)| {
                    let e = &ix.entries[id as usize];
                    // 묶기가 켜져 있으면 시퀀스는 묶음 전체 크기로
                    let v = if !size {
                        e.mtime
                    } else if group && e.seq != NONE {
                        ix.seqs[e.seq as usize].total_size
                    } else {
                        e.size
                    };
                    (v, i as u32)
                })
                .collect();
            k.sort_unstable();
            rows = k.into_iter().map(|(_, i)| rows[i as usize]).collect();
        }
    }
    if desc {
        rows.reverse();
    }
    if group && !ix.seqs.is_empty() {
        let mut seen = vec![false; ix.seqs.len()];
        rows.retain(|&i| {
            let s = ix.entries[i as usize].seq;
            if s == NONE {
                return true;
            }
            if seen[s as usize] {
                return false;
            }
            seen[s as usize] = true;
            true
        });
    }
    Results { rows, matched, micros: t0.elapsed().as_micros() }
}
