//! MFT 파일 레코드(보통 1024바이트) 해석
//!
//! 레코드 머리 "FILE" → 픽스업(섹터 끝 2바이트 복원) → 속성들:
//! 0x10 표준 정보(수정 시각, 숨김·시스템), 0x30 파일 이름(부모, 이름), 0x80 데이터(크기)

pub const ATTR_STD: u32 = 0x10;
pub const ATTR_NAME: u32 = 0x30;
pub const ATTR_DATA: u32 = 0x80;
pub const ATTR_END: u32 = 0xFFFF_FFFF;

/// 파일 참조 번호에서 레코드 번호(아래 48비트)
pub fn rec_no(r: u64) -> u64 {
    r & 0x0000_FFFF_FFFF_FFFF
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Parsed {
    /// 이 레코드 번호
    pub frn: u64,
    /// 확장 레코드면 기본 레코드 번호 (아니면 0)
    pub base: u64,
    pub in_use: bool,
    pub dir: bool,
    pub parent: u64,
    pub name: Option<String>,
    /// 0 POSIX, 1 Win32, 2 DOS, 3 Win32&DOS
    pub name_space: u8,
    pub size: Option<u64>,
    pub mtime: u64,
    pub hidden: bool,
    pub system: bool,
    /// $DATA 가 비상주일 때 실행 목록 (MFT 자기 자신을 읽을 때 씀)
    pub data_runs: Option<Vec<(i64, u64)>>,
}

fn u16le(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]]))
}
fn u32le(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()))
}
fn u64le(b: &[u8], o: usize) -> Option<u64> {
    b.get(o..o + 8).map(|x| u64::from_le_bytes(x.try_into().unwrap()))
}

/// 픽스업 적용. 섹터 크기 512 기준. 실패하면 false (찢어진 레코드)
pub fn apply_fixup(rec: &mut [u8], sector: usize) -> bool {
    let (Some(off), Some(cnt)) = (u16le(rec, 4), u16le(rec, 6)) else { return false };
    let (off, cnt) = (off as usize, cnt as usize);
    if cnt < 2 || off + cnt * 2 > rec.len() {
        return false;
    }
    let usn = [rec[off], rec[off + 1]];
    for i in 1..cnt {
        let end = i * sector;
        if end > rec.len() {
            break;
        }
        if rec[end - 2..end] != usn {
            return false;
        }
        rec[end - 2] = rec[off + i * 2];
        rec[end - 1] = rec[off + i * 2 + 1];
    }
    true
}

/// 실행 목록 해석 → (시작 클러스터 LCN, 클러스터 수). LCN 이 -1 이면 빈(희소) 구간
pub fn decode_runs(b: &[u8]) -> Vec<(i64, u64)> {
    let mut out = vec![];
    let mut i = 0;
    let mut lcn: i64 = 0;
    while i < b.len() {
        let h = b[i];
        if h == 0 {
            break;
        }
        let ls = (h & 0x0F) as usize;
        let os = (h >> 4) as usize;
        i += 1;
        if ls == 0 || ls > 8 || os > 8 || i + ls + os > b.len() {
            break;
        }
        let mut len: u64 = 0;
        for k in 0..ls {
            len |= (b[i + k] as u64) << (8 * k);
        }
        i += ls;
        if os == 0 {
            out.push((-1, len));
            continue;
        }
        let mut off: i64 = 0;
        for k in 0..os {
            off |= (b[i + k] as i64) << (8 * k);
        }
        // 부호 확장
        if b[i + os - 1] & 0x80 != 0 {
            off |= -1i64 << (8 * os);
        }
        i += os;
        lcn += off;
        out.push((lcn, len));
    }
    out
}

pub type RunList = Vec<(i64, u64)>;

/// 레코드 하나 해석 (픽스업은 이미 적용됐다고 가정)
pub fn parse_record(rec: &[u8], frn: u64) -> Option<Parsed> {
    if rec.len() < 48 || &rec[0..4] != b"FILE" {
        return None;
    }
    let first = u16le(rec, 20)? as usize;
    let flags = u16le(rec, 22)?;
    let used = (u32le(rec, 24)? as usize).min(rec.len());
    let base = rec_no(u64le(rec, 32)?);
    let mut p = Parsed { frn, base, in_use: flags & 1 != 0, dir: flags & 2 != 0, ..Default::default() };
    if !p.in_use {
        return Some(p);
    }
    let mut o = first;
    let mut best_ns: i32 = -1;
    while o + 16 <= used {
        let ty = u32le(rec, o)?;
        if ty == ATTR_END {
            break;
        }
        let len = u32le(rec, o + 4)? as usize;
        if len < 16 || o + len > used {
            break;
        }
        let nonres = rec[o + 8] != 0;
        let name_len = rec[o + 9];
        match ty {
            ATTR_STD if !nonres => {
                let vo = o + u16le(rec, o + 20)? as usize;
                p.mtime = u64le(rec, vo + 8).unwrap_or(0);
                let attrs = u32le(rec, vo + 32).unwrap_or(0);
                p.hidden = attrs & 2 != 0;
                p.system = attrs & 4 != 0;
            }
            ATTR_NAME if !nonres => {
                let vlen = u32le(rec, o + 16)? as usize;
                let vo = o + u16le(rec, o + 20)? as usize;
                if vo + 66 <= o + len && vlen >= 66 {
                    let parent = rec_no(u64le(rec, vo)?);
                    let nlen = rec[vo + 64] as usize;
                    let ns = rec[vo + 65];
                    // DOS 8.3 이름은 다른 이름이 없을 때만
                    let rank: i32 = match ns {
                        1 | 3 => 3,
                        0 => 2,
                        _ => 1,
                    };
                    if rank > best_ns && vo + 66 + nlen * 2 <= o + len {
                        let u: Vec<u16> = (0..nlen).map(|k| u16::from_le_bytes([rec[vo + 66 + k * 2], rec[vo + 67 + k * 2]])).collect();
                        p.name = Some(String::from_utf16_lossy(&u));
                        p.parent = parent;
                        p.name_space = ns;
                        best_ns = rank;
                        if p.size.is_none() {
                            // 데이터 속성이 확장 레코드에만 있을 때 대비 (이름 속 크기는 오래된 값일 수 있음)
                        }
                    }
                }
            }
            ATTR_DATA if name_len == 0 => {
                if nonres {
                    p.size = u64le(rec, o + 48);
                    let start_vcn = u64le(rec, o + 16).unwrap_or(0);
                    if start_vcn == 0 {
                        let ro = o + u16le(rec, o + 32)? as usize;
                        p.data_runs = Some(decode_runs(&rec[ro..o + len]));
                    }
                } else {
                    p.size = u32le(rec, o + 16).map(|v| v as u64);
                }
            }
            _ => {}
        }
        o += len;
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 테스트용 레코드 만들기
    fn build(dir: bool, parent: u64, name: &str, ns: u8, size: u64, nonres: bool, mtime: u64, attrs: u32) -> Vec<u8> {
        let mut r = vec![0u8; 1024];
        r[0..4].copy_from_slice(b"FILE");
        r[4..6].copy_from_slice(&48u16.to_le_bytes()); // usa offset
        r[6..8].copy_from_slice(&3u16.to_le_bytes()); // usa count (1 + 2 sectors)
        r[20..22].copy_from_slice(&56u16.to_le_bytes());
        r[22..24].copy_from_slice(&(1u16 | if dir { 2 } else { 0 }).to_le_bytes());
        let mut o = 56;
        // STANDARD_INFORMATION resident, value 72 bytes
        let std_len = 24 + 72;
        r[o..o + 4].copy_from_slice(&ATTR_STD.to_le_bytes());
        r[o + 4..o + 8].copy_from_slice(&(std_len as u32).to_le_bytes());
        r[o + 16..o + 20].copy_from_slice(&72u32.to_le_bytes());
        r[o + 20..o + 22].copy_from_slice(&24u16.to_le_bytes());
        r[o + 24 + 8..o + 24 + 16].copy_from_slice(&mtime.to_le_bytes());
        r[o + 24 + 32..o + 24 + 36].copy_from_slice(&attrs.to_le_bytes());
        o += std_len;
        // FILE_NAME
        let u: Vec<u16> = name.encode_utf16().collect();
        let vlen = 66 + u.len() * 2;
        let alen = (24 + vlen + 7) & !7;
        r[o..o + 4].copy_from_slice(&ATTR_NAME.to_le_bytes());
        r[o + 4..o + 8].copy_from_slice(&(alen as u32).to_le_bytes());
        r[o + 16..o + 20].copy_from_slice(&(vlen as u32).to_le_bytes());
        r[o + 20..o + 22].copy_from_slice(&24u16.to_le_bytes());
        let v = o + 24;
        r[v..v + 8].copy_from_slice(&(parent | (3u64 << 48)).to_le_bytes());
        r[v + 64] = u.len() as u8;
        r[v + 65] = ns;
        for (k, c) in u.iter().enumerate() {
            r[v + 66 + k * 2..v + 68 + k * 2].copy_from_slice(&c.to_le_bytes());
        }
        o += alen;
        if !dir {
            if nonres {
                let alen = 72;
                r[o..o + 4].copy_from_slice(&ATTR_DATA.to_le_bytes());
                r[o + 4..o + 8].copy_from_slice(&(alen as u32).to_le_bytes());
                r[o + 8] = 1;
                r[o + 32..o + 34].copy_from_slice(&64u16.to_le_bytes());
                r[o + 48..o + 56].copy_from_slice(&size.to_le_bytes());
                // 실행 목록: 길이 1바이트, 오프셋 2바이트: 0x21, len=0x10, off=0x1234
                r[o + 64..o + 68].copy_from_slice(&[0x21, 0x10, 0x34, 0x12]);
                o += alen;
            } else {
                let alen = 24 + 8;
                r[o..o + 4].copy_from_slice(&ATTR_DATA.to_le_bytes());
                r[o + 4..o + 8].copy_from_slice(&(alen as u32).to_le_bytes());
                r[o + 16..o + 20].copy_from_slice(&(size as u32).to_le_bytes());
                r[o + 20..o + 22].copy_from_slice(&24u16.to_le_bytes());
                o += alen;
            }
        }
        r[o..o + 4].copy_from_slice(&ATTR_END.to_le_bytes());
        r[24..28].copy_from_slice(&((o + 8) as u32).to_le_bytes());
        // 픽스업: 섹터 끝 원래 바이트를 배열에 옮기고 USN 기록
        let usn = [0xAB, 0xCD];
        r[48..50].copy_from_slice(&usn);
        for i in 1..3 {
            let end = i * 512;
            r[48 + i * 2] = r[end - 2];
            r[49 + i * 2] = r[end - 1];
            r[end - 2..end].copy_from_slice(&usn);
        }
        r
    }

    #[test]
    fn parse_file() {
        let mut r = build(false, 1234, "003_261202_0047.png", 1, 9_800_000, true, 133_900_000_000_000_000, 2);
        assert!(apply_fixup(&mut r, 512));
        let p = parse_record(&r, 77).unwrap();
        assert!(p.in_use && !p.dir);
        assert_eq!(p.name.as_deref(), Some("003_261202_0047.png"));
        assert_eq!(p.parent, 1234);
        assert_eq!(p.size, Some(9_800_000));
        assert_eq!(p.mtime, 133_900_000_000_000_000);
        assert!(p.hidden && !p.system);
        assert_eq!(p.data_runs, Some(vec![(0x1234, 0x10)]));
    }

    #[test]
    fn parse_dir_korean_resident() {
        let mut r = build(true, 5, "규원테크", 3, 0, false, 1, 0);
        assert!(apply_fixup(&mut r, 512));
        let p = parse_record(&r, 9).unwrap();
        assert!(p.dir);
        assert_eq!(p.name.as_deref(), Some("규원테크"));
        let mut f = build(false, 5, "a.txt", 1, 300, false, 1, 0);
        assert!(apply_fixup(&mut f, 512));
        assert_eq!(parse_record(&f, 10).unwrap().size, Some(300));
    }

    #[test]
    fn torn_record_rejected() {
        let mut r = build(false, 5, "x", 1, 1, false, 1, 0);
        r[1022] = 0;
        assert!(!apply_fixup(&mut r, 512));
    }

    #[test]
    fn runs_negative_offset() {
        // 두 구간: +0x100 에서 8개, 그다음 -0x10 에서 4개
        let b = [0x21, 0x08, 0x00, 0x01, 0x11, 0x04, 0xF0, 0x00];
        assert_eq!(decode_runs(&b), vec![(0x100, 8), (0xF0, 4)]);
    }
}
