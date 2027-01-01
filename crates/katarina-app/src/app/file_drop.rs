//! 파일 탐색기(Finder)에서 끌어 온 파일: 타임라인에 놓으면 가져와서 그 자리에, 다른 곳에 놓으면 프로젝트에만
//! 가져온다. 폴더는 미디어 브라우저에서 가져올 때처럼 빈이 된다.
//!
//! winit은 파일을 끄는 동안 포인터 자리를 알려 주지 않는다. 그래서 [`pointer_events`]가 운영체제에 물어 egui에 넣어
//! 주고, 그 뒤로는 앱 안의 끌기와 똑같이 포인터 자리를 본다.

use std::path::PathBuf;

use eframe::egui::{self, Align2, Color32, Event, Id, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};
use katarina_core::{AssetId, EditCommand, PlaceTrack, SeqFrame, Tick};
use katarina_i18n::{t, tf};

use super::media_browser::{self, Batch};
use super::{Imported, KatarinaApp, MessageKind, Mode};
use crate::theme;

/// 타임라인에서 파일을 놓은 자리.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub sequence: AssetId,
    pub at: SeqFrame,
    pub video: Option<PlaceTrack>,
    pub audio: Option<PlaceTrack>,
}

/// 파일을 끄는 동안(놓는 순간까지) 포인터 자리를 입력에 넣는다. 놓지 않고 창을 나가면 포인터도 나간 것으로 한다.
/// `hovering`은 지난 프레임에 파일이 창 위에 있었는지다.
pub(super) fn pointer_events(ctx: &egui::Context, input: &mut egui::RawInput, hovering: &mut bool) {
    let over = !input.hovered_files.is_empty() || !input.dropped_files.is_empty();
    if over {
        let window = input.viewport().inner_rect;
        if let (Some(window), Some(p)) = (window, cursor_in_points(ctx)) {
            input.events.push(Event::PointerMoved(p - window.min.to_vec2()));
        }
    } else if *hovering {
        input.events.push(Event::PointerGone);
    }
    *hovering = !input.hovered_files.is_empty();
}

/// 화면 왼쪽 위를 원점으로 한 포인터 자리(egui의 점, 창 자리 `inner_rect`와 같은 단위).
#[cfg(target_os = "macos")]
fn cursor_in_points(ctx: &egui::Context) -> Option<Pos2> {
    use std::ffi::c_void;
    #[repr(C)]
    struct Point {
        x: f64,
        y: f64,
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *const c_void) -> *const c_void;
        fn CGEventGetLocation(event: *const c_void) -> Point;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: *const c_void);
    }
    // SAFETY: 원본 없이(NULL) 만든 사건은 지금 포인터 자리를 담는다. 만들지 못하면 NULL이라 쓰지 않고, 만든 것은
    // 자리를 읽은 뒤 한 번만 놓아준다.
    let point = unsafe {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return None;
        }
        let point = CGEventGetLocation(event);
        CFRelease(event);
        point
    };
    // macOS의 좌표는 이미 점이고, 앱의 확대만 다르다.
    Some(pos2(point.x as f32, point.y as f32) / ctx.zoom_factor())
}

/// 화면 왼쪽 위를 원점으로 한 포인터 자리(egui의 점, 창 자리 `inner_rect`와 같은 단위).
#[cfg(windows)]
fn cursor_in_points(ctx: &egui::Context) -> Option<Pos2> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
    }
    let mut point = Point { x: 0, y: 0 };
    // SAFETY: 함수는 넘긴 `point`에만 쓰고, `point`는 부르는 동안 살아 있다.
    let read = unsafe { GetCursorPos(&mut point) };
    (read != 0).then(|| pos2(point.x as f32, point.y as f32) / ctx.pixels_per_point())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn cursor_in_points(_ctx: &egui::Context) -> Option<Pos2> {
    None
}

impl KatarinaApp {
    /// 지금 파일을 받을 수 있는 화면인지: 내보내기 화면, 전체 화면, 질문 창에서는 받지 않는다.
    fn takes_files(&self) -> bool {
        self.mode != Mode::Export && self.cinema.is_none() && self.ctx.memory(|m| m.top_modal_layer()).is_none()
    }

    /// 타임라인이 놓을 자리를 보일 파일이 창 위에 있는지.
    pub(super) fn files_over(&self) -> bool {
        self.takes_files()
            && self
                .ctx
                .input(|i| !i.raw.hovered_files.is_empty() || !i.raw.dropped_files.is_empty())
    }

    /// 이번 프레임에 놓은 파일들.
    pub(super) fn dropped_files(&self) -> Vec<PathBuf> {
        if !self.takes_files() {
            return Vec::new();
        }
        self.ctx
            .input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect())
    }

    /// 파일을 끄는 동안: 창 둘레를 강조하고 포인터 옆에 놓으면 할 일을 쓴다.
    pub(super) fn file_hover(&self, ctx: &egui::Context) {
        let count = ctx.input(|i| i.raw.hovered_files.len());
        if count == 0 || !self.takes_files() {
            return;
        }
        // 끄는 동안에는 포인터가 움직여도 사건이 오지 않으므로 계속 다시 그린다.
        ctx.request_repaint();
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("file-drop")));
        painter.rect_stroke(
            ctx.content_rect().shrink(1.0),
            0.0,
            Stroke::new(2.0, theme::accent()),
            StrokeKind::Inside,
        );
        let Some(p) = ctx.pointer_hover_pos() else { return };
        let label = if self.timeline.file_target {
            tf!("타임라인에 놓기 ({count}개)", count)
        } else {
            tf!("프로젝트로 가져오기 ({count}개)", count)
        };
        let galley = painter.layout_no_wrap(label, theme::ui(11.5), Color32::WHITE);
        let size = vec2(galley.size().x + 16.0, 20.0);
        let rect = Align2::LEFT_TOP.anchor_size(p + vec2(14.0, 10.0), size);
        let screen = ctx.content_rect().shrink(4.0);
        let rect = Rect::from_min_size(
            pos2(
                rect.min.x.min(screen.max.x - size.x),
                rect.min.y.min(screen.max.y - size.y),
            ),
            size,
        );
        painter.rect_filled(rect, 4.0, Color32::from_black_alpha(200));
        painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
    }

    /// 놓은 파일을 가져온다. 자막과 타임라인 문서 하나는 가져오기와 같은 길이고, 그 밖은 한 번에 가져와 `place`가 있으면
    /// 그 자리부터 이어 놓는다.
    pub(super) fn import_dropped(&mut self, paths: Vec<PathBuf>, place: Option<Place>) {
        if !self.can_import() {
            if self.importing.is_some() {
                self.say(
                    MessageKind::Info,
                    t!("다른 파일을 가져오는 중입니다. 끝난 뒤 다시 놓으세요."),
                );
            }
            return;
        }
        if let [one] = paths.as_slice()
            && media_browser::is_document(one)
        {
            self.pause();
            self.import_path(one.clone());
            return;
        }
        self.pause();
        self.spawn_import(move |tools, cancel| {
            media_browser::read_dropped(tools, &paths, cancel).map(|batch| Imported::Dropped(batch, place))
        });
    }

    /// 놓은 파일을 다 읽었다: 프로젝트에 넣고, 타임라인에 놓았으면 그 자리에 놓는다.
    pub(super) fn finish_drop(&mut self, batch: Batch, place: Option<Place>) {
        let imported = self.finish_batch(batch, t!("놓은 파일을 가져왔습니다."));
        // 가져오는 사이에 다른 시퀀스로 갔으면 프로젝트에만 남긴다.
        let Some(place) = place.filter(|p| self.project.active_sequence() == Some(p.sequence)) else {
            return;
        };
        let Some(first) = imported.first().copied() else { return };
        let command = EditCommand::Place {
            asset: first,
            source_in: Tick(0),
            frames: 1,
            at: place.at,
            video: place.video,
            audio: place.audio,
            insert: false,
        };
        self.place_items(command, imported);
    }
}
