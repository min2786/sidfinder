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
