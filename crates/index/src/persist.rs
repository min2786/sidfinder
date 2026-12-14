//! 색인을 디스크에 저장·불러오기 (다음 실행 때 바로 뜨도록)

use crate::store::{Entry, Index, Volume};
use std::io::{self, Read, Write};

// 3: 윈도우 내부 시스템 영역($Extend 등)을 빼기 시작 → 예전 색인은 버리고 새로 읽음
const MAGIC: &[u8; 8] = b"SIDFIDX3";

fn w64(w: &mut impl Write, v: u64) -> io::Result<()> {
    w.write_all(&v.to_le_bytes())
}
fn r64(r: &mut impl Read) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}
fn wbytes(w: &mut impl Write, b: &[u8]) -> io::Result<()> {
    w64(w, b.len() as u64)?;
    w.write_all(b)
}
fn rbytes(r: &mut impl Read, max: u64) -> io::Result<Vec<u8>> {
    let n = r64(r)?;
    if n > max {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "too large"));
    }
    let mut v = vec![0u8; n as usize];
    r.read_exact(&mut v)?;
    Ok(v)
}
fn as_bytes<T: Copy>(v: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}
fn from_bytes<T: Copy + Default>(b: &[u8]) -> Vec<T> {
    let n = b.len() / std::mem::size_of::<T>();
    let mut v = vec![T::default(); n];
    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), v.as_mut_ptr() as *mut u8, n * std::mem::size_of::<T>()) };
    v
}

impl Index {
    /// 저장 전에 버려진 이름 바이트를 정리
    pub fn compact(&mut self) {
        if self.garbage < self.names.len() / 4 {
            return;
        }
        let mut names = Vec::with_capacity(self.names.len() - self.garbage);
        let mut lower = Vec::with_capacity(names.capacity());
        for e in self.entries.iter_mut() {
            if !e.alive() {
                e.name_len = 0;
                e.name_off = names.len() as u32;
                continue;
            }
            let (a, b) = (e.name_off as usize, e.name_off as usize + e.name_len as usize);
            e.name_off = names.len() as u32;
            names.extend_from_slice(&self.names[a..b]);
            lower.extend_from_slice(&self.lower[a..b]);
        }
        self.names = names;
        self.lower = lower;
        self.garbage = 0;
    }

    /// 버려진 이름이 많아 정리할 때가 됐는지
    pub fn needs_compact(&self) -> bool {
        self.garbage >= self.names.len() / 4 && self.garbage > 0
    }

    pub fn save(&mut self, w: &mut impl Write) -> io::Result<()> {
        self.compact();
        self.save_ro(w)
    }

    /// 정리 없이 저장 (읽기만 함 → 다른 스레드가 동시에 읽어도 됨)
    pub fn save_ro(&self, w: &mut impl Write) -> io::Result<()> {
        w.write_all(MAGIC)?;
        w64(w, std::mem::size_of::<Entry>() as u64)?;
        w64(w, self.vols.len() as u64)?;
        for v in &self.vols {
            wbytes(w, v.label.as_bytes())?;
            w64(w, v.root as u64)?;
            w64(w, v.journal_id)?;
            w64(w, v.next_usn as u64)?;
            w64(w, v.serial)?;
            wbytes(w, as_bytes(&v.frn_map))?;
        }
        wbytes(w, as_bytes(&self.entries))?;
        wbytes(w, &self.names)?;
        wbytes(w, &self.lower)?;
        wbytes(w, as_bytes(&self.by_name))?;
        w64(w, self.alive_count as u64)?;
        Ok(())
    }

    pub fn load(r: &mut impl Read) -> io::Result<Index> {
        let mut m = [0u8; 8];
        r.read_exact(&mut m)?;
        if &m != MAGIC || r64(r)? != std::mem::size_of::<Entry>() as u64 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "다른 형식"));
        }
        const MAX: u64 = 8 << 30;
        let nv = r64(r)?;
        let mut ix = Index::new();
        for _ in 0..nv {
            let label = String::from_utf8(rbytes(r, 4096)?).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "label"))?;
            let root = r64(r)? as u32;
            let journal_id = r64(r)?;
            let next_usn = r64(r)? as i64;
            let serial = r64(r)?;
            let frn_map = from_bytes::<u32>(&rbytes(r, MAX)?);
            ix.vols.push(Volume { label, root, frn_map, journal_id, next_usn, serial });
        }
        ix.entries = from_bytes::<Entry>(&rbytes(r, MAX)?);
        ix.names = rbytes(r, MAX)?;
        ix.lower = rbytes(r, MAX)?;
        ix.by_name = from_bytes::<u32>(&rbytes(r, MAX)?);
        ix.alive_count = r64(r)? as usize;
        // 깨진 파일 방어
        let n = ix.names.len();
        if ix.lower.len() != n || ix.entries.iter().any(|e| e.name_off as usize + e.name_len as usize > n) || ix.by_name.iter().any(|&i| i as usize >= ix.entries.len()) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "깨진 색인"));
        }
        if std::str::from_utf8(&ix.names).is_err() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "이름 형식"));
        }
        crate::seq::rebuild(&mut ix);
        Ok(ix)
    }
}
