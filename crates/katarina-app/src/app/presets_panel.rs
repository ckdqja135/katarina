//! 프리셋 패널: 프리셋을 미리보기 그림의 격자로 보인다(프리셋 메뉴, 창 ▸ 프리셋).
//!
//! ```text
//! ┌ 검색 ──────────┬──────────────────────────────────┐
//! │ 모두           │ ┌──────┐☆ ┌──────┐☆ ┌──────┐☆     │
//! │ 즐겨찾기       │ │ 그림 │   │ 그림 │   │ 그림 │      │
//! │ 기본           │ └──────┘   └──────┘   └──────┘      │
//! │   흐림 …       │  흐림 인    흐림 아웃   페이드 인    │
//! │ 내 프리셋      │                                    │
//! │ + 가져오기…    │                                    │
//! ├────────────────┴──────────────────────────────────┤
//! │ 프리셋 11개                             크기 ──●── │
//! └───────────────────────────────────────────────────┘
//! ```
//!
//! - **왼쪽**: 검색 칸과 폴더. 검색하면 폴더와 상관없이 이름이나 폴더 이름이 맞는 것을 보인다.
//! - **그림**: 고른 영상 클립(없으면 기본 예시 영상)에 프리셋을 적용한 모습([`super::preset_previews`]). 움직이는
//!   프리셋은 왼쪽 아래에 ▶ 표시가 있고, 포인터를 올리면 효과가 나타나는 모습을 되풀이한다. 그림 아래에는 이름과
//!   담은 효과들이 보인다.
//! - **칸**: 한 번 누르면 프로그램 모니터에서 그 프리셋을 건 모습을 재생하고([`super::preset_play`]), 두 번 누르면
//!   고른 클립에 적용한다. 타임라인의 클립에 끌어 놓으면 그 클립에, 트랙의 빈 곳에 놓으면 그 자리에 조정 레이어를
//!   만들어 적용한다. 그림 오른쪽 위의 별은 즐겨찾기, 오른쪽 클릭은 효과 패널과 같은 메뉴다.
//! - **아래**: 보이는 수와 그림 크기.

use eframe::egui::{self, Color32, Pos2, Rect, Sense, Ui, pos2, vec2};
use katarina_core::EffectPreset;
use katarina_i18n::{t, tf};

use super::effects_panel::{preset_menu, preset_tip, shown};
use super::preset_previews::{PresetPreviews, Shown, preset_key};
use super::{Action, KatarinaApp};
use crate::theme;

/// 그림 너비(점)의 범위와 처음 값.
const SIZES: std::ops::RangeInclusive<f32> = 80.0..=240.0;
const DEFAULT_SIZE: f32 = 132.0;
/// 칸 사이와 아래 줄 높이, 폴더 한 줄 높이, 그림 아래 글자 칸 높이.
const GAP: f32 = 10.0;
const CAPTION_H: f32 = 34.0;
const BAR_H: f32 = 26.0;
const ROW_H: f32 = 20.0;

/// 왼쪽에서 고른 폴더.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Folder {
    #[default]
    All,
    Favorites,
    /// 기본(`true`)이나 내 프리셋(`false`) 아래의 폴더(보이는 이름들, 비면 그 맨 위).
    Under(bool, Vec<String>),
}

pub(super) struct PresetsPanel {
    search: String,
    folder: Folder,
    /// 그림 너비(점).
    size: f32,
    /// 포인터가 올라 있는 프리셋과 올린 때.
    hover: Option<(String, f64)>,
    pub(super) previews: PresetPreviews,
    /// 패널을 마지막으로 그린 패스([`egui::Context::cumulative_pass_nr`]): 안 보이면 프리셋 미리보기를 끝낸다.
    pub(super) seen: u64,
}

impl PresetsPanel {
    pub(super) fn new(ctx: egui::Context) -> Self {
        Self {
            search: String::new(),
            folder: Folder::All,
            size: DEFAULT_SIZE,
            hover: None,
            previews: PresetPreviews::new(ctx),
            seen: 0,
        }
    }
}

/// 프리셋의 보이는 폴더 이름들.
fn folder_of(preset: &EffectPreset) -> Vec<String> {
    preset.folder.iter().map(|f| shown(preset, f).to_string()).collect()
}

/// 검색어(소문자)가 이름이나 폴더 이름(원문이나 보이는 글자)에 있는지.
fn found(preset: &EffectPreset, query: &str) -> bool {
    std::iter::once(preset.name.as_str())
        .chain(preset.folder.iter().map(String::as_str))
        .any(|text| text.to_lowercase().contains(query) || shown(preset, text).to_lowercase().contains(query))
}

pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    app.presets_panel.seen = ui.ctx().cumulative_pass_nr();
    app.presets_panel.previews.update(&app.project);
    let presets: Vec<EffectPreset> = app
        .effect_presets
        .builtin()
        .iter()
        .chain(app.effect_presets.user())
        .cloned()
        .collect();
    let rect = ui.max_rect();
    let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - BAR_H), rect.right_bottom());
    let left_w = (rect.width() * 0.3).clamp(130.0, 220.0);
    let left = Rect::from_min_max(rect.min, pos2(rect.left() + left_w, bar.top()));
    let right = Rect::from_min_max(pos2(left.right() + 1.0, rect.top()), pos2(rect.right(), bar.top()));
    let painter = ui.painter();
    painter.vline(left.right(), left.y_range(), egui::Stroke::new(1.0, theme::separator()));
    painter.hline(rect.x_range(), bar.top(), egui::Stroke::new(1.0, theme::separator()));

    // 칸마다 이름을 달리 붙인다(같으면 두 굴림 영역이 굴린 자리를 함께 쓴다).
    let mut child = |r: Rect, salt: &str| {
        ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("effect presets", salt))
                .max_rect(r)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        )
    };
    let mut side = child(left.shrink2(vec2(8.0, 6.0)), "folders");
    folders(app, &mut side, &presets, actions);

    let query = app.presets_panel.search.trim().to_lowercase();
    let favorites = &app.prefs.effect_preset_favorites;
    let visible: Vec<&EffectPreset> = presets
        .iter()
        .filter(|p| {
            if !query.is_empty() {
                return found(p, &query);
            }
            match &app.presets_panel.folder {
                Folder::All => true,
                Folder::Favorites => favorites.contains(&preset_key(p)),
                Folder::Under(builtin, path) => p.builtin == *builtin && folder_of(p).starts_with(path),
            }
        })
        .collect();

    let mut grid = child(right.shrink2(vec2(10.0, 8.0)), "grid");
    if visible.is_empty() {
        let empty = if !query.is_empty() {
            t!("맞는 프리셋이 없습니다.")
        } else if app.presets_panel.folder == Folder::Favorites {
            t!("별을 눌러 즐겨찾기에 넣으세요.")
        } else {
            t!("이 폴더에 프리셋이 없습니다.")
        };
        grid.painter().text(
            right.center(),
            egui::Align2::CENTER_CENTER,
            empty,
            theme::ui(12.0),
            theme::text_faint(),
        );
    } else {
        cells(app, &mut grid, &visible, actions);
    }

    let mut bottom = child(bar.shrink2(vec2(10.0, 3.0)), "bar");
    bottom.horizontal_centered(|ui| {
        ui.label(
            egui::RichText::new(tf!("프리셋 {count}개", count = visible.len()))
                .size(11.5)
                .color(theme::text_dim()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Slider::new(&mut app.presets_panel.size, SIZES).show_value(false))
                .on_hover_text(t!("그림 크기"));
            ui.label(egui::RichText::new(t!("크기")).size(11.5).color(theme::text_dim()));
        });
    });
}

/// 왼쪽: 검색 칸, 폴더들, 가져오기.
fn folders(app: &mut KatarinaApp, ui: &mut Ui, presets: &[EffectPreset], actions: &mut Vec<Action>) {
    let width = ui.available_width();
    let search = ui.add(
        egui::TextEdit::singleline(&mut app.presets_panel.search)
            .hint_text(t!("프리셋 검색"))
            .desired_width(width),
    );
    search.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("프리셋 검색")));
    ui.add_space(6.0);
    // 폴더마다 그 위 폴더들도 넣는다(정렬하면 위 폴더가 먼저, 아래 폴더가 바로 뒤에 온다).
    let mut tree: std::collections::BTreeSet<(bool, Vec<String>)> = std::collections::BTreeSet::new();
    for preset in presets {
        let path = folder_of(preset);
        for depth in 1..=path.len() {
            tree.insert((!preset.builtin, path[..depth].to_vec()));
        }
    }
    let searching = !app.presets_panel.search.trim().is_empty();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let mut pick = |ui: &mut Ui, folder: Folder, label: &str, depth: usize| {
            let selected = !searching && app.presets_panel.folder == folder;
            if folder_row(ui, label, depth, selected).clicked() {
                app.presets_panel.folder = folder;
                app.presets_panel.search.clear();
            }
        };
        pick(ui, Folder::All, t!("모두"), 0);
        pick(ui, Folder::Favorites, t!("즐겨찾기"), 0);
        for (builtin, top) in [(true, t!("기본")), (false, t!("내 프리셋"))] {
            pick(ui, Folder::Under(builtin, Vec::new()), top, 0);
            for (user, path) in &tree {
                if *user != !builtin {
                    continue;
                }
                let name = path.last().map_or("", String::as_str);
                pick(ui, Folder::Under(builtin, path.clone()), name, path.len());
            }
        }
        ui.add_space(4.0);
        if folder_row(ui, t!("+ 프리셋 가져오기…"), 0, false).clicked() {
            actions.push(Action::ImportEffectPresets);
        }
    });
}

/// 폴더 한 줄(`depth`만큼 들여 쓴다).
fn folder_row(ui: &mut Ui, label: &str, depth: usize, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, label));
    if selected {
        ui.painter().rect_filled(rect, 3.0, theme::row_selected());
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, theme::hover());
    }
    ui.painter().text(
        pos2(rect.left() + 6.0 + 12.0 * depth as f32, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        theme::ui(12.0),
        if selected { theme::text() } else { theme::text_dim() },
    );
    response
}

/// 오른쪽: 프리셋 칸의 격자. 프로그램 모니터에서 미리보는 칸은 테두리가 있다.
fn cells(app: &mut KatarinaApp, ui: &mut Ui, presets: &[&EffectPreset], actions: &mut Vec<Action>) {
    let width = app.presets_panel.size;
    let image_h = (width * 9.0 / 16.0).round();
    let columns = ((ui.available_width() + GAP) / (width + GAP)).floor().max(1.0) as usize;
    let now = ui.input(|i| i.time);
    let previewing = app.preset_play_key().map(str::to_string);
    let mut hovered = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for row in presets.chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for preset in row {
                    let key = preset_key(preset);
                    let playing = app
                        .presets_panel
                        .hover
                        .as_ref()
                        .filter(|(k, _)| *k == key)
                        .map(|(_, since)| now - since);
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(width, image_h + CAPTION_H), Sense::click_and_drag());
                    let name = shown(preset, &preset.name);
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, name));
                    let image = Rect::from_min_size(rect.min, vec2(width, image_h));
                    let shown = app.presets_panel.previews.shown(
                        &app.project,
                        app.tools.as_ref().ok(),
                        preset,
                        ui.is_rect_visible(rect),
                        playing,
                    );
                    picture(ui, image, shown);
                    if preset.video_key_span().is_some() {
                        moving_mark(ui, image);
                    }
                    if previewing.as_deref() == Some(key.as_str()) {
                        ui.painter()
                            .rect_stroke(image, 4.0, (2.5, theme::accent()), egui::StrokeKind::Outside);
                    } else if response.hovered() {
                        ui.painter()
                            .rect_stroke(image, 4.0, (1.5, theme::accent()), egui::StrokeKind::Outside);
                    }
                    if response.hovered() {
                        hovered = Some(key.clone());
                    }
                    caption(ui, rect, image_h, name, preset);
                    let favorite = app.prefs.effect_preset_favorites.contains(&key);
                    if star(ui, &key, image, favorite, response.hovered()) {
                        let favorites = &mut app.prefs.effect_preset_favorites;
                        favorites.retain(|k| *k != key);
                        if !favorite {
                            favorites.push(key.clone());
                        }
                        app.save_prefs();
                    }
                    let response = response.on_hover_text(preset_tip(preset));
                    if response.drag_started_by(egui::PointerButton::Primary) {
                        actions.push(Action::DragPreset(Box::new((*preset).clone())));
                    }
                    if response.double_clicked() {
                        actions.push(Action::ApplyPreset(Box::new((*preset).clone())));
                    } else if response.clicked() {
                        actions.push(Action::PreviewPreset(Box::new((*preset).clone())));
                    }
                    preset_menu(&response, preset, actions);
                }
            });
            ui.add_space(GAP / 2.0);
        }
    });
    // 포인터를 올린 때부터 움직임을 되풀이한다.
    if hovered.as_ref() != app.presets_panel.hover.as_ref().map(|(k, _)| k) {
        app.presets_panel.hover = hovered.map(|k| (k, now));
    }
}

/// 칸의 그림: 비율을 지켜 가운데에 맞춘다.
fn picture(ui: &Ui, rect: Rect, shown: Shown) {
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, theme::control_well());
    match shown {
        Shown::Picture(texture) => {
            let size = texture.resolution_vec2();
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            let fit = Rect::from_center_size(rect.center(), size * scale);
            painter.image(
                texture.id(),
                fit,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        Shown::Waiting => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "…",
                theme::ui(14.0),
                theme::text_faint(),
            );
        }
        Shown::Nothing => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                t!("미리보기 없음"),
                theme::ui(11.0),
                theme::text_faint(),
            );
        }
    }
}

/// 그림 아래의 이름과 담은 효과들(한 줄씩, 넘치면 …).
fn caption(ui: &Ui, rect: Rect, image_h: f32, name: &str, preset: &EffectPreset) {
    let effects: Vec<&str> = preset.effect_names().into_iter().map(katarina_i18n::t_dyn).collect();
    let lines = [
        (name.to_string(), 11.5, theme::text(), 3.0),
        (effects.join(", "), 10.5, theme::text_faint(), 18.0),
    ];
    for (text, size, color, y) in lines {
        let mut job = egui::text::LayoutJob::simple_singleline(text, theme::ui(size), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width());
        let galley = ui.painter().layout_job(job);
        let top = pos2(rect.center().x - galley.size().x / 2.0, rect.top() + image_h + y);
        ui.painter().galley(top, galley, color);
    }
}

/// 움직이는 프리셋의 표시: 그림 왼쪽 아래의 작은 재생 삼각형.
fn moving_mark(ui: &Ui, image: Rect) {
    let corner = pos2(image.left() + 6.0, image.bottom() - 6.0);
    let back = Rect::from_min_size(corner - vec2(0.0, 14.0), vec2(14.0, 14.0));
    ui.painter().rect_filled(back, 3.0, Color32::from_black_alpha(150));
    let c = back.center();
    let triangle = vec![c + vec2(-2.5, -4.0), c + vec2(4.0, 0.0), c + vec2(-2.5, 4.0)];
    ui.painter().add(egui::Shape::convex_polygon(
        triangle,
        Color32::WHITE,
        egui::Stroke::NONE,
    ));
}

/// 그림 오른쪽 위의 즐겨찾기 별. 즐겨찾기가 아니면 칸에 포인터가 올라 있을 때만 보인다. 눌렀으면 참.
fn star(ui: &mut Ui, key: &str, image: Rect, on: bool, cell_hovered: bool) -> bool {
    let rect = Rect::from_min_size(pos2(image.right() - 22.0, image.top() + 2.0), vec2(20.0, 20.0));
    let label = if on {
        t!("즐겨찾기에서 빼기")
    } else {
        t!("즐겨찾기에 넣기")
    };
    let response = ui.interact(rect, egui::Id::unique(("preset star", key)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if on || cell_hovered || response.hovered() {
        let color = if on {
            Color32::from_rgb(250, 200, 60)
        } else {
            Color32::from_white_alpha(220)
        };
        paint_star(ui, rect.center(), 7.0, on, color);
    }
    response.on_hover_text(label).clicked()
}

/// 다섯 꼭짓점 별. 채우면 가운데 오각형과 꼭짓점 삼각형으로(볼록한 도형만 칠할 수 있다).
fn paint_star(ui: &Ui, center: Pos2, radius: f32, filled: bool, color: Color32) {
    let point = |i: usize| {
        let r = if i.is_multiple_of(2) { radius } else { radius * 0.45 };
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        center + vec2(a.cos(), a.sin()) * r
    };
    let points: Vec<Pos2> = (0..10).map(point).collect();
    let shadow = egui::Stroke::new(2.5, Color32::from_black_alpha(120));
    ui.painter().add(egui::Shape::closed_line(points.clone(), shadow));
    if filled {
        let inner: Vec<Pos2> = (0..5).map(|i| points[i * 2 + 1]).collect();
        ui.painter()
            .add(egui::Shape::convex_polygon(inner, color, egui::Stroke::NONE));
        for i in 0..5 {
            let tip = vec![points[(i * 2 + 9) % 10], points[i * 2], points[i * 2 + 1]];
            ui.painter()
                .add(egui::Shape::convex_polygon(tip, color, egui::Stroke::NONE));
        }
    }
    ui.painter()
        .add(egui::Shape::closed_line(points, egui::Stroke::new(1.2, color)));
}
