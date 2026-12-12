# Katarina (카타리나)

직접 편집하고, AI로 쇼츠 초안을 만들고, 유튜브에 올리는 데스크톱 영상 편집기.
기본 편집은 로컬에서 끝나며 로그인이나 API 키가 필요 없다.

지금은 여러 영상을 가져와 시퀀스에서 편집하고 영상·그림 시퀀스·GIF·소리 파일로 내보낼 수 있다.

## 설치

[릴리스](https://github.com/ckdqja135/katarina/releases/latest)에서 받는다. FFmpeg가 들어 있어 따로 설치할 필요가 없다.

- macOS(Apple Silicon): dmg를 열어 Katarina를 응용 프로그램 폴더로 옮긴다. Homebrew로도 설치할 수 있다.

  ```sh
  brew tap ckdqja135/katarina
  brew trust ckdqja135/katarina
  brew install --cask katarina
  ```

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

- 입력: 흔히 쓰는 영상·사진·소리 파일과 SRT 자막(FilmCraft와 같은 형식). HDR 영상은 SDR로 바꿔 쓴다
- 출력: 영상 파일(H.264, ProRes 등), 그림 시퀀스, GIF, 소리 파일

## 기능

화면은 [FilmCraft](https://github.com/storytold/filmcraft)의 편집 화면과 같다. 출처는 [ATTRIBUTION.md](ATTRIBUTION.md)에 있다.

- 멀티 트랙 타임라인 편집(삽입·덮어쓰기, 다듬기 도구, 마커, 전환)
- 여러 시퀀스와 중첩
- 조정 레이어, 색상 매트, 컬러 바, 카운트다운 리더
- 멀티 카메라 편집, 클립 동기화, 클립 병합
- 효과 컨트롤과 키프레임
- 비디오·오디오 효과, 색 보정, 비디오 스코프
- 자막, 그래픽(타이틀)과 그래픽 템플릿
- 속도·지속 시간, 시간 다시 매기기, 프레임 고정, 리믹스
- 프로젝트 저장·열기, 프로젝트 설정과 템플릿, 프로젝트 관리자, 내보내기
- 미디어 브라우저, 미디어 연결·오프라인, 프록시, 렌더 파일
- 타임라인 교환(FCP XML, FCPXML, OTIO, AAF, OMF)
- 보이스오버 녹음
- AI 받아쓰기와 대본 편집(API 키 필요)
- 설정, 키보드 단축키, 작업 영역, 패널 떼어내기
- 한국어·영어 화면

| 동작 | 단축키 |
| --- | --- |
| 키보드 단축키 | Ctrl/⌘+Alt/⌥+K |
| 새 프로젝트 / 열기 / 저장 / 다른 이름으로 저장 | Ctrl/⌘+Alt/⌥+N / Ctrl/⌘+O / Ctrl/⌘+S / Ctrl/⌘+Shift+S |
| 가져오기 / 내보내기 화면 | Ctrl/⌘+I / Ctrl/⌘+M |
| 실행 취소 / 다시 실행 | Ctrl/⌘+Z / Ctrl/⌘+Shift+Z |
| 잘라내기 / 복사 / 붙여넣기 / 삽입 붙여넣기 | Ctrl/⌘+X / C / V / Shift+V |
| 모두 선택 / 모두 선택 해제 | Ctrl/⌘+A / Ctrl/⌘+Shift+A |
| 클립 사용 / 연결 / 프레임 일치 | Shift+E / Ctrl/⌘+L / F |
| 마커 추가 / 다음 / 이전 마커로 이동 | M / Shift+M / Ctrl/⌘+Shift+M |
| 선택한 마커 / 모든 마커 지우기 | Ctrl/⌘+Alt/⌥+M / Ctrl/⌘+Alt/⌥+Shift+M |
| 삽입 / 덮어쓰기 | , / . |
| 시작 표시 / 끝 표시 / 클립 표시 | I / O / X |
| 시작 표시로 / 끝 표시로 이동 | Shift+I / Shift+O |
| 시작 / 끝 / 시작·끝 표시 지우기 | Ctrl/⌘+Shift+I / O / X |
| 구간 삭제 (간격 유지 / 간격 닫기) | ; / ' |
| 재생·정지 | Space |
| 거꾸로 / 멈춤 / 앞으로(누를수록 2배씩, 8배까지) | J / K / L |
| 0.25배로 거꾸로 / 앞으로 | Shift+J / Shift+L |
| 한 프레임 / 5프레임 이동 | ← → / Shift+← → |
| 이전·다음 편집 지점 | ↑ ↓ |
| 처음 / 끝 | Home / End |
| 편집점 추가 / 모든 트랙에 편집점 추가 | Ctrl/⌘+K / Ctrl/⌘+Shift+K |
| 선택 / 트랙 선택(앞·뒤) / 리플 / 롤링 / 속도 조정 / 자르기 | V / A·Shift+A / B / N / R / C |
| 밀어넣기 / 밀기 / 손 / 확대/축소 도구 | Y / U / H / Z |
| 스냅 켜기·끄기 | S |
| 지우기 / 리플 삭제 | Delete / Shift+Delete |
| 다음 / 이전 빈 구간으로 이동 | Shift+; / Ctrl/⌘+Shift+; |
| 비디오 / 오디오 전환 적용 | Ctrl/⌘+D / Ctrl/⌘+Shift+D |
| 속도/지속 시간 | Ctrl/⌘+R |
| 시작~끝 효과 렌더 | Enter |
| 새 시퀀스 / 중첩 / 중첩 시퀀스 표시 | Ctrl/⌘+N / Alt/⌥+G / Ctrl/⌘+Alt/⌥+F |
| 멀티 카메라 보기 / 녹화 | Shift+0 / 0 |
| 카메라 고르기 / 그 카메라로 전환 | 1–9 / Ctrl/⌘+1–9 |
| 자막 추가 / 자막 트랙 추가 | Ctrl/⌘+Alt/⌥+C / Ctrl/⌘+Alt/⌥+A |
| 다음 / 이전 자막으로 이동 | Ctrl/⌘+Alt/⌥+↓ / ↑ |
| 타임라인 확대 / 축소 / 맞춤 | = / - / \\ |
| 패널 보기 | Shift+1~5, Shift+7(효과) |
| 편집 / 색상 / 자막 및 그래픽 작업 영역 | Alt/⌥+Shift+1 / 3 / 6 |
| 문자 도구 / 펜 도구 | T / P |
| 새 텍스트 / 사각형 / 타원 레이어 | Ctrl/⌘+T / Ctrl/⌘+Alt/⌥+R / Ctrl/⌘+Alt/⌥+E |
| 레이어 앞으로 / 맨 앞으로 / 뒤로 / 맨 뒤로 | Ctrl/⌘+] / Ctrl/⌘+Shift+] / Ctrl/⌘+[ / Ctrl/⌘+Shift+[ |

아직 없는 것: 이미지 시퀀스, 화면 비율 전환, AI 초안, 유튜브 업로드.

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
  katarina-export   내보내기
  katarina-app      화면
  katarina-i18n     화면 번역(한국어·영어)
  katarina-testkit  테스트용 합성 영상
packaging/          릴리스에 넣을 FFmpeg 빌드, macOS 앱 묶기
```
