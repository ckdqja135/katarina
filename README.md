# Katarina (카타리나)

직접 편집하고, AI로 쇼츠 초안을 만들고, 유튜브에 올리는 데스크톱 영상 편집기.
기본 편집은 로컬에서 끝나며 로그인이나 API 키가 필요 없다.

지금은 영상 한 개를 가져와 재생·스크러빙하고, 분할하고, 구간을 지우고, MP4로 내보낼 수 있다.

## 설치

[릴리스](https://github.com/ckdqja135/katarina/releases/latest)에서 받는다. FFmpeg가 들어 있어 따로 설치할 필요가 없다.

- macOS(Apple Silicon): dmg를 열어 Katarina를 응용 프로그램 폴더로 옮긴다.
- Windows(64비트): zip을 풀고 `katarina.exe`를 실행한다.

서명하지 않은 앱이라 처음 열 때 경고가 뜬다. macOS는 시스템 설정 → 개인정보 보호 및 보안에서 "그래도 열기"를, Windows는 "추가 정보" → "실행"을 누른다.

새 버전이 나오면 앱 위쪽에 받기 링크가 뜬다. 앱은 시작할 때 GitHub에 최신 릴리스를 한 번 확인한다.

## 소스에서 실행

Rust와 FFmpeg(`libx264`, `aac` 인코더 포함)가 필요하다.

```sh
cargo run --release -p katarina-app
```

| OS | FFmpeg 준비 |
| --- | --- |
| macOS | `brew install ffmpeg` |
| Windows | `winget install Gyan.FFmpeg` |

`PATH`에서 찾지 못하면 `KATARINA_FFMPEG_DIR` 환경 변수로 폴더를 지정한다. FFmpeg가 없으면 앱이 설치 방법을 안내한다.

## 지원 포맷

- 입력: MP4, H.264(8비트 4:2:0, SDR, 일정한 프레임레이트, 4K 이하), AAC 오디오 또는 오디오 없음
- 출력: H.264 + AAC MP4. 해상도와 프레임레이트는 소스와 같다

지원하지 않는 입력(가변 프레임레이트, HDR, 회전 메타데이터, 4K 초과 등)은 가져올 때 이유와 함께 거부한다. 영상 확인이 오래 걸리면 취소할 수 있다.

## 기능

화면은 [FilmCraft](https://github.com/storytold/filmcraft)의 편집 화면과 같다. 위에 가져오기·편집·내보내기 모드, 가운데에 패널(소스, 효과 컨트롤, 프로그램, 속성, 프로젝트, 도구, 타임라인, 오디오 미터)이 있다. 패널은 탭을 끌어 옮기고 경계를 끌어 크기를 바꾼다. 출처는 [ATTRIBUTION.md](ATTRIBUTION.md)에 있다.

- 여러 영상을 프로젝트에 가져와, 고른 영상을 재생 헤드 위치에 삽입하거나 덮어쓴다
- 시퀀스는 비디오 V1–V3, 오디오 A1–A3 트랙이고 영상과 그 소리는 함께 움직인다
- 재생, 스크러빙, 프레임 단위 이동
- 편집점 추가와 자르기 도구로 분할, 선택한 클립 리플 삭제(뒤 클립을 앞으로 당김)
- 되돌리기·다시 실행(200단계)과 작업 내역 패널
- 프로젝트 저장·열기(`.katarina`). 원본을 옮겼으면 열 때 다시 찾는다. 저장하지 않은 변경은 닫기 전에 묻는다
- MP4 내보내기(진행률, 취소). 기존 파일과 원본은 덮어쓰지 않는다

지금은 시퀀스와 해상도·프레임 속도·오디오 형식이 같은 영상만 시퀀스에 넣을 수 있다.

| 동작 | 단축키 |
| --- | --- |
| 새 프로젝트 / 열기 / 저장 / 다른 이름으로 저장 | Ctrl/⌘+Alt/⌥+N / Ctrl/⌘+O / Ctrl/⌘+S / Ctrl/⌘+Shift+S |
| 가져오기 / 내보내기 화면 | Ctrl/⌘+I / Ctrl/⌘+M |
| 실행 취소 / 다시 실행 | Ctrl/⌘+Z / Ctrl/⌘+Shift+Z |
| 삽입 / 덮어쓰기 | , / . |
| 재생·정지 | Space |
| 한 프레임 / 5프레임 이동 | ← → / Shift+← → |
| 이전·다음 편집 지점 | ↑ ↓ |
| 처음 / 끝 | Home / End |
| 편집점 추가 | Ctrl/⌘+K |
| 선택 도구 / 자르기 도구 | V / C |
| 리플 삭제 | Shift+Delete (Delete도 된다) |
| 타임라인 확대 / 축소 / 맞춤 | = / - / \\ |
| 패널 보기 | Shift+1~5 |

아직 없는 것: 화면에서 클립 끌기·다듬기, 다른 형식의 영상 섞기, 자막, 화면 비율 전환, AI 초안, 유튜브 업로드.

## 테스트

```sh
cargo test --workspace
```

FFmpeg가 설치돼 있어야 한다.

## 구조

```
crates/
  katarina-core     시간, 시퀀스, 편집 명령
  katarina-media    파일 검사, 디코딩, 오디오 출력, 미리보기 플레이어
  katarina-export   MP4 내보내기
  katarina-app      화면
  katarina-testkit  테스트용 합성 영상
packaging/          릴리스에 넣을 FFmpeg 빌드, macOS 앱 묶기
```
