//! 검색: 거래처·폴더·파일 이름에 검색어가 모두 들어 있으면 찾음 (대소문자 무시)

use crate::index::{Index, Kind};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Hit {
    /// .max / .aep 파일 (트랙의 한 버전)
    File { track: usize, rel: String, name: String, latest: bool, mtime: i64, size: u64 },
    /// 작업 폴더
    Folder { folder: usize, rel: String, name: String, mtime: i64 },
    /// 출력 이미지 묶음이 있는 폴더
    Output { output: usize, rel: String, count: usize, mtime: i64 },
}

impl Hit {
    fn mtime(&self) -> i64 {
        match self {
            Hit::File { mtime, .. } | Hit::Folder { mtime, .. } | Hit::Output { mtime, .. } => *mtime,
        }
    }
    fn rank(&self) -> u8 {
        match self {
            Hit::File { latest: true, .. } => 0,
            Hit::Folder { .. } => 1,
            Hit::File { .. } => 2,
            Hit::Output { .. } => 3,
        }
    }
}

pub fn terms(q: &str) -> Vec<String> {
    q.split_whitespace().map(|t| t.to_lowercase()).filter(|t| !t.is_empty()).collect()
}

fn matches(hay: &str, terms: &[String]) -> bool {
    let h = hay.to_lowercase();
    terms.iter().all(|t| h.contains(t.as_str()))
}

pub fn search(ix: &Index, q: &str, client: Option<&str>, limit: usize) -> Vec<Hit> {
    let ts = terms(q);
    if ts.is_empty() {
        return vec![];
    }
    let mut hits = vec![];
    for t in &ix.tracks {
        if client.is_some_and(|c| c != t.client) {
            continue;
        }
        for (i, v) in t.versions.iter().enumerate() {
            if matches(&v.rel, &ts) {
                hits.push(Hit::File { track: t.id, rel: v.rel.clone(), name: v.name.clone(), latest: i == 0 && t.kind == Kind::Max, mtime: v.mtime, size: v.size });
            }
        }
    }
    for f in &ix.folders {
        if client.is_some_and(|c| c != f.client) || !f.rel.contains('/') {
            continue;
        }
        if matches(&f.rel, &ts) {
            hits.push(Hit::Folder { folder: f.id, rel: f.rel.clone(), name: f.name.clone(), mtime: f.mtime });
        }
    }
    for o in &ix.outputs {
        if client.is_some_and(|c| c != o.client) {
            continue;
        }
        let names_hit = o.stills.iter().any(|s| matches(&s.rel, &ts));
        if names_hit || matches(&o.dir, &ts) {
            hits.push(Hit::Output { output: o.id, rel: o.dir.clone(), count: o.stills.len() + o.sequences.iter().map(|s| s.count).sum::<usize>(), mtime: o.mtime });
        }
    }
    // 파일 하나가 폴더 이름 때문에 걸린 경우가 많으니, 최신·최근 순으로
    hits.sort_by(|a, b| a.rank().cmp(&b.rank()).then(b.mtime().cmp(&a.mtime())));
    hits.truncate(limit);
    hits
}
