//! Katarina 데스크톱 UI.
//!
//! 화면 구성과 입력 처리만 담는다. 편집 규칙은 `katarina-core`, 재생과 파일
//! 검사는 `katarina-media`, 내보내기는 `katarina-export`에 있다.
//!
//! 화면의 메뉴, 배치, 조작 방식은 FilmCraft(MIT/Apache-2.0)의 편집 화면을 따른다.
//! 가져온 값과 번역의 출처는 `ATTRIBUTION.md`에 있다.

pub mod ai;
pub mod app;
mod autosave;
pub mod captions;
pub mod dock;
mod effect_presets;
mod export_presets;
mod fader;
pub mod guides;
mod header;
mod icons;
mod interchange;
mod keymap;
mod locale;
pub mod markers;
mod media_cache;
pub mod menu;
mod meters;
pub mod monitor;
#[cfg(target_os = "macos")]
mod native_menu;
mod overview;
mod prefs;
mod project_file;
pub mod scopes;
mod text;
mod theme;
pub mod timeline;
pub mod transform_box;
mod update;
pub mod youtube;

pub use app::{CheckUpdate, InstallUpdate, KatarinaApp, Message, MessageKind, Services, SystemLanguages};
pub use header::Mode;
pub use prefs::{BarStyle, MeterPrefs};
pub use update::{Relaunch, UpdateStatus, remove_leftovers as remove_update_leftovers};
