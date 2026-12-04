# Katarina (카타리나)

직접 편집하고, AI로 쇼츠 초안을 만들고, 유튜브에 올리는 데스크톱 영상 편집기.
기본 편집은 로컬에서 끝나며 로그인이나 API 키가 필요 없다.

지금은 여러 영상을 가져와 시퀀스에서 편집하고 MP4로 내보낼 수 있다.

## 설치

[릴리스](https://github.com/ckdqja135/katarina/releases/latest)에서 받는다. FFmpeg가 들어 있어 따로 설치할 필요가 없다.

- macOS(Apple Silicon): dmg를 열어 Katarina를 응용 프로그램 폴더로 옮긴다.
- Windows(64비트): zip을 풀고 `katarina.exe`를 실행한다.

서명하지 않은 앱이라 처음 열 때 경고가 뜬다. macOS는 시스템 설정 → 개인정보 보호 및 보안에서 "그래도 열기"를, Windows는 "추가 정보" → "실행"을 누른다.

새 버전이 나오면 앱 위쪽에 받기 링크가 뜬다. 앱은 시작할 때 GitHub에 최신 릴리스를 한 번 확인한다.

## 소스에서 실행

Rust와 FFmpeg(`libx264`, `aac` 인코더와 AV1용 `libdav1d` 포함)가 필요하다.

```sh
cargo run --release -p katarina-app
```

| OS | FFmpeg 준비 |
| --- | --- |
| macOS | `brew install ffmpeg` |
| Windows | `winget install Gyan.FFmpeg` |

`PATH`에서 찾지 못하면 `KATARINA_FFMPEG_DIR` 환경 변수로 폴더를 지정한다. FFmpeg가 없으면 앱이 설치 방법을 안내한다.

## 지원 포맷

받는 형식은 FilmCraft와 같다.

- 파일: MP4·MOV, MKV·WebM, AVI, MXF, MPEG-TS·PS, Ogg
- 영상: H.264, HEVC, ProRes, DNxHD·DNxHR, VP8, VP9, AV1, MJPEG, MPEG-2·1(8K까지, 크로마 방식·비트 깊이 무관)
- 오디오: AAC, PCM, MP3, Opus, FLAC, ALAC, Vorbis, AC-3, E-AC-3, MP2, 또는 오디오 없음
- 사진: PNG, JPEG, TIFF, BMP, WebP, GIF. 기본 5초로 놓고 원하는 만큼 늘린다. 투명한 부분은 검게 보인다
- 소리 파일: WAV, MP3, FLAC, M4A, AIFF, Ogg. 소리 트랙에만 놓인다
- 휴대폰으로 세로로 찍은 영상, 프레임 간격이 일정하지 않은 영상, 인터레이스 영상(디인터레이스해서 쓴다), 정사각형이 아닌 픽셀(보이는 비율로 늘린다)도 받는다
- HDR(HLG·PQ) 영상은 FilmCraft의 자동 톤 매핑과 같은 방식으로 SDR로 바꿔 쓴다. 아이폰 HDR 영상도 된다
- 출력: H.264 + AAC MP4(SDR). 해상도·프레임레이트·샘플레이트는 시퀀스(처음 가져온 영상)를 따른다

그 밖의 입력(DivX·Xvid, WMV, FLV 등)은 가져올 때 이유와 함께 거부한다. 영상 확인이 오래 걸리면 취소할 수 있다.

## 기능

화면은 [FilmCraft](https://github.com/storytold/filmcraft)의 편집 화면과 같다. 위에 가져오기·편집·내보내기 모드, 가운데에 패널(소스, 효과 컨트롤, 프로그램, 속성, 프로젝트, 도구, 타임라인, 오디오 미터)이 있다. 패널은 탭을 끌어 옮기고 경계를 끌어 크기를 바꾼다. 출처는 [ATTRIBUTION.md](ATTRIBUTION.md)에 있다.

- 여러 영상을 프로젝트에 가져와, 고른 영상을 재생 헤드 위치에 삽입하거나 덮어쓴다
- 시퀀스는 비디오 V1–V3, 오디오 A1–A3 트랙이고 영상과 그 소리는 함께 움직인다
- 재생, 스크러빙, 프레임 단위 이동
- 해상도·프레임레이트·샘플레이트가 다른 영상도 한 시퀀스에 넣는다. 크기는 비율을 지켜 맞추고 남는 곳은 검게 채운다
- 편집점 추가와 자르기 도구로 분할, 선택한 클립 지우기(자리를 비움)와 리플 삭제(뒤 클립을 앞으로 당김). 빈 자리는 검은 화면과 무음이다
- 타임라인에서 클립 끌어 옮기기(⌘ 삽입, ⌥ 복사)와 스냅, 끝 다듬기(⌘ 리플, ⌘⇧ 롤링), 사각형 선택, 트랙 헤더(소스 패치, 잠금, 대상, 동기화 잠금, 눈, M·S), 클립의 썸네일과 파형
- 소스 모니터: 프로젝트 패널이나 타임라인에서 두 번 눌러 열고, 시작·끝을 표시한 구간을 삽입·덮어쓰기한다. 시퀀스에 시작 표시가 있으면 거기에 넣는다
- 프로그램 모니터와 타임라인의 시작·끝 표시로 구간 삭제(간격 유지·닫기). 모니터마다 확대와 재생 해상도를 고른다
- 되돌리기·다시 실행(200단계)과 작업 내역 패널
- 프로젝트 저장·열기(`.katarina`). 원본을 옮겼으면 열 때 다시 찾는다. 저장하지 않은 변경은 닫기 전에 묻는다
- MP4 내보내기(진행률, 취소). 기존 파일과 원본은 덮어쓰지 않는다

| 동작 | 단축키 |
| --- | --- |
| 새 프로젝트 / 열기 / 저장 / 다른 이름으로 저장 | Ctrl/⌘+Alt/⌥+N / Ctrl/⌘+O / Ctrl/⌘+S / Ctrl/⌘+Shift+S |
| 가져오기 / 내보내기 화면 | Ctrl/⌘+I / Ctrl/⌘+M |
| 실행 취소 / 다시 실행 | Ctrl/⌘+Z / Ctrl/⌘+Shift+Z |
| 삽입 / 덮어쓰기 | , / . |
| 시작 표시 / 끝 표시 / 클립 표시 | I / O / X |
| 시작 표시로 / 끝 표시로 이동 | Shift+I / Shift+O |
| 시작 / 끝 / 시작·끝 표시 지우기 | Ctrl/⌘+Shift+I / O / X |
| 구간 삭제 (간격 유지 / 간격 닫기) | ; / ' |
| 재생·정지 | Space |
| 한 프레임 / 5프레임 이동 | ← → / Shift+← → |
| 이전·다음 편집 지점 | ↑ ↓ |
| 처음 / 끝 | Home / End |
| 편집점 추가 / 모든 트랙에 편집점 추가 | Ctrl/⌘+K / Ctrl/⌘+Shift+K |
| 선택 / 트랙 선택(앞·뒤) / 리플 / 롤링 / 자르기 | V / A·Shift+A / B / N / C |
| 밀어넣기 / 밀기 / 손 / 확대/축소 도구 | Y / U / H / Z |
| 스냅 켜기·끄기 | S |
| 지우기 / 리플 삭제 | Delete / Shift+Delete |
| 타임라인 확대 / 축소 / 맞춤 | = / - / \\ |
| 패널 보기 | Shift+1~5 |

아직 없는 것: 이미지 시퀀스, 자막, 화면 비율 전환, AI 초안, 유튜브 업로드.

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
