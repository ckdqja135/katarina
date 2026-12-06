# 출처

Katarina의 화면(메뉴, 패널 배치, 조작 방식)은 [FilmCraft](https://github.com/storytold/filmcraft)의 편집 화면을 따른다. FilmCraft는 MIT 또는 Apache-2.0 라이선스이며, 저작권은 ArtCraft Team과 FilmCraft 기여자들에게 있다. 코드는 가져오지 않았고, 아래 값과 번역, HDR 변환 방식만 가져왔다. 기준은 FilmCraft 0.21.0(소스 `8f6514c`)이다.

| 가져온 것 | FilmCraft의 위치 | Katarina의 위치 |
| --- | --- | --- |
| 색과 크기(어두운 테마, 글자 크기, 간격) | `crates/ui-egui/src/theme.rs` | `crates/katarina-app/src/theme.rs` |
| 편집 작업 영역의 패널 배치와 비율 | `crates/ui-egui/src/dock.rs` | `crates/katarina-app/src/dock.rs` |
| 상단 바의 배치와 치수 | `crates/ui-egui/src/header.rs` | `crates/katarina-app/src/header.rs` |
| 메뉴 구성과 기본 단축키 | `crates/ui-egui/src/menus.rs`, `crates/engine/src/shortcut_presets.rs` | `crates/katarina-app/src/menu.rs` |
| 한국어 메뉴·패널 이름 | `crates/ui-egui/src/i18n/ko.tsv` | 화면 전체 |
| 가져오기 화면의 카드 배치 | `crates/ui-egui/src/panels/import_mode.rs` | `crates/katarina-app/src/app/modes.rs` |
| 타임라인의 배치와 치수(헤더 폭, 트랙 높이, 눈금자, 스크롤 막대), 트랙 헤더 단추의 자리와 색, 클립 색과 표시, 마우스 조작 규칙(편집점 거리, 스냅 거리와 대상, 수식 키), 도구 묶음 | `crates/ui-egui/src/panels/timeline.rs`, `crates/ui-egui/src/panels/timeline/`, `crates/ui-egui/src/panels/timeline_hit.rs`, `crates/ui-egui/src/panels/tools.rs`, `crates/ui-egui/src/state.rs` | `crates/katarina-app/src/timeline/`, `crates/katarina-app/src/app/panels.rs` |
| 클립 썸네일(머리 프레임, 높이 160)과 파형(첫 채널, 48kHz 256샘플 요약, −48dB 로그 눈금, 최대 +12dB 보정) | `crates/ui-egui/src/panels/timeline/clips.rs`, `crates/ui-egui/src/panels/timeline/waveforms.rs` | `crates/katarina-media/src/overview.rs`, `crates/katarina-app/src/timeline/draw.rs` |
| 소스·프로그램 모니터의 배치와 치수(조작 칸, 타임코드, 확대·재생 해상도 목록, 작은 눈금자와 시작·끝 띠, 재생 단추 줄), 시작·끝 표시 규칙(포커스에 따른 대상, 원본별 표시, 3점 편집, 구간 삭제 뒤 재생 헤드) | `crates/ui-egui/src/panels/monitor.rs`, `crates/ui-egui/src/panels/source_range.rs`, `crates/engine/src/commands.rs`, `crates/engine/src/source_monitor.rs` | `crates/katarina-app/src/monitor.rs`, `crates/katarina-app/src/app/source.rs`, `crates/katarina-core/src/project.rs` |
| 오디오 미터의 배치(눈금, 막대 색 구간, 최고점 표시, 음량 수치 칸)와 움직임(초당 20dB·6dB 하강), 음량 측정 방식(BS.1770 K 가중 필터의 원형 값, 게이트, 오버샘플링 트루 피크) | `crates/ui-egui/src/panels/meters.rs`, `crates/ui-egui/src/widgets.rs`, `crates/ui-egui/src/panels/mixer.rs`, `crates/audio-dsp/src/loudness.rs`, `crates/audio-dsp/src/oversample.rs` | `crates/katarina-app/src/meters.rs`, `crates/katarina-media/src/loudness.rs` |
| 프로젝트 패널의 배치(머리줄, 검색과 항목 수, 아이콘 보기 칸 치수, 목록 보기 기본 열과 폭, 아래 도구줄, 정렬 메뉴) | `crates/ui-egui/src/panels/project.rs`, `crates/ui-egui/src/panels/project_views.rs`, `crates/engine/src/project_panel.rs` | `crates/katarina-app/src/app/project_panel.rs` |
| 홈(가져오기) 화면의 최근 항목(6개 표시, 10개 기억), 파일 ▸ 최근 항목 열기 | `crates/ui-egui/src/panels/import_mode.rs`, `crates/engine/src/settings/schema.rs` | `crates/katarina-app/src/app/modes.rs`, `crates/katarina-app/src/prefs.rs` |
| 내보내기 화면의 세 칸 배치, 항목과 기본값(소스와 일치 – 적응형 높은 비트 전송률: 픽셀당 0.2비트, VBR 1패스, AAC 320kbps), 범위·비율 조정·요약, 기본 파일 이름과 위치 | `crates/ui-egui/src/panels/export_mode.rs`, `crates/ui-egui/src/panels/export_mode/`, `crates/export/src/presets.rs`, `crates/engine/src/export_tools.rs` | `crates/katarina-app/src/app/export_page.rs`, `crates/katarina-export/src/args.rs` |
| J·K·L 셔틀 규칙(같은 방향을 다시 누르면 2배, 8배까지, ⇧는 0.25배, 소리는 1배에서만) | `crates/ui-egui/src/menus.rs`, `crates/engine/src/shortcut_presets.rs`, `crates/ui-egui/src/source_playback.rs` | `crates/katarina-app/src/app/source.rs`, `crates/katarina-media/src/player.rs` |
| 소스 패치와 트랙 대상(기본값, 되돌리기 기록에 넣지 않음), 끌어서 삽입·복사하는 규칙, 프로젝트 패널과 소스 모니터에서 타임라인으로 끌어 놓는 규칙(놓일 트랙과 시점, 빈 곳의 새 트랙, 비디오만·오디오만 끌기 단추, 미리 보기, ⌘ 삽입, Esc 취소), 클립 라벨 기본 색 | `crates/ui-egui/src/panels.rs`, `crates/ui-egui/src/panels/source_drag.rs`, `crates/ui-egui/src/panels/timeline/layout.rs`, `crates/engine/src/lib.rs`, `crates/engine/src/commands.rs`, `crates/edit/src/lib.rs`, `crates/engine/src/settings/labels.rs`, `crates/project/src/label.rs` | `crates/katarina-core/src/edit.rs`, `crates/katarina-core/src/project.rs`, `crates/katarina-app/src/timeline/interact.rs`, `crates/katarina-app/src/app/project_panel.rs`, `crates/katarina-app/src/monitor.rs` |
| 잘라내기·복사·붙여넣기 규칙(같은 순번의 트랙, 재생 헤드 자리, 새 연결, 붙여 넣은 뒤 선택과 재생 헤드, 시스템 클립보드에 클립 이름), 입력란에 커서가 있을 때 편집 메뉴를 그 입력란에 넘기기, 모두 선택·선택 해제 | `crates/engine/src/commands.rs`, `crates/ui-egui/src/menus.rs` | `crates/katarina-core/src/edit.rs`, `crates/katarina-core/src/project.rs`, `crates/katarina-app/src/app.rs` |
| 클립 ▸ 사용(꺼진 클립은 아래 트랙이 비쳐 보이고 소리가 나지 않으며, 절반 밝기로 그린다), 연결 토글, 프레임 일치, 시퀀스 마커(추가·이동·지우기, 눈금자의 오각형과 색, 툴바 단추, 스냅, 삽입·리플 삭제로 밀리지 않음) | `crates/engine/src/commands.rs`, `crates/ui-egui/src/panels/timeline/clips.rs`, `crates/ui-egui/src/panels/timeline/ruler.rs`, `crates/ui-egui/src/widgets.rs`, `crates/project/src/label.rs` | `crates/katarina-core/src/edit.rs`, `crates/katarina-core/src/render.rs`, `crates/katarina-core/src/timeline.rs`, `crates/katarina-app/src/app.rs`, `crates/katarina-app/src/timeline/` |
| 빈 구간 규칙(두 클립 사이를 눌러 고르기, 밝은 회색 칸, 지우기·리플 삭제로 닫기, 동기화 잠금된 클립이 막으면 닫지 않음, 시퀀스 ▸ 빈 구간 제거와 빈 구간으로 이동, 그 단축키) | `crates/engine/src/commands.rs`, `crates/engine/src/sequence_extras.rs`, `crates/engine/src/sequence_tools.rs`, `crates/edit/src/lib.rs`, `crates/edit/src/through.rs`, `crates/ui-egui/src/panels/timeline.rs`, `crates/ui-egui/src/panels/timeline/interact.rs` | `crates/katarina-core/src/edit.rs`, `crates/katarina-core/src/timeline.rs`, `crates/katarina-core/src/project.rs`, `crates/katarina-app/src/app.rs`, `crates/katarina-app/src/timeline/` |
| 트랙 추가·삭제(대화상자의 항목과 기본값, 배치 목록, 모든 빈 트랙, 종류마다 한 트랙 남기기, 지운 패치 트랙 대신 첫 트랙에 패치, 자리 순서 이름, 트랙 헤더의 오른쪽 클릭 메뉴) | `crates/engine/src/sequence_tools.rs`, `crates/ui-egui/src/panels/dialogs.rs`, `crates/ui-egui/src/menus.rs`, `crates/ui-egui/src/state.rs`, `crates/ui-egui/src/panels/timeline/menus.rs` | `crates/katarina-core/src/edit.rs`, `crates/katarina-core/src/timeline.rs`, `crates/katarina-app/src/app/tracks_dialog.rs`, `crates/katarina-app/src/timeline/headers.rs` |
| 클립·빈 구간의 오른쪽 클릭 메뉴(항목 묶음과 순서, 고르지 않은 클립은 먼저 고르기, ✓ 사용·연결 해제 표시, 연결 해제 뒤 누른 클립만 고르기) | `crates/ui-egui/src/panels/timeline/menus.rs`, `crates/ui-egui/src/panels/timeline/interact.rs` | `crates/katarina-app/src/timeline/interact.rs` |
| 전환 적용 규칙(재생 헤드 3프레임 안의 대상 트랙 편집점, 컷 가운데·클립 끝 정렬, 이어 붙은 클립까지만, 고른 클립의 양 끝, 기본 길이 영상 30프레임·소리 1초, ⌘D·⌘⇧D), 타임라인의 전환 칸(이름 띠 아래, 빗금, 소리 곡선, 이름표, 고른 테두리), 전환 이름의 한국어 번역 | `crates/engine/src/commands.rs`, `crates/engine/src/sequence_extras.rs`, `crates/edit/src/transitions.rs`, `crates/engine/src/settings/prefs.rs`, `crates/ui-egui/src/panels/timeline/clips.rs`, `crates/ui-egui/src/panels/timeline_hit.rs`, `crates/ui-egui/src/i18n/ko.tsv` | `crates/katarina-core/src/transition.rs`, `crates/katarina-core/src/render.rs`, `crates/katarina-media/src/graph.rs`, `crates/katarina-app/src/timeline/` |
| 삭제 키 배치(Delete는 지우기, Shift+Delete는 리플 삭제) | `crates/engine/src/shortcut_presets.rs` | `crates/katarina-app/src/menu.rs` |
| 사진 기본 길이(5초)와 처음 가져온 원본으로 만드는 시퀀스(사진은 29.97fps, 소리 파일은 1920×1080 23.976fps) | `crates/engine/src/settings/prefs.rs`, `crates/engine/src/autosave.rs`, `crates/engine/src/commands.rs`, `crates/project/src/sequence.rs` | `crates/katarina-core/src/model.rs`, `crates/katarina-core/src/project.rs` |
| HDR → SDR 변환 방식과 기준값(HLG OOTF, PQ BT.2390, 색역 맞춤, 기준 흰색 203cd/m²) | `crates/color/README.md`, `crates/color/src/transform.rs` | `crates/katarina-media/src/hdr.rs` |

ArtCraft와 FilmCraft의 이름과 로고는 쓰지 않는다.

## 글꼴

앱에 넣은 글꼴. 라이선스 전문은 글꼴과 같은 폴더에 있고, 릴리스 앱의 `licenses` 폴더에도 들어간다.

| 파일 | 저작자 | 라이선스 |
| --- | --- | --- |
| `crates/katarina-app/assets/fonts/Inter-Regular.ttf`, `Inter-Medium.ttf`, `Inter-SemiBold.ttf` | The Inter Project Authors (https://github.com/rsms/inter) | OFL-1.1 (`OFL-Inter.txt`) |
| `crates/katarina-app/assets/fonts/JetBrainsMono-Regular.ttf` | The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono) | OFL-1.1 (`OFL-JetBrainsMono.txt`) |
