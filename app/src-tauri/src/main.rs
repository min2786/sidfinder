#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! SID Finder 앱: 색인 엔진(sidfinder-core) + 트레이 + 빠른 검색(Ctrl+Alt+F) + 화면(ui/)

use base64::Engine;
use serde::{Deserialize, Serialize};
use sidfinder_core::index::{Kind, OutputSet, Track, Version};
use sidfinder_core::names::Ymd;
use sidfinder_core::search::{search as run_search, Hit};
use sidfinder_core::{build, Index, ManualLinks, ScanConfig};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use tauri_plugin_opener::OpenerExt;

// ───────────────────────── 설정 ─────────────────────────

#[derive(Serialize, Deserialize, Clone, Default)]
struct Config {
    root: String,
    /// 직접 확인한 연결: 이미지·출력 폴더 상대 경로 → .max 상대 경로
    links: ManualLinks,
}

fn default_root() -> String {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    PathBuf::from(home).join("Desktop").join("work").to_string_lossy().to_string()
}

struct AppState {
    config_path: PathBuf,
    thumb_dir: PathBuf,
    cfg: Mutex<Config>,
    index: Mutex<Option<Arc<Index>>>,
    scanned_at: Mutex<Option<i64>>,
    scanning: AtomicBool,
}

impl AppState {
    fn ix(&self) -> Result<Arc<Index>, String> {
        self.index.lock().unwrap().clone().ok_or_else(|| "아직 스캔하지 않았습니다".to_string())
    }
    fn save(&self) {
        let cfg = self.cfg.lock().unwrap().clone();
        if let Some(p) = self.config_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let _ = std::fs::write(&self.config_path, serde_json::to_vec_pretty(&cfg).unwrap_or_default());
    }
    fn root(&self) -> PathBuf {
        PathBuf::from(&self.cfg.lock().unwrap().root)
    }
    /// 상대 경로 → 실제 경로 (work 폴더 밖으로 나가는 경로는 거절)
    fn abs(&self, rel: &str) -> Result<PathBuf, String> {
        let p = Path::new(rel);
        if p.is_absolute() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err("잘못된 경로".into());
        }
        let mut out = self.root();
        for seg in rel.split('/') {
            out.push(seg);
        }
        Ok(out)
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ───────────────────────── 스캔 ─────────────────────────

fn start_scan(app: &AppHandle) {
    let st = app.state::<AppState>();
    if st.scanning.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = app.emit("scan-state", "scanning");
    let app = app.clone();
    std::thread::spawn(move || {
        let st = app.state::<AppState>();
        let cfg = st.cfg.lock().unwrap().clone();
        let ix = build(&ScanConfig::new(&cfg.root), &cfg.links);
        *st.index.lock().unwrap() = Some(Arc::new(ix));
        *st.scanned_at.lock().unwrap() = Some(now_ms());
        st.scanning.store(false, Ordering::SeqCst);
        let _ = app.emit("scan-state", "done");
    });
}

// ───────────────────────── 화면용 데이터 ─────────────────────────

#[derive(Serialize)]
struct Status {
    root: String,
    root_exists: bool,
    scanning: bool,
    scanned_at: Option<i64>,
    stats: Option<sidfinder_core::index::Stats>,
}

#[derive(Serialize)]
struct ClientView {
    name: String,
    mtime: i64,
    folders: usize,
    max_count: usize,
}

#[derive(Serialize)]
struct TrackCard {
    id: usize,
    key: String,
    scene: Option<String>,
    desc: String,
    kind: Kind,
    dir: String,
    latest: Version,
    prev_count: usize,
    total_size: u64,
    warn: bool,
    outputs: usize,
    /// 썸네일로 쓸 출력 이미지
    cover: Option<String>,
    frames: usize,
}

#[derive(Serialize)]
struct FolderView {
    id: usize,
    rel: String,
    name: String,
    date: Option<Ymd>,
    label: String,
    mtime: i64,
    received: Vec<String>,
    references: Vec<String>,
    archives: Vec<String>,
    image_count: usize,
    tracks: Vec<TrackCard>,
    outputs: Vec<usize>,
}

#[derive(Serialize)]
struct OutputSummary {
    id: usize,
    dir: String,
    folder: usize,
    folder_name: String,
    folder_date: Option<Ymd>,
    mtime: i64,
    sequences: usize,
    frames: usize,
    stills: usize,
    cover: Option<String>,
}

#[derive(Serialize)]
struct TrackDetail {
    track: Track,
    folder_name: String,
    outputs: Vec<OutputSummary>,
}

#[derive(Serialize)]
struct OutputDetail {
    set: OutputSet,
    folder_name: String,
    folder_date: Option<Ymd>,
    archives: Vec<String>,
}

#[derive(Serialize)]
struct HitView {
    hit: Hit,
    client: String,
    folder_name: String,
}

fn cover_of(ix: &Index, o: &OutputSet) -> Option<String> {
    let _ = ix;
    if let Some(s) = o.stills.iter().find(|s| !s.name.to_lowercase().ends_with(".exr")) {
        return Some(s.rel.clone());
    }
    o.sequences.iter().find(|s| s.ext != "exr").map(|s| {
        let n = if s.digits == 0 { format!("{}{})", s.prefix, s.last) } else { format!("{}{:0w$}", s.prefix, s.last, w = s.digits) };
        format!("{}/{}.{}", o.dir, n, s.ext)
    })
}

fn summary(ix: &Index, o: &OutputSet) -> OutputSummary {
    let f = &ix.folders[o.folder];
    OutputSummary {
        id: o.id,
        dir: o.dir.clone(),
        folder: o.folder,
        folder_name: f.name.clone(),
        folder_date: f.date,
        mtime: o.mtime,
        sequences: o.sequences.len(),
        frames: o.sequences.iter().map(|s| s.count).sum(),
        stills: o.stills.len(),
        cover: cover_of(ix, o),
    }
}

fn card(ix: &Index, t: &Track) -> TrackCard {
    let outs: Vec<&OutputSet> = t.outputs.iter().map(|i| &ix.outputs[*i]).collect();
    // 최신 출력 묶음을 표지로
    let newest = outs.iter().max_by_key(|o| o.mtime);
    TrackCard {
        id: t.id,
        key: t.key.clone(),
        scene: t.scene.clone(),
        desc: t.desc.clone(),
        kind: t.kind,
        dir: t.dir.clone(),
        latest: t.latest().clone(),
        prev_count: t.versions.len() - 1,
        total_size: t.total_size(),
        warn: t.versions.iter().any(|v| v.warn.is_some()),
        outputs: outs.len(),
        cover: newest.and_then(|o| cover_of(ix, o)),
        frames: outs.iter().map(|o| o.sequences.iter().map(|s| s.count).sum::<usize>() + o.stills.len()).sum(),
    }
}

// ───────────────────────── 명령 ─────────────────────────

#[tauri::command]
fn status(st: State<AppState>) -> Status {
    let root = st.cfg.lock().unwrap().root.clone();
    Status {
        root_exists: Path::new(&root).is_dir(),
        root,
        scanning: st.scanning.load(Ordering::SeqCst),
        scanned_at: *st.scanned_at.lock().unwrap(),
        stats: st.index.lock().unwrap().as_ref().map(|i| i.stats.clone()),
    }
}

#[tauri::command]
fn set_root(app: AppHandle, st: State<AppState>, root: String) {
    st.cfg.lock().unwrap().root = root;
    st.save();
    start_scan(&app);
}

#[tauri::command]
fn rescan(app: AppHandle) {
    start_scan(&app);
}

#[tauri::command]
fn clients(st: State<AppState>) -> Result<Vec<ClientView>, String> {
    let ix = st.ix()?;
    Ok(ix.clients.iter().map(|c| ClientView { name: c.name.clone(), mtime: c.mtime, folders: c.folders.len(), max_count: c.max_count }).collect())
}

#[tauri::command]
fn client(st: State<AppState>, name: String) -> Result<Vec<FolderView>, String> {
    let ix = st.ix()?;
    let c = ix.clients.iter().find(|c| c.name == name).ok_or("거래처를 찾을 수 없습니다")?;
    Ok(c
        .folders
        .iter()
        .map(|fid| {
            let f = &ix.folders[*fid];
            let mut tracks: Vec<TrackCard> = f.tracks.iter().map(|t| card(&ix, &ix.tracks[*t])).collect();
            // 씬 번호 순, 번호 없는 것은 뒤에 최근 순
            tracks.sort_by(|a, b| match (&a.scene, &b.scene) {
                (Some(x), Some(y)) => x.cmp(y).then(a.key.cmp(&b.key)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => b.latest.mtime.cmp(&a.latest.mtime),
            });
            FolderView {
                id: f.id,
                rel: f.rel.clone(),
                name: f.name.clone(),
                date: f.date,
                label: f.label.clone(),
                mtime: f.mtime,
                received: f.received.clone(),
                references: f.references.clone(),
                archives: f.archives.clone(),
                image_count: f.image_count,
                tracks,
                outputs: f.outputs.clone(),
            }
        })
        .collect())
}

#[tauri::command]
fn track(st: State<AppState>, id: usize) -> Result<TrackDetail, String> {
    let ix = st.ix()?;
    let t = ix.tracks.get(id).ok_or("없는 항목")?.clone();
    let mut outputs: Vec<OutputSummary> = t.outputs.iter().map(|o| summary(&ix, &ix.outputs[*o])).collect();
    outputs.sort_by(|a, b| a.mtime.cmp(&b.mtime));
    Ok(TrackDetail { folder_name: ix.folders[t.folder].name.clone(), track: t, outputs })
}

#[tauri::command]
fn output(st: State<AppState>, id: usize) -> Result<OutputDetail, String> {
    let ix = st.ix()?;
    let o = ix.outputs.get(id).ok_or("없는 항목")?.clone();
    let f = &ix.folders[o.folder];
    Ok(OutputDetail { folder_name: f.name.clone(), folder_date: f.date, archives: f.archives.clone(), set: o })
}

#[tauri::command]
fn folder_outputs(st: State<AppState>, id: usize) -> Result<Vec<OutputSummary>, String> {
    let ix = st.ix()?;
    let f = ix.folders.get(id).ok_or("없는 항목")?;
    Ok(f.outputs.iter().map(|o| summary(&ix, &ix.outputs[*o])).collect())
}

#[tauri::command]
fn search(st: State<AppState>, q: String, client: Option<String>) -> Result<Vec<HitView>, String> {
    let ix = st.ix()?;
    Ok(run_search(&ix, &q, client.as_deref(), 150)
        .into_iter()
        .map(|h| {
            let (client, folder) = match &h {
                Hit::File { track, .. } => {
                    let t = &ix.tracks[*track];
                    (t.client.clone(), t.folder)
                }
                Hit::Folder { folder, .. } => (ix.folders[*folder].client.clone(), *folder),
                Hit::Output { output, .. } => (ix.outputs[*output].client.clone(), ix.outputs[*output].folder),
            };
            HitView { hit: h, client, folder_name: ix.folders[folder].name.clone() }
        })
        .collect())
}

/// 썸네일 (jpg data URL). 캐시: 경로 + 수정 시각
#[tauri::command]
async fn thumb(app: AppHandle, rel: String, size: Option<u32>) -> Result<Option<String>, String> {
    let st = app.state::<AppState>();
    let path = st.abs(&rel)?;
    let size = size.unwrap_or(360).clamp(64, 1600);
    let lower = rel.to_lowercase();
    if lower.ends_with(".exr") {
        return Ok(None);
    }
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).map_err(|e| e.to_string())?;
    let mut h = DefaultHasher::new();
    (rel.as_str(), mtime, size).hash(&mut h);
    let cache = st.thumb_dir.join(format!("{:016x}.jpg", h.finish()));
    let bytes = if let Ok(b) = std::fs::read(&cache) {
        b
    } else {
        let p = path.clone();
        let b = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<u8>, String> {
            let img = image::open(&p).map_err(|e| e.to_string())?;
            let t = img.thumbnail(size, size).to_rgb8();
            let mut out = std::io::Cursor::new(vec![]);
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&t).map_err(|e| e.to_string())?;
            Ok(out.into_inner())
        })
        .await
        .map_err(|e| e.to_string())??;
        let _ = std::fs::create_dir_all(&st.thumb_dir);
        let _ = std::fs::write(&cache, &b);
        b
    };
    Ok(Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))))
}

#[tauri::command]
fn open_file(app: AppHandle, st: State<AppState>, rel: String) -> Result<(), String> {
    let p = st.abs(&rel)?;
    app.opener().open_path(p.to_string_lossy().to_string(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn reveal(app: AppHandle, st: State<AppState>, rel: String) -> Result<(), String> {
    let p = st.abs(&rel)?;
    if p.is_dir() {
        app.opener().open_path(p.to_string_lossy().to_string(), None::<&str>).map_err(|e| e.to_string())
    } else {
        app.opener().reveal_item_in_dir(&p).map_err(|e| e.to_string())
    }
}

#[tauri::command]
async fn copy_image(app: AppHandle, rel: String) -> Result<(), String> {
    let p = app.state::<AppState>().abs(&rel)?;
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let img = image::open(&p).map_err(|_| "이 형식은 복사할 수 없습니다 (EXR 등)".to_string())?.to_rgba8();
        let (w, h) = img.dimensions();
        let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        cb.set_image(arboard::ImageData { width: w as usize, height: h as usize, bytes: img.into_raw().into() }).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 출력 이미지(또는 폴더)와 원본 .max 연결을 확정. max 가 없으면 확정 취소
#[tauri::command]
fn confirm_link(app: AppHandle, st: State<AppState>, target: String, max: Option<String>) -> Result<(), String> {
    st.abs(&target)?;
    {
        let mut cfg = st.cfg.lock().unwrap();
        match max {
            Some(m) => {
                st.abs(&m)?;
                cfg.links.insert(target, m);
            }
            None => {
                cfg.links.remove(&target);
            }
        }
    }
    st.save();
    start_scan(&app);
    Ok(())
}

/// 빠른 검색 창에서 항목을 고르면 메인 창에서 열기
#[tauri::command]
fn open_in_main(app: AppHandle, kind: String, id: usize) {
    if let Some(q) = app.get_webview_window("quick") {
        let _ = q.hide();
    }
    show_main(&app);
    let _ = app.emit_to("main", "open-item", serde_json::json!({ "kind": kind, "id": id }));
}

#[tauri::command]
fn hide_quick(app: AppHandle) {
    if let Some(q) = app.get_webview_window("quick") {
        let _ = q.hide();
    }
}

// ───────────────────────── 창 ─────────────────────────

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn toggle_quick(app: &AppHandle) {
    if let Some(q) = app.get_webview_window("quick") {
        if q.is_visible().unwrap_or(false) {
            let _ = q.hide();
        } else {
            let _ = q.center();
            let _ = q.show();
            let _ = q.set_focus();
            let _ = app.emit_to("quick", "quick-open", ());
        }
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| show_main(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_shortcuts(["ctrl+alt+f"])
                .expect("단축키")
                .with_handler(|app, _shortcut, event| {
                    if event.state == ShortcutState::Pressed {
                        toggle_quick(app);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let cfg_dir = app.path().app_config_dir()?;
            let cache_dir = app.path().app_cache_dir()?;
            let config_path = cfg_dir.join("config.json");
            let mut cfg: Config = std::fs::read(&config_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            if cfg.root.is_empty() {
                cfg.root = default_root();
            }
            app.manage(AppState {
                config_path,
                thumb_dir: cache_dir.join("thumbs"),
                cfg: Mutex::new(cfg),
                index: Mutex::new(None),
                scanned_at: Mutex::new(None),
                scanning: AtomicBool::new(false),
            });
            app.state::<AppState>().save();
            // 단축키를 다른 프로그램이 쓰고 있어도 앱은 켜지게
            if !app.global_shortcut().is_registered("ctrl+alt+f") {
                eprintln!("Ctrl+Alt+F 등록 실패");
            }

            // 트레이
            let open = MenuItem::with_id(app, "open", "열기", true, None::<&str>)?;
            let quick = MenuItem::with_id(app, "quick", "빠른 검색 (Ctrl+Alt+F)", true, None::<&str>)?;
            let scan = MenuItem::with_id(app, "scan", "다시 스캔", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "종료", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quick, &scan, &quit])?;
            let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;
            TrayIconBuilder::with_id("main")
                .icon(icon)
                .tooltip("SID Finder")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id().as_ref() {
                    "open" => show_main(app),
                    "quick" => toggle_quick(app),
                    "scan" => start_scan(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;

            start_scan(app.handle());

            // 10분마다 새로 스캔 (렌더 중에도 가볍게: 파일 목록만 읽음)
            let h = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(600));
                start_scan(&h);
            });
            Ok(())
        })
        .on_window_event(|w, e| {
            // 닫기 = 트레이로 숨기기
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
            if let WindowEvent::Focused(false) = e {
                if w.label() == "quick" {
                    let _ = w.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            status,
            set_root,
            rescan,
            clients,
            client,
            track,
            output,
            folder_outputs,
            search,
            thumb,
            open_file,
            reveal,
            copy_image,
            confirm_link,
            open_in_main,
            hide_quick
        ])
        .run(tauri::generate_context!())
        .expect("SID Finder 실행 실패");
}
