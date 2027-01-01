//! 타임라인 패널: 타임코드와 도구 단추, 눈금자, 트랙 헤더, 클립, 재생 헤드, 스크롤 막대.
//!
//! 배치, 치수, 색, 조작은 FilmCraft의 타임라인(`crates/ui-egui/src/panels/timeline.rs`와
//! `timeline/`)을 따른다. 그리기와 입력 해석만 하고, 바꿀 것은 [`TimelineEvent`]로 돌려준다.

mod automation;
mod captions;
mod draw;
mod headers;
mod interact;
mod layout;
mod scrollbars;
mod speed;
mod volume;

use eframe::egui::{Align2, Pos2, Rect, Sense, Ui, pos2};
use katarina_core::{
    AssetId, CaptionId, ClipId, EditCommand, Lane, Project, SeqFrame, Sequence, Tick, TrackId, TrackKind, TransitionId,
};
use katarina_i18n::t;

use crate::icons::Icon;
use crate::menu::Command;
use crate::overview::OverviewCache;
use crate::theme;
use layout::Layout;

/// 위쪽 칸(타임코드와 도구 단추 / 눈금자)의 높이.
const TOP_H: f32 = 58.0;
const RULER_H: f32 = 44.0;
const SCROLLBAR: f32 = 17.0;
/// 비디오 칸과 오디오 칸 사이.
const DIVIDER: f32 = 5.0;
const HEADER_W: f32 = 204.0;
const VIDEO_H: f32 = 60.0;
const AUDIO_H: f32 = 56.0;
/// 스냅되는 거리(점).
const SNAP_PX: f32 = 9.0;
/// 편집점을 잡는 거리(점). 클립 폭의 1/3을 넘지 않는다.
const EDGE_PX: f32 = 7.0;
/// 처음 확대 정도(초당 점)와 한도.
const DEFAULT_PPS: f64 = 40.0;
const MAX_PPS: f64 = 24_000.0;
/// `=`·`-` 한 번의 배율과 `\`가 시퀀스를 맞추는 폭의 비율.
const ZOOM_STEP: f64 = 1.6;
const FIT_FRACTION: f64 = 0.94;
/// 마우스 휠 한 줄(점).
const WHEEL_LINE: f32 = 40.0;

/// 타임라인에서 쓰는 도구(FilmCraft의 도구 패널과 같은 순서).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tool {
    #[default]
    Selection,
    TrackSelectForward,
    TrackSelectBackward,
    Ripple,
    Rolling,
    /// 속도 조정 도구: 클립 끝을 끌면 새 길이에 맞게 속도가 바뀐다.
    RateStretch,
    /// 리믹스 도구: 음악 클립의 끝을 끌면 박자에 맞춰 새 길이로 리믹스한다.
    Remix,
    Razor,
    Slip,
    Slide,
    Hand,
    Zoom,
    /// 그래픽 도구: 프로그램 모니터에 그린다(타임라인에서는 선택 도구처럼 움직인다).
    Pen,
    Rectangle,
    Ellipse,
    Type,
    VerticalType,
}

impl Tool {
    /// 도구 패널의 묶음. 둘 이상인 묶음은 펼침 메뉴로 고른다.
    pub const GROUPS: &[&[Tool]] = &[
        &[Tool::Selection],
        &[Tool::TrackSelectForward, Tool::TrackSelectBackward],
        &[Tool::Ripple, Tool::Rolling, Tool::RateStretch, Tool::Remix],
        &[Tool::Razor],
        &[Tool::Slip, Tool::Slide],
        &[Tool::Pen, Tool::Rectangle, Tool::Ellipse],
        &[Tool::Hand, Tool::Zoom],
        &[Tool::Type, Tool::VerticalType],
    ];

    /// 프로그램 모니터에 그래픽을 그리는 도구인지.
    pub fn is_graphics(self) -> bool {
        matches!(
            self,
            Tool::Pen | Tool::Rectangle | Tool::Ellipse | Tool::Type | Tool::VerticalType
        )
    }

    /// 타임라인에서 쓰는 도구: 그래픽 도구는 선택 도구처럼 움직인다.
    pub fn in_timeline(self) -> Tool {
        if self.is_graphics() { Tool::Selection } else { self }
    }

    pub fn icon(self) -> Icon {
        match self {
            Tool::Selection => Icon::Selection,
            Tool::TrackSelectForward => Icon::TrackSelectForward,
            Tool::TrackSelectBackward => Icon::TrackSelectBackward,
            Tool::Ripple => Icon::Ripple,
            Tool::Rolling => Icon::Rolling,
            Tool::RateStretch => Icon::RateStretch,
            Tool::Remix => Icon::Remix,
            Tool::Razor => Icon::Razor,
            Tool::Slip => Icon::Slip,
            Tool::Slide => Icon::Slide,
            Tool::Hand => Icon::Hand,
            Tool::Zoom => Icon::Zoom,
            Tool::Pen => Icon::Pen,
            Tool::Rectangle => Icon::Rectangle,
            Tool::Ellipse => Icon::Ellipse,
            Tool::Type => Icon::Type,
            Tool::VerticalType => Icon::VerticalType,
        }
    }

    /// 도구를 고르는 명령(단축키가 붙어 있다).
    pub fn command(self) -> Command {
        Command::Tool(self)
    }

    /// FilmCraft의 한국어 이름.
    pub fn name(self) -> &'static str {
        match self {
            Tool::Selection => t!("선택 도구"),
            Tool::TrackSelectForward => t!("앞으로 트랙 선택 도구"),
            Tool::TrackSelectBackward => t!("뒤로 트랙 선택 도구"),
            Tool::Ripple => t!("잔물결 편집 도구"),
            Tool::Rolling => t!("롤링 편집 도구"),
            Tool::RateStretch => t!("속도 조정 도구"),
            Tool::Remix => t!("리믹스 도구"),
            Tool::Razor => t!("자르기 도구"),
            Tool::Slip => t!("밀어넣기 도구"),
            Tool::Slide => t!("밀기 도구"),
            Tool::Hand => t!("손 도구"),
            Tool::Zoom => t!("확대/축소 도구"),
            Tool::Pen => t!("펜 도구"),
            Tool::Rectangle => t!("사각형 도구"),
            Tool::Ellipse => t!("타원 도구"),
            Tool::Type => t!("문자 도구"),
            Tool::VerticalType => t!("세로 문자 도구"),
        }
    }

    /// 상태 표시줄의 사용법.
    pub fn hint(self) -> &'static str {
        match self {
            Tool::Selection => {
                t!(
                    "선택 도구: 클립을 눌러 선택하고 끌어서 옮깁니다. 끝을 끌면 다듬고, ⌘는 리플, ⌘⇧는 롤링, ⌥는 복사입니다."
                )
            }
            Tool::TrackSelectForward => {
                t!("앞으로 트랙 선택 도구: 누른 자리부터 뒤쪽 클립을 모두 고릅니다. ⇧는 그 트랙만.")
            }
            Tool::TrackSelectBackward => {
                t!("뒤로 트랙 선택 도구: 누른 자리까지 앞쪽 클립을 모두 고릅니다. ⇧는 그 트랙만.")
            }
            Tool::Ripple => t!("잔물결 편집 도구: 클립 끝을 끌면 뒤쪽 클립이 따라 움직입니다."),
            Tool::Rolling => t!("롤링 편집 도구: 붙은 두 클립 사이 편집점을 옮깁니다."),
            Tool::RateStretch => {
                t!("속도 조정 도구: 클립 끝을 끌면 새 길이에 맞게 속도가 바뀝니다. ⌥는 연결 클립을 빼고 바꿉니다.")
            }
            Tool::Remix => t!("리믹스 도구: 음악 클립의 오른쪽 끝을 끌면 박자에 맞춰 새 길이로 리믹스합니다."),
            Tool::Razor => t!("자르기 도구: 클립을 누른 자리에서 자릅니다. ⇧는 모든 트랙을 자릅니다."),
            Tool::Slip => t!("밀어넣기 도구: 자리는 그대로 두고 클립에 보이는 구간을 옮깁니다."),
            Tool::Slide => t!("밀기 도구: 클립을 옮기고 앞뒤 클립 길이를 맞춥니다."),
            Tool::Hand => t!("손 도구: 끌어서 타임라인을 옆으로 옮깁니다."),
            Tool::Zoom => t!("확대/축소 도구: 누르면 확대하고, ⌥를 누르고 누르면 축소합니다."),
            Tool::Pen => {
                t!("펜 도구: 프로그램 모니터를 눌러 점을 찍고, 첫 점을 다시 누르거나 Return으로 도형을 닫습니다.")
            }
            Tool::Rectangle => t!("사각형 도구: 프로그램 모니터에서 끌어 사각형을 그립니다."),
            Tool::Ellipse => t!("타원 도구: 프로그램 모니터에서 끌어 타원을 그립니다."),
            Tool::Type => {
                t!(
                    "문자 도구: 프로그램 모니터를 누르면 포인트 텍스트, 끌면 단락 텍스트를 만듭니다. 글자를 누르면 고칩니다."
                )
            }
            Tool::VerticalType => {
                t!("세로 문자 도구: 프로그램 모니터를 누르면 세로 텍스트를 만듭니다. 글자를 누르면 고칩니다.")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimelineEvent {
    /// 재생 헤드를 이 위치로 옮긴다.
    Seek(SeqFrame),
    /// 고른 클립을 이것으로 바꾼다(연결 클립은 이미 들어 있다).
    Select(Vec<ClipId>),
    /// 편집점을 고른다(끝을 누름, `true`면 ⇧로 더하거나 뺀다).
    SelectEditPoint(katarina_core::EditPoint, bool),
    /// 트랙의 이 자리에 있는 빈 구간을 고른다(빈 곳 누르기).
    SelectGap(TrackId, SeqFrame),
    /// 전환을 고른다(`true`면 ⇧로 더하거나 뺀다).
    SelectTransition(TransitionId, bool),
    /// 메뉴 명령을 실행한다(트랙 헤더 메뉴의 트랙 추가…·삭제…).
    Command(crate::menu::Command),
    /// 전환의 길이를 입력한다(전환을 두 번 누름).
    TransitionDuration(TransitionId),
    /// 자막을 고른다(`true`면 더하거나 뺀다).
    SelectCaption(CaptionId, bool),
    /// 자막 글을 고친다(자막을 두 번 누름).
    EditCaption(CaptionId),
    /// 편집 명령을 실행한다.
    Edit(Box<EditCommand>),
    /// 클립을 소스 모니터에 연다(선택 도구로 두 번 누름).
    Open(ClipId),
    /// 끄는 동안의 편집(참이면 첫 변경, 아니면 앞 변경에 합친다).
    EditDrag(Box<EditCommand>, bool),
    /// 파일 탐색기에서 끌어 온 파일을 이 자리의 비디오·오디오 트랙에 놓는다.
    DropFiles {
        at: SeqFrame,
        video: Option<katarina_core::PlaceTrack>,
        audio: Option<katarina_core::PlaceTrack>,
    },
    /// 끌어 온 그래픽 템플릿을 놓는다(트랙이 없으면 자동으로 고른다).
    DropTemplate(SeqFrame, Option<TrackId>),
    /// 시퀀스 마커의 마커 편집을 연다(눈금자의 마커를 두 번 누름, 마커 메뉴).
    EditMarker(katarina_core::MarkerId),
    /// 오디오 트랙 헤더의 마이크: 그 트랙에 보이스오버 녹음을 시작하거나 녹음 중인 것을 멈춘다.
    RecordVoiceOver(TrackId),
    /// 리믹스 도구로 끈 음악 클립을 이 길이(프레임)로 리믹스한다.
    Remix(ClipId, i64),
}

/// 타임라인에 그릴 내용.
pub struct TimelineInput<'a> {
    pub project: &'a Project,
    /// 클립 썸네일과 파형.
    pub overview: &'a mut OverviewCache,
    /// 재생 중이면 재생 헤드가 보이도록 따라간다.
    pub playing: bool,
    pub tool: Tool,
    /// 프로젝트 패널이나 소스 모니터에서 끌어 오는 원본.
    pub dropping: Option<Dropping>,
    /// 파일 탐색기에서 끌어 온 파일: 창 위에 있으면 `Some`, 이번 프레임에 놓았으면 `Some(true)`.
    pub files: Option<bool>,
    /// 효과 패널에서 끌어 오는 전환.
    pub transition: Option<katarina_core::TransitionKind>,
    /// 효과 패널에서 끌어 오는 효과.
    pub effect: Option<katarina_core::FxKind>,
    /// 효과 패널에서 끌어 오는 효과 사전 설정.
    pub preset: Option<&'a katarina_core::EffectPreset>,
    /// 기본 그래픽 ▸ 찾아보기에서 끌어 오는 템플릿이 있다.
    pub template: bool,
    /// 복사한 클립이 있다(클립 메뉴의 특성 붙여넣기…).
    pub copied: bool,
    /// 소스 모니터에 연 원본이 있다(클립 메뉴의 소스 모니터의 클립으로 바꾸기).
    pub source_open: bool,
    /// 고른 편집점(트림 편집): 괄호로 보인다.
    pub edit_points: &'a [katarina_core::EditPoint],
    /// 눈금자 아래 렌더 막대.
    pub render_bar: &'a [BarSpan],
    /// 보이스오버를 녹음하는 트랙: 헤더의 마이크가 빨갛다.
    pub recording: Option<TrackId>,
    /// 설정 ▸ 타임라인과 설정 ▸ 트림에서 타임라인이 따르는 것.
    pub behaviour: Behaviour,
}

/// 타임라인이 따르는 설정(FilmCraft 설정 ▸ 타임라인, 설정 ▸ 트림).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Behaviour {
    /// 타임라인 재생 자동 스크롤.
    pub auto_scroll: AutoScroll,
    /// 타임라인 마우스 스크롤이 가로: 휠이 시간을 넘기고 ⌘ 휠이 트랙을 넘긴다(세로는 그 반대).
    pub wheel_sideways: bool,
    /// 스냅 사용 시 타임라인에서 재생 헤드 스냅(끄면 ⇧를 누를 때만 붙는다).
    pub snap_playhead: bool,
    /// 수정 키 없이 선택 도구로 롤 및 리플 트림 선택 허용.
    pub roll_ripple: bool,
}

/// 재생 중 재생 헤드를 따라가는 방법.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoScroll {
    /// 따라가지 않는다.
    Off,
    /// 오른쪽 끝(폭의 95%)에 닿으면 재생 헤드가 왼쪽 5%에 오게 한 쪽씩 넘긴다.
    Page,
    /// 가운데에 닿으면 재생 헤드를 가운데에 두고 계속 넘긴다.
    Smooth,
}

impl Default for Behaviour {
    /// FilmCraft의 기본값.
    fn default() -> Self {
        Self {
            auto_scroll: AutoScroll::Page,
            wheel_sideways: false,
            snap_playhead: true,
            roll_ripple: false,
        }
    }
}

/// 렌더 막대의 한 칸(시퀀스 프레임 `[start, end)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarSpan {
    pub start: SeqFrame,
    pub end: SeqFrame,
    pub state: BarState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarState {
    /// 실시간으로 재생된다.
    Yellow,
    /// 렌더해야 실시간으로 재생된다.
    Red,
    /// 렌더 파일이 있다.
    Green,
}

/// 끌어 오는 원본: 놓을 원본 구간과 놓을 것(비디오, 오디오).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dropping {
    pub asset: AssetId,
    pub source_in: Tick,
    /// 시퀀스 프레임 수.
    pub frames: i64,
    pub video: bool,
    pub audio: bool,
    /// 소스 모니터에서 비디오만·오디오만 끌었다: 그 종류의 트랙에만 놓는다.
    pub strict: bool,
}

/// 타임라인의 보기 상태와 진행 중인 끌기.
pub struct TimelineView {
    /// 초당 점.
    pps: f64,
    /// 내용 칸 왼쪽 끝의 시간(초).
    scroll: f64,
    /// 비디오 칸(아래에서부터)과 오디오 칸의 세로 스크롤.
    v_scroll: f32,
    a_scroll: f32,
    /// 비디오 칸이 차지하는 비율.
    split: f32,
    /// 다음에 그릴 때 시퀀스를 폭에 맞춘다.
    fit_pending: bool,
    /// 마지막 맞춤 뒤로 확대·스크롤하지 않았다.
    fitted: bool,
    snapping: bool,
    linked_selection: bool,
    /// 시퀀스 ▸ 연속 편집점 표시.
    show_through_edits: bool,
    drag: Option<interact::Drag>,
    /// Esc로 끌기를 취소했다. 버튼을 놓을 때까지 입력을 무시한다.
    cancelled: bool,
    /// 오른쪽 클릭 메뉴의 대상.
    menu: Option<interact::MenuTarget>,
    /// 끄는 자막.
    caption_drag: Option<captions::CaptionDrag>,
    /// 오디오 클립의 볼륨 선을 끄는 중.
    volume_drag: Option<volume::VolumeDrag>,
    /// 시간 다시 매기기를 쓰는 영상 클립의 속도 선을 끄는 중.
    speed_drag: Option<speed::SpeedDrag>,
    /// 오디오 트랙마다 클립 키프레임 대신 보이는 트랙 키프레임 줄(헤더의 ◆ 메뉴, 저장하지 않는다).
    track_lanes: automation::ShownLanes,
    /// 끄는 트랙 키프레임.
    lane_drag: Option<automation::KeyDrag>,
    /// 믹스 줄의 볼륨을 끄는 동안 잡고 있는 값(dB, 놓을 때 바꾼다).
    mix_held: Option<f64>,
    /// 이번에 그리는 재생 헤드(스냅 자리).
    last_playhead: SeqFrame,
    /// 마지막으로 그린 시퀀스의 길이(초).
    duration_seconds: f64,
    /// 마지막으로 그린 배치.
    layout: Option<Layout>,
    /// 이번에 그릴 때 따르는 설정([`TimelineInput::behaviour`]).
    behaviour: Behaviour,
    /// 이번 프레임에 끌어 온 파일이 놓일 자리 위에 있다(앱이 프레임마다 끄고 그릴 때 켠다).
    pub(crate) file_target: bool,
}

/// 시퀀스마다 기억하는 보기: 확대, 스크롤, 비디오·오디오 칸의 세로 스크롤과 나눔.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SavedView {
    pps: f64,
    scroll: f64,
    v_scroll: f32,
    a_scroll: f32,
    split: f32,
    /// 폭에 맞춘 채였다(되살릴 때 지금 폭에 다시 맞춘다).
    fitted: bool,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self {
            pps: DEFAULT_PPS,
            scroll: 0.0,
            v_scroll: 0.0,
            a_scroll: 0.0,
            split: 0.5,
            fit_pending: false,
            fitted: false,
            snapping: true,
            linked_selection: true,
            show_through_edits: false,
            drag: None,
            cancelled: false,
            menu: None,
            caption_drag: None,
            volume_drag: None,
            speed_drag: None,
            track_lanes: Default::default(),
            lane_drag: None,
            mix_held: None,
            last_playhead: SeqFrame(0),
            duration_seconds: 0.0,
            layout: None,
            behaviour: Behaviour::default(),
            file_target: false,
        }
    }
}

impl TimelineView {
    /// 지금 보기(다른 시퀀스로 갈 때 기억해 둔다).
    pub fn saved_view(&self) -> SavedView {
        SavedView {
            pps: self.pps,
            scroll: self.scroll,
            v_scroll: self.v_scroll,
            a_scroll: self.a_scroll,
            split: self.split,
            fitted: self.is_fit(),
        }
    }

    /// 다른 시퀀스를 보기 시작한다: 기억해 둔 보기를 되살리고(처음 보는 시퀀스는 폭에 맞춘다), 하던 끌기와
    /// 열린 메뉴는 버린다.
    pub fn show_sequence(&mut self, saved: Option<SavedView>) {
        match saved {
            Some(v) => {
                (self.pps, self.scroll) = (v.pps, v.scroll);
                (self.v_scroll, self.a_scroll, self.split) = (v.v_scroll, v.a_scroll, v.split);
                (self.fit_pending, self.fitted) = (v.fitted, false);
            }
            None => {
                (self.scroll, self.v_scroll, self.a_scroll) = (0.0, 0.0, 0.0);
                self.fit();
            }
        }
        self.drag = None;
        self.menu = None;
        self.caption_drag = None;
    }

    /// 재생 헤드를 중심으로 확대한다.
    pub fn zoom_in(&mut self, playhead: SeqFrame) {
        self.zoom_about_playhead(ZOOM_STEP, playhead);
    }

    pub fn zoom_out(&mut self, playhead: SeqFrame) {
        self.zoom_about_playhead(1.0 / ZOOM_STEP, playhead);
    }

    /// 시퀀스 전체를 폭의 94%에 맞춘다(다음에 그릴 때).
    pub fn fit(&mut self) {
        self.fit_pending = true;
    }

    pub fn is_fit(&self) -> bool {
        self.fit_pending || self.fitted
    }

    /// 더 축소할 수 있는지.
    pub fn can_zoom_out(&self) -> bool {
        self.layout.as_ref().is_none_or(|l| {
            let (min, _) = layout::zoom_range(l.content.width(), self.duration_seconds);
            self.pps > min * 1.0001
        })
    }

    pub fn snapping(&self) -> bool {
        self.snapping
    }

    pub fn toggle_snapping(&mut self) {
        self.snapping = !self.snapping;
    }

    pub fn linked_selection(&self) -> bool {
        self.linked_selection
    }

    pub fn toggle_linked_selection(&mut self) {
        self.linked_selection = !self.linked_selection;
    }

    pub fn show_through_edits(&self) -> bool {
        self.show_through_edits
    }

    pub fn toggle_through_edits(&mut self) {
        self.show_through_edits = !self.show_through_edits;
    }

    /// 끌기 중인지(끌기 중에는 Esc가 끌기를 취소한다).
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// 트랙(이름) 줄의 가운데 높이에서 `frame`의 한가운데에 해당하는 화면 좌표.
    pub fn lane_point(&self, sequence: &Sequence, track: &str, frame: i64) -> Option<Pos2> {
        let id = sequence.tracks().find(|t| t.name == track)?.id;
        self.layout.as_ref()?.point(id, frame)
    }

    /// 오디오 트랙에 보이는 트랙 키프레임 줄(클립 키프레임이면 `None`).
    pub fn shown_lane(&self, track: TrackId) -> Option<Lane> {
        self.track_lanes.get(&track).copied()
    }

    /// 트랙(이름)의 키프레임 띠에서 `frame`(소수 가능) 자리, 높이 `n`(0 아래 – 1 위)의 화면 좌표.
    pub fn lane_band_point(&self, sequence: &Sequence, track: &str, frame: f64, n: f32) -> Option<Pos2> {
        let id = sequence.tracks().find(|t| t.name == track)?.id;
        let layout = self.layout.as_ref()?;
        let row = layout.row(id)?.rect;
        let (top, bottom) = (row.top() + 17.0, row.bottom() - 4.0);
        Some(pos2(layout.x_of(frame), bottom - n * (bottom - top)))
    }

    /// 트랙(이름)의 오디오 클립의 볼륨 선 위 점(그 프레임의 한가운데).
    pub fn volume_point(&self, sequence: &Sequence, track: &str, frame: i64) -> Option<Pos2> {
        let id = sequence.tracks().find(|t| t.name == track)?.id;
        volume::point(self.layout.as_ref()?, sequence, id, frame)
    }

    /// 트랙(이름)의 `frame`에 있는 클립의 속도 선(시간 다시 매기기) 위 점.
    pub fn speed_point(&self, sequence: &Sequence, track: &str, frame: i64) -> Option<Pos2> {
        let id = sequence.tracks().find(|t| t.name == track)?.id;
        speed::point(self.layout.as_ref()?, sequence, id, frame)
    }

    /// 트랙(이름)의 `frame`에 있는 클립의 `key`번째 시간 다시 매기기 키프레임에서 잡을 점(`right`이면 속도 전환을
    /// 바꾸는 오른쪽, 아니면 옮기는 왼쪽).
    pub fn speed_key_point(
        &self,
        sequence: &Sequence,
        track: &str,
        frame: i64,
        key: usize,
        right: bool,
    ) -> Option<Pos2> {
        let id = sequence.tracks().find(|t| t.name == track)?.id;
        speed::key_point(self.layout.as_ref()?, sequence, id, frame, key, right)
    }

    /// 트랙(이름)의 `frame`에 있는 클립의 `key`번째 시간 다시 매기기 키프레임에서 속도 전환의 곡선을 잡는 점(전환이
    /// 그릴 만큼 길 때).
    pub fn speed_ease_point(&self, sequence: &Sequence, track: &str, frame: i64, key: usize) -> Option<Pos2> {
        let id = sequence.tracks().find(|t| t.name == track)?.id;
        speed::ease_point(self.layout.as_ref()?, sequence, id, frame, key)
    }

    /// `index`번째 자막 트랙(C1이 0) 줄의 가운데 높이에서 프레임 경계 `frame`의 화면 좌표.
    pub fn caption_point(&self, index: usize, frame: i64) -> Option<Pos2> {
        let layout = self.layout.as_ref()?;
        let row = layout.caption_rows.get(index)?;
        Some(pos2(layout.x_of(frame as f64), row.center().y))
    }

    /// 트랙(이름) 줄의 가운데 높이에서 프레임 경계 `frame`(클립 끝)의 화면 좌표.
    pub fn edge_point(&self, sequence: &Sequence, track: &str, frame: i64) -> Option<Pos2> {
        let id = sequence.tracks().find(|t| t.name == track)?.id;
        let layout = self.layout.as_ref()?;
        let row = layout.row(id)?;
        Some(pos2(layout.x_of(frame as f64), row.rect.center().y))
    }

    /// V1 위에서 `frame`의 한가운데.
    pub fn track_point(&self, frame: i64) -> Option<Pos2> {
        let layout = self.layout.as_ref()?;
        let row = layout
            .rows
            .iter()
            .find(|r| r.kind == TrackKind::Video && r.index == 0)?;
        layout.point(row.track, frame)
    }

    /// 눈금자 위에서 `frame`의 한가운데에 해당하는 화면 좌표.
    pub fn ruler_point(&self, frame: i64) -> Option<Pos2> {
        let layout = self.layout.as_ref()?;
        Some(pos2(layout.x_of(frame as f64 + 0.5), layout.ruler.center().y + 8.0))
    }

    /// 눈금자에서 프레임 경계 `frame`에 있는 마커 깃발의 가운데.
    pub fn marker_point(&self, frame: i64) -> Option<Pos2> {
        Some(self.layout.as_ref()?.marker_rect(frame).center())
    }

    fn zoom_about_playhead(&mut self, factor: f64, playhead: SeqFrame) {
        let Some(layout) = self.layout.clone() else {
            self.pps *= factor;
            return;
        };
        let x = layout.x_of(playhead.0 as f64);
        // 재생 헤드가 보이지 않으면 가운데를 중심으로.
        let anchor = if layout.content.x_range().contains(x) {
            x
        } else {
            layout.content.center().x
        };
        self.zoom_about(&layout, anchor, self.pps * factor);
    }

    /// 화면의 `anchor` 자리를 고정한 채 확대 정도를 바꾼다.
    fn zoom_about(&mut self, layout: &Layout, anchor: f32, pps: f64) {
        let (min, max) = layout::zoom_range(layout.content.width(), self.duration_seconds);
        let pps = pps.clamp(min, max);
        let seconds = layout.frame_f(anchor) / layout.fps();
        self.pps = pps;
        self.scroll = seconds - f64::from(anchor - layout.content.left()) / pps;
        self.fitted = false;
        self.clamp_scroll(layout.content.width());
    }

    fn clamp_scroll(&mut self, width: f32) {
        let view = f64::from(width) / self.pps;
        let max = (layout::extent(self.duration_seconds) - view).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max);
    }

    /// 타임라인 패널을 그리고 입력을 해석한다.
    pub fn show(&mut self, ui: &mut Ui, input: TimelineInput<'_>) -> Vec<TimelineEvent> {
        self.behaviour = input.behaviour;
        let mut events = Vec::new();
        let panel = ui.max_rect();
        let painter = ui.painter().clone();
        painter.rect_filled(panel, 0.0, theme::panel_bg());
        let Some(sequence) = input.project.sequence() else {
            self.layout = None;
            self.drag = None;
            // 시퀀스가 있는데 열린 것이 없으면 여는 법을 알린다(FilmCraft와 같다).
            let hint = if input.project.sequences().next().is_some() {
                t!("프로젝트 패널에서 시퀀스를 더블클릭해 여기에 여세요.")
            } else {
                t!("미디어를 가져오면 시퀀스가 만들어집니다")
            };
            painter.text(
                panel.center(),
                Align2::CENTER_CENTER,
                hint,
                theme::ui(12.0),
                theme::text_faint(),
            );
            return events;
        };
        let rate = sequence.frame_rate();
        self.duration_seconds = sequence.duration() as f64 / rate.as_f64();

        let content = Rect::from_min_max(
            pos2(panel.left() + HEADER_W, panel.top() + TOP_H),
            pos2(panel.right() - SCROLLBAR, panel.bottom() - SCROLLBAR),
        );
        if content.width() < 20.0 || content.height() < 20.0 {
            self.layout = None;
            return events;
        }
        let ruler = Rect::from_min_max(
            pos2(content.left(), panel.top() + TOP_H - RULER_H),
            pos2(content.right(), content.top()),
        );

        // 확대·스크롤 정리.
        if self.fit_pending {
            self.fit_pending = false;
            self.fitted = true;
            // 빈 시퀀스(새 시퀀스)는 맞출 길이가 없어 기본 배율로 보인다.
            self.pps = if sequence.duration() == 0 {
                DEFAULT_PPS
            } else {
                let seconds = self.duration_seconds.max(1.0 / rate.as_f64());
                f64::from(content.width()) * FIT_FRACTION / seconds
            };
            self.scroll = 0.0;
        }
        let (min, max) = layout::zoom_range(content.width(), self.duration_seconds);
        self.pps = self.pps.clamp(min, max);
        self.clamp_scroll(content.width());

        // 자막 트랙 줄은 눈금자 바로 아래의 자기 칸에 두고, 나머지를 비디오·오디오 칸이 나눈다.
        let caption_rows: Vec<Rect> = (0..sequence.caption_tracks().len())
            .map(|i| {
                let top = content.top() + i as f32 * captions::ROW_H;
                Rect::from_min_max(pos2(content.left(), top), pos2(content.right(), top + captions::ROW_H))
            })
            .collect();
        let tracks_top = caption_rows.last().map_or(content.top(), |r| r.bottom() + 2.0);
        // 트랙 줄. 오디오 칸의 아래에는 믹스 줄이 있다(나눔 비율은 믹스 줄을 포함한 높이로 잰다, FilmCraft와 같다).
        let split_y = tracks_top + (content.bottom() - tracks_top - DIVIDER).max(0.0) * self.split;
        let video_area = Rect::from_min_max(pos2(panel.left(), tracks_top), pos2(content.right(), split_y));
        let audio_area = Rect::from_min_max(
            pos2(panel.left(), split_y + DIVIDER),
            pos2(
                content.right(),
                (content.bottom() - automation::MIX_H).max(split_y + DIVIDER),
            ),
        );
        let mut rows = Vec::new();
        let video = sequence.video_tracks();
        let tops = layout::video_tops(video_area, video.len(), VIDEO_H, &mut self.v_scroll);
        for (index, (track, top)) in video.iter().zip(tops).enumerate() {
            rows.push(layout::Row {
                track: track.id,
                kind: TrackKind::Video,
                index,
                rect: Rect::from_min_max(pos2(content.left(), top), pos2(content.right(), top + VIDEO_H)),
            });
        }
        let audio = sequence.audio_tracks();
        let tops = layout::audio_tops(audio_area, audio.len(), AUDIO_H, &mut self.a_scroll);
        for (index, (track, top)) in audio.iter().zip(tops).enumerate() {
            rows.push(layout::Row {
                track: track.id,
                kind: TrackKind::Audio,
                index,
                rect: Rect::from_min_max(pos2(content.left(), top), pos2(content.right(), top + AUDIO_H)),
            });
        }
        let mut layout = Layout {
            panel,
            content,
            ruler,
            video_area,
            audio_area,
            rows,
            caption_rows,
            rate,
            pps: self.pps,
            scroll: self.scroll,
        };

        // 휠: 세로·가로 스크롤과 확대.
        if scrollbars::wheel(self, ui, &layout) {
            layout.pps = self.pps;
            layout.scroll = self.scroll;
            self.reflow(&mut layout);
        }
        // 재생 중이면 재생 헤드를 따라 넘긴다(설정 ▸ 타임라인 ▸ 타임라인 재생 자동 스크롤, FilmCraft와 같다): 한 쪽씩은
        // 오른쪽 끝(95%)에 닿으면 재생 헤드를 왼쪽 5%로, 부드럽게는 가운데에 닿은 뒤로 재생 헤드를 가운데에 둔다.
        let follow = match self.behaviour.auto_scroll {
            AutoScroll::Off => None,
            AutoScroll::Page => Some((0.95, 0.05)),
            AutoScroll::Smooth => Some((0.5, 0.5)),
        };
        if input.playing
            && let Some((edge, at)) = follow
        {
            let x = layout.x_of(input.project.playhead().0 as f64);
            let width = content.width();
            if x > content.left() + width * edge || x < content.left() {
                self.scroll = input.project.playhead().0 as f64 / rate.as_f64() - f64::from(width * at) / self.pps;
                self.fitted = false;
                self.clamp_scroll(width);
                layout.scroll = self.scroll;
            }
        }

        // 마우스 조작(끌기 중이면 그 결과를 미리 보여 줄 시퀀스도 만든다).
        self.last_playhead = input.project.playhead();
        let response = ui.interact(
            Rect::from_min_max(ruler.min, content.max),
            eframe::egui::Id::unique("timeline-content"),
            Sense::click_and_drag(),
        );
        // 오디오 클립의 볼륨 선이 받은 조작은 다른 조작을 하지 않는다.
        let volume = volume::handle(
            self,
            ui,
            &response,
            &layout,
            sequence,
            input.project.playhead(),
            &mut events,
        );
        // 영상 클립의 속도 선(시간 다시 매기기)도 그렇다.
        let speed = !volume && speed::handle(self, ui, &response, &layout, sequence, &mut events);
        let mut outcome = if volume || speed {
            interact::Outcome::default()
        } else {
            interact::handle(self, ui, &response, &layout, &input, &mut events)
        };
        let applied = match (input.effect, input.preset) {
            (Some(kind), _) => Some(interact::Applied::Effect(kind)),
            (None, Some(preset)) => Some(interact::Applied::Preset(preset)),
            (None, None) => None,
        };
        if let Some(applied) = applied {
            interact::fx_drop(ui, &layout, input.project, sequence, applied, &mut outcome, &mut events);
        }
        if let Some(kind) = input.transition {
            interact::transition_drop(ui, &layout, input.project, sequence, kind, &mut outcome, &mut events);
        }
        if input.template {
            interact::template_drop(self, ui, &layout, sequence, &mut outcome, &mut events);
        }
        if let Some(dropping) = input.dropping {
            interact::drop_target(self, ui, &layout, sequence, dropping, &mut outcome, &mut events);
        }
        if let Some(released) = input.files {
            interact::file_drop(self, ui, &layout, sequence, released, &mut outcome, &mut events);
        }
        let shown = outcome.preview.as_ref().unwrap_or(sequence);

        draw::lanes(&painter, &layout, shown);
        draw::clips(
            &painter,
            &layout,
            shown,
            input.project,
            input.overview,
            self.show_through_edits,
        );
        volume::draw(&painter, &layout, shown, self);
        speed::draw(&painter, &layout, shown, self);
        automation::show(self, ui, &layout, shown, input.tool, &mut events);
        headers::show(ui, &layout, shown, input.recording, &mut events, &mut self.track_lanes);
        captions::show(ui, self, &layout, shown, input.project, &mut events);
        draw::divider(ui, self, &layout);
        automation::mix_row(self, ui, &layout, sequence, input.project.playhead(), &mut events);
        draw::top(ui, self, &layout, input.project, rate, &mut events);
        draw::render_bar(ui, &layout, input.render_bar);
        draw::playhead(&painter, &layout, input.project.playhead());
        draw::edit_points(&painter, &layout, shown, input.edit_points);
        draw::overlays(&painter, &layout, &outcome);
        scrollbars::show(ui, self, &layout);

        self.layout = Some(layout);
        events
    }

    /// 확대·스크롤이 바뀐 뒤 줄 배치를 다시 맞춘다(세로 스크롤만 반영).
    fn reflow(&mut self, layout: &mut Layout) {
        let video_n = layout.rows.iter().filter(|r| r.kind == TrackKind::Video).count();
        let video = layout::video_tops(layout.video_area, video_n, VIDEO_H, &mut self.v_scroll);
        let audio_n = layout.rows.len() - video_n;
        let audio = layout::audio_tops(layout.audio_area, audio_n, AUDIO_H, &mut self.a_scroll);
        for row in &mut layout.rows {
            let (top, h) = match row.kind {
                TrackKind::Video => (video[row.index], VIDEO_H),
                TrackKind::Audio => (audio[row.index], AUDIO_H),
            };
            row.rect = Rect::from_min_max(pos2(row.rect.left(), top), pos2(row.rect.right(), top + h));
        }
    }
}
