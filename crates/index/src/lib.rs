//! SID Finder 색인·검색 엔진
//!
//! Everything 과 같은 구조: 모든 파일·폴더를 메모리에 촘촘하게 들고 있고(항목당 약 90바이트),
//! 이름순 정렬을 미리 유지해 두어 검색은 "정렬된 목록을 한 번 훑기"로 끝난다.
//! 렌더 시퀀스(같은 폴더의 연속 번호 이미지)는 미리 묶음으로 계산해 둔다.

pub mod persist;
pub mod query;
pub mod search;
pub mod seq;
pub mod store;

pub use query::{Filter, Query};
pub use search::{Results, SortKey};
pub use store::{Entry, Index, RawRecord, NONE};

/// 대소문자 접기: 바이트 길이가 바뀌지 않는 글자만 소문자로 (오프셋을 원본과 공유하기 위해)
pub fn fold_into(src: &str, out: &mut Vec<u8>) {
    for ch in src.chars() {
        if ch.is_ascii() {
            out.push(ch.to_ascii_lowercase() as u8);
            continue;
        }
        let mut lower = ch.to_lowercase();
        let l = lower.next();
        let single = lower.next().is_none();
        let mut b = [0u8; 4];
        match l {
            Some(lc) if single && lc.len_utf8() == ch.len_utf8() => out.extend_from_slice(lc.encode_utf8(&mut b).as_bytes()),
            _ => out.extend_from_slice(ch.encode_utf8(&mut b).as_bytes()),
        }
    }
}

pub fn fold(src: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(src.len());
    fold_into(src, &mut v);
    v
}

/// FILETIME(1601년부터 100ns) ↔ 유닉스 ms
pub const FILETIME_UNIX_DIFF: u64 = 116_444_736_000_000_000;
pub fn filetime_to_unix_ms(ft: u64) -> i64 {
    (ft as i64 - FILETIME_UNIX_DIFF as i64) / 10_000
}
pub fn unix_ms_to_filetime(ms: i64) -> u64 {
    (ms * 10_000 + FILETIME_UNIX_DIFF as i64) as u64
}

#[cfg(test)]
mod tests;
