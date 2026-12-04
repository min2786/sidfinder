# SID Finder

3D 작업 파일(.max · .aep)과 출력 이미지를 거래처·작업 폴더·씬 단위로 찾아 주는 윈도우 프로그램.
파일은 **읽기만** 하고 옮기거나 바꾸지 않습니다.

- UI 시안: https://claude.ai/artifact/Pbp5USynM5BYvCdLYSZENc
- 설치: [Releases](../../releases) 에서 `SID Finder_x.y.z_x64-setup.exe`

## 하는 일 (1단계)

| 기능 | 내용 |
|---|---|
| 스캔 | 작업 폴더(기본 `바탕화면\work`)를 시작할 때와 10분마다 읽음. 거래처 = 첫 단계 폴더 |
| 씬·최신 버전 | `001_설명_261101.max` → 씬 001, 같은 이름끼리 묶고 날짜가 늦은 것이 최신. `001_01_…` 은 하위 항목 |
| 이름 확인 | `a.max`, `test`, `- Copy`, 잘못된 날짜(`242313`)는 "이름 확인"으로 표시, 최신으로 치지 않음 |
| 출력 ↔ 원본 | ① 직접 확인한 연결 ② 출력 폴더의 `_원본.txt` ③ 출력 폴더 이름 = .max 이름 (렌더 모니터 규칙 `render\파일이름\`) ④ 그 밖에는 저장 시각·이름 속 날짜·폴더 위치로 **추정**하고 % 로 표시 |
| 받은 자료 | stp/step 등 설계 파일, 카톡 사진·화면 캡처(참고 이미지), 압축 파일을 따로 보여줌 |
| 검색 | 메인 검색창, 어디서든 `Ctrl+Alt+F` 빠른 검색 (Enter Max로 열기, Ctrl+Enter 폴더, Shift+Enter 앱에서 보기) |
| 출력 보기 | 시퀀스: 프레임 막대·빠진 프레임 / 낱장: 이미지마다 원본 연결 상태, "연결 맞음"·"다른 .max 선택" |

건너뛰는 폴더: hdri · IES · map/Textures · `*_Phoenix_frames` · tyFlow 캐시 · AE 자동저장 · 내려받은 템플릿(`…-utc`) · `uploads_files_*`

## 구조

```
core/   색인 엔진 (Rust)
  names.rs   이름 규칙: 씬 번호·날짜·트랙·이름 확인
  index.rs   스캔 → 거래처/작업 폴더/트랙/출력 묶음, 출력↔원본 연결·추정
  search.rs  검색
app/
  src-tauri/ 윈도우 앱 (트레이, Ctrl+Alt+F, 썸네일 캐시, 클립보드 복사)
  ui/        화면 (index.html 메인, quick.html 빠른 검색)
```

설정·직접 확인한 연결: `%APPDATA%\com.sid.finder\config.json` · 썸네일 캐시: `%LOCALAPPDATA%\com.sid.finder\thumbs`

## 개발

```
cargo test -p sidfinder-core
cd app && npx @tauri-apps/cli@2 dev
```

`main` 에 올리면 GitHub Actions 가 설치 파일을 만들어 `app/src-tauri/tauri.conf.json` 의 버전(예: `0.1.0` → 릴리스 `v0.1.0`)으로 Releases 에 올립니다. 같은 버전이면 설치 파일만 바뀌고, 버전 숫자를 올리면 새 릴리스가 생깁니다.

## 다음 단계
- 2단계: 이미지로 찾기 (거래처가 보낸 참고 이미지 → 같은·비슷한 출력물 → 원본)
- 렌더 모니터(3dworks) `SID_Output.ms` 에 `_원본.txt` 기록 추가 → 새 출력물은 모두 확정 연결
