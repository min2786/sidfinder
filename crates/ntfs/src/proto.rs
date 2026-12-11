//! 서비스 ↔ 프로그램 파이프 통신 형식 (리틀 엔디언)
//!
//! 요청: [u8 명령][내용]
//!   1 드라이브 목록         → u32 개수, (u8 문자, u64 일련번호)…
//!   2 MFT 읽기 (u8 문자)    → u8 상태, u64 저널, i64 다음USN, u64 일련번호, u32 개수, 레코드…
//!   3 변경 기다리기 (u8 문자, u64 저널, i64 시작) → u8 상태, i64 다음USN, u32 개수, 변경…
//! 상태: 0 정상, 1 변경 기록 끊김(전체 다시), 2 오류
//! 레코드: u64 frn, u64 부모, u64 크기, u64 시각, u8 속성(1 폴더, 2 숨김, 4 시스템), u16 이름길이, 이름(UTF-8)
//! 변경: u8 종류(1 추가·갱신 + 레코드, 2 삭제 + u64 frn)

use sidfinder_index::RawRecord;
use std::io::{self, Read, Write};

pub const PIPE_NAME: &str = r"\\.\pipe\SIDFinderIndex";

pub const CMD_LIST: u8 = 1;
pub const CMD_MFT: u8 = 2;
pub const CMD_WAIT: u8 = 3;

pub const OK: u8 = 0;
pub const GONE: u8 = 1;
pub const FAIL: u8 = 2;

pub fn w8(w: &mut impl Write, v: u8) -> io::Result<()> {
    w.write_all(&[v])
}
pub fn w32(w: &mut impl Write, v: u32) -> io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
pub fn w64(w: &mut impl Write, v: u64) -> io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
pub fn r8(r: &mut impl Read) -> io::Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}
pub fn r32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}
pub fn r64(r: &mut impl Read) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

pub fn write_record(w: &mut impl Write, r: &RawRecord) -> io::Result<()> {
    w64(w, r.frn)?;
    w64(w, r.parent_frn)?;
    w64(w, r.size)?;
    w64(w, r.mtime)?;
    w8(w, (r.dir as u8) | ((r.hidden as u8) << 1) | ((r.system as u8) << 2))?;
    let n = r.name.as_bytes();
    let n = &n[..n.len().min(u16::MAX as usize)];
    w.write_all(&(n.len() as u16).to_le_bytes())?;
    w.write_all(n)
}

pub fn read_record(r: &mut impl Read) -> io::Result<RawRecord> {
    let frn = r64(r)?;
    let parent_frn = r64(r)?;
    let size = r64(r)?;
    let mtime = r64(r)?;
    let f = r8(r)?;
    let mut l = [0u8; 2];
    r.read_exact(&mut l)?;
    let mut name = vec![0u8; u16::from_le_bytes(l) as usize];
    r.read_exact(&mut name)?;
    Ok(RawRecord { frn, parent_frn, size, mtime, dir: f & 1 != 0, hidden: f & 2 != 0, system: f & 4 != 0, name: String::from_utf8_lossy(&name).into_owned() })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let r = RawRecord { frn: 77, parent_frn: 5, size: 123, mtime: 456, dir: false, hidden: true, system: false, name: "규원테크_001.png".into() };
        let mut b = vec![];
        write_record(&mut b, &r).unwrap();
        let x = read_record(&mut b.as_slice()).unwrap();
        assert_eq!((x.frn, x.parent_frn, x.size, x.mtime, x.hidden, x.name.as_str()), (77, 5, 123, 456, true, "규원테크_001.png"));
    }
}
