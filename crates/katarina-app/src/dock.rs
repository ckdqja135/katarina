//! 패널 배치(도킹). 작업 영역은 FilmCraft의 "편집"과 "색상"이다
//! (FilmCraft `crates/ui-egui/src/dock.rs`의 `workspace_root`).
//!
//! ```text
//! 편집  위 57% : [소스, 효과 컨트롤] 36% | [프로그램] 36% | [속성] 28%
//!       아래 43%: [프로젝트, 정보, 효과, 마커, 작업 내역] 29% | [도구] 64 | [타임라인] | [오디오 미터] 116
//! 색상  왼쪽 79%: 위 58% [비디오 스코프, 소스, 효과 컨트롤] 42% | [프로그램]
//!                 아래 42% [프로젝트, 정보, 마커, 작업 내역] 30% | [도구] | [타임라인] | [오디오 미터]
//!       오른쪽 21%: [색 보정, 효과]
//! ```
//!
//! 작업 영역마다 배치를 따로 기억해 오가도 그대로다.
//!
//! 탭을 끌어 옮기고 경계를 끌어 크기를 바꿀 수 있다. 도구와 오디오 미터는 창 크기가
//! 바뀌어도 너비(점)를 유지한다.
//!
//! ≡ 메뉴의 "패널 도킹 해제"(또는 ⌘·Ctrl을 누른 채 탭 끌기)로 패널을 배치에서 떼어 자기 창(운영체제 창)에
//! 띄운다. 그 창의 ≡ 메뉴 "패널 도킹"은 떼어 내기 전 자리로 돌려보낸다. 떠 있는 패널도 그 작업 영역의
//! 배치에 든다(FilmCraft `crates/ui-egui/src/dock_ui.rs`, `panels.rs`의 패널 메뉴).
//!
//! 탭(≡)을 앱 창 밖(다른 모니터)으로 끌어 놓아도 떼어 내고, 그 창은 놓은 자리의 화면을 꽉 채운다(최대화).

use eframe::egui::{
    self, Color32, CornerRadius, Margin, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportClass, ViewportId,
    WidgetText, text::LayoutJob, text::TextFormat, vec2,
};
use egui_dock::{DockArea, DockState, Node, NodeIndex, Split, Style, TabIndex, TabViewer, Tree};
use katarina_i18n::t;
use serde::{Deserialize, Serialize};

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Panel {
    Project,
    Info,
    Effects,
    History,
    Tools,
    Timeline,
    AudioMeters,
    Source,
    EffectControls,
    Program,
    Properties,
    Text,
    ColorGrading,
    VideoScopes,
    EssentialGraphics,
    AudioTrackMixer,
    EssentialSound,
    Markers,
    MediaBrowser,
    EffectPresets,
}

/// 작업 영역.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Workspace {
    Editing,
    Assembly,
    Color,
    Effects,
    Audio,
    CaptionsAndGraphics,
    Vertical,
    AllPanels,
}

impl Panel {
    pub fn title(self) -> &'static str {
        match self {
            Panel::Project => t!("프로젝트"),
            Panel::Info => t!("정보"),
            Panel::Effects => t!("효과"),
            Panel::History => t!("작업 내역"),
            Panel::Tools => t!("도구"),
            Panel::Timeline => t!("타임라인"),
            Panel::AudioMeters => t!("오디오 미터"),
            Panel::Source => t!("소스"),
            Panel::EffectControls => t!("효과 컨트롤"),
            Panel::Program => t!("프로그램"),
            Panel::Properties => t!("속성"),
            Panel::Text => t!("텍스트"),
            Panel::ColorGrading => t!("색 보정"),
            Panel::VideoScopes => t!("비디오 스코프"),
            Panel::EssentialGraphics => t!("기본 그래픽"),
            Panel::AudioTrackMixer => t!("오디오 트랙 믹서"),
            Panel::EssentialSound => t!("기본 사운드"),
            Panel::Markers => t!("마커"),
            Panel::MediaBrowser => t!("미디어 브라우저"),
            Panel::EffectPresets => t!("프리셋"),
        }
    }

    /// 창 메뉴에서 Shift와 함께 누르는 숫자.
    pub fn shortcut_digit(self) -> Option<egui::Key> {
        match self {
            Panel::Project => Some(egui::Key::Num1),
            Panel::Source => Some(egui::Key::Num2),
            Panel::Timeline => Some(egui::Key::Num3),
            Panel::Program => Some(egui::Key::Num4),
            Panel::EffectControls => Some(egui::Key::Num5),
            Panel::AudioTrackMixer => Some(egui::Key::Num6),
            Panel::Effects => Some(egui::Key::Num7),
            Panel::MediaBrowser => Some(egui::Key::Num8),
            _ => None,
        }
    }

    /// 탭 줄 없이 그리는 좁은 패널.
    fn bare(self) -> bool {
        matches!(self, Panel::Tools | Panel::AudioMeters)
    }

    /// 떠 있을 때 문서 창인지: 모니터와 스코프는 다른 화면에 크게 띄우는 보통 창이고, 나머지는 도구 창이다
    /// (FilmCraft와 같다).
    fn document_window(self) -> bool {
        matches!(self, Panel::Program | Panel::Source | Panel::VideoScopes)
    }

    /// 기본 배치에서 이 패널과 같은 묶음에 있는 패널. 닫았다가 다시 열 때 이 묶음으로 돌아간다.
    fn home(self) -> &'static [Panel] {
        match self {
            Panel::Source | Panel::EffectControls => &[Panel::Source, Panel::EffectControls],
            // 프리미어·FilmCraft처럼 소스 패널 묶음에 탭으로 열린다.
            Panel::AudioTrackMixer => &[Panel::Source, Panel::EffectControls],
            Panel::Project | Panel::MediaBrowser | Panel::Info | Panel::Effects | Panel::Markers | Panel::History => &[
                Panel::Project,
                Panel::MediaBrowser,
                Panel::Info,
                Panel::Effects,
                Panel::Markers,
                Panel::History,
            ],
            Panel::Program => &[Panel::Program],
            Panel::Properties | Panel::Text => &[Panel::Properties, Panel::Text],
            Panel::Tools => &[Panel::Tools],
            Panel::Timeline => &[Panel::Timeline],
            Panel::AudioMeters => &[Panel::AudioMeters],
            Panel::ColorGrading => &[Panel::ColorGrading, Panel::Properties, Panel::Effects],
            Panel::VideoScopes => &[Panel::VideoScopes, Panel::Source, Panel::EffectControls],
            Panel::EssentialGraphics => &[Panel::Properties, Panel::EssentialGraphics, Panel::Text],
            // FilmCraft의 오디오 작업 영역처럼 오른쪽 묶음에 탭으로 열린다(편집 작업 영역에는 없다).
            Panel::EssentialSound => &[Panel::Properties, Panel::EssentialGraphics, Panel::Text],
            // 효과 패널 옆에 탭으로 열린다(기본 배치에는 없다).
            Panel::EffectPresets => &[Panel::Effects, Panel::Project],
        }
    }
}

/// 좁은 패널의 기본 너비(점).
const TOOLS_WIDTH: f32 = 64.0;
const METERS_WIDTH: f32 = 116.0;
/// 패널 사이 틈.
const GAP: f32 = 4.0;
/// 떠 있는 창의 가장 작은 크기(점). 떼어 낸 패널이 이보다 작았으면 이만큼 키운다.
const FLOATING_MIN: Vec2 = vec2(360.0, 240.0);
/// 떼어 낸 창은 패널이 있던 자리에서 이만큼 비켜 뜬다.
const FLOATING_OFFSET: Vec2 = vec2(24.0, 24.0);

/// 패널 본문을 그리는 쪽.
pub trait PanelBody {
    fn panel(&mut self, ui: &mut Ui, panel: Panel);

    /// 떠 있는 패널의 운영체제 창에 들어온 키보드 단축키를 처리한다(앱 창과 같은 단축키 표를 쓴다).
    fn window_keys(&mut self, ui: &mut Ui);
}

/// 도킹을 해제해 자기 창에 띄운 패널.
struct Floating {
    panel: Panel,
    /// 탭 하나짜리 배치: 도킹했을 때와 같은 탭 줄(≡)과 본문을 그린다.
    state: DockState<Panel>,
    /// 창을 처음 띄울 자리와 크기. 운영체제 창이면 화면 좌표, 앱 창 안에 그리면(테스트) 앱 창 좌표다.
    rect: Rect,
    /// 창이 마지막으로 있던 자리(같은 좌표). 창을 다시 만들면(닫았다가 다시 열기, 작업 영역이나 화면을 바꾸고
    /// 돌아오기) 이 자리에 뜬다.
    shown: Option<Rect>,
    /// 창을 마지막으로 그린 프레임.
    frame: u64,
    /// 다시 도킹하면 돌아갈 자리. 없으면 처음 배치에서 있던 묶음으로 간다.
    origin: Option<Origin>,
    /// 다음 프레임에 창을 앞으로 가져온다.
    raise: bool,
    /// 창을 만들 때 최대화한다(앱 창 밖에 끌어 놓았다).
    maximize: bool,
}

impl Floating {
    fn new(panel: Panel, rect: Rect, origin: Option<Origin>) -> Self {
        Self {
            panel,
            state: DockState::new(vec![panel]),
            rect,
            shown: None,
            frame: 0,
            origin,
            raise: false,
            maximize: false,
        }
    }
}

/// 도킹을 해제하기 전 자리.
enum Origin {
    /// 다른 패널들(`with`)과 탭을 나눠 쓰던 묶음의 `index`번째 탭.
    Tabs { with: Vec<Panel>, index: usize },
    /// 혼자 차지하던 자리: `beside` 패널들이 든 쪽의 `split` 방향, 나눈 비율 `fraction`(왼쪽·위쪽 몫).
    Split {
        beside: Vec<Panel>,
        split: Split,
        fraction: f32,
    },
}

/// ≡ 패널 메뉴에서 고른 것.
#[derive(Clone, Copy)]
enum MenuChoice {
    Close,
    Undock,
    Dock,
    Maximize,
}

pub struct Layout {
    state: DockState<Panel>,
    workspace: WorkspaceId,
    /// 지금 쓰지 않는 작업 영역의 배치와 떠 있는 패널(저장하지 않은 변경).
    others: Vec<(WorkspaceId, DockState<Panel>, Vec<Floating>)>,
    /// 저장한 작업 영역: 기본 작업 영역에 저장한 변경과 사용자 작업 영역(창 ▸ 작업 영역, FilmCraft와 같다).
    saved: Vec<SavedWorkspace>,
    tools_width: f32,
    meters_width: f32,
    /// 이번 프레임에 경계를 맞춰 둔 분할: (노드, 맞춘 비율).
    pinned: Vec<(NodeIndex, f32)>,
    /// 열려 있는 패널 메뉴(≡)와 그 위치, 메뉴를 그리는 창(눌린 탭이 있는 창).
    menu: Option<(Panel, Pos2, ViewportId)>,
    /// 최대화한 패널: 배치 영역을 혼자 차지하는 묶음(FilmCraft의 "프레임 최대화"). 배치 자체는 그대로 둔다.
    maximized: Option<DockState<Panel>>,
    /// 도킹을 해제해 자기 창에 띄운 패널들.
    floating: Vec<Floating>,
    /// 포커스를 가진 떠 있는 패널(그 창을 마지막으로 눌렀다). 앱 창의 배치를 누르면 풀린다.
    floating_focus: Option<Panel>,
    /// 떠 있다가 닫힌 패널과 그 창 자리: 다시 열면 그 자리에 뜬다(FilmCraft와 같다).
    closed: Vec<(Panel, Rect)>,
    /// 지난 프레임에 끌던 탭: (패널, 포인터, ⌘(Ctrl)를 누른 채 끌었는지).
    dragging: Option<(Panel, Pos2, bool)>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            state: editing(),
            workspace: WorkspaceId::BuiltIn(Workspace::Editing),
            others: Vec::new(),
            saved: Vec::new(),
            tools_width: TOOLS_WIDTH,
            meters_width: METERS_WIDTH,
            pinned: Vec::new(),
            menu: None,
            maximized: None,
            floating: Vec::new(),
            floating_focus: None,
            closed: Vec::new(),
            dragging: None,
        }
    }
}

/// "편집" 작업 영역의 기본 배치.
fn editing() -> DockState<Panel> {
    let mut state = DockState::new(vec![Panel::Source, Panel::EffectControls]);
    let tree = state.main_surface_mut();
    let [top, bottom] = tree.split_below(
        NodeIndex::root(),
        0.57,
        vec![
            Panel::Project,
            Panel::MediaBrowser,
            Panel::Info,
            Panel::Effects,
            Panel::Markers,
            Panel::History,
        ],
    );
    let [monitors, _properties] = tree.split_right(
        top,
        0.72,
        vec![Panel::Properties, Panel::EssentialGraphics, Panel::Text],
    );
    let [_source, _program] = tree.split_right(monitors, 0.5, vec![Panel::Program]);
    // 도구와 오디오 미터의 비율은 그릴 때 너비(점)에 맞춰 다시 정한다.
    let [_project, tools] = tree.split_right(bottom, 0.29, vec![Panel::Tools]);
    let [_tools, timeline] = tree.split_right(tools, 0.08, vec![Panel::Timeline]);
    let [_timeline, _meters] = tree.split_right(timeline, 0.85, vec![Panel::AudioMeters]);
    state
}

/// "색상" 작업 영역의 기본 배치(FilmCraft와 같다).
fn color() -> DockState<Panel> {
    let mut state = DockState::new(vec![Panel::VideoScopes, Panel::Source, Panel::EffectControls]);
    let tree = state.main_surface_mut();
    let [left, _grading] = tree.split_right(NodeIndex::root(), 0.79, vec![Panel::ColorGrading, Panel::Effects]);
    let [top, bottom] = tree.split_below(
        left,
        0.58,
        vec![Panel::Project, Panel::Info, Panel::Markers, Panel::History],
    );
    let [_scopes, _program] = tree.split_right(top, 0.42, vec![Panel::Program]);
    let [_project, tools] = tree.split_right(bottom, 0.3, vec![Panel::Tools]);
    let [_tools, timeline] = tree.split_right(tools, 0.08, vec![Panel::Timeline]);
    let [_timeline, _meters] = tree.split_right(timeline, 0.85, vec![Panel::AudioMeters]);
    state
}

/// "자막 및 그래픽" 작업 영역의 기본 배치(FilmCraft와 같다).
fn captions_and_graphics() -> DockState<Panel> {
    let mut state = DockState::new(vec![Panel::Text, Panel::Source, Panel::EffectControls]);
    let tree = state.main_surface_mut();
    let [left, _graphics] = tree.split_right(
        NodeIndex::root(),
        0.78,
        vec![Panel::EssentialGraphics, Panel::Properties],
    );
    let [top, bottom] = tree.split_below(left, 0.5, vec![Panel::Project, Panel::MediaBrowser]);
    let [_text, _program] = tree.split_right(top, 0.4, vec![Panel::Program]);
    let [_project, tools] = tree.split_right(bottom, 0.3, vec![Panel::Tools]);
    let [_tools, timeline] = tree.split_right(tools, 0.08, vec![Panel::Timeline]);
    let [_timeline, _meters] = tree.split_right(timeline, 0.85, vec![Panel::AudioMeters]);
    state
}

/// 아래 줄: 도구 | 타임라인 | 오디오 미터(`tools`는 도구 패널 묶음).
fn tools_timeline_meters(tree: &mut egui_dock::Tree<Panel>, tools: NodeIndex) {
    let [_tools, timeline] = tree.split_right(tools, 0.08, vec![Panel::Timeline]);
    let [_timeline, _meters] = tree.split_right(timeline, 0.85, vec![Panel::AudioMeters]);
}

/// "어셈블리" 작업 영역의 기본 배치(FilmCraft와 같다).
fn assembly() -> DockState<Panel> {
    let mut state = DockState::new(vec![
        Panel::Project,
        Panel::MediaBrowser,
        Panel::Info,
        Panel::Effects,
        Panel::Markers,
        Panel::History,
    ]);
    let tree = state.main_surface_mut();
    let [top, tools] = tree.split_below(NodeIndex::root(), 0.52, vec![Panel::Tools]);
    let [_project, source] = tree.split_right(top, 0.46, vec![Panel::Source, Panel::EffectControls]);
    let [_source, _program] = tree.split_right(source, 0.5, vec![Panel::Program]);
    tools_timeline_meters(tree, tools);
    state
}

/// "효과" 작업 영역의 기본 배치(FilmCraft와 같다, 효과 컨트롤이 앞에 나온다).
fn effects() -> DockState<Panel> {
    let mut state = DockState::new(vec![Panel::Source, Panel::EffectControls]);
    let tree = state.main_surface_mut();
    let [left, right] = tree.split_right(NodeIndex::root(), 0.8, vec![Panel::Effects]);
    let [_effects, _graphics] = tree.split_below(right, 0.5, vec![Panel::EssentialGraphics]);
    let [top, bottom] = tree.split_below(
        left,
        0.5,
        vec![
            Panel::Project,
            Panel::MediaBrowser,
            Panel::Info,
            Panel::Markers,
            Panel::History,
        ],
    );
    let [_source, _program] = tree.split_right(top, 0.5, vec![Panel::Program]);
    let [_project, tools] = tree.split_right(bottom, 0.3, vec![Panel::Tools]);
    tools_timeline_meters(tree, tools);
    if let Some(path) = state.find_tab(&Panel::EffectControls) {
        let _ = state.set_active_tab(path);
    }
    state
}

/// "오디오" 작업 영역의 기본 배치(FilmCraft와 같다).
fn audio() -> DockState<Panel> {
    let mut state = DockState::new(vec![Panel::AudioTrackMixer, Panel::Source, Panel::EffectControls]);
    let tree = state.main_surface_mut();
    let [left, _sound] = tree.split_right(NodeIndex::root(), 0.8, vec![Panel::EssentialSound]);
    let [top, bottom] = tree.split_below(
        left,
        0.5,
        vec![
            Panel::Project,
            Panel::MediaBrowser,
            Panel::Effects,
            Panel::Markers,
            Panel::History,
        ],
    );
    let [_mixer, _program] = tree.split_right(top, 0.5, vec![Panel::Program]);
    let [_project, tools] = tree.split_right(bottom, 0.3, vec![Panel::Tools]);
    tools_timeline_meters(tree, tools);
    state
}

/// "세로" 작업 영역의 기본 배치(FilmCraft와 같다): 9:16 편집용으로 프로그램 모니터가 오른쪽 전체 높이.
fn vertical() -> DockState<Panel> {
    let mut state = DockState::new(vec![Panel::Source, Panel::EffectControls]);
    let tree = state.main_surface_mut();
    let [left, _program] = tree.split_right(NodeIndex::root(), 0.78, vec![Panel::Program]);
    let [top, tools] = tree.split_below(left, 0.5, vec![Panel::Tools]);
    let [_source, _project] = tree.split_right(
        top,
        0.5,
        vec![
            Panel::Project,
            Panel::MediaBrowser,
            Panel::Effects,
            Panel::Info,
            Panel::Markers,
            Panel::History,
        ],
    );
    tools_timeline_meters(tree, tools);
    state
}

/// "모든 패널" 작업 영역의 기본 배치(FilmCraft와 같다).
fn all_panels() -> DockState<Panel> {
    let mut state = DockState::new(vec![
        Panel::Source,
        Panel::EffectControls,
        Panel::VideoScopes,
        Panel::Text,
    ]);
    let tree = state.main_surface_mut();
    let [top, bottom] = tree.split_below(
        NodeIndex::root(),
        0.5,
        vec![
            Panel::Project,
            Panel::MediaBrowser,
            Panel::Info,
            Panel::Effects,
            Panel::Markers,
            Panel::History,
        ],
    );
    let [_source, program] = tree.split_right(top, 0.5, vec![Panel::Program]);
    let [_program, _right] = tree.split_right(
        program,
        0.6,
        vec![
            Panel::ColorGrading,
            Panel::EssentialGraphics,
            Panel::EssentialSound,
            Panel::Properties,
            Panel::AudioTrackMixer,
        ],
    );
    let [_project, tools] = tree.split_right(bottom, 0.26, vec![Panel::Tools]);
    tools_timeline_meters(tree, tools);
    state
}

/// 작업 영역: 기본 작업 영역이나 사용자가 저장한 작업 영역(그 이름).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WorkspaceId {
    BuiltIn(Workspace),
    User(String),
}

/// 저장한 작업 영역의 배치: 배치 영역과 떠 있는 패널(패널, 창 자리 `[왼쪽, 위, 너비, 높이]`).
#[derive(Clone, Serialize, Deserialize)]
pub struct SavedWorkspace {
    pub id: WorkspaceId,
    state: DockState<Panel>,
    #[serde(default)]
    floating: Vec<(Panel, [f32; 4])>,
}

impl SavedWorkspace {
    /// 읽은 배치를 쓸 수 있는지: 패널이 하나 이상이고 같은 패널이 두 번 나오지 않는다(망가진 파일).
    fn valid(&self) -> bool {
        let mut seen: Vec<Panel> = self.state.iter_all_tabs().map(|(_, p)| *p).collect();
        seen.extend(self.floating.iter().map(|(p, _)| *p));
        let count = seen.len();
        seen.sort_by_key(|p| *p as u8);
        seen.dedup();
        count > 0 && seen.len() == count && self.floating.iter().all(|(_, r)| r.iter().all(|v| v.is_finite()))
    }
}

/// 작업 영역의 기본 배치.
fn default_of(workspace: Workspace) -> DockState<Panel> {
    match workspace {
        Workspace::Editing => editing(),
        Workspace::Assembly => assembly(),
        Workspace::Color => color(),
        Workspace::Effects => effects(),
        Workspace::Audio => audio(),
        Workspace::CaptionsAndGraphics => captions_and_graphics(),
        Workspace::Vertical => vertical(),
        Workspace::AllPanels => all_panels(),
    }
}

impl Layout {
    /// 작업 영역의 저장한 배치(저장한 것이 없으면 기본 배치)와 떠 있는 패널.
    fn saved_layout(&self, id: &WorkspaceId) -> (DockState<Panel>, Vec<Floating>) {
        if let Some(saved) = self.saved.iter().find(|s| s.id == *id) {
            let floating = saved
                .floating
                .iter()
                .map(|(panel, [x, y, w, h])| {
                    Floating::new(*panel, Rect::from_min_size(Pos2::new(*x, *y), vec2(*w, *h)), None)
                })
                .collect();
            return (saved.state.clone(), floating);
        }
        match id {
            WorkspaceId::BuiltIn(w) => (default_of(*w), Vec::new()),
            WorkspaceId::User(_) => (editing(), Vec::new()),
        }
    }

    /// 지금 작업 영역을 저장한 배치로(없으면 기본 배치로) 되돌린다(도구와 오디오 미터의 너비도).
    pub fn reset(&mut self) {
        let (state, floating) = self.saved_layout(&self.workspace);
        self.state = state;
        self.tools_width = TOOLS_WIDTH;
        self.meters_width = METERS_WIDTH;
        self.pinned.clear();
        self.menu = None;
        self.maximized = None;
        self.floating = floating;
        self.floating_focus = None;
        self.closed.clear();
    }

    pub fn workspace(&self) -> &WorkspaceId {
        &self.workspace
    }

    /// 작업 영역을 바꾼다: 지금 배치(떠 있는 패널 포함)는 기억하고, 가는 작업 영역은 기억한 배치(없으면 저장한
    /// 배치, 그것도 없으면 기본 배치)로 연다.
    pub fn switch(&mut self, workspace: WorkspaceId) {
        if workspace == self.workspace {
            return;
        }
        let (saved, floating) = match self.others.iter().position(|(w, ..)| *w == workspace) {
            Some(i) => {
                let (_, state, floating) = self.others.remove(i);
                (state, floating)
            }
            None => self.saved_layout(&workspace),
        };
        let old = std::mem::replace(&mut self.state, saved);
        let old_floating = std::mem::replace(&mut self.floating, floating);
        let old_workspace = std::mem::replace(&mut self.workspace, workspace);
        self.others.push((old_workspace, old, old_floating));
        self.pinned.clear();
        self.menu = None;
        self.maximized = None;
        self.floating_focus = None;
    }

    /// 저장한 작업 영역들(파일에 남긴다).
    pub fn saved(&self) -> &[SavedWorkspace] {
        &self.saved
    }

    /// 파일에서 읽은 저장한 작업 영역들. 쓸 수 없는 배치와 겹치는 이름은 버린다.
    pub fn set_saved(&mut self, saved: Vec<SavedWorkspace>) {
        let mut kept: Vec<SavedWorkspace> = Vec::new();
        for s in saved {
            if s.valid() && !kept.iter().any(|k| k.id == s.id) {
                kept.push(s);
            }
        }
        self.saved = kept;
    }

    /// 사용자 작업 영역의 이름들(이름 순, 대소문자는 가리지 않는다).
    pub fn user_workspaces(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .saved
            .iter()
            .filter_map(|s| match &s.id {
                WorkspaceId::User(name) => Some(name.clone()),
                WorkspaceId::BuiltIn(_) => None,
            })
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    /// 작업 영역에 저장한 배치가 있는지(기본 작업 영역이면 바꾼 것을 저장했는지).
    pub fn has_saved(&self, id: &WorkspaceId) -> bool {
        self.saved.iter().any(|s| s.id == *id)
    }

    /// 지금 배치(떠 있는 패널 포함)를 작업 영역 `id`의 저장한 배치로 한다.
    fn store(&mut self, id: WorkspaceId) {
        let floating = self
            .floating
            .iter()
            .map(|f| {
                let r = f.shown.unwrap_or(f.rect);
                (f.panel, [r.min.x, r.min.y, r.width(), r.height()])
            })
            .collect();
        let entry = SavedWorkspace {
            id: id.clone(),
            state: self.state.clone(),
            floating,
        };
        match self.saved.iter_mut().find(|s| s.id == id) {
            Some(s) => *s = entry,
            None => self.saved.push(entry),
        }
    }

    /// 창 ▸ 작업 영역 ▸ 이 작업 영역에 변경 사항 저장.
    pub fn save_changes(&mut self) {
        self.store(self.workspace.clone());
    }

    /// 창 ▸ 작업 영역 ▸ 새 작업 영역으로 저장…: 지금 배치가 새 작업 영역이 되고 그것으로 바뀐다. 앞 작업 영역은
    /// 저장한 배치로 돌아간다(바꾼 것은 새 작업 영역에 있다).
    pub fn save_as(&mut self, name: &str) {
        let id = WorkspaceId::User(name.to_string());
        self.store(id.clone());
        self.workspace = id;
    }

    /// 사용자 작업 영역의 이름을 바꾼다.
    pub fn rename(&mut self, from: &str, to: &str) {
        let (from, to) = (WorkspaceId::User(from.to_string()), WorkspaceId::User(to.to_string()));
        for s in self.saved.iter_mut().filter(|s| s.id == from) {
            s.id = to.clone();
        }
        for (w, ..) in self.others.iter_mut().filter(|(w, ..)| *w == from) {
            *w = to.clone();
        }
        if self.workspace == from {
            self.workspace = to;
        }
    }

    /// 사용자 작업 영역을 지우거나, 기본 작업 영역이면 저장한 변경을 지운다(원래대로 복원). 지금 작업 영역이면
    /// 사용자 작업 영역은 편집으로 바꾸고, 기본 작업 영역은 원래 배치로 되돌린다.
    pub fn delete(&mut self, id: &WorkspaceId) {
        self.saved.retain(|s| s.id != *id);
        self.others.retain(|(w, ..)| w != id);
        if self.workspace == *id {
            match id {
                WorkspaceId::User(_) => {
                    // 지우는 작업 영역의 배치는 기억하지 않는다.
                    self.workspace = WorkspaceId::BuiltIn(Workspace::Editing);
                    self.others.retain(|(w, ..)| *w != self.workspace);
                    self.reset();
                }
                WorkspaceId::BuiltIn(_) => self.reset(),
            }
        }
    }

    /// 최대화한 패널.
    pub fn maximized(&self) -> Option<Panel> {
        let state = self.maximized.as_ref()?;
        state.iter_all_tabs().map(|(_, p)| *p).next()
    }

    /// 패널을 최대화하거나, 최대화한 패널이 있으면 배치를 되돌린다(FilmCraft `toggle_maximize`). 배치에 없는
    /// 패널(떠 있는 패널 포함)은 최대화하지 않는다.
    pub fn toggle_maximize(&mut self, panel: Panel) {
        self.menu = None;
        if self.maximized.take().is_some() || self.state.find_tab(&panel).is_none() {
            return;
        }
        self.show_panel(panel);
        self.maximized = Some(DockState::new(vec![panel]));
    }

    /// 지난 프레임에 `pos`가 놓인 패널(묶음에서 앞에 나온 탭).
    pub fn panel_at(&self, pos: Pos2) -> Option<Panel> {
        if let Some(panel) = self.maximized() {
            return Some(panel);
        }
        self.state
            .iter_leaves()
            .find(|(_, leaf)| leaf.rect.contains(pos))
            .and_then(|(_, leaf)| leaf.tabs.get(leaf.active.0).copied())
    }

    /// 열려 있는 패널들(배치 안과 떠 있는 패널).
    pub fn panels(&self) -> Vec<Panel> {
        let docked = self.state.iter_all_tabs().map(|(_, panel)| *panel);
        docked.chain(self.floating()).collect()
    }

    /// 도킹을 해제해 자기 창에 떠 있는 패널들.
    pub fn floating(&self) -> Vec<Panel> {
        self.floating.iter().map(|f| f.panel).collect()
    }

    /// 패널과 같은 묶음(탭을 나눠 쓰는 자리)에 있는 패널들. 떠 있는 패널은 혼자다.
    pub fn group(&self, panel: Panel) -> Vec<Panel> {
        if self.floating.iter().any(|f| f.panel == panel) {
            return vec![panel];
        }
        self.state
            .find_tab(&panel)
            .and_then(|path| self.state.leaf(path.node_path()).ok())
            .map_or_else(Vec::new, |leaf| leaf.tabs.clone())
    }

    /// 패널이 든 묶음이 마지막으로 그려진 자리(탭 줄 포함). 다른 패널을 최대화했으면 보이지 않는다. 떠 있는
    /// 패널은 그 창 안의 자리다(운영체제 창이면 그 창의 좌표).
    pub fn rect(&self, panel: Panel) -> Option<Rect> {
        if let Some(floating) = self.floating.iter().find(|f| f.panel == panel) {
            return floating.state.iter_leaves().next().map(|(_, leaf)| leaf.rect);
        }
        if let Some(state) = &self.maximized {
            let path = state.find_tab(&panel)?;
            return Some(state.leaf(path.node_path()).ok()?.rect);
        }
        let path = self.state.find_tab(&panel)?;
        Some(self.state.leaf(path.node_path()).ok()?.rect)
    }

    /// 패널을 앞으로 가져와 포커스를 준다. 떠 있는 패널은 그 창을 앞으로 가져온다. 닫혀 있었으면 기본 묶음
    /// 자리로 다시 열고, 떠 있다가 닫혔으면 그 창 자리에 다시 띄운다(FilmCraft와 같다). 다른 패널을
    /// 최대화했으면 배치를 되돌린다(그 패널이 가려지지 않게, FilmCraft가 소스 패널을 열 때와 같다).
    pub fn show_panel(&mut self, panel: Panel) {
        if let Some(floating) = self.floating.iter_mut().find(|f| f.panel == panel) {
            floating.raise = true;
            self.floating_focus = Some(panel);
            return;
        }
        let closed = self.state.find_tab(&panel).is_none();
        if closed && let Some(i) = self.closed.iter().position(|(p, _)| *p == panel) {
            let (_, rect) = self.closed.remove(i);
            self.floating.push(Floating::new(panel, rect, None));
            self.floating_focus = Some(panel);
            return;
        }
        if self.maximized().is_some_and(|m| m != panel) {
            self.maximized = None;
        }
        if closed {
            let home = panel
                .home()
                .iter()
                .find_map(|other| self.state.find_tab(other).map(|path| path.node_path()));
            match home {
                Some(node) => {
                    if let Ok(leaf) = self.state.leaf_mut(node) {
                        leaf.append_tab(panel);
                    }
                }
                None => self.state.push_to_first_leaf(panel),
            }
        }
        if let Some(path) = self.state.find_tab(&panel) {
            let _ = self.state.set_active_tab(path);
            self.state.set_focused_node_and_surface(path.node_path());
        }
        self.floating_focus = None;
    }

    /// 패널을 배치에서 떼어 `rect` 자리의 자기 창에 띄운다. 배치에 남는 마지막 패널은 떼지 않는다(FilmCraft와
    /// 같다). 떼었으면 참.
    fn float(&mut self, panel: Panel, rect: Rect) -> bool {
        let tree = self.state.main_surface();
        let Some((node, tab)) = tree.find_tab(&panel) else {
            return false;
        };
        if tree.num_tabs() <= 1 {
            return false;
        }
        let origin = origin(tree, node, tab);
        if let Some(path) = self.state.find_tab(&panel) {
            self.state.remove_tab(path);
        }
        self.maximized = None;
        self.menu = None;
        self.floating.push(Floating::new(panel, rect, origin));
        self.floating_focus = Some(panel);
        true
    }

    /// 떼어 낼 패널의 창 자리: 패널이 있던 자리(`at`이 있으면 그 자리)에 패널만 한 크기. 운영체제 창이면
    /// 화면 좌표다.
    fn float_rect(&self, panel: Panel, at: Option<Pos2>, ctx: &egui::Context) -> Rect {
        let docked = self
            .state
            .find_tab(&panel)
            .and_then(|path| self.state.leaf(path.node_path()).ok())
            .map(|leaf| leaf.rect)
            .filter(|rect| rect.is_positive());
        let size = docked.map_or(FLOATING_MIN, |rect| rect.size().max(FLOATING_MIN));
        let min = at
            .or(docked.map(|rect| rect.min + FLOATING_OFFSET))
            .unwrap_or(Pos2::ZERO + FLOATING_OFFSET);
        let window = if ctx.embed_viewports() {
            Vec2::ZERO
        } else {
            ctx.input(|i| i.viewport().inner_rect)
                .map_or(Vec2::ZERO, |r| r.min.to_vec2())
        };
        Rect::from_min_size(min + window, size)
    }

    /// 떠 있는 패널을 배치로 돌려보낸다: 떼어 내기 전 자리로, 그 자리가 없어졌으면 처음 배치에서 있던 묶음으로.
    fn dock(&mut self, panel: Panel) {
        let Some(i) = self.floating.iter().position(|f| f.panel == panel) else {
            return;
        };
        let floating = self.floating.remove(i);
        self.menu = None;
        if let Some(origin) = floating.origin {
            restore(self.state.main_surface_mut(), panel, origin);
        }
        self.show_panel(panel);
    }

    /// 패널을 닫는다. 떠 있던 패널은 창 자리를 기억해 두고, 배치에서 닫은 패널은 잊는다(FilmCraft와 같다).
    fn close(&mut self, panel: Panel) {
        self.closed.retain(|(p, _)| *p != panel);
        self.menu = None;
        if let Some(i) = self.floating.iter().position(|f| f.panel == panel) {
            let floating = self.floating.remove(i);
            self.closed.push((panel, floating.shown.unwrap_or(floating.rect)));
            if self.floating_focus == Some(panel) {
                self.floating_focus = None;
            }
            return;
        }
        self.maximized = None;
        if let Some(path) = self.state.find_tab(&panel) {
            self.state.remove_tab(path);
        }
    }

    /// ≡ 메뉴에서 고른 것을 한다.
    fn choose(&mut self, panel: Panel, choice: MenuChoice, ctx: &egui::Context) {
        match choice {
            MenuChoice::Close => self.close(panel),
            MenuChoice::Undock => {
                let rect = self.float_rect(panel, None, ctx);
                self.float(panel, rect);
            }
            MenuChoice::Dock => self.dock(panel),
            MenuChoice::Maximize => self.toggle_maximize(panel),
        }
        self.menu = None;
    }

    /// 포커스를 가진 패널(그 묶음에서 앞에 있는 탭). 떠 있는 패널의 창을 눌렀으면 그 패널, 최대화했으면 그 패널.
    pub fn focused(&self) -> Option<Panel> {
        if let Some(panel) = self.floating_focus {
            return Some(panel);
        }
        if let Some(panel) = self.maximized() {
            return Some(panel);
        }
        let node = self.state.focused_leaf()?;
        let leaf = self.state.leaf(node).ok()?;
        leaf.tabs.get(leaf.active.0).copied()
    }

    /// 패널 배치와 떠 있는 패널의 창들을 그린다.
    pub fn show(&mut self, ui: &mut Ui, body: &mut dyn PanelBody) {
        // 도구와 오디오 미터만 있는 묶음은 탭 줄 없이 그린다.
        for (_, leaf) in self.state.iter_leaves_mut() {
            leaf.tab_bar_hidden = !leaf.tabs.is_empty() && leaf.tabs.iter().all(|p| p.bare());
        }
        self.pin_widths();
        let active: Vec<Panel> = self
            .state
            .iter_leaves()
            .filter_map(|(_, leaf)| leaf.tabs.get(leaf.active.0).copied())
            .collect();
        let mut menu_request = None;
        // ⌘(다른 운영체제는 Ctrl)를 누른 채 탭을 끌어 놓으면 그 자리에 도킹을 해제한다(FilmCraft와 같다).
        let undocking = ui.input(|i| i.modifiers.command);
        let mut undock_drag = None;
        // 최대화한 패널이 배치에서 사라졌으면(닫기) 되돌린다.
        if self.maximized().is_some_and(|p| self.state.find_tab(&p).is_none()) {
            self.maximized = None;
        }
        if let Some(state) = &mut self.maximized {
            let active: Vec<Panel> = state.iter_all_tabs().map(|(_, p)| *p).collect();
            let mut viewer = Viewer {
                body,
                active: &active,
                menu_request: &mut menu_request,
                undock_drag: None,
            };
            DockArea::new(state)
                .id(egui::Id::unique("katarina-dock-maximized"))
                .style(style(ui.style()))
                .show_close_buttons(false)
                .show_add_buttons(false)
                .show_leaf_close_all_buttons(false)
                .show_leaf_collapse_buttons(false)
                .tab_context_menus(false)
                .draggable_tabs(false)
                .show_inside(ui, &mut viewer);
            if let Some(rect) = state.iter_leaves().next().map(|(_, leaf)| leaf.rect)
                && self.floating_focus.is_none()
            {
                ui.painter()
                    .rect_stroke(rect, 0.0, Stroke::new(1.0, theme::focus()), StrokeKind::Inside);
            }
        } else {
            let mut viewer = Viewer {
                body,
                active: &active,
                menu_request: &mut menu_request,
                undock_drag: Some(&mut undock_drag),
            };
            DockArea::new(&mut self.state)
                .id(egui::Id::unique("katarina-dock"))
                .style(style(ui.style()))
                .show_close_buttons(false)
                .show_add_buttons(false)
                .show_leaf_close_all_buttons(false)
                .show_leaf_collapse_buttons(false)
                .tab_context_menus(false)
                .hidable_tab_bars(true)
                .draggable_tabs(!undocking)
                .show_inside(ui, &mut viewer);
            self.remember_widths();

            // 포커스를 가진 패널 둘레의 파란 선.
            if let Some(rect) = self
                .state
                .focused_leaf()
                .and_then(|node| self.state.leaf(node).ok())
                .map(|leaf| leaf.rect)
                && self.floating_focus.is_none()
            {
                ui.painter()
                    .rect_stroke(rect, 0.0, Stroke::new(1.0, theme::focus()), StrokeKind::Inside);
            }
        }
        // 앱 창의 배치를 누르면 떠 있는 패널의 포커스가 풀린다(누른 패널이 포커스를 받는다).
        if ui.input(|i| i.pointer.any_pressed()) && ui.rect_contains_pointer(ui.max_rect()) {
            self.floating_focus = None;
        }

        let mut chosen = self.show_floating(ui.ctx(), body, &mut menu_request);
        // 끌던 탭을 놓았다. 앱 창 밖(다른 모니터)이면 놓은 자리의 화면을 꽉 채운 창에, ⌘(Ctrl)를 누른 채
        // 끌었으면 놓은 자리에 띄운다. 그 밖에는 egui_dock이 배치 안에서 옮긴다.
        if ui.input(|i| i.pointer.primary_released())
            && let Some((panel, at, command)) = self.dragging.take()
        {
            let ctx = ui.ctx();
            let at = ctx.pointer_latest_pos().unwrap_or(at);
            if outside_window(ctx, at) {
                // 창 가운데가 놓은 자리다: 창이 대부분 그 화면에 있어야 그 화면에서 최대화된다.
                let rect = self.float_rect(panel, Some(at), ctx);
                if self.float(panel, rect.translate(-rect.size() / 2.0))
                    && let Some(floating) = self.floating.last_mut()
                {
                    floating.maximize = true;
                }
            } else if command {
                let rect = self.float_rect(panel, Some(at), ctx);
                self.float(panel, rect);
            }
        }
        self.dragging = undock_drag.map(|(panel, at)| (panel, at, undocking));
        // ⌘(Ctrl)를 누른 채 끄는 동안 창이 뜰 자리를 보여 준다.
        if let Some((panel, at, true)) = self.dragging {
            let size = self.float_rect(panel, None, ui.ctx()).size();
            let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("undock-ghost"));
            ui.ctx().layer_painter(layer).rect_stroke(
                Rect::from_min_size(at, size),
                0.0,
                Stroke::new(2.0, theme::focus()),
                StrokeKind::Inside,
            );
        }

        let just_opened = menu_request.is_some();
        if let Some((panel, at)) = menu_request {
            self.menu = Some((panel, at, ui.ctx().viewport_id()));
        }
        let items = MenuItems {
            floating: self
                .menu
                .is_some_and(|(p, ..)| self.floating.iter().any(|f| f.panel == p)),
            maximized: self.maximized.is_some(),
            can_undock: self.state.main_surface().num_tabs() > 1,
        };
        chosen.extend(panel_menu(ui.ctx(), &mut self.menu, just_opened, items));
        for (panel, choice) in chosen {
            self.choose(panel, choice, ui.ctx());
        }
    }

    /// 떠 있는 패널들의 창을 그린다. 창마다 운영체제 창(즉시 뷰포트)이고, 창을 따로 띄울 수 없으면(테스트)
    /// 앱 창 안의 `egui::Window`다. 운영체제 창의 ≡ 메뉴는 그 창에 그리고 고른 것을 돌려준다.
    fn show_floating(
        &mut self,
        ctx: &egui::Context,
        body: &mut dyn PanelBody,
        menu_request: &mut Option<(Panel, Pos2)>,
    ) -> Vec<(Panel, MenuChoice)> {
        let embedded = ctx.embed_viewports();
        // 앱 창에 모달 창이 떠 있으면 다른 창의 패널도 누를 수 없고 키도 받지 않는다(egui의 모달은 앱 창만
        // 막는다, FilmCraft와 같다).
        let blocked = ctx.memory(|m| m.top_modal_layer()).is_some();
        let mut chosen = Vec::new();
        let mut closed = Vec::new();
        for floating in &mut self.floating {
            let panel = floating.panel;
            let focused = self.floating_focus == Some(panel);
            let mut pressed = false;
            // 지난 프레임에 없던 창은 새로 만들어진다: 마지막으로 있던 자리에 띄운다.
            let frame = ctx.cumulative_frame_nr();
            if floating.frame + 1 < frame
                && let Some(shown) = floating.shown
            {
                floating.rect = shown;
            }
            floating.frame = frame;
            let maximize = std::mem::take(&mut floating.maximize);
            if embedded {
                let id = egui::Id::unique(("katarina-panel-window", panel));
                if std::mem::take(&mut floating.raise) {
                    ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, id));
                }
                let mut open = true;
                let window = egui::Window::new(panel.title())
                    .id(id)
                    .open(&mut open)
                    .default_rect(floating.rect)
                    .collapsible(false)
                    .show(ctx, |ui| floating_contents(ui, floating, body, menu_request, focused));
                if let Some(window) = window {
                    pressed = ctx.input(|i| i.pointer.any_pressed()) && window.response.contains_pointer();
                    floating.shown = Some(window.response.rect);
                }
                if !open {
                    closed.push(panel);
                }
            } else {
                let viewport = ViewportId::from_hash_of(("katarina-panel-window", panel));
                if std::mem::take(&mut floating.raise) {
                    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Focus);
                }
                let mut builder = egui::ViewportBuilder::default()
                    .with_title(panel.title())
                    .with_position(floating.rect.min)
                    .with_inner_size(floating.rect.size())
                    .with_min_inner_size(FLOATING_MIN / 2.0);
                if maximize {
                    builder = builder.with_maximized(true);
                }
                if !panel.document_window() {
                    // 도구 창: 작업 표시줄에 따로 나오지 않고 최소화·최대화 단추가 없다.
                    builder = builder
                        .with_taskbar(false)
                        .with_minimize_button(false)
                        .with_maximize_button(false);
                }
                let menu = &mut self.menu;
                ctx.show_viewport_immediate(viewport, builder, |ui, class| {
                    // 창을 따로 띄울 수 없는 환경이면 egui가 앱 창 안에 그린다: 키와 메뉴는 앱 창 것이다.
                    let own = class != ViewportClass::EmbeddedWindow;
                    if own && !blocked {
                        body.window_keys(ui);
                    }
                    ui.painter().rect_filled(ui.max_rect(), 0.0, theme::app_bg());
                    if blocked {
                        ui.disable();
                    }
                    let mut request = None;
                    floating_contents(ui, floating, body, &mut request, focused);
                    if !own {
                        *menu_request = request.or(*menu_request);
                        return;
                    }
                    ui.input(|i| {
                        pressed = i.pointer.any_pressed();
                        if i.viewport().close_requested() {
                            closed.push(panel);
                        }
                        if let (Some(outer), Some(inner)) = (i.viewport().outer_rect, i.viewport().inner_rect) {
                            floating.shown = Some(Rect::from_min_size(outer.min, inner.size()));
                        }
                    });
                    let just_opened = request.is_some();
                    if let Some((panel, at)) = request {
                        *menu = Some((panel, at, ui.ctx().viewport_id()));
                    }
                    let items = MenuItems {
                        floating: true,
                        maximized: false,
                        can_undock: false,
                    };
                    chosen.extend(panel_menu(ui.ctx(), menu, just_opened, items));
                });
            }
            if pressed {
                self.floating_focus = Some(panel);
            }
        }
        // 창을 닫으면 패널을 닫는다(프리미어·FilmCraft와 같다). 창 메뉴로 다시 열면 그 자리에 뜬다.
        chosen.extend(closed.into_iter().map(|panel| (panel, MenuChoice::Close)));
        chosen
    }

    /// 도구와 오디오 미터의 너비(점)에 맞춰 경계 비율을 정한다.
    fn pin_widths(&mut self) {
        self.pinned.clear();
        let tree = self.state.main_surface_mut();
        for index in 0..tree.len() {
            let node = NodeIndex(index);
            let Some((width, fraction)) = pinned_fraction(tree, node, self.tools_width, self.meters_width) else {
                continue;
            };
            if width > 0.0
                && let Node::Horizontal(split) = &mut tree[node]
            {
                split.fraction = fraction;
                self.pinned.push((node, fraction));
            }
        }
    }

    /// 사용자가 경계를 끌었으면 그 너비를 기억한다.
    fn remember_widths(&mut self) {
        let tree = self.state.main_surface();
        for &(node, set) in &self.pinned {
            if node.0 >= tree.len() {
                continue;
            }
            let Node::Horizontal(split) = &tree[node] else { continue };
            if (split.fraction - set).abs() < 1e-4 {
                continue;
            }
            // 경계선은 양쪽 패널에서 절반씩 차지한다.
            let width = split.rect.width();
            if leaf_is(tree, node.left(), Panel::Tools) {
                self.tools_width = (split.fraction * width - GAP / 2.0).max(32.0);
            } else if leaf_is(tree, node.right(), Panel::AudioMeters) {
                self.meters_width = ((1.0 - split.fraction) * width - GAP / 2.0).max(40.0);
            }
        }
    }
}

/// 이 분할이 도구나 오디오 미터를 끼고 있으면 (분할 너비, 맞출 비율).
fn pinned_fraction(tree: &egui_dock::Tree<Panel>, node: NodeIndex, tools: f32, meters: f32) -> Option<(f32, f32)> {
    let Node::Horizontal(split) = &tree[node] else {
        return None;
    };
    let width = split.rect.width();
    if width <= 0.0 {
        return Some((0.0, split.fraction));
    }
    // 경계선은 양쪽 패널에서 절반씩 차지하므로 그만큼 더한다.
    let fraction = if leaf_is(tree, node.left(), Panel::Tools) {
        (tools + GAP / 2.0) / width
    } else if leaf_is(tree, node.right(), Panel::AudioMeters) {
        1.0 - (meters + GAP / 2.0) / width
    } else {
        return None;
    };
    Some((width, fraction.clamp(0.02, 0.98)))
}

fn leaf_is(tree: &egui_dock::Tree<Panel>, node: NodeIndex, panel: Panel) -> bool {
    node.0 < tree.len() && matches!(&tree[node], Node::Leaf(leaf) if leaf.tabs == [panel])
}

/// `node`의 `tab`번째 패널을 떼어 내기 전 자리.
fn origin(tree: &Tree<Panel>, node: NodeIndex, tab: TabIndex) -> Option<Origin> {
    let leaf = tree.leaf(node).ok()?;
    if leaf.tabs.len() > 1 {
        let with = leaf
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != tab.0)
            .map(|(_, p)| *p);
        return Some(Origin::Tabs {
            with: with.collect(),
            index: tab.0,
        });
    }
    let parent = node.parent()?;
    let sibling = if node.is_left() { parent.right() } else { parent.left() };
    let (split, fraction) = match &tree[parent] {
        Node::Horizontal(s) => (if node.is_left() { Split::Left } else { Split::Right }, s.fraction),
        Node::Vertical(s) => (if node.is_left() { Split::Above } else { Split::Below }, s.fraction),
        _ => return None,
    };
    let beside = tree
        .iter()
        .enumerate()
        .filter(|(i, _)| descends(NodeIndex(*i), sibling))
        .filter_map(|(_, node)| node.tabs())
        .flatten()
        .copied()
        .collect();
    Some(Origin::Split {
        beside,
        split,
        fraction,
    })
}

/// `at`(앱 창 좌표)이 앱 창 밖(다른 모니터 등)인지. 운영체제 창을 띄울 수 없으면(테스트) 늘 아니다.
fn outside_window(ctx: &egui::Context, at: Pos2) -> bool {
    if ctx.embed_viewports() {
        return false;
    }
    match ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect)) {
        (Some(outer), Some(inner)) => !outer.contains(at + inner.min.to_vec2()),
        _ => !ctx.content_rect().contains(at),
    }
}

/// `node`가 `top`이거나 그 아래 노드인지.
fn descends(mut node: NodeIndex, top: NodeIndex) -> bool {
    loop {
        if node == top {
            return true;
        }
        match node.parent() {
            Some(parent) => node = parent,
            None => return false,
        }
    }
}

/// 패널을 `origin` 자리에 다시 넣는다. 그 자리의 패널들이 배치에 없으면 넣지 않는다.
fn restore(tree: &mut Tree<Panel>, panel: Panel, origin: Origin) {
    match origin {
        Origin::Tabs { with, index } => {
            let Some((node, _)) = tree.find_tab_from(|p| with.contains(p)) else {
                return;
            };
            let Ok(leaf) = tree.leaf_mut(node) else { return };
            leaf.insert_tab(index.min(leaf.tabs.len()), panel);
        }
        Origin::Split {
            beside,
            split,
            fraction,
        } => {
            // 옆에 있던 패널들을 모두 품는 가장 작은 노드를 그때처럼 나눈다.
            let anchor = tree
                .iter()
                .enumerate()
                .filter(|(_, node)| node.tabs().is_some_and(|tabs| tabs.iter().any(|p| beside.contains(p))))
                .map(|(i, _)| NodeIndex(i))
                .reduce(|mut a, mut b| {
                    // 노드 번호는 부모가 자식보다 작다: 큰 쪽을 올리면 공통 조상에서 만난다.
                    while a != b {
                        if a.0 > b.0 {
                            a = a.parent().unwrap_or(NodeIndex::root());
                        } else {
                            b = b.parent().unwrap_or(NodeIndex::root());
                        }
                    }
                    a
                });
            let Some(anchor) = anchor else { return };
            tree.split(anchor, split, fraction, Node::leaf(panel));
        }
    }
}

/// ≡ 메뉴에 무엇을 보일지.
#[derive(Clone, Copy)]
struct MenuItems {
    /// 떠 있는 패널의 메뉴: "패널 도킹"을 보이고, 최대화는 없다.
    floating: bool,
    maximized: bool,
    /// 배치에 다른 패널이 남아 도킹을 해제할 수 있다.
    can_undock: bool,
}

/// ≡ 패널 메뉴. 메뉴를 연 창(`menu`의 뷰포트)을 그릴 때만 그리고, 다른 창을 누르면 닫는다(FilmCraft와 같다).
/// `just_opened`: 이번 프레임의 클릭으로 열렸다. 그 클릭은 메뉴 바깥이지만 닫지 않는다.
fn panel_menu(
    ctx: &egui::Context,
    menu: &mut Option<(Panel, Pos2, ViewportId)>,
    just_opened: bool,
    items: MenuItems,
) -> Option<(Panel, MenuChoice)> {
    let (panel, at, owner) = (*menu)?;
    if owner != ctx.viewport_id() {
        if ctx.input(|i| i.pointer.any_pressed()) {
            *menu = None;
        }
        return None;
    }
    let mut choice = None;
    let area = egui::Area::new(egui::Id::unique("panel-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                theme::menu_style(ui.style_mut());
                ui.set_min_width(180.0);
                if ui.button(t!("패널 닫기")).clicked() {
                    choice = Some(MenuChoice::Close);
                }
                if items.floating {
                    if ui.button(t!("패널 도킹")).clicked() {
                        choice = Some(MenuChoice::Dock);
                    }
                    return;
                }
                if ui
                    .add_enabled(items.can_undock, egui::Button::new(t!("패널 도킹 해제")))
                    .clicked()
                {
                    choice = Some(MenuChoice::Undock);
                }
                let maximize = if items.maximized {
                    t!("프레임 복원")
                } else {
                    t!("프레임 최대화")
                };
                if ui.button(maximize).clicked() {
                    choice = Some(MenuChoice::Maximize);
                }
            });
        });
    if choice.is_some() || (!just_opened && area.response.clicked_elsewhere()) {
        *menu = None;
    }
    choice.map(|choice| (panel, choice))
}

/// 떠 있는 창 하나의 내용: 탭 하나짜리 배치(도킹했을 때와 같은 탭 줄과 패널 본문).
fn floating_contents(
    ui: &mut Ui,
    floating: &mut Floating,
    body: &mut dyn PanelBody,
    menu_request: &mut Option<(Panel, Pos2)>,
    focused: bool,
) {
    let active = [floating.panel];
    let mut viewer = Viewer {
        body,
        active: &active,
        menu_request,
        undock_drag: None,
    };
    DockArea::new(&mut floating.state)
        .id(egui::Id::unique(("katarina-dock-floating", floating.panel)))
        .style(style(ui.style()))
        .show_close_buttons(false)
        .show_add_buttons(false)
        .show_leaf_close_all_buttons(false)
        .show_leaf_collapse_buttons(false)
        .tab_context_menus(false)
        .draggable_tabs(false)
        .show_inside(ui, &mut viewer);
    if focused && let Some((_, leaf)) = floating.state.iter_leaves().next() {
        ui.painter()
            .rect_stroke(leaf.rect, 0.0, Stroke::new(1.0, theme::focus()), StrokeKind::Inside);
    }
}

struct Viewer<'a> {
    body: &'a mut dyn PanelBody,
    /// 각 묶음에서 앞에 나와 있는 탭.
    active: &'a [Panel],
    menu_request: &'a mut Option<(Panel, Pos2)>,
    /// 끌고 있는 탭과 포인터. 놓으면 `Layout::show`가 도킹을 해제할지 정한다.
    undock_drag: Option<&'a mut Option<(Panel, Pos2)>>,
}

impl TabViewer for Viewer<'_> {
    type Tab = Panel;

    fn id(&mut self, tab: &mut Panel) -> egui::Id {
        egui::Id::unique(("panel", *tab))
    }

    /// 앞에 나온 탭은 이름에 밑줄을 긋고 ≡ 메뉴 표시를 붙인다(프리미어·FilmCraft의 탭 모양).
    fn title(&mut self, tab: &mut Panel) -> WidgetText {
        let active = self.active.contains(tab);
        let color = if active {
            theme::tab_text_active()
        } else {
            theme::tab_text()
        };
        let mut job = LayoutJob::default();
        job.append(
            tab.title(),
            0.0,
            TextFormat {
                font_id: theme::ui(12.0),
                color,
                underline: if active { Stroke::new(1.0, color) } else { Stroke::NONE },
                ..Default::default()
            },
        );
        if active {
            job.append(
                "≡",
                6.0,
                TextFormat {
                    font_id: theme::ui(12.0),
                    color,
                    ..Default::default()
                },
            );
        }
        job.into()
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Panel) {
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, theme::panel_bg());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("panel-body", *tab)));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        self.body.panel(&mut child, *tab);
        ui.allocate_rect(rect, Sense::hover());
    }

    /// 앞에 나온 탭의 ≡ 부분을 누르면 패널 메뉴를 연다. 끌고 있으면 끄는 탭으로 알린다.
    fn on_tab_button(&mut self, tab: &mut Panel, response: &egui::Response) {
        if response.clicked()
            && self.active.contains(tab)
            && response
                .interact_pointer_pos()
                .is_some_and(|p| p.x >= response.rect.right() - 22.0)
        {
            *self.menu_request = Some((*tab, response.rect.left_bottom()));
        }
        // ⌘(Ctrl)를 누른 채 끌면 이 탭을 끈다. 보통 끌기는 egui_dock이 끄는데, 그동안에는 이 탭 대신
        // `탭 id.with("dragged")` 위젯을 넘긴다(egui_dock 0.23 `show/leaf.rs`).
        let dragged = response.dragged()
            || response
                .ctx
                .dragged_id()
                .is_some_and(|id| id.with("dragged") == response.id);
        if let Some(drag) = self.undock_drag.as_deref_mut()
            && dragged
            && let Some(at) = response.ctx.pointer_latest_pos()
        {
            *drag = Some((*tab, at));
        }
    }

    fn allowed_in_windows(&self, _tab: &mut Panel) -> bool {
        false
    }

    fn scroll_bars(&self, _tab: &Panel) -> [bool; 2] {
        [false, false]
    }

    fn is_closeable(&self, _tab: &Panel) -> bool {
        true
    }
}

/// 탭과 경계의 모양. 탭은 배경 없이 글자만, 경계는 검은 틈이다.
fn style(egui_style: &egui::Style) -> Style {
    let mut style = Style::from_egui(egui_style);
    style.main_surface_border_stroke = Stroke::NONE;
    style.main_surface_border_rounding = CornerRadius::ZERO;
    style.dock_area_padding = Some(Margin::ZERO);

    style.separator.width = GAP;
    style.separator.extra = 0.0;
    style.separator.color_idle = theme::app_bg();
    style.separator.color_hovered = theme::focus().gamma_multiply(0.6);
    style.separator.color_dragged = theme::focus();

    style.tab_bar.bg_fill = theme::panel_bg();
    style.tab_bar.height = theme::TAB_H;
    style.tab_bar.hline_color = theme::panel_bg();
    style.tab_bar.corner_radius = CornerRadius::ZERO;
    style.tab_bar.inner_margin = Margin {
        left: 4,
        right: 4,
        top: 0,
        bottom: 0,
    };
    style.tab_bar.fill_tab_bar = false;

    let plain = |text: Color32| egui_dock::TabInteractionStyle {
        outline_color: Color32::TRANSPARENT,
        corner_radius: CornerRadius::ZERO,
        bg_fill: theme::panel_bg(),
        text_color: text,
    };
    style.tab.active = plain(theme::tab_text_active());
    style.tab.focused = plain(theme::tab_text_active());
    style.tab.hovered = plain(theme::tab_text_active());
    style.tab.inactive = plain(theme::tab_text());
    style.tab.active_with_kb_focus = plain(theme::tab_text_active());
    style.tab.focused_with_kb_focus = plain(theme::tab_text_active());
    style.tab.inactive_with_kb_focus = plain(theme::tab_text());
    style.tab.hline_below_active_tab_name = false;
    style.tab.spacing = 2.0;
    style.tab.minimum_width = None;
    style.tab.tab_body.inner_margin = Margin::ZERO;
    style.tab.tab_body.stroke = Stroke::NONE;
    style.tab.tab_body.corner_radius = CornerRadius::ZERO;
    style.tab.tab_body.bg_fill = theme::panel_bg();
    style.tab.tab_body.hidden_tab_bar_drag_height = None;

    // 탭 줄을 숨긴 묶음(도구, 오디오 미터)에 다시 보이기 단추를 그리지 않는다.
    style.buttons.show_tab_bar_size = 0.0;
    style.buttons.show_tab_bar_hover_expand = 0.0;
    style.buttons.show_tab_bar_color = Color32::TRANSPARENT;
    style.buttons.show_tab_bar_active_color = Color32::TRANSPARENT;

    style.overlay.selection_color = theme::accent().gamma_multiply(0.35);
    style.overlay.button_color = theme::text_dim();
    style
}
