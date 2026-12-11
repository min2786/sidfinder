//! 업데이트 확인 (알려주고 고르게): GitHub 최신 릴리스를 보고, 새 버전이면 물어본 뒤 설치 파일을 받아 실행

use std::ffi::c_void;
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinInet::*;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const API: &str = "https://api.github.com/repos/min2786/sidfinder/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/min2786/sidfinder/releases";

#[derive(Clone, Debug)]
pub struct Latest {
    pub version: String,
    pub url: Option<String>,
    pub notes: String,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 인터넷에서 받기 (on_progress(받은 바이트, 전체 바이트 또는 0))
pub fn http_get(url: &str, mut on_progress: impl FnMut(u64, u64)) -> Result<Vec<u8>, String> {
    unsafe {
        let agent = wide(&format!("SIDFinder/{CURRENT}"));
        let net = InternetOpenW(PCWSTR(agent.as_ptr()), INTERNET_OPEN_TYPE_PRECONFIG.0, PCWSTR::null(), PCWSTR::null(), 0);
        if net.is_null() {
            return Err("인터넷에 연결할 수 없습니다".into());
        }
        let u = wide(url);
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n".encode_utf16().collect();
        let req = InternetOpenUrlW(net, PCWSTR(u.as_ptr()), Some(&headers), INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE | INTERNET_FLAG_SECURE, 0);
        if req.is_null() {
            let _ = InternetCloseHandle(net);
            return Err("서버에 연결할 수 없습니다".into());
        }
        // 전체 크기 (있으면)
        let mut total_buf = [0u16; 32];
        let mut len = (total_buf.len() * 2) as u32;
        let mut idx = 0u32;
        let total = if HttpQueryInfoW(req, HTTP_QUERY_CONTENT_LENGTH, Some(total_buf.as_mut_ptr() as *mut c_void), &mut len, Some(&mut idx)).is_ok() {
            String::from_utf16_lossy(&total_buf[..(len / 2) as usize]).trim().parse().unwrap_or(0)
        } else {
            0
        };
        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let mut got = 0u32;
            if InternetReadFile(req, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut got).is_err() {
                let _ = InternetCloseHandle(req);
                let _ = InternetCloseHandle(net);
                return Err("받는 중 끊겼습니다".into());
            }
            if got == 0 {
                break;
            }
            out.extend_from_slice(&buf[..got as usize]);
            on_progress(out.len() as u64, total);
        }
        let _ = InternetCloseHandle(req);
        let _ = InternetCloseHandle(net);
        Ok(out)
    }
}

/// JSON 에서 "키": "값" 꺼내기 (릴리스 정보에 필요한 만큼만)
fn json_str(s: &str, key: &str, from: usize) -> Option<(String, usize)> {
    let pat = format!("\"{key}\"");
    let i = s[from..].find(&pat)? + from + pat.len();
    let rest = &s[i..];
    let q = rest.find('"')?;
    let mut out = String::new();
    let mut chars = rest[q + 1..].char_indices();
    while let Some((k, c)) = chars.next() {
        match c {
            '"' => return Some((out, i + q + 1 + k + 1)),
            '\\' => match chars.next().map(|x| x.1) {
                Some('n') => out.push('\n'),
                Some('r') => {}
                Some('t') => out.push('\t'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).map(|x| x.1).collect();
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                Some(x) => out.push(x),
                None => break,
            },
            c => out.push(c),
        }
    }
    None
}

pub fn parse_latest(json: &str) -> Option<Latest> {
    let (tag, _) = json_str(json, "tag_name", 0)?;
    let notes = json_str(json, "body", 0).map(|x| x.0).unwrap_or_default();
    let mut url = None;
    let mut pos = 0;
    while let Some((u, p)) = json_str(json, "browser_download_url", pos) {
        pos = p;
        if u.to_lowercase().ends_with("_setup.exe") {
            url = Some(u);
            break;
        }
    }
    Some(Latest { version: tag.trim_start_matches('v').to_string(), url, notes })
}

/// a 가 b 보다 새 버전인지 (1.2.10 > 1.2.9)
pub fn newer(a: &str, b: &str) -> bool {
    let p = |s: &str| s.split(['.', '-']).map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    p(a) > p(b)
}

pub fn check() -> Result<Latest, String> {
    let body = http_get(API, |_, _| {})?;
    parse_latest(&String::from_utf8_lossy(&body)).ok_or_else(|| "최신 버전 정보를 읽을 수 없습니다".into())
}

/// 설치 파일을 임시 폴더에 받기
pub fn download(l: &Latest, progress: impl FnMut(u64, u64)) -> Result<std::path::PathBuf, String> {
    let url = l.url.clone().ok_or("설치 파일이 아직 올라오지 않았습니다")?;
    let data = http_get(&url, progress)?;
    if data.len() < 100_000 || &data[..2] != b"MZ" {
        return Err("받은 파일이 설치 파일이 아닙니다".into());
    }
    let path = std::env::temp_dir().join(format!("SIDFinder_{}_setup.exe", l.version));
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn open_releases_page() {
    let u = wide(RELEASES_PAGE);
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), PCWSTR(u.as_ptr()), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_and_compare() {
        let j = r#"{"tag_name":"v0.2.1","name":"SID Finder 0.2.1","body":"- 업데이트 확인\r\n- 고침","assets":[{"name":"x.zip","browser_download_url":"https://e/x.zip"},{"name":"SIDFinder_0.2.1_setup.exe","browser_download_url":"https://github.com/min2786/sidfinder/releases/download/v0.2.1/SIDFinder_0.2.1_setup.exe"}]}"#;
        let l = parse_latest(j).unwrap();
        assert_eq!(l.version, "0.2.1");
        assert!(l.url.unwrap().ends_with("SIDFinder_0.2.1_setup.exe"));
        assert!(l.notes.contains("업데이트 확인"));
        assert!(newer("0.2.10", "0.2.9"));
        assert!(!newer("0.2.1", "0.2.1"));
        assert!(newer("1.0.0", "0.9.9"));
    }
}
