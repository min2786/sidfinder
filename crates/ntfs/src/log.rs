//! 간단한 로그: 날짜별 파일(접두어-YYYYMMDD.log), 7일 지난 파일은 지움
//! 프로그램: %LOCALAPPDATA%\SID Finder\logs  ·  서비스: %ProgramData%\SID Finder\logs

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

struct Logger {
    dir: PathBuf,
    prefix: String,
    day: String,
    file: Option<File>,
}

static LOG: Mutex<Option<Logger>> = Mutex::new(None);

/// 로컬 시각 (한국 시간대 기본, 윈도우면 실제 시간대)
fn local_now() -> (String, String) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_millis()).unwrap_or(0);
    let off = tz_offset_secs();
    let t = secs + off;
    let days = t.div_euclid(86_400);
    let sod = t.rem_euclid(86_400);
    // 1970-01-01 부터 일 수 → 날짜
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (format!("{y:04}{m:02}{d:02}"), format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}.{ms:03}", sod / 3600, (sod / 60) % 60, sod % 60))
}

#[cfg(windows)]
fn tz_offset_secs() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz = TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { 0 };
    -(bias as i64) * 60
}
#[cfg(not(windows))]
fn tz_offset_secs() -> i64 {
    9 * 3600
}

pub fn init(dir: &Path, prefix: &str) {
    let _ = std::fs::create_dir_all(dir);
    // 7일 지난 로그 지우기
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(prefix) && name.ends_with(".log") {
                if let Ok(age) = e.metadata().and_then(|m| m.modified()).map(|t| t.elapsed().unwrap_or_default()) {
                    if age.as_secs() > 7 * 86_400 {
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
    }
    *LOG.lock().unwrap() = Some(Logger { dir: dir.to_path_buf(), prefix: prefix.to_string(), day: String::new(), file: None });
}

pub fn dir() -> Option<PathBuf> {
    LOG.lock().unwrap().as_ref().map(|l| l.dir.clone())
}

pub fn write(level: &str, msg: &str) {
    let Ok(mut g) = LOG.lock() else { return };
    let Some(l) = g.as_mut() else { return };
    let (day, stamp) = local_now();
    if l.day != day || l.file.is_none() {
        l.day = day.clone();
        l.file = OpenOptions::new().create(true).append(true).open(l.dir.join(format!("{}-{day}.log", l.prefix))).ok();
    }
    if let Some(f) = l.file.as_mut() {
        let _ = writeln!(f, "{stamp} [{level}] {msg}");
        let _ = f.flush();
    }
}

#[macro_export]
macro_rules! info {
    ($($t:tt)*) => { $crate::log::write("정보", &format!($($t)*)) };
}
#[macro_export]
macro_rules! warn {
    ($($t:tt)*) => { $crate::log::write("주의", &format!($($t)*)) };
}
#[macro_export]
macro_rules! error {
    ($($t:tt)*) => { $crate::log::write("오류", &format!($($t)*)) };
}

/// 프로그램이 죽을 때 원인 남기기
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|p| {
        let loc = p.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let msg = p.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        write("오류", &format!("프로그램 오류로 종료: {msg} ({loc})"));
    }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_file() {
        let d = std::env::temp_dir().join(format!("sidlog{}", std::process::id()));
        super::init(&d, "test");
        crate::info!("시작 {}", 1);
        crate::error!("문제");
        let f = std::fs::read_dir(&d).unwrap().next().unwrap().unwrap().path();
        let t = std::fs::read_to_string(f).unwrap();
        assert!(t.contains("[정보] 시작 1") && t.contains("[오류] 문제"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
