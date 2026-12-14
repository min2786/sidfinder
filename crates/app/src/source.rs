//! 색인 만들기·유지: 서비스(파이프) → 직접 읽기(관리자) → 사용자 폴더 훑기 순으로 시도
//! 저장된 색인이 있으면 먼저 띄우고, USN 변경 기록으로 따라잡는다.

use crate::shared::{post_index_changed, set_status, Shared};
use sidfinder_index::{Index, RawRecord};
use sidfinder_ntfs::proto::*;
use sidfinder_ntfs::{error, info, warn};
use std::fs::File;
use std::io::{BufReader, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn data_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    let d = base.join("SID Finder");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn db_path() -> PathBuf {
    data_dir().join("index.db")
}

/// 쓰기 잠금을 "양보하며" 잡기: 기다리는 동안 줄을 서지 않아 화면(읽기)이 막히지 않음
pub fn write_ix(shared: &Shared) -> std::sync::RwLockWriteGuard<'_, sidfinder_index::Index> {
    loop {
        match shared.ix.try_write() {
            Ok(g) => return g,
            Err(std::sync::TryLockError::Poisoned(p)) => return p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

pub fn save(shared: &Shared) {
    // 이름 저장소 정리가 필요할 때만 잠깐 쓰기 잠금
    if shared.ix.read().unwrap().needs_compact() {
        let mut ix = write_ix(shared);
        let _p = crate::perf::held("이름 저장소 정리(쓰기 잠금)", 80);
        ix.compact();
    }
    // 저장은 읽기 잠금으로 → 화면·검색은 그대로 돌아감 (실시간 반영만 잠깐 기다림)
    let t = Instant::now();
    let tmp = db_path().with_extension("tmp");
    let (ok, count) = {
        let ix = shared.ix.read().unwrap();
        if ix.vols.is_empty() {
            return;
        }
        shared.dirty.store(false, Ordering::SeqCst);
        let ok = File::create(&tmp).map(|f| {
            let mut w = std::io::BufWriter::with_capacity(4 << 20, f);
            ix.save_ro(&mut w).is_ok() && w.flush().is_ok()
        });
        (matches!(ok, Ok(true)), ix.alive_count)
    };
    if ok && std::fs::rename(&tmp, db_path()).is_ok() {
        info!("색인 저장: {}개, {}ms", count, t.elapsed().as_millis());
    } else {
        error!("색인 저장 실패");
        shared.dirty.store(true, Ordering::SeqCst);
    }
}

// ───────── 파이프 ─────────

fn pipe() -> Option<File> {
    for _ in 0..20 {
        match std::fs::OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
            Ok(f) => return Some(f),
            Err(e) if e.raw_os_error() == Some(231) => std::thread::sleep(Duration::from_millis(50)), // 바쁨
            Err(_) => return None,
        }
    }
    None
}

fn svc_list() -> Option<Vec<(char, u64)>> {
    let mut p = pipe()?;
    p.write_all(&[CMD_LIST]).ok()?;
    let n = r32(&mut p).ok()?;
    let mut v = vec![];
    for _ in 0..n {
        let l = r8(&mut p).ok()? as char;
        let s = r64(&mut p).ok()?;
        v.push((l, s));
    }
    Some(v)
}

struct Mft {
    journal: u64,
    next: i64,
    serial: u64,
    recs: Vec<RawRecord>,
}

fn svc_mft(letter: char) -> Option<Mft> {
    let mut p = BufReader::with_capacity(1 << 20, pipe()?);
    p.get_mut().write_all(&[CMD_MFT, letter as u8]).ok()?;
    if r8(&mut p).ok()? != OK {
        return None;
    }
    let journal = r64(&mut p).ok()?;
    let next = r64(&mut p).ok()? as i64;
    let serial = r64(&mut p).ok()?;
    let n = r32(&mut p).ok()? as usize;
    let mut recs = Vec::with_capacity(n);
    for _ in 0..n {
        recs.push(read_record(&mut p).ok()?);
    }
    Some(Mft { journal, next, serial, recs })
}

enum Wait {
    Changes(Vec<Change>, i64),
    Gone,
    Fail,
}

enum Change {
    Up(RawRecord),
    Del(u64),
}

fn svc_wait(letter: char, journal: u64, start: i64) -> Wait {
    let Some(f) = pipe() else { return Wait::Fail };
    let mut p = BufReader::new(f);
    let mut req = vec![CMD_WAIT, letter as u8];
    req.extend_from_slice(&journal.to_le_bytes());
    req.extend_from_slice(&start.to_le_bytes());
    if p.get_mut().write_all(&req).is_err() {
        return Wait::Fail;
    }
    let read = |p: &mut BufReader<File>| -> std::io::Result<Wait> {
        match r8(p)? {
            OK => {}
            GONE => return Ok(Wait::Gone),
            _ => return Ok(Wait::Fail),
        }
        let next = r64(p)? as i64;
        let n = r32(p)?;
        let mut v = Vec::with_capacity(n as usize);
        for _ in 0..n {
            match r8(p)? {
                1 => v.push(Change::Up(read_record(p)?)),
                _ => v.push(Change::Del(r64(p)?)),
            }
        }
        Ok(Wait::Changes(v, next))
    };
    read(&mut p).unwrap_or(Wait::Fail)
}

// ───────── 직접 (관리자 권한일 때) ─────────

#[cfg(windows)]
fn direct_list() -> Vec<(char, u64)> {
    use sidfinder_ntfs::win::{ntfs_drives, Volume};
    ntfs_drives().into_iter().map(|d| (d, Volume::open(d).map(|v| v.serial()).unwrap_or(0))).collect()
}

#[cfg(windows)]
fn direct_mft(letter: char) -> Option<Mft> {
    let v = sidfinder_ntfs::win::Volume::open(letter).ok()?;
    let j = v.query_journal().ok()?;
    let recs = v.read_mft(|_, _| {}).ok()?;
    Some(Mft { journal: j.UsnJournalID, next: j.NextUsn, serial: v.serial(), recs })
}

#[cfg(windows)]
fn direct_wait(letter: char, journal: u64, start: i64) -> Wait {
    use sidfinder_ntfs::win::{Change as C, Error, Volume};
    let Ok(v) = Volume::open(letter) else { return Wait::Fail };
    match v.read_changes(journal, start, true) {
        Ok((ch, next)) => Wait::Changes(ch.into_iter().map(|c| match c { C::Upsert(r) => Change::Up(r), C::Delete(f) => Change::Del(f) }).collect(), next),
        Err(Error::JournalGone) => Wait::Gone,
        Err(_) => Wait::Fail,
    }
}

#[cfg(not(windows))]
fn direct_list() -> Vec<(char, u64)> {
    vec![]
}
#[cfg(not(windows))]
fn direct_mft(_: char) -> Option<Mft> {
    None
}
#[cfg(not(windows))]
fn direct_wait(_: char, _: u64, _: i64) -> Wait {
    Wait::Fail
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Service,
    Direct,
    Folders,
}

fn is_admin() -> bool {
    #[cfg(windows)]
    {
        sidfinder_ntfs::win::is_elevated()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

// ───────── 사용자 폴더 훑기 (서비스 없고 관리자도 아닐 때) ─────────

fn walk_folder(root: &std::path::Path) -> Vec<RawRecord> {
    let mut out = vec![];
    let mut stack = vec![(root.to_path_buf(), 5u64)];
    let mut next = 100u64;
    while let Some((dir, parent)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            let frn = next;
            next += 1;
            let dirf = md.is_dir();
            let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| sidfinder_index::unix_ms_to_filetime(d.as_millis() as i64)).unwrap_or(0);
            out.push(RawRecord { frn, parent_frn: parent, name: e.file_name().to_string_lossy().into_owned(), dir: dirf, hidden: false, system: false, size: if dirf { 0 } else { md.len() }, mtime });
            if dirf && !md.file_type().is_symlink() {
                stack.push((e.path(), frn));
            }
        }
    }
    out
}

// ───────── 본체 ─────────

pub fn start(shared: Arc<Shared>) {
    std::thread::Builder::new()
        .name("index".into())
        .spawn(move || run(shared))
        .ok();
}

fn run(shared: Arc<Shared>) {
    // 1) 저장된 색인 먼저
    let t = Instant::now();
    if let Ok(f) = File::open(db_path()) {
        if let Ok(ix) = Index::load(&mut BufReader::with_capacity(4 << 20, f)) {
            let n = ix.alive_count;
            info!("저장된 색인 불러옴: {}개, {} ms", n, t.elapsed().as_millis());
            *write_ix(&shared) = ix;
            post_index_changed(&shared);
            set_status(&shared, format!("저장된 색인 {}개 불러옴 ({} ms) · 변경 확인 중…", n, t.elapsed().as_millis()));
        }
    }

    // 2) 방식 고르기 (서비스가 늦게 켜지면 사용자 폴더 모드에서 기다리다 넘어감)
    let (mode, drives) = loop {
        if let Some(d) = svc_list() {
            break (Mode::Service, d);
        } else if is_admin() {
            break (Mode::Direct, direct_list());
        }
        shared.mode.store(Mode::Folders as u8, Ordering::SeqCst);
        folders_once(&shared);
    };
    shared.mode.store(mode as u8, Ordering::SeqCst);
    info!("색인 방식: {} · 드라이브 {:?}", match mode { Mode::Service => "서비스", Mode::Direct => "직접(관리자)", Mode::Folders => "사용자 폴더" }, drives.iter().map(|d| d.0).collect::<Vec<_>>());

    // 3) 드라이브마다 저장된 상태로 따라잡을 수 있는지
    let can_catch_up = {
        let ix = shared.ix.read().unwrap();
        !ix.vols.is_empty()
            && ix.vols.len() == drives.len()
            && drives.iter().all(|(l, s)| ix.vols.iter().any(|v| v.label == format!("{l}:") && v.serial == *s && v.journal_id != 0))
    };
    if !can_catch_up {
        full_load(&shared, mode, &drives);
    } else {
        info!("저장된 색인에서 변경 기록으로 따라잡기");
    }

    // 4) 드라이브마다 변경 지켜보기
    let vols: Vec<(u16, char)> = {
        let ix = shared.ix.read().unwrap();
        ix.vols.iter().enumerate().filter_map(|(i, v)| v.label.chars().next().map(|c| (i as u16, c))).collect()
    };
    for (vol, letter) in vols {
        let sh = shared.clone();
        std::thread::Builder::new().name(format!("usn-{letter}")).spawn(move || watch(sh, mode, vol, letter)).ok();
    }
    let drive_names: Vec<String> = drives.iter().map(|d| format!("{}:", d.0)).collect();
    set_status(&shared, format!("{} 색인됨 · 실시간", drive_names.join(" · ")));

    // 5) 주기적으로 저장 + 시퀀스 다시 계산
    let mut last_save = Instant::now();
    let mut next_seq = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(2));
        // 시퀀스 다시 계산: 읽기 잠금으로 계산(화면 안 막음) → 쓰기 잠금으로 짧게 반영.
        // 오래 걸리면 그만큼 덜 자주 (계산 시간의 20배는 쉼)
        let changed = if Instant::now() >= next_seq && shared.ix.read().unwrap().seq_dirty() {
            let t = Instant::now();
            let plan = sidfinder_index::seq::compute(&shared.ix.read().unwrap());
            let cost = t.elapsed();
            {
                let mut ix = write_ix(&shared);
                let _p = crate::perf::held("시퀀스 반영(쓰기 잠금)", 80);
                sidfinder_index::seq::apply(&mut ix, plan);
            }
            if cost.as_millis() >= 100 {
                info!("시퀀스 계산 {}ms (뒤에서)", cost.as_millis());
            }
            next_seq = Instant::now() + (cost * 20).max(Duration::from_secs(2));
            true
        } else {
            false
        };
        if changed {
            post_index_changed(&shared);
        }
        if shared.dirty.load(Ordering::SeqCst) && last_save.elapsed() > Duration::from_secs(300) {
            save(&shared);
            last_save = Instant::now();
        }
    }
}

fn full_load(shared: &Arc<Shared>, mode: Mode, drives: &[(char, u64)]) {
    let t = Instant::now();
    let mut ix = Index::new();
    let mut total = 0usize;
    for (letter, _) in drives {
        set_status(shared, format!("{letter}: 드라이브 읽는 중…"));
        let mft = match mode {
            Mode::Service => svc_mft(*letter),
            _ => direct_mft(*letter),
        };
        let Some(m) = mft else {
            error!("{letter}: 드라이브를 읽지 못함");
            continue;
        };
        info!("{letter}: {}개 읽음", m.recs.len());
        let vol = ix.add_volume(&format!("{letter}:"));
        ix.bulk_load(vol, &m.recs);
        let v = &mut ix.vols[vol as usize];
        v.journal_id = m.journal;
        v.next_usn = m.next;
        v.serial = m.serial;
        total += m.recs.len();
    }
    ix.finish();
    *write_ix(&shared) = ix;
    shared.dirty.store(true, Ordering::SeqCst);
    post_index_changed(shared);
    set_status(shared, format!("색인 완료: {}개, {:.1}초", total, t.elapsed().as_secs_f32()));
    info!("전체 색인 완료: {}개, {:.1}초", total, t.elapsed().as_secs_f32());
    save(shared);
}

fn watch(shared: Arc<Shared>, mode: Mode, vol: u16, letter: char) {
    let mut last_post = Instant::now() - Duration::from_secs(1);
    let mut fails = 0u64;
    loop {
        let (journal, start) = {
            let ix = shared.ix.read().unwrap();
            let v = &ix.vols[vol as usize];
            (v.journal_id, v.next_usn)
        };
        let r = match mode {
            Mode::Service => svc_wait(letter, journal, start),
            _ => direct_wait(letter, journal, start),
        };
        match r {
            Wait::Changes(ch, next) => {
                fails = 0;
                if ch.is_empty() && next == start {
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                {
                    let mut ix = write_ix(&shared);
                    let _p = crate::perf::held("실시간 변경 반영(쓰기 잠금)", 80);
                    // 여러 개를 모아서 이름순 목록을 한 번에 고침
                    ix.begin_batch();
                    for c in &ch {
                        match c {
                            Change::Up(r) => {
                                ix.upsert(vol, r);
                            }
                            Change::Del(frn) => ix.remove(vol, *frn),
                        }
                    }
                    ix.end_batch();
                    ix.vols[vol as usize].next_usn = next;
                }
                if !ch.is_empty() {
                    shared.dirty.store(true, Ordering::SeqCst);
                    // 너무 자주 화면을 다시 그리지 않게
                    if last_post.elapsed() > Duration::from_millis(250) {
                        post_index_changed(&shared);
                        last_post = Instant::now();
                    } else {
                        shared.pending_refresh.store(true, Ordering::SeqCst);
                    }
                }
            }
            Wait::Gone => {
                warn!("{letter}: 변경 기록이 끊겨 다시 읽음");
                // 기록이 끊김 → 이 드라이브만 다시 읽기
                set_status(&shared, format!("{letter}: 변경 기록이 끊겨 다시 읽는 중…"));
                let m = match mode {
                    Mode::Service => svc_mft(letter),
                    _ => direct_mft(letter),
                };
                if let Some(m) = m {
                    let mut ix = write_ix(&shared);
                    // 이 볼륨 항목을 모두 지우고 다시 넣기
                    for e in ix.entries.iter_mut() {
                        if e.vol == vol && e.flags & sidfinder_index::store::F_ROOT == 0 {
                            e.flags |= sidfinder_index::store::F_DELETED;
                        }
                    }
                    let root = ix.vols[vol as usize].root;
                    ix.vols[vol as usize].frn_map = vec![sidfinder_index::NONE; 6];
                    ix.vols[vol as usize].frn_map[5] = root;
                    ix.bulk_load(vol, &m.recs);
                    ix.vols[vol as usize].journal_id = m.journal;
                    ix.vols[vol as usize].next_usn = m.next;
                    ix.alive_count = ix.entries.iter().filter(|e| e.alive()).count();
                    ix.finish();
                }
                post_index_changed(&shared);
                set_status(&shared, "색인됨 · 실시간".into());
            }
            Wait::Fail => {
                fails += 1;
                if fails == 1 || fails % 100 == 0 {
                    warn!("{letter}: 변경 기록 받기 실패 ({fails}번째) — 서비스 확인");
                }
                std::thread::sleep(Duration::from_secs(3))
            }
        }
    }
}

/// 서비스가 없을 때: 사용자 폴더를 한 번 훑고, 2분 동안 서비스가 켜지는지 지켜봄
fn folders_once(shared: &Arc<Shared>) {
    let home = std::env::var("USERPROFILE").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    let t = Instant::now();
    set_status(shared, "SID Finder 서비스가 꺼져 있어 사용자 폴더만 색인합니다…".into());
    let recs = walk_folder(&home);
    let mut ix = Index::new();
    let vol = ix.add_volume(&home.to_string_lossy());
    let n = recs.len();
    ix.bulk_load(vol, &recs);
    ix.finish();
    *write_ix(&shared) = ix;
    post_index_changed(shared);
    warn!("서비스가 꺼져 있어 사용자 폴더만 색인: {}개", n);
    set_status(shared, format!("사용자 폴더 {}개 ({:.1}초) · 서비스가 켜지면 전체 드라이브로 바뀝니다", n, t.elapsed().as_secs_f32()));
    for _ in 0..24 {
        std::thread::sleep(Duration::from_secs(5));
        if svc_list().is_some() {
            return;
        }
    }
}

