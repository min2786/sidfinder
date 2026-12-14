//! 느림 감지 센서
//!
//! 화면 스레드가 메시지를 처리하지 못하고 멈춰 있는 시간을 잰다.
//! - 화면 스레드: 메시지를 받을 때마다 `beat`, 기다리러 갈 때 `idle` 을 부른다.
//!   두 번 사이가 SLOW_MS 넘게 걸렸으면 "멈춤" 한 건으로 기록 (무슨 작업 중이었는지 같이)
//! - 감시 스레드: 화면 스레드가 SAMPLE_MS 넘게 응답이 없으면 잠깐 세워서
//!   그 순간 실행 중이던 함수 목록(스택)을 찍는다 → 로그에 "어디서" 멈췄는지 남김
//! - 다른 스레드: `held("이름")` 으로 색인 잠금을 오래 쥐고 있는 곳을 기록
//!
//! 로그 예: [주의] [느림] 화면 멈춤 312ms · 작업: 검색 "003 png" → 12,345줄 · 메시지: WM_COMMAND
//!                       · 그때: sidfinder_index::search::fill_bits (search.rs:180) ← sidfinder::ui::App::run_search (ui.rs:650)

use sidfinder_ntfs::{info, warn};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 이만큼 넘게 멈추면 기록
pub const SLOW_MS: u64 = 120;
/// 이만큼 넘게 응답이 없으면 스택을 찍음
const SAMPLE_MS: u64 = 100;
/// 1분에 최대 기록 수 (로그가 넘치지 않게)
const MAX_PER_MIN: u32 = 30;

static START: OnceLock<Instant> = OnceLock::new();
static LAST_BEAT: AtomicU64 = AtomicU64::new(0);
static IDLE: AtomicBool = AtomicBool::new(true);
/// 메시지 루프가 GetMessage 안에서 기다리는 중 (다른 프로그램이 보낸 메시지가 이 안에서 처리됨)
static IN_GETMSG: AtomicBool = AtomicBool::new(false);
static MODAL: AtomicU32 = AtomicU32::new(0);
static LAST_MSG: AtomicU32 = AtomicU32::new(0);
static MAIN_THREAD: AtomicUsize = AtomicUsize::new(0);
static OP: Mutex<String> = Mutex::new(String::new());
static GAPS: Mutex<Vec<Gap>> = Mutex::new(Vec::new());
/// (멈춤이 시작된 시각, 찍은 스택)
static SAMPLE: Mutex<Option<(u64, Vec<u64>)>> = Mutex::new(None);
/// 스택을 찍어 보니 "메시지 기다리는 중"이었던 구간 (그 구간 시작 시각)
static WAITING_AT: AtomicU64 = AtomicU64::new(0);
static COUNT: AtomicU64 = AtomicU64::new(0);
static WORST: AtomicU64 = AtomicU64::new(0);

struct Gap {
    at: u64,
    ms: u64,
    msg: u32,
    op: String,
}

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// 화면 스레드에서 한 번 (메시지 루프 시작 전)
pub fn init() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE};
        use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread};
        let mut h = HANDLE::default();
        let p = GetCurrentProcess();
        if DuplicateHandle(p, GetCurrentThread(), p, &mut h, 0, false, DUPLICATE_SAME_ACCESS).is_ok() {
            MAIN_THREAD.store(h.0 as usize, SeqCst);
        }
    }
    LAST_BEAT.store(now_ms(), SeqCst);
    std::thread::Builder::new().name("perf-watch".into()).spawn(watch).ok();
}

#[inline]
fn close_gap(now: u64) {
    let prev = LAST_BEAT.swap(now, SeqCst);
    let was_idle = IDLE.load(SeqCst);
    let waited = WAITING_AT.load(SeqCst) == prev;
    if !was_idle && !waited && MODAL.load(SeqCst) == 0 && now.saturating_sub(prev) >= SLOW_MS {
        let op = OP.lock().map(|o| o.clone()).unwrap_or_default();
        if let Ok(mut g) = GAPS.lock() {
            if g.len() < 64 {
                g.push(Gap { at: prev, ms: now - prev, msg: LAST_MSG.load(SeqCst), op });
            }
        }
    }
}

/// 화면 스레드가 메시지를 받음 (메시지 루프 + 창 프로시저 시작)
#[inline]
pub fn beat(msg: u32) {
    let now = now_ms();
    close_gap(now);
    IDLE.store(false, SeqCst);
    LAST_MSG.store(msg, SeqCst);
}

/// 화면 스레드가 기다리러 감 (GetMessage 직전, 메뉴·대화상자 대기)
#[inline]
pub fn idle() {
    close_gap(now_ms());
    IDLE.store(true, SeqCst);
    if let Ok(mut o) = OP.lock() {
        o.clear();
    }
}

/// 메시지 루프: GetMessage 직전/직후
pub fn wait_begin() {
    idle();
    IN_GETMSG.store(true, SeqCst);
}
pub fn wait_end(msg: u32) {
    IN_GETMSG.store(false, SeqCst);
    beat(msg);
}

/// 창 프로시저 끝: GetMessage 안에서 불려 온 것(다른 프로그램이 보낸 메시지)이면 다시 기다림 상태로
#[inline]
pub fn leave() {
    if IN_GETMSG.load(SeqCst) {
        idle();
    }
}

/// 창 크기 조절·이동처럼 윈도우가 따로 도는 동안은 재지 않음
pub fn modal_enter() {
    MODAL.fetch_add(1, SeqCst);
}
pub fn modal_exit() {
    let _ = MODAL.fetch_update(SeqCst, SeqCst, |v| Some(v.saturating_sub(1)));
    LAST_BEAT.store(now_ms(), SeqCst);
}

/// 지금 하는 작업 이름 (멈춤 기록에 같이 남음)
pub fn op(s: impl Into<String>) {
    if let Ok(mut o) = OP.lock() {
        *o = s.into();
    }
}

/// 다른 스레드에서: 이 블록이 오래 걸리면 기록 (예: 색인 잠금을 쥔 채 작업)
pub struct Held {
    name: &'static str,
    t: Instant,
    limit: u64,
}
pub fn held(name: &'static str, limit_ms: u64) -> Held {
    Held { name, t: Instant::now(), limit: limit_ms }
}
impl Drop for Held {
    fn drop(&mut self) {
        let ms = self.t.elapsed().as_millis() as u64;
        if ms >= self.limit && allow() {
            warn!("[느림] {} {}ms ({} 스레드)", self.name, ms, std::thread::current().name().unwrap_or("?"));
        }
    }
}

/// 섬네일 한 장이 오래 걸렸을 때
pub fn slow_thumb(path: &str, size: i32, ms: u64) {
    if ms >= 1000 && allow() {
        let ext = path.rsplit('.').next().unwrap_or("");
        let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        warn!("[느림] 섬네일 {}ms · .{} {:.1}MB · {}px · {}", ms, ext, bytes as f64 / 1e6, size, path);
    }
}

static MINUTE: AtomicU64 = AtomicU64::new(0);
static IN_MINUTE: AtomicU32 = AtomicU32::new(0);
fn allow() -> bool {
    let m = now_ms() / 60_000;
    if MINUTE.swap(m, SeqCst) != m {
        IN_MINUTE.store(0, SeqCst);
    }
    IN_MINUTE.fetch_add(1, SeqCst) < MAX_PER_MIN
}

fn watch() {
    let mut sampled_for = 0u64;
    let mut last_summary = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(15));
        let beat = LAST_BEAT.load(SeqCst);
        let busy = !IDLE.load(SeqCst) && MODAL.load(SeqCst) == 0;
        if busy && sampled_for != beat && now_ms().saturating_sub(beat) >= SAMPLE_MS {
            sampled_for = beat;
            if let Some(frames) = capture_main() {
                // 맨 위가 메시지 기다리기(윈도우의 대기 루프: 스크롤바 끌기·클릭 확인 등)면 바쁜 게 아님
                if frames.first().map(|&a| is_waiting(a)).unwrap_or(false) {
                    WAITING_AT.store(beat, SeqCst);
                    continue;
                }
                if let Ok(mut s) = SAMPLE.lock() {
                    *s = Some((beat, frames));
                }
            }
        }
        // 끝난 멈춤 기록
        let gaps: Vec<Gap> = GAPS.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default();
        for g in gaps {
            COUNT.fetch_add(1, SeqCst);
            WORST.fetch_max(g.ms, SeqCst);
            if !allow() {
                continue;
            }
            let stack = SAMPLE.lock().ok().and_then(|s| s.as_ref().filter(|(at, _)| *at == g.at).map(|(_, f)| f.clone()));
            let mut line = format!("[느림] 화면 멈춤 {}ms", g.ms);
            if !g.op.is_empty() {
                line += &format!(" · 작업: {}", g.op);
            }
            line += &format!(" · 메시지: {}", msg_name(g.msg));
            if let Some(f) = stack {
                line += &format!(" · 그때: {}", symbolize(&f));
            }
            warn!("{line}");
        }
        // 30분마다 요약
        if last_summary.elapsed() > Duration::from_secs(1800) {
            last_summary = Instant::now();
            let n = COUNT.swap(0, SeqCst);
            let w = WORST.swap(0, SeqCst);
            if n > 0 {
                info!("[느림] 최근 30분 요약: 멈춤 {n}번, 가장 길었던 것 {w}ms");
            }
        }
    }
}

fn msg_name(m: u32) -> String {
    let n = match m {
        0x0000 => "WM_NULL",
        0x0005 => "WM_SIZE",
        0x000F => "WM_PAINT",
        0x0014 => "WM_ERASEBKGND",
        0x0024 => "WM_GETMINMAXINFO",
        0x002B => "WM_DRAWITEM",
        0x004A => "WM_COPYDATA",
        0x004E => "WM_NOTIFY",
        0x0100 => "WM_KEYDOWN",
        0x0102 => "WM_CHAR",
        0x0111 => "WM_COMMAND",
        0x0112 => "WM_SYSCOMMAND",
        0x0113 => "WM_TIMER",
        0x0114 => "WM_HSCROLL",
        0x0115 => "WM_VSCROLL",
        0x0200 => "WM_MOUSEMOVE",
        0x0201 => "WM_LBUTTONDOWN",
        0x0202 => "WM_LBUTTONUP",
        0x0203 => "WM_LBUTTONDBLCLK",
        0x0204 => "WM_RBUTTONDOWN",
        0x020A => "WM_MOUSEWHEEL",
        0x0210 => "WM_PARENTNOTIFY",
        0x0006 => "WM_ACTIVATE",
        0x0007 => "WM_SETFOCUS",
        0x0030 => "WM_SETFONT",
        0x0047 => "WM_WINDOWPOSCHANGED",
        0x02E0 => "WM_DPICHANGED",
        0x8001 => "색인 바뀜",
        0x8002 => "상태 알림",
        0x8003 => "섬네일 도착",
        0x8004 => "트레이",
        0x8005 => "업데이트",
        _ => "",
    };
    if n.is_empty() {
        format!("0x{m:04X}")
    } else {
        n.to_string()
    }
}

// ───────── 스택 찍기 (x64 윈도우) ─────────

#[cfg(all(windows, target_arch = "x86_64"))]
fn capture_main() -> Option<Vec<u64>> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Diagnostics::Debug::*;
    use windows::Win32::System::Threading::{ResumeThread, SuspendThread};
    let h = HANDLE(MAIN_THREAD.load(SeqCst) as *mut _);
    if h.is_invalid() || h.0.is_null() {
        return None;
    }
    // 세워 둔 동안에는 메모리를 할당하지 않는다 (상대가 힙 잠금을 쥐고 있을 수 있음)
    let mut frames = [0u64; 40];
    let mut n = 0usize;
    unsafe {
        if SuspendThread(h) == u32::MAX {
            return None;
        }
        let mut ctx = CONTEXT { ContextFlags: CONTEXT_FULL_AMD64, ..Default::default() };
        if GetThreadContext(h, &mut ctx).is_ok() {
            while n < frames.len() && ctx.Rip != 0 {
                frames[n] = ctx.Rip;
                n += 1;
                let mut base = 0u64;
                let fe = RtlLookupFunctionEntry(ctx.Rip, &mut base, None);
                if fe.is_null() {
                    // 잎 함수: 돌아갈 주소가 스택 맨 위
                    if ctx.Rsp == 0 {
                        break;
                    }
                    ctx.Rip = *(ctx.Rsp as *const u64);
                    ctx.Rsp += 8;
                } else {
                    let mut hd: *mut core::ffi::c_void = std::ptr::null_mut();
                    let mut est = 0u64;
                    let _ = RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, ctx.Rip, fe, &mut ctx, &mut hd, &mut est, None);
                }
            }
        }
        ResumeThread(h);
    }
    Some(frames[..n].to_vec())
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn capture_main() -> Option<Vec<u64>> {
    None
}

/// 주소 → "함수 (파일:줄)". 프로그램 옆 sidfinder.pdb 를 씀. 윈도우 쪽 함수는 짧게 묶음
#[cfg(windows)]
fn symbolize(frames: &[u64]) -> String {
    use windows::Win32::System::Diagnostics::Debug::*;
    use windows::Win32::System::Threading::GetCurrentProcess;
    static READY: OnceLock<bool> = OnceLock::new();
    let ok = *READY.get_or_init(|| unsafe {
        SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES);
        // 프로그램 폴더에서 sidfinder.pdb 를 찾게
        let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string())).unwrap_or_default();
        let w: Vec<u16> = dir.encode_utf16().chain(std::iter::once(0)).collect();
        SymInitializeW(GetCurrentProcess(), windows::core::PCWSTR(w.as_ptr()), true).is_ok()
    });
    let mut out: Vec<String> = Vec::new();
    let mut os_run = 0;
    for &a in frames {
        let mut name = String::new();
        let mut place = String::new();
        if ok {
            unsafe {
                #[repr(C)]
                struct Buf {
                    s: SYMBOL_INFOW,
                    more: [u16; 512],
                }
                let mut b: Buf = std::mem::zeroed();
                b.s.SizeOfStruct = std::mem::size_of::<SYMBOL_INFOW>() as u32;
                b.s.MaxNameLen = 512;
                let mut disp = 0u64;
                if SymFromAddrW(GetCurrentProcess(), a, Some(&mut disp), &mut b.s).is_ok() {
                    let p = b.s.Name.as_ptr();
                    let len = (b.s.NameLen as usize).min(512);
                    name = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                }
                let mut line = IMAGEHLP_LINEW64 { SizeOfStruct: std::mem::size_of::<IMAGEHLP_LINEW64>() as u32, ..Default::default() };
                let mut d2 = 0u32;
                if SymGetLineFromAddrW64(GetCurrentProcess(), a, &mut d2, &mut line).is_ok() && !line.FileName.is_null() {
                    let f = line.FileName.to_string().unwrap_or_default();
                    let short = f.rsplit(['\\', '/']).next().unwrap_or(&f).to_string();
                    place = format!("{}:{}", short, line.LineNumber);
                }
            }
        }
        let module = if name.is_empty() { module_of(a) } else { String::new() };
        let ours = !place.is_empty() || name.starts_with("sidfinder") || module.starts_with("sidfinder.exe");
        if !ours {
            // 윈도우·라이브러리 안쪽은 이름만 짧게, 연속되면 한 번만
            os_run += 1;
            if os_run <= 2 {
                out.push(if name.is_empty() { module } else { name });
            } else if os_run == 3 {
                out.push("…".into());
            }
            continue;
        }
        os_run = 0;
        // 내 코드: 함수 이름에서 제네릭 꼬리 정리
        let short = name.split('<').next().unwrap_or(&name).trim_end_matches("::").to_string();
        let short = if short.is_empty() { module } else { short };
        let stop = short == "sidfinder::ui::run"; // 그 아래(프로그램 시작 부분)는 늘 같아서 생략
        out.push(if place.is_empty() { short } else { format!("{short} ({place})") });
        if stop || out.len() >= 14 {
            break;
        }
    }
    out.join(" ← ")
}

/// 주소가 "메시지를 기다리는" 윈도우 함수 안인지
#[cfg(windows)]
fn is_waiting(a: u64) -> bool {
    let name = symbolize(&[a]);
    ["GetMessage", "WaitMessage", "MsgWaitForMultipleObjects", "PeekMessage", "NtUserGetMessage"].iter().any(|w| name.contains(w))
}
#[cfg(not(windows))]
fn is_waiting(_a: u64) -> bool {
    false
}

#[cfg(windows)]
fn module_of(a: u64) -> String {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::*;
    unsafe {
        let mut m = HMODULE::default();
        if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, windows::core::PCWSTR(a as *const u16), &mut m).is_ok() {
            let mut buf = [0u16; 260];
            let n = GetModuleFileNameW(m, &mut buf) as usize;
            let p = String::from_utf16_lossy(&buf[..n]);
            let file = p.rsplit('\\').next().unwrap_or(&p).to_string();
            return format!("{}+0x{:X}", file, a - m.0 as u64);
        }
    }
    format!("0x{a:X}")
}

#[cfg(not(windows))]
fn symbolize(frames: &[u64]) -> String {
    frames.iter().map(|a| format!("0x{a:X}")).collect::<Vec<_>>().join(" ← ")
}
