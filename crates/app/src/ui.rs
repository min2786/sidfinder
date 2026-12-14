//! 메인 창 (윈도우 기본 컨트롤)
//!
//! 1줄: [파일][보기][검색] | 필터 아이콘 | 보기 아이콘 4개 | 시퀀스 묶기
//! 2줄: 검색창
//! 본문: 가상 목록(자세히 / 섬네일) + 시퀀스 미리보기(시퀀스 선택 시)
//! 아래: 상태 표시줄

use crate::icons::{self, Icon};
use crate::settings::Settings;
use crate::shared::*;
use crate::thumbs::{Done, Request, Worker};
use crate::update;
use sidfinder_ntfs::{error, info};
use sidfinder_index::query::{parse, Filter, Options};
use sidfinder_index::search::{needs_prepare, prepare, search_ro, Results, SortKey};
use sidfinder_index::query::Query;
use sidfinder_index::seq;
use sidfinder_index::store::NONE;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::Time::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("SIDFinderMain");
const PREVIEW_CLASS: PCWSTR = w!("SIDFinderPreview");

// 명령 번호
const ID_EDIT: usize = 100;
const ID_LIST: usize = 101;
const ID_STATUS: usize = 102;
const ID_TRACK: usize = 103;
const ID_PLAY: usize = 104;
const ID_MENU_FILE: usize = 110;
const ID_MENU_VIEW: usize = 111;
const ID_MENU_SEARCH: usize = 112;
const ID_FILTER0: usize = 200; // + Filter 순번
const ID_VIEW0: usize = 220; // + 0..3
const ID_GROUP: usize = 230;

const C_NEW: usize = 300;
const C_OPEN: usize = 301;
const C_OPEN_FOLDER: usize = 302;
const C_COPY_PATH: usize = 303;
const C_EXPORT: usize = 304;
const C_DRIVES: usize = 305;
const C_SETTINGS: usize = 306;
const C_HIDE: usize = 307;
const C_QUIT: usize = 308;
const C_PREVIEW: usize = 310;
const C_GROUP: usize = 311;
const C_FOLDERS: usize = 309;
const C_VIEW0: usize = 312; // ..315
const C_SORT0: usize = 320; // ..323
const C_REFRESH: usize = 325;
const C_TOPMOST: usize = 326;
const C_CASE: usize = 330;
const C_WORD: usize = 331;
const C_PATH: usize = 332;
const C_DIA: usize = 333;
const C_REGEX: usize = 334;
const C_FILTER0: usize = 340; // ..350
const C_FOCUS: usize = 360;
const C_COPY_NAME: usize = 361;
const C_MENU_F: usize = 362;
const C_MENU_V: usize = 363;
const C_MENU_S: usize = 364;
const C_ESC: usize = 365;
const C_TRAY_SHOW: usize = 370;
const C_UPDATE: usize = 371;
const C_LOGS: usize = 372;

const HOTKEY_ID: i32 = 1;
const TIMER_SEARCH: usize = 1;
const TIMER_PLAY: usize = 2;
const TIMER_REFRESH: usize = 3;
const TIMER_UPDATE: usize = 4;
const TIMER_ZOOM: usize = 5;
const TIMER_PERFTEST: usize = 6;
const TIMER_RERUN: usize = 7;

const PREVIEW_KEY: u64 = 1 << 63;
const TBM_GETPOS: u32 = 0x0400;

#[derive(Clone, Copy, PartialEq)]
enum Btn {
    Menu(usize),
    #[allow(dead_code)]
    Filter(usize),
    View(u8),
    Group,
}

/// 검색은 따로 도는 스레드에서 (화면은 멈추지 않음)
struct SearchJob {
    gen: u64,
    q: Query,
    sort: SortKey,
    desc: bool,
    group: bool,
}
struct SearchDone {
    gen: u64,
    r: Results,
    /// 잠금을 기다린 시간 포함 전체
    total_ms: u128,
}

fn search_thread(sh: Arc<Shared>, rx: std::sync::mpsc::Receiver<SearchJob>, hwnd: isize) {
    while let Ok(mut job) = rx.recv() {
        // 밀려 있으면 마지막 것만
        while let Ok(j) = rx.try_recv() {
            job = j;
        }
        let t = std::time::Instant::now();
        let need = needs_prepare(&sh.ix.read().unwrap(), &job.q, job.sort);
        if need {
            let mut ix = sh.ix.write().unwrap();
            let _p = crate::perf::held("폴더 경로 준비(쓰기 잠금)", 80);
            prepare(&mut ix, &job.q, job.sort);
        }
        let r = {
            let ix = sh.ix.read().unwrap();
            search_ro(&ix, &job.q, job.sort, job.desc, job.group)
        };
        let total_ms = t.elapsed().as_millis();
        if total_ms >= 300 {
            sidfinder_ntfs::warn!("[느림] 검색 {}ms (뒤에서, 화면은 안 멈춤) · {}줄 · 검색만 {}ms", total_ms, r.rows.len(), r.micros / 1000);
        }
        let d = Box::new(SearchDone { gen: job.gen, r, total_ms });
        unsafe {
            if PostMessageW(HWND(hwnd as *mut _), WM_RESULTS, WPARAM(0), LPARAM(Box::into_raw(d) as isize)).is_err() {
                // 창이 없어짐
            }
        }
    }
}

struct App {
    sh: Arc<Shared>,
    search_tx: Option<std::sync::mpsc::Sender<SearchJob>>,
    search_gen: u64,
    searching: bool,
    pending_reset: bool,
    rerun: bool,
    rerun_timer: bool,
    last_done: Option<std::time::Instant>,
    hwnd: HWND,
    edit: HWND,
    list: HWND,
    status: HWND,
    tip: HWND,
    preview: HWND,
    track: HWND,
    play: HWND,
    buttons: Vec<(HWND, Btn)>,
    hot: HWND,
    font: HFONT,
    font_bold: HFONT,
    icon_font: HFONT,
    fluent: bool,
    edit_frame: RECT,
    dpi: u32,
    st: Settings,
    rows: Vec<u32>,
    matched: usize,
    micros: u128,
    query_err: Option<String>,
    sys_small: HIMAGELIST,
    // 섬네일
    worker: Worker,
    himl: HIMAGELIST,
    thumb_px: i32,
    slots: HashMap<u64, i32>,
    lru: VecDeque<u64>,
    free: Vec<i32>,
    pending: HashSet<u64>,
    gen: u32,
    // 미리보기
    pv_on: bool,
    pv_sid: u32,
    pv_frames: Vec<(u32, u32)>,
    pv_pos: usize,
    pv_bmp: HBITMAP,
    playing: bool,
    tray: bool,
    topmost: bool,
    update_note: Option<String>,
    updating: bool,
}

static mut APP: *mut App = std::ptr::null_mut();

#[allow(static_mut_refs)]
fn app() -> &'static mut App {
    unsafe { &mut *APP }
}
fn has_app() -> bool {
    unsafe { !APP.is_null() }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
fn lo(x: usize) -> u16 {
    (x & 0xFFFF) as u16
}
fn hi(x: usize) -> u16 {
    ((x >> 16) & 0xFFFF) as u16
}
fn send(h: HWND, m: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(h, m, WPARAM(w), LPARAM(l)).0 }
}

const FILTERS: [Filter; 11] = Filter::ALL;
const FILTER_ICONS: [Icon; 11] = [Icon::All, Icon::Audio, Icon::Archive, Icon::Doc, Icon::Exe, Icon::Folder, Icon::Picture, Icon::Video, Icon::Max, Icon::Ae, Icon::Cad];
const VIEW_ICONS: [Icon; 4] = [Icon::ViewXL, Icon::ViewL, Icon::ViewM, Icon::ViewDetails];
const VIEW_NAMES: [&str; 4] = ["매우 큰 섬네일 (Ctrl+Shift+1)", "큰 섬네일 (Ctrl+Shift+2)", "중간 섬네일 (Ctrl+Shift+3)", "자세히 (Ctrl+Shift+6)"];
/// 확대 단계 (Ctrl+휠): 0 = 자세히(작은 섬네일), 1~9 = 섬네일 보기
const ZOOM_PX: [i32; 10] = [32, 48, 64, 80, 96, 128, 160, 192, 224, 256];
/// 보기 버튼 4개가 가리키는 단계: 매우 큰, 큰, 중간, 자세히
const VIEW_ZOOM: [u8; 4] = [9, 6, 4, 0];

pub fn run() {
    unsafe {
        let args: Vec<String> = std::env::args().collect();
        let new_window = args.iter().any(|a| a == "--new");
        // 하나만 실행 (이미 있으면 그 창을 띄움)
        if !new_window {
            let _m = CreateMutexW(None, true, w!("SIDFinderSingleInstance"));
            if GetLastError() == ERROR_ALREADY_EXISTS {
                if let Ok(h) = FindWindowW(CLASS, None) {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    if let Some(q) = path_query(&args) {
                        // 탐색기 오른쪽 버튼 → 이미 켜진 창에 폴더 검색 넘기기
                        let mut w: Vec<u16> = q.encode_utf16().collect();
                        let cds = COPYDATASTRUCT { dwData: COPY_QUERY, cbData: (w.len() * 2) as u32, lpData: w.as_mut_ptr() as *mut c_void };
                        SendMessageW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize));
                    } else {
                        let _ = PostMessageW(h, WM_TRAY, WPARAM(0), LPARAM(WM_LBUTTONUP as isize));
                    }
                }
                return;
            }
            std::mem::forget(_m);
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        sidfinder_ntfs::log::init(&crate::source::data_dir().join("logs"), "sidfinder");
        sidfinder_ntfs::log::install_panic_hook();
        info!("SID Finder {} 시작", update::CURRENT);
        let _ = info_os();
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let icc = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES | ICC_BAR_CLASSES | ICC_STANDARD_CLASSES | ICC_WIN95_CLASSES };
        let _ = InitCommonControlsEx(&icc);
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let icon = LoadIconW(hinst, PCWSTR(1 as *const u16)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut c_void),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let pc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(preview_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut c_void),
            lpszClassName: PREVIEW_CLASS,
            ..Default::default()
        };
        RegisterClassExW(&pc);

        let st = Settings::load();
        let (x, y) = if st.x < 0 { (CW_USEDEFAULT, CW_USEDEFAULT) } else { (st.x, st.y) };
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("SID Finder"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, st.w, st.h, None, None, hinst, None).unwrap();
        let sh = Arc::new(Shared::new());
        sh.hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
        let worker = Worker::start(hwnd);
        let (stx, srx) = std::sync::mpsc::channel::<SearchJob>();
        {
            let sh2 = sh.clone();
            let h = hwnd.0 as isize;
            std::thread::Builder::new().name("search".into()).spawn(move || search_thread(sh2, srx, h)).ok();
        }
        let a = Box::new(App {
            sh: sh.clone(),
            search_tx: Some(stx),
            search_gen: 0,
            searching: false,
            pending_reset: false,
            rerun: false,
            rerun_timer: false,
            last_done: None,
            hwnd,
            edit: HWND::default(),
            list: HWND::default(),
            status: HWND::default(),
            tip: HWND::default(),
            preview: HWND::default(),
            track: HWND::default(),
            play: HWND::default(),
            buttons: vec![],
            hot: HWND::default(),
            font: HFONT::default(),
            font_bold: HFONT::default(),
            icon_font: HFONT::default(),
            fluent: false,
            edit_frame: RECT::default(),
            dpi: GetDpiForWindow(hwnd).max(96),
            st,
            rows: vec![],
            matched: 0,
            micros: 0,
            query_err: None,
            sys_small: HIMAGELIST::default(),
            worker,
            himl: HIMAGELIST::default(),
            thumb_px: 0,
            slots: HashMap::new(),
            lru: VecDeque::new(),
            free: vec![],
            pending: HashSet::new(),
            gen: 0,
            pv_on: false,
            pv_sid: NONE,
            pv_frames: vec![],
            pv_pos: 0,
            pv_bmp: HBITMAP::default(),
            playing: false,
            tray: false,
            topmost: false,
            update_note: None,
            updating: false,
        });
        APP = Box::into_raw(a);
        app().create_children(hinst.into());
        // 로그인 때 자동 실행(--background)이면 트레이에만
        if !args.iter().any(|a| a == "--background") {
            let show = if app().st.maximized { SW_SHOWMAXIMIZED } else { SW_SHOW };
            let _ = ShowWindow(hwnd, show);
        }
        app().layout();
        app().apply_view();
        app().add_tray(icon);
        let _ = RegisterHotKey(hwnd, HOTKEY_ID, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'F' as u32);
        crate::source::start(sh);
        let _ = SetFocus(app().edit);
        if let Some(q) = path_query(&args) {
            app().set_query(&q);
        }
        app().run_search(true);
        // 켠 뒤 잠시 있다가 하루 한 번 조용히 확인
        SetTimer(hwnd, TIMER_UPDATE, 15_000, None);
        // 시험용: 느림 센서가 잡는지 확인 (환경변수가 있을 때만)
        if std::env::var_os("SIDFINDER_PERF_TEST").is_some() {
            SetTimer(hwnd, TIMER_PERFTEST, 8_000, None);
        }

        let accel = make_accels();
        let mut msg = MSG::default();
        crate::perf::init();
        loop {
            crate::perf::wait_begin();
            let got = GetMessageW(&mut msg, None, 0, 0).as_bool();
            crate::perf::wait_end(msg.message);
            if !got {
                break;
            }
            if TranslateAcceleratorW(hwnd, accel, &msg) != 0 {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn make_accels() -> HACCEL {
    let c = (FVIRTKEY | FCONTROL).0 as u8;
    let cs = (FVIRTKEY | FCONTROL | FSHIFT).0 as u8;
    let a = (FVIRTKEY | FALT).0 as u8;
    let v = FVIRTKEY.0 as u8;
    let k = |f: u8, key: u16, cmd: usize| ACCEL { fVirt: ACCEL_VIRT_FLAGS(f), key, cmd: cmd as u16 };
    let list = [
        k(c, 'N' as u16, C_NEW),
        k(c, VK_RETURN.0, C_OPEN_FOLDER),
        k(cs, 'C' as u16, C_COPY_PATH),
        k(c, 'S' as u16, C_EXPORT),
        k(c, 'P' as u16, C_SETTINGS),
        k(c, 'W' as u16, C_HIDE),
        k(c, 'Q' as u16, C_QUIT),
        k(a, 'P' as u16, C_PREVIEW),
        k(c, 'G' as u16, C_GROUP),
        k(cs, '1' as u16, C_VIEW0),
        k(cs, '2' as u16, C_VIEW0 + 1),
        k(cs, '3' as u16, C_VIEW0 + 2),
        k(cs, '6' as u16, C_VIEW0 + 3),
        k(v, VK_F5.0, C_REFRESH),
        k(c, 'I' as u16, C_CASE),
        k(c, 'B' as u16, C_WORD),
        k(c, 'U' as u16, C_PATH),
        k(c, 'M' as u16, C_DIA),
        k(c, 'R' as u16, C_REGEX),
        k(c, 'F' as u16, C_FOCUS),
        k(cs, 'F' as u16, C_FOCUS),
        k(a, 'F' as u16, C_MENU_F),
        k(a, 'V' as u16, C_MENU_V),
        k(a, 'S' as u16, C_MENU_S),
    ];
    unsafe { CreateAcceleratorTableW(&list).unwrap_or_default() }
}

impl App {
    fn s(&self, v: i32) -> i32 {
        (v as i64 * self.dpi as i64 / 96) as i32
    }

    fn make_fonts(&mut self) {
        unsafe {
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font);
                let _ = DeleteObject(self.font_bold);
            }
            let mut ncm = NONCLIENTMETRICSW { cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
            let _ = SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, ncm.cbSize, Some(&mut ncm as *mut _ as *mut c_void), 0, self.dpi);
            // Everything 처럼: 윈도우 메뉴 글꼴(한국어 윈도우 = 맑은 고딕 9pt), ClearType 로 또렷하게
            let mut lf = ncm.lfMenuFont;
            if lf.lfHeight == 0 {
                lf = ncm.lfMessageFont;
            }
            let face: Vec<u16> = "맑은 고딕".encode_utf16().collect();
            lf.lfFaceName = [0; 32];
            lf.lfFaceName[..face.len()].copy_from_slice(&face);
            lf.lfQuality = CLEARTYPE_QUALITY;
            lf.lfWeight = 400;
            self.font = CreateFontIndirectW(&lf);
            let mut b = lf;
            b.lfWeight = 700;
            self.font_bold = CreateFontIndirectW(&b);
            if !self.icon_font.is_invalid() {
                let _ = DeleteObject(self.icon_font);
            }
            let (f, fl) = icons::make_font(self.s(14));
            self.icon_font = f;
            self.fluent = fl;
        }
    }

    unsafe fn child(&self, class: PCWSTR, text: &str, style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, id: usize, hinst: HINSTANCE) -> HWND {
        let t = wide(text);
        let h = CreateWindowExW(ex, class, PCWSTR(t.as_ptr()), WS_CHILD | WS_VISIBLE | style, 0, 0, 10, 10, self.hwnd, HMENU(id as *mut c_void), hinst, None).unwrap_or_default();
        send(h, WM_SETFONT, self.font.0 as usize, 1);
        h
    }

    fn create_children(&mut self, hinst: HINSTANCE) {
        self.make_fonts();
        info!("아이콘 글꼴: {}", if self.icon_font.is_invalid() { "없음(선으로 그림)" } else if self.fluent { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" });
        unsafe {
            // 메뉴 버튼 + 아이콘 버튼 (직접 그림)
            for (i, name) in ["파일(F)", "보기(V)", "검색(S)"].iter().enumerate() {
                let h = self.child(w!("BUTTON"), name, WINDOW_STYLE(BS_OWNERDRAW as u32), WINDOW_EX_STYLE(0), ID_MENU_FILE + i, hinst);
                self.buttons.push((h, Btn::Menu(ID_MENU_FILE + i)));
            }
            for i in 0..4u8 {
                let h = self.child(w!("BUTTON"), "", WINDOW_STYLE(BS_OWNERDRAW as u32), WINDOW_EX_STYLE(0), ID_VIEW0 + i as usize, hinst);
                self.buttons.push((h, Btn::View(i)));
            }
            let g = self.child(w!("BUTTON"), "시퀀스 묶기", WINDOW_STYLE(BS_OWNERDRAW as u32), WINDOW_EX_STYLE(0), ID_GROUP, hinst);
            self.buttons.push((g, Btn::Group));
            for (h, _) in &self.buttons {
                let _ = SetWindowSubclass(*h, Some(hover_proc), 1, 0);
            }

            // 검색창
            self.edit = self.child(w!("EDIT"), "", WINDOW_STYLE((ES_AUTOHSCROLL) as u32) | WS_TABSTOP, WINDOW_EX_STYLE(0), ID_EDIT, hinst);
            let cue = wide("파일·폴더 이름 검색  (예: 003 png, ext:max, size:>1gb, dm:이번주, 규원테크\\ render)");
            send(self.edit, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
            let _ = SetWindowSubclass(self.edit, Some(edit_proc), 2, 0);

            // 목록
            self.list = self.child(
                WC_LISTVIEWW,
                "",
                WINDOW_STYLE((LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS | LVS_SHAREIMAGELISTS) as u32) | WS_TABSTOP,
                WINDOW_EX_STYLE(0),
                ID_LIST,
                hinst,
            );
            let ex = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_HEADERDRAGDROP | LVS_EX_LABELTIP;
            send(self.list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
            let _ = SetWindowTheme(self.list, w!("Explorer"), None);
            let _ = SetWindowSubclass(self.list, Some(list_proc), 3, 0);
            let names = ["이름", "경로", "크기", "수정한 날짜"];
            for (i, n) in names.iter().enumerate() {
                let mut t = wide(n);
                let col = LVCOLUMNW {
                    mask: LVCF_TEXT | LVCF_WIDTH | LVCF_FMT,
                    fmt: if i == 2 { LVCFMT_RIGHT } else { LVCFMT_LEFT },
                    cx: self.s(self.st.cols[i]),
                    pszText: PWSTR(t.as_mut_ptr()),
                    ..Default::default()
                };
                send(self.list, LVM_INSERTCOLUMNW, i, &col as *const _ as isize);
            }
            // 시스템 작은 아이콘 목록
            let mut fi = SHFILEINFOW::default();
            let h = SHGetFileInfoW(w!(".txt"), FILE_FLAGS_AND_ATTRIBUTES(0x80), Some(&mut fi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES);
            self.sys_small = HIMAGELIST(h as isize);
            send(self.list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, self.sys_small.0 as isize);

            // 상태 표시줄
            self.status = self.child(STATUSCLASSNAMEW, "", WINDOW_STYLE(SBARS_SIZEGRIP), WINDOW_EX_STYLE(0), ID_STATUS, hinst);

            // 미리보기 창 + 프레임 막대 + 재생
            self.preview = CreateWindowExW(WINDOW_EX_STYLE(0), PREVIEW_CLASS, w!(""), WS_CHILD | WS_CLIPCHILDREN, 0, 0, 10, 10, self.hwnd, None, hinst, None).unwrap_or_default();
            self.track = CreateWindowExW(WINDOW_EX_STYLE(0), TRACKBAR_CLASSW, w!(""), WS_CHILD | WS_VISIBLE | WINDOW_STYLE((TBS_HORZ | TBS_NOTICKS) as u32), 0, 0, 10, 10, self.preview, HMENU(ID_TRACK as *mut c_void), hinst, None).unwrap_or_default();
            self.play = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), w!("▶"), WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32), 0, 0, 10, 10, self.preview, HMENU(ID_PLAY as *mut c_void), hinst, None).unwrap_or_default();
            send(self.play, WM_SETFONT, self.font.0 as usize, 1);

            // 말풍선 도움말
            self.tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, None, WINDOW_STYLE(TTS_ALWAYSTIP as u32), 0, 0, 0, 0, self.hwnd, None, hinst, None).unwrap_or_default();
            let tips: Vec<(HWND, String)> = self
                .buttons
                .iter()
                .map(|(h, b)| {
                    let t = match b {
                        Btn::Filter(i) => format!("{} 필터", FILTERS[*i].label()),
                        Btn::View(i) => VIEW_NAMES[*i as usize].to_string(),
                        Btn::Group => "같은 폴더의 연속 번호 이미지를 한 줄로 묶기 (Ctrl+G)".to_string(),
                        Btn::Menu(_) => String::new(),
                    };
                    (*h, t)
                })
                .collect();
            for (h, t) in tips {
                if t.is_empty() {
                    continue;
                }
                let mut tw = wide(&t);
                let ti = TTTOOLINFOW {
                    cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                    uFlags: TTF_IDISHWND | TTF_SUBCLASS,
                    hwnd: self.hwnd,
                    uId: h.0 as usize,
                    lpszText: PWSTR(tw.as_mut_ptr()),
                    ..Default::default()
                };
                send(self.tip, TTM_ADDTOOLW, 0, &ti as *const _ as isize);
                std::mem::forget(tw);
            }
        }
    }

    fn layout(&mut self) {
        crate::perf::op("화면 배치");
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut rc);
            let w = rc.right;
            let h = rc.bottom;
            send(self.status, WM_SIZE, 0, 0);
            let mut sr = RECT::default();
            let _ = GetWindowRect(self.status, &mut sr);
            let sbh = sr.bottom - sr.top;
            let parts = [w - self.s(560), w - self.s(300), -1];
            send(self.status, SB_SETPARTS, 3, parts.as_ptr() as isize);

            // Everything 의 메뉴 줄 높이에 맞춤 (윈도우 메뉴 높이 + 여유 조금)
            let b = (GetSystemMetricsForDpi(SM_CYMENU, self.dpi) + self.s(2)).max(self.s(22));
            let row = b + self.s(2);
            let mut x = self.s(4);
            let y = self.s(1);
            let dc = GetDC(self.hwnd);
            let of = SelectObject(dc, self.font);
            for (hb, kind) in &self.buttons {
                let bw = match kind {
                    Btn::Menu(_) | Btn::Group => {
                        let mut t = [0u16; 64];
                        let n = GetWindowTextW(*hb, &mut t);
                        let mut sz = SIZE::default();
                        let _ = GetTextExtentPoint32W(dc, &t[..n as usize], &mut sz);
                        sz.cx + self.s(if matches!(kind, Btn::Group) { 34 } else { 16 })
                    }
                    _ => b,
                };
                // 구분선 자리
                match kind {
                    Btn::View(0) => x += self.s(13),
                    Btn::Group => x += self.s(13),
                    _ => {}
                }
                let _ = MoveWindow(*hb, x, y, bw, b, true);
                x += bw + self.s(1);
            }
            SelectObject(dc, of);

            // 검색창: 회색 테두리 칸(부모가 그림) 안에 글자 높이만큼의 입력칸을 가운데로
            let ey = row + self.s(2);
            let eh = self.s(23);
            let fh = {
                let mut tm = TEXTMETRICW::default();
                let o = SelectObject(dc, self.font);
                let _ = GetTextMetricsW(dc, &mut tm);
                SelectObject(dc, o);
                tm.tmHeight
            };
            self.edit_frame = RECT { left: self.s(4), top: ey, right: w - self.s(4), bottom: ey + eh };
            let _ = MoveWindow(self.edit, self.s(4) + self.s(5), ey + (eh - fh) / 2, w - self.s(8) - self.s(10), fh, true);
            let top = ey + eh + self.s(4);
            ReleaseDC(self.hwnd, dc);
            let _ = InvalidateRect(self.hwnd, Some(&RECT { left: 0, top: 0, right: w, bottom: top }), true);
            let body_h = (h - sbh - top).max(0);
            let pw = if self.pv_on { self.s(330) } else { 0 };
            let _ = MoveWindow(self.list, 0, top, w - pw, body_h, true);
            if self.pv_on {
                let _ = MoveWindow(self.preview, w - pw, top, pw, body_h, true);
                let _ = ShowWindow(self.preview, SW_SHOW);
                self.layout_preview();
            } else {
                let _ = ShowWindow(self.preview, SW_HIDE);
            }
            let _ = InvalidateRect(self.hwnd, None, true);
        }
    }

    fn preview_img_rect(&self) -> RECT {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.preview, &mut rc);
        }
        let pad = self.s(10);
        let w = rc.right - pad * 2;
        RECT { left: pad, top: pad, right: pad + w, bottom: pad + (w * 3 / 4) }
    }

    fn layout_preview(&self) {
        let r = self.preview_img_rect();
        let y = r.bottom + self.s(8);
        unsafe {
            let _ = MoveWindow(self.play, r.left, y, self.s(32), self.s(26), true);
            let _ = MoveWindow(self.track, r.left + self.s(36), y, r.right - r.left - self.s(36), self.s(26), true);
        }
    }

    // ───────── 검색 ─────────

    fn options(&self) -> Options {
        Options { case: self.st.case, whole_word: self.st.whole_word, match_path: self.st.match_path, diacritics: self.st.diacritics, regex: self.st.regex }
    }

    fn query_text(&self) -> String {
        unsafe {
            let n = GetWindowTextLengthW(self.edit) as usize;
            let mut b = vec![0u16; n + 1];
            let got = GetWindowTextW(self.edit, &mut b) as usize;
            String::from_utf16_lossy(&b[..got])
        }
    }

    fn selected_index(&self) -> Option<usize> {
        let i = send(self.list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        if i < 0 {
            None
        } else {
            Some(i as usize)
        }
    }

    fn selected_ids(&self) -> Vec<u32> {
        let mut out = vec![];
        let mut i = -1isize;
        loop {
            i = send(self.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            if i < 0 {
                break;
            }
            if let Some(&id) = self.rows.get(i as usize) {
                out.push(id);
            }
            if out.len() > 10000 {
                break;
            }
        }
        out
    }

    /// 검색 다시 실행. reset=false 면 선택과 스크롤을 지킴 (실시간 갱신)
    /// 검색 요청 (결과는 WM_RESULTS 로 옴)
    fn run_search(&mut self, reset: bool) {
        let text = self.query_text();
        crate::perf::op(format!("검색 요청 \"{}\"", text.chars().take(60).collect::<String>()));
        let now = unsafe { GetSystemTimeAsFileTime() };
        let now = ((now.dwHighDateTime as u64) << 32) | now.dwLowDateTime as u64;
        let mut tz = TIME_ZONE_INFORMATION::default();
        unsafe { GetTimeZoneInformation(&mut tz) };
        let mut q = parse(&text, FILTERS[self.st.filter as usize], self.options(), now, -(tz.Bias as i64));
        if !self.st.folders {
            q.files_only();
        }
        self.query_err = q.error.clone();
        let sort = [SortKey::Name, SortKey::Path, SortKey::Size, SortKey::Date][self.st.sort as usize];
        self.search_gen += 1;
        self.pending_reset |= reset;
        self.searching = true;
        if let Some(tx) = &self.search_tx {
            let _ = tx.send(SearchJob { gen: self.search_gen, q, sort, desc: self.st.desc, group: self.st.group });
        }
    }

    /// 색인이 바뀜 → 결과 다시 (검색 중이거나 방금 했으면 조금 뒤에 한 번만)
    fn index_changed(&mut self) {
        if self.searching || self.rerun_timer {
            self.rerun = true;
            return;
        }
        // 지난 검색 시간의 3배(최소 0.3초)는 쉬고 다시
        let gap = ((self.micros / 1000) as u64 * 3).max(300);
        let since = self.last_done.map(|t| t.elapsed().as_millis() as u64).unwrap_or(u64::MAX);
        if since >= gap {
            self.run_search(false);
        } else {
            self.rerun_timer = true;
            unsafe {
                let _ = SetTimer(self.hwnd, TIMER_RERUN, (gap - since) as u32, None);
            }
        }
    }

    /// 뒤에서 끝난 검색 결과를 화면에
    fn on_results(&mut self, d: Box<SearchDone>) {
        if d.gen != self.search_gen {
            return; // 그 뒤에 새 검색을 요청함
        }
        self.searching = false;
        self.last_done = Some(std::time::Instant::now());
        let reset = std::mem::take(&mut self.pending_reset);
        crate::perf::op(format!("검색 결과 표시 {}줄 (검색 {}ms)", d.r.rows.len(), d.total_ms));
        let keep_sel = if reset { None } else { self.selected_index().and_then(|i| self.rows.get(i).copied()) };
        self.rows = d.r.rows;
        self.matched = d.r.matched;
        self.micros = d.r.micros;
        send(self.list, LVM_SETITEMCOUNT, self.rows.len(), if reset { 0 } else { (LVSICF_NOINVALIDATEALL | LVSICF_NOSCROLL) as isize });
        unsafe {
            let _ = InvalidateRect(self.list, None, false);
        }
        if reset {
            // 선택 지우고 맨 위로
            let mut it = LVITEMW { stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), state: LIST_VIEW_ITEM_STATE_FLAGS(0), ..Default::default() };
            send(self.list, LVM_SETITEMSTATE, usize::MAX, &mut it as *mut _ as isize);
            if !self.rows.is_empty() {
                send(self.list, LVM_ENSUREVISIBLE, 0, 0);
            }
            self.update_preview_for_selection();
        } else if let Some(id) = keep_sel {
            // 선택했던 항목을 다시 찾기
            if let Some(pos) = self.rows.iter().position(|&x| x == id) {
                let mut it = LVITEMW { stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), ..Default::default() };
                send(self.list, LVM_SETITEMSTATE, pos, &mut it as *mut _ as isize);
            }
        }
        self.update_status();
        if std::mem::take(&mut self.rerun) {
            self.index_changed();
        }
    }

    fn update_status(&self) {
        let objs = format!("객체 {}개", fmt_num(self.rows.len() as u64));
        let info = if let Some(e) = &self.query_err {
            e.clone()
        } else if self.st.group && self.matched != self.rows.len() {
            format!("파일 {}개를 시퀀스로 묶음 · {:.1} ms", fmt_num(self.matched as u64), self.micros as f64 / 1000.0)
        } else {
            format!("{:.1} ms", self.micros as f64 / 1000.0)
        };
        let mut src = self.sh.status.lock().unwrap().clone();
        if let Some(n) = &self.update_note {
            src = format!("{n} · {src}");
        }
        let z = self.st.view.min(9);
        let objs = if z == 0 { objs } else { format!("{objs} · 섬네일 {}단계 (Ctrl+휠)", z) };
        for (i, t) in [objs, info, src].iter().enumerate() {
            let w = wide(t);
            send(self.status, SB_SETTEXTW, i, w.as_ptr() as isize);
        }
    }

    // ───────── 목록 내용 ─────────

    fn row_text(&self, id: u32, col: i32) -> String {
        let ix = self.sh.ix.read().unwrap();
        if id as usize >= ix.entries.len() {
            return String::new();
        }
        let e = ix.entries[id as usize];
        let grouped = self.st.group && e.seq != NONE && (e.seq as usize) < ix.seqs.len();
        match col {
            0 => {
                if grouped {
                    let s = &ix.seqs[e.seq as usize];
                    let mut t = seq::display_name(&ix, e.seq);
                    if self.st.view == 0 {
                        t.push_str(&format!("   ({}장{})", fmt_num(s.count as u64), if s.missing > 0 { format!(", 빠짐 {}", s.missing) } else { String::new() }));
                    }
                    t
                } else {
                    ix.name(id).to_string()
                }
            }
            1 => ix.dir_path(id),
            2 => {
                if e.is_dir() {
                    String::new()
                } else {
                    let size = if grouped { ix.seqs[e.seq as usize].total_size } else { e.size };
                    format!("{} KB", fmt_num(size.div_ceil(1024)))
                }
            }
            3 => {
                let t = if grouped { ix.seqs[e.seq as usize].max_mtime } else { e.mtime };
                fmt_time(t)
            }
            _ => String::new(),
        }
    }

    fn on_getdispinfo(&mut self, di: &mut NMLVDISPINFOW) {
        let i = di.item.iItem as usize;
        let Some(&id) = self.rows.get(i) else { return };
        if di.item.mask & LVIF_TEXT != LIST_VIEW_ITEM_FLAGS(0) && !di.item.pszText.is_null() && di.item.cchTextMax > 0 {
            let t = self.row_text(id, di.item.iSubItem);
            let w: Vec<u16> = t.encode_utf16().take(di.item.cchTextMax as usize - 1).collect();
            unsafe {
                std::ptr::copy_nonoverlapping(w.as_ptr(), di.item.pszText.0, w.len());
                *di.item.pszText.0.add(w.len()) = 0;
            }
        }
        if di.item.mask & LVIF_IMAGE != LIST_VIEW_ITEM_FLAGS(0) {
            di.item.iImage = self.thumb_slot(id);
        }
    }

    // ───────── 섬네일 ─────────

    fn apply_view(&mut self) {
        crate::perf::op(format!("보기 바꾸기 (단계 {})", self.st.view));
        unsafe {
            let z = self.st.view.min(9) as usize;
            let px = self.s(ZOOM_PX[z]);
            if px != self.thumb_px || self.himl.is_invalid() {
                if !self.himl.is_invalid() {
                    let _ = ImageList_Destroy(self.himl);
                }
                let cap = (12_000_000 / (px * px * 4)).clamp(64, 1500);
                self.himl = ImageList_Create(px, px, ILC_COLOR32, cap, 16);
                // 0번: 빈 자리 (섬네일을 받는 동안). 나머지 칸은 개수만 늘려 두고 받을 때 채움
                let b = crate::thumbs::make(&Request { gen: 0, key: 0, path: String::new(), size: px, badge: None, warn: None });
                ImageList_Add(self.himl, b, None);
                let _ = ImageList_SetImageCount(self.himl, cap as u32);
                let _ = ImageList_Replace(self.himl, 0, b, None);
                let _ = DeleteObject(b);
                self.free = (1..cap).collect();
                self.thumb_px = px;
                self.slots.clear();
                self.lru.clear();
                self.pending.clear();
            }
            if z == 0 {
                // 자세히: 줄마다 작은 섬네일 (폴더·파일 아이콘 대신)
                send(self.list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, self.himl.0 as isize);
                send(self.list, LVM_SETVIEW, LV_VIEW_DETAILS as usize, 0);
            } else {
                send(self.list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, self.himl.0 as isize);
                send(self.list, LVM_SETICONSPACING, 0, ((px + self.s(18)) as isize & 0xFFFF) | (((px + self.s(46)) as isize & 0xFFFF) << 16));
                send(self.list, LVM_SETVIEW, LV_VIEW_ICON as usize, 0);
            }
            self.gen = self.worker.bump();
            self.pending.clear();
            let _ = InvalidateRect(self.list, None, true);
        }
        for (h, _) in &self.buttons {
            unsafe {
                let _ = InvalidateRect(*h, None, true);
            }
        }
        self.update_status();
    }

    /// 검색창에 글 넣고 커서를 끝으로 (바로 이어서 칠 수 있게)
    fn set_query(&mut self, q: &str) {
        unsafe {
            let w = wide(q);
            let _ = SetWindowTextW(self.edit, PCWSTR(w.as_ptr()));
            send(self.edit, EM_SETSEL, usize::MAX, -1);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(self.edit);
        }
        self.run_search(true);
    }

    /// Ctrl+휠: 한 단계씩 확대·축소 (가장 작으면 자세히)
    fn zoom(&mut self, up: bool) {
        let z = self.st.view as i32 + if up { 1 } else { -1 };
        let z = z.clamp(0, 9) as u8;
        if z != self.st.view {
            // 휠을 빠르게 굴리면 마지막 단계만 적용 (중간 단계마다 섬네일을 새로 만들지 않음)
            self.st.view = z;
            self.refresh_buttons();
            unsafe {
                let _ = SetTimer(self.hwnd, TIMER_ZOOM, 70, None);
            }
        }
    }

    fn thumb_key(&self, id: u32) -> u64 {
        id as u64 | ((self.st.group as u64) << 40)
    }

    fn thumb_slot(&mut self, id: u32) -> i32 {
        let key = self.thumb_key(id);
        if let Some(&s) = self.slots.get(&key) {
            return s;
        }
        if !self.pending.contains(&key) {
            let (path, badge, warn) = {
                let ix = self.sh.ix.read().unwrap();
                let e = ix.entries[id as usize];
                if self.st.group && e.seq != NONE && (e.seq as usize) < ix.seqs.len() {
                    let s = &ix.seqs[e.seq as usize];
                    (ix.path(s.rep), if self.st.view >= 3 { Some(format!("{}장", fmt_num(s.count as u64))) } else { Some(String::new()) }, if s.missing > 0 && self.st.view >= 3 { Some(format!("빠짐 {}", s.missing)) } else { None })
                } else {
                    (ix.path(id), None, None)
                }
            };
            self.pending.insert(key);
            self.worker.request(Request { gen: self.gen, key, path, size: self.thumb_px, badge, warn });
        }
        0
    }

    fn on_thumb(&mut self, d: Box<Done>) {
        unsafe {
            if d.bmp.is_invalid() {
                return;
            }
            if d.key & PREVIEW_KEY != 0 {
                if !self.pv_bmp.is_invalid() {
                    let _ = DeleteObject(self.pv_bmp);
                }
                self.pv_bmp = d.bmp;
                let r = self.preview_img_rect();
                let _ = InvalidateRect(self.preview, Some(&r), false);
                return;
            }
            self.pending.remove(&d.key);
            if d.gen != self.gen {
                let _ = DeleteObject(d.bmp);
                return;
            }
            let slot = if let Some(s) = self.free.pop() {
                s
            } else if let Some(old) = self.lru.pop_front() {
                self.slots.remove(&old).unwrap_or(1)
            } else {
                1
            };
            let _ = ImageList_Replace(self.himl, slot, d.bmp, None);
            let _ = DeleteObject(d.bmp);
            self.slots.insert(d.key, slot);
            self.lru.push_back(d.key);
            // 다시 그리기 (여러 장이 와도 한 번에 그려짐; 결과 전체를 뒤지지 않음)
            let _ = InvalidateRect(self.list, None, false);
        }
    }

    // ───────── 미리보기 (시퀀스 선택 시) ─────────

    fn update_preview_for_selection(&mut self) {
        let sel = self.selected_index().and_then(|i| self.rows.get(i).copied());
        let sid = sel.and_then(|id| {
            let ix = self.sh.ix.read().unwrap();
            let e = ix.entries[id as usize];
            if self.st.group && e.seq != NONE && (e.seq as usize) < ix.seqs.len() {
                Some(e.seq)
            } else {
                None
            }
        });
        let want = self.st.preview && sid.is_some();
        let mut need_img = false;
        if let Some(s) = sid {
            if s != self.pv_sid {
                self.pv_sid = s;
                let ix = self.sh.ix.read().unwrap();
                self.pv_frames = seq::members(&ix, s);
                drop(ix);
                self.pv_pos = 0;
                self.stop_play();
                send(self.track, TBM_SETRANGEMIN, 0, 0);
                send(self.track, TBM_SETRANGEMAX, 1, (self.pv_frames.len().max(1) - 1) as isize);
                send(self.track, TBM_SETPOS, 1, 0);
                need_img = true;
            }
        } else {
            self.pv_sid = NONE;
            self.stop_play();
        }
        if want != self.pv_on {
            self.pv_on = want;
            self.layout();
        }
        // 창 크기가 정해진 뒤에 그림 요청 (작게 받지 않도록)
        if need_img && self.pv_on {
            self.request_preview();
        }
        unsafe {
            let _ = InvalidateRect(self.preview, None, true);
        }
    }

    fn request_preview(&mut self) {
        crate::perf::op("미리보기");
        let Some(&(_, id)) = self.pv_frames.get(self.pv_pos) else { return };
        let path = self.sh.ix.read().unwrap().path(id);
        let r = self.preview_img_rect();
        let size = (r.right - r.left).max(64);
        self.worker.request(Request { gen: *self.worker.gen.lock().unwrap(), key: PREVIEW_KEY | id as u64, path, size, badge: None, warn: None });
    }

    fn stop_play(&mut self) {
        if self.playing {
            self.playing = false;
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_PLAY);
            }
            let w = wide("▶");
            unsafe {
                let _ = SetWindowTextW(self.play, PCWSTR(w.as_ptr()));
            }
        }
    }

    fn toggle_play(&mut self) {
        if self.playing {
            self.stop_play();
        } else if self.pv_frames.len() > 1 {
            self.playing = true;
            unsafe {
                SetTimer(self.hwnd, TIMER_PLAY, 1000 / 24, None);
                let _ = SetWindowTextW(self.play, w!("❚❚"));
            }
        }
    }

    fn paint_preview(&self, hdc: HDC) {
        unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(self.preview, &mut rc);
            let bg = GetSysColorBrush(COLOR_WINDOW);
            FillRect(hdc, &rc, bg);
            // 왼쪽 구분선
            let line = CreateSolidBrush(COLORREF(0x00DDDDDD));
            FillRect(hdc, &RECT { left: 0, top: 0, right: 1, bottom: rc.bottom }, line);
            let _ = DeleteObject(line);
            let ir = self.preview_img_rect();
            let box_ = CreateSolidBrush(COLORREF(0x00F0F0F0));
            FillRect(hdc, &ir, box_);
            let _ = DeleteObject(box_);
            if !self.pv_bmp.is_invalid() {
                let mut bm = BITMAP::default();
                GetObjectW(self.pv_bmp, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void));
                let mdc = CreateCompatibleDC(hdc);
                let old = SelectObject(mdc, self.pv_bmp);
                let (bw, bh) = (bm.bmWidth, bm.bmHeight);
                let (aw, ah) = (ir.right - ir.left, ir.bottom - ir.top);
                let k = (aw as f32 / bw as f32).min(ah as f32 / bh as f32).min(1.0);
                let (dw, dh) = ((bw as f32 * k) as i32, (bh as f32 * k) as i32);
                SetStretchBltMode(hdc, HALFTONE);
                let _ = StretchBlt(hdc, ir.left + (aw - dw) / 2, ir.top + (ah - dh) / 2, dw, dh, mdc, 0, 0, bw, bh, SRCCOPY);
                SelectObject(mdc, old);
                let _ = DeleteDC(mdc);
            }
            if self.pv_sid == NONE {
                return;
            }
            let ix = self.sh.ix.read().unwrap();
            if self.pv_sid as usize >= ix.seqs.len() {
                return;
            }
            let s = &ix.seqs[self.pv_sid as usize];
            let cur = self.pv_frames.get(self.pv_pos).map(|x| x.0).unwrap_or(s.first);
            let mut lines = vec![];
            lines.push((true, seq::display_name(&ix, self.pv_sid)));
            let w = if s.digits == 0 { 1 } else { s.digits as usize };
            lines.push((false, format!("프레임 {:0w$}  ({} / {})", cur, self.pv_pos + 1, self.pv_frames.len())));
            lines.push((false, format!("범위 {:0w$} – {:0w$} · {}장", s.first, s.last, fmt_num(s.count as u64))));
            if s.missing > 0 {
                let miss = seq::missing_list(&ix, self.pv_sid, 12);
                let mut t: Vec<String> = miss.iter().map(|m| format!("{m:0w$}")).collect();
                if (s.missing as usize) > miss.len() {
                    t.push("…".into());
                }
                lines.push((false, format!("빠진 프레임 {}개: {}", s.missing, t.join(", "))));
            }
            lines.push((false, format!("크기 {} KB", fmt_num(s.total_size.div_ceil(1024)))));
            lines.push((false, format!("수정한 날짜 {}", fmt_time(s.max_mtime))));
            lines.push((false, ix.dir_path(s.rep)));
            drop(ix);
            SetBkMode(hdc, TRANSPARENT);
            let mut y = ir.bottom + self.s(44);
            for (bold, t) in lines {
                let f = SelectObject(hdc, if bold { self.font_bold } else { self.font });
                SetTextColor(hdc, if t.starts_with("빠진") { COLORREF(0x0000538A) } else { COLORREF(0x001E1E1E) });
                let mut tw: Vec<u16> = t.encode_utf16().collect();
                let mut r = RECT { left: ir.left, top: y, right: ir.right, bottom: y + self.s(200) };
                let h = DrawTextW(hdc, &mut tw, &mut r, DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL);
                y += h + self.s(4);
                SelectObject(hdc, f);
            }
        }
    }

    // ───────── 동작 ─────────

    fn open_target(&self, id: u32) -> (String, bool) {
        let ix = self.sh.ix.read().unwrap();
        let e = ix.entries[id as usize];
        if self.st.group && e.seq != NONE && (e.seq as usize) < ix.seqs.len() {
            (ix.path(ix.seqs[e.seq as usize].rep), true)
        } else {
            (ix.path(id), false)
        }
    }

    fn open_selected(&self) {
        for id in self.selected_ids().into_iter().take(10) {
            let (p, is_seq) = self.open_target(id);
            if is_seq {
                reveal(&p);
            } else {
                shell_open(&p);
            }
        }
    }

    fn reveal_selected(&self) {
        for id in self.selected_ids().into_iter().take(10) {
            let (p, _) = self.open_target(id);
            reveal(&p);
        }
    }

    fn copy_selected(&self, name_only: bool) {
        let ix = self.sh.ix.read().unwrap();
        let mut out = vec![];
        for id in self.selected_ids() {
            let e = ix.entries[id as usize];
            let grouped = self.st.group && e.seq != NONE && (e.seq as usize) < ix.seqs.len();
            if name_only {
                out.push(if grouped { seq::display_name(&ix, e.seq) } else { ix.name(id).to_string() });
            } else if grouped {
                out.push(format!("{}\\{}", ix.dir_path(id), seq::display_name(&ix, e.seq)));
            } else {
                out.push(ix.path(id));
            }
        }
        drop(ix);
        set_clipboard(self.hwnd, &out.join("\r\n"));
    }

    fn export(&self) {
        let mut buf = vec![0u16; 1024];
        let init = wide("SID Finder 결과.csv");
        buf[..init.len()].copy_from_slice(&init);
        let filter = wide("CSV (*.csv)\0*.csv\0");
        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: self.hwnd,
            lpstrFilter: PCWSTR(filter.as_ptr()),
            lpstrFile: PWSTR(buf.as_mut_ptr()),
            nMaxFile: buf.len() as u32,
            lpstrDefExt: w!("csv"),
            Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST,
            ..Default::default()
        };
        crate::perf::modal_enter();
        let picked = unsafe { GetSaveFileNameW(&mut ofn) }.as_bool();
        crate::perf::modal_exit();
        if !picked {
            return;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        let path = String::from_utf16_lossy(&buf[..n]);
        let mut csv = String::from("\u{feff}이름,경로,크기,수정한 날짜\r\n");
        let q = |s: String| format!("\"{}\"", s.replace('"', "\"\""));
        for &id in &self.rows {
            csv.push_str(&format!("{},{},{},{}\r\n", q(self.row_text(id, 0)), q(self.row_text(id, 1)), q(self.row_text(id, 2)), q(self.row_text(id, 3))));
        }
        info!("결과 내보내기: {}개 → {path}", self.rows.len());
        if std::fs::write(&path, csv).is_err() {
            msg(self.hwnd, "저장하지 못했습니다.");
        }
    }

    fn show_info(&self) {
        let ix = self.sh.ix.read().unwrap();
        let mode = match self.sh.mode.load(Ordering::SeqCst) {
            0 => "SID Finder 서비스 (NTFS 직접 읽기 · 실시간)",
            1 => "관리자 권한으로 직접 읽기 (실시간)",
            _ => "사용자 폴더 훑기 (서비스가 꺼져 있음)",
        };
        let vols: Vec<String> = ix.vols.iter().map(|v| v.label.clone()).collect();
        let t = format!(
            "SID Finder {}\n\n색인 방식: {mode}\n색인한 곳: {}\n항목: {}개 · 시퀀스 묶음: {}개\n메모리: {} MB\n\n색인 파일: {}\n로그: 파일 › 로그 폴더 열기\n\n모든 NTFS 고정 드라이브를 자동으로 색인합니다.",
            update::CURRENT,
            vols.join(", "),
            fmt_num(ix.alive_count as u64),
            fmt_num(ix.seqs.len() as u64),
            ix.memory_bytes() >> 20,
            crate::source::data_dir().display()
        );
        drop(ix);
        msg(self.hwnd, &t);
    }

    // ───────── 업데이트 (알려주고 고르게) ─────────

    fn check_update(&mut self, manual: bool) {
        if self.updating {
            return;
        }
        if manual {
            self.set_temp_status("업데이트 확인 중…");
        }
        let h = self.hwnd.0 as isize;
        std::thread::spawn(move || {
            let r = update::check();
            post_update(h, UpdMsg::Checked { manual, result: r });
        });
    }

    fn set_temp_status(&self, t: &str) {
        let w = wide(t);
        send(self.status, SB_SETTEXTW, 2, w.as_ptr() as isize);
    }

    fn on_update(&mut self, m: UpdMsg) {
        match m {
            UpdMsg::Checked { manual, result } => {
                match &result {
                    Ok(l) => info!("업데이트 확인({}): 최신 {} / 지금 {}", if manual { "직접" } else { "자동" }, l.version, update::CURRENT),
                    Err(e) => error!("업데이트 확인 실패: {e}"),
                }
                self.st.update_checked = now_secs();
                self.st.save();
                match result {
                    Ok(l) if update::newer(&l.version, update::CURRENT) => {
                        self.update_note = Some(format!("새 버전 {} — 파일 › 업데이트 확인", l.version));
                        self.update_status();
                        if manual {
                            let notes: String = l.notes.lines().filter(|x| !x.trim().is_empty()).take(8).collect::<Vec<_>>().join("\n");
                            let t = format!("새 버전 {}이(가) 있습니다. (지금 {})\n\n{}\n\n지금 받아서 설치할까요?\n설치하는 동안 SID Finder 가 잠시 꺼집니다.", l.version, update::CURRENT, notes);
                            if ask(self.hwnd, &t) {
                                self.updating = true;
                                self.set_temp_status("업데이트 받는 중…");
                                let h = self.hwnd.0 as isize;
                                std::thread::spawn(move || {
                                    let mut last = 0u64;
                                    let r = update::download(&l, |got, total| {
                                        if total > 0 && got * 20 / total != last {
                                            last = got * 20 / total;
                                            post_update(h, UpdMsg::Progress(got, total));
                                        }
                                    });
                                    post_update(h, UpdMsg::Downloaded(r));
                                });
                            }
                        }
                    }
                    Ok(_) => {
                        self.update_note = None;
                        self.update_status();
                        if manual {
                            msg(self.hwnd, &format!("최신 버전입니다. ({})", update::CURRENT));
                        }
                    }
                    Err(e) => {
                        self.update_status();
                        if manual && ask(self.hwnd, &format!("업데이트를 확인할 수 없습니다: {e}\n\n다운로드 페이지를 열까요?")) {
                            update::open_releases_page();
                        }
                    }
                }
            }
            UpdMsg::Progress(got, total) => {
                self.set_temp_status(&format!("업데이트 받는 중… {}%", got * 100 / total.max(1)));
            }
            UpdMsg::Downloaded(r) => {
                self.updating = false;
                match r {
                    Ok(path) => {
                        info!("업데이트 설치 파일 받음: {}", path.display());
                        self.save_window();
                        crate::source::save(&self.sh);
                        let p = wide(&path.to_string_lossy());
                        let ok = unsafe { ShellExecuteW(self.hwnd, w!("open"), PCWSTR(p.as_ptr()), None, None, SW_SHOWNORMAL) }.0 as isize > 32;
                        if ok {
                            self.quit();
                        } else {
                            self.update_status();
                            msg(self.hwnd, "설치를 시작하지 못했습니다. (관리자 권한 확인 창에서 취소했을 수 있어요)");
                        }
                    }
                    Err(e) => {
                        error!("업데이트 받기 실패: {e}");
                        self.update_status();
                        if ask(self.hwnd, &format!("업데이트를 받지 못했습니다: {e}\n\n다운로드 페이지를 열까요?")) {
                            update::open_releases_page();
                        }
                    }
                }
            }
        }
    }

    fn set_filter(&mut self, i: usize) {
        self.st.filter = i as u8;
        self.refresh_buttons();
        self.run_search(true);
    }
    fn set_view(&mut self, v: u8) {
        self.st.view = v;
        self.apply_view();
    }
    fn toggle_group(&mut self) {
        self.st.group = !self.st.group;
        self.refresh_buttons();
        self.gen = self.worker.bump();
        self.pending.clear();
        self.run_search(true);
    }
    fn refresh_buttons(&self) {
        for (h, _) in &self.buttons {
            unsafe {
                let _ = InvalidateRect(*h, None, true);
            }
        }
    }

    fn set_sort(&mut self, col: u8) {
        if self.st.sort == col {
            self.st.desc = !self.st.desc;
        } else {
            self.st.sort = col;
            self.st.desc = col >= 2; // 크기·날짜는 큰 것부터
        }
        self.update_sort_arrow();
        self.run_search(false);
    }

    fn update_sort_arrow(&self) {
        let hdr = HWND(send(self.list, LVM_GETHEADER, 0, 0) as *mut c_void);
        for i in 0..4 {
            let mut it = HDITEMW { mask: HDI_FORMAT, ..Default::default() };
            send(hdr, HDM_GETITEMW, i, &mut it as *mut _ as isize);
            it.fmt = HEADER_CONTROL_FORMAT_FLAGS(it.fmt.0 & !(HDF_SORTUP.0 | HDF_SORTDOWN.0));
            if i == self.st.sort as usize {
                it.fmt = HEADER_CONTROL_FORMAT_FLAGS(it.fmt.0 | if self.st.desc { HDF_SORTDOWN.0 } else { HDF_SORTUP.0 });
            }
            send(hdr, HDM_SETITEMW, i, &it as *const _ as isize);
        }
    }

    fn popup_menu(&mut self, which: usize) {
        // 메뉴가 펼쳐진 채 옆 메뉴로 마우스를 옮기거나 ←/→ 를 누르면 그 메뉴로 바꿔 펼침 (윈도우 메뉴 막대처럼)
        let mut cur = which;
        loop {
            unsafe {
                MENU_CUR = cur;
                MENU_SWITCH = 0;
                MENU_HOOK = SetWindowsHookExW(WH_MSGFILTER, Some(menu_hook), None, windows::Win32::System::Threading::GetCurrentThreadId()).unwrap_or_default();
            }
            self.popup_menu_once(cur);
            let next = unsafe {
                let _ = UnhookWindowsHookEx(MENU_HOOK);
                MENU_SWITCH
            };
            if next == 0 {
                break;
            }
            cur = next;
        }
    }

    fn popup_menu_once(&mut self, which: usize) {
        unsafe {
            let m = CreatePopupMenu().unwrap();
            let add = |id: usize, text: &str, checked: bool, radio: bool| {
                let t = wide(text);
                let _ = AppendMenuW(m, MF_STRING, id, PCWSTR(t.as_ptr()));
                if checked {
                    if radio {
                        let _ = CheckMenuRadioItem(m, id as u32, id as u32, id as u32, MF_BYCOMMAND.0);
                    } else {
                        CheckMenuItem(m, id as u32, (MF_BYCOMMAND | MF_CHECKED).0);
                    }
                }
            };
            let sep = || {
                let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            };
            match which {
                ID_MENU_FILE => {
                    add(C_NEW, "새 창(&N)\tCtrl+N", false, false);
                    sep();
                    add(C_OPEN, "열기(&O)\tEnter", false, false);
                    add(C_OPEN_FOLDER, "포함 폴더 열기(&F)\tCtrl+Enter", false, false);
                    add(C_COPY_PATH, "전체 경로 복사(&C)\tCtrl+Shift+C", false, false);
                    sep();
                    add(C_EXPORT, "결과 내보내기(&E)...\tCtrl+S", false, false);
                    sep();
                    add(C_DRIVES, "색인할 드라이브·폴더(&I)...", false, false);
                    let up = match &self.update_note {
                        Some(_) => "업데이트 확인(&U)... — 새 버전 있음".to_string(),
                        None => format!("업데이트 확인(&U)...  (지금 {})", update::CURRENT),
                    };
                    add(C_UPDATE, &up, false, false);
                    add(C_LOGS, "로그 폴더 열기(&L)", false, false);
                    add(C_SETTINGS, "설정(&P)...\tCtrl+P", false, false);
                    sep();
                    add(C_HIDE, "창 닫기(트레이로)(&W)\tCtrl+W", false, false);
                    add(C_QUIT, "끝내기(&X)\tCtrl+Q", false, false);
                }
                ID_MENU_VIEW => {
                    add(C_PREVIEW, "미리보기(&P) — 시퀀스 선택 시\tAlt+P", self.st.preview, false);
                    add(C_GROUP, "시퀀스 묶기(&Q)\tCtrl+G", self.st.group, false);
                    add(C_FOLDERS, "폴더도 표시(&R)", self.st.folders, false);
                    sep();
                    for (i, n) in ["매우 큰 섬네일(&X)\tCtrl+Shift+1", "큰 섬네일(&L)\tCtrl+Shift+2", "중간 섬네일(&M)\tCtrl+Shift+3", "자세히(&D)\tCtrl+Shift+6"].iter().enumerate() {
                        add(C_VIEW0 + i, n, self.st.view == VIEW_ZOOM[i], true);
                    }
                    sep();
                    for (i, n) in ["이름순(&N)", "경로순(&A)", "크기순(&S)", "수정한 날짜순(&M)"].iter().enumerate() {
                        add(C_SORT0 + i, n, self.st.sort as usize == i, true);
                    }
                    sep();
                    add(C_REFRESH, "새로 고침(&R)\tF5", false, false);
                    add(C_TOPMOST, "항상 위에(&T)", self.topmost, false);
                }
                _ => {
                    add(C_CASE, "대소문자 구분(&C)\tCtrl+I", self.st.case, false);
                    add(C_WORD, "전체 단어 일치(&W)\tCtrl+B", self.st.whole_word, false);
                    add(C_PATH, "전체 경로 검색(&P)\tCtrl+U", self.st.match_path, false);
                    add(C_DIA, "발음 구별 기호 구분(&D)\tCtrl+M", self.st.diacritics, false);
                    sep();
                    add(C_REGEX, "정규식으로 검색(&R)\tCtrl+R", self.st.regex, false);
                    sep();
                    for (i, f) in FILTERS.iter().enumerate() {
                        if i == 8 {
                            sep();
                        }
                        add(C_FILTER0 + i, f.label(), self.st.filter as usize == i, true);
                    }
                }
            }
            let btn = self.buttons.iter().find(|(_, b)| *b == Btn::Menu(which)).map(|x| x.0).unwrap_or_default();
            let mut r = RECT::default();
            let _ = GetWindowRect(btn, &mut r);
            self.hot = btn;
            let _ = InvalidateRect(btn, None, true);
            let cmd = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_LEFTALIGN | TPM_TOPALIGN).0, r.left, r.bottom, self.hwnd, None);
            self.hot = HWND::default();
            let _ = InvalidateRect(btn, None, true);
            let _ = DestroyMenu(m);
            if cmd.0 != 0 {
                self.command(cmd.0 as usize);
            }
        }
    }

    fn context_menu(&mut self, x: i32, y: i32) {
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        let is_seq = {
            let ix = self.sh.ix.read().unwrap();
            let e = ix.entries[ids[0] as usize];
            self.st.group && e.seq != NONE
        };
        unsafe {
            let m = CreatePopupMenu().unwrap();
            let add = |id: usize, t: &str| {
                let t = wide(t);
                let _ = AppendMenuW(m, MF_STRING, id, PCWSTR(t.as_ptr()));
            };
            if is_seq {
                add(C_OPEN_FOLDER, "시퀀스 폴더 열기\tEnter");
                add(C_OPEN, "첫 프레임 열기");
            } else {
                add(C_OPEN, "열기\tEnter");
                add(C_OPEN_FOLDER, "포함 폴더 열기\tCtrl+Enter");
            }
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            add(C_COPY_PATH, "전체 경로 복사\tCtrl+Shift+C");
            add(C_COPY_NAME, "이름 복사");
            let _ = SetMenuDefaultItem(m, if is_seq { C_OPEN_FOLDER as u32 } else { C_OPEN as u32 }, 0);
            let cmd = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, self.hwnd, None);
            let _ = DestroyMenu(m);
            match cmd.0 as usize {
                0 => {}
                C_OPEN if is_seq => {
                    if let Some(&id) = ids.first() {
                        shell_open(&self.open_target(id).0);
                    }
                }
                c => self.command(c),
            }
        }
    }

    fn command(&mut self, id: usize) {
        match id {
            C_NEW => {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg("--new").spawn();
                }
            }
            C_OPEN => self.open_selected(),
            C_OPEN_FOLDER => self.reveal_selected(),
            C_COPY_PATH => self.copy_selected(false),
            C_COPY_NAME => self.copy_selected(true),
            C_EXPORT => self.export(),
            C_DRIVES | C_SETTINGS => self.show_info(),
            C_UPDATE => self.check_update(true),
            C_LOGS => {
                if let Some(d) = sidfinder_ntfs::log::dir() {
                    let p = wide(&d.to_string_lossy());
                    unsafe {
                        ShellExecuteW(None, w!("open"), PCWSTR(p.as_ptr()), None, None, SW_SHOWNORMAL);
                    }
                }
            }
            C_HIDE => self.hide(),
            C_QUIT => self.quit(),
            C_PREVIEW => {
                self.st.preview = !self.st.preview;
                self.update_preview_for_selection();
            }
            C_GROUP | ID_GROUP => self.toggle_group(),
            C_FOLDERS => {
                self.st.folders = !self.st.folders;
                self.st.save();
                self.run_search(false);
            }
            x if (C_VIEW0..C_VIEW0 + 4).contains(&x) => self.set_view(VIEW_ZOOM[x - C_VIEW0]),
            x if (ID_VIEW0..ID_VIEW0 + 4).contains(&x) => self.set_view(VIEW_ZOOM[x - ID_VIEW0]),
            x if (C_SORT0..C_SORT0 + 4).contains(&x) => {
                self.st.sort = (x - C_SORT0) as u8;
                self.st.desc = self.st.sort >= 2;
                self.update_sort_arrow();
                self.run_search(false);
            }
            C_REFRESH => self.run_search(false),
            C_TOPMOST => {
                self.topmost = !self.topmost;
                unsafe {
                    let _ = SetWindowPos(self.hwnd, if self.topmost { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                }
            }
            C_CASE => {
                self.st.case = !self.st.case;
                self.run_search(true)
            }
            C_WORD => {
                self.st.whole_word = !self.st.whole_word;
                self.run_search(true)
            }
            C_PATH => {
                self.st.match_path = !self.st.match_path;
                self.run_search(true)
            }
            C_DIA => {
                self.st.diacritics = !self.st.diacritics;
                self.run_search(true)
            }
            C_REGEX => {
                self.st.regex = !self.st.regex;
                self.run_search(true)
            }
            x if (C_FILTER0..C_FILTER0 + FILTERS.len()).contains(&x) => self.set_filter(x - C_FILTER0),
            x if (ID_FILTER0..ID_FILTER0 + FILTERS.len()).contains(&x) => self.set_filter(x - ID_FILTER0),
            C_FOCUS | C_ESC => unsafe {
                let _ = SetFocus(self.edit);
                send(self.edit, EM_SETSEL, 0, -1);
            },
            C_MENU_F | ID_MENU_FILE => self.popup_menu(ID_MENU_FILE),
            C_MENU_V | ID_MENU_VIEW => self.popup_menu(ID_MENU_VIEW),
            C_MENU_S | ID_MENU_SEARCH => self.popup_menu(ID_MENU_SEARCH),
            C_TRAY_SHOW => self.show(),
            _ => {}
        }
    }

    fn draw_button(&self, dis: &DRAWITEMSTRUCT) {
        let Some(&(_, kind)) = self.buttons.iter().find(|(h, _)| *h == dis.hwndItem) else { return };
        let on = match kind {
            Btn::Filter(i) => self.st.filter as usize == i,
            Btn::View(v) => self.st.view == VIEW_ZOOM[v as usize],
            Btn::Group => self.st.group,
            Btn::Menu(_) => self.hot == dis.hwndItem && self.hot != HWND::default() && false,
        };
        let pressed = dis.itemState.0 & ODS_SELECTED.0 != 0;
        let hot = self.hot == dis.hwndItem;
        unsafe {
            let dc = dis.hDC;
            let rc = dis.rcItem;
            let (fill, border) = if on {
                (0x00D8ECE6u32, Some(0x00A3CFC3u32)) // 세이지 (BGR)
            } else if pressed || hot {
                (0x00ECF3F1u32, Some(0x00D8ECE6u32))
            } else {
                (GetSysColor(COLOR_WINDOW), None)
            };
            let b = CreateSolidBrush(COLORREF(fill));
            FillRect(dc, &rc, b);
            let _ = DeleteObject(b);
            if let Some(bc) = border {
                let fb = CreateSolidBrush(COLORREF(bc));
                FrameRect(dc, &rc, fb);
                let _ = DeleteObject(fb);
            }
            let color = COLORREF(0x00000000);
            let icon_px = self.s(18);
            match kind {
                Btn::Filter(i) => icons::draw_glyph(dc, &rc, FILTER_ICONS[i], color, self.icon_font, self.fluent, icon_px),
                Btn::View(v) => icons::draw_glyph(dc, &rc, VIEW_ICONS[v as usize], color, self.icon_font, self.fluent, icon_px),
                Btn::Group | Btn::Menu(_) => {
                    let mut t = [0u16; 64];
                    let n = GetWindowTextW(dis.hwndItem, &mut t) as usize;
                    let of = SelectObject(dc, self.font);
                    SetBkMode(dc, TRANSPARENT);
                    SetTextColor(dc, color);
                    let mut r = rc;
                    if kind == Btn::Group {
                        let ir = RECT { left: rc.left + self.s(4), top: rc.top, right: rc.left + self.s(26), bottom: rc.bottom };
                        icons::draw_glyph(dc, &ir, Icon::Group, color, self.icon_font, self.fluent, self.s(16));
                        r.left += self.s(26);
                        DrawTextW(dc, &mut t[..n], &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                    } else {
                        DrawTextW(dc, &mut t[..n], &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                    }
                    SelectObject(dc, of);
                }
            }
        }
    }

    fn paint_separators(&self, hdc: HDC) {
        // 버튼 묶음 사이 세로 구분선
        unsafe {
            let pen = CreateSolidBrush(COLORREF(0x00CCCCCC));
            let idx = |b: Btn| self.buttons.iter().find(|(_, k)| *k == b).map(|x| x.0);
            for b in [Btn::View(0), Btn::Group] {
                if let Some(h) = idx(b) {
                    let mut r = RECT::default();
                    let _ = GetWindowRect(h, &mut r);
                    let mut p = POINT { x: r.left, y: r.top };
                    let _ = ScreenToClient(self.hwnd, &mut p);
                    let gap = self.s(7);
                    let x = p.x - gap;
                    let lr = RECT { left: x, top: p.y + self.s(3), right: x + 1, bottom: p.y + (r.bottom - r.top) - self.s(3) };
                    FillRect(hdc, &lr, pen);
                }
            }
            let _ = DeleteObject(pen);
            // 검색창 테두리: 회색 1px (윈도우 11 기본 입력칸의 파란 밑줄 대신, Everything 처럼)
            let f = self.edit_frame;
            if f.right > f.left {
                let white = CreateSolidBrush(COLORREF(0x00FFFFFF));
                FillRect(hdc, &f, white);
                let _ = DeleteObject(white);
                let line = CreateSolidBrush(COLORREF(if GetFocus() == self.edit { 0x00808080 } else { 0x00ABABAB }));
                FrameRect(hdc, &f, line);
                let _ = DeleteObject(line);
            }
        }
    }

    // ───────── 창·트레이 ─────────

    fn add_tray(&mut self, icon: HICON) {
        let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: WM_TRAY, hIcon: icon, ..Default::default() };
        let tip = wide("SID Finder (Ctrl+Alt+F)");
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        self.tray = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
    }

    fn show(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, if IsIconic(self.hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(self.edit);
            send(self.edit, EM_SETSEL, 0, -1);
        }
    }

    fn save_window(&mut self) {
        unsafe {
            let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(self.hwnd, &mut wp).is_ok() {
                let r = wp.rcNormalPosition;
                self.st.x = r.left;
                self.st.y = r.top;
                self.st.w = r.right - r.left;
                self.st.h = r.bottom - r.top;
                self.st.maximized = wp.showCmd == SW_SHOWMAXIMIZED.0 as u32;
            }
            for i in 0..4 {
                let w = send(self.list, LVM_GETCOLUMNWIDTH, i, 0) as i32;
                if w > 0 && self.st.view == 0 {
                    self.st.cols[i] = (w as i64 * 96 / self.dpi as i64) as i32;
                }
            }
        }
        self.st.save();
    }

    fn hide(&mut self) {
        self.save_window();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn quit(&mut self) {
        info!("SID Finder 끝냄");
        self.save_window();
        // 끝낼 때 저장: 창을 먼저 숨기고 저장 (사용 중 멈춤이 아니므로 재지 않음)
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        crate::perf::modal_enter();
        crate::source::save(&self.sh);
        unsafe {
            if self.tray {
                let nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() };
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            let _ = UnregisterHotKey(self.hwnd, HOTKEY_ID);
            let _ = DestroyWindow(self.hwnd);
            PostQuitMessage(0);
        }
    }
}

// ───────── 창 프로시저 ─────────

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let r = wndproc_inner(hwnd, msg, wp, lp);
    crate::perf::leave();
    r
}

fn wndproc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    crate::perf::beat(msg);
    match msg {
        // 메뉴·대화상자가 열려 기다리는 중 / 창 크기 조절 중에는 재지 않음
        WM_ENTERIDLE => crate::perf::idle(),
        WM_ENTERSIZEMOVE | WM_ENTERMENULOOP => crate::perf::modal_enter(),
        WM_EXITSIZEMOVE | WM_EXITMENULOOP => crate::perf::modal_exit(),
        _ => {}
    }
    unsafe {
        if !has_app() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let a = app();
        match msg {
            WM_SIZE => {
                a.layout();
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                a.paint_separators(dc);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                a.dpi = hi(wp.0) as u32;
                a.make_fonts();
                for (h, _) in &a.buttons {
                    send(*h, WM_SETFONT, a.font.0 as usize, 1);
                }
                send(a.edit, WM_SETFONT, a.font.0 as usize, 1);
                send(a.list, WM_SETFONT, a.font.0 as usize, 1);
                send(a.status, WM_SETFONT, a.font.0 as usize, 1);
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                a.thumb_px = 0;
                a.apply_view();
                a.layout();
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = lo(wp.0) as usize;
                let code = hi(wp.0) as u32;
                if id == ID_EDIT && code == EN_CHANGE {
                    SetTimer(hwnd, TIMER_SEARCH, 40, None);
                } else if id == ID_EDIT {
                    if code == EN_SETFOCUS || code == EN_KILLFOCUS {
                        let f = a.edit_frame;
                        let _ = InvalidateRect(hwnd, Some(&f), true);
                    }
                } else {
                    a.command(id);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                match wp.0 {
                    TIMER_SEARCH => {
                        let _ = KillTimer(hwnd, TIMER_SEARCH);
                        a.run_search(true);
                    }
                    TIMER_PERFTEST => {
                        let _ = KillTimer(hwnd, TIMER_PERFTEST);
                        crate::perf::op("시험용 멈춤");
                        perf_test_spin(400);
                    }
                    TIMER_ZOOM => {
                        let _ = KillTimer(hwnd, TIMER_ZOOM);
                        a.apply_view();
                        if let Some(i) = a.selected_index() {
                            send(a.list, LVM_ENSUREVISIBLE, i, 0);
                        }
                    }
                    TIMER_PLAY => {
                        if a.pv_frames.len() > 1 {
                            a.pv_pos = (a.pv_pos + 1) % a.pv_frames.len();
                            send(a.track, TBM_SETPOS, 1, a.pv_pos as isize);
                            a.request_preview();
                            let _ = InvalidateRect(a.preview, None, false);
                        }
                    }
                    TIMER_REFRESH => {
                        let _ = KillTimer(hwnd, TIMER_REFRESH);
                        a.index_changed();
                    }
                    TIMER_RERUN => {
                        let _ = KillTimer(hwnd, TIMER_RERUN);
                        a.rerun_timer = false;
                        a.rerun = false;
                        a.run_search(false);
                    }
                    TIMER_UPDATE => {
                        // 하루 한 번만, 알리기만 함 (설치는 직접 고름)
                        let _ = KillTimer(hwnd, TIMER_UPDATE);
                        SetTimer(hwnd, TIMER_UPDATE, 6 * 3600 * 1000, None);
                        if now_secs() - a.st.update_checked > 86_400 {
                            a.check_update(false);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DRAWITEM => {
                let dis = &*(lp.0 as *const DRAWITEMSTRUCT);
                a.draw_button(dis);
                LRESULT(1)
            }
            WM_NOTIFY => {
                let nm = &*(lp.0 as *const NMHDR);
                if nm.hwndFrom == a.list {
                    match nm.code {
                        LVN_GETDISPINFOW => {
                            let di = &mut *(lp.0 as *mut NMLVDISPINFOW);
                            a.on_getdispinfo(di);
                        }
                        LVN_ITEMCHANGED => {
                            let lv = &*(lp.0 as *const NMLISTVIEW);
                            if lv.uChanged.0 & LVIF_STATE.0 != 0 {
                                a.update_preview_for_selection();
                            }
                        }
                        LVN_ODSTATECHANGED => a.update_preview_for_selection(),
                        LVN_COLUMNCLICK => {
                            let lv = &*(lp.0 as *const NMLISTVIEW);
                            a.set_sort(lv.iSubItem as u8);
                        }
                        NM_DBLCLK => {
                            let ia = &*(lp.0 as *const NMITEMACTIVATE);
                            if ia.iItem >= 0 {
                                // 자세히 보기에서 경로 열을 더블클릭 → 그 파일이 있는 폴더 열기
                                if a.st.view == 3 && ia.iSubItem == 1 {
                                    a.reveal_selected();
                                } else {
                                    a.open_selected();
                                }
                            }
                        }
                        NM_RETURN => a.open_selected(),
                        NM_RCLICK => {
                            let mut p = POINT::default();
                            let _ = GetCursorPos(&mut p);
                            a.context_menu(p.x, p.y);
                        }
                        _ => {}
                    }
                }
                LRESULT(0)
            }
            WM_HSCROLL => {
                if HWND(lp.0 as *mut c_void) == a.track {
                    let pos = send(a.track, TBM_GETPOS, 0, 0).max(0) as usize;
                    if pos != a.pv_pos {
                        a.pv_pos = pos.min(a.pv_frames.len().saturating_sub(1));
                        a.request_preview();
                        let _ = InvalidateRect(a.preview, None, false);
                    }
                }
                LRESULT(0)
            }
            WM_INDEX => {
                a.sh.pending_refresh.store(false, Ordering::SeqCst);
                a.index_changed();
                LRESULT(0)
            }
            WM_RESULTS => {
                let d = Box::from_raw(lp.0 as *mut SearchDone);
                a.on_results(d);
                LRESULT(0)
            }
            WM_STATUS => {
                a.update_status();
                // 실시간 갱신이 밀려 있으면 잠시 뒤에
                if a.sh.pending_refresh.swap(false, Ordering::SeqCst) {
                    SetTimer(hwnd, TIMER_REFRESH, 300, None);
                }
                LRESULT(0)
            }
            WM_UPDATE => {
                let m = Box::from_raw(lp.0 as *mut UpdMsg);
                a.on_update(*m);
                LRESULT(0)
            }
            WM_THUMB => {
                let d = Box::from_raw(lp.0 as *mut Done);
                a.on_thumb(d);
                LRESULT(0)
            }
            WM_COPYDATA => {
                let cds = &*(lp.0 as *const COPYDATASTRUCT);
                if cds.dwData == COPY_QUERY && !cds.lpData.is_null() {
                    let w = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                    let q = String::from_utf16_lossy(w);
                    info!("탐색기에서 검색: {}", q.trim());
                    a.show();
                    a.set_query(&q);
                    return LRESULT(1);
                }
                LRESULT(0)
            }
            WM_TRAY => {
                match lp.0 as u32 {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => a.show(),
                    WM_RBUTTONUP => {
                        let m = CreatePopupMenu().unwrap();
                        let _ = AppendMenuW(m, MF_STRING, C_TRAY_SHOW, w!("열기 (Ctrl+Alt+F)"));
                        let _ = AppendMenuW(m, MF_STRING, C_QUIT, w!("끝내기"));
                        let mut p = POINT::default();
                        let _ = GetCursorPos(&mut p);
                        let _ = SetForegroundWindow(hwnd);
                        let cmd = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, p.x, p.y, hwnd, None);
                        let _ = DestroyMenu(m);
                        if cmd.0 != 0 {
                            a.command(cmd.0 as usize);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_HOTKEY => {
                if IsWindowVisible(hwnd).as_bool() && GetForegroundWindow() == hwnd {
                    a.hide();
                } else {
                    a.show();
                }
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if lo(wp.0) != 0 {
                    let _ = SetFocus(a.edit);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                // 닫기 = 트레이로
                a.hide();
                LRESULT(0)
            }
            WM_ENDSESSION => {
                a.save_window();
                crate::source::save(&a.sh);
                LRESULT(0)
            }
            WM_DESTROY => LRESULT(0),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

extern "system" fn preview_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if !has_app() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let a = app();
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                // 깜빡임 없이: 메모리에 그린 뒤 한 번에
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let mdc = CreateCompatibleDC(dc);
                let bmp = CreateCompatibleBitmap(dc, rc.right.max(1), rc.bottom.max(1));
                let old = SelectObject(mdc, bmp);
                a.paint_preview(mdc);
                let _ = BitBlt(dc, 0, 0, rc.right, rc.bottom, mdc, 0, 0, SRCCOPY);
                SelectObject(mdc, old);
                let _ = DeleteObject(bmp);
                let _ = DeleteDC(mdc);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SIZE => {
                a.layout_preview();
                if a.pv_on && a.pv_sid != NONE {
                    a.request_preview();
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                if lo(wp.0) as usize == ID_PLAY {
                    a.toggle_play();
                }
                LRESULT(0)
            }
            WM_HSCROLL => SendMessageW(a.hwnd, WM_HSCROLL, wp, lp),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

static mut MENU_CUR: usize = 0;
static mut MENU_SWITCH: usize = 0;
static mut MENU_HOOK: HHOOK = HHOOK(std::ptr::null_mut());
const MENU_IDS: [usize; 3] = [ID_MENU_FILE, ID_MENU_VIEW, ID_MENU_SEARCH];

/// 메뉴가 펼쳐져 있는 동안: 옆 메뉴 버튼 위로 가면 / ←→ 키면 그 메뉴로 바꿈
extern "system" fn menu_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code == MSGF_MENU as i32 && has_app() {
            let m = &*(lp.0 as *const MSG);
            let cur = MENU_CUR;
            let pos = MENU_IDS.iter().position(|&x| x == cur).unwrap_or(0);
            let mut target = 0usize;
            if m.message == WM_MOUSEMOVE {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let h = WindowFromPoint(p);
                if let Some(&(_, Btn::Menu(id))) = app().buttons.iter().find(|(b, _)| *b == h) {
                    if id != cur {
                        target = id;
                    }
                }
            } else if m.message == WM_KEYDOWN {
                if m.wParam.0 as u16 == VK_RIGHT.0 {
                    target = MENU_IDS[(pos + 1) % 3];
                } else if m.wParam.0 as u16 == VK_LEFT.0 {
                    target = MENU_IDS[(pos + 2) % 3];
                }
            }
            if target != 0 {
                MENU_SWITCH = target;
                let _ = EndMenu();
                return LRESULT(1);
            }
        }
        CallNextHookEx(MENU_HOOK, code, wp, lp)
    }
}

/// 도구 모음 버튼 마우스 올림 표시
extern "system" fn hover_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEMOVE => {
                if has_app() && app().hot != hwnd {
                    let old = app().hot;
                    app().hot = hwnd;
                    let _ = InvalidateRect(old, None, true);
                    let _ = InvalidateRect(hwnd, None, true);
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
            }
            WM_MOUSELEAVE => {
                if has_app() && app().hot == hwnd {
                    app().hot = HWND::default();
                    let _ = InvalidateRect(hwnd, None, true);
                }
            }
            WM_LBUTTONDOWN => {
                // 메뉴 버튼은 누르는 순간 펼침
                if has_app() {
                    if let Some(&(_, Btn::Menu(id))) = app().buttons.iter().find(|(h, _)| *h == hwnd) {
                        app().popup_menu(id);
                        return LRESULT(0);
                    }
                }
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// 목록: Ctrl+휠로 섬네일 크기 10단계
extern "system" fn list_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    // 마우스를 누르면 목록 컨트롤이 "끌기인지" 보려고 자체 대기 루프를 돎 → 사용자를 기다리는 시간이라 재지 않음
    let waits = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN);
    if waits {
        crate::perf::modal_enter();
    }
    let r = list_proc_inner(hwnd, msg, wp, lp, _id, _data);
    if waits {
        crate::perf::modal_exit();
    }
    crate::perf::leave();
    r
}

fn list_proc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    crate::perf::beat(msg);
    unsafe {
        if msg == WM_MOUSEWHEEL && (lo(wp.0) as u32 & 0x0008) != 0 && has_app() {
            let delta = hi(wp.0) as i16;
            app().zoom(delta > 0);
            return LRESULT(0);
        }
        // 목록에서 글자를 치면 검색창으로 (Everything 처럼)
        if msg == WM_CHAR && wp.0 >= 32 && wp.0 != 127 && has_app() && GetKeyState(VK_CONTROL.0 as i32) >= 0 {
            let e = app().edit;
            let _ = SetFocus(e);
            let n = GetWindowTextLengthW(e) as isize;
            send(e, EM_SETSEL, n as usize, n);
            send(e, WM_CHAR, wp.0, lp.0);
            return LRESULT(0);
        }
        if msg == WM_KEYDOWN && wp.0 as u16 == VK_BACK.0 && has_app() {
            let _ = SetFocus(app().edit);
            return DefSubclassProc(app().edit, msg, wp, lp);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// 검색창: ↓ 로 목록, Enter 로 첫 결과 열기, Esc 로 지우기
extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    let r = edit_proc_inner(hwnd, msg, wp, lp, _id, _data);
    crate::perf::leave();
    r
}

fn edit_proc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    crate::perf::beat(msg);
    unsafe {
        if msg == WM_KEYDOWN && has_app() {
            let a = app();
            match wp.0 as u16 {
                k if k == VK_DOWN.0 || k == VK_NEXT.0 => {
                    if !a.rows.is_empty() {
                        let _ = SetFocus(a.list);
                        if a.selected_index().is_none() {
                            let mut it = LVITEMW { stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), ..Default::default() };
                            send(a.list, LVM_SETITEMSTATE, 0, &mut it as *mut _ as isize);
                        }
                    }
                    return LRESULT(0);
                }
                k if k == VK_RETURN.0 => {
                    if GetKeyState(VK_CONTROL.0 as i32) < 0 {
                        return DefSubclassProc(hwnd, msg, wp, lp);
                    }
                    if a.selected_index().is_none() && !a.rows.is_empty() {
                        let mut it = LVITEMW { stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), ..Default::default() };
                        send(a.list, LVM_SETITEMSTATE, 0, &mut it as *mut _ as isize);
                    }
                    a.open_selected();
                    return LRESULT(0);
                }
                k if k == VK_ESCAPE.0 => {
                    let _ = SetWindowTextW(hwnd, w!(""));
                    return LRESULT(0);
                }
                // 기본 입력칸은 Ctrl+A 를 모름 → 전체 선택
                k if k == 'A' as u16 && GetKeyState(VK_CONTROL.0 as i32) < 0 => {
                    send(hwnd, EM_SETSEL, 0, -1);
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        if msg == WM_CHAR && (wp.0 == 13 || wp.0 == 27 || wp.0 == 1) {
            return LRESULT(0); // 삑 소리 없애기
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

// ───────── 도우미 ─────────

fn shell_open(path: &str) {
    let p = wide(path);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(p.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

fn reveal(path: &str) {
    let args = wide(&format!("/select,\"{path}\""));
    unsafe {
        ShellExecuteW(None, w!("open"), w!("explorer.exe"), PCWSTR(args.as_ptr()), None, SW_SHOWNORMAL);
    }
}

fn set_clipboard(hwnd: HWND, text: &str) {
    let w = wide(text);
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(h);
                let _ = SetClipboardData(13, HANDLE(h.0)); // CF_UNICODETEXT
            }
        }
        let _ = CloseClipboard();
    }
}

enum UpdMsg {
    Checked { manual: bool, result: Result<update::Latest, String> },
    Progress(u64, u64),
    Downloaded(Result<std::path::PathBuf, String>),
}

fn post_update(h: isize, m: UpdMsg) {
    unsafe {
        let _ = PostMessageW(HWND(h as *mut c_void), WM_UPDATE, WPARAM(0), LPARAM(Box::into_raw(Box::new(m)) as isize));
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn ask(hwnd: HWND, text: &str) -> bool {
    let t = wide(text);
    crate::perf::modal_enter();
    let r = unsafe { MessageBoxW(hwnd, PCWSTR(t.as_ptr()), w!("SID Finder 업데이트"), MB_YESNO | MB_ICONQUESTION) == IDYES };
    crate::perf::modal_exit();
    r
}

const COPY_QUERY: usize = 0x5349_4446; // "SIDF"

/// `--path <폴더>` → `"C:\폴더\" ` (그 폴더 아래만 찾기, Everything 과 같은 방식)
fn path_query(args: &[String]) -> Option<String> {
    let i = args.iter().position(|a| a == "--path")?;
    let p = args.get(i + 1)?.trim().trim_matches('"');
    if p.is_empty() {
        return None;
    }
    let mut p = p.to_string();
    if !p.ends_with('\\') {
        p.push('\\');
    }
    Some(format!("\"{p}\" "))
}

#[inline(never)]
fn perf_test_spin(ms: u64) {
    let t = std::time::Instant::now();
    let mut x = 0u64;
    while t.elapsed().as_millis() < ms as u128 {
        x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
    }
    std::hint::black_box(x);
}

fn info_os() -> Option<()> {
    let dpi = unsafe { GetDpiForSystem() };
    info!("화면 배율 {}%", dpi * 100 / 96);
    Some(())
}

fn msg(hwnd: HWND, text: &str) {
    let t = wide(text);
    unsafe {
        crate::perf::modal_enter();
        MessageBoxW(hwnd, PCWSTR(t.as_ptr()), w!("SID Finder"), MB_OK | MB_ICONINFORMATION);
        crate::perf::modal_exit();
    }
}

pub fn fmt_num(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn fmt_time(ft: u64) -> String {
    if ft == 0 {
        return String::new();
    }
    unsafe {
        let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let mut st = SYSTEMTIME::default();
        let mut lt = SYSTEMTIME::default();
        if FileTimeToSystemTime(&f, &mut st).is_err() || SystemTimeToTzSpecificLocalTime(None, &st, &mut lt).is_err() {
            return String::new();
        }
        format!("{:04}-{:02}-{:02} {:02}:{:02}", lt.wYear, lt.wMonth, lt.wDay, lt.wHour, lt.wMinute)
    }
}
