//! 화면 스레드와 색인 스레드가 함께 쓰는 것

use sidfinder_index::Index;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8};
use std::sync::{Mutex, RwLock};

pub struct Shared {
    /// 읽기(화면 그리기·검색)는 여럿이 동시에, 쓰기(실시간 변경)는 혼자
    pub ix: RwLock<Index>,
    pub status: Mutex<String>,
    /// 메인 창 핸들 (메시지 보내기용)
    pub hwnd: AtomicIsize,
    pub dirty: AtomicBool,
    pub pending_refresh: AtomicBool,
    pub mode: AtomicU8,
}

impl Shared {
    pub fn new() -> Self {
        Shared {
            ix: RwLock::new(Index::new()),
            status: Mutex::new("색인 준비 중…".into()),
            hwnd: AtomicIsize::new(0),
            dirty: AtomicBool::new(false),
            pending_refresh: AtomicBool::new(false),
            mode: AtomicU8::new(0),
        }
    }
}

pub const WM_INDEX: u32 = 0x8000 + 1; // WM_APP + 1
pub const WM_STATUS: u32 = 0x8000 + 2;
pub const WM_THUMB: u32 = 0x8000 + 3;
pub const WM_TRAY: u32 = 0x8000 + 4;
pub const WM_UPDATE: u32 = 0x8000 + 5;
pub const WM_RESULTS: u32 = 0x8000 + 6;

#[cfg(windows)]
fn post(sh: &Shared, msg: u32) {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    let h = sh.hwnd.load(Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), msg, WPARAM(0), LPARAM(0));
        }
    }
}
#[cfg(not(windows))]
fn post(_: &Shared, _: u32) {}

pub fn post_index_changed(sh: &Shared) {
    post(sh, WM_INDEX);
}

pub fn set_status(sh: &Shared, s: String) {
    *sh.status.lock().unwrap() = s;
    post(sh, WM_STATUS);
}
