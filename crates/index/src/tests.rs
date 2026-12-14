use crate::query::{parse, Filter, Options};
use crate::search::{search, SortKey};
use crate::seq;
use crate::store::{Index, RawRecord};

const NOW: u64 = 134_100_000_000_000_000; // 2025년 무렵

fn rec(frn: u64, parent: u64, name: &str, dir: bool, size: u64) -> RawRecord {
    RawRecord { frn, parent_frn: parent, name: name.into(), dir, hidden: false, system: false, size, mtime: NOW - frn * 1000 }
}

fn sample() -> Index {
    let mut ix = Index::new();
    let v = ix.add_volume("C:");
    let mut r = vec![
        rec(100, 5, "work", true, 0),
        rec(101, 100, "규원테크", true, 0),
        rec(102, 101, "bio", true, 0),
        rec(103, 102, "003_261202.max", false, 40 << 20),
        rec(104, 102, "render", true, 0),
        rec(105, 104, "003_261202", true, 0),
        rec(106, 100, "momos", true, 0),
        rec(107, 106, "노빌리티_260410.max", false, 250 << 20),
        rec(108, 106, "01.png", false, 3 << 20),
        rec(109, 106, "Readme.TXT", false, 100),
    ];
    for n in 0..120u64 {
        if (61..=63).contains(&n) {
            continue;
        }
        r.push(rec(1000 + n, 105, &format!("003_261202_{n:04}.png"), false, 10 << 20));
    }
    for n in 1..=8u64 {
        r.push(rec(2000 + n, 106, &format!("new ({n}).png"), false, 1 << 20));
    }
    ix.bulk_load(v, &r);
    ix.finish();
    ix
}

fn q(ix: &mut Index, s: &str, f: Filter, group: bool) -> Vec<String> {
    let qq = parse(s, f, Options::default(), NOW, 540);
    let r = search(ix, &qq, SortKey::Name, false, group);
    r.rows
        .iter()
        .map(|&id| {
            let e = ix.entries[id as usize];
            if group && e.seq != crate::NONE {
                seq::display_name(ix, e.seq)
            } else {
                ix.name(id).to_string()
            }
        })
        .collect()
}

#[test]
fn paths() {
    let ix = sample();
    let id = ix.id_of(0, 103);
    assert_eq!(ix.path(id), "C:\\work\\규원테크\\bio\\003_261202.max");
    assert_eq!(ix.dir_path(id), "C:\\work\\규원테크\\bio");
    assert_eq!(ix.path(ix.vols[0].root), "C:\\");
    assert_eq!(ix.dir_path(ix.id_of(0, 100)), "C:\\");
}

#[test]
fn sequences_group() {
    let mut ix = sample();
    assert_eq!(ix.seqs.len(), 2);
    let all = q(&mut ix, "png", Filter::All, false);
    assert_eq!(all.len(), 117 + 8 + 1);
    let g = q(&mut ix, "png", Filter::All, true);
    assert!(g.contains(&"003_261202_[0000-0119].png".to_string()), "{g:?}");
    assert!(g.contains(&"new ([1-8]).png".to_string()), "{g:?}");
    assert!(g.contains(&"01.png".to_string()));
    assert_eq!(g.len(), 3);
    let s = ix.seqs.iter().find(|s| s.digits == 4).unwrap();
    assert_eq!((s.first, s.last, s.count, s.missing), (0, 119, 117, 3));
    let sid = ix.entries[s.rep as usize].seq;
    assert_eq!(seq::missing_list(&ix, sid, 10), vec![61, 62, 63]);
    assert_eq!(seq::frame_name(&ix, sid, 7), "003_261202_0007.png");
}

#[test]
fn filters_and_syntax() {
    let mut ix = sample();
    assert_eq!(q(&mut ix, "", Filter::Max, false), vec!["003_261202.max", "노빌리티_260410.max"]);
    assert_eq!(q(&mut ix, "노빌리티", Filter::All, false), vec!["노빌리티_260410.max"]);
    assert_eq!(q(&mut ix, "readme", Filter::All, false), vec!["Readme.TXT"]);
    assert_eq!(q(&mut ix, "ext:txt;max size:>100mb", Filter::All, false), vec!["노빌리티_260410.max"]);
    assert_eq!(q(&mut ix, "규원테크\\ max", Filter::All, false), vec!["003_261202.max"]);
    assert_eq!(q(&mut ix, "*.max", Filter::All, false).len(), 2);
    assert_eq!(q(&mut ix, "0?.png", Filter::All, false), vec!["01.png"]);
    assert_eq!(q(&mut ix, "max|txt !노빌", Filter::All, false), vec!["003_261202.max", "Readme.TXT"]);
    assert_eq!(q(&mut ix, "bio", Filter::Folder, false), vec!["bio"]);
    assert!(q(&mut ix, "folder: work", Filter::All, false).contains(&"work".to_string()));
    // 대소문자 구분
    let qq = parse("readme", Filter::All, Options { case: true, ..Default::default() }, NOW, 540);
    assert!(search(&mut ix, &qq, SortKey::Name, false, false).rows.is_empty());
    // 전체 단어 일치
    let qq = parse("261202", Filter::Max, Options { whole_word: true, ..Default::default() }, NOW, 540);
    assert_eq!(search(&mut ix, &qq, SortKey::Name, false, false).rows.len(), 1);
    // 정규식
    let qq = parse(r"^\d{3}_\d{6}\.max$", Filter::All, Options { regex: true, ..Default::default() }, NOW, 540);
    assert_eq!(search(&mut ix, &qq, SortKey::Name, false, false).rows.len(), 1);
}

#[test]
fn sorting() {
    let mut ix = sample();
    let qq = parse("", Filter::Max, Options::default(), NOW, 540);
    let r = search(&mut ix, &qq, SortKey::Size, true, false);
    assert_eq!(ix.name(r.rows[0]), "노빌리티_260410.max");
    let r = search(&mut ix, &qq, SortKey::Path, false, false);
    assert_eq!(ix.name(r.rows[0]), "노빌리티_260410.max"); // C:\work\momos < C:\work\규원테크
}

#[test]
fn live_changes() {
    let mut ix = sample();
    ix.upsert(0, &rec(3000, 106, "zz_new.max", false, 5));
    assert_eq!(q(&mut ix, "zz_new", Filter::All, false), vec!["zz_new.max"]);
    ix.rename(0, 3000, 102, "aa_renamed.max");
    assert_eq!(q(&mut ix, "zz_new", Filter::All, false).len(), 0);
    let id = ix.id_of(0, 3000);
    assert_eq!(ix.dir_path(id), "C:\\work\\규원테크\\bio");
    assert_eq!(ix.by_name.windows(2).filter(|w| ix.lower_name(w[0]) > ix.lower_name(w[1])).count(), 0);
    ix.remove(0, 3000);
    assert!(q(&mut ix, "aa_renamed", Filter::All, false).is_empty());
    // 새 프레임 → 묶음 다시 계산
    ix.upsert(0, &rec(1061, 105, "003_261202_0061.png", false, 10 << 20));
    assert!(ix.refresh_if_dirty());
    let s = ix.seqs.iter().find(|s| s.digits == 4).unwrap();
    assert_eq!((s.count, s.missing), (118, 2));
}

#[test]
fn save_load() {
    let mut ix = sample();
    ix.rename(0, 109, 106, "readme2.txt");
    let mut buf = vec![];
    ix.save(&mut buf).unwrap();
    let mut ix2 = Index::load(&mut buf.as_slice()).unwrap();
    assert_eq!(q(&mut ix2, "readme2", Filter::All, false), vec!["readme2.txt"]);
    assert_eq!(ix2.seqs.len(), 2);
    assert!(Index::load(&mut &buf[..100]).is_err());
}

#[test]
fn dates() {
    use crate::query::{civil, days_from_civil, parse_date};
    let d = days_from_civil(2026, 12, 11);
    assert_eq!(civil(d), (2026, 12, 11));
    let now = d * 864_000_000_000 + 3 * 36_000_000_000; // 2026-12-11 03:00 UTC = 12:00 KST
    let (a, b) = parse_date("today", now, 540).unwrap();
    assert_eq!(b - a, 864_000_000_000);
    assert!(a <= now && now < b);
    assert!(parse_date("2026-12-01..2026-12-11", now, 540).is_some());
    assert!(parse_date("261211", now, 540).is_some());
}

/// 100만 개 벤치마크: cargo test --release -p sidfinder-index bench -- --ignored --nocapture
#[test]
#[ignore]
fn bench_million() {
    let words = ["render", "scene", "final", "model", "texture", "노빌리티", "규원테크", "project", "backup", "image", "cam", "light", "축분", "bio", "city"];
    let exts = ["png", "max", "jpg", "txt", "exr", "dll", "psd", "mp4", "aep", "stp"];
    let mut recs = Vec::with_capacity(1_000_000);
    let mut seed = 12345u64;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let dirs = 60_000u64;
    for d in 0..dirs {
        let parent = if d < 100 { 5 } else { 100 + rnd() % d };
        recs.push(rec(100 + d, parent, &format!("{}_{}", words[(rnd() % 15) as usize], d), true, 0));
    }
    let mut frn = 100 + dirs;
    while recs.len() < 1_000_000 {
        let dir = 100 + rnd() % dirs;
        if rnd() % 50 == 0 {
            // 렌더 시퀀스 200장
            for n in 0..200 {
                recs.push(rec(frn, dir, &format!("shot_{dir}_{n:04}.png"), false, 8 << 20));
                frn += 1;
            }
        } else {
            let w = words[(rnd() % 15) as usize];
            let x = exts[(rnd() % 10) as usize];
            recs.push(rec(frn, dir, &format!("{w}_{}_{}.{x}", rnd() % 100000, frn), false, rnd() % (100 << 20)));
            frn += 1;
        }
    }
    let t = std::time::Instant::now();
    let mut ix = Index::new();
    let v = ix.add_volume("C:");
    ix.bulk_load(v, &recs);
    ix.finish();
    println!("적재+정렬+시퀀스: {:?}, 항목 {}, 메모리 {} MB, 시퀀스 {}", t.elapsed(), ix.entries.len(), ix.memory_bytes() >> 20, ix.seqs.len());
    for (s, f, g) in [("render", Filter::All, false), ("png", Filter::Picture, false), ("png", Filter::Picture, true), ("노빌리티 max", Filter::All, false), ("a", Filter::All, false), ("", Filter::All, false), ("bio\\ png", Filter::All, true), ("*.max", Filter::All, false)] {
        let qq = parse(s, f, Options::default(), NOW, 540);
        let r = search(&mut ix, &qq, SortKey::Name, false, g);
        println!("검색 {:>14} {:?} 묶기={}: {:>8}개 → 줄 {:>8}, {:.1} ms", format!("{s:?}"), f, g, r.matched, r.rows.len(), r.micros as f64 / 1000.0);
    }
    let qq = parse("png", Filter::All, Options::default(), NOW, 540);
    let r = search(&mut ix, &qq, SortKey::Size, true, true);
    println!("크기순 정렬 png: {:.1} ms", r.micros as f64 / 1000.0);
    let t = std::time::Instant::now();
    let mut buf = vec![];
    ix.save(&mut buf).unwrap();
    let ts = t.elapsed();
    let t = std::time::Instant::now();
    let _ = Index::load(&mut buf.as_slice()).unwrap();
    println!("저장 {:?} ({} MB), 불러오기 {:?}", ts, buf.len() >> 20, t.elapsed());
    let t = std::time::Instant::now();
    for i in 0..1000u64 {
        ix.upsert(0, &rec(5_000_000 + i, 150, &format!("live_{i}.png"), false, 1));
    }
    println!("실시간 추가 1000개: {:?}", t.elapsed());
}

#[test]
fn folder_scope_from_explorer() {
    // 탐색기 오른쪽 버튼 → `"C:\폴더\" ` (공백 있는 폴더 포함)
    let mut ix = sample();
    let r = q(&mut ix, "\"C:\\work\\momos\\\" ", Filter::ALL[0], false);
    assert!(r.contains(&"Readme.TXT".to_string()), "{r:?}");
    assert!(!r.iter().any(|n| n.ends_with(".max") && n.starts_with("003")), "{r:?}");
    // 이어서 친 글자로 좁히기
    let r = q(&mut ix, "\"C:\\work\\momos\\\" new", Filter::ALL[0], false);
    assert_eq!(r.len(), 8, "{r:?}");
    let r = q(&mut ix, "\"C:\\work\\momos\\\" new (3)", Filter::ALL[0], false);
    assert_eq!(r, vec!["new (3).png".to_string()]);
}

/// 느리지만 확실한 기준: 항목마다 전체 경로를 만들어 비교
fn naive(ix: &Index, q: &str, case: bool) -> Vec<u32> {
    let parsed = parse(q, Filter::All, Options { case, ..Default::default() }, NOW, 540);
    let mut out = vec![];
    let mut buf = Vec::new();
    for &id in &ix.by_name {
        let e = &ix.entries[id as usize];
        if e.parent == crate::store::NONE {
            continue;
        }
        if case {
            buf.clear();
            buf.extend_from_slice(ix.path(id).as_bytes());
        } else {
            ix.lower_path_into(id, &mut buf);
        }
        let name: Vec<u8> = if case { ix.name(id).as_bytes().to_vec() } else { ix.lower_name(id).to_vec() };
        let ok = parsed.terms.iter().all(|t| t.alts.iter().any(|a| a.m.is_match(if a.path { &buf } else { &name })) != t.neg);
        if ok {
            out.push(id);
        }
    }
    out
}

#[test]
fn fast_search_matches_naive() {
    // 간단한 난수로 폴더 트리 만들기
    let mut seed = 12345u64;
    let mut rnd = |m: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % m
    };
    let parts = ["Work", "render", "ab", "bc", "Max", "규원", "a.b", "log", "x"];
    let mut ix = Index::new();
    let v = ix.add_volume("C:");
    let mut recs = vec![];
    let mut dirs = vec![5u64];
    for frn in 100..6000u64 {
        let p = dirs[rnd(dirs.len() as u64) as usize];
        let dir = rnd(4) == 0;
        let name = format!("{}{}{}", parts[rnd(9) as usize], parts[rnd(9) as usize], if dir { String::new() } else { [".png", ".log", ".max", ""][rnd(4) as usize].to_string() });
        recs.push(rec(frn, p, &name, dir, rnd(1000)));
        if dir {
            dirs.push(frn);
        }
    }
    ix.bulk_load(v, &recs);
    ix.finish();
    let qs = ["ab\\", "\\bc", "b\\r", "work\\render", "rk\\ab", "*.log", "ab*", "*x", "a?b", "*b*c*", "!ab\\ x", "path:규원 png", "c:\\work", "x\\x", "ab\\|bc\\ log"];
    let check = |ix: &mut Index| {
        for q in qs {
            for case in [false, true] {
                let parsed = parse(q, Filter::All, Options { case, ..Default::default() }, NOW, 540);
                let fast = search(ix, &parsed, SortKey::Name, false, false).rows;
                assert_eq!(fast, naive(ix, q, case), "query {q} case {case}");
            }
        }
    };
    check(&mut ix);
    // 폴더 이름 바꾸기 / 옮기기 / 새 폴더 → 캐시가 맞게 바뀌는지
    ix.rename(v, dirs[3], dirs[5], "zz Work");
    check(&mut ix);
    ix.upsert(v, &rec(9000, dirs[2], "newdir ab", true, 0));
    ix.upsert(v, &rec(9001, 9000, "inside bc.log", false, 1));
    ix.upsert(v, &rec(9002, dirs[1], "late x.log", false, 1));
    check(&mut ix);
    ix.remove(v, dirs[4]);
    check(&mut ix);
}

#[test]
fn batch_and_path_sort_match_simple() {
    let mut seed = 777u64;
    let mut rnd = |m: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % m
    };
    let mut make = || {
        let mut ix = Index::new();
        let v = ix.add_volume("C:");
        let mut recs = vec![];
        let mut dirs = vec![5u64];
        for frn in 100..3000u64 {
            let p = dirs[(frn as usize * 7919) % dirs.len()];
            let dir = frn % 5 == 0;
            recs.push(rec(frn, p, &format!("n{}_{}", (frn * 31) % 97, frn % 13), dir, frn % 50));
            if dir {
                dirs.push(frn);
            }
        }
        ix.bulk_load(v, &recs);
        ix.finish();
        (ix, v, dirs)
    };
    let (mut a, v, dirs) = make();
    let (mut b, _, _) = make();
    // 같은 변경을 a 는 하나씩, b 는 묶어서
    let mut ops = vec![];
    for k in 0..400u64 {
        let frn = 100 + rnd(3200);
        match rnd(4) {
            0 => ops.push((0, frn, dirs[rnd(dirs.len() as u64) as usize], format!("new{}", rnd(50)))),
            1 => ops.push((1, frn, 0, String::new())),
            // 폴더를 자기 아래로 옮기는 일은 실제 디스크에선 없으므로 파일만 옮김
            _ if frn % 5 != 0 => ops.push((2, frn, dirs[rnd(dirs.len() as u64) as usize], format!("ren{}_{k}", rnd(30)))),
            _ => ops.push((2, frn, 5, format!("dren{}_{k}", rnd(30)))),
        }
    }
    b.begin_batch();
    for (kind, frn, p, name) in &ops {
        for ix in [&mut a, &mut b] {
            match kind {
                0 => {
                    ix.upsert(v, &rec(*frn + 10_000, *p, name, false, 1));
                }
                1 => ix.remove(v, *frn),
                _ => ix.rename(v, *frn, *p, name),
            }
        }
    }
    b.end_batch();
    assert_eq!(a.by_name, b.by_name);
    // 경로순: (부모 경로, 이름순) 과 같아야 함
    let parsed = parse("", Filter::All, Options::default(), NOW, 540);
    let r = search(&mut a, &parsed, SortKey::Path, false, false).rows;
    let mut expect: Vec<(Vec<u8>, usize, u32)> = vec![];
    let mut buf = vec![];
    let names = search(&mut a, &parsed, SortKey::Name, false, false).rows;
    for (i, &id) in names.iter().enumerate() {
        a.lower_path_into(a.entries[id as usize].parent, &mut buf);
        expect.push((buf.clone(), i, id));
    }
    expect.sort();
    assert_eq!(r, expect.into_iter().map(|x| x.2).collect::<Vec<_>>());
    // 크기순: 같은 크기면 이름순 유지
    let r = search(&mut a, &parsed, SortKey::Size, false, false).rows;
    let mut e2: Vec<(u64, usize, u32)> = names.iter().enumerate().map(|(i, &id)| (a.entries[id as usize].size, i, id)).collect();
    e2.sort();
    assert_eq!(r, e2.into_iter().map(|x| x.2).collect::<Vec<_>>());
}

#[test]
fn windows_system_area_hidden() {
    let mut ix = Index::new();
    let v = ix.add_volume("C:");
    // $Extend(11) 아래 $Deleted(40), 그 안의 지운 파일들 / 부모를 모르는 것 / 보통 파일
    let recs = vec![
        rec(40, 11, "$Deleted", true, 0),
        rec(41, 40, "000200000016730E3643D362", false, 0),
        rec(42, 40, "00080000000947DF0E907ADE", false, 0),
        rec(43, 999_999, "orphan_in_system", false, 0),
        rec(44, 9, "$Repair", false, 0),
        rec(100, 5, "work", true, 0),
        rec(101, 100, "a.max", false, 10),
    ];
    ix.bulk_load(v, &recs);
    ix.finish();
    let all = |ix: &mut Index| q(ix, "", Filter::ALL[0], false);
    assert_eq!(all(&mut ix), vec!["a.max".to_string(), "work".to_string()]);
    assert_eq!(ix.alive_count, 3); // 뿌리 C: + 2개
    // 실시간: 지운 파일이 $Deleted 로 옮겨짐 → 안 보임, 그 안에 새로 생김 → 안 보임
    ix.rename(v, 101, 40, "00090000000AAAAAAAAAAAAA");
    ix.upsert(v, &rec(45, 40, "000A0000000BBBBBBBBBBBBB", false, 0));
    assert_eq!(all(&mut ix), vec!["work".to_string()]);
    // 다시 보통 폴더로 나오면 보임
    ix.rename(v, 101, 100, "b.max");
    assert_eq!(all(&mut ix), vec!["b.max".to_string(), "work".to_string()]);
    // 묶음 중에도 같게
    ix.begin_batch();
    ix.rename(v, 101, 40, "000C0000000CCCCCCCCCCCCC");
    ix.upsert(v, &rec(102, 100, "c.max", false, 1));
    ix.end_batch();
    assert_eq!(all(&mut ix), vec!["c.max".to_string(), "work".to_string()]);
}

#[test]
fn new_folders_keep_path_sort_right() {
    let mut ix = Index::new();
    let v = ix.add_volume("C:");
    let mut recs = vec![];
    for i in 0..200u64 {
        let dir = i % 4 == 0;
        let parent = if i < 4 { 5 } else { 100 + (i / 4) * 4 - 4 };
        recs.push(rec(100 + i, parent, &format!("{}_{}", ["m", "b", "z", "a"][(i % 4) as usize], i), dir, i));
    }
    ix.bulk_load(v, &recs);
    ix.finish();
    let parsed = parse("", Filter::All, Options::default(), NOW, 540);
    let check = |ix: &mut Index| {
        let r = search(ix, &parsed, SortKey::Path, false, false).rows;
        let names = search(ix, &parsed, SortKey::Name, false, false).rows;
        let mut buf = vec![];
        let mut e: Vec<(Vec<u8>, usize, u32)> = vec![];
        for (i, &id) in names.iter().enumerate() {
            ix.lower_path_into(ix.entries[id as usize].parent, &mut buf);
            e.push((buf.clone(), i, id));
        }
        e.sort();
        assert_eq!(r, e.into_iter().map(|x| x.2).collect::<Vec<_>>());
    };
    check(&mut ix);
    // 경로표가 만들어진 뒤 새 폴더가 여기저기 생기고 그 안에 파일
    for k in 0..30u64 {
        let parent = if k % 3 == 0 { 5 } else { 100 + (k % 12) * 4 };
        ix.upsert(v, &rec(5000 + k, parent, &format!("{}new{k}", ["c", "y", "a0"][(k % 3) as usize]), true, 0));
        ix.upsert(v, &rec(6000 + k, 5000 + k, &format!("f{k}.png"), false, 1));
        if k % 7 == 0 {
            check(&mut ix);
        }
    }
    assert!(ix.dirp.is_some(), "경로표를 버리지 않고 덧붙였어야 함");
    check(&mut ix);
}
