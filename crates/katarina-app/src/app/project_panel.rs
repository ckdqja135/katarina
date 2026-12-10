//! 프로젝트 패널: 한 단계 위로 단추와 경로(프로젝트 이름 / 빈 / 하위 빈), 검색과 항목 수, 아이콘 보기(썸네일)나
//! 목록 보기, 아래 도구줄.
//!
//! 배치와 치수는 FilmCraft(`crates/ui-egui/src/panels/project.rs`, `project_views.rs`)와 같다.
//! 처음에는 아이콘 보기(크기 110)이고 이름순이다. 항목을 두 번 누르면 소스 모니터에 열고, 빈을 두 번 누르면
//! 그 자리에서 빈 안을 본다. 항목을 빈에 끌어 놓으면 그 빈으로, 위로 단추에 놓으면 한 단계 위로 옮긴다.
//! 검색은 보는 빈과 그 아래 모든 빈에서 찾는다. 빈 곳을 두 번 누르면 가져온다.

use eframe::egui::{
    self, Align2, Color32, Id, Painter, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};
use katarina_core::{AssetId, FrameRate, MediaAsset, MediaInfo, MediaKind, Synthetic};

use super::{Action, KatarinaApp, Pick};
use crate::icons::{self, Icon};
use crate::menu::Command;
use crate::text::{self, smpte};
use crate::theme;

const HEADER_H: f32 = 26.0;
/// 빈 탭 줄의 높이.
const TAB_H: f32 = 24.0;
const FOOTER_H: f32 = 32.0;
const ROW_H: f32 = 24.0;
const LIST_HEADER_H: f32 = 22.0;
/// 이름 칸 앞의 레이블 자리.
const LEAD_IN: f32 = 26.0;
const ICON_SIZES: (f32, f32) = (48.0, 400.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    List,
    Icon,
}

/// 정렬 기준. 목록 보기에서는 열 머리글을 누르면 그 열로 정렬한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortBy {
    UserOrder,
    Name,
    MediaType,
    FrameRate,
    MediaStart,
    MediaEnd,
    MediaDuration,
    VideoIn,
    VideoOut,
    VideoDuration,
    VideoInfo,
    AudioInfo,
}

/// 프로젝트 패널의 보기 상태.
pub struct ProjectView {
    pub view: View,
    pub icon_size: f32,
    pub sort: SortBy,
    pub descending: bool,
    pub search: String,
    /// 빈 ▸ 새 탭에서 열기로 연 탭들(FilmCraft `crates/ui-egui/src/panels/project.rs`의 빈 탭): 맨 앞은 프로젝트
    /// 탭이다. 고르지 않은 탭은 거기서 보던 빈(`None`이면 맨 위)을 기억하고, 고른 탭은 프로젝트가 보는 빈이다.
    tabs: Vec<Option<AssetId>>,
    active_tab: usize,
}

impl Default for ProjectView {
    fn default() -> Self {
        Self {
            view: View::Icon,
            icon_size: 110.0,
            sort: SortBy::Name,
            descending: false,
            search: String::new(),
            tabs: vec![None],
            active_tab: 0,
        }
    }
}

impl ProjectView {
    /// 다른 프로젝트를 열면 빈 탭을 닫는다.
    pub(super) fn reset_tabs(&mut self) {
        self.tabs = vec![None];
        self.active_tab = 0;
    }
}

impl KatarinaApp {
    /// 빈을 새 탭에서 열고 그 탭을 고른다.
    pub(super) fn open_bin_tab(&mut self, bin: AssetId) {
        let view = &mut self.project_view;
        view.tabs[view.active_tab] = self.project.shown_bin();
        view.tabs.push(Some(bin));
        view.active_tab = view.tabs.len() - 1;
        self.project.show_bin(Some(bin));
        self.choose(None);
    }

    pub(super) fn switch_bin_tab(&mut self, tab: usize) {
        let view = &mut self.project_view;
        if tab >= view.tabs.len() || tab == view.active_tab {
            return;
        }
        view.tabs[view.active_tab] = self.project.shown_bin();
        view.active_tab = tab;
        // 그사이 지운 빈이면 맨 위를 본다.
        if !self.project.show_bin(view.tabs[tab]) {
            self.project.show_bin(None);
        }
        self.choose(None);
    }

    /// 빈 탭을 닫는다(프로젝트 탭은 닫지 않는다). 고른 탭이면 앞 탭을 고른다.
    pub(super) fn close_bin_tab(&mut self, tab: usize) {
        if tab == 0 || tab >= self.project_view.tabs.len() {
            return;
        }
        if tab == self.project_view.active_tab {
            self.switch_bin_tab(tab - 1);
        }
        let view = &mut self.project_view;
        view.tabs.remove(tab);
        if view.active_tab > tab {
            view.active_tab -= 1;
        }
    }
}

/// 목록 보기의 열: 이름, 정렬 기준, 폭.
pub(super) const COLUMNS: [(&str, Option<SortBy>, f32); 12] = [
    ("이름", Some(SortBy::Name), 220.0),
    ("프레임 속도", Some(SortBy::FrameRate), 80.0),
    ("미디어 시작", Some(SortBy::MediaStart), 110.0),
    ("미디어 끝", Some(SortBy::MediaEnd), 110.0),
    ("미디어 지속 시간", Some(SortBy::MediaDuration), 110.0),
    ("비디오 시작 표시(In)", Some(SortBy::VideoIn), 110.0),
    ("비디오 끝 표시(Out)", Some(SortBy::VideoOut), 110.0),
    ("비디오 길이", Some(SortBy::VideoDuration), 110.0),
    ("비디오 정보", Some(SortBy::VideoInfo), 170.0),
    ("오디오 정보", Some(SortBy::AudioInfo), 170.0),
    ("테이프 이름", None, 110.0),
    ("설명", None, 170.0),
];

/// 아이콘 정렬 메뉴.
const SORTS: [(SortBy, &str); 7] = [
    (SortBy::UserOrder, "사용자 순서"),
    (SortBy::Name, "이름"),
    (SortBy::MediaType, "미디어 유형"),
    (SortBy::FrameRate, "프레임 속도"),
    (SortBy::MediaStart, "미디어 시작"),
    (SortBy::MediaEnd, "미디어 끝"),
    (SortBy::MediaDuration, "미디어 지속 시간"),
];

/// 한 항목에 보여 줄 값.
struct Item {
    asset: AssetId,
    order: usize,
    name: String,
    /// `None`이면 빈.
    kind: Option<MediaKind>,
    has_video: bool,
    has_audio: bool,
    rate: FrameRate,
    frames: i64,
    /// 원본 표시 구간(프레임).
    marked: (i64, i64),
    cells: [String; 12],
    /// 색상 매트인지(두 번 누르면 색을 고른다).
    matte: bool,
    /// 하위 클립을 만들 수 있는 파일(동영상·소리)인지, 하위 클립인지.
    subclippable: bool,
    subclip: bool,
    /// 파일에서 온 항목인지(미디어 연결·오프라인으로 만들기를 할 수 있다).
    file: bool,
    /// 오프라인이면 그 표시("오프라인", 파일이 없으면 "미디어 누락", FilmCraft와 같다).
    offline: Option<&'static str>,
    /// 프록시가 붙어 있는지("P" 표시, FilmCraft와 같다).
    proxy: bool,
}

/// 오프라인 표시의 색.
const OFFLINE: Color32 = Color32::from_rgb(0xe0, 0x5a, 0x5a);

/// 오프라인 표시: 빨간 바탕에 흰 글자. `anchor`가 표시의 `align` 자리다.
fn offline_badge(painter: &Painter, anchor: egui::Pos2, align: Align2, text: &str) {
    let galley = painter.layout_no_wrap(text.to_string(), theme::ui(10.0), Color32::WHITE);
    let rect = align.anchor_size(anchor, galley.size() + vec2(8.0, 2.0));
    painter.rect_filled(rect, 3.0, OFFLINE);
    painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

/// 프록시 표시: "P". 프록시 전환이 켜져 있으면 강조색, 꺼져 있으면 회색(FilmCraft와 같다).
fn proxy_badge(painter: &Painter, rect: Rect, on: bool) {
    painter.rect_filled(rect, 2.0, if on { theme::ACCENT } else { Color32::from_gray(70) });
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        "P",
        theme::ui(10.0),
        Color32::WHITE,
    );
}

/// 원본 길이를 보여 줄 격자와 프레임 수. 영상은 원본의 프레임 레이트, 사진은 기본 길이(5초),
/// 소리 파일은 시퀀스(없으면 30fps)의 프레임으로 센다.
pub(super) fn media_length(info: &MediaInfo, sequence_rate: Option<FrameRate>) -> (FrameRate, i64) {
    let rate = info.monitor_rate(sequence_rate.unwrap_or(FrameRate::new(30, 1).expect("valid")));
    (rate, info.placement_frames(rate))
}

/// 항목의 레이블 색(편집 ▸ 레이블로 붙인 색, 없으면 종류의 기본 레이블).
pub(super) fn label_color(project: &katarina_core::Project, asset: &MediaAsset) -> Color32 {
    crate::markers::color32(project.item_label(asset.id).rgb())
}

impl KatarinaApp {
    /// 프로젝트 패널에 보이는 항목들(보이는 순서).
    pub(super) fn shown_item_ids(&self) -> Vec<AssetId> {
        self.project_items().iter().map(|i| i.asset).collect()
    }

    /// 타임라인이나 빈으로 끄는 항목들: 고른 것 가운데 하나를 끌면 고른 것 모두(고른 순서), 아니면 그것만. 소스
    /// 모니터에서 끄는 것은 그것뿐이다(FilmCraft와 같다).
    pub(super) fn dragged_items(&self, drag: super::AssetDrag) -> Vec<AssetId> {
        if drag.from_source {
            vec![drag.asset]
        } else {
            self.item_targets(drag.asset)
        }
    }

    /// 프로젝트 패널에 보이는 항목인지: 보는 빈 바로 안의 것, 검색하면 그 아래 모든 빈에서 이름이 맞는 것.
    pub(super) fn project_item_shown(&self, id: AssetId) -> bool {
        let search = self.project_view.search.trim().to_lowercase();
        let shown = self.project.shown_bin();
        if search.is_empty() {
            self.project.bin_of(id) == shown
        } else {
            self.project.is_under(id, shown)
                && self
                    .item_name(id)
                    .is_some_and(|name| name.to_lowercase().contains(&search))
        }
    }

    fn project_items(&self) -> Vec<Item> {
        self.listed_items(false)
    }

    /// 프로젝트 패널에 보이는 항목의 순서(정렬 기준대로).
    pub(super) fn shown_order(&self) -> Vec<AssetId> {
        self.listed_items(false).into_iter().map(|i| i.asset).collect()
    }

    /// 찾기(편집 ▸ 찾기…)가 뒤지는 프로젝트의 모든 항목(모든 빈, 검색과 상관없이). (항목, 열마다의 글자).
    pub(super) fn every_item_cells(&self) -> Vec<(AssetId, [String; 12])> {
        self.listed_items(true)
            .into_iter()
            .map(|i| (i.asset, i.cells))
            .collect()
    }

    /// 프로젝트 패널의 항목들. `everywhere`면 보는 빈과 검색과 상관없이 모두.
    fn listed_items(&self, everywhere: bool) -> Vec<Item> {
        let search = if everywhere {
            String::new()
        } else {
            self.project_view.search.trim().to_lowercase()
        };
        let sequence_rate = self.project.sequence().map(|s| s.frame_rate());
        // 보는 빈 바로 안의 항목. 검색하면 그 아래 모든 빈의 항목.
        let shown = self.project.shown_bin();
        let here = |id: AssetId| {
            if everywhere {
                true
            } else if search.is_empty() {
                self.project.bin_of(id) == shown
            } else {
                self.project.is_under(id, shown)
            }
        };
        // 원본 파일들, 그다음 시퀀스들(시퀀스는 그 크기·길이의 원본처럼 보인다), 그다음 소스 그래픽들과 합성 항목들.
        let mut sequences: Vec<MediaAsset> = self.project.sequences().map(|s| s.as_source()).collect();
        sequences.extend(self.project.source_graphics());
        sequences.extend(self.project.synthetic_items().iter().map(|s| s.as_source()));
        let mut items: Vec<Item> = self
            .project
            .assets()
            .iter()
            .chain(&sequences)
            .enumerate()
            .filter_map(|(order, asset)| {
                let info = &asset.info;
                let name = asset.name();
                if !here(asset.id) || !search.is_empty() && !name.to_lowercase().contains(&search) {
                    return None;
                }
                let (rate, _) = media_length(info, sequence_rate);
                let frames = asset.placement_frames(rate);
                let marks = self.project.source_marks(asset.id);
                let marked = (
                    marks.mark_in.map_or(0, |t| rate.tick_to_frame(t)),
                    marks.mark_out.map_or(frames, |t| rate.tick_to_frame(t) + 1),
                );
                let video = info.video.as_ref().map_or_else(
                    || "없음".to_string(),
                    |v| match info.kind {
                        MediaKind::Sequence | MediaKind::Synthetic => format!("{} x {} (1.0)", v.width, v.height),
                        _ => format!("{}×{} · {}", v.width, v.height, v.codec.to_uppercase()),
                    },
                );
                let audio = match (info.kind, &info.audio) {
                    (MediaKind::Sequence, _) => String::new(),
                    (_, None) => "없음".to_string(),
                    (_, Some(a)) => format!("{} Hz · {}채널", a.sample_rate, a.channels),
                };
                let frame_rate = match info.kind {
                    MediaKind::AudioOnly => format!("{} Hz", info.frame_rate.num()),
                    _ => text::frame_rate(info.frame_rate),
                };
                let has_video = info.video.is_some();
                let video_mark = |s: String| if has_video { s } else { String::new() };
                let cells = [
                    name.clone(),
                    frame_rate,
                    smpte(0, rate),
                    smpte(frames - 1, rate),
                    smpte(frames, rate),
                    video_mark(smpte(marked.0, rate)),
                    video_mark(smpte(marked.1 - 1, rate)),
                    video_mark(smpte(marked.1 - marked.0, rate)),
                    video,
                    audio,
                    String::new(),
                    String::new(),
                ];
                Some(Item {
                    asset: asset.id,
                    order,
                    name,
                    kind: Some(info.kind),
                    has_video,
                    has_audio: info.audio.is_some(),
                    rate,
                    frames,
                    marked,
                    cells,
                    matte: matches!(info.synthetic, Some(katarina_core::Synthetic::ColorMatte { .. })),
                    subclippable: matches!(info.kind, MediaKind::Movie | MediaKind::AudioOnly)
                        && info.synthetic.is_none(),
                    subclip: asset.subclip.is_some(),
                    file: asset.has_file(),
                    offline: if asset.has_file() && asset.offline {
                        Some("오프라인")
                    } else if self.project.is_missing(asset.id) {
                        Some("미디어 누락")
                    } else {
                        None
                    },
                    proxy: asset.proxy.is_some(),
                })
            })
            .collect();
        let before = self.project.assets().len() + sequences.len();
        let bins = self
            .project
            .bins()
            .iter()
            .enumerate()
            .filter(|(_, b)| here(b.id) && (search.is_empty() || b.name.to_lowercase().contains(&search)));
        items.extend(bins.map(|(k, bin)| Item {
            asset: bin.id,
            order: before + k,
            name: bin.name.clone(),
            kind: None,
            has_video: false,
            has_audio: false,
            rate: FrameRate::new(30, 1).expect("valid"),
            frames: 0,
            marked: (0, 0),
            cells: std::array::from_fn(|i| if i == 0 { bin.name.clone() } else { String::new() }),
            matte: false,
            subclippable: false,
            subclip: false,
            file: false,
            offline: None,
            proxy: false,
        }));
        let seconds = |i: &Item, frames: i64| frames as f64 / i.rate.as_f64();
        let kind_order = |i: &Item| match i.kind {
            None => 0,
            Some(MediaKind::Movie) => 1,
            Some(MediaKind::Still) => 2,
            Some(MediaKind::AudioOnly) => 3,
            Some(MediaKind::Sequence) => 4,
            Some(MediaKind::Graphic) => 5,
            Some(MediaKind::Synthetic) => 6,
        };
        items.sort_by(|a, b| {
            let by = match self.project_view.sort {
                SortBy::UserOrder => a.order.cmp(&b.order),
                SortBy::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortBy::MediaType => kind_order(a).cmp(&kind_order(b)),
                SortBy::FrameRate => a.rate.as_f64().total_cmp(&b.rate.as_f64()),
                SortBy::MediaStart => std::cmp::Ordering::Equal,
                SortBy::MediaEnd | SortBy::MediaDuration => seconds(a, a.frames).total_cmp(&seconds(b, b.frames)),
                SortBy::VideoIn => seconds(a, a.marked.0).total_cmp(&seconds(b, b.marked.0)),
                SortBy::VideoOut => seconds(a, a.marked.1).total_cmp(&seconds(b, b.marked.1)),
                SortBy::VideoDuration => {
                    seconds(a, a.marked.1 - a.marked.0).total_cmp(&seconds(b, b.marked.1 - b.marked.0))
                }
                SortBy::VideoInfo => a.cells[8].cmp(&b.cells[8]),
                SortBy::AudioInfo => a.cells[9].cmp(&b.cells[9]),
            };
            let by = by.then(a.order.cmp(&b.order));
            if self.project_view.descending { by.reverse() } else { by }
        });
        items
    }
}

pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let mut full = ui.max_rect();
    let painter = ui.painter().clone();
    // 빈 탭이 열려 있으면 맨 위에 탭 줄.
    if app.project_view.tabs.len() > 1 {
        let strip = Rect::from_min_size(full.min, vec2(full.width(), TAB_H));
        bin_tabs(app, ui, strip, actions);
        full.min.y = strip.bottom();
    }
    let items = app.project_items();
    let shown = app.project.shown_bin();
    let total = app
        .project_item_ids()
        .into_iter()
        .filter(|id| app.project.bin_of(*id) == shown)
        .count();

    // 1줄: 한 단계 위로, 프로젝트 이름과 보는 빈까지의 경로.
    let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER_H));
    let up = Rect::from_center_size(pos2(header.left() + 20.0, header.center().y), vec2(24.0, 22.0));
    let response = ui
        .interact(up, Id::unique("project-up"), Sense::click())
        .on_hover_text("한 단계 위로");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, shown.is_some(), "한 단계 위로"));
    if let Some(bin) = shown {
        // 올라갈 곳이 있으면 테두리가 있는 단추로 보인다(FilmCraft와 같다).
        let fill = if response.hovered() {
            theme::HOVER
        } else {
            theme::FIELD_BG
        };
        painter.rect_filled(up, 3.0, fill);
        painter.rect_stroke(up, 3.0, Stroke::new(1.0, theme::FIELD_BORDER), StrokeKind::Inside);
        let parent = app.project.bin_of(bin);
        if response.clicked() {
            actions.push(Action::ShowBin(parent));
        }
        drop_target(app, ui, up, parent, actions);
    }
    let arrow = if shown.is_some() {
        theme::TEXT
    } else {
        theme::TEXT_FAINT
    };
    icons::paint(
        &painter,
        Rect::from_center_size(up.center(), vec2(14.0, 14.0)),
        Icon::ArrowUp,
        arrow,
    );
    let mut path = app
        .project_path
        .as_ref()
        .and_then(|p| p.file_name())
        .map_or_else(|| "제목 없음".to_string(), |n| n.to_string_lossy().into_owned());
    for bin in shown.map(|b| app.project.bin_path(b)).unwrap_or_default() {
        path.push_str(" / ");
        path.push_str(&bin.name);
    }
    let path_rect = Rect::from_min_max(
        pos2(up.right() + 8.0, header.top()),
        pos2(header.right() - 10.0, header.bottom()),
    );
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.scope_builder(egui::UiBuilder::new().max_rect(path_rect).layout(layout), |ui| {
        ui.add(egui::Label::new(RichText::new(path).size(11.5).color(theme::TEXT_DIM)).truncate());
    });

    // 2줄: 검색과 항목 수.
    let search_row = Rect::from_min_size(pos2(full.left(), header.bottom()), vec2(full.width(), 26.0));
    let search_rect = Rect::from_min_size(
        pos2(search_row.left() + 10.0, search_row.top() + 2.0),
        vec2((full.width() * 0.45).clamp(80.0, 240.0), 22.0),
    );
    let search = ui.put(
        search_rect,
        egui::TextEdit::singleline(&mut app.project_view.search)
            .hint_text("검색")
            .desired_width(search_rect.width()),
    );
    search.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "검색"));
    // 보이지 않는 항목(다른 빈에 있다)은 고른 것으로 치지 않는다. 고른 것이 없으면 하나뿐인 원본을 고른 것으로 본다.
    let mut chosen: Vec<AssetId> = app
        .chosen_assets
        .iter()
        .copied()
        .filter(|id| items.iter().any(|i| i.asset == *id))
        .collect();
    if app.chosen_assets.is_empty() {
        chosen.extend(app.chosen_item().filter(|id| items.iter().any(|i| i.asset == *id)));
    }
    let chosen = &chosen[..];
    let count = match chosen.len() {
        0 => format!("항목 {total}개"),
        n => format!("{total}개 중 {n}개 항목 선택됨"),
    };
    painter.text(
        pos2(search_row.right() - 10.0, search_row.center().y),
        Align2::RIGHT_CENTER,
        count,
        theme::ui(11.0),
        theme::TEXT_DIM,
    );

    // 내용 칸.
    let content = Rect::from_min_max(
        pos2(full.left() + 6.0, search_row.bottom() + 4.0),
        pos2(full.right() - 6.0, full.bottom() - FOOTER_H),
    );
    painter.rect_filled(content, 4.0, theme::PANEL_BG.gamma_multiply(0.92));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(content).id_salt("project-content"));
    inner.set_clip_rect(content.intersect(ui.clip_rect()));
    match app.project_view.view {
        View::Icon => icon_view(app, &mut inner, &items, chosen, actions),
        View::List => list_view(app, &mut inner, &items, chosen, actions),
    }

    footer(
        app,
        ui,
        Rect::from_min_max(pos2(full.left(), full.bottom() - FOOTER_H), full.max),
        actions,
    );
}

/// 빈 탭 줄: 탭을 누르면 그 탭이 보던 빈을 보고, 빈 탭의 ×는 탭을 닫는다. 탭 이름은 보는 빈(맨 위면 프로젝트)의
/// 이름이다.
fn bin_tabs(app: &KatarinaApp, ui: &Ui, strip: Rect, actions: &mut Vec<Action>) {
    let painter = ui.painter().with_clip_rect(strip);
    painter.rect_filled(strip, 0.0, theme::PANEL_BG.gamma_multiply(0.85));
    let project = app
        .project_path
        .as_ref()
        .and_then(|p| p.file_name())
        .map_or_else(|| "제목 없음".to_string(), |n| n.to_string_lossy().into_owned());
    let (tabs, active) = (&app.project_view.tabs, app.project_view.active_tab);
    let mut x = strip.left() + 6.0;
    for (i, bin) in tabs.iter().enumerate() {
        let bin = if i == active { app.project.shown_bin() } else { *bin };
        let name = bin
            .and_then(|b| app.project.bins().iter().find(|x| x.id == b))
            .map_or_else(|| project.clone(), |b| b.name.clone());
        let label = if i == 0 {
            format!("프로젝트: {name}")
        } else {
            format!("빈: {name}")
        };
        let galley = painter.layout_no_wrap(label.clone(), theme::ui(11.5), theme::TEXT);
        let close_w = if i == 0 { 0.0 } else { 16.0 };
        let rect = Rect::from_min_size(
            pos2(x, strip.top() + 2.0),
            vec2(galley.size().x + 16.0 + close_w, TAB_H - 2.0),
        );
        let response = ui.interact(rect, Id::unique(("bin tab", i)), Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, i == active, &label));
        let fill = if i == active {
            theme::ROW_SELECTED
        } else if response.hovered() {
            theme::HOVER
        } else {
            theme::PANEL_BG
        };
        painter.rect_filled(rect, 3.0, fill);
        let color = if i == active { theme::TEXT } else { theme::TEXT_DIM };
        painter.galley(
            pos2(rect.left() + 8.0, rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        if response.clicked() {
            actions.push(Action::SwitchBinTab(i));
        }
        if i > 0 {
            let close = Rect::from_center_size(pos2(rect.right() - 11.0, rect.center().y), vec2(14.0, 14.0));
            let hit = ui.interact(close, Id::unique(("bin tab close", i)), Sense::click());
            let name = format!("{label} 닫기");
            hit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            let c = if hit.hovered() { theme::TEXT } else { theme::TEXT_FAINT };
            let d = 3.5;
            let stroke = Stroke::new(1.2, c);
            painter.line_segment([close.center() - vec2(d, d), close.center() + vec2(d, d)], stroke);
            painter.line_segment([close.center() + vec2(-d, d), close.center() + vec2(d, -d)], stroke);
            if hit.clicked() {
                actions.push(Action::CloseBinTab(i));
            }
        }
        x = rect.right() + 4.0;
    }
}

/// 끄는 프로젝트 항목을 `rect`에 놓으면 빈 `bin`으로(`None`이면 맨 위로) 옮긴다. 놓을 수 있으면 테두리를 그린다.
fn drop_target(app: &KatarinaApp, ui: &Ui, rect: Rect, bin: Option<AssetId>, actions: &mut Vec<Action>) {
    let Some(drag) = app.asset_drag.filter(|d| !d.from_source) else {
        return;
    };
    if Some(drag.asset) == bin || !ui.rect_contains_pointer(rect) {
        return;
    }
    ui.painter()
        .rect_stroke(rect, 3.0, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
    if ui.input(|i| i.pointer.any_released()) {
        // 고른 것 가운데 하나를 끌었으면 고른 것 모두를 옮긴다(놓는 빈 자신은 뺀다).
        let items = app
            .dragged_items(drag)
            .into_iter()
            .filter(|id| Some(*id) != bin)
            .collect();
        actions.push(Action::MoveToBin(items, bin));
    }
}

/// 항목을 누른 방법: ⌘(Ctrl)는 더 고르거나 빼고, Shift는 범위를 고른다. 오른쪽 단추는 고른 것을 그대로 둔다.
fn pick(response: &egui::Response) -> Option<Pick> {
    if response.secondary_clicked() {
        return Some(Pick::Keep);
    }
    if !response.clicked() {
        return None;
    }
    let modifiers = response.ctx.input(|i| i.modifiers);
    Some(if modifiers.shift {
        Pick::Range { add: modifiers.command }
    } else if modifiers.command {
        Pick::Toggle
    } else {
        Pick::Only
    })
}

/// 빈을 누르면 고르고, 두 번 누르면 그 안을 본다. 끌어서 다른 빈에 넣을 수 있다. 오른쪽 단추는 메뉴.
fn bin_response(response: &egui::Response, bin: AssetId, actions: &mut Vec<Action>) {
    if let Some(pick) = pick(response) {
        actions.push(Action::ChooseAsset(bin, pick));
    }
    if response.drag_started_by(egui::PointerButton::Primary) {
        actions.push(Action::DragAsset(bin));
    }
    if response.double_clicked() {
        actions.push(Action::ShowBin(Some(bin)));
    }
    response.context_menu(|ui| {
        theme::menu_style(ui.style_mut());
        if ui.button("열기").clicked() {
            actions.push(Action::ShowBin(Some(bin)));
            ui.close();
        }
        if ui.button("새 탭에서 열기").clicked() {
            actions.push(Action::OpenBinTab(bin));
            ui.close();
        }
        ui.separator();
        if ui.button("이름 바꾸기…").clicked() {
            actions.push(Action::RenameItem(bin));
            ui.close();
        }
        ui.separator();
        if ui.button("지우기").clicked() {
            actions.push(Action::ClearItem(bin));
            ui.close();
        }
    });
}

/// 항목을 누르면 고르고, 두 번 누르면 소스 모니터에(시퀀스는 타임라인에) 연다. 끌면 타임라인에 놓을 수
/// 있다(시퀀스는 중첩 클립이 된다). 오른쪽 단추는 메뉴.
fn item_response(response: &egui::Response, item: &Item, path: &std::path::Path, actions: &mut Vec<Action>) {
    let sequence = item.kind == Some(MediaKind::Sequence);
    if let Some(pick) = pick(response) {
        actions.push(Action::ChooseAsset(item.asset, pick));
    }
    if response.drag_started_by(egui::PointerButton::Primary) {
        actions.push(Action::DragAsset(item.asset));
    }
    // 소스 그래픽은 파일이 아니라 소스 모니터에 열지 않는다(타임라인에 끌어 놓아 쓴다). 색상 매트는 색을 고르는 창을
    // 연다(프리미어·FilmCraft와 같다).
    if response.double_clicked() && item.matte {
        actions.push(Action::MatteColor(item.asset));
    } else if response.double_clicked() && item.kind != Some(MediaKind::Graphic) {
        actions.push(if sequence {
            Action::OpenSequence(item.asset)
        } else {
            Action::OpenSource(item.asset)
        });
    }
    let (asset, subclip, subclippable, file) = (item.asset, item.subclip, item.subclippable, item.file);
    let movie = item.kind == Some(MediaKind::Movie);
    let path = path.to_path_buf();
    let has_audio = item.has_audio
        && !matches!(
            item.kind,
            Some(MediaKind::Sequence | MediaKind::Graphic | MediaKind::Synthetic)
        );
    response.context_menu(|ui| {
        theme::menu_style(ui.style_mut());
        if ui.button("소스 모니터에서 열기").clicked() {
            actions.push(Action::OpenSource(asset));
            ui.close();
        }
        if sequence {
            if ui.button("타임라인에서 열기").clicked() {
                actions.push(Action::OpenSequence(asset));
                ui.close();
            }
        } else if item.kind != Some(MediaKind::Synthetic) && ui.button(reveal_label()).clicked() {
            reveal(&path);
            ui.close();
        }
        // 소리가 있는 파일은 소리만 따로 WAV로 뽑아 더할 수 있다(클립 ▸ 오디오 옵션 ▸ 오디오 추출).
        if has_audio && ui.button(Command::ExtractAudio.label()).clicked() {
            actions.push(Action::Command(Command::ExtractAudio));
            ui.close();
        }
        ui.separator();
        if ui.button("이름 바꾸기…").clicked() {
            actions.push(Action::RenameItem(asset));
            ui.close();
        }
        // 시퀀스 설정은 보는 시퀀스를 고치므로 먼저 연다(FilmCraft·프리미어와 같다).
        if sequence && ui.button(Command::SequenceSettings.label()).clicked() {
            actions.push(Action::OpenSequence(asset));
            actions.push(Action::Command(Command::SequenceSettings));
            ui.close();
        }
        if ui.button("복제").clicked() {
            actions.push(Action::DuplicateItem(asset));
            ui.close();
        }
        // 하위 클립(FilmCraft와 같다): 파일은 만들기, 하위 클립은 편집과 마스터 클립으로 변환.
        if subclip {
            if ui.button(Command::EditSubclip.label()).clicked() {
                actions.push(Action::EditSubclip(asset));
                ui.close();
            }
            if ui.button("마스터 클립으로 변환").clicked() {
                actions.push(Action::ConvertToMaster(asset));
                ui.close();
            }
        } else if subclippable && ui.button(Command::MakeSubclip.label()).clicked() {
            actions.push(Action::MakeSubclip(asset));
            ui.close();
        }
        if let Some(label) = crate::menu::label_menu(ui, true) {
            actions.push(Action::LabelItem(asset, label));
            ui.close();
        }
        // 파일 항목은 다시 연결하거나 오프라인으로 만들 수 있다(FilmCraft와 같다).
        if file {
            ui.separator();
            for command in [Command::LinkMedia, Command::MakeOffline] {
                if ui.button(command.label()).clicked() {
                    actions.push(Action::Command(command));
                    ui.close();
                }
            }
            // 프록시(FilmCraft와 같다): 고른 항목 모두에 만들고 뗀다.
            if movie {
                ui.menu_button("프록시", |ui| {
                    for command in [Command::CreateProxies, Command::AttachProxy, Command::DetachProxies] {
                        if ui.button(command.label()).clicked() {
                            actions.push(Action::Command(command));
                            ui.close();
                        }
                    }
                });
            }
        }
        ui.separator();
        if ui.button("지우기").clicked() {
            actions.push(Action::ClearItem(asset));
            ui.close();
        }
    });
}

/// 타임라인으로 끄는 원본: 포인터 옆에 이름을 띄운다(소스 모니터에서 끌면 끄는 것과 길이도).
/// 버튼을 놓으면(타임라인이 이번 프레임에 받은 뒤) 끝나고, Esc는 취소한다(FilmCraft와 같다).
pub(super) fn drag_ghost(app: &mut KatarinaApp, ctx: &egui::Context) {
    let Some(drag) = app.asset_drag else {
        return;
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape) || !i.pointer.any_down()) {
        app.asset_drag = None;
        return;
    }
    let (Some(p), Some(name)) = (ctx.pointer_hover_pos(), app.item_name(drag.asset)) else {
        return;
    };
    let label = match (drag.from_source, app.dropping(drag), app.project.sequence()) {
        (true, Some(d), Some(sequence)) => {
            let what = match (d.video, d.audio) {
                (true, true) => "비디오 + 오디오",
                (true, false) => "비디오",
                _ => "오디오",
            };
            let seconds = d.frames as f64 / sequence.frame_rate().as_f64();
            format!("{name} · {what} · {seconds:.2}초")
        }
        // 고른 것 가운데 하나를 끌면 모두를 끈다.
        _ => match app.dragged_items(drag).len() {
            0 | 1 => name,
            n => format!("{name} 외 {}개", n - 1),
        },
    };
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("asset-drag-ghost")));
    let galley = painter.layout_no_wrap(label, theme::ui(11.5), Color32::WHITE);
    let rect = Rect::from_min_size(p + vec2(12.0, 8.0), vec2(galley.size().x + 16.0, 20.0));
    painter.rect_filled(rect, 4.0, Color32::from_black_alpha(200));
    painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

pub(super) fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Finder에서 보기"
    } else {
        "파일 탐색기에서 보기"
    }
}

/// 원본 파일을 운영체제 파일 관리자에서 고른 채로 보여 준다.
pub(super) fn reveal(path: &std::path::Path) {
    let result = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg("-R").arg(path).spawn()
    } else if cfg!(target_os = "windows") {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()
    } else {
        std::process::Command::new("xdg-open")
            .arg(path.parent().unwrap_or(path))
            .spawn()
    };
    if let Err(error) = result {
        log::warn!("could not reveal {}: {error}", path.display());
    }
}

/// 빈 곳: 두 번 누르면 가져오기, 오른쪽 단추는 가져오기·새 빈 메뉴.
fn empty_area(ui: &mut Ui, rest: Rect, empty: bool, actions: &mut Vec<Action>) {
    if !rest.is_positive() {
        return;
    }
    let response = ui.interact(rest, Id::unique("project-empty"), Sense::click());
    if empty {
        ui.painter().text(
            rest.center_top() + vec2(0.0, 40.0),
            Align2::CENTER_CENTER,
            "미디어를 가져오려면 여기를 두 번 누르세요",
            theme::ui(12.0),
            theme::TEXT_FAINT,
        );
    }
    if response.double_clicked() {
        actions.push(Action::Command(Command::Import));
    }
    response.context_menu(|ui| {
        theme::menu_style(ui.style_mut());
        if ui.button("가져오기…").clicked() {
            actions.push(Action::Command(Command::Import));
            ui.close();
        }
        if ui.button("새 빈").clicked() {
            actions.push(Action::Command(Command::NewBin));
            ui.close();
        }
        // 새 항목(FilmCraft `NEW_ITEMS`, 지금 만들 수 있는 것만).
        ui.menu_button("새 항목", |ui| {
            for command in [
                Command::NewSequence,
                Command::NewAdjustmentLayer,
                Command::NewBarsAndTone,
                Command::NewBlackVideo,
                Command::NewColorMatte,
                Command::NewCountingLeader,
                Command::NewTransparentVideo,
            ] {
                if ui.button(command.label()).clicked() {
                    actions.push(Action::Command(command));
                    ui.close();
                }
            }
        });
    });
}

/// 아이콘 보기: 16:9 썸네일 칸을 격자로 늘어놓는다.
fn icon_view(app: &mut KatarinaApp, ui: &mut Ui, items: &[Item], chosen: &[AssetId], actions: &mut Vec<Action>) {
    let size = app.project_view.icon_size;
    let (cell_w, cell_h) = (size + 20.0, size * 9.0 / 16.0 + 34.0);
    let area = ui.max_rect();
    let columns = (((area.width() - 12.0) / cell_w).floor() as usize).max(1);
    let rows = items.len().div_ceil(columns);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let height = (8.0 + rows as f32 * cell_h).max(ui.available_height());
        let (whole, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let painter = ui.painter().clone();
        for (k, item) in items.iter().enumerate() {
            let (col, row) = (k % columns, k / columns);
            let cell = Rect::from_min_size(
                pos2(
                    whole.left() + 12.0 + col as f32 * cell_w,
                    whole.top() + 8.0 + row as f32 * cell_h,
                ),
                vec2(cell_w, cell_h),
            );
            if !cell.intersects(ui.clip_rect()) {
                continue;
            }
            let thumb = Rect::from_min_size(cell.min + vec2(10.0, 6.0), vec2(size, size * 9.0 / 16.0));
            let card = Rect::from_min_max(
                thumb.min - vec2(6.0, 6.0),
                pos2(thumb.right() + 6.0, cell.bottom() - 2.0),
            );
            let response = ui.interact(card, Id::unique(("project-icon", item.asset)), Sense::click_and_drag());
            let selected = chosen.contains(&item.asset);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &item.name));
            if selected {
                painter.rect_filled(card, 4.0, theme::ROW_SELECTED);
                painter.rect_stroke(card, 4.0, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
            } else {
                painter.rect_filled(
                    card,
                    4.0,
                    if response.hovered() {
                        theme::HOVER
                    } else {
                        theme::PANEL_BG
                    },
                );
            }
            if item.kind.is_none() {
                // 빈: 썸네일 자리에 폴더, 아래에 이름.
                painter.rect_filled(thumb, 2.0, Color32::from_rgb(0x0c, 0x0c, 0x0c));
                let side = (thumb.height() * 0.55).clamp(16.0, 64.0);
                icons::paint(
                    &painter,
                    icons::square(thumb.center(), side),
                    Icon::Folder,
                    theme::TEXT_DIM,
                );
                let name_rect = Rect::from_min_max(
                    pos2(thumb.left(), thumb.bottom() + 7.0),
                    pos2(thumb.right(), thumb.bottom() + 23.0),
                );
                let name = egui::WidgetText::from(RichText::new(&item.name).size(11.5).color(theme::TEXT)).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    name_rect.width(),
                    egui::FontSelection::Default,
                );
                painter.galley(
                    pos2(name_rect.left(), name_rect.center().y - name.size().y / 2.0),
                    name,
                    theme::TEXT,
                );
                bin_response(&response, item.asset, actions);
                drop_target(app, ui, card, Some(item.asset), actions);
                continue;
            }
            let Some(asset) = app.project.asset(item.asset).cloned() else {
                continue;
            };
            thumbnail(app, &painter, thumb, &asset, item);
            if let Some(badge) = item.offline {
                offline_badge(&painter, thumb.left_top() + vec2(4.0, 4.0), Align2::LEFT_TOP, badge);
            }
            if item.proxy {
                let chip = Rect::from_min_size(pos2(thumb.right() - 22.0, thumb.top() + 4.0), vec2(18.0, 14.0));
                proxy_badge(&painter, chip, app.prefs.proxies);
            }
            // 이름 줄: 레이블, 이름, 길이.
            let y = thumb.bottom() + 15.0;
            painter.rect_filled(
                Rect::from_center_size(pos2(thumb.left() + 4.0, y), vec2(8.0, 10.0)),
                1.0,
                label_color(&app.project, &asset),
            );
            let duration = short_duration(item.frames as f64 / item.rate.as_f64());
            let duration_w = painter
                .layout_no_wrap(duration.clone(), theme::ui(11.0), theme::TEXT_DIM)
                .size()
                .x;
            painter.text(
                pos2(thumb.right(), y),
                Align2::RIGHT_CENTER,
                duration,
                theme::ui(11.0),
                theme::TEXT_DIM,
            );
            let name_rect = Rect::from_min_max(
                pos2(thumb.left() + 12.0, y - 8.0),
                pos2(thumb.right() - duration_w - 6.0, y + 8.0),
            );
            let name = egui::WidgetText::from(RichText::new(&item.name).size(11.5).color(theme::TEXT)).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                name_rect.width(),
                egui::FontSelection::Default,
            );
            painter.galley(pos2(name_rect.left(), y - name.size().y / 2.0), name, theme::TEXT);
            item_response(&response, item, &asset.info.path, actions);
        }
        let used = whole.top() + 8.0 + rows as f32 * cell_h;
        let rest = Rect::from_min_max(pos2(whole.left(), used), whole.max);
        empty_area(ui, rest, items.is_empty() && app.project.assets().is_empty(), actions);
    });
}

/// 투명함을 나타내는 바둑판.
/// 컬러 바 썸네일(렌더하는 그림의 줄을 줄여 그린다): 75% 바와 회색 옆 칸, 흰 칸 줄, 계조 줄, 검은 줄.
fn bars(painter: &Painter, rect: Rect) {
    let mut mesh = egui::Mesh::default();
    let (w, h) = (rect.width(), rect.height());
    let band = |mesh: &mut egui::Mesh, (x0, x1): (f32, f32), (y0, y1): (f32, f32), c: Color32| {
        mesh.add_colored_rect(
            Rect::from_min_max(rect.min + vec2(x0 * w, y0 * h), rect.min + vec2(x1 * w, y1 * h)),
            c,
        );
    };
    let (side, top, white, ramp) = (0.125, 7.0 / 12.0, 8.0 / 12.0, 9.0 / 12.0);
    let bar = (1.0 - 2.0 * side) / 7.0;
    band(&mut mesh, (0.0, side), (0.0, top), Color32::from_gray(104));
    band(&mut mesh, (1.0 - side, 1.0), (0.0, top), Color32::from_gray(104));
    let colours = [
        (191, 191, 191),
        (191, 191, 0),
        (0, 191, 191),
        (0, 191, 0),
        (191, 0, 191),
        (191, 0, 0),
        (0, 0, 191),
    ];
    for (i, (r, g, b)) in colours.into_iter().enumerate() {
        let x = side + bar * i as f32;
        band(&mut mesh, (x, x + bar), (0.0, top), Color32::from_rgb(r, g, b));
    }
    band(&mut mesh, (0.0, side), (top, white), Color32::from_rgb(0, 255, 255));
    band(&mut mesh, (side, side + bar), (top, white), Color32::from_gray(235));
    band(
        &mut mesh,
        (side + bar, 1.0 - side),
        (top, white),
        Color32::from_gray(191),
    );
    band(&mut mesh, (1.0 - side, 1.0), (top, white), Color32::from_rgb(0, 0, 255));
    band(&mut mesh, (0.0, side), (white, ramp), Color32::from_rgb(255, 255, 0));
    for step in 0..16 {
        let x = side + (1.0 - 2.0 * side) * step as f32 / 16.0;
        let grey = (step * 17) as u8;
        band(
            &mut mesh,
            (x, x + (1.0 - 2.0 * side) / 16.0),
            (white, ramp),
            Color32::from_gray(grey),
        );
    }
    band(
        &mut mesh,
        (1.0 - side, 1.0),
        (white, ramp),
        Color32::from_rgb(255, 0, 0),
    );
    for (x0, x1, grey) in [
        (0.0, 0.125, 38),
        (0.125, 0.3, 0),
        (0.3, 0.5, 255),
        (0.5, 0.875, 0),
        (0.875, 1.0, 38),
    ] {
        band(&mut mesh, (x0, x1), (ramp, 1.0), Color32::from_gray(grey));
    }
    painter.add(mesh);
}

/// 범용 카운트다운 리더 썸네일: 어두운 바탕에 밝은 원판, 두 고리와 십자선, 가운데 숫자 8.
fn leader(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, 0.0, Color32::from_gray(51));
    let (centre, outer) = (rect.center(), rect.height() * 0.42);
    let dark = Color32::from_gray(25);
    painter.circle_filled(centre, outer, Color32::from_gray(198));
    painter.circle_stroke(centre, outer, egui::Stroke::new(1.0, dark));
    painter.circle_stroke(centre, outer * 0.86, egui::Stroke::new(1.0, dark));
    let stroke = egui::Stroke::new(1.0, dark);
    painter.line_segment([centre - vec2(0.0, outer), centre + vec2(0.0, outer)], stroke);
    painter.line_segment([centre - vec2(outer, 0.0), centre + vec2(outer, 0.0)], stroke);
    painter.text(
        centre,
        egui::Align2::CENTER_CENTER,
        "8",
        egui::FontId::proportional((rect.height() / 3.0 / 0.727).max(4.0)),
        Color32::from_gray(20),
    );
}

fn checker(painter: &Painter, rect: Rect) {
    let side = (rect.height() / 6.0).max(4.0);
    let (columns, rows) = (
        (rect.width() / side).ceil() as i32,
        (rect.height() / side).ceil() as i32,
    );
    let mut mesh = egui::Mesh::default();
    for row in 0..rows {
        for column in 0..columns {
            let min = rect.min + vec2(column as f32 * side, row as f32 * side);
            let cell = Rect::from_min_max(min, (min + vec2(side, side)).min(rect.max));
            let light = (row + column) % 2 == 0;
            mesh.add_colored_rect(
                cell,
                if light {
                    Color32::from_gray(0x5a)
                } else {
                    Color32::from_gray(0x3a)
                },
            );
        }
    }
    painter.add(mesh);
}

/// 썸네일: 원본의 30% 지점 프레임(사진은 그 그림), 소리만 있으면 파형. 오른쪽 아래에 영상·소리 표시.
fn thumbnail(app: &mut KatarinaApp, painter: &Painter, rect: Rect, asset: &MediaAsset, item: &Item) {
    painter.rect_filled(rect, 2.0, Color32::from_rgb(0x0c, 0x0c, 0x0c));
    if let (Some(kind), Some(video)) = (asset.info.synthetic, asset.info.video.as_ref()) {
        // 합성 항목은 그 그림을 바로 그린다: 한 색, 컬러 바, 리더, 투명한 것(조정 레이어, 투명 비디오)은 바둑판.
        let size = vec2(video.width as f32, video.height.max(1) as f32);
        let scale = (rect.width() / size.x).min(rect.height() / size.y);
        let picture = Rect::from_center_size(rect.center(), size * scale);
        match (kind, kind.color().filter(|c| c[3] == 255)) {
            (Synthetic::BarsAndTone, _) => bars(painter, picture),
            (Synthetic::CountingLeader, _) => leader(painter, picture),
            (_, Some([r, g, b, _])) => {
                painter.rect_filled(picture, 0.0, Color32::from_rgb(r, g, b));
            }
            (_, None) => checker(painter, picture),
        }
    } else if matches!(asset.info.kind, MediaKind::Sequence | MediaKind::Graphic) {
        // 시퀀스와 소스 그래픽은 파일이 아니라 썸네일 대신 아이콘을 그린다.
        let side = (rect.height() * 0.45).clamp(14.0, 48.0);
        let icon = if asset.info.kind == MediaKind::Sequence {
            Icon::Sequence
        } else {
            Icon::Type
        };
        icons::paint(painter, icons::square(rect.center(), side), icon, theme::TEXT_DIM);
    } else if let Some(video) = asset.info.video.as_ref() {
        let poster = match asset.info.kind {
            MediaKind::Still => 0,
            _ => (asset.info.frame_count as f64 * 0.3) as i64,
        };
        if let Some(texture) = app.overview.thumbnail(asset, poster) {
            let size = vec2(video.width as f32, video.height.max(1) as f32);
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            painter.image(
                texture.id(),
                Rect::from_center_size(rect.center(), size * scale),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    } else if let Some(peaks) = app.overview.peaks(asset) {
        // 소리 파일: 파형을 가운데 축으로 위아래 대칭으로 그린다.
        let columns = rect.width().max(1.0) as usize;
        let per = (peaks.values.len() / columns).max(1);
        let gain = (1.0 / peaks.loudest.max(1e-9)).min(3.981_072);
        let mid = rect.center().y;
        let mut mesh = egui::Mesh::default();
        for c in 0..columns {
            let slice = peaks.values.iter().skip(c * per).take(per);
            let loudest = slice.fold(0f32, |m, (lo, hi)| m.max(lo.abs()).max(hi.abs())) * gain;
            let h = (loudest.min(1.0) * rect.height() * 0.45).max(0.5);
            let x = rect.left() + c as f32;
            mesh.add_colored_rect(
                Rect::from_min_max(pos2(x, mid - h), pos2(x + 1.0, mid + h)),
                theme::LABEL_AUDIO,
            );
        }
        painter.with_clip_rect(rect).add(mesh);
    }
    // 오른쪽 아래 표시(영상, 소리).
    let mut right = rect.right() - 3.0;
    let badges = [(item.has_audio, false), (item.has_video, true)];
    for (on, video) in badges {
        if !on {
            continue;
        }
        let badge = Rect::from_min_max(
            pos2(right - 15.0, rect.bottom() - 15.0),
            pos2(right, rect.bottom() - 3.0),
        );
        painter.rect_filled(badge, 2.0, Color32::from_black_alpha(160));
        let c = badge.center();
        let color = Color32::from_rgb(0x8f, 0xb8, 0xf5);
        if video {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(9.0, 6.0)),
                1.0,
                Stroke::new(1.0, color),
                StrokeKind::Middle,
            );
        } else {
            painter.add(Shape::convex_polygon(
                vec![
                    pos2(c.x - 4.0, c.y - 1.5),
                    pos2(c.x - 1.0, c.y - 1.5),
                    pos2(c.x + 2.5, c.y - 4.0),
                    pos2(c.x + 2.5, c.y + 4.0),
                    pos2(c.x - 1.0, c.y + 1.5),
                    pos2(c.x - 4.0, c.y + 1.5),
                ],
                color,
                Stroke::NONE,
            ));
        }
        right -= 18.0;
    }
}

/// 아이콘 아래 길이: M:SS 또는 H:MM:SS.
fn short_duration(seconds: f64) -> String {
    let s = seconds.round() as i64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// 목록 보기: 열 머리글(누르면 정렬)과 줄.
fn list_view(app: &mut KatarinaApp, ui: &mut Ui, items: &[Item], chosen: &[AssetId], actions: &mut Vec<Action>) {
    let width: f32 = LEAD_IN + COLUMNS.iter().map(|c| c.2).sum::<f32>();
    let mut sort_clicked = None;
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        let height = (LIST_HEADER_H + items.len() as f32 * ROW_H).max(ui.available_height());
        let (whole, _) = ui.allocate_exact_size(vec2(width.max(ui.available_width()), height), Sense::hover());
        let painter = ui.painter().clone();
        // 열 머리글.
        let mut x = whole.left() + LEAD_IN;
        for (title, sort, w) in COLUMNS {
            let r = Rect::from_min_size(pos2(x, whole.top()), vec2(w, LIST_HEADER_H));
            let response = ui.interact(r, Id::unique(("project-column", title)), Sense::click());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColumnHeader, true, title));
            let active = sort.is_some() && sort == Some(app.project_view.sort);
            let label = if active {
                format!("{title} {}", if app.project_view.descending { "▼" } else { "▲" })
            } else {
                title.to_string()
            };
            painter.with_clip_rect(r.shrink2(vec2(4.0, 0.0))).text(
                pos2(r.left() + 4.0, r.center().y),
                Align2::LEFT_CENTER,
                label,
                theme::ui(11.0),
                if active { theme::TEXT } else { theme::TEXT_DIM },
            );
            painter.vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, theme::SEPARATOR));
            if response.clicked()
                && let Some(sort) = sort
            {
                sort_clicked = Some(sort);
            }
            x += w;
        }
        painter.hline(
            whole.x_range(),
            whole.top() + LIST_HEADER_H,
            Stroke::new(1.0, theme::SEPARATOR),
        );
        // 줄.
        for (k, item) in items.iter().enumerate() {
            let row = Rect::from_min_size(
                pos2(whole.left(), whole.top() + LIST_HEADER_H + k as f32 * ROW_H),
                vec2(width, ROW_H),
            );
            let response = ui.interact(row, Id::unique(("project-row", item.asset)), Sense::click_and_drag());
            let selected = chosen.contains(&item.asset);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &item.name));
            if selected {
                painter.rect_filled(row, 0.0, theme::ROW_SELECTED);
                painter.rect_stroke(row, 0.0, Stroke::new(1.0, theme::ACCENT), StrokeKind::Inside);
            } else if response.hovered() {
                painter.rect_filled(row, 0.0, theme::HOVER);
            } else if k % 2 == 1 {
                painter.rect_filled(row, 0.0, theme::ROW_ALT);
            }
            let lead = pos2(row.left() + LEAD_IN / 2.0, row.center().y);
            if let Some(asset) = app.project.asset(item.asset) {
                painter.rect_filled(
                    Rect::from_center_size(lead, vec2(12.0, 12.0)),
                    2.0,
                    label_color(&app.project, asset),
                );
            } else if item.kind.is_none() {
                icons::paint(&painter, icons::square(lead, 16.0), Icon::Folder, theme::TEXT_DIM);
            }
            let mut x = row.left() + LEAD_IN;
            for (i, ((_, _, w), cell)) in COLUMNS.iter().zip(&item.cells).enumerate() {
                let r = Rect::from_min_size(pos2(x, row.top()), vec2(*w, ROW_H));
                painter
                    .with_clip_rect(r.shrink2(vec2(4.0, 0.0)).intersect(ui.clip_rect()))
                    .text(
                        pos2(r.left() + 4.0, r.center().y),
                        Align2::LEFT_CENTER,
                        cell,
                        theme::ui(11.5),
                        if i == 0 { theme::TEXT } else { theme::TEXT_DIM },
                    );
                if i == 0 && item.proxy {
                    let chip = Rect::from_min_size(pos2(r.right() - 20.0, r.center().y - 7.0), vec2(16.0, 14.0));
                    proxy_badge(&painter, chip, app.prefs.proxies);
                }
                if i == 0
                    && let Some(badge) = item.offline
                {
                    let right = if item.proxy { r.right() - 24.0 } else { r.right() - 4.0 };
                    offline_badge(&painter, pos2(right, r.center().y), Align2::RIGHT_CENTER, badge);
                }
                x += w;
            }
            if item.kind.is_none() {
                bin_response(&response, item.asset, actions);
                drop_target(app, ui, row, Some(item.asset), actions);
            } else if let Some(path) = app.project.asset(item.asset).map(|a| a.info.path.clone()) {
                item_response(&response, item, &path, actions);
            }
        }
        let used = whole.top() + LIST_HEADER_H + items.len() as f32 * ROW_H;
        let rest = Rect::from_min_max(pos2(whole.left(), used), whole.max);
        empty_area(ui, rest, items.is_empty() && app.project.assets().is_empty(), actions);
    });
    if let Some(sort) = sort_clicked {
        if app.project_view.sort == sort {
            app.project_view.descending = !app.project_view.descending;
        } else {
            app.project_view.sort = sort;
            app.project_view.descending = false;
        }
    }
}

/// 아래 도구줄: 목록 보기·아이콘 보기, 확대/축소, 아이콘 정렬, 오른쪽 끝에 새 빈.
fn footer(app: &mut KatarinaApp, ui: &mut Ui, bar: Rect, actions: &mut Vec<Action>) {
    let painter = ui.painter().clone();
    let mut x = bar.left() + 10.0;
    let y = bar.center().y;
    for (view, icon, tip) in [
        (View::List, Icon::ListView, "목록 보기"),
        (View::Icon, Icon::Grid, "아이콘 보기"),
    ] {
        let r = Rect::from_center_size(pos2(x + 13.0, y), vec2(26.0, 22.0));
        let response = ui
            .interact(r, Id::unique(("project-view", tip)), Sense::click())
            .on_hover_text(tip);
        let active = app.project_view.view == view;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, tip));
        if active {
            painter.rect_filled(r, 4.0, theme::PRESSED);
        } else if response.hovered() {
            painter.rect_filled(r, 4.0, theme::HOVER);
        }
        icons::paint(
            &painter,
            r.shrink2(vec2(6.0, 4.0)),
            icon,
            if active { theme::TEXT } else { theme::TEXT_DIM },
        );
        if response.clicked() {
            app.project_view.view = view;
        }
        x += 28.0;
    }
    // 확대/축소: 아이콘 크기(목록 보기에서는 쓰지 않는다).
    let width = (bar.width() - 300.0).clamp(40.0, 120.0);
    let slider = Rect::from_min_size(pos2(x + 8.0, y - 8.0), vec2(width, 16.0));
    let enabled = app.project_view.view == View::Icon;
    let mut size = app.project_view.icon_size;
    let response = ui.put(
        slider,
        egui::Slider::new(&mut size, ICON_SIZES.0..=ICON_SIZES.1).show_value(false),
    );
    let response = response.on_hover_text("확대/축소");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, enabled, "확대/축소"));
    if enabled {
        app.project_view.icon_size = size;
    }
    x = slider.right() + 8.0;
    // 아이콘 정렬(아이콘 보기에서만).
    if enabled {
        let r = Rect::from_center_size(pos2(x + 13.0, y), vec2(26.0, 22.0));
        let response = ui
            .interact(r, Id::unique("project-sort"), Sense::click())
            .on_hover_text("아이콘 정렬");
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "아이콘 정렬"));
        if response.hovered() {
            painter.rect_filled(r, 4.0, theme::HOVER);
        }
        icons::paint(&painter, r.shrink2(vec2(6.0, 4.0)), Icon::Sort, theme::TEXT_DIM);
        egui::Popup::menu(&response).show(|ui| {
            theme::menu_style(ui.style_mut());
            for (sort, label) in SORTS {
                let mark = if app.project_view.sort == sort { "✓ " } else { "   " };
                if ui.button(format!("{mark}{label}")).clicked() {
                    app.project_view.sort = sort;
                }
            }
            ui.separator();
            let mark = if app.project_view.descending { "✓ " } else { "   " };
            if ui.button(format!("{mark}내림차순")).clicked() {
                app.project_view.descending = !app.project_view.descending;
            }
        });
    }
    let r = Rect::from_center_size(pos2(bar.right() - 23.0, y), vec2(26.0, 22.0));
    let response = ui
        .interact(r, Id::unique("project-new-bin"), Sense::click())
        .on_hover_text("새 빈");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "새 빈"));
    if response.hovered() {
        painter.rect_filled(r, 4.0, theme::HOVER);
    }
    icons::paint(&painter, r.shrink2(vec2(6.0, 4.0)), Icon::Folder, theme::TEXT_DIM);
    if response.clicked() {
        actions.push(Action::Command(Command::NewBin));
    }
}
