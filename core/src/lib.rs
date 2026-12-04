//! SID Finder 엔진: work 폴더 색인, 이름 규칙, 출력물 ↔ 원본 연결, 검색

pub mod index;
pub mod names;
pub mod search;

pub use index::{build, Index, ManualLinks, ScanConfig};

#[cfg(test)]
mod tests;
