//! Katarina 데스크톱 UI.
//!
//! 화면 구성과 입력 처리만 담는다. 편집 규칙은 `katarina-core`, 재생과 파일
//! 검사는 `katarina-media`, 내보내기는 `katarina-export`에 있다.

pub mod app;
mod text;
mod theme;
pub mod timeline;
mod update;

pub use app::{CheckUpdate, KatarinaApp, Message, MessageKind, Services};
