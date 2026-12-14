# SID Finder

Everything 방식의 윈도우 파일 찾기 + **렌더 시퀀스 묶기**.
드라이브의 파일 목록(MFT)을 직접 읽어 수백만 개 파일을 글자 칠 때마다 바로 찾고,
같은 폴더의 연속 번호 이미지(`003_261202_0000.png` … `0119.png`)는 한 줄로 묶어 보여줍니다.

- 설치: [Releases](../../releases) 의 `SIDFinder_x.y.z_setup.exe` (관리자 권한 한 번 — 색인 서비스 등록)
- 서명되지 않은 프로그램이라 "Windows의 PC 보호" 창이 뜨면 **추가 정보 → 실행**
- 화면 시안: https://claude.ai/artifact/4KqDLeATi5iG6fLm1yNjuR

## 쓰는 법

| 동작 | 방법 |
|---|---|
| 어디서든 열기 | `Ctrl+Alt+F` (트레이에 상주, 창을 닫아도 트레이로) |
| 검색 | 글자 치면 바로. 띄어쓰기 = 그리고, `a\|b` = 또는, `!a` = 제외, `*` `?` |
| 문법 | `ext:png;exr` · `size:>1gb` · `dm:오늘` `dm:이번주` `dm:2026-12-01..2026-12-11` · `file:` `folder:` · `규원테크\ render` (경로) |
| 검색 메뉴 | 대소문자 구분 `Ctrl+I`, 전체 단어 `Ctrl+B`, 전체 경로 `Ctrl+U`, 정규식 `Ctrl+R`, 필터 |
| 필터 아이콘 | 전부 · 음악 · 압축 · 문서 · 실행 · 폴더 · 사진 · 비디오 · 3ds Max · After Effects · 설계 파일 |
| 시퀀스 묶기 | `Ctrl+G` — `003_261202_[0000-0119].png (117장, 빠짐 3)` |
| 보기 | 매우 큰 `Ctrl+Shift+1` · 큰 `2` · 중간 `3` · 자세히 `6`, **Ctrl+휠로 10단계** (가장 작으면 자세히, 자세히도 작은 섬네일) |
| 미리보기 | 시퀀스를 고르면 오른쪽에 — 프레임 막대로 넘겨 보기, 재생, 빠진 프레임 목록 (`Alt+P` 로 끄기) |
| 업데이트 | 파일 › **업데이트 확인** — 새 버전이 있으면 알려주고, 설치할지는 직접 고름 (하루 한 번 조용히 확인해 상태 표시줄에만 알림) |
| 폴더 | 기본은 **파일만** 보임 — 보기 › 폴더도 표시 (검색 › 폴더 필터·`folder:` 는 그대로 폴더) |
| 탐색기에서 | 폴더 빈 곳·폴더·드라이브 오른쪽 버튼 › **SID Finder 검색...** → 그 폴더 아래만 찾기 (Windows 11은 "더 많은 옵션 표시" 안) |
| 로그 | 파일 › **로그 폴더 열기** — 프로그램 `%LOCALAPPDATA%\SID Finder\logs`, 서비스 `%ProgramData%\SID Finder\logs` (날짜별, 7일 보관) |
| 열기 | `Enter`/더블클릭 열기, `Ctrl+Enter` 포함 폴더, 자세히 보기의 **경로 열 더블클릭 = 그 폴더 열기**, `Ctrl+Shift+C` 경로 복사, `Ctrl+S` 결과 CSV |

## 구조

```
crates/index   색인·검색 엔진 — 항목당 약 90바이트, 이름순 유지, 병렬 검색, 시퀀스 묶기, 저장·불러오기
crates/ntfs    MFT 레코드 해석(픽스업·표준정보·파일이름·데이터), 볼륨 읽기, USN 변경 기록, 파이프 형식
crates/svc     SIDFinderIndex 서비스 (LocalSystem) — MFT·USN 을 일반 권한 프로그램에 전달
crates/app     sidfinder.exe — 윈도우 기본 컨트롤 화면, 가상 목록, 셸 섬네일, 트레이
crates/sidcore 1단계 이름 규칙·원본 연결 (다음 버전에서 연결 예정)
installer/     NSIS 설치 스크립트
```

- 관리자 권한은 서비스만, 화면 프로그램은 일반 권한
- 서비스가 없고 관리자도 아니면 사용자 폴더만 색인하다가, 서비스가 켜지면 자동으로 전체 드라이브로 전환
- 색인은 `%LOCALAPPDATA%\SID Finder\index.db` 에 저장 → 다음 실행 때 바로 뜨고 USN 으로 따라잡음

## 측정 (GitHub 윈도우 빌드 서버)

| 항목 | 결과 |
|---|---|
| 가상 100만 개: 적재+정렬+시퀀스 | 0.32초, 메모리 82MB |
| 검색 (100만 개) | 7~52ms |
| 시퀀스 묶기 "png" | 77만 장 → 4.3만 줄, 32ms |
| 저장 / 불러오기 | 0.04초 / 0.14초 |
| 실제 C: (136만 개) MFT 읽기 | 11~14초 (빌드 서버의 느린 네트워크 디스크 기준 — SSD 에서는 훨씬 빠름), 메모리 126MB |

## 개발

```
cargo test -p sidfinder-index -p sidfinder-ntfs
cargo test --release -p sidfinder-index bench -- --ignored --nocapture   # 100만 개 벤치마크
sidfinder-svc.exe bench C                                                 # 실제 드라이브 (관리자)
```

`main` 에 올리면 GitHub Actions 가 테스트 → 빌드 → 설치 → 화면 캡처까지 하고, 커밋 메시지에 `[release]` 가 있으면 Cargo 버전으로 Releases 에 올립니다.
