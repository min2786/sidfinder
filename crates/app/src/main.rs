#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! SID Finder — Everything 방식 파일 찾기 + 렌더 시퀀스 묶기

mod shared;
mod source;
mod perf;
#[cfg(windows)]
mod icons;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod thumbs;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod update;

#[cfg(windows)]
fn main() {
    ui::run();
}

#[cfg(not(windows))]
fn main() {
    // 윈도우가 아니면 엔진만 시험: 홈 폴더를 색인해 검색
    let sh = std::sync::Arc::new(shared::Shared::new());
    let _ = source::data_dir();
    let _ = &sh;
    eprintln!("SID Finder 는 윈도우 프로그램입니다.");
}
