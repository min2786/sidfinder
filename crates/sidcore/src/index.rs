//! work 폴더를 훑어서 거래처 → 작업 폴더 → 씬(트랙) → 버전, 출력 묶음을 만든다.

use crate::names::{parse_file_stem, parse_folder, NameInfo, Ymd};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

// ───────────────────────── 설정 ─────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanConfig {
    pub root: PathBuf,
    /// 건너뛸 폴더 이름 (대소문자 무시, 정확히 같은 이름)
    pub skip_names: Vec<String>,
    /// 이 글자로 끝나는 폴더는 건너뜀
    pub skip_suffixes: Vec<String>,
    /// 이 글자로 시작하는 폴더는 건너뜀
    pub skip_prefixes: Vec<String>,
}

impl ScanConfig {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect();
        ScanConfig {
            root: root.into(),
            skip_names: v(&[
                "hdri", "ies", "_공용소재", "auto-save", "adobe after effects auto-save", "ac footage",
                "textures", "texture", "texture and hdri", "map", "maps", "fills", "$recycle.bin", ".git",
            ]),
            skip_suffixes: v(&["_phoenix_frames", "_phoenix2_frames", ".fbm", "_map", "_textures", "-utc", " logs", "_cache"]),
            skip_prefixes: v(&["uploads_files_", "."]),
        }
    }

    pub fn skips(&self, dir_name: &str) -> bool {
        let n = dir_name.to_lowercase();
        self.skip_names.iter().any(|s| *s == n)
            || self.skip_suffixes.iter().any(|s| n.ends_with(s.as_str()))
            || self.skip_prefixes.iter().any(|s| n.starts_with(s.as_str()))
    }
}

// ───────────────────────── 파일 종류 ─────────────────────────

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Max,
    Ae,
    Image,
    Video,
    Cad,
    Archive,
    Other,
}

pub fn kind_of(ext: &str) -> Kind {
    match ext.to_lowercase().as_str() {
        "max" => Kind::Max,
        "aep" => Kind::Ae,
        "png" | "jpg" | "jpeg" | "exr" | "tif" | "tiff" | "tga" | "bmp" | "webp" => Kind::Image,
        "mp4" | "mov" | "avi" => Kind::Video,
        "stp" | "step" | "stl" | "dwg" | "igs" | "iges" | "x_t" | "sldprt" | "sldasm" | "3dm" | "obj" | "fbx" => Kind::Cad,
        "zip" | "rar" | "7z" => Kind::Archive,
        _ => Kind::Other,
    }
}

// ───────────────────────── 결과 구조 ─────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct Version {
    /// root 기준 상대 경로 ('/' 구분)
    pub rel: String,
    pub name: String,
    pub date: Option<Ymd>,
    pub rev: u32,
    pub size: u64,
    pub mtime: i64,
    pub warn: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Track {
    pub id: usize,
    pub client: String,
    pub folder: usize,
    /// 파일이 있는 폴더 (상대 경로)
    pub dir: String,
    pub key: String,
    pub scene: Option<String>,
    pub desc: String,
    pub kind: Kind,
    /// 최신이 앞
    pub versions: Vec<Version>,
    /// 이 트랙과 연결된 출력 묶음 id
    pub outputs: Vec<usize>,
}

impl Track {
    pub fn latest(&self) -> &Version {
        &self.versions[0]
    }
    pub fn total_size(&self) -> u64 {
        self.versions.iter().map(|v| v.size).sum()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum LinkHow {
    /// 확실함: 이유
    Sure { reason: String },
    /// 추정: 점수 0~100, 근거
    Guess { score: u32, reasons: Vec<String> },
    None,
}

#[derive(Debug, Clone, Serialize)]
pub struct Link {
    pub max: Option<String>,
    pub how: LinkHow,
    /// 그 다음 후보들 (미연결·추정일 때 보여줌)
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Still {
    pub rel: String,
    pub name: String,
    pub size: u64,
    pub mtime: i64,
    pub link: Link,
}

#[derive(Debug, Clone, Serialize)]
pub struct Sequence {
    pub prefix: String,
    pub ext: String,
    pub first: u32,
    pub last: u32,
    pub count: usize,
    pub digits: usize,
    pub missing: Vec<u32>,
    pub link: Link,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputSet {
    pub id: usize,
    pub client: String,
    pub folder: usize,
    pub dir: String,
    pub mtime: i64,
    pub sequences: Vec<Sequence>,
    pub stills: Vec<Still>,
    pub videos: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkFolder {
    pub id: usize,
    pub client: String,
    /// 상대 경로 (거래처 바로 아래 폴더, 또는 거래처 폴더 자체)
    pub rel: String,
    pub name: String,
    pub date: Option<Ymd>,
    pub label: String,
    pub mtime: i64,
    pub tracks: Vec<usize>,
    pub outputs: Vec<usize>,
    /// 거래처에서 받은 설계 파일 (stp 등)
    pub received: Vec<String>,
    /// 보낸 것으로 보이는 압축 파일
    pub archives: Vec<String>,
    pub image_count: usize,
    /// 거래처가 보낸 참고 이미지 (카톡 사진, 화면 캡처)
    pub references: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Client {
    pub name: String,
    pub mtime: i64,
    pub folders: Vec<usize>,
    pub max_count: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Stats {
    pub files: usize,
    pub max_files: usize,
    pub max_bytes: u64,
    pub images: usize,
    pub warnings: usize,
    pub skipped_dirs: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Index {
    pub root: String,
    pub clients: Vec<Client>,
    pub folders: Vec<WorkFolder>,
    pub tracks: Vec<Track>,
    pub outputs: Vec<OutputSet>,
    pub stats: Stats,
}

/// 사용자가 직접 확정한 연결: 이미지 또는 출력 폴더(상대 경로) → .max (상대 경로)
pub type ManualLinks = HashMap<String, String>;

// ───────────────────────── 스캔 ─────────────────────────

#[derive(Debug, Clone)]
struct Raw {
    rel: String,
    dir: String,
    name: String,
    stem: String,
    kind: Kind,
    size: u64,
    mtime: i64,
}

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

fn parent_rel(rel: &str) -> String {
    match rel.rfind('/') {
        Some(i) => rel[..i].to_string(),
        None => String::new(),
    }
}

fn first_seg(rel: &str) -> &str {
    rel.split('/').next().unwrap_or("")
}

/// 거래처 폴더 기준 작업 폴더 상대 경로 (client/xxx), 거래처 바로 아래 파일이면 client
fn folder_rel_of(dir: &str) -> String {
    let segs: Vec<&str> = dir.split('/').collect();
    if segs.len() >= 2 {
        format!("{}/{}", segs[0], segs[1])
    } else {
        segs[0].to_string()
    }
}

/// 출력 폴더에 남긴 원본 기록 파일 이름
pub const ORIGIN_FILE: &str = "_원본.txt";

/// 원본 기록 파일 내용(.max 경로)을 root 기준 상대 경로로
pub fn origin_to_rel(root: &Path, content: &str) -> Option<String> {
    let line = content.lines().map(|l| l.trim().trim_start_matches('\u{feff}')).find(|l| l.to_lowercase().ends_with(".max"))?;
    let p = PathBuf::from(line);
    let norm = |s: &str| s.replace('\\', "/").to_lowercase();
    let r = norm(&root.to_string_lossy());
    let l = norm(line);
    if p.is_absolute() || line.contains(':') {
        let r = r.trim_end_matches('/').to_string() + "/";
        if l.starts_with(&r) {
            return Some(line.replace('\\', "/")[r.len()..].to_string());
        }
        return None;
    }
    Some(line.replace('\\', "/"))
}

fn walk(cfg: &ScanConfig, stats: &mut Stats, origins: &mut HashMap<String, String>) -> Vec<Raw> {
    let mut out = vec![];
    let root = cfg.root.clone();
    let mut skipped = 0usize;
    let it = WalkDir::new(&root).min_depth(1).follow_links(false).into_iter().filter_entry(|e| {
        if e.file_type().is_dir() {
            let name = e.file_name().to_string_lossy();
            if cfg.skips(&name) {
                skipped += 1;
                return false;
            }
        }
        true
    });
    for e in it.flatten() {
        if !e.file_type().is_file() || e.depth() < 2 {
            continue; // work 바로 아래 낱개 파일은 거래처가 없음
        }
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let (stem, ext) = match name.rfind('.') {
            Some(i) if i > 0 => (name[..i].to_string(), name[i + 1..].to_string()),
            _ => (name.clone(), String::new()),
        };
        let kind = kind_of(&ext);
        if name == ORIGIN_FILE {
            if let Ok(c) = std::fs::read_to_string(p) {
                if let Some(m) = origin_to_rel(&root, &c) {
                    origins.insert(parent_rel(&rel_of(&root, p)), m);
                }
            }
            continue;
        }
        if kind == Kind::Other {
            continue;
        }
        let md = match e.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let rel = rel_of(&root, p);
        out.push(Raw { dir: parent_rel(&rel), rel, name, stem, kind, size: md.len(), mtime });
    }
    stats.skipped_dirs = skipped;
    out
}

// ───────────────────────── 시퀀스 ─────────────────────────

/// "name_0012" / "name.0012" / "name0012" → ("name_", 12, 4)
fn split_frame(stem: &str) -> Option<(String, u32, usize)> {
    // 윈도우가 붙인 번호 "new (12)"
    if let Some(inner) = stem.strip_suffix(')') {
        if let Some(i) = inner.rfind(" (") {
            let n = &inner[i + 2..];
            if !n.is_empty() && n.len() <= 6 && n.bytes().all(|b| b.is_ascii_digit()) {
                return Some((format!("{} (", &inner[..i]), n.parse().ok()?, 0));
            }
        }
    }
    let digits = stem.bytes().rev().take_while(|b| b.is_ascii_digit()).count();
    if digits < 3 || digits > 6 {
        return None;
    }
    let (p, n) = stem.split_at(stem.len() - digits);
    Some((p.to_string(), n.parse().ok()?, digits))
}

// ───────────────────────── 만들기 ─────────────────────────

pub fn build(cfg: &ScanConfig, manual: &ManualLinks) -> Index {
    let mut stats = Stats::default();
    let mut origins = HashMap::new();
    let raws = walk(cfg, &mut stats, &mut origins);
    stats.files = raws.len();
    build_from(cfg.root.to_string_lossy().to_string(), raws, manual, &origins, stats)
}

fn build_from(root: String, raws: Vec<Raw>, manual: &ManualLinks, origins: &HashMap<String, String>, mut stats: Stats) -> Index {
    // 작업 폴더
    let mut folder_ids: BTreeMap<String, usize> = BTreeMap::new();
    let mut folders: Vec<WorkFolder> = vec![];
    for r in &raws {
        let frel = folder_rel_of(&r.dir);
        let id = *folder_ids.entry(frel.clone()).or_insert_with(|| {
            let client = first_seg(&frel).to_string();
            let name = if frel.contains('/') { frel[client.len() + 1..].to_string() } else { "(거래처 폴더)".to_string() };
            let fi = parse_folder(&name);
            folders.push(WorkFolder {
                id: folders.len(),
                client,
                rel: frel.clone(),
                date: if frel.contains('/') { fi.date } else { None },
                label: fi.label,
                name,
                mtime: 0,
                tracks: vec![],
                outputs: vec![],
                received: vec![],
                archives: vec![],
                image_count: 0,
                references: vec![],
            });
            folders.len() - 1
        });
        let f = &mut folders[id];
        if matches!(r.kind, Kind::Max | Kind::Ae | Kind::Image | Kind::Video) {
            f.mtime = f.mtime.max(r.mtime);
        }
        match r.kind {
            Kind::Cad => f.received.push(r.rel.clone()),
            Kind::Archive => f.archives.push(r.rel.clone()),
            Kind::Image if is_reference(&r.name) => f.references.push(r.rel.clone()),
            Kind::Image => f.image_count += 1,
            _ => {}
        }
    }

    // 트랙: (폴더 경로, 종류, 키)
    let mut track_map: BTreeMap<(String, u8, String), Vec<(&Raw, NameInfo)>> = BTreeMap::new();
    for r in raws.iter().filter(|r| matches!(r.kind, Kind::Max | Kind::Ae)) {
        let ni = parse_file_stem(&r.stem);
        let key = if ni.track.is_empty() && ni.date.is_none() { r.stem.clone() } else { ni.track.clone() };
        let k = if r.kind == Kind::Max { 0 } else { 1 };
        track_map.entry((r.dir.clone(), k, key)).or_default().push((r, ni));
        if r.kind == Kind::Max {
            stats.max_files += 1;
            stats.max_bytes += r.size;
        }
    }
    let mut tracks: Vec<Track> = vec![];
    for ((dir, k, key), mut items) in track_map {
        // 최신: 날짜 → 같은 날 순번 → 수정 시각
        // 복사본·테스트 파일은 최신으로 치지 않음
        let plain = |ni: &NameInfo| ni.warn.is_none() as u8;
        items.sort_by(|a, b| {
            let ka = (plain(&a.1), a.1.date.unwrap_or(0), a.1.rev, a.0.mtime);
            let kb = (plain(&b.1), b.1.date.unwrap_or(0), b.1.rev, b.0.mtime);
            kb.cmp(&ka)
        });
        let (first_raw, first_ni) = (&items[0].0, &items[0].1);
        let folder = folder_ids[&folder_rel_of(&dir)];
        let versions: Vec<Version> = items
            .iter()
            .map(|(r, ni)| Version {
                rel: r.rel.clone(),
                name: r.name.clone(),
                date: ni.date,
                rev: ni.rev,
                size: r.size,
                mtime: r.mtime,
                warn: ni.warn.clone(),
            })
            .collect();
        stats.warnings += versions.iter().filter(|v| v.warn.is_some()).count();
        let id = tracks.len();
        tracks.push(Track {
            id,
            client: first_seg(&dir).to_string(),
            folder,
            dir,
            scene: first_ni.scene.clone(),
            desc: if first_ni.desc.is_empty() && first_ni.scene.is_none() { key.clone() } else { first_ni.desc.clone() },
            key,
            kind: if k == 0 { Kind::Max } else { Kind::Ae },
            versions,
            outputs: vec![],
        });
        let _ = first_raw;
        folders[folder].tracks.push(id);
    }

    // .max 찾기용: 거래처별 목록, 이름(확장자 뺀 것) → 경로
    let mut max_by_client: HashMap<String, Vec<&Raw>> = HashMap::new();
    let mut max_by_stem: HashMap<(String, String), String> = HashMap::new();
    for r in raws.iter().filter(|r| r.kind == Kind::Max) {
        let c = first_seg(&r.rel).to_string();
        max_by_client.entry(c.clone()).or_default().push(r);
        max_by_stem.insert((c, r.stem.to_lowercase()), r.rel.clone());
    }
    let max_info: HashMap<&str, &Raw> = raws.iter().filter(|r| r.kind == Kind::Max).map(|r| (r.rel.as_str(), r)).collect();

    // 출력 묶음: 이미지가 있는 폴더마다
    let mut by_dir: BTreeMap<String, Vec<&Raw>> = BTreeMap::new();
    for r in raws.iter().filter(|r| matches!(r.kind, Kind::Image | Kind::Video) && !is_reference(&r.name)) {
        by_dir.entry(r.dir.clone()).or_default().push(r);
    }
    let mut outputs: Vec<OutputSet> = vec![];
    for (dir, files) in by_dir {
        let client = first_seg(&dir).to_string();
        let folder = folder_ids[&folder_rel_of(&dir)];
        let sure_dir = sure_link_for_dir(&dir, &client, &max_by_stem, manual, origins);

        // 시퀀스로 묶기
        let mut groups: BTreeMap<(String, String, usize), Vec<(u32, &Raw)>> = BTreeMap::new();
        let mut loose: Vec<&Raw> = vec![];
        for r in files.iter().filter(|r| r.kind == Kind::Image) {
            match split_frame(&r.stem) {
                Some((p, n, d)) => groups.entry((p, ext_of(&r.name), d)).or_default().push((n, r)),
                None => loose.push(r),
            }
        }
        let mut sequences = vec![];
        for ((prefix, ext, digits), mut fr) in groups {
            if fr.len() < 5 {
                loose.extend(fr.iter().map(|x| x.1));
                continue;
            }
            fr.sort_by_key(|x| x.0);
            let first = fr[0].0;
            let last = fr[fr.len() - 1].0;
            let have: std::collections::HashSet<u32> = fr.iter().map(|x| x.0).collect();
            // 윈도우 번호 "(N)" 는 지운 사본일 수 있어 빠진 프레임으로 보지 않음
            let missing: Vec<u32> = if digits == 0 { vec![] } else { (first..=last).filter(|n| !have.contains(n)).take(500).collect() };
            let link = sure_dir.clone().unwrap_or_else(|| {
                // 접두어가 .max 이름과 같으면 확실
                let p = prefix.trim_end_matches(['_', '.', '-']).to_lowercase();
                match max_by_stem.get(&(client.clone(), p)) {
                    Some(m) => Link { max: Some(m.clone()), how: LinkHow::Sure { reason: "파일 이름이 원본 .max 이름과 같음".into() }, candidates: vec![] },
                    None => {
                        let t = fr.iter().map(|x| x.1.mtime).min().unwrap_or(0);
                        guess(&dir, t, max_by_client.get(&client), &max_info)
                    }
                }
            });
            sequences.push(Sequence { prefix, ext, first, last, count: fr.len(), digits, missing, link });
        }
        loose.sort_by(|a, b| a.name.cmp(&b.name));
        let stills: Vec<Still> = loose
            .iter()
            .map(|r| {
                let link = if let Some(m) = manual.get(&r.rel) {
                    Link { max: Some(m.clone()), how: LinkHow::Sure { reason: "직접 확인함".into() }, candidates: vec![] }
                } else if let Some(l) = &sure_dir {
                    l.clone()
                } else {
                    guess(&dir, r.mtime, max_by_client.get(&client), &max_info)
                };
                Still { rel: r.rel.clone(), name: r.name.clone(), size: r.size, mtime: r.mtime, link }
            })
            .collect();
        stats.images += files.iter().filter(|r| r.kind == Kind::Image).count();
        let videos = files.iter().filter(|r| r.kind == Kind::Video).map(|r| r.rel.clone()).collect();
        let id = outputs.len();
        outputs.push(OutputSet { id, client, folder, mtime: files.iter().map(|r| r.mtime).max().unwrap_or(0), dir, sequences, stills, videos });
        folders[folder].outputs.push(id);
    }

    // 트랙 ↔ 출력 연결
    let mut track_of_max: HashMap<String, usize> = HashMap::new();
    for t in &tracks {
        for v in &t.versions {
            track_of_max.insert(v.rel.clone(), t.id);
        }
    }
    for o in &outputs {
        let mut linked: Vec<usize> = vec![];
        for m in o.sequences.iter().map(|s| &s.link).chain(o.stills.iter().map(|s| &s.link)) {
            if let Some(t) = m.max.as_ref().and_then(|p| track_of_max.get(p)) {
                if !linked.contains(t) {
                    linked.push(*t);
                }
            }
        }
        for t in linked {
            tracks[t].outputs.push(o.id);
        }
    }

    // 거래처
    let mut clients: BTreeMap<String, Client> = BTreeMap::new();
    for f in &folders {
        let c = clients.entry(f.client.clone()).or_insert_with(|| Client { name: f.client.clone(), mtime: 0, folders: vec![], max_count: 0 });
        c.mtime = c.mtime.max(f.mtime);
        c.folders.push(f.id);
        c.max_count += f.tracks.iter().filter(|t| tracks[**t].kind == Kind::Max).map(|t| tracks[*t].versions.len()).sum::<usize>();
    }
    let mut clients: Vec<Client> = clients.into_values().collect();
    clients.sort_by(|a, b| b.mtime.cmp(&a.mtime));
    for c in &mut clients {
        c.folders.sort_by(|a, b| folders[*b].mtime.cmp(&folders[*a].mtime));
    }

    Index { root, clients, folders, tracks, outputs, stats }
}

/// 출력물이 아니라 받은 참고 이미지로 보는 이름: 카톡 사진, 화면 캡처
pub fn is_reference(name: &str) -> bool {
    let n = name.to_lowercase();
    if n.starts_with("kakaotalk_") || n.starts_with("screenshot") || n.starts_with("스크린샷") || n.starts_with("화면 캡처") || n.starts_with("image_") && n.contains("kakao") {
        return true;
    }
    // "2024-11-12 15 21 32.png" 같은 캡처 도구 이름
    let b = n.as_bytes();
    b.len() >= 19 && b[4] == b'-' && b[7] == b'-' && b[10] == b' ' && b[..4].iter().all(|c| c.is_ascii_digit())
}

fn ext_of(name: &str) -> String {
    name.rsplit('.').next().unwrap_or("").to_lowercase()
}

/// 폴더 단위로 확실한 연결: 직접 확인, _원본.txt, 폴더 이름 = .max 이름 (렌더 모니터 규칙 render\파일이름\)
fn sure_link_for_dir(
    dir: &str,
    client: &str,
    max_by_stem: &HashMap<(String, String), String>,
    manual: &ManualLinks,
    origins: &HashMap<String, String>,
) -> Option<Link> {
    if let Some(m) = manual.get(dir) {
        return Some(Link { max: Some(m.clone()), how: LinkHow::Sure { reason: "직접 확인함".into() }, candidates: vec![] });
    }
    if let Some(m) = origins.get(dir) {
        return Some(Link { max: Some(m.clone()), how: LinkHow::Sure { reason: "_원본.txt 기록".into() }, candidates: vec![] });
    }
    let last = dir.rsplit('/').next().unwrap_or("").to_lowercase();
    let mut names = vec![last.clone()];
    for suf in ["_preview", "_alpha"] {
        if let Some(s) = last.strip_suffix(suf) {
            names.push(s.to_string());
        }
    }
    if let Some(i) = last.rfind("_v") {
        if last[i + 2..].bytes().all(|b| b.is_ascii_digit()) && i + 2 < last.len() {
            names.push(last[..i].to_string());
        }
    }
    for n in names {
        if let Some(m) = max_by_stem.get(&(client.to_string(), n)).filter(|m| parent_rel(m) != dir) {
            return Some(Link { max: Some(m.clone()), how: LinkHow::Sure { reason: "출력 폴더 이름이 원본 .max 이름과 같음".into() }, candidates: vec![] });
        }
    }
    None
}

const HOUR: f64 = 3_600_000.0;
/// 이름 속 날짜는 한국 시간 기준
const KST_OFFSET_MS: i64 = 9 * 3_600_000;

/// YYMMDD 00:00 (한국 시간) → epoch ms
pub fn ymd_to_ms(d: Ymd) -> i64 {
    let (y, m, dd) = (2000 + (d / 10000) as i64, ((d / 100) % 100) as i64, (d % 100) as i64);
    // civil date → days since 1970-01-01 (Howard Hinnant)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86_400_000 - KST_OFFSET_MS
}

struct MaxRef<'a> {
    raw: &'a Raw,
    /// 이 버전을 만든 날 (이름 속 날짜)
    start: Option<i64>,
    name_date: Option<Ymd>,
}

/// 기록이 없는 출력: 같은 거래처 .max 중 "그 파일로 작업하던 기간"에 저장된 이미지인지로 추정
fn guess(dir: &str, img_mtime: i64, maxes: Option<&Vec<&Raw>>, _info: &HashMap<&str, &Raw>) -> Link {
    let none = Link { max: None, how: LinkHow::None, candidates: vec![] };
    let Some(maxes) = maxes else { return none };
    let img_folder = folder_rel_of(dir);
    let folder_date = img_folder.split('/').nth(1).and_then(|n| parse_folder(n).date);
    let refs: Vec<MaxRef> = maxes
        .iter()
        .map(|r| {
            let nd = parse_file_stem(&r.stem).date;
            MaxRef { raw: r, start: nd.map(ymd_to_ms), name_date: nd }
        })
        .collect();
    let mut scored: Vec<(f64, &Raw, Vec<String>)> = vec![];
    for m in &refs {
        let end = m.raw.mtime;
        let start = m.start.unwrap_or(end - 72.0 as i64 * HOUR as i64).min(end);
        let mut reasons = vec![];
        let time_score = if img_mtime >= start - 12 * HOUR as i64 && img_mtime <= end + 6 * HOUR as i64 {
            // 작업 기간 안: 기간이 짧을수록 확실
            let days = (end - start) as f64 / (24.0 * HOUR);
            reasons.push(if m.start.is_some() { "이 파일로 작업하던 기간에 저장됨".to_string() } else { "파일 저장 무렵에 저장됨".to_string() });
            1.0 - days.min(40.0) / 80.0
        } else if img_mtime > end {
            let dt = (img_mtime - end) as f64 / HOUR;
            if dt > 24.0 * 45.0 {
                continue;
            }
            reasons.push(format!("원본 마지막 저장 {}일 뒤", (dt / 24.0).ceil() as i64));
            0.8 * (-dt / 96.0).exp()
        } else {
            continue; // 파일을 만들기 전에 나온 이미지
        };
        let mut s = time_score;
        if m.raw.dir == dir {
            s += 0.35;
            reasons.push("같은 폴더".into());
        } else if folder_rel_of(&m.raw.dir) == img_folder {
            s += 0.25;
            reasons.push("같은 작업 폴더".into());
        }
        if folder_date.is_some() && folder_date == m.name_date {
            s += 0.3;
            reasons.push("폴더 날짜와 파일 날짜가 같음".into());
        }
        scored.push((s, m.raw, reasons));
    }
    if scored.is_empty() {
        return none;
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap().then(b.1.mtime.cmp(&a.1.mtime)));
    let top = scored[0].0;
    let second = scored.get(1).map(|x| x.0).unwrap_or(0.0);
    let score = ((top.min(1.4) / 1.4) * 70.0 + ((top - second).max(0.0).min(0.4) / 0.4) * 30.0).round() as u32;
    if score < 35 {
        return Link { max: None, how: LinkHow::None, candidates: scored.iter().take(3).map(|x| x.1.rel.clone()).collect() };
    }
    let candidates = scored.iter().skip(1).take(3).map(|x| x.1.rel.clone()).collect();
    Link { max: Some(scored[0].1.rel.clone()), how: LinkHow::Guess { score: score.min(95), reasons: scored[0].2.clone() }, candidates }
}

#[cfg(test)]
pub(crate) fn build_from_list(root: &str, list: &[(&str, u64, i64)], manual: &ManualLinks) -> Index {
    let raws = list
        .iter()
        .filter_map(|(rel, size, mtime)| {
            let name = rel.rsplit('/').next().unwrap().to_string();
            let i = name.rfind('.')?;
            let kind = kind_of(&name[i + 1..]);
            if kind == Kind::Other {
                return None;
            }
            Some(Raw { rel: rel.to_string(), dir: parent_rel(rel), stem: name[..i].to_string(), name, kind, size: *size, mtime: *mtime })
        })
        .collect::<Vec<_>>();
    let mut st = Stats::default();
    st.files = raws.len();
    build_from(root.into(), raws, manual, &HashMap::new(), st)
}
