//! 소스 모니터와 프로그램 모니터: 화면, 타임코드와 목록 줄, 작은 눈금자, 확대 막대, 재생 단추 줄.
//!
//! 배치와 치수는 FilmCraft(`crates/ui-egui/src/panels/monitor.rs`, `source_range.rs`)와 같다.
//! 화면 아래에 103점(좁으면 129점)의 조작 칸을 두고, 그 위는 화면이다.

use eframe::egui::{
    self, Align2, Color32, CursorIcon, Id, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, TextureHandle, Ui,
    pos2, vec2,
};
use katarina_core::{FrameRate, Marks};
use katarina_i18n::{t, tc, tf};

use crate::icons::{self, Icon};
use crate::markers::{self, MarkerAction, Part, RulerMarker};
use crate::menu::Command;
use crate::text::smpte;
use crate::theme;
use crate::transform_box::{self, MotionDrag, MotionEvent, MotionTarget};

/// 조작 칸의 높이(28 + 24 + 15 + 36)와 좁을 때 늘어나는 높이.
const CONTROLS_H: f32 = 103.0;
const STACKED_EXTRA: f32 = 26.0;
const STACKED_BELOW: f32 = 540.0;
/// 작은 눈금자에서 시작·끝 표시를 잡는 너비.
const HANDLE_PX: f32 = 12.0;
/// 확대 목록(%).
pub const ZOOMS: [u32; 10] = [10, 25, 50, 75, 100, 150, 200, 400, 800, 1600];
/// 재생 해상도 목록(나눗수).
pub const RESOLUTIONS: [u32; 5] = [1, 2, 4, 8, 16];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MonitorKind {
    Source,
    Program,
}

/// 보기 ▸ 표시 모드(FilmCraft `DisplayMode`): 합성 비디오, 한 채널을 회색으로, 또는 비교 보기(프로그램 모니터만: 왼쪽
/// 반에 기준 프레임, 오른쪽 반에 지금 프레임).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DisplayMode {
    #[default]
    Composite,
    Alpha,
    Red,
    Green,
    Blue,
    Comparison,
}

impl DisplayMode {
    pub const ALL: [DisplayMode; 6] = [
        DisplayMode::Composite,
        DisplayMode::Alpha,
        DisplayMode::Red,
        DisplayMode::Green,
        DisplayMode::Blue,
        DisplayMode::Comparison,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DisplayMode::Composite => t!("합성 비디오"),
            DisplayMode::Alpha => t!("알파"),
            DisplayMode::Red => t!("빨강"),
            DisplayMode::Green => t!("초록"),
            DisplayMode::Blue => t!("파랑"),
            DisplayMode::Comparison => t!("비교 보기"),
        }
    }

    /// 보여 줄 픽셀(RGBA): 합성이 아니면 그 채널을 회색으로.
    pub fn apply(self, rgba: &[u8]) -> Vec<u8> {
        let channel = match self {
            DisplayMode::Composite | DisplayMode::Comparison => return rgba.to_vec(),
            DisplayMode::Red => 0,
            DisplayMode::Green => 1,
            DisplayMode::Blue => 2,
            DisplayMode::Alpha => 3,
        };
        rgba.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[channel], p[channel], p[channel], 255])
            .collect()
    }
}

/// 화면 확대: 맞춤이거나 원본 크기의 백분율.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zoom {
    Fit,
    Percent(u32),
}

/// 모니터의 보기 상태.
pub struct MonitorView {
    kind: MonitorKind,
    zoom: Zoom,
    /// 재생 해상도(나눗수). FilmCraft와 같이 1/2로 시작한다.
    resolution: u32,
    /// 작은 눈금자가 보여 주는 구간(프레임). `None`이면 전체.
    range: Option<(f64, f64)>,
    /// 작은 눈금자에서 끄는 중인 표시와 포인터가 있는 프레임.
    marks_drag: Option<MarksDrag>,
    drag_to: Option<i64>,
    /// 모션 상자를 끄는 중이면 그 끌기.
    motion_drag: Option<MotionDrag>,
    /// 지난번에 시퀀스 화면을 그린 사각형.
    picture_rect: Option<Rect>,
    /// 보기 ▸ 안내선 템플릿 ▸ 세이프 마진: 화면의 90 %·80 % 사각형과 가운데 십자.
    safe_margins: bool,
    /// 보기 ▸ 일시 정지 해상도(나눗수, FilmCraft와 같이 전체로 시작한다).
    paused_resolution: u32,
    /// 보기 ▸ 고품질 재생: 재생 해상도와 일시 정지 해상도 가운데 높은 쪽으로 재생한다.
    high_quality: bool,
    display: DisplayMode,
    /// 보기 ▸ 눈금자 표시·안내선.
    guides: crate::guides::Guides,
}

#[derive(Clone, Copy, Debug)]
enum MarksDrag {
    In,
    Out,
    /// 두 표시를 함께 옮긴다(잡은 프레임, 처음 표시).
    Band(i64, i64, i64),
}

/// 모니터에 그릴 내용.
pub struct MonitorInput<'a> {
    pub texture: Option<&'a TextureHandle>,
    /// 화면 비율과 100%의 기준이 되는 크기(원본이나 시퀀스).
    pub picture: Option<(u32, u32)>,
    pub rate: Option<FrameRate>,
    pub position: i64,
    pub total: i64,
    /// 시작·끝 표시(프레임, 끝 표시는 그 프레임까지).
    pub marks: Marks<i64>,
    pub playing: bool,
    pub error: Option<&'a str>,
    /// 비어 있을 때 가운데에 쓰는 말.
    pub empty: &'a str,
    pub enabled: &'a dyn Fn(Command) -> bool,
    /// 소스 모니터에서 타임라인으로 끌어 낼 수 있는 것(비디오, 오디오). 프로그램 모니터는 `None`.
    pub drag: Option<(bool, bool)>,
    /// 화면 위에 보일 자막(C1부터). 프로그램 모니터만 쓴다.
    /// 보이는 자막과 그 트랙의 스타일(C1부터).
    pub captions: Vec<(String, katarina_core::CaptionStyle)>,
    /// 모션 상자를 그릴 클립(프로그램 모니터에서 모션을 고른 클립).
    pub motion: Option<MotionTarget>,
    /// 모션 상자 클립의 원본 장: 화면 밖으로 잘리는 부분을 흐리게 보이는 데 쓴다.
    pub beyond: Option<TextureHandle>,
    /// 작은 눈금자에 그릴 마커: 프로그램은 시퀀스 마커, 소스는 연 원본의 소스 마커(화면 프레임).
    pub markers: Vec<RulerMarker>,
    /// 멀티 카메라 보기: 화면 왼쪽에 그릴 카메라 격자(프로그램 모니터만).
    pub cameras: Option<CameraGrid<'a>>,
    /// 비교 보기의 기준 프레임(프로그램 모니터만).
    pub reference: Option<Reference<'a>>,
}

/// 비교 보기의 기준 프레임: 그 화면(읽는 중이면 없다)과 시퀀스 프레임.
pub struct Reference<'a> {
    pub texture: Option<&'a TextureHandle>,
    pub frame: i64,
}

/// 멀티 카메라 보기의 카메라 격자(FilmCraft와 같다): 칸마다 카메라 하나, 보이는 카메라는 노란 테두리(녹화 중이면
/// 빨강).
pub struct CameraGrid<'a> {
    /// 격자를 그린 화면(시퀀스 크기, 칸은 왼쪽 위부터 한 줄에 `columns`개).
    pub texture: Option<&'a TextureHandle>,
    pub columns: usize,
    /// 첫 칸의 카메라(보이는 카메라 가운데 0부터)와 보이는 쪽(쪽, 쪽 수): 카메라가 16대를 넘으면 16대씩 넘겨 본다.
    pub first: usize,
    pub page: (usize, usize),
    /// 재생 헤드의 멀티 카메라 클립의 이 쪽 카메라 이름들. 비면 그 자리에 멀티 카메라 클립이 없다.
    pub names: Vec<String>,
    /// 보이는 카메라(이 쪽의 칸). 다른 쪽에 있으면 없다.
    pub shown: Option<usize>,
    /// 녹화 켜짐과 녹화하며 재생 중인지.
    pub armed: bool,
    pub recording: bool,
    /// 녹화하며 고른 카메라: 오른쪽 화면은 격자의 이 칸을 보인다.
    pub live: Option<usize>,
}

/// 격자 화면에서 칸 `k`의 자리(0–1).
fn tile_uv(k: usize, columns: usize) -> Rect {
    let n = columns.max(1) as f32;
    let (col, row) = ((k % columns.max(1)) as f32, (k / columns.max(1)) as f32);
    Rect::from_min_size(pos2(col / n, row / n), vec2(1.0 / n, 1.0 / n))
}

#[derive(Clone, Debug, PartialEq)]
pub enum MonitorEvent {
    Seek(i64),
    Command(Command),
    Marks(Marks<i64>),
    Resolution(u32),
    /// 표시한 구간을 타임라인으로 끌기 시작했다(비디오, 오디오 중 끄는 것).
    DragSource {
        video: bool,
        audio: bool,
    },
    /// 모션 상자를 끌었거나 놓았다.
    Motion(MotionEvent),
    /// 화면을 두 번 눌렀다(시퀀스 픽셀 위치).
    PictureDoubleClicked(Pos2),
    /// 눈금자의 마커를 두 번 눌렀거나 마커 메뉴에서 골랐다(누름은 [`MonitorEvent::Seek`]).
    Marker(katarina_core::MarkerId, MarkerAction),
    /// 멀티 카메라 격자의 칸(보이는 쪽의 칸, 0부터)을 눌렀다.
    Camera(usize),
    /// 멀티 카메라 격자를 이만큼 쪽 넘긴다.
    CameraPage(i64),
    /// 비교 보기의 기준을 이 프레임으로 옮긴다.
    Reference(i64),
}

impl MonitorView {
    pub fn new(kind: MonitorKind) -> Self {
        Self {
            kind,
            zoom: Zoom::Fit,
            resolution: 2,
            range: None,
            marks_drag: None,
            drag_to: None,
            motion_drag: None,
            picture_rect: None,
            safe_margins: false,
            paused_resolution: 1,
            high_quality: false,
            display: DisplayMode::Composite,
            guides: crate::guides::Guides::new(),
        }
    }

    /// 지난번에 화면(시퀀스나 원본)을 그린 사각형.
    pub fn picture_rect(&self) -> Option<Rect> {
        self.picture_rect
    }

    /// 작은 눈금자에서 표시를 끄는 중인지(그동안 Esc는 끌기를 취소한다).
    pub fn is_dragging(&self) -> bool {
        self.marks_drag.is_some()
    }

    pub fn resolution(&self) -> u32 {
        self.resolution
    }

    /// 보기 ▸ 재생 해상도로 바꾼다(플레이어에는 앱이 알린다).
    pub fn set_resolution(&mut self, divisor: u32) {
        self.resolution = divisor;
    }

    /// 보기 ▸ 확대/축소 비율로 바꾼다.
    pub fn set_zoom(&mut self, zoom: Zoom) {
        self.zoom = zoom;
    }

    pub fn safe_margins(&self) -> bool {
        self.safe_margins
    }

    pub fn toggle_safe_margins(&mut self) {
        self.safe_margins = !self.safe_margins;
    }

    pub fn guides(&self) -> &crate::guides::Guides {
        &self.guides
    }

    pub fn guides_mut(&mut self) -> &mut crate::guides::Guides {
        &mut self.guides
    }

    pub fn display(&self) -> DisplayMode {
        self.display
    }

    pub fn set_display(&mut self, mode: DisplayMode) {
        self.display = mode;
    }

    pub fn paused_resolution(&self) -> u32 {
        self.paused_resolution
    }

    pub fn set_paused_resolution(&mut self, divisor: u32) {
        self.paused_resolution = divisor;
    }

    pub fn high_quality(&self) -> bool {
        self.high_quality
    }

    pub fn toggle_high_quality(&mut self) {
        self.high_quality = !self.high_quality;
    }

    /// 플레이어에 알릴 나눗수(재생, 멈춤)(FilmCraft `effective_res`): 고품질 재생이면 둘 가운데 높은 해상도로
    /// 재생한다.
    pub fn divisors(&self) -> (u32, u32) {
        let play = if self.high_quality {
            self.resolution.min(self.paused_resolution)
        } else {
            self.resolution
        };
        (play, self.paused_resolution)
    }

    pub fn zoom(&self) -> Zoom {
        self.zoom
    }

    /// 다른 클립을 열었을 때 작은 눈금자의 확대를 되돌린다.
    pub fn reset_range(&mut self) {
        self.range = None;
        self.marks_drag = None;
        self.drag_to = None;
    }

    pub fn show(&mut self, ui: &mut Ui, input: &MonitorInput<'_>) -> Vec<MonitorEvent> {
        let mut events = Vec::new();
        let full = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(full, 0.0, theme::panel_bg());
        let stacked = full.width() < STACKED_BELOW;
        let controls = CONTROLS_H + if stacked { STACKED_EXTRA } else { 0.0 };
        let mut picture_area = Rect::from_min_max(
            full.min,
            pos2(full.right(), (full.bottom() - controls).max(full.top() + 20.0)),
        )
        .shrink(4.0);
        // 멀티 카메라 보기: 왼쪽 반은 카메라 격자, 오른쪽 반은 프로그램(FilmCraft와 같다).
        if let Some(grid) = &input.cameras {
            let (left, right) = picture_area.split_left_right_at_fraction(0.5);
            self.camera_grid(ui, left.shrink2(vec2(2.0, 0.0)), input, grid, &mut events);
            picture_area = right.shrink2(vec2(2.0, 0.0));
        }
        // 비교 보기: 왼쪽 반은 기준 프레임, 오른쪽 반은 지금 프레임, 그 아래에 기준 막대(FilmCraft와 같다). 둘 다
        // 맞춤으로 그린다.
        let reference = input
            .reference
            .as_ref()
            .filter(|_| self.display == DisplayMode::Comparison && input.cameras.is_none() && input.total > 0);
        if let Some(reference) = reference {
            let bar = Rect::from_min_max(
                pos2(picture_area.left(), picture_area.bottom() - 22.0),
                picture_area.max,
            );
            let (left, right) = picture_area.split_left_right_at_fraction(0.5);
            let left = Rect::from_min_max(left.min, pos2(left.right() - 2.0, bar.top()));
            picture_area = Rect::from_min_max(pos2(right.left() + 2.0, right.top()), pos2(right.right(), bar.top()));
            self.reference(ui, left, bar, input, reference, &mut events);
        }

        // 눈금자를 보이면 화면 자리의 위·왼쪽을 눈금자에 내준다.
        let (rulers, picture_area) = match input.picture {
            Some(_) => self.guides.carve(picture_area),
            None => (None, picture_area),
        };
        let zoom = if reference.is_some() { Zoom::Fit } else { self.zoom };
        let picture = self.picture(&painter, picture_area, input, zoom);
        self.picture_rect = picture;
        // 합성이 아닌 표시 모드는 화면 오른쪽 위에 이름을 쓴다(FilmCraft와 같다).
        if self.display != DisplayMode::Composite && reference.is_none() {
            painter.text(
                pos2(picture_area.right() - 8.0, picture_area.top() + 6.0),
                Align2::RIGHT_TOP,
                self.display.label(),
                theme::ui(10.0),
                theme::text_dim(),
            );
        }
        // 세이프 마진(FilmCraft와 같다): 동작 안전 90 %, 제목 안전 80 %와 가운데 십자.
        if let Some(rect) = picture.filter(|_| self.safe_margins) {
            let p = painter.with_clip_rect(picture_area);
            for (fraction, alpha) in [(0.9, 120), (0.8, 90)] {
                let r = Rect::from_center_size(rect.center(), rect.size() * fraction);
                p.rect_stroke(
                    r,
                    0.0,
                    Stroke::new(1.0, Color32::from_white_alpha(alpha)),
                    StrokeKind::Middle,
                );
            }
            let c = rect.center();
            let cross = Stroke::new(1.0, Color32::from_white_alpha(120));
            p.line_segment([c - vec2(8.0, 0.0), c + vec2(8.0, 0.0)], cross);
            p.line_segment([c - vec2(0.0, 8.0), c + vec2(0.0, 8.0)], cross);
        }
        if let (Some(rect), Some(target)) = (picture, input.motion) {
            // 잘리는 부분이 보이면 어디까지가 화면인지 테두리로 알린다.
            if transform_box::overflows(&target) {
                painter.with_clip_rect(picture_area).rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(1.0, Color32::from_white_alpha(140)),
                    StrokeKind::Outside,
                );
            }
            let mut motion = Vec::new();
            transform_box::show(ui, rect, picture_area, &target, &mut self.motion_drag, &mut motion);
            events.extend(motion.into_iter().map(MonitorEvent::Motion));
        } else {
            self.motion_drag = None;
        }
        // 안내선과 눈금자(모션 상자 뒤에 등록해 그 위에서 끌린다).
        if let (Some(rect), Some(frame)) = (picture, input.picture) {
            let id = Id::unique(("monitor guides", self.kind));
            self.guides.guides(ui, picture_area, rect, frame, id);
            if let Some(rulers) = rulers {
                self.guides.rulers(ui, rulers, picture_area, rect, frame, id);
            }
        }
        // 화면을 두 번 누르면 그 자리를 시퀀스 픽셀로 알린다(그 자리의 클립에 모션 상자).
        if let (Some(rect), Some((w, h))) = (picture, input.picture)
            && ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary))
            && let Some(p) = ui.input(|i| i.pointer.interact_pos()).filter(|p| rect.contains(*p))
            && ui.rect_contains_pointer(picture_area)
        {
            let at = pos2(
                (p.x - rect.left()) / rect.width() * w as f32,
                (p.y - rect.top()) / rect.height() * h as f32,
            );
            events.push(MonitorEvent::PictureDoubleClicked(at));
        }
        // 소스 모니터는 화면을 끌면 표시한 구간의 비디오와 오디오를 타임라인으로 가져간다(FilmCraft와 같다).
        if let Some((video, audio)) = input.drag.filter(|_| input.total > 0) {
            let response = ui.interact(picture_area, Id::unique(("monitor-picture", self.kind)), Sense::drag());
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t!("화면을 끌어 타임라인에 놓기")));
            if response.drag_started_by(egui::PointerButton::Primary) {
                events.push(MonitorEvent::DragSource { video, audio });
            }
        }

        // 1줄: 타임코드, 확대, 해상도, 길이.
        let row_top = full.bottom() - controls + 2.0;
        let row = Rect::from_min_max(
            pos2(full.left() + 14.0, row_top),
            pos2(full.right() - 14.0, row_top + 26.0),
        );
        if let Some(rate) = input.rate.filter(|_| input.total > 0) {
            painter.text(
                pos2(row.left(), row.center().y),
                Align2::LEFT_CENTER,
                smpte(input.position, rate),
                theme::timecode(),
                theme::timecode_color(),
            );
            let (start, end) = self.marked(input);
            painter.text(
                pos2(row.right(), row.center().y),
                Align2::RIGHT_CENTER,
                smpte(end - start, rate),
                theme::timecode(),
                theme::text_dim(),
            );
        }
        let lists = if stacked {
            Rect::from_min_max(pos2(row.left(), row.bottom()), pos2(row.right(), row.bottom() + 26.0))
        } else {
            row
        };
        let zoom_rect = if stacked {
            Rect::from_min_size(pos2(lists.left(), lists.top() + 1.0), vec2(70.0, 24.0))
        } else {
            Rect::from_min_size(pos2(row.left() + 116.0, row.top() + 1.0), vec2(70.0, 24.0))
        };
        let zoom_label = match self.zoom {
            Zoom::Fit => t!("맞춤").to_string(),
            Zoom::Percent(p) => format!("{p}%"),
        };
        let kind = self.kind;
        dropdown(ui, zoom_rect, &zoom_label, ("zoom", kind), |ui| {
            if ui.button(t!("맞춤")).clicked() {
                self.zoom = Zoom::Fit;
            }
            ui.separator();
            for p in ZOOMS {
                if ui.button(format!("{p}%")).clicked() {
                    self.zoom = Zoom::Percent(p);
                }
            }
        });
        let res_rect = Rect::from_min_size(pos2(lists.right() - 196.0 + 14.0, lists.top() + 1.0), vec2(62.0, 24.0));
        let res_label = resolution_label(self.resolution);
        let mut chosen = None;
        dropdown(ui, res_rect, &res_label, ("resolution", kind), |ui| {
            for r in RESOLUTIONS {
                if ui.button(resolution_label(r)).clicked() {
                    chosen = Some(r);
                }
            }
        });
        if let Some(r) = chosen {
            self.resolution = r;
            events.push(MonitorEvent::Resolution(r));
        }
        // 확대와 해상도 사이에 끌기 단추(자리가 있을 때).
        if let Some((video, audio)) = input.drag.filter(|_| input.total > 0)
            && res_rect.left() > zoom_rect.right() + 12.0
        {
            let room = Rect::from_min_max(
                pos2(zoom_rect.right() + 6.0, zoom_rect.top()),
                pos2(res_rect.left() - 6.0, zoom_rect.bottom()),
            );
            drag_buttons(ui, room, video, audio, &mut events);
        }

        // 작은 눈금자와 확대 막대.
        let settings_bottom = lists.bottom();
        let ruler = Rect::from_min_max(
            pos2(full.left() + 14.0, settings_bottom + 2.0),
            pos2(full.right() - 14.0, settings_bottom + 24.0),
        );
        let bar = Rect::from_min_max(
            pos2(ruler.left(), ruler.bottom() + 2.0),
            pos2(ruler.right(), ruler.bottom() + 15.0),
        );
        if input.total > 0 {
            self.scrub(ui, ruler, input, &mut events);
            self.zoom_bar(ui, bar, input);
        } else {
            painter.hline(
                ruler.x_range(),
                ruler.bottom() - 1.0,
                Stroke::new(1.0, theme::separator()),
            );
        }

        // 재생 단추 줄.
        let transport = Rect::from_min_max(
            pos2(full.left(), bar.bottom() + 4.0),
            pos2(full.right(), bar.bottom() + 36.0),
        );
        self.transport(ui, transport, input, &mut events);
        events
    }

    /// 표시한 구간 `[시작, 끝 + 1)`. 표시가 없는 쪽은 처음과 끝이다.
    fn marked(&self, input: &MonitorInput<'_>) -> (i64, i64) {
        let start = input.marks.mark_in.unwrap_or(0).clamp(0, input.total);
        let end = input
            .marks
            .mark_out
            .map_or(input.total, |o| o + 1)
            .clamp(start, input.total);
        (start, end)
    }

    /// 화면을 그리고 그 사각형을 돌려준다(그릴 것이 없으면 `None`).
    fn picture(&self, painter: &Painter, area: Rect, input: &MonitorInput<'_>, zoom: Zoom) -> Option<Rect> {
        let Some((w, h)) = input.picture.filter(|_| input.total > 0) else {
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                input.empty,
                theme::ui(12.0),
                theme::text_faint(),
            );
            return None;
        };
        let size = vec2(w.max(1) as f32, h.max(1) as f32);
        let scale = match zoom {
            Zoom::Fit => (area.width() / size.x).min(area.height() / size.y),
            Zoom::Percent(p) => p as f32 / 100.0,
        };
        let target = Rect::from_center_size(area.center(), size * scale);
        let clipped = painter.with_clip_rect(area);
        if let Some(motion) = &input.motion {
            transform_box::draw_beyond(&clipped, target, motion, input.beyond.as_ref());
        }
        clipped.rect_filled(target, 0.0, theme::monitor_bg());
        // 멀티 카메라 녹화 중에는 고른 카메라의 칸을 보인다.
        let live = input
            .cameras
            .as_ref()
            .and_then(|g| Some((g.texture?, tile_uv(g.live?, g.columns))));
        let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        if let Some((texture, uv)) = live.or(input.texture.map(|t| (t, full))) {
            clipped.image(texture.id(), target, uv, Color32::WHITE);
        }
        crate::captions::paint(&clipped, target, &input.captions);
        if let Some(error) = input.error {
            let first_line = error.lines().next().unwrap_or_default();
            painter.text(
                area.center_bottom() - vec2(0.0, 12.0),
                Align2::CENTER_BOTTOM,
                tf!("미리보기를 표시하지 못했습니다: {first_line}", first_line),
                theme::ui(12.0),
                theme::DANGER,
            );
        }
        Some(target)
    }

    /// 비교 보기의 왼쪽: 기준 프레임과 그 아래 막대(기준 타임코드, 이전·다음 프레임, 재생 헤드로 설정).
    fn reference(
        &self,
        ui: &mut Ui,
        area: Rect,
        bar: Rect,
        input: &MonitorInput<'_>,
        reference: &Reference<'_>,
        events: &mut Vec<MonitorEvent>,
    ) {
        if let Some((w, h)) = input.picture {
            let size = vec2(w.max(1) as f32, h.max(1) as f32);
            let pic = Rect::from_center_size(
                area.center(),
                size * (area.width() / size.x).min(area.height() / size.y),
            );
            let painter = ui.painter().with_clip_rect(area);
            painter.rect_filled(pic, 0.0, theme::monitor_bg());
            if let Some(texture) = reference.texture {
                painter.image(
                    texture.id(),
                    pic,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            ui.interact(pic, Id::unique("compare-reference"), Sense::hover())
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t!("기준 프레임")));
        }
        let Some(rate) = input.rate else { return };
        let painter = ui.painter();
        let tc = smpte(reference.frame, rate);
        painter.text(
            pos2(bar.left() + 4.0, bar.center().y),
            Align2::LEFT_CENTER,
            tf!("기준  {tc}", tc),
            theme::ui(11.0),
            theme::text_dim(),
        );
        let last = (input.total - 1).max(0);
        let mut x = bar.right();
        for (key, tip, to) in [
            ("set", t!("기준을 재생 헤드로 설정"), input.position),
            ("next", t!("기준: 다음 프레임"), reference.frame + 1),
            ("prev", t!("기준: 이전 프레임"), reference.frame - 1),
        ] {
            let width = if key == "set" { 42.0 } else { 26.0 };
            let r = Rect::from_min_max(pos2(x - width, bar.top() + 2.0), pos2(x - 2.0, bar.bottom() - 2.0));
            x -= width;
            let response = ui
                .interact(r, Id::unique(("compare", key)), Sense::click())
                .on_hover_text(tip);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            painter.rect_filled(
                r,
                3.0,
                if response.hovered() {
                    theme::hover()
                } else {
                    theme::field_bg()
                },
            );
            match key {
                "set" => {
                    painter.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        t!("설정"),
                        theme::ui(10.5),
                        theme::text(),
                    );
                }
                _ => {
                    let icon = if key == "next" {
                        Icon::StepForward
                    } else {
                        Icon::StepBack
                    };
                    icons::paint(painter, r.shrink(2.0), icon, theme::text());
                }
            }
            if response.clicked() {
                events.push(MonitorEvent::Reference(to.clamp(0, last)));
            }
        }
    }

    /// 멀티 카메라 격자: 칸을 누르면 [`MonitorEvent::Camera`], 왼쪽 위의 녹화 단추는 녹화 켜기/끄기.
    fn camera_grid(
        &self,
        ui: &mut Ui,
        area: Rect,
        input: &MonitorInput<'_>,
        grid: &CameraGrid<'_>,
        events: &mut Vec<MonitorEvent>,
    ) {
        let painter = ui.painter().with_clip_rect(area);
        let Some((w, h)) = input.picture.filter(|_| !grid.names.is_empty()) else {
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                t!("재생 헤드에 멀티 카메라 클립 없음"),
                theme::ui(12.0),
                theme::text_faint(),
            );
            return;
        };
        let size = vec2(w.max(1) as f32, h.max(1) as f32);
        let pic = Rect::from_center_size(
            area.center(),
            size * (area.width() / size.x).min(area.height() / size.y),
        );
        painter.rect_filled(pic, 0.0, theme::monitor_bg());
        if let Some(texture) = grid.texture {
            painter.image(
                texture.id(),
                pic,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        for (k, name) in grid.names.iter().enumerate() {
            let uv = tile_uv(k, grid.columns);
            let cell = Rect::from_min_max(pic.lerp_inside(uv.min.to_vec2()), pic.lerp_inside(uv.max.to_vec2()));
            let number = grid.first + k + 1;
            let label = tf!("카메라 {number}", number);
            let response = ui
                .interact(cell, Id::unique(("multicam-camera", k)), Sense::click())
                .on_hover_text(format!("{label} — {name}"));
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            if response.clicked() {
                events.push(MonitorEvent::Camera(k));
            }
            if response.hovered() {
                painter.rect_stroke(
                    cell.shrink(1.0),
                    0.0,
                    Stroke::new(1.0, Color32::from_white_alpha(90)),
                    StrokeKind::Inside,
                );
            }
            if grid.shown == Some(k) {
                let color = if grid.recording { theme::DANGER } else { theme::WARNING };
                painter.rect_stroke(cell.shrink(1.5), 0.0, Stroke::new(3.0, color), StrokeKind::Inside);
            }
            let galley = painter.layout_no_wrap(format!("{number}  {name}"), theme::ui(11.0), Color32::WHITE);
            let tag = Rect::from_min_size(
                cell.left_bottom() + vec2(6.0, -galley.size().y - 8.0),
                galley.size() + vec2(8.0, 4.0),
            );
            painter.rect_filled(tag, 3.0, Color32::from_black_alpha(160));
            painter.galley(tag.min + vec2(4.0, 2.0), galley, Color32::WHITE);
        }
        // 녹화 켜기/끄기(0).
        let button = Rect::from_min_size(pic.min + vec2(8.0, 8.0), vec2(64.0, 18.0));
        let response = ui
            .interact(button, Id::unique("multicam-record"), Sense::click())
            .on_hover_text(t!("멀티 카메라 녹화 켬/끔(0)"));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("멀티 카메라 녹화 켜기/끄기")));
        let dot = match (grid.recording, grid.armed) {
            (true, _) => theme::DANGER,
            (false, true) => theme::DANGER.gamma_multiply(0.6),
            _ => theme::text_faint(),
        };
        painter.rect_filled(button, 3.0, Color32::from_black_alpha(140));
        painter.circle_filled(button.left_center() + vec2(9.0, 0.0), 4.5, dot);
        painter.text(
            button.left_center() + vec2(18.0, 0.0),
            Align2::LEFT_CENTER,
            if grid.recording { "REC" } else { t!("녹화") },
            theme::ui(10.5),
            Color32::WHITE,
        );
        if response.clicked() {
            events.push(MonitorEvent::Command(Command::MulticamRecord));
        }
        // 카메라가 한 쪽을 넘으면 쪽 넘기기: ‹ 1/2 ›.
        let (page, pages) = grid.page;
        if pages > 1 {
            let bar = Rect::from_min_size(pic.right_top() + vec2(-92.0, 8.0), vec2(84.0, 18.0));
            painter.rect_filled(bar, 3.0, Color32::from_black_alpha(140));
            painter.text(
                bar.center(),
                Align2::CENTER_CENTER,
                format!("{}/{pages}", page + 1),
                theme::ui(10.5),
                Color32::WHITE,
            );
            let turns = [
                (t!("이전 카메라 쪽"), "‹", bar.left(), -1, page > 0),
                (t!("다음 카메라 쪽"), "›", bar.right() - 22.0, 1, page + 1 < pages),
            ];
            for (name, arrow, left, by, enabled) in turns {
                let button = Rect::from_min_size(pos2(left, bar.top()), vec2(22.0, bar.height()));
                let sense = if enabled { Sense::click() } else { Sense::hover() };
                let response = ui
                    .interact(button, Id::unique(("multicam-page", by)), sense)
                    .on_hover_text(name);
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
                let color = match (enabled, response.hovered()) {
                    (false, _) => theme::text_faint(),
                    (true, true) => Color32::WHITE,
                    (true, false) => theme::text_dim(),
                };
                painter.text(button.center(), Align2::CENTER_CENTER, arrow, theme::ui(13.0), color);
                if response.clicked() {
                    events.push(MonitorEvent::CameraPage(by));
                }
            }
        }
    }

    /// 작은 눈금자의 보이는 구간(프레임).
    fn view(&self, total: i64) -> (f64, f64) {
        let total = total.max(1) as f64;
        self.range
            .map_or((0.0, total), |(a, b)| (a.clamp(0.0, total), b.clamp(0.0, total)))
    }

    /// 작은 눈금자: 눈금, 시작·끝 구간, 재생 헤드. 누르거나 끌면 그 프레임으로 간다.
    /// 시작·끝 손잡이를 끌면 표시를 옮기고, 두 표시가 있으면 구간째 옮긴다.
    fn scrub(&mut self, ui: &mut Ui, ruler: Rect, input: &MonitorInput<'_>, events: &mut Vec<MonitorEvent>) {
        let painter = ui.painter().with_clip_rect(ruler.expand2(vec2(6.0, 0.0)));
        let (v0, v1) = self.view(input.total);
        let x_of = |frame: f64| ruler.left() + ((frame - v0) / (v1 - v0).max(1e-9)) as f32 * ruler.width();
        let frame_at = |x: f32| (v0 + f64::from((x - ruler.left()) / ruler.width()) * (v1 - v0)).floor() as i64;

        // 눈금: 작은 것은 12점, 큰 것은 110점 이상 떨어지게.
        if let Some(rate) = input.rate {
            let per_frame = f64::from(ruler.width()) / (v1 - v0).max(1.0);
            let base = rate.as_f64().round().max(1.0) as i64;
            let steps = [
                1,
                2,
                5,
                10,
                base,
                base * 2,
                base * 5,
                base * 10,
                base * 30,
                base * 60,
                base * 300,
                base * 600,
            ];
            let major = steps
                .iter()
                .copied()
                .find(|s| *s as f64 * per_frame >= 110.0)
                .unwrap_or(base * 3600);
            let minor = (1..=9)
                .rev()
                .filter(|k| major % k == 0)
                .map(|k| major / k)
                .find(|m| *m as f64 * per_frame >= 12.0)
                .unwrap_or(major)
                .max(1);
            let mut f = (v0 as i64 / minor) * minor;
            while (f as f64) <= v1 {
                let h = if f % major == 0 { 8.0 } else { 3.5 };
                let x = x_of(f as f64);
                painter.line_segment(
                    [pos2(x, ruler.bottom() - h), pos2(x, ruler.bottom())],
                    Stroke::new(1.0, theme::text_faint()),
                );
                f += minor;
            }
        }

        // 시작·끝 구간과 괄호.
        let has_marks = !input.marks.is_empty() || self.kind == MonitorKind::Source;
        let shown_marks = self.dragged_marks(input).unwrap_or(input.marks);
        let start = shown_marks.mark_in.unwrap_or(0);
        let end = shown_marks.mark_out.map_or(input.total, |o| o + 1);
        let (sx, ex) = (x_of(start as f64), x_of(end as f64));
        if has_marks {
            painter.rect_filled(
                Rect::from_min_max(pos2(sx, ruler.top() + 8.0), pos2(ex, ruler.bottom())),
                0.0,
                Color32::from_rgba_unmultiplied(0x5c, 0x5c, 0x5c, 128),
            );
            for (x, opens_right) in [(sx, true), (ex, false)] {
                let d = if opens_right { 3.0 } else { -3.0 };
                let (top, mid, bottom) = (
                    ruler.top() + 8.0,
                    (ruler.top() + 8.0 + ruler.bottom()) / 2.0,
                    ruler.bottom(),
                );
                painter.add(Shape::line(
                    vec![
                        pos2(x + d, top),
                        pos2(x, top + 2.0),
                        pos2(x, mid - 1.5),
                        pos2(x - d, mid),
                        pos2(x, mid + 1.5),
                        pos2(x, bottom - 2.0),
                        pos2(x + d, bottom),
                    ],
                    Stroke::new(1.0, theme::playhead()),
                ));
            }
        }

        // 마커: 7×10점 오각형(범위 마커는 7점 띠와 양 끝의 반쪽). 재생 헤드가 그 위를 덮는다(FilmCraft와 같다).
        // 자리는 보이는 구간 안으로 자른다. 확대한 눈금자 밖의 마커는 그리지 않고, 확대하지 않은 쪽 끝을 넘은 점
        // 마커는 그 끝에 둔다(범위 마커의 깃발은 보이는 구간 안일 때만).
        let marker_x = |frame: i64| x_of((frame as f64).clamp(v0, v1));
        let within = |frame: i64| (v0..=v1).contains(&(frame as f64));
        let total = input.total.max(1) as f64;
        let shows = |frame: i64| {
            let f = frame as f64;
            (f >= v0 || v0 <= 0.0) && (f <= v1 || v1 >= total)
        };
        let glyph = |frame: i64| Rect::from_min_size(pos2(marker_x(frame) - 3.5, ruler.top()), vec2(7.0, 10.0));
        for m in &input.markers {
            if m.len > 0 {
                let end = m.at + m.len;
                let band = Rect::from_min_max(
                    pos2(marker_x(m.at), ruler.top()),
                    pos2(marker_x(end), ruler.top() + 7.0),
                );
                if band.width() > 0.0 {
                    painter.rect_filled(band, 0.0, m.color.gamma_multiply(0.6));
                }
                if within(m.at) {
                    markers::glyph(&painter, glyph(m.at), 3.0, Part::Left, m.color);
                }
                if within(end) {
                    markers::glyph(&painter, glyph(end), 3.0, Part::Right, m.color);
                }
            } else if shows(m.at) {
                markers::glyph(&painter, glyph(m.at), 3.0, Part::Whole, m.color);
            }
        }

        // 재생 헤드.
        let px = x_of(input.position as f64);
        painter.add(Shape::convex_polygon(
            vec![
                pos2(px - 5.5, ruler.bottom() - 11.0),
                pos2(px + 5.5, ruler.bottom() - 11.0),
                pos2(px + 5.5, ruler.bottom() - 6.0),
                pos2(px, ruler.bottom() - 2.0),
                pos2(px - 5.5, ruler.bottom() - 6.0),
            ],
            theme::playhead(),
            Stroke::NONE,
        ));
        painter.line_segment(
            [pos2(px, ruler.top()), pos2(px, ruler.bottom())],
            Stroke::new(1.0, theme::playhead()),
        );

        // 입력.
        let id = Id::unique(("monitor-ruler", self.kind));
        let response = ui.interact(ruler, id, Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, t!("재생 헤드")));
        // 마커 깃발(8×10점, 범위 마커는 끝에도): 누르면 시작으로 가고, 두 번 누르면 마커 편집, 오른쪽 단추는 마커
        // 메뉴. 눈금자보다 나중에 두어 눈금자보다 먼저 누름을 받는다.
        for m in &input.markers {
            let end = (m.len > 0).then_some(m.at + m.len);
            for (n, at) in std::iter::once(m.at).chain(end).enumerate() {
                if !(if end.is_some() { within(at) } else { shows(at) }) {
                    continue;
                }
                let x = marker_x(at);
                let rect = Rect::from_min_max(pos2(x - 4.0, ruler.top()), pos2(x + 4.0, ruler.top() + 10.0));
                let flag = ui.interact(rect, Id::unique(("monitor-marker", self.kind, m.id, n)), Sense::click());
                let name = if m.name.is_empty() {
                    tc!("marker", "마커")
                } else {
                    m.name.as_str()
                };
                flag.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                if flag.clicked() && m.at != input.position {
                    events.push(MonitorEvent::Seek(m.at));
                }
                if flag.double_clicked() {
                    events.push(MonitorEvent::Marker(m.id, MarkerAction::Edit));
                }
                flag.context_menu(|ui| {
                    if let Some(action) = markers::owned_menu(ui, m.label) {
                        events.push(MonitorEvent::Marker(m.id, action));
                    }
                });
            }
        }
        let near = |p: Pos2, x: f32| (p.x - x).abs() <= HANDLE_PX / 2.0;
        if has_marks
            && let Some(p) = response.hover_pos()
            && (near(p, sx) || near(p, ex))
        {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            let x = if near(p, sx) { sx } else { ex };
            painter.line_segment(
                [pos2(x, ruler.top()), pos2(x, ruler.bottom())],
                Stroke::new(2.0, theme::TRIM_RIPPLE),
            );
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) && self.marks_drag.is_some() {
            self.marks_drag = None;
            self.drag_to = None;
        }
        if response.drag_started()
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            let both = input.marks.mark_in.is_some() && input.marks.mark_out.is_some();
            self.marks_drag = if has_marks && near(p, sx) {
                Some(MarksDrag::In)
            } else if has_marks && near(p, ex) {
                Some(MarksDrag::Out)
            } else if both && p.x > sx && p.x < ex && p.y < ruler.top() + 8.0 + (ruler.height() - 8.0) / 2.0 {
                Some(MarksDrag::Band(frame_at(p.x), start, end - 1))
            } else {
                None
            };
        }
        let pointer = response.interact_pointer_pos();
        if self.marks_drag.is_some() {
            if let Some(p) = pointer {
                self.drag_to = Some(frame_at(p.x).clamp(0, input.total - 1));
            }
            if response.drag_stopped() {
                if let Some(marks) = self.dragged_marks(input) {
                    events.push(MonitorEvent::Marks(marks));
                }
                self.marks_drag = None;
                self.drag_to = None;
            }
        } else if let Some(p) = pointer.filter(|_| response.clicked() || response.dragged()) {
            let at = frame_at(p.x).clamp(0, input.total - 1);
            if at != input.position {
                events.push(MonitorEvent::Seek(at));
            }
        }
    }

    /// 끄는 중인 표시(놓기 전의 모습).
    fn dragged_marks(&self, input: &MonitorInput<'_>) -> Option<Marks<i64>> {
        let (drag, to) = (self.marks_drag?, self.drag_to?);
        let last = input.total - 1;
        let current_in = input.marks.mark_in.unwrap_or(0);
        let current_out = input.marks.mark_out.unwrap_or(last);
        Some(match drag {
            MarksDrag::In => Marks {
                mark_in: Some(to.min(current_out)),
                mark_out: input
                    .marks
                    .mark_out
                    .or((self.kind == MonitorKind::Source).then_some(last)),
            },
            MarksDrag::Out => Marks {
                mark_in: input.marks.mark_in.or((self.kind == MonitorKind::Source).then_some(0)),
                mark_out: Some(to.max(current_in)),
            },
            MarksDrag::Band(grab, a, b) => {
                let shift = (to - grab).clamp(-a, last - b);
                Marks {
                    mark_in: Some(a + shift),
                    mark_out: Some(b + shift),
                }
            }
        })
    }

    /// 확대 막대: 작은 눈금자가 보여 주는 구간. 끌면 옮기고, 양 끝 손잡이를 끌면 확대한다.
    fn zoom_bar(&mut self, ui: &mut Ui, bar: Rect, input: &MonitorInput<'_>) {
        let total = input.total.max(1) as f64;
        let (v0, v1) = self.view(input.total);
        let painter = ui.painter().clone();
        painter.rect_filled(bar, bar.height() / 2.0, theme::separator());
        let to_x = |f: f64| bar.left() + (f / total) as f32 * bar.width();
        let (mut left, mut right) = (to_x(v0), to_x(v1));
        if right - left < 34.0 {
            let mid = (left + right) / 2.0;
            (left, right) = (mid - 17.0, mid + 17.0);
        }
        let thumb = Rect::from_min_max(pos2(left, bar.top()), pos2(right, bar.bottom()));
        let handles = [thumb.left() + 4.5, thumb.right() - 4.5];
        let id = Id::unique(("monitor-zoom-bar", self.kind));
        let response = ui.interact(bar, id, Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ScrollBar, true, t!("확대 막대")));
        if response.drag_started()
            && let Some(p) = response.interact_pointer_pos()
        {
            let handle = handles.iter().position(|h| (p.x - h).abs() <= 6.0);
            ui.ctx().memory_mut(|m| m.data.insert_temp(id, handle));
        }
        if response.dragged() {
            let handle = ui.ctx().memory(|m| m.data.get_temp::<Option<usize>>(id)).flatten();
            let df = f64::from(response.drag_delta().x / bar.width()) * total;
            let (mut a, mut b) = (v0, v1);
            match handle {
                Some(0) => a = (a + df).clamp(0.0, b - 1.0),
                Some(_) => b = (b + df).clamp(a + 1.0, total),
                None => {
                    let shift = df.clamp(-a, total - b);
                    a += shift;
                    b += shift;
                }
            }
            self.range = if a <= 0.0 && b >= total { None } else { Some((a, b)) };
        } else if response.clicked()
            && let Some(p) = response.interact_pointer_pos()
            && !thumb.contains(p)
        {
            let span = v1 - v0;
            let center = f64::from((p.x - bar.left()) / bar.width()) * total;
            let a = (center - span / 2.0).clamp(0.0, total - span);
            self.range = Some((a, a + span));
        }
        // 재생 중이면 재생 헤드를 따라간다.
        if input.playing && self.range.is_some() {
            let span = v1 - v0;
            let at = input.position as f64;
            if at < v0 || at > v1 {
                let a = at.clamp(0.0, (total - span).max(0.0));
                self.range = Some((a, a + span));
            }
        }
        let hovered = response.hovered() || response.dragged();
        painter.rect_filled(
            thumb,
            bar.height() / 2.0,
            if hovered {
                theme::scroll_thumb_hover()
            } else {
                theme::scroll_thumb()
            },
        );
        for x in handles {
            painter.circle(
                pos2(x, thumb.center().y),
                4.5,
                theme::panel_bg(),
                Stroke::new(1.5, theme::text()),
            );
        }
    }

    /// 재생 단추 줄(28×28, 6점 간격). 소스 모니터는 삽입·덮어쓰기, 프로그램 모니터는 구간 삭제 두 가지, 끝에
    /// 프레임 내보내기. 프로그램 모니터는 줄의 오른쪽 끝에 전체 화면 단추가 있다.
    fn transport(&self, ui: &mut Ui, row: Rect, input: &MonitorInput<'_>, events: &mut Vec<MonitorEvent>) {
        let play = if input.playing { Icon::Pause } else { Icon::Play };
        let common: [(Icon, Command, &str); 8] = [
            (Icon::Marker, Command::AddMarker, t!("마커 추가(M)")),
            (Icon::MarkIn, Command::MarkIn, t!("시작 표시(I)")),
            (Icon::MarkOut, Command::MarkOut, t!("끝 표시(O)")),
            (Icon::GoToIn, Command::GoToIn, t!("시작 표시로 이동(Shift+I)")),
            (Icon::StepBack, Command::StepBack, t!("1프레임 뒤로(Left)")),
            (play, Command::PlayStop, t!("재생/정지 전환(Space)")),
            (Icon::StepForward, Command::StepForward, t!("1프레임 앞으로(Right)")),
            (Icon::GoToOut, Command::GoToOut, t!("끝 표시로 이동(Shift+O)")),
        ];
        // 끝에 프레임 내보내기(사진기, FilmCraft와 같다).
        let camera = (Icon::Camera, Command::ExportFrame, t!("프레임 내보내기"));
        let extra: [(Icon, Command, &str); 3] = match self.kind {
            MonitorKind::Source => [
                (Icon::Insert, Command::Insert, t!("삽입(,)")),
                (Icon::Overwrite, Command::Overwrite, t!("덮어쓰기(.)")),
                camera,
            ],
            MonitorKind::Program => [
                (Icon::Lift, Command::Lift, t!("구간 삭제 (간격 유지) (;)")),
                (Icon::Extract, Command::Extract, t!("구간 삭제 (간격 닫기) (')")),
                camera,
            ],
        };
        let buttons: Vec<_> = common.into_iter().chain(extra).collect();
        let count = buttons.len() as f32;
        let gap = if count * 28.0 + (count - 1.0) * 6.0 <= row.width() - 46.0 {
            6.0
        } else {
            2.0
        };
        let width = count * 28.0 + (count - 1.0) * gap;
        let mut x = row.center().x - 15.0 - width / 2.0;
        let mut placed: Vec<(Rect, Icon, Command, &str)> = Vec::new();
        // 전체 화면 단추(유튜브처럼 오른쪽 끝). 좁으면 가운데 단추들을 왼쪽으로 민다.
        if self.kind == MonitorKind::Program {
            let r = Rect::from_min_size(pos2(row.right() - 14.0 - 28.0, row.top() + 2.0), vec2(28.0, 28.0));
            x -= (x + width - (r.left() - 6.0)).max(0.0);
            placed.push((
                r,
                Icon::Fullscreen,
                Command::FullScreenProgram,
                t!("프로그램 모니터 전체 화면"),
            ));
        }
        for (icon, command, tip) in buttons {
            placed.push((
                Rect::from_min_size(pos2(x, row.top() + 2.0), vec2(28.0, 28.0)),
                icon,
                command,
                tip,
            ));
            x += 28.0 + gap;
        }
        let painter = ui.painter().clone();
        for (r, icon, command, tip) in placed {
            let enabled = input.total > 0 && (input.enabled)(command);
            let response = ui
                .interact(r, Id::unique(("monitor-button", self.kind, tip)), Sense::click())
                .on_hover_text(tip);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
            if response.hovered() && enabled {
                painter.rect_filled(r, 4.0, theme::hover());
            }
            let size = if matches!(icon, Icon::Play | Icon::Pause) {
                20.0
            } else {
                18.0
            };
            let color = if !enabled {
                theme::text_faint()
            } else if response.hovered() {
                theme::text()
            } else {
                theme::text_dim()
            };
            icons::paint(
                &painter,
                Rect::from_center_size(r.center(), vec2(size, size)),
                icon,
                color,
            );
            if response.clicked() && enabled {
                events.push(MonitorEvent::Command(command));
            }
        }
    }
}

/// 소스 모니터의 끌기 단추: 비디오만, 오디오만, 둘 다. 끌면 표시한 구간을 타임라인으로 가져간다
/// (FilmCraft의 `source_drag.rs`와 같다).
fn drag_buttons(ui: &mut Ui, row: Rect, video: bool, audio: bool, events: &mut Vec<MonitorEvent>) {
    let buttons = [
        (t!("비디오만 끌기"), true, false, video),
        (t!("오디오만 끌기"), false, true, audio),
        (t!("비디오와 오디오 끌기"), true, true, video && audio),
    ];
    let gap = 4.0_f32.min(row.width() / 12.0);
    let width = ((row.width() - gap * 2.0) / 3.0).clamp(1.0, 32.0);
    let left = row.center().x - (width * 3.0 + gap * 2.0) * 0.5;
    let painter = ui.painter().clone();
    for (i, (label, v, a, enabled)) in buttons.into_iter().enumerate() {
        let rect = Rect::from_min_size(
            pos2(left + i as f32 * (width + gap), row.top()),
            vec2(width, row.height()),
        );
        let response = ui
            .add_enabled_ui(enabled, |ui| {
                ui.interact(rect, Id::unique(("source-drag", i)), Sense::drag())
            })
            .inner;
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
        if response.hovered() || response.dragged() {
            painter.rect_filled(rect, 2.0, theme::hover());
        }
        let color = if !enabled {
            theme::text_faint()
        } else if response.hovered() {
            theme::text()
        } else {
            theme::text_dim()
        };
        let icon = rect.shrink(4.0);
        if v && a {
            let half = icon.width() * 0.5;
            icons::paint(
                &painter,
                Rect::from_min_size(icon.min, vec2(half, icon.height())),
                Icon::Film,
                color,
            );
            icons::paint(
                &painter,
                Rect::from_min_size(pos2(icon.left() + half, icon.top()), vec2(half, icon.height())),
                Icon::Audio,
                color,
            );
        } else {
            icons::paint(&painter, icon, if v { Icon::Film } else { Icon::Audio }, color);
        }
        // Windows는 잡기 커서가 십자 화살표라 손가락 커서를 쓴다(FilmCraft와 같다).
        let (hover, grabbing) = if cfg!(windows) {
            (CursorIcon::PointingHand, CursorIcon::PointingHand)
        } else {
            (CursorIcon::Grab, CursorIcon::Grabbing)
        };
        let response = response.on_hover_cursor(hover).on_hover_text(label);
        if response.dragged() {
            ui.ctx().set_cursor_icon(grabbing);
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            events.push(MonitorEvent::DragSource { video: v, audio: a });
        }
    }
}

fn resolution_label(divisor: u32) -> String {
    match divisor {
        1 => t!("전체").to_string(),
        d => format!("1/{d}"),
    }
}

/// FilmCraft의 목록 단추: 어두운 칸에 테두리, 글자와 오른쪽 꺾쇠.
fn dropdown(ui: &mut Ui, rect: Rect, label: &str, salt: (&str, MonitorKind), menu: impl FnOnce(&mut Ui)) {
    let id = Id::unique(("monitor-dropdown", salt.0, salt.1));
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, theme::field_bg());
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(
            1.0,
            if response.hovered() {
                theme::pressed()
            } else {
                theme::field_border()
            },
        ),
        StrokeKind::Inside,
    );
    painter.text(
        pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::ui(12.0),
        theme::text(),
    );
    let c = pos2(rect.right() - 11.0, rect.center().y);
    painter.add(Shape::convex_polygon(
        vec![
            pos2(c.x - 4.5, c.y - 2.0),
            pos2(c.x + 4.5, c.y - 2.0),
            pos2(c.x, c.y + 2.5),
        ],
        theme::text_dim(),
        Stroke::NONE,
    ));
    egui::Popup::menu(&response).show(|ui| {
        theme::menu_style(ui.style_mut());
        menu(ui);
    });
}
