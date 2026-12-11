//! NTFS 직접 읽기: MFT 레코드 해석(어디서나 테스트 가능) + 윈도우 볼륨 읽기·USN 변경 기록

pub mod mft;
pub mod log;
pub mod proto;
#[cfg(windows)]
pub mod win;

pub use mft::{parse_record, Parsed, RunList};
