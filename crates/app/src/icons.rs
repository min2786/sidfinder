//! 도구 모음 아이콘을 GDI 선으로 그리기 (시안의 아이콘과 같은 모양, 24 단위 격자)

use windows::Win32::Foundation::{COLORREF, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    All,
    Audio,
    Archive,
    Doc,
    Exe,
    Folder,
    Picture,
    Video,
    Max,
    Ae,
    Cad,
    ViewXL,
    ViewL,
    ViewM,
    ViewDetails,
    Group,
}

/// 윈도우 내장 아이콘 글꼴의 글자 (Windows 11: Segoe Fluent Icons, 10: Segoe MDL2 Assets)
pub fn glyph(icon: Icon, fluent: bool) -> u16 {
    match icon {
        Icon::All => 0xE71D,                                // AllApps
        Icon::Audio => 0xEC4F,                              // MusicNote
        Icon::Archive => if fluent { 0xF012 } else { 0xE7B8 }, // ZipFolder / Package
        Icon::Doc => 0xE8A5,                                // Document
        Icon::Exe => 0xECAA,                                // AppIconDefault
        Icon::Folder => 0xE8B7,                             // Folder
        Icon::Picture => 0xE91B,                            // Photo
        Icon::Video => 0xE714,                              // Video
        Icon::Max => if fluent { 0xF2AE } else { 0xEB3C },  // 큐브 / Design
        Icon::Ae => 0xE81E,                                 // MapLayers (레이어)
        Icon::Cad => 0xED5E,                                // Ruler
        Icon::ViewXL => 0xE739,                             // 큰 네모
        Icon::ViewL => 0xE8A9,                              // ViewAll (2×2)
        Icon::ViewM => if fluent { 0xF232 } else { 0xECA5 }, // GridViewSmall / Tiles
        Icon::ViewDetails => 0xE8FD,                        // BulletedList
        Icon::Group => 0xE8C8,                              // Copy (겹친 장)
    }
}

/// 아이콘 글꼴 만들기 → (글꼴, Fluent 인지)
pub fn make_font(px: i32) -> (HFONT, bool) {
    unsafe {
        for (name, fluent) in [("Segoe Fluent Icons", true), ("Segoe MDL2 Assets", false)] {
            let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let f = CreateFontW(-px, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET.0 as u32, 0, 0, CLEARTYPE_QUALITY.0 as u32, 0, windows::core::PCWSTR(w.as_ptr()));
            // 정말 그 글꼴이 있는지 확인 (없으면 다른 글꼴로 대체됨)
            let dc = GetDC(None);
            let old = SelectObject(dc, f);
            let mut face = [0u16; 64];
            let n = GetTextFaceW(dc, Some(&mut face)) as usize;
            SelectObject(dc, old);
            ReleaseDC(None, dc);
            let got = String::from_utf16_lossy(&face[..n.saturating_sub(1).min(64)]);
            if got.eq_ignore_ascii_case(name) {
                return (f, fluent);
            }
            let _ = DeleteObject(f);
        }
        (HFONT::default(), false)
    }
}

/// 아이콘 글꼴로 그리기 (없으면 선으로)
pub fn draw_glyph(dc: HDC, rc: &RECT, icon: Icon, color: COLORREF, font: HFONT, fluent: bool, fallback_px: i32) {
    if font.is_invalid() {
        draw(dc, rc, icon, color, fallback_px);
        return;
    }
    unsafe {
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, color);
        let mut t = [glyph(icon, fluent)];
        let mut r = *rc;
        DrawTextW(dc, &mut t, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, old);
    }
}

struct P {
    dc: HDC,
    x: f32,
    y: f32,
    s: f32,
}

impl P {
    fn pt(&self, x: f32, y: f32) -> POINT {
        POINT { x: (self.x + x * self.s).round() as i32, y: (self.y + y * self.s).round() as i32 }
    }
    fn line(&self, pts: &[(f32, f32)]) {
        let v: Vec<POINT> = pts.iter().map(|&(x, y)| self.pt(x, y)).collect();
        unsafe {
            let _ = Polyline(self.dc, &v);
        }
    }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) {
        self.line(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]);
    }
    fn circle(&self, cx: f32, cy: f32, r: f32) {
        let a = self.pt(cx - r, cy - r);
        let b = self.pt(cx + r, cy + r);
        unsafe {
            let _ = Ellipse(self.dc, a.x, a.y, b.x + 1, b.y + 1);
        }
    }
}

/// rc 안에 아이콘을 그린다. size = 아이콘 크기(픽셀)
pub fn draw(dc: HDC, rc: &RECT, icon: Icon, color: COLORREF, size: i32) {
    let s = size as f32 / 24.0;
    let x = rc.left as f32 + ((rc.right - rc.left) as f32 - size as f32) / 2.0;
    let y = rc.top as f32 + ((rc.bottom - rc.top) as f32 - size as f32) / 2.0;
    let p = P { dc, x, y, s };
    unsafe {
        let pen = CreatePen(PS_SOLID, ((1.6 * s).round() as i32).max(1), color);
        let op = SelectObject(dc, pen);
        let ob = SelectObject(dc, GetStockObject(NULL_BRUSH));
        match icon {
            Icon::All => {
                p.rect(4.0, 4.0, 6.0, 6.0);
                p.rect(14.0, 4.0, 6.0, 6.0);
                p.rect(4.0, 14.0, 6.0, 6.0);
                p.rect(14.0, 14.0, 6.0, 6.0);
            }
            Icon::Audio => {
                p.line(&[(9.0, 18.0), (9.0, 5.0), (20.0, 3.0), (20.0, 16.0)]);
                p.circle(6.0, 18.0, 3.0);
                p.circle(17.0, 16.0, 3.0);
            }
            Icon::Archive => {
                p.rect(3.0, 4.0, 18.0, 5.0);
                p.line(&[(5.0, 9.0), (5.0, 20.0), (19.0, 20.0), (19.0, 9.0)]);
                p.line(&[(10.0, 13.0), (14.0, 13.0)]);
            }
            Icon::Doc => {
                p.line(&[(14.0, 3.0), (5.0, 3.0), (5.0, 21.0), (19.0, 21.0), (19.0, 8.0), (14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
                p.line(&[(8.0, 13.0), (16.0, 13.0)]);
                p.line(&[(8.0, 17.0), (14.0, 17.0)]);
            }
            Icon::Exe => {
                p.rect(3.0, 4.0, 18.0, 16.0);
                p.line(&[(3.0, 9.0), (21.0, 9.0)]);
                p.line(&[(10.0, 12.5), (14.5, 15.0), (10.0, 17.5), (10.0, 12.5)]);
            }
            Icon::Folder => {
                p.line(&[(3.0, 6.0), (9.0, 6.0), (11.0, 8.0), (21.0, 8.0), (21.0, 19.0), (3.0, 19.0), (3.0, 6.0)]);
            }
            Icon::Picture => {
                p.rect(3.0, 4.0, 18.0, 16.0);
                p.circle(9.0, 10.0, 2.0);
                p.line(&[(21.0, 17.0), (16.0, 12.0), (7.0, 20.0)]);
            }
            Icon::Video => {
                p.rect(3.0, 5.0, 13.0, 14.0);
                p.line(&[(16.0, 10.0), (21.0, 7.0), (21.0, 17.0), (16.0, 14.0)]);
            }
            Icon::Max => {
                p.line(&[(12.0, 3.0), (20.0, 7.5), (20.0, 16.5), (12.0, 21.0), (4.0, 16.5), (4.0, 7.5), (12.0, 3.0)]);
                p.line(&[(4.0, 7.5), (12.0, 12.0), (20.0, 7.5)]);
                p.line(&[(12.0, 12.0), (12.0, 21.0)]);
            }
            Icon::Ae => {
                p.line(&[(12.0, 3.0), (21.0, 8.0), (12.0, 13.0), (3.0, 8.0), (12.0, 3.0)]);
                p.line(&[(3.0, 13.0), (12.0, 18.0), (21.0, 13.0)]);
            }
            Icon::Cad => {
                p.line(&[(4.0, 20.0), (20.0, 4.0)]);
                p.line(&[(4.0, 15.0), (4.0, 20.0), (9.0, 20.0)]);
                p.circle(17.0, 17.0, 3.0);
                p.line(&[(7.0, 4.0), (11.0, 4.0)]);
                p.line(&[(4.0, 7.0), (4.0, 11.0)]);
            }
            Icon::ViewXL => p.rect(4.0, 4.0, 16.0, 16.0),
            Icon::ViewL => {
                p.rect(4.0, 4.0, 7.0, 7.0);
                p.rect(13.0, 4.0, 7.0, 7.0);
                p.rect(4.0, 13.0, 7.0, 7.0);
                p.rect(13.0, 13.0, 7.0, 7.0);
            }
            Icon::ViewM => {
                for i in 0..3 {
                    for j in 0..3 {
                        p.rect(3.0 + i as f32 * 6.5, 3.0 + j as f32 * 6.5, 5.0, 5.0);
                    }
                }
            }
            Icon::ViewDetails => {
                for yy in [6.0, 12.0, 18.0] {
                    p.line(&[(8.0, yy), (21.0, yy)]);
                    p.line(&[(3.5, yy), (4.5, yy)]);
                }
            }
            Icon::Group => {
                p.rect(7.0, 3.0, 14.0, 14.0);
                p.line(&[(4.0, 7.0), (4.0, 20.0), (17.0, 20.0)]);
            }
        }
        SelectObject(dc, op);
        SelectObject(dc, ob);
        let _ = DeleteObject(pen);
    }
}
