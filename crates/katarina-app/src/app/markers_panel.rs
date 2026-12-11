//! 마커 패널(FilmCraft `crates/ui-egui/src/panels/markers_panel.rs`).
//!
//! - 패널 포커스를 따라가지 않는다. 시퀀스·소스 단추로 목록을 고른다.
//! - 검색(이름, 메모, 작성자)과 색 거르기는 패널의 줄만 숨긴다(눈금자, 이동, 내보내기는 모든 마커를 쓴다).
//! - 줄을 누르면 그 줄만 고르고 그 모니터의 재생 헤드가 마커 시작으로 간다. ⌘는 더하거나 빼고, ⇧는 마지막으로 누른
//!   줄부터 이어 고른다. 두 번 누르면 마커 편집, 오른쪽 단추는 마커 메뉴다.
//! - 모두 선택, 삭제, 색상 ▾은 보이는 고른 줄에만 한 단계로 쓴다.

use std::collections::BTreeSet;

use eframe::egui::{self, Align2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use katarina_core::{
    EditCommand, HexColor, Label, MarkerChange, MarkerColor, MarkerId, MarkerKind, MarkerOwner, SeqFrame,
};

use katarina_i18n::{t, tc, tf};

use super::{Action, KatarinaApp};
use crate::markers::{self, MarkerAction};
use crate::monitor::{MonitorEvent, MonitorKind};
use crate::text::smpte;
use crate::theme;

/// 사용자 지정 색 거르기 견본의 최대 수.
const CUSTOM_CHIPS: usize = 64;

/// 마커 패널의 보기 상태(저장하지 않는다).
#[derive(Default)]
pub(super) struct MarkersPanel {
    /// 소스 마커를 보이는지(아니면 시퀀스 마커).
    source: bool,
    search: String,
    /// 고른 줄의 주인. 주인이 바뀌면 선택을 푼다.
    owner: Option<MarkerOwner>,
    selected: BTreeSet<MarkerId>,
    /// ⇧-누름이 이어 고르는 기준 줄.
    anchor: Option<MarkerId>,
    /// 숨긴 기본 색과 사용자 지정 색(마커 ▸ 모든 마커 색상 표시가 푼다).
    pub hidden: Vec<Label>,
    pub hidden_custom: Vec<HexColor>,
}

impl MarkersPanel {
    /// 숨긴 색이 있는지.
    pub fn hides_colors(&self) -> bool {
        !self.hidden.is_empty() || !self.hidden_custom.is_empty()
    }

    /// 모든 색을 다시 보인다.
    pub fn show_all_colors(&mut self) {
        self.hidden.clear();
        self.hidden_custom.clear();
    }

    /// 다른 프로젝트를 열었다: 선택과 숨긴 색을 푼다. 시퀀스·소스 단추와 검색어는 그대로다(FilmCraft와 같다).
    pub fn new_project(&mut self) {
        *self = Self {
            source: self.source,
            search: std::mem::take(&mut self.search),
            ..Self::default()
        };
    }
}

/// 색 거르기 견본(16×16): 보이는 색은 채우고, 숨긴 색은 테두리만.
fn filter_chip(ui: &mut Ui, rgb: [u8; 3], on: bool, name: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
    let tip = tf!("{name} 마커 표시/숨기기", name);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &tip));
    let color = markers::color32(rgb);
    if on {
        ui.painter().rect_filled(rect.shrink(2.0), 3.0, color);
    } else {
        ui.painter()
            .rect_stroke(rect.shrink(2.5), 3.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
    }
    response.on_hover_text(name)
}

fn toggle<T: PartialEq + Copy>(list: &mut Vec<T>, value: T) {
    if let Some(i) = list.iter().position(|v| *v == value) {
        list.remove(i);
    } else {
        list.push(value);
    }
}

pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let mut state = std::mem::take(&mut app.markers_panel);
    let rect = ui.max_rect().shrink(6.0);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    body(app, &mut child, &mut state, actions);
    app.markers_panel = state;
}

fn body(app: &KatarinaApp, ui: &mut Ui, state: &mut MarkersPanel, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        for (source, label) in [(false, t!("시퀀스")), (true, t!("소스"))] {
            if ui.selectable_label(state.source == source, label).clicked() {
                state.source = source;
            }
        }
    });
    let search = ui.add(
        egui::TextEdit::singleline(&mut state.search)
            .hint_text(t!("이름, 메모, 작성자 검색"))
            .desired_width(f32::INFINITY),
    );
    search.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("마커 검색")));
    let owner = if state.source {
        app.source.as_ref().map(|s| MarkerOwner::Source(s.asset))
    } else {
        app.project.active_sequence().map(MarkerOwner::Sequence)
    };
    if owner != state.owner {
        state.selected.clear();
        state.anchor = None;
        state.owner = owner;
    }
    let Some((owner, shown)) = owner.and_then(|o| app.owner_markers(o).map(|s| (o, s))) else {
        ui.label(
            RichText::new(if state.source {
                t!("열린 소스 클립 없음")
            } else {
                t!("열린 시퀀스 없음")
            })
            .color(theme::text_dim()),
        );
        return;
    };
    ui.label(RichText::new(&shown.title).color(theme::text_dim()));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for label in Label::ALL {
            let on = !state.hidden.contains(&label);
            if filter_chip(ui, theme::label_rgb(label), on, &theme::label_name(label)).clicked() {
                toggle(&mut state.hidden, label);
            }
        }
    });
    // 사용자 지정 색: 목록의 마커가 쓰는 색(64개까지).
    let mut customs: Vec<HexColor> = Vec::new();
    for c in shown.markers.iter().filter_map(|m| m.custom_color) {
        if !customs.contains(&c) && customs.len() < CUSTOM_CHIPS {
            customs.push(c);
        }
    }
    if !customs.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for color in customs {
                let on = !state.hidden_custom.contains(&color);
                if filter_chip(ui, color.0, on, &color.hex()).clicked() {
                    toggle(&mut state.hidden_custom, color);
                }
            }
        });
    }
    let query = state.search.to_lowercase();
    let rows: Vec<_> = shown
        .markers
        .iter()
        .filter(|m| {
            m.custom_color
                .map_or(!state.hidden.contains(&m.color), |c| !state.hidden_custom.contains(&c))
                && (query.is_empty()
                    || [&m.name, &m.comment, &m.author]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&query)))
        })
        .collect();
    // 숨은 줄은 한꺼번에 하는 일의 대상이 아니다.
    state.selected.retain(|id| rows.iter().any(|m| m.id == *id));
    ui.horizontal_wrapped(|ui| {
        if ui.button(t!("모두 선택")).clicked() {
            state.selected = rows.iter().map(|m| m.id).collect();
        }
        let any = !state.selected.is_empty();
        let ids: Vec<MarkerId> = state.selected.iter().copied().collect();
        if ui.add_enabled(any, egui::Button::new(t!("삭제"))).clicked() {
            actions.push(Action::Edit(Box::new(EditCommand::DeleteMarkers {
                owner,
                ids: ids.clone(),
            })));
        }
        ui.add_enabled_ui(any, |ui| {
            ui.menu_button(t!("색상"), |ui| {
                theme::menu_style(ui.style_mut());
                for label in Label::ALL {
                    if ui.button(theme::label_name(label)).clicked() {
                        actions.push(recolor(owner, ids.clone(), label));
                        ui.close();
                    }
                }
            });
        });
        ui.label(RichText::new(tf!("{n}개 선택됨", n = state.selected.len())).color(theme::text_dim()));
    });
    let (modifiers, rate) = (ui.input(|i| i.modifiers), shown.rate);
    egui::ScrollArea::vertical()
        .id_salt("markers-list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if rows.is_empty() {
                ui.label(
                    RichText::new(if shown.markers.is_empty() {
                        t!("마커 없음")
                    } else {
                        t!("일치하는 마커 없음")
                    })
                    .color(theme::text_dim()),
                );
            }
            for (index, m) in rows.iter().enumerate() {
                let selected = state.selected.contains(&m.id);
                let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
                let name = if m.name.is_empty() {
                    tc!("marker", "마커")
                } else {
                    &m.name
                };
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, name));
                if selected || response.hovered() {
                    let fill = if selected {
                        theme::row_selected()
                    } else {
                        theme::hover()
                    };
                    ui.painter().rect_filled(row, 3.0, fill);
                }
                ui.painter().rect_filled(
                    Rect::from_min_size(row.min + vec2(4.0, 6.0), vec2(4.0, 30.0)),
                    2.0,
                    markers::color32(theme::marker_rgb(m)),
                );
                let (at, len) = shown.frames(m);
                let mut line = smpte(at, rate);
                if len > 0 {
                    line.push_str(&format!("  ({})", smpte(len, rate)));
                }
                if m.kind == MarkerKind::Chapter {
                    line.push_str(t!("  챕터"));
                }
                if !m.author.is_empty() {
                    line.push_str(&format!("  · {}", m.author));
                }
                ui.painter().text(
                    row.min + vec2(16.0, 12.0),
                    Align2::LEFT_CENTER,
                    name,
                    theme::ui(12.0),
                    theme::text(),
                );
                ui.painter().text(
                    pos2(row.left() + 16.0, row.top() + 29.0),
                    Align2::LEFT_CENTER,
                    line,
                    theme::mono(11.0),
                    theme::timecode_color(),
                );
                if response.clicked() {
                    let anchor = state.anchor.and_then(|id| rows.iter().position(|r| r.id == id));
                    match anchor {
                        Some(anchor) if modifiers.shift => {
                            if !modifiers.command {
                                state.selected.clear();
                            }
                            for r in &rows[index.min(anchor)..=index.max(anchor)] {
                                state.selected.insert(r.id);
                            }
                        }
                        _ if modifiers.command => {
                            if !state.selected.remove(&m.id) {
                                state.selected.insert(m.id);
                            }
                            state.anchor = Some(m.id);
                        }
                        _ => {
                            state.selected = BTreeSet::from([m.id]);
                            state.anchor = Some(m.id);
                        }
                    }
                    // 누를 때마다 그 모니터의 재생 헤드가 마커 시작으로 간다.
                    actions.push(match owner {
                        MarkerOwner::Sequence(_) => Action::Seek(SeqFrame(at)),
                        MarkerOwner::Source(_) => Action::Monitor(MonitorKind::Source, MonitorEvent::Seek(at)),
                    });
                }
                if response.double_clicked() && !modifiers.command && !modifiers.shift {
                    actions.push(Action::EditMarker(owner, m.id));
                }
                let current = m.custom_color.is_none().then_some(m.color);
                let id = m.id;
                response
                    .on_hover_text(format!("{}\n{}", m.author, m.comment))
                    .context_menu(|ui| match markers::owned_menu(ui, current) {
                        Some(MarkerAction::Edit) => actions.push(Action::EditMarker(owner, id)),
                        Some(MarkerAction::Color(label)) => actions.push(recolor(owner, vec![id], label)),
                        Some(MarkerAction::Delete) => {
                            actions.push(Action::Edit(Box::new(EditCommand::DeleteMarkers {
                                owner,
                                ids: vec![id],
                            })))
                        }
                        None => {}
                    });
            }
        });
}

/// 마커들의 색을 한 단계로 바꾼다.
pub(super) fn recolor(owner: MarkerOwner, ids: Vec<MarkerId>, label: Label) -> Action {
    Action::Edit(Box::new(EditCommand::EditMarkers {
        owner,
        ids,
        change: Box::new(MarkerChange {
            color: Some(MarkerColor::Preset(label)),
            ..Default::default()
        }),
    }))
}
