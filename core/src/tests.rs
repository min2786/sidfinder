//! 색인 동작 테스트 (거래처·파일 이름은 예시)

use crate::index::{build_from_list, LinkHow, ManualLinks};
use crate::search::{search, Hit};

const H: i64 = 3_600_000;
const D: i64 = 24 * H;

fn t(day: i64, hour: i64) -> i64 {
    1_790_000_000_000 + day * D + hour * H
}

#[test]
fn tracks_and_latest() {
    let list = [
        ("거래처A/bio/003_261112.max", 160, t(0, 10)),
        ("거래처A/bio/003_261116.max", 160, t(4, 10)),
        ("거래처A/bio/003_261202.max", 40, t(20, 10)),
        ("거래처A/bio/003_261124.max", 39, t(21, 10)), // 수정 시각이 더 늦어도 날짜 기준
        ("거래처A/bio/002_ef_261201.max", 68, t(19, 10)),
        ("거래처A/bio/002_261130.max", 66, t(18, 10)),
        ("거래처A/bio/003_261124_test.max", 39, t(12, 10)),
    ];
    let ix = build_from_list("C:/work", &list, &ManualLinks::new());
    let t3 = ix.tracks.iter().find(|t| t.key == "003").unwrap();
    assert_eq!(t3.versions.len(), 4);
    assert_eq!(t3.latest().name, "003_261202.max");
    assert!(ix.tracks.iter().any(|t| t.key == "002_ef"));
    let test_track = ix.tracks.iter().find(|t| t.key == "003_test").unwrap();
    assert!(test_track.versions[0].warn.is_some());
    assert_eq!(ix.folders.len(), 1);
    assert_eq!(ix.folders[0].name, "bio");
}

#[test]
fn render_folder_is_sure_link() {
    let mut list = vec![("거래처A/bio/004_261203.max", 155, t(20, 9))];
    let frames: Vec<String> = (1..=10).filter(|n| *n != 6).map(|n| format!("거래처A/bio/render/004_261203/004_261203_{n:04}.png")).collect();
    for f in &frames {
        list.push((f.as_str(), 1, t(20, 12)));
    }
    let ix = build_from_list("C:/work", &list, &ManualLinks::new());
    let o = &ix.outputs[0];
    assert_eq!(o.sequences.len(), 1);
    let s = &o.sequences[0];
    assert_eq!((s.first, s.last, s.count), (1, 10, 9));
    assert_eq!(s.missing, vec![6]);
    assert_eq!(s.link.max.as_deref(), Some("거래처A/bio/004_261203.max"));
    assert!(matches!(s.link.how, LinkHow::Sure { .. }));
    assert_eq!(ix.tracks[0].outputs, vec![0]);
}

#[test]
fn image_only_revision_folder_guesses_source() {
    // 260408 폴더에서 작업, 260506 에 이미지만 담은 수정 폴더
    let list = [
        ("거래처B/260408_제품수정/제품_260410.max", 250, t(2, 18)),
        ("거래처B/260408_제품수정/01.png", 3, t(2, 19)),
        ("거래처B/240126/240126.max", 300, t(-800, 10)),
        ("거래처B/260506_제품색상수정/asd.png", 3, t(5, 15)),
        ("거래처B/260506_제품색상수정/aaa.png", 3, t(5, 16)),
    ];
    let ix = build_from_list("C:/work", &list, &ManualLinks::new());
    let rev = ix.outputs.iter().find(|o| o.dir.ends_with("색상수정")).unwrap();
    assert_eq!(rev.stills.len(), 2);
    for s in &rev.stills {
        assert_eq!(s.link.max.as_deref(), Some("거래처B/260408_제품수정/제품_260410.max"), "{}", s.name);
        assert!(matches!(s.link.how, LinkHow::Guess { .. }));
    }
    let same = ix.outputs.iter().find(|o| o.dir.ends_with("260408_제품수정")).unwrap();
    match &same.stills[0].link.how {
        LinkHow::Guess { score, reasons } => {
            assert!(*score >= 60, "{score}");
            assert!(reasons.iter().any(|r| r == "같은 폴더"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn manual_link_wins() {
    let list = [
        ("거래처B/a/x_260101.max", 1, t(0, 0)),
        ("거래처B/a/y_260101.max", 1, t(0, 1)),
        ("거래처B/b/zzz.png", 1, t(0, 2)),
    ];
    let mut m = ManualLinks::new();
    m.insert("거래처B/b/zzz.png".into(), "거래처B/a/x_260101.max".into());
    let ix = build_from_list("C:/work", &list, &m);
    let s = &ix.outputs[0].stills[0];
    assert_eq!(s.link.max.as_deref(), Some("거래처B/a/x_260101.max"));
    assert!(matches!(s.link.how, LinkHow::Sure { .. }));
}

#[test]
fn received_and_archives() {
    let list = [("거래처C/261204/FACE_26-12-01.stp", 67, t(0, 0)), ("거래처C/261204/전달.zip", 19, t(0, 1))];
    let ix = build_from_list("C:/work", &list, &ManualLinks::new());
    assert_eq!(ix.folders[0].received.len(), 1);
    assert_eq!(ix.folders[0].archives.len(), 1);
    assert_eq!(ix.folders[0].date, Some(261204));
}

#[test]
fn search_finds_latest_first() {
    let list = [
        ("거래처B/260408_제품수정/제품_260410.max", 250, t(2, 0)),
        ("거래처B/260408_제품수정/제품.max", 3000, t(0, 0)),
        ("거래처B/250801/제품이미지용_250730.max", 514, t(-200, 0)),
        ("거래처B/250801/제품이미지용_250829.max", 514, t(-170, 0)),
        ("거래처A/bio/001_261123.max", 65, t(3, 0)),
    ];
    let ix = build_from_list("C:/work", &list, &ManualLinks::new());
    let hits = search(&ix, "제품", None, 50);
    assert!(hits.len() >= 4);
    match &hits[0] {
        Hit::File { name, latest, .. } => {
            assert!(*latest);
            assert_eq!(name, "제품_260410.max");
        }
        h => panic!("{h:?}"),
    }
    assert!(search(&ix, "BIO 001", None, 10).iter().any(|h| matches!(h, Hit::File { name, .. } if name == "001_261123.max")));
    assert!(search(&ix, "제품", Some("거래처A"), 10).is_empty());
}

#[test]
fn skip_rules() {
    let cfg = crate::ScanConfig::new("C:/work");
    for n in ["hdri", "IES", "001_261021.max_Phoenix_frames", "Adobe After Effects Auto-Save", "total_260424.fbm", "clean-logo-2025-12-16-03-56-49-utc", "uploads_files_3247279_Server.fbm", "map"] {
        assert!(cfg.skips(n), "{n}");
    }
    for n in ["render", "260408_제품수정", "bio", "ae", "3d"] {
        assert!(!cfg.skips(n), "{n}");
    }
}

#[test]
fn origin_file_paths() {
    use crate::index::origin_to_rel;
    use std::path::Path;
    let root = Path::new("C:\\Users\\me\\Desktop\\work");
    assert_eq!(origin_to_rel(root, "C:\\Users\\me\\Desktop\\work\\거래처A\\bio\\003_261202.max\r\n").as_deref(), Some("거래처A/bio/003_261202.max"));
    assert_eq!(origin_to_rel(root, "D:\\other\\a.max"), None);
}

/// 실제 폴더 목록(JSON)으로 확인: SIDFINDER_LISTING=경로 cargo test -- --ignored real_listing --nocapture
#[test]
#[ignore]
fn real_listing() {
    let p = std::env::var("SIDFINDER_LISTING").expect("SIDFINDER_LISTING");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let cfg = crate::ScanConfig::new("C:/work");
    let list: Vec<(String, u64, i64)> = v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["type"] == "file")
        .map(|e| (e["name"].as_str().unwrap().to_string(), e["size"].as_u64().unwrap_or(0), e["mtimeMs"].as_f64().unwrap_or(0.0) as i64))
        .filter(|(n, _, _)| n.split('/').rev().skip(1).all(|seg| !cfg.skips(seg)))
        .collect();
    let refs: Vec<(&str, u64, i64)> = list.iter().map(|(a, b, c)| (a.as_str(), *b, *c)).collect();
    let ix = build_from_list("C:/work", &refs, &ManualLinks::new());
    println!("{}", serde_json::to_string(&ix).unwrap());
}

#[test]
fn reference_images_are_not_outputs() {
    use crate::index::is_reference;
    assert!(is_reference("KakaoTalk_20251224_131544617.jpg"));
    assert!(is_reference("2024-11-12 15 21 32.png"));
    assert!(!is_reference("01.png"));
    let list = [("거래처A/도면/KakaoTalk_20251224_1.jpg", 1, t(0, 0)), ("거래처A/도면/01.png", 1, t(0, 0))];
    let ix = build_from_list("C:/work", &list, &ManualLinks::new());
    assert_eq!(ix.folders[0].references.len(), 1);
    assert_eq!(ix.outputs[0].stills.len(), 1);
}

#[test]
fn ymd_epoch() {
    // 2026-01-01 00:00 KST = 2025-12-31 15:00 UTC
    assert_eq!(crate::index::ymd_to_ms(260101), 1_767_225_600_000 - 9 * H);
}

#[test]
fn file_saved_after_images_still_matches_by_name_date() {
    // 001_260921.max 를 9/21 에 만들고 이미지를 9/22 에 저장, .max 는 10/22 까지 계속 저장
    let base = crate::index::ymd_to_ms(260921);
    let list = [
        ("거래처D/260417/001_260921.max", 1500, base + 31 * D),
        ("거래처D/260417/001_260715.max", 1500, base - 60 * D),
        ("거래처D/260921/01.png", 3, base + D + 5 * H),
    ];
    let ix = build_from_list("C:/work", &list, &ManualLinks::new());
    let s = &ix.outputs[0].stills[0];
    assert_eq!(s.link.max.as_deref(), Some("거래처D/260417/001_260921.max"), "{:?}", s.link);
}

#[test]
fn copy_is_never_latest() {
    let list = [("거래처A/bio/001_261123 - Copy.max", 7, t(5, 0)), ("거래처A/bio/001_261123.max", 65, t(3, 0))];
    let ix = build_from_list("C:/work", &list, &ManualLinks::new());
    assert_eq!(ix.tracks[0].latest().name, "001_261123.max");
}

#[test]
fn windows_numbered_sequence() {
    let names: Vec<String> = (1..=8).map(|n| format!("거래처A/r/new ({n}).png")).collect();
    let list: Vec<(&str, u64, i64)> = names.iter().map(|n| (n.as_str(), 1u64, t(0, 0))).collect();
    let ix = build_from_list("C:/work", &list, &ManualLinks::new());
    assert_eq!(ix.outputs[0].sequences.len(), 1);
    assert_eq!(ix.outputs[0].sequences[0].count, 8);
}
