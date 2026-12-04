//! 파일·폴더 이름 규칙 읽기
//!
//! 사용자의 규칙:
//! - `001_설명_261101.max` : 001 = 시나리오 제작 순서(씬), 날짜 = 이 버전을 만든 날
//! - `001_01_261101.max`   : 1번 씬의 1번 하위 항목
//! - 같은 이름에 날짜만 다르면 날짜가 늦은 쪽이 최신
//! - 폴더 `261101_설명` : 그날 만든 작업(요청) 폴더
//!
//! 날짜를 뺀 나머지 토큰이 "트랙"(같은 파일의 버전 묶음)을 정한다.
//! 날짜 바로 뒤의 1~2자리 숫자(`001_240306_2`)는 같은 날 두 번째 저장으로 보고 트랙에 넣지 않는다.

use serde::Serialize;

/// YYMMDD 를 정수 그대로 (예: 261203). 비교·정렬에 그대로 쓴다.
pub type Ymd = u32;

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct NameInfo {
    /// 씬 번호 (예: "003", 하위 항목이 있으면 "003_01")
    pub scene: Option<String>,
    /// 이 버전의 날짜
    pub date: Option<Ymd>,
    /// 같은 날 저장 순번 (`_2`)
    pub rev: u32,
    /// 같은 파일의 버전들을 묶는 키 (날짜·순번을 뺀 나머지)
    pub track: String,
    /// 씬 번호와 날짜를 뺀 설명 부분 (예: "ef", "연기흐름버전")
    pub desc: String,
    /// 이름 확인이 필요한 이유
    pub warn: Option<String>,
}

pub fn is_ymd(t: &str) -> bool {
    parse_ymd(t).is_some()
}

pub fn parse_ymd(t: &str) -> Option<Ymd> {
    if t.len() != 6 || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v: u32 = t.parse().ok()?;
    let (y, m, d) = (v / 10000, (v / 100) % 100, v % 100);
    if (1..=12).contains(&m) && (1..=31).contains(&d) && (15..=40).contains(&y) {
        Some(v)
    } else {
        None
    }
}

fn looks_like_bad_date(t: &str) -> bool {
    t.len() == 6 && t.bytes().all(|b| b.is_ascii_digit()) && !is_ymd(t)
}

fn is_digits(t: &str, n: usize) -> bool {
    t.len() == n && t.bytes().all(|b| b.is_ascii_digit())
}

/// 이름만으로는 뭔지 알 수 없는 파일
fn vague(stem: &str) -> Option<&'static str> {
    let s = stem.trim().to_lowercase();
    let vague_words = ["a", "b", "c", "t", "s", "test", "new", "untitled", "temp", "tmp", "aa", "aaa", "asd", "1", "2", "3"];
    if vague_words.contains(&s.as_str()) {
        return Some("이름으로 내용을 알 수 없음");
    }
    if s.contains(" - copy") || s.contains("복사본") || s.ends_with(" copy") {
        return Some("복사본 파일");
    }
    if s.split(['_', ' ', '-']).any(|t| t == "test") {
        return Some("테스트 파일");
    }
    None
}

/// 복사본 표시를 떼어 낸 이름 ("001_261123 - Copy" → "001_261123")
fn clean_stem(stem: &str) -> String {
    let mut s = stem.trim().to_string();
    for pat in [" - Copy", " - copy", " Copy", " copy", " - 복사본", " 복사본"] {
        if let Some(i) = s.find(pat) {
            s.truncate(i);
        }
    }
    // "이름 (2)" 같은 윈도우 중복 표시
    if s.ends_with(')') {
        if let Some(i) = s.rfind(" (") {
            if s[i + 2..s.len() - 1].bytes().all(|b| b.is_ascii_digit()) {
                s.truncate(i);
            }
        }
    }
    s
}

/// 확장자를 뺀 파일 이름을 읽는다.
pub fn parse_file_stem(stem: &str) -> NameInfo {
    let clean = clean_stem(stem);
    let toks: Vec<&str> = clean.split('_').filter(|t| !t.is_empty()).collect();
    let mut info = NameInfo::default();

    // 날짜: 마지막으로 나오는 올바른 YYMMDD
    let date_idx = toks.iter().rposition(|t| is_ymd(t));
    if let Some(i) = date_idx {
        info.date = parse_ymd(toks[i]);
    }
    if date_idx.is_none() {
        if let Some(bad) = toks.iter().find(|t| looks_like_bad_date(t)) {
            info.warn = Some(format!("날짜 형식 확인 필요 ({bad})"));
        }
    }

    // 같은 날 저장 순번: 날짜 바로 뒤 1~2자리 숫자가 마지막 토큰일 때
    let mut rev_idx = None;
    if let Some(i) = date_idx {
        if i + 2 == toks.len() && toks[i + 1].len() <= 2 && toks[i + 1].bytes().all(|b| b.is_ascii_digit()) {
            info.rev = toks[i + 1].parse().unwrap_or(0);
            rev_idx = Some(i + 1);
        }
    }

    let rest: Vec<&str> = toks
        .iter()
        .enumerate()
        .filter(|(i, t)| Some(*i) != date_idx && Some(*i) != rev_idx && !looks_like_bad_date(t))
        .map(|(_, t)| *t)
        .collect();

    // 씬 번호: 처음 나오는 3자리 숫자, 바로 뒤 2자리 숫자는 하위 항목
    let mut scene_parts: Vec<usize> = vec![];
    if let Some(si) = rest.iter().position(|t| is_digits(t, 3)) {
        scene_parts.push(si);
        if si + 1 < rest.len() && is_digits(rest[si + 1], 2) {
            scene_parts.push(si + 1);
        }
        info.scene = Some(scene_parts.iter().map(|&i| rest[i]).collect::<Vec<_>>().join("_"));
    }

    info.track = rest.join("_");
    info.desc = rest
        .iter()
        .enumerate()
        .filter(|(i, _)| !scene_parts.contains(i))
        .map(|(_, t)| *t)
        .collect::<Vec<_>>()
        .join("_");

    if info.warn.is_none() {
        if let Some(w) = vague(stem) {
            info.warn = Some(w.to_string());
        }
    }
    info
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FolderInfo {
    pub date: Option<Ymd>,
    /// 날짜를 뺀 설명 (예: "노빌리티수정")
    pub label: String,
}

/// 작업 폴더 이름: `261101_설명`, `261101`, `설명_261101`
pub fn parse_folder(name: &str) -> FolderInfo {
    let toks: Vec<&str> = name.split('_').collect();
    if let Some(i) = toks.iter().position(|t| is_ymd(t)) {
        let label: Vec<&str> = toks.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, t)| *t).collect();
        FolderInfo { date: parse_ymd(toks[i]), label: label.join("_") }
    } else {
        FolderInfo { date: None, label: name.to_string() }
    }
}

/// 날짜를 화면용으로: 261203 → "26.12.03"
pub fn ymd_text(d: Ymd) -> String {
    format!("{:02}.{:02}.{:02}", d / 10000, (d / 100) % 100, d % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_and_date() {
        let n = parse_file_stem("003_261202");
        assert_eq!(n.scene.as_deref(), Some("003"));
        assert_eq!(n.date, Some(261202));
        assert_eq!(n.track, "003");
        assert!(n.warn.is_none());
    }

    #[test]
    fn sub_item() {
        let n = parse_file_stem("001_01_261101");
        assert_eq!(n.scene.as_deref(), Some("001_01"));
        assert_eq!(n.track, "001_01");
    }

    #[test]
    fn desc_variant_is_its_own_track() {
        let a = parse_file_stem("002_ef_261201");
        let b = parse_file_stem("002_261130");
        assert_eq!(a.track, "002_ef");
        assert_eq!(a.desc, "ef");
        assert_ne!(a.track, b.track);
        let c = parse_file_stem("006_연기흐름버전_261116");
        assert_eq!(c.track, "006_연기흐름버전");
        assert_eq!(c.scene.as_deref(), Some("006"));
    }

    #[test]
    fn same_day_revision() {
        let a = parse_file_stem("001_240306_2");
        assert_eq!(a.track, "001");
        assert_eq!(a.rev, 2);
        let b = parse_file_stem("001_240308_2_1080p");
        assert_eq!(b.track, "001_2_1080p");
    }

    #[test]
    fn desc_first() {
        let n = parse_file_stem("축분_001_261119");
        assert_eq!(n.scene.as_deref(), Some("001"));
        assert_eq!(n.track, "축분_001");
        let m = parse_file_stem("노빌리티이미지용_250829");
        assert_eq!(m.scene, None);
        assert_eq!(m.track, "노빌리티이미지용");
    }

    #[test]
    fn date_only() {
        let n = parse_file_stem("251229");
        assert_eq!(n.track, "");
        assert_eq!(n.date, Some(251229));
    }

    #[test]
    fn warnings() {
        assert!(parse_file_stem("a").warn.is_some());
        assert!(parse_file_stem("001_242313").warn.unwrap().contains("날짜"));
        let c = parse_file_stem("001_261123 - Copy");
        assert!(c.warn.is_some());
        assert_eq!(c.track, "001");
        assert_eq!(c.date, Some(261123));
        assert!(parse_file_stem("003_261124_test").warn.is_some());
        assert!(parse_file_stem("노빌리티").warn.is_none());
    }

    #[test]
    fn folders() {
        assert_eq!(parse_folder("260408_노빌리티수정"), FolderInfo { date: Some(260408), label: "노빌리티수정".into() });
        assert_eq!(parse_folder("still_260424").date, Some(260424));
        assert_eq!(parse_folder("bio").date, None);
    }
}
