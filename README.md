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

- 영상 가져오기, 재생, 스크러빙, 프레임 단위 이동
- 재생 헤드 위치에서 분할, 선택한 클립 삭제(뒤 클립을 앞으로 당김)
- MP4 내보내기(진행률, 취소). 기존 파일과 원본은 덮어쓰지 않는다

| 동작 | 단축키 |
| --- | --- |
| 가져오기 / 내보내기 | Ctrl/⌘+O / Ctrl/⌘+E |
| 재생·정지 | Space |
| 한 프레임 / 1초 이동 | ← → / Shift+← → |
| 처음 / 끝 | Home / End |
| 분할 | S |
| 선택한 클립 삭제 | Delete |
| 타임라인 확대·축소 | Ctrl/⌘+스크롤 |

타임라인을 누르거나 끌면 재생 헤드가 따라오고, 클립을 클릭하면 선택된다.

아직 없는 것: 프로젝트 저장, undo/redo, 여러 소스, 트림·이동, 자막, 화면 비율 전환, AI 초안, 유튜브 업로드.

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
