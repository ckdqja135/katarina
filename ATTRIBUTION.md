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
