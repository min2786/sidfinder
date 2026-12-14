//! 검색어 해석 (Everything 문법 + 검색 메뉴 옵션)
//!
//! - 띄어쓰기 = 그리고, `a|b` = 또는, `!a` = 제외, `"두 단어"` = 붙은 그대로
//! - `*`, `?` 와일드카드 (이름 전체와 비교)
//! - `\` 가 들어가거나 "전체 경로 검색" 이 켜져 있으면 경로와 비교
//! - `ext:png;jpg`, `size:>10mb`, `size:1mb..5mb`, `dm:today`, `dm:2026-12-01..2026-12-11`, `file:`, `folder:`, `path:단어`
//! - 검색 메뉴: 대소문자 구분, 전체 단어 일치, 전체 경로 검색, 발음 구별 기호 구분, 정규식

use crate::fold;
use memchr::memmem::Finder;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Options {
    pub case: bool,
    pub whole_word: bool,
    pub match_path: bool,
    pub diacritics: bool,
    pub regex: bool,
}

/// 검색 메뉴의 필터
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Audio,
    Archive,
    Document,
    Executable,
    Folder,
    Picture,
    Video,
    // SID 필터
    Max,
    AfterEffects,
    Cad,
}

impl Filter {
    pub const ALL: [Filter; 11] = [
        Filter::All,
        Filter::Audio,
        Filter::Archive,
        Filter::Document,
        Filter::Executable,
        Filter::Folder,
        Filter::Picture,
        Filter::Video,
        Filter::Max,
        Filter::AfterEffects,
        Filter::Cad,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "전부",
            Filter::Audio => "음악",
            Filter::Archive => "압축파일",
            Filter::Document => "문서",
            Filter::Executable => "실행파일",
            Filter::Folder => "폴더",
            Filter::Picture => "사진",
            Filter::Video => "비디오",
            Filter::Max => "3ds Max",
            Filter::AfterEffects => "After Effects",
            Filter::Cad => "설계 파일",
        }
    }
    pub fn exts(self) -> &'static [&'static str] {
        match self {
            Filter::Audio => &["aac", "ac3", "aif", "aifc", "aiff", "amr", "ape", "au", "flac", "m4a", "mid", "midi", "mp2", "mp3", "mpa", "ogg", "opus", "ra", "wav", "wma"],
            Filter::Archive => &["7z", "ace", "arj", "bz2", "cab", "gz", "gzip", "jar", "r00", "r01", "rar", "tar", "tgz", "z", "zip", "xz", "zst"],
            Filter::Document => &["c", "chm", "cpp", "csv", "cxx", "doc", "docm", "docx", "dot", "dotx", "h", "hpp", "htm", "html", "hwp", "hwpx", "hxx", "ini", "java", "js", "json", "lua", "md", "mht", "mhtml", "odp", "ods", "odt", "pdf", "potx", "ppsx", "ppt", "pptm", "pptx", "py", "rtf", "sldx", "thmx", "txt", "vsd", "wpd", "wps", "wri", "xlam", "xls", "xlsb", "xlsm", "xlsx", "xltm", "xltx", "xml"],
            Filter::Executable => &["bat", "cmd", "exe", "msi", "msp", "scr", "ps1", "com"],
            Filter::Picture => &["ani", "bmp", "gif", "ico", "jpe", "jpeg", "jpg", "pcx", "png", "psd", "tga", "tif", "tiff", "webp", "wmf", "exr", "hdr", "dds", "heic", "avif", "svg", "dpx", "tx"],
            Filter::Video => &["3g2", "3gp", "3gp2", "3gpp", "amv", "asf", "avi", "bik", "divx", "dvr-ms", "flv", "f4v", "ifo", "m1v", "m2t", "m2ts", "m2v", "m4b", "m4p", "m4v", "mkv", "mov", "mp2v", "mp4", "mpe", "mpeg", "mpg", "mts", "mxf", "ogm", "ogv", "qt", "rm", "rmvb", "ts", "vob", "webm", "wm", "wmp", "wmv"],
            Filter::Max => &["max", "chr", "mat", "mzp", "ms", "mse"],
            Filter::AfterEffects => &["aep", "aet", "aepx", "ffx", "mogrt"],
            Filter::Cad => &["stp", "step", "igs", "iges", "x_t", "x_b", "sldprt", "sldasm", "slddrw", "3dm", "stl", "obj", "fbx", "dwg", "dxf", "3ds", "catpart", "catproduct", "prt", "ipt", "iam", "skp", "abc", "usd", "usdz"],
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Any,
    File,
    Folder,
}

pub(crate) enum Matcher {
    /// 부분 일치 (소문자로 접은 이름 또는 원본)
    Sub(Finder<'static>),
    /// 전체 단어 일치
    Word(Vec<u8>),
    /// 와일드카드 (이름 전체) + 미리 거를 글자 조각
    Glob(Vec<u8>, Option<Finder<'static>>),
    /// `abc*` / `*.log` / `abc` 처럼 간단한 와일드카드는 바로 비교
    Prefix(Vec<u8>),
    Suffix(Vec<u8>),
    Exact(Vec<u8>),
    Regex(regex::bytes::Regex),
}

pub(crate) struct Alt {
    pub m: Matcher,
    pub path: bool,
}

pub(crate) struct Term {
    /// 하나라도 맞으면 됨 (a|b)
    pub alts: Vec<Alt>,
    pub neg: bool,
}

pub struct Query {
    pub(crate) terms: Vec<Term>,
    pub(crate) exts: Option<Vec<Vec<u8>>>,
    pub(crate) kind: Kind,
    pub(crate) size: Option<(u64, u64)>,
    pub(crate) date: Option<(u64, u64)>,
    pub(crate) case: bool,
    pub empty: bool,
    pub error: Option<String>,
}

impl Query {
    /// 폴더는 빼고 파일만 (따로 폴더를 고른 검색은 그대로)
    pub fn files_only(&mut self) {
        if self.kind == Kind::Any {
            self.kind = Kind::File;
        }
    }
    pub fn needs_path(&self) -> bool {
        self.terms.iter().any(|t| t.alts.iter().any(|a| a.path))
    }
}

fn split_tokens(q: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    for ch in q.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase();
    let (num, mul) = if let Some(n) = s.strip_suffix("tb") {
        (n, 1u64 << 40)
    } else if let Some(n) = s.strip_suffix("gb") {
        (n, 1 << 30)
    } else if let Some(n) = s.strip_suffix("mb") {
        (n, 1 << 20)
    } else if let Some(n) = s.strip_suffix("kb") {
        (n, 1 << 10)
    } else if let Some(n) = s.strip_suffix('b') {
        (n, 1)
    } else {
        (s.as_str(), 1)
    };
    let v: f64 = num.trim().parse().ok()?;
    Some((v * mul as f64) as u64)
}

/// 날짜 범위 (로컬 시각 기준). now = 현재 FILETIME, tz = 로컬과 UTC 차이(분, 한국 +540)
pub fn parse_date(s: &str, now: u64, tz_min: i64) -> Option<(u64, u64)> {
    const DAY: u64 = 864_000_000_000;
    let tz = tz_min * 600_000_000;
    let local_now = (now as i64 + tz) as u64;
    let today = local_now / DAY * DAY;
    let back = |t: u64| (t as i64 - tz) as u64;
    let s = s.trim().to_lowercase();
    // 요일: 1601-01-01 은 월요일
    let weekday = (today / DAY) % 7; // 0 = 월
    let r = match s.as_str() {
        "today" | "오늘" => (today, today + DAY),
        "yesterday" | "어제" => (today - DAY, today),
        "thisweek" | "이번주" => (today - weekday * DAY, today + DAY),
        "lastweek" | "지난주" => (today - (weekday + 7) * DAY, today - weekday * DAY),
        "thismonth" | "이번달" => {
            let (y, m, _) = civil(today / DAY);
            (days_from_civil(y, m, 1) * DAY, today + DAY)
        }
        "thisyear" | "올해" => {
            let (y, _, _) = civil(today / DAY);
            (days_from_civil(y, 1, 1) * DAY, today + DAY)
        }
        _ => {
            if let Some((a, b)) = s.split_once("..") {
                let (a, _) = one_date(a)?;
                let (_, b) = one_date(b)?;
                (a * DAY, b * DAY)
            } else {
                let (a, b) = one_date(&s)?;
                (a * DAY, b * DAY)
            }
        }
    };
    Some((back(r.0), back(r.1)))
}

/// "2026-12-01" / "2026-12" / "2026" / "261201" → (시작일, 끝 다음날) — 1601년부터 일 수
fn one_date(s: &str) -> Option<(u64, u64)> {
    let s = s.trim();
    let parts: Vec<&str> = s.split(['-', '.', '/']).collect();
    let n = |x: &str| x.parse::<i64>().ok();
    match parts.as_slice() {
        [y, m, d] => {
            let a = days_from_civil(n(y)?, n(m)?, n(d)?);
            Some((a, a + 1))
        }
        [y, m] => {
            let (y, m) = (n(y)?, n(m)?);
            let a = days_from_civil(y, m, 1);
            let b = if m == 12 { days_from_civil(y + 1, 1, 1) } else { days_from_civil(y, m + 1, 1) };
            Some((a, b))
        }
        [x] if x.len() == 4 => {
            let y = n(x)?;
            Some((days_from_civil(y, 1, 1), days_from_civil(y + 1, 1, 1)))
        }
        [x] if x.len() == 6 => {
            let v = n(x)?;
            let a = days_from_civil(2000 + v / 10000, (v / 100) % 100, v % 100);
            Some((a, a + 1))
        }
        _ => None,
    }
}

/// 1601-01-01 부터의 일 수
pub fn days_from_civil(y: i64, m: i64, d: i64) -> u64 {
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let unix_days = era * 146097 + doe - 719468;
    (unix_days + 134774) as u64
}

pub fn civil(days_1601: u64) -> (i64, i64, i64) {
    let z = days_1601 as i64 - 134774 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn glob_to_bytes(s: &str, case: bool) -> Vec<u8> {
    if case {
        s.as_bytes().to_vec()
    } else {
        fold(s)
    }
}

pub fn parse(q: &str, filter: Filter, opt: Options, now: u64, tz_min: i64) -> Query {
    let mut out = Query { terms: vec![], exts: None, kind: Kind::Any, size: None, date: None, case: opt.case, empty: true, error: None };
    match filter {
        Filter::All => {}
        Filter::Folder => out.kind = Kind::Folder,
        f => {
            out.kind = Kind::File;
            out.exts = Some(f.exts().iter().map(|e| e.as_bytes().to_vec()).collect());
        }
    }
    let toks = if opt.regex { vec![q.trim().to_string()] } else { split_tokens(q) };
    for tok in toks {
        if tok.is_empty() {
            continue;
        }
        out.empty = false;
        if !opt.regex {
            let lower = tok.to_lowercase();
            if let Some(v) = lower.strip_prefix("ext:") {
                let list: Vec<Vec<u8>> = v.split([';', ',', '|']).filter(|x| !x.is_empty()).map(|x| x.trim_start_matches('.').as_bytes().to_vec()).collect();
                out.exts = Some(match out.exts.take() {
                    Some(prev) => prev.into_iter().filter(|e| list.contains(e)).collect(),
                    None => list,
                });
                out.kind = Kind::File;
                continue;
            }
            if let Some(v) = lower.strip_prefix("size:") {
                let r = if let Some(x) = v.strip_prefix(">=") {
                    parse_size(x).map(|a| (a, u64::MAX))
                } else if let Some(x) = v.strip_prefix('>') {
                    parse_size(x).map(|a| (a.saturating_add(1), u64::MAX))
                } else if let Some(x) = v.strip_prefix("<=") {
                    parse_size(x).map(|b| (0, b))
                } else if let Some(x) = v.strip_prefix('<') {
                    parse_size(x).map(|b| (0, b.saturating_sub(1)))
                } else if let Some((a, b)) = v.split_once("..").or_else(|| v.split_once('-')) {
                    parse_size(a).zip(parse_size(b))
                } else {
                    match v {
                        "empty" | "빈" => Some((0, 0)),
                        "tiny" => Some((0, 10 << 10)),
                        "small" => Some((10 << 10, 100 << 10)),
                        "medium" => Some((100 << 10, 1 << 20)),
                        "large" => Some((1 << 20, 16 << 20)),
                        "huge" => Some((16 << 20, 128 << 20)),
                        "gigantic" => Some((128 << 20, u64::MAX)),
                        _ => parse_size(v).map(|a| (a, a)),
                    }
                };
                match r {
                    Some(r) => out.size = Some(r),
                    None => out.error = Some(format!("크기를 읽을 수 없음: {v}")),
                }
                out.kind = Kind::File;
                continue;
            }
            if let Some(v) = lower.strip_prefix("dm:").or_else(|| lower.strip_prefix("datemodified:")) {
                match parse_date(v, now, tz_min) {
                    Some(r) => out.date = Some(r),
                    None => out.error = Some(format!("날짜를 읽을 수 없음: {v}")),
                }
                continue;
            }
            if lower == "file:" {
                out.kind = Kind::File;
                continue;
            }
            if lower == "folder:" {
                out.kind = Kind::Folder;
                continue;
            }
        }
        let (neg, body) = match tok.strip_prefix('!') {
            Some(b) if !opt.regex && !b.is_empty() => (true, b.to_string()),
            _ => (false, tok.clone()),
        };
        let (force_path, body) = match body.to_lowercase().strip_prefix("path:") {
            Some(_) if !opt.regex => (true, body[5..].to_string()),
            _ => (false, body),
        };
        let alts_src: Vec<String> = if opt.regex { vec![body] } else { body.split('|').filter(|x| !x.is_empty()).map(|s| s.to_string()).collect() };
        let mut alts = vec![];
        for a in alts_src {
            let path = force_path || opt.match_path || (!opt.regex && a.contains('\\'));
            let m = if opt.regex {
                match regex::bytes::RegexBuilder::new(&a).case_insensitive(!opt.case).build() {
                    Ok(r) => Matcher::Regex(r),
                    Err(e) => {
                        out.error = Some(format!("정규식 오류: {e}"));
                        continue;
                    }
                }
            } else if a.contains('*') || a.contains('?') {
                glob_matcher(glob_to_bytes(&a, opt.case))
            } else if opt.whole_word {
                Matcher::Word(glob_to_bytes(&a, opt.case))
            } else {
                let needle = glob_to_bytes(&a, opt.case);
                Matcher::Sub(Finder::new(&needle).into_owned())
            };
            alts.push(Alt { m, path });
        }
        if !alts.is_empty() {
            out.terms.push(Term { alts, neg });
        }
    }
    if out.exts.is_some() || out.kind != Kind::Any || out.size.is_some() || out.date.is_some() {
        out.empty = false;
    }
    out
}

/// 와일드카드를 가장 빠른 비교 방식으로
fn glob_matcher(pat: Vec<u8>) -> Matcher {
    if !pat.contains(&b'?') {
        let lead = pat.first() == Some(&b'*');
        let trail = pat.len() > 1 && pat.last() == Some(&b'*');
        let a = pat.iter().position(|&b| b != b'*').unwrap_or(pat.len());
        let b = pat.iter().rposition(|&b| b != b'*').map(|i| i + 1).unwrap_or(a);
        let inner = pat[a..b].to_vec();
        if !inner.contains(&b'*') && (a <= 1) && (pat.len() - b <= 1) {
            return match (lead, trail || (lead && inner.is_empty())) {
                (true, true) => Matcher::Sub(Finder::new(&inner).into_owned()),
                (true, false) => Matcher::Suffix(inner),
                (false, true) => Matcher::Prefix(inner),
                (false, false) => Matcher::Exact(inner),
            };
        }
    }
    // 가장 긴 글자 조각으로 먼저 거름
    let lit = pat.split(|&b| b == b'*' || b == b'?').max_by_key(|x| x.len()).filter(|x| x.len() >= 2).map(|x| Finder::new(x).into_owned());
    Matcher::Glob(pat, lit)
}

impl Matcher {
    #[inline]
    pub(crate) fn is_match(&self, hay: &[u8]) -> bool {
        match self {
            Matcher::Sub(f) => f.find(hay).is_some(),
            Matcher::Word(w) => word_match(w, hay),
            Matcher::Glob(g, lit) => lit.as_ref().map_or(true, |f| f.find(hay).is_some()) && glob_match(g, hay),
            Matcher::Prefix(p) => hay.starts_with(p),
            Matcher::Suffix(p) => hay.ends_with(p),
            Matcher::Exact(p) => hay == p.as_slice(),
            Matcher::Regex(r) => r.is_match(hay),
        }
    }
}

pub(crate) fn glob_match(pat: &[u8], s: &[u8]) -> bool {
    // * 와 ? (? 는 UTF-8 한 글자)
    let (mut p, mut i) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    let next_char = |s: &[u8], i: usize| -> usize {
        let b = s[i];
        i + if b < 0x80 { 1 } else if b >= 0xF0 { 4 } else if b >= 0xE0 { 3 } else { 2 }
    };
    while i < s.len() {
        if p < pat.len() && pat[p] == b'?' {
            p += 1;
            i = next_char(s, i).min(s.len());
        } else if p < pat.len() && pat[p] == b'*' {
            star = p;
            mark = i;
            p += 1;
        } else if p < pat.len() && pat[p] == s[i] {
            p += 1;
            i += 1;
        } else if star != usize::MAX {
            p = star + 1;
            mark = next_char(s, mark).min(s.len());
            i = mark;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == b'*' {
        p += 1;
    }
    p == pat.len()
}

pub(crate) fn word_match(word: &[u8], s: &[u8]) -> bool {
    if word.is_empty() {
        return true;
    }
    let is_w = |b: u8| b.is_ascii_alphanumeric() || b >= 0x80;
    let mut start = 0;
    while let Some(i) = memchr::memmem::find(&s[start..], word) {
        let a = start + i;
        let b = a + word.len();
        let left = a == 0 || !is_w(s[a - 1]);
        let right = b == s.len() || !is_w(s[b]);
        if left && right {
            return true;
        }
        start = a + 1;
        if start >= s.len() {
            break;
        }
    }
    false
}
