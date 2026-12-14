//! SID Finder 색인 서비스
//!
//! 관리자 권한(LocalSystem)으로 돌면서 NTFS 볼륨의 MFT 와 USN 변경 기록을 읽어,
//! 일반 권한으로 도는 SID Finder 에 파이프로 넘겨준다. 색인 자체는 SID Finder 가 들고 있음.
//!
//! sidfinder-svc.exe            서비스로 실행 (SCM 이 부름)
//! sidfinder-svc.exe console    콘솔에서 실행 (시험용, 관리자 권한 필요)
//! sidfinder-svc.exe bench C    C: MFT 읽기 속도 측정

#[cfg(not(windows))]
fn main() {
    eprintln!("윈도우 전용");
}

#[cfg(windows)]
fn main() {
    win::main();
}

#[cfg(windows)]
mod win {
    use sidfinder_ntfs::proto::*;
    use sidfinder_ntfs::win::{ntfs_drives, Error, Volume};
    use std::ffi::{c_void, OsString};
    use std::io::{self, BufWriter, Read, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{FlushFileBuffers, ReadFile, WriteFile, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::Pipes::*;
    use windows_service::service::*;
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::{define_windows_service, service_dispatcher};

    pub const SERVICE_NAME: &str = "SIDFinderIndex";

    fn log_dir() -> std::path::PathBuf {
        let base = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into());
        std::path::PathBuf::from(base).join("SID Finder").join("logs")
    }

    pub fn main() {
        sidfinder_ntfs::log::init(&log_dir(), "service");
        sidfinder_ntfs::log::install_panic_hook();
        let args: Vec<String> = std::env::args().collect();
        match args.get(1).map(|s| s.as_str()) {
            Some("console") => {
                let stop = Arc::new(AtomicBool::new(false));
                println!("SID Finder 색인 서비스 (콘솔) — {PIPE_NAME}");
                serve(stop);
            }
            Some("race") => race(args.get(2).and_then(|s| s.chars().next()).unwrap_or('C'), &args[3.min(args.len())..]),
            Some("bench") => bench(args.get(2).and_then(|s| s.chars().next()).unwrap_or('C')),
            _ => {
                if let Err(e) = service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
                    eprintln!("서비스로 실행할 수 없음: {e}. 시험할 때는 'console' 을 붙이세요.");
                }
            }
        }
    }

    fn bench(letter: char) {
        let t = std::time::Instant::now();
        let v = match Volume::open(letter) {
            Ok(v) => v,
            Err(e) => {
                println!("열기 실패 {letter}: {e} (관리자 권한 필요)");
                std::process::exit(2);
            }
        };
        let recs = v.read_mft(|_, _| {}).unwrap_or_else(|e| {
            println!("MFT 읽기 실패: {e}");
            std::process::exit(3)
        });
        let read = t.elapsed();
        let j = v.query_journal().ok();
        let mut ix = sidfinder_index::Index::new();
        let vol = ix.add_volume(&format!("{letter}:"));
        let t2 = std::time::Instant::now();
        ix.bulk_load(vol, &recs);
        ix.finish();
        let build = t2.elapsed();
        let q = sidfinder_index::query::parse("exe", sidfinder_index::Filter::All, Default::default(), 0, 540);
        let r = sidfinder_index::search::search(&mut ix, &q, sidfinder_index::SortKey::Name, false, false);
        let q2 = sidfinder_index::query::parse("png", sidfinder_index::Filter::Picture, Default::default(), 0, 540);
        let r2 = sidfinder_index::search::search(&mut ix, &q2, sidfinder_index::SortKey::Name, false, true);
        println!("드라이브 {letter}: 항목 {} | MFT 읽기 {:?} | 색인 {:?} | 메모리 {} MB | 저널 {:?}", recs.len(), read, build, ix.memory_bytes() >> 20, j.map(|j| j.UsnJournalID));
        println!("검색 'exe': {}개 {:.1}ms | 'png' 사진 묶기: {}개 → {}줄 {:.1}ms | 시퀀스 묶음 {}", r.matched, r.micros as f64 / 1000.0, r2.matched, r2.rows.len(), r2.micros as f64 / 1000.0, ix.seqs.len());
        // 경로 확인 몇 개
        for &id in r.rows.iter().take(3) {
            println!("  {}", ix.path(id));
        }
    }

    /// Everything 과 대결: C: 를 처음부터 색인하고, 같은 검색어를 5번씩 돌려 중간값 출력
    fn race(letter: char, queries: &[String]) {
        let t = std::time::Instant::now();
        let v = Volume::open(letter).expect("관리자 권한 필요");
        let recs = v.read_mft(|_, _| {}).expect("MFT");
        let read = t.elapsed();
        let mut ix = sidfinder_index::Index::new();
        let vol = ix.add_volume(&format!("{letter}:"));
        ix.bulk_load(vol, &recs);
        ix.finish();
        println!("RACE index items={} total_ms={} mft_ms={} mem_mb={}", recs.len(), t.elapsed().as_millis(), read.as_millis(), ix.memory_bytes() >> 20);
        {
            let root = ix.vols[vol as usize].root;
            let top: Vec<String> = (0..ix.entries.len() as u32).filter(|&i| ix.entries[i as usize].alive() && ix.entries[i as usize].parent == root).map(|i| ix.name(i).to_string()).collect();
            let hidden = ix.entries.iter().filter(|e| e.flags & sidfinder_index::store::F_SYSMETA != 0).count();
            println!("RACE 뿌리 바로 아래 {}개: {:?}", top.len(), top.iter().take(40).collect::<Vec<_>>());
            println!("RACE 시스템 영역으로 숨김 {}개, 보이는 항목 {}개", hidden, ix.alive_count);
        }
        drop(recs);
        for q in queries {
            let mut times = Vec::new();
            let mut n = 0;
            for _ in 0..5 {
                let t = std::time::Instant::now();
                let qq = sidfinder_index::query::parse(q, sidfinder_index::Filter::All, Default::default(), 0, 540);
                let r = sidfinder_index::search::search(&mut ix, &qq, sidfinder_index::SortKey::Name, false, false);
                times.push(t.elapsed().as_secs_f64() * 1000.0);
                n = r.matched;
            }
            let first = times[0];
            times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!("RACE sid q=[{q}] count={n} ms={:.1} first={:.1}", times[2], first);
        }
        // 빈 검색(전체) 정렬별
        for (name, sort) in [("이름", sidfinder_index::SortKey::Name), ("경로", sidfinder_index::SortKey::Path), ("크기", sidfinder_index::SortKey::Size), ("날짜", sidfinder_index::SortKey::Date)] {
            let qq = sidfinder_index::query::parse("", sidfinder_index::Filter::All, Default::default(), 0, 540);
            let t = std::time::Instant::now();
            let r = sidfinder_index::search::search(&mut ix, &qq, sort, false, true);
            let first = t.elapsed().as_millis();
            let t = std::time::Instant::now();
            let _ = sidfinder_index::search::search(&mut ix, &qq, sort, false, true);
            println!("RACE sid 전체 {name}순 {}줄 처음 {}ms / 다시 {}ms", r.rows.len(), first, t.elapsed().as_millis());
        }
        // 실시간 변경 300개: 하나씩 vs 묶어서
        let base = ix.vols[vol as usize].frn_map.len() as u64;
        let mk = |i: u64| sidfinder_index::store::RawRecord { frn: base + i, parent_frn: 5, name: format!("race_{i}.tmp"), dir: false, hidden: false, system: false, size: 1, mtime: 0 };
        let t = std::time::Instant::now();
        for i in 0..300 {
            ix.upsert(vol, &mk(i));
        }
        let one = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        ix.begin_batch();
        for i in 300..600 {
            ix.upsert(vol, &mk(i));
        }
        ix.end_batch();
        println!("RACE sid 변경 300개: 하나씩 {}ms / 묶어서 {}ms", one, t.elapsed().as_millis());
        let t = std::time::Instant::now();
        let plan = sidfinder_index::seq::compute(&ix);
        println!("RACE sid 시퀀스 계산 {}ms", t.elapsed().as_millis());
        sidfinder_index::seq::apply(&mut ix, plan);
    }

    define_windows_service!(ffi_service_main, service_main);

    fn service_main(_args: Vec<OsString>) {
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        let handler = move |c| match c {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                s2.store(true, Ordering::SeqCst);
                // 기다리고 있는 ConnectNamedPipe 를 깨우기
                let _ = std::fs::OpenOptions::new().read(true).write(true).open(PIPE_NAME);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        };
        let Ok(h) = service_control_handler::register(SERVICE_NAME, handler) else { return };
        let status = |state, accept| ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accept,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::from_secs(3),
            process_id: None,
        };
        let _ = h.set_service_status(status(ServiceState::Running, ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN));
        sidfinder_ntfs::info!("서비스 시작 (버전 {})", env!("CARGO_PKG_VERSION"));
        serve(stop);
        sidfinder_ntfs::info!("서비스 멈춤");
        let _ = h.set_service_status(status(ServiceState::Stopped, ServiceControlAccept::empty()));
    }

    /// 파이프 연결 하나
    struct Conn(HANDLE);
    unsafe impl Send for Conn {}
    impl Read for Conn {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut n = 0u32;
            unsafe { ReadFile(self.0, Some(buf), Some(&mut n), None) }.map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e))?;
            Ok(n as usize)
        }
    }
    impl Write for Conn {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut n = 0u32;
            unsafe { WriteFile(self.0, Some(buf), Some(&mut n), None) }.map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e))?;
            Ok(n as usize)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Drop for Conn {
        fn drop(&mut self) {
            unsafe {
                let _ = FlushFileBuffers(self.0);
                let _ = DisconnectNamedPipe(self.0);
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn serve(stop: Arc<AtomicBool>) {
        // 로그인한 사용자(AU)는 읽기·쓰기, 시스템·관리자는 전부
        let sddl: Vec<u16> = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)\0".encode_utf16().collect();
        let mut psd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            let _ = ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), SDDL_REVISION_1, &mut psd, None);
        }
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: psd.0, bInheritHandle: false.into() };
        let name: Vec<u16> = PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();
        while !stop.load(Ordering::SeqCst) {
            let h = unsafe {
                CreateNamedPipeW(
                    PCWSTR(name.as_ptr()),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    1 << 20,
                    4096,
                    0,
                    Some(&sa),
                )
            };
            if h.is_invalid() {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
            let connected = unsafe { ConnectNamedPipe(h, None) }.is_ok() || unsafe { windows::Win32::Foundation::GetLastError() } == windows::Win32::Foundation::ERROR_PIPE_CONNECTED;
            if stop.load(Ordering::SeqCst) {
                unsafe {
                    let _ = CloseHandle(h);
                }
                break;
            }
            if !connected {
                unsafe {
                    let _ = CloseHandle(h);
                }
                continue;
            }
            let conn = Conn(h);
            std::thread::spawn(move || {
                let _ = handle(conn);
            });
        }
        if !psd.0.is_null() {
            unsafe {
                let _ = LocalFree(HLOCAL(psd.0 as *mut c_void));
            }
        }
    }

    fn handle(conn: Conn) -> io::Result<()> {
        let mut r = conn;
        let cmd = r8(&mut r)?;
        match cmd {
            CMD_LIST => {
                let drives = ntfs_drives();
                let mut out = vec![];
                w32(&mut out, drives.len() as u32)?;
                for d in drives {
                    w8(&mut out, d as u8)?;
                    w64(&mut out, Volume::open(d).map(|v| v.serial()).unwrap_or(0))?;
                }
                r.write_all(&out)?;
            }
            CMD_MFT => {
                let letter = r8(&mut r)? as char;
                let t0 = std::time::Instant::now();
                let res = (|| -> Result<_, Error> {
                    let v = Volume::open(letter)?;
                    // 저널 위치를 먼저 잡아야 읽는 동안 생긴 변경을 놓치지 않음
                    let j = v.query_journal()?;
                    let recs = v.read_mft(|_, _| {})?;
                    Ok((j.UsnJournalID, j.NextUsn, v.serial(), recs))
                })();
                let mut w = BufWriter::with_capacity(1 << 20, &mut r);
                match res {
                    Ok((jid, next, serial, recs)) => {
                        sidfinder_ntfs::info!("{letter}: MFT 읽기 {}개, {} ms", recs.len(), t0.elapsed().as_millis());
                        w8(&mut w, OK)?;
                        w64(&mut w, jid)?;
                        w64(&mut w, next as u64)?;
                        w64(&mut w, serial)?;
                        w32(&mut w, recs.len() as u32)?;
                        for rec in &recs {
                            write_record(&mut w, rec)?;
                        }
                    }
                    Err(e) => {
                        sidfinder_ntfs::error!("{letter}: MFT 읽기 실패: {e}");
                        w8(&mut w, FAIL)?
                    }
                }
                w.flush()?;
            }
            CMD_WAIT => {
                let letter = r8(&mut r)? as char;
                let jid = r64(&mut r)?;
                let start = r64(&mut r)? as i64;
                let res = Volume::open(letter).and_then(|v| v.read_changes(jid, start, true));
                let mut w = BufWriter::with_capacity(1 << 16, &mut r);
                match res {
                    Ok((changes, next)) => {
                        w8(&mut w, OK)?;
                        w64(&mut w, next as u64)?;
                        w32(&mut w, changes.len() as u32)?;
                        for c in &changes {
                            match c {
                                sidfinder_ntfs::win::Change::Upsert(rec) => {
                                    w8(&mut w, 1)?;
                                    write_record(&mut w, rec)?;
                                }
                                sidfinder_ntfs::win::Change::Delete(frn) => {
                                    w8(&mut w, 2)?;
                                    w64(&mut w, *frn)?;
                                }
                            }
                        }
                    }
                    Err(Error::JournalGone) => {
                        sidfinder_ntfs::warn!("{letter}: 변경 기록이 끊김 → 프로그램이 다시 읽음");
                        w8(&mut w, GONE)?
                    }
                    Err(e) => {
                        sidfinder_ntfs::error!("{letter}: 변경 기록 읽기 실패: {e}");
                        w8(&mut w, FAIL)?
                    }
                }
                w.flush()?;
            }
            _ => {}
        }
        Ok(())
    }
}
