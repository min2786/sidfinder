//! 섬네일: 윈도우 탐색기와 같은 섬네일(셸 캐시)을 별도 스레드에서 받아,
//! 정사각형 그림으로 만들고(시퀀스면 장수 표시) 화면 스레드에 넘긴다.

use crate::shared::WM_THUMB;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub struct Request {
    pub gen: u32,
    pub key: u64,
    pub path: String,
    pub size: i32,
    /// 시퀀스 장수 표시 (없으면 None)
    pub badge: Option<String>,
    pub warn: Option<String>,
}

pub struct Done {
    pub gen: u32,
    pub key: u64,
    pub bmp: HBITMAP,
}

pub struct Worker {
    tx: Sender<Request>,
    pub gen: Arc<Mutex<u32>>,
}

impl Worker {
    pub fn start(hwnd: HWND) -> Worker {
        let (tx, rx) = channel::<Request>();
        let gen = Arc::new(Mutex::new(0u32));
        let g2 = gen.clone();
        let h = hwnd.0 as isize;
        // 두 스레드가 같은 큐를 나눠 받음
        let rx: Arc<Mutex<Receiver<Request>>> = Arc::new(Mutex::new(rx));
        for _ in 0..2 {
            let rx = rx.clone();
            let g2 = g2.clone();
            std::thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                loop {
                    let req = {
                        let r = rx.lock().unwrap();
                        match r.recv() {
                            Ok(x) => x,
                            Err(_) => return,
                        }
                    };
                    if req.gen != *g2.lock().unwrap() {
                        continue; // 보기가 바뀌어 필요 없어짐
                    }
                    let t = std::time::Instant::now();
                    let bmp = make(&req);
                    crate::perf::slow_thumb(&req.path, req.size, t.elapsed().as_millis() as u64);
                    let done = Box::new(Done { gen: req.gen, key: req.key, bmp });
                    unsafe {
                        let _ = PostMessageW(HWND(h as *mut _), WM_THUMB, WPARAM(0), LPARAM(Box::into_raw(done) as isize));
                    }
                }
            });
        }
        Worker { tx, gen }
    }

    pub fn request(&self, r: Request) {
        let _ = self.tx.send(r);
    }

    /// 보기가 바뀌면 세대를 올려 밀린 요청을 버린다
    pub fn bump(&self) -> u32 {
        let mut g = self.gen.lock().unwrap();
        *g = g.wrapping_add(1);
        *g
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "jxr", "wdp", "ico", "webp", "heic"];

/// 그림 파일은 직접 디코딩 (탐색기 섬네일이 꺼져 있거나 없을 때도 보이게)
fn wic_pixels(path: &str, size: i32) -> Option<(i32, i32, Vec<u8>)> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    let ext = path.rsplit('.').next()?.to_lowercase();
    if !IMAGE_EXTS.contains(&ext.as_str()) {
        return None;
    }
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let p = wide(path);
        let dec = f.CreateDecoderFromFilename(PCWSTR(p.as_ptr()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let k = (size as f32 / w as f32).min(size as f32 / h as f32).min(1.0);
        let (tw, th) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
        let sc = f.CreateBitmapScaler().ok()?;
        sc.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant).ok()?;
        let conv = f.CreateFormatConverter().ok()?;
        conv.Initialize(&sc, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut px = vec![0u8; (tw * th * 4) as usize];
        conv.CopyPixels(std::ptr::null(), tw * 4, &mut px).ok()?;
        Some((tw as i32, th as i32, px))
    }
}

/// 셸에서 그림 받기 → 픽셀 (BGRA, 위에서 아래). 그림 파일은 섬네일, 없으면 직접 디코딩, 그 밖은 아이콘
/// 섬네일을 만들 만한 파일인지 (그림·영상·PDF·3D). 나머지는 아이콘만 (빠름)
fn wants_thumbnail(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    const T: &[&str] = &[
        "png", "jpg", "jpeg", "jpe", "jfif", "bmp", "gif", "tif", "tiff", "tga", "exr", "hdr", "psd", "psb", "webp", "heic", "heif", "dds", "ico", "svg", "ai",
        "mp4", "mov", "avi", "mkv", "wmv", "m4v", "mpg", "mpeg", "mts", "m2ts", "webm", "flv",
        "pdf", "max", "3ds", "blend",
    ];
    if !T.contains(&ext.as_str()) {
        return false;
    }
    // 아주 작은 파일은 내용이 없거나 다른 종류 (예: 타입스크립트 .mts)
    std::fs::metadata(path).map(|m| m.len() >= 1024).unwrap_or(false)
}

/// 아이콘을 따로 갖는 종류 (실행 파일 등) → 파일마다, 나머지는 확장자마다 한 번만
fn own_icon(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "exe" | "lnk" | "url" | "ico" | "cpl" | "msc" | "scr" | "appref-ms")
}

fn shell_pixels(path: &str, size: i32) -> Option<(i32, i32, Vec<u8>)> {
    unsafe {
        let p = wide(path);
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(p.as_ptr()), None).ok()?;
        let want = wants_thumbnail(path);
        let first = if want { f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY) } else { f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY) };
        let hb = match first {
            Ok(b) => b,
            Err(_) => {
                // 셸 섬네일이 없으면 그림은 직접 읽고, 그래도 안 되면 아이콘
                if want {
                    if let Some(px) = wic_pixels(path, size) {
                        return Some(px);
                    }
                }
                f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK).ok()?
            }
        };
        let mut bm = BITMAP::default();
        GetObjectW(hb, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let n = GetDIBits(dc, hb, 0, h as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(hb);
        if n == 0 {
            return None;
        }
        Some((w, h, px))
    }
}

/// 받은 그림 보관 (Ctrl+휠로 크기를 바꿀 때 셸에서 다시 받지 않도록). 최대 약 160MB
struct Cache {
    map: std::collections::HashMap<String, (i32, Arc<(i32, i32, Vec<u8>)>)>,
    order: std::collections::VecDeque<String>,
    bytes: usize,
}
static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
const CACHE_MAX: usize = 160 << 20;

fn cached_pixels(path: &str, size: i32) -> Option<Arc<(i32, i32, Vec<u8>)>> {
    if path.is_empty() {
        return None; // 빈 칸
    }
    // 아이콘만 쓰는 종류는 확장자마다 한 번만 받음
    let key: String = if wants_thumbnail(path) || own_icon(path) {
        path.to_string()
    } else {
        format!("\u{1}{}", path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_else(|| "(없음)".into()))
    };
    let path_for_shell = path;
    let path = key.as_str();
    {
        let mut g = CACHE.lock().unwrap();
        if let Some(c) = g.as_mut() {
            if let Some((got, px)) = c.map.get(path) {
                // 받은 크기가 충분하거나, 원본 자체가 작아서 더 커질 수 없으면 그대로 사용
                if *got >= size || (px.0 < *got && px.1 < *got) {
                    return Some(px.clone());
                }
            }
        }
    }
    let px = Arc::new(shell_pixels(path_for_shell, size)?);
    let mut g = CACHE.lock().unwrap();
    let c = g.get_or_insert_with(|| Cache { map: Default::default(), order: Default::default(), bytes: 0 });
    if let Some((_, old)) = c.map.insert(path.to_string(), (size, px.clone())) {
        c.bytes -= old.2.len();
    } else {
        c.order.push_back(path.to_string());
    }
    c.bytes += px.2.len();
    while c.bytes > CACHE_MAX {
        let Some(k) = c.order.pop_front() else { break };
        if let Some((_, old)) = c.map.remove(&k) {
            c.bytes -= old.2.len();
        }
    }
    Some(px)
}

/// 양선형 보간으로 크기 바꾸기 (BGRA)
fn resample(src: &[u8], sw: i32, sh: i32, dw: i32, dh: i32) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    // 많이 줄일 때는 상자 평균
    if sw >= dw * 2 && sh >= dh * 2 {
        for y in 0..dh {
            let y0 = y * sh / dh;
            let y1 = ((y + 1) * sh / dh).max(y0 + 1);
            for x in 0..dw {
                let x0 = x * sw / dw;
                let x1 = ((x + 1) * sw / dw).max(x0 + 1);
                let mut acc = [0u32; 4];
                let mut n = 0u32;
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        let o = ((yy * sw + xx) * 4) as usize;
                        for c in 0..4 {
                            acc[c] += src[o + c] as u32;
                        }
                        n += 1;
                    }
                }
                let d = ((y * dw + x) * 4) as usize;
                for c in 0..4 {
                    out[d + c] = (acc[c] / n) as u8;
                }
            }
        }
        return out;
    }
    for y in 0..dh {
        let fy = ((y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5).max(0.0);
        let y0 = fy.floor() as i32;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = fy - y0 as f32;
        for x in 0..dw {
            let fx = ((x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5).max(0.0);
            let x0 = fx.floor() as i32;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = fx - x0 as f32;
            let d = ((y * dw + x) * 4) as usize;
            for c in 0..4 {
                let p = |xx: i32, yy: i32| src[((yy * sw + xx) * 4) as usize + c] as f32;
                let v = p(x0, y0) * (1.0 - tx) * (1.0 - ty) + p(x1, y0) * tx * (1.0 - ty) + p(x0, y1) * (1.0 - tx) * ty + p(x1, y1) * tx * ty;
                out[d + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// 정사각형 섬네일 만들기 (흰 바탕 가운데, 시퀀스면 뒤에 한 장 겹침 + 장수)
pub fn make(req: &Request) -> HBITMAP {
    let n = req.size;
    unsafe {
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: n, biHeight: -n, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dc = CreateCompatibleDC(None);
        let hb = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        if hb.is_invalid() || bits.is_null() {
            let _ = DeleteDC(dc);
            return hb;
        }
        let canvas = std::slice::from_raw_parts_mut(bits as *mut u8, (n * n * 4) as usize);
        // 바탕: 흰색
        for c in canvas.chunks_exact_mut(4) {
            c.copy_from_slice(&[255, 255, 255, 255]);
        }
        // 시퀀스: 뒤에 두 장이 겹쳐 깔린 모양 (시안 A). 그림은 왼쪽 아래로, 뒷장은 오른쪽 위로 한 칸씩
        let step = if req.badge.is_some() { (n / 24).max(2) } else { 0 };
        let inner = n - step * 2;
        if let Some(src) = cached_pixels(&req.path, inner) {
            let (sw, sh, spx) = (src.0, src.1, &src.2);
            // 칸에 맞게 크기 조절 (원본 줄 폭을 지켜서 — 줄무늬 방지)
            let k = (inner as f32 / sw as f32).min(inner as f32 / sh as f32).min(4.0);
            let w = ((sw as f32 * k).round() as i32).clamp(1, inner);
            let h = ((sh as f32 * k).round() as i32).clamp(1, inner);
            let px = resample(spx, sw, sh, w, h);
            let ox = (inner - w) / 2;
            let oy = step * 2 + (inner - h) / 2;
            let any_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
            let mut rect = |x0: i32, y0: i32, x1: i32, y1: i32, bgr: [u8; 3]| {
                for y in y0.max(0)..y1.min(n) {
                    for x in x0.max(0)..x1.min(n) {
                        // 바깥 1px 은 흰 선 (장 사이 구분)
                        let edge = y == y0 || y == y1 - 1 || x == x0 || x == x1 - 1;
                        let o = ((y * n + x) * 4) as usize;
                        canvas[o..o + 3].copy_from_slice(if edge { &[255, 255, 255] } else { &bgr });
                        canvas[o + 3] = 255;
                    }
                }
            };
            if req.badge.is_some() {
                rect(ox + step * 2, oy - step * 2, ox + w + step * 2, oy + h - step * 2, [0xD2, 0xDD, 0xD9]); // 맨 뒤
                rect(ox + step, oy - step, ox + w + step, oy + h - step, [0xAE, 0xC0, 0xB9]); // 가운데
            }
            for y in 0..h {
                for x in 0..w {
                    let s = ((y * w + x) * 4) as usize;
                    let (cx, cy) = (ox + x, oy + y);
                    if cx < 0 || cy < 0 || cx >= n || cy >= n {
                        continue;
                    }
                    let d = ((cy * n + cx) * 4) as usize;
                    let a = if any_alpha { px[s + 3] as u32 } else { 255 };
                    for k in 0..3 {
                        // 미리 곱해진 알파 위에 흰 바탕 합성
                        let src = px[s + k] as u32;
                        canvas[d + k] = (src + (255 * (255 - a)) / 255).min(255) as u8;
                    }
                }
            }
            if req.badge.is_some() {
                // 앞장 흰 테두리
                for x in ox..ox + w {
                    for &y in &[oy, oy + h - 1] {
                        if x >= 0 && y >= 0 && x < n && y < n {
                            let d = ((y * n + x) * 4) as usize;
                            canvas[d..d + 3].copy_from_slice(&[255, 255, 255]);
                        }
                    }
                }
                for y in oy..oy + h {
                    for &x in &[ox, ox + w - 1] {
                        if x >= 0 && y >= 0 && x < n && y < n {
                            let d = ((y * n + x) * 4) as usize;
                            canvas[d..d + 3].copy_from_slice(&[255, 255, 255]);
                        }
                    }
                }
            }
        }
        // 장수 표시
        let old = SelectObject(dc, hb);
        if let Some(b) = req.badge.as_ref().filter(|b| !b.is_empty()) {
            let fh = (n / 11).clamp(11, 18);
            let font = CreateFontW(-fh, 0, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET.0 as u32, 0, 0, CLEARTYPE_QUALITY.0 as u32, 0, w!("Segoe UI"));
            let of = SelectObject(dc, font);
            let mut text = wide(b);
            text.pop();
            let mut r = RECT::default();
            DrawTextW(dc, &mut text, &mut r, DT_CALCRECT | DT_SINGLELINE);
            let pad = 4;
            let bw = r.right - r.left + pad * 2;
            let bh = r.bottom - r.top + 2;
            let mut br = RECT { left: 4, top: n - bh - 4, right: 4 + bw, bottom: n - 4 };
            let brush = CreateSolidBrush(COLORREF(0x0034D3B5)); // SID 라임 (BGR)
            FillRect(dc, &br, brush);
            let _ = DeleteObject(brush);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x001E1E1E));
            DrawTextW(dc, &mut text, &mut br, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            if let Some(wt) = &req.warn {
                let mut t2 = wide(wt);
                t2.pop();
                let mut r2 = RECT::default();
                DrawTextW(dc, &mut t2, &mut r2, DT_CALCRECT | DT_SINGLELINE);
                let w2 = r2.right - r2.left + pad * 2;
                let mut wr = RECT { left: br.right + 3, top: br.top, right: br.right + 3 + w2, bottom: br.bottom };
                let b2 = CreateSolidBrush(COLORREF(0x00D6F1FF)); // 연한 주황
                FillRect(dc, &wr, b2);
                let _ = DeleteObject(b2);
                SetTextColor(dc, COLORREF(0x0000538A));
                DrawTextW(dc, &mut t2, &mut wr, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }
            SelectObject(dc, of);
            let _ = DeleteObject(font);
        }
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        // GDI 로 그린 글자는 알파가 0 → 모두 불투명으로
        for c in canvas.chunks_exact_mut(4) {
            c[3] = 255;
        }
        hb
    }
}
