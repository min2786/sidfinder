//! 윈도우: 볼륨 열기, MFT 전체 읽기, USN 변경 기록 읽기 (관리자 권한 필요)

use crate::mft::{apply_fixup, parse_record, Parsed};
use sidfinder_index::RawRecord;
use std::collections::HashMap;
use std::ffi::c_void;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::IO::{DeviceIoControl, OVERLAPPED};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct Volume {
    pub letter: char,
    pub h: HANDLE,
    pub data: NTFS_VOLUME_DATA_BUFFER,
}

impl Drop for Volume {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.h);
        }
    }
}

unsafe impl Send for Volume {}
unsafe impl Sync for Volume {}

#[derive(Debug)]
pub enum Error {
    Win(windows::core::Error),
    NotNtfs,
    /// USN 기록이 지워져 따라갈 수 없음 → 전체 다시 읽기
    JournalGone,
    Other(String),
}
impl From<windows::core::Error> for Error {
    fn from(e: windows::core::Error) -> Self {
        Error::Win(e)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Win(e) => write!(f, "{e}"),
            Error::NotNtfs => write!(f, "NTFS 가 아님"),
            Error::JournalGone => write!(f, "변경 기록이 끊김"),
            Error::Other(s) => write!(f, "{s}"),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// 고정 디스크 중 NTFS 인 드라이브 문자들
pub fn ntfs_drives() -> Vec<char> {
    let mut out = vec![];
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = wide(&format!("{letter}:\\"));
        let ty = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        if ty != 3 {
            continue; // DRIVE_FIXED
        }
        let mut fs = [0u16; 32];
        let ok = unsafe { GetVolumeInformationW(PCWSTR(root.as_ptr()), None, None, None, None, Some(&mut fs)) };
        if ok.is_ok() {
            let n = fs.iter().position(|&c| c == 0).unwrap_or(fs.len());
            if String::from_utf16_lossy(&fs[..n]).eq_ignore_ascii_case("NTFS") {
                out.push(letter);
            }
        }
    }
    out
}

impl Volume {
    pub fn open(letter: char) -> Result<Volume> {
        let path = wide(&format!("\\\\.\\{letter}:"));
        let h = unsafe {
            CreateFileW(PCWSTR(path.as_ptr()), GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), HANDLE::default())?
        };
        let mut data = NTFS_VOLUME_DATA_BUFFER::default();
        let mut got = 0u32;
        let r = unsafe {
            DeviceIoControl(h, FSCTL_GET_NTFS_VOLUME_DATA, None, 0, Some(&mut data as *mut _ as *mut c_void), std::mem::size_of::<NTFS_VOLUME_DATA_BUFFER>() as u32, Some(&mut got), None)
        };
        if r.is_err() {
            unsafe {
                let _ = CloseHandle(h);
            }
            return Err(Error::NotNtfs);
        }
        Ok(Volume { letter, h, data })
    }

    pub fn serial(&self) -> u64 {
        self.data.VolumeSerialNumber as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize> {
        let mut ov = OVERLAPPED::default();
        ov.Anonymous.Anonymous.Offset = offset as u32;
        ov.Anonymous.Anonymous.OffsetHigh = (offset >> 32) as u32;
        let mut got = 0u32;
        unsafe { ReadFile(self.h, Some(buf), Some(&mut got), Some(&mut ov))? };
        Ok(got as usize)
    }

    /// MFT 전체 읽기 → 항목 목록. progress(읽은 레코드, 전체)
    pub fn read_mft(&self, mut progress: impl FnMut(u64, u64)) -> Result<Vec<RawRecord>> {
        let d = &self.data;
        let rec_size = d.BytesPerFileRecordSegment as usize;
        let cluster = d.BytesPerCluster as u64;
        let sector = d.BytesPerSector as usize;
        if rec_size == 0 || cluster == 0 {
            return Err(Error::NotNtfs);
        }
        // 0번 레코드 = $MFT 자신 → 실행 목록
        let mut r0 = vec![0u8; rec_size.max(sector)];
        self.read_at(d.MftStartLcn as u64 * cluster, &mut r0)?;
        let r0 = &mut r0[..rec_size];
        if !apply_fixup(r0, sector.min(512).max(512)) {
            return Err(Error::Other("MFT 0번 레코드 손상".into()));
        }
        let me = parse_record(r0, 0).ok_or(Error::Other("MFT 0번 레코드 해석 실패".into()))?;
        let runs = me.data_runs.ok_or(Error::Other("MFT 실행 목록 없음".into()))?;
        let total = (d.MftValidDataLength as u64) / rec_size as u64;

        let mut parsed: Vec<Parsed> = Vec::with_capacity(total as usize);
        let chunk_bytes: u64 = 16 << 20;
        let mut buf = vec![0u8; chunk_bytes as usize];
        let mut frn: u64 = 0;
        'outer: for (lcn, clusters) in runs {
            let run_bytes = clusters * cluster;
            if lcn < 0 {
                frn += run_bytes / rec_size as u64;
                continue;
            }
            let mut done = 0u64;
            while done < run_bytes {
                if frn >= total {
                    break 'outer;
                }
                let want = (run_bytes - done).min(chunk_bytes).min((total - frn) * rec_size as u64);
                let want = want.div_ceil(sector as u64) * sector as u64;
                let n = self.read_at(lcn as u64 * cluster + done, &mut buf[..want as usize])?;
                let recs = n / rec_size;
                for k in 0..recs {
                    let rec = &mut buf[k * rec_size..(k + 1) * rec_size];
                    if &rec[0..4] == b"FILE" && apply_fixup(rec, 512) {
                        if let Some(p) = parse_record(rec, frn) {
                            if p.in_use {
                                parsed.push(p);
                            }
                        }
                    }
                    frn += 1;
                }
                done += (recs * rec_size) as u64;
                progress(frn, total);
                if recs == 0 {
                    break;
                }
            }
        }
        Ok(merge(parsed))
    }

    // ───────── USN ─────────

    pub fn query_journal(&self) -> Result<USN_JOURNAL_DATA_V0> {
        let mut j = USN_JOURNAL_DATA_V0::default();
        let mut got = 0u32;
        let r = unsafe { DeviceIoControl(self.h, FSCTL_QUERY_USN_JOURNAL, None, 0, Some(&mut j as *mut _ as *mut c_void), std::mem::size_of::<USN_JOURNAL_DATA_V0>() as u32, Some(&mut got), None) };
        if r.is_err() {
            // 변경 기록이 꺼져 있으면 켬 (32MB)
            let c = CREATE_USN_JOURNAL_DATA { MaximumSize: 32 << 20, AllocationDelta: 8 << 20 };
            unsafe {
                DeviceIoControl(self.h, FSCTL_CREATE_USN_JOURNAL, Some(&c as *const _ as *const c_void), std::mem::size_of::<CREATE_USN_JOURNAL_DATA>() as u32, None, 0, Some(&mut got), None)?;
                DeviceIoControl(self.h, FSCTL_QUERY_USN_JOURNAL, None, 0, Some(&mut j as *mut _ as *mut c_void), std::mem::size_of::<USN_JOURNAL_DATA_V0>() as u32, Some(&mut got), None)?;
            }
        }
        Ok(j)
    }

    /// start 부터 변경 기록 읽기. wait=true 면 새 기록이 생길 때까지 기다림. (바뀐 것들, 다음 시작점)
    pub fn read_changes(&self, journal_id: u64, start: i64, wait: bool) -> Result<(Vec<Change>, i64)> {
        let input = READ_USN_JOURNAL_DATA_V0 {
            StartUsn: start,
            ReasonMask: 0xFFFF_FFFF,
            ReturnOnlyOnClose: 0,
            Timeout: 0,
            BytesToWaitFor: if wait { 1 } else { 0 },
            UsnJournalID: journal_id,
        };
        let mut buf = vec![0u8; 256 << 10];
        let mut got = 0u32;
        let r = unsafe {
            DeviceIoControl(self.h, FSCTL_READ_USN_JOURNAL, Some(&input as *const _ as *const c_void), std::mem::size_of::<READ_USN_JOURNAL_DATA_V0>() as u32, Some(buf.as_mut_ptr() as *mut c_void), buf.len() as u32, Some(&mut got), None)
        };
        if let Err(e) = r {
            // ERROR_JOURNAL_ENTRY_DELETED(1181), ERROR_JOURNAL_NOT_ACTIVE(1179), ERROR_JOURNAL_DELETE_IN_PROGRESS(1178)
            let code = (e.code().0 as u32) & 0xFFFF;
            if code == 1181 || code == 1179 || code == 1178 {
                return Err(Error::JournalGone);
            }
            return Err(e.into());
        }
        let got = got as usize;
        if got < 8 {
            return Ok((vec![], start));
        }
        let next = i64::from_le_bytes(buf[0..8].try_into().unwrap());
        let mut out = vec![];
        let mut o = 8;
        while o + 60 <= got {
            let len = u32::from_le_bytes(buf[o..o + 4].try_into().unwrap()) as usize;
            if len < 60 || o + len > got {
                break;
            }
            let major = u16::from_le_bytes([buf[o + 4], buf[o + 5]]);
            if major == 2 {
                let frn = crate::mft::rec_no(u64::from_le_bytes(buf[o + 8..o + 16].try_into().unwrap()));
                let parent = crate::mft::rec_no(u64::from_le_bytes(buf[o + 16..o + 24].try_into().unwrap()));
                let reason = u32::from_le_bytes(buf[o + 40..o + 44].try_into().unwrap());
                let attrs = u32::from_le_bytes(buf[o + 52..o + 56].try_into().unwrap());
                let nlen = u16::from_le_bytes([buf[o + 56], buf[o + 57]]) as usize;
                let noff = u16::from_le_bytes([buf[o + 58], buf[o + 59]]) as usize;
                if o + noff + nlen <= o + len {
                    let u: Vec<u16> = buf[o + noff..o + noff + nlen].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    let name = String::from_utf16_lossy(&u);
                    out.push(RawChange { frn, parent, reason, attrs, name });
                }
            }
            o += len;
        }
        Ok((self.resolve(out), next))
    }

    /// 같은 파일의 여러 기록을 합치고, 남은 것의 크기·시각을 읽어 옴
    fn resolve(&self, raw: Vec<RawChange>) -> Vec<Change> {
        const DELETE: u32 = 0x0000_0200;
        const RENAME_OLD: u32 = 0x0000_1000;
        let mut last: HashMap<u64, RawChange> = HashMap::new();
        let mut order = vec![];
        for c in raw {
            if c.reason & RENAME_OLD != 0 && c.reason & DELETE == 0 {
                continue;
            }
            if !last.contains_key(&c.frn) {
                order.push(c.frn);
            }
            last.insert(c.frn, c);
        }
        let mut out = vec![];
        for frn in order {
            let c = &last[&frn];
            if c.reason & DELETE != 0 {
                out.push(Change::Delete(frn));
                continue;
            }
            if c.parent == 11 || frn < 24 {
                continue; // $Extend 안 시스템 파일
            }
            let dir = c.attrs & 0x10 != 0;
            let (size, mtime) = self.stat(frn).unwrap_or((0, 0));
            out.push(Change::Upsert(RawRecord {
                frn,
                parent_frn: c.parent,
                name: c.name.clone(),
                dir,
                hidden: c.attrs & 2 != 0,
                system: c.attrs & 4 != 0,
                size,
                mtime,
            }));
        }
        out
    }

    /// 파일 번호로 열어 크기·수정 시각 읽기
    pub fn stat(&self, frn: u64) -> Option<(u64, u64)> {
        let desc = FILE_ID_DESCRIPTOR { dwSize: std::mem::size_of::<FILE_ID_DESCRIPTOR>() as u32, Type: FileIdType, Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: frn as i64 } };
        unsafe {
            let h = OpenFileById(self.h, &desc, FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, FILE_FLAG_BACKUP_SEMANTICS).ok()?;
            let mut b = FILE_BASIC_INFO::default();
            let mut s = FILE_STANDARD_INFO::default();
            let ok1 = GetFileInformationByHandleEx(h, FileBasicInfo, &mut b as *mut _ as *mut c_void, std::mem::size_of::<FILE_BASIC_INFO>() as u32).is_ok();
            let ok2 = GetFileInformationByHandleEx(h, FileStandardInfo, &mut s as *mut _ as *mut c_void, std::mem::size_of::<FILE_STANDARD_INFO>() as u32).is_ok();
            let _ = CloseHandle(h);
            if ok1 && ok2 {
                Some((s.EndOfFile as u64, b.LastWriteTime as u64))
            } else {
                None
            }
        }
    }
}

struct RawChange {
    frn: u64,
    parent: u64,
    reason: u32,
    attrs: u32,
    name: String,
}

#[derive(Debug, Clone)]
pub enum Change {
    Upsert(RawRecord),
    Delete(u64),
}

/// 확장 레코드를 기본 레코드에 합치고 RawRecord 로
pub fn merge(parsed: Vec<Parsed>) -> Vec<RawRecord> {
    let mut ext: HashMap<u64, (Option<(String, u64, u8)>, Option<u64>)> = HashMap::new();
    for p in parsed.iter().filter(|p| p.base != 0) {
        let e = ext.entry(p.base).or_default();
        if let Some(n) = &p.name {
            let better = match &e.0 {
                None => true,
                Some((_, _, ns)) => *ns == 2 && p.name_space != 2,
            };
            if better {
                e.0 = Some((n.clone(), p.parent, p.name_space));
            }
        }
        if p.size.is_some() {
            e.1 = p.size;
        }
    }
    let mut out = Vec::with_capacity(parsed.len());
    for p in parsed {
        if p.base != 0 || p.frn < 24 {
            continue;
        }
        let x = ext.get(&p.frn);
        let (name, parent) = match (&p.name, x.and_then(|x| x.0.as_ref())) {
            (Some(n), Some((en, ep, ens))) if p.name_space == 2 && *ens != 2 => (en.clone(), *ep),
            (Some(n), _) => (n.clone(), p.parent),
            (None, Some((en, ep, _))) => (en.clone(), *ep),
            (None, None) => continue,
        };
        if parent == 11 {
            continue;
        }
        out.push(RawRecord {
            frn: p.frn,
            parent_frn: parent,
            name,
            dir: p.dir,
            hidden: p.hidden,
            system: p.system,
            size: p.size.or_else(|| x.and_then(|x| x.1)).unwrap_or(0),
            mtime: p.mtime,
        });
    }
    out
}

/// 관리자 권한인지
pub fn is_elevated() -> bool {
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() {
            return false;
        }
        let mut el = TOKEN_ELEVATION::default();
        let mut got = 0u32;
        let ok = GetTokenInformation(tok, TokenElevation, Some(&mut el as *mut _ as *mut c_void), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut got).is_ok();
        let _ = CloseHandle(tok);
        ok && el.TokenIsElevated != 0
    }
}
