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

use eframe::egui::{
    self, Color32, CornerRadius, Margin, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, WidgetText, text::LayoutJob,
    text::TextFormat,
};
use egui_dock::{DockArea, DockState, Node, NodeIndex, Style, TabViewer};

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
}

/// 작업 영역.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
            Panel::Project => "프로젝트",
            Panel::Info => "정보",
            Panel::Effects => "효과",
            Panel::History => "작업 내역",
            Panel::Tools => "도구",
            Panel::Timeline => "타임라인",
            Panel::AudioMeters => "오디오 미터",
            Panel::Source => "소스",
            Panel::EffectControls => "효과 컨트롤",
            Panel::Program => "프로그램",
            Panel::Properties => "속성",
            Panel::Text => "텍스트",
            Panel::ColorGrading => "색 보정",
            Panel::VideoScopes => "비디오 스코프",
            Panel::EssentialGraphics => "기본 그래픽",
            Panel::AudioTrackMixer => "오디오 트랙 믹서",
            Panel::EssentialSound => "기본 사운드",
            Panel::Markers => "마커",
            Panel::MediaBrowser => "미디어 브라우저",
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
        }
    }
}

/// 좁은 패널의 기본 너비(점).
const TOOLS_WIDTH: f32 = 64.0;
const METERS_WIDTH: f32 = 116.0;
/// 패널 사이 틈.
const GAP: f32 = 4.0;

/// 패널 본문을 그리는 쪽.
pub trait PanelBody {
    fn panel(&mut self, ui: &mut Ui, panel: Panel);
}

pub struct Layout {
    state: DockState<Panel>,
    workspace: Workspace,
    /// 지금 쓰지 않는 작업 영역의 배치.
    others: Vec<(Workspace, DockState<Panel>)>,
    tools_width: f32,
    meters_width: f32,
    /// 이번 프레임에 경계를 맞춰 둔 분할: (노드, 맞춘 비율).
    pinned: Vec<(NodeIndex, f32)>,
    /// 열려 있는 패널 메뉴(≡)와 그 위치.
    menu: Option<(Panel, Pos2)>,
    /// 최대화한 패널: 배치 영역을 혼자 차지하는 묶음(FilmCraft의 "프레임 최대화"). 배치 자체는 그대로 둔다.
    maximized: Option<DockState<Panel>>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            state: editing(),
            workspace: Workspace::Editing,
            others: Vec::new(),
            tools_width: TOOLS_WIDTH,
            meters_width: METERS_WIDTH,
            pinned: Vec::new(),
            menu: None,
            maximized: None,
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
    /// 지금 작업 영역을 기본 배치로 되돌린다(도구와 오디오 미터의 너비도).
    pub fn reset(&mut self) {
        self.state = default_of(self.workspace);
        self.tools_width = TOOLS_WIDTH;
        self.meters_width = METERS_WIDTH;
        self.pinned.clear();
        self.menu = None;
        self.maximized = None;
    }

    pub fn workspace(&self) -> Workspace {
        self.workspace
    }

    /// 작업 영역을 바꾼다: 지금 배치는 기억하고, 가는 작업 영역은 기억한 배치(없으면 기본 배치)로 연다.
    pub fn switch(&mut self, workspace: Workspace) {
        if workspace == self.workspace {
            return;
        }
        let saved = match self.others.iter().position(|(w, _)| *w == workspace) {
            Some(i) => self.others.remove(i).1,
            None => default_of(workspace),
        };
        let old = std::mem::replace(&mut self.state, saved);
        self.others.push((self.workspace, old));
        self.workspace = workspace;
        self.pinned.clear();
        self.menu = None;
        self.maximized = None;
    }

    /// 최대화한 패널.
    pub fn maximized(&self) -> Option<Panel> {
        let state = self.maximized.as_ref()?;
        state.iter_all_tabs().map(|(_, p)| *p).next()
    }

    /// 패널을 최대화하거나, 최대화한 패널이 있으면 배치를 되돌린다(FilmCraft `toggle_maximize`). 배치에 없는
    /// 패널은 최대화하지 않는다.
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

    /// 배치 안의 패널들.
    pub fn panels(&self) -> Vec<Panel> {
        self.state.iter_all_tabs().map(|(_, panel)| *panel).collect()
    }

    /// 패널과 같은 묶음(탭을 나눠 쓰는 자리)에 있는 패널들.
    pub fn group(&self, panel: Panel) -> Vec<Panel> {
        self.state
            .find_tab(&panel)
            .and_then(|path| self.state.leaf(path.node_path()).ok())
            .map_or_else(Vec::new, |leaf| leaf.tabs.clone())
    }

    /// 패널이 든 묶음이 마지막으로 그려진 자리(탭 줄 포함). 다른 패널을 최대화했으면 보이지 않는다.
    pub fn rect(&self, panel: Panel) -> Option<Rect> {
        if let Some(state) = &self.maximized {
            let path = state.find_tab(&panel)?;
            return Some(state.leaf(path.node_path()).ok()?.rect);
        }
        let path = self.state.find_tab(&panel)?;
        Some(self.state.leaf(path.node_path()).ok()?.rect)
    }

    /// 패널을 앞으로 가져와 포커스를 준다. 닫혀 있었으면 기본 묶음 자리로 다시 연다. 다른 패널을 최대화했으면
    /// 배치를 되돌린다(그 패널이 가려지지 않게, FilmCraft가 소스 패널을 열 때와 같다).
    pub fn show_panel(&mut self, panel: Panel) {
        if self.maximized().is_some_and(|m| m != panel) {
            self.maximized = None;
        }
        if self.state.find_tab(&panel).is_none() {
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
    }

    /// 포커스를 가진 패널(그 묶음에서 앞에 있는 탭). 최대화했으면 그 패널.
    pub fn focused(&self) -> Option<Panel> {
        if let Some(panel) = self.maximized() {
            return Some(panel);
        }
        let node = self.state.focused_leaf()?;
        let leaf = self.state.leaf(node).ok()?;
        leaf.tabs.get(leaf.active.0).copied()
    }

    /// 패널 배치를 그린다.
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
            if let Some(rect) = state.iter_leaves().next().map(|(_, leaf)| leaf.rect) {
                ui.painter()
                    .rect_stroke(rect, 0.0, Stroke::new(1.0, theme::FOCUS), StrokeKind::Inside);
            }
            let just_opened = menu_request.is_some();
            if just_opened {
                self.menu = menu_request;
            }
            self.panel_menu(ui, just_opened);
            return;
        }
        let mut viewer = Viewer {
            body,
            active: &active,
            menu_request: &mut menu_request,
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
            .show_inside(ui, &mut viewer);
        self.remember_widths();

        // 포커스를 가진 패널 둘레의 파란 선.
        if let Some(rect) = self
            .state
            .focused_leaf()
            .and_then(|node| self.state.leaf(node).ok())
            .map(|leaf| leaf.rect)
        {
            ui.painter()
                .rect_stroke(rect, 0.0, Stroke::new(1.0, theme::FOCUS), StrokeKind::Inside);
        }

        let just_opened = menu_request.is_some();
        if just_opened {
            self.menu = menu_request;
        }
        self.panel_menu(ui, just_opened);
    }

    /// ≡ 패널 메뉴.
    /// `just_opened`: 이번 프레임의 클릭으로 열렸다. 그 클릭은 메뉴 바깥이지만 닫지 않는다.
    fn panel_menu(&mut self, ui: &mut Ui, just_opened: bool) {
        let Some((panel, at)) = self.menu else { return };
        let mut close_panel = false;
        let mut maximize = false;
        let maximized = self.maximized.is_some();
        let area = egui::Area::new(egui::Id::unique("panel-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(at)
            .show(ui.ctx(), |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    theme::menu_style(ui.style_mut());
                    ui.set_min_width(180.0);
                    if ui.button("패널 닫기").clicked() {
                        close_panel = true;
                    }
                    if ui
                        .button(if maximized {
                            "프레임 복원"
                        } else {
                            "프레임 최대화"
                        })
                        .clicked()
                    {
                        maximize = true;
                    }
                });
            });
        if maximize {
            self.toggle_maximize(panel);
        } else if close_panel {
            self.maximized = None;
            if let Some(path) = self.state.find_tab(&panel) {
                self.state.remove_tab(path);
            }
            self.menu = None;
        } else if !just_opened && area.response.clicked_elsewhere() {
            self.menu = None;
        }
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

struct Viewer<'a> {
    body: &'a mut dyn PanelBody,
    /// 각 묶음에서 앞에 나와 있는 탭.
    active: &'a [Panel],
    menu_request: &'a mut Option<(Panel, Pos2)>,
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
            theme::TAB_TEXT_ACTIVE
        } else {
            theme::TAB_TEXT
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
        ui.painter().rect_filled(rect, 0.0, theme::PANEL_BG);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("panel-body", *tab)));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        self.body.panel(&mut child, *tab);
        ui.allocate_rect(rect, Sense::hover());
    }

    /// 앞에 나온 탭의 ≡ 부분을 누르면 패널 메뉴를 연다.
    fn on_tab_button(&mut self, tab: &mut Panel, response: &egui::Response) {
        if response.clicked()
            && self.active.contains(tab)
            && response
                .interact_pointer_pos()
                .is_some_and(|p| p.x >= response.rect.right() - 22.0)
        {
            *self.menu_request = Some((*tab, response.rect.left_bottom()));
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
    style.separator.color_idle = theme::APP_BG;
    style.separator.color_hovered = theme::FOCUS.gamma_multiply(0.6);
    style.separator.color_dragged = theme::FOCUS;

    style.tab_bar.bg_fill = theme::PANEL_BG;
    style.tab_bar.height = theme::TAB_H;
    style.tab_bar.hline_color = theme::PANEL_BG;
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
        bg_fill: theme::PANEL_BG,
        text_color: text,
    };
    style.tab.active = plain(theme::TAB_TEXT_ACTIVE);
    style.tab.focused = plain(theme::TAB_TEXT_ACTIVE);
    style.tab.hovered = plain(theme::TAB_TEXT_ACTIVE);
    style.tab.inactive = plain(theme::TAB_TEXT);
    style.tab.active_with_kb_focus = plain(theme::TAB_TEXT_ACTIVE);
    style.tab.focused_with_kb_focus = plain(theme::TAB_TEXT_ACTIVE);
    style.tab.inactive_with_kb_focus = plain(theme::TAB_TEXT);
    style.tab.hline_below_active_tab_name = false;
    style.tab.spacing = 2.0;
    style.tab.minimum_width = None;
    style.tab.tab_body.inner_margin = Margin::ZERO;
    style.tab.tab_body.stroke = Stroke::NONE;
    style.tab.tab_body.corner_radius = CornerRadius::ZERO;
    style.tab.tab_body.bg_fill = theme::PANEL_BG;
    style.tab.tab_body.hidden_tab_bar_drag_height = None;

    // 탭 줄을 숨긴 묶음(도구, 오디오 미터)에 다시 보이기 단추를 그리지 않는다.
    style.buttons.show_tab_bar_size = 0.0;
    style.buttons.show_tab_bar_hover_expand = 0.0;
    style.buttons.show_tab_bar_color = Color32::TRANSPARENT;
    style.buttons.show_tab_bar_active_color = Color32::TRANSPARENT;

    style.overlay.selection_color = theme::ACCENT.gamma_multiply(0.35);
    style.overlay.button_color = theme::TEXT_DIM;
    style
}
