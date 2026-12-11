//! 검색: 이름순 목록을 여러 스레드로 나눠 훑는다 (결과는 처음부터 이름순)

use crate::query::{glob_match, word_match, Kind, Matcher, Query};
use crate::store::{Index, NONE};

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
        let lname = &ix.lower[e.name_off as usize..e.name_off as usize + e.name_len as usize];
        if let Some(exts) = &q.exts {
            let x = ext_of(lname);
            if !exts.iter().any(|e2| e2.as_slice() == x) {
                return false;
            }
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
        if q.terms.is_empty() {
            return true;
        }
        let name: &[u8] = if q.case { &ix.names[e.name_off as usize..e.name_off as usize + e.name_len as usize] } else { lname };
        let mut path_ready = false;
        for t in &q.terms {
            let mut hit = false;
            for a in &t.alts {
                let hay: &[u8] = if a.path && self.need_path {
                    if !path_ready {
                        if q.case {
                            let mut s = String::new();
                            ix.path_into(id, &mut s);
                            pathbuf.clear();
                            pathbuf.extend_from_slice(s.as_bytes());
                        } else {
                            ix.lower_path_into(id, pathbuf);
                        }
                        path_ready = true;
                    }
                    pathbuf
                } else {
                    name
                };
                let ok = match &a.m {
                    Matcher::Sub(f) => f.find(hay).is_some(),
                    Matcher::Word(w) => word_match(w, hay),
                    Matcher::Glob(g) => glob_match(g, hay),
                    Matcher::Regex(r) => r.is_match(hay),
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

pub fn search(ix: &mut Index, q: &Query, sort: SortKey, desc: bool, group: bool) -> Results {
    let t0 = std::time::Instant::now();
    if sort == SortKey::Path {
        ix.path_ranks();
    }
    let ix: &Index = ix;
    let ctx = Ctx { ix, q, need_path: q.needs_path() };
    let order = &ix.by_name;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16);
    let mut rows: Vec<u32> = if order.len() < 50_000 || threads == 1 {
        let mut buf = Vec::new();
        order.iter().copied().filter(|&id| ctx.test(id, &mut buf)).collect()
    } else {
        let chunk = order.len().div_ceil(threads * 4);
        let parts: Vec<Vec<u32>> = std::thread::scope(|s| {
            let ctx = &ctx;
            let handles: Vec<_> = order
                .chunks(chunk)
                .map(|part| {
                    s.spawn(move || {
                        let mut buf = Vec::new();
                        part.iter().copied().filter(|&id| ctx.test(id, &mut buf)).collect::<Vec<u32>>()
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let n = parts.iter().map(|p| p.len()).sum();
        let mut v = Vec::with_capacity(n);
        for p in parts {
            v.extend_from_slice(&p);
        }
        v
    };
    let matched = rows.len();
    match sort {
        SortKey::Name => {}
        SortKey::Path => {
            let r = ix.path_rank.as_ref().unwrap();
            rows.sort_by_key(|&i| r.get(i as usize).copied().unwrap_or(u32::MAX));
        }
        SortKey::Size => {
            // 묶기가 켜져 있으면 시퀀스는 묶음 전체 크기로
            rows.sort_by_key(|&i| {
                let e = &ix.entries[i as usize];
                if group && e.seq != NONE {
                    ix.seqs[e.seq as usize].total_size
                } else {
                    e.size
                }
            })
        }
        SortKey::Date => rows.sort_by_key(|&i| ix.entries[i as usize].mtime),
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
