//! 화면 설정 저장 (key=value 텍스트)

use crate::source::data_dir;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Settings {
    pub view: u8, // 확대 단계 0(자세히) ~ 9(가장 큰 섬네일)
    pub group: bool,
    /// 폴더도 결과에 보이기 (기본: 파일만)
    pub folders: bool,
    pub preview: bool,
    pub filter: u8,
    pub case: bool,
    pub whole_word: bool,
    pub match_path: bool,
    pub diacritics: bool,
    pub regex: bool,
    pub sort: u8,
    pub desc: bool,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub maximized: bool,
    pub cols: [i32; 4],
    /// 마지막 업데이트 확인 (유닉스 초)
    pub update_checked: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { view: 0, group: true, folders: false, preview: true, filter: 0, case: false, whole_word: false, match_path: false, diacritics: false, regex: false, sort: 0, desc: false, x: -1, y: -1, w: 1180, h: 760, maximized: false, cols: [300, 420, 100, 150], update_checked: 0 }
    }
}

impl Settings {
    pub fn load() -> Settings {
        let mut s = Settings::default();
        let Ok(t) = std::fs::read_to_string(data_dir().join("settings.ini")) else { return s };
        let m: HashMap<&str, &str> = t.lines().filter_map(|l| l.split_once('=')).map(|(a, b)| (a.trim(), b.trim())).collect();
        let b = |k: &str, d: bool| m.get(k).map(|v| *v == "1").unwrap_or(d);
        let i = |k: &str, d: i32| m.get(k).and_then(|v| v.parse().ok()).unwrap_or(d);
        s.view = i("zoom", 0).clamp(0, 9) as u8;
        s.group = b("group", true);
        s.folders = b("folders", false);
        s.preview = b("preview", true);
        s.filter = i("filter", 0).clamp(0, 10) as u8;
        s.case = b("case", false);
        s.whole_word = b("whole_word", false);
        s.match_path = b("match_path", false);
        s.diacritics = b("diacritics", false);
        s.regex = b("regex", false);
        s.sort = i("sort", 0).clamp(0, 3) as u8;
        s.desc = b("desc", false);
        s.x = i("x", -1);
        s.y = i("y", -1);
        s.w = i("w", 1180).max(500);
        s.h = i("h", 760).max(360);
        s.maximized = b("maximized", false);
        for (k, c) in s.cols.iter_mut().enumerate() {
            *c = i(&format!("col{k}"), *c).clamp(40, 2000);
        }
        s.update_checked = m.get("update_checked").and_then(|v| v.parse().ok()).unwrap_or(0);
        s
    }

    pub fn save(&self) {
        let b = |v: bool| if v { 1 } else { 0 };
        let mut t = format!(
            "zoom={}\ngroup={}\nfolders={}\npreview={}\nfilter={}\ncase={}\nwhole_word={}\nmatch_path={}\ndiacritics={}\nregex={}\nsort={}\ndesc={}\nx={}\ny={}\nw={}\nh={}\nmaximized={}\n",
            self.view,
            b(self.group),
            b(self.folders),
            b(self.preview),
            self.filter,
            b(self.case),
            b(self.whole_word),
            b(self.match_path),
            b(self.diacritics),
            b(self.regex),
            self.sort,
            b(self.desc),
            self.x,
            self.y,
            self.w,
            self.h,
            b(self.maximized)
        );
        for (k, c) in self.cols.iter().enumerate() {
            t.push_str(&format!("col{k}={c}\n"));
        }
        t.push_str(&format!("update_checked={}\n", self.update_checked));
        let _ = std::fs::write(data_dir().join("settings.ini"), t);
    }
}
