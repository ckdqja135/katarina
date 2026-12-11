//! 사전 설정 관리자(FilmCraft `crates/ui-egui/src/panels/export_mode/presets.rs`).
//!
//! 내보내기 화면의 "사전 설정 더 보기…"로 연다. 검색과 즐겨찾기만 보기, 분류마다 묶인 목록(별은 사전 설정
//! 메뉴의 즐겨찾기), 고른 사전 설정의 설명, 지금 설정을 이름 붙여 저장하기, 가져오기·내보내기·삭제, 확인(고른
//! 사전 설정 적용)과 취소가 있다. 두 번 누르면 바로 적용한다. Esc는 닫는다.

use eframe::egui::{self, Align2, Color32, Key, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, vec2};
use katarina_export::preset_key;
use katarina_i18n::{t, t_dyn, tf};

use super::{KatarinaApp, MessageKind};
use crate::theme;

/// 즐겨찾기 별의 색.
const STAR: Color32 = Color32::from_rgb(0xf5, 0xc2, 0x42);

/// 관리자 창의 입력.
#[derive(Clone, Debug, Default)]
pub(super) struct PresetManager {
    query: String,
    favorites_only: bool,
    /// 고른 사전 설정의 이름.
    selected: String,
    /// "현재 설정 저장 이름:" 칸.
    save_name: String,
}

/// 창에서 누른 것(그린 뒤에 처리한다).
enum Do {
    Favorite(String),
    Save,
    Import,
    Export,
    Delete,
    Apply(String),
}

impl KatarinaApp {
    /// 사전 설정 관리자를 연다. 지금 사전 설정을 고른 채로 연다.
    pub(super) fn open_preset_manager(&mut self) {
        let form = &self.export_form;
        self.preset_manager = Some(PresetManager {
            selected: if form.custom {
                String::new()
            } else {
                form.preset.clone()
            },
            ..PresetManager::default()
        });
    }

    /// 사전 설정 관리자가 열려 있는지.
    pub fn is_managing_presets(&self) -> bool {
        self.preset_manager.is_some()
    }

    pub(super) fn preset_manager(&mut self, ctx: &egui::Context) {
        let Some(mut m) = self.preset_manager.take() else {
            return;
        };
        let all = self.presets.all();
        let query = m.query.trim().to_lowercase();
        let matches = |text: &str| query.is_empty() || text.to_lowercase().contains(&query);
        let selected = all
            .iter()
            .find(|p| !m.selected.is_empty() && preset_key(&p.name) == preset_key(&m.selected))
            .cloned();
        let mut open = true;
        let mut close = false;
        let mut todo = None;
        egui::Window::new(t!("사전 설정 관리자"))
            .id(egui::Id::unique("preset-manager"))
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(vec2(560.0, 520.0))
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut m.query)
                            .hint_text(t!("사전 설정 검색"))
                            .desired_width(300.0),
                    );
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SearchInput, true, t!("사전 설정 검색")));
                    ui.checkbox(&mut m.favorites_only, t!("즐겨찾기만"));
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut category = "";
                        for p in all.iter().filter(|p| {
                            (matches(t_dyn(&p.name)) || matches(t_dyn(&p.description)) || matches(t_dyn(&p.category)))
                                && (!m.favorites_only || self.presets.is_favorite(&p.name))
                        }) {
                            if p.category != category {
                                category = &p.category;
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(t_dyn(category))
                                        .strong()
                                        .size(11.5)
                                        .color(theme::text_dim()),
                                );
                            }
                            ui.horizontal(|ui| {
                                let favorite = self.presets.is_favorite(&p.name);
                                if star(ui, favorite, t_dyn(&p.name)) {
                                    todo = Some(Do::Favorite(p.name.clone()));
                                }
                                let chosen = preset_key(&m.selected) == preset_key(&p.name);
                                let r = ui
                                    .add(egui::Button::selectable(chosen, t_dyn(&p.name)).min_size(vec2(300.0, 0.0)))
                                    .on_hover_text(t_dyn(&p.description));
                                if r.clicked() {
                                    m.selected = p.name.clone();
                                }
                                if r.double_clicked() {
                                    todo = Some(Do::Apply(p.name.clone()));
                                }
                                ui.label(
                                    RichText::new(p.settings.format.label())
                                        .size(11.0)
                                        .color(theme::text_dim()),
                                );
                                if !p.builtin {
                                    ui.label(RichText::new(t!("사용자")).size(10.5).color(theme::accent()));
                                }
                            });
                        }
                    });
                ui.separator();
                if let Some(p) = &selected {
                    ui.label(RichText::new(t_dyn(&p.description)).size(11.5).color(theme::text_dim()));
                }
                ui.horizontal(|ui| {
                    ui.label(t!("현재 설정 저장 이름:"));
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut m.save_name)
                            .hint_text(t!("사전 설정 이름"))
                            .desired_width(200.0),
                    );
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("사전 설정 이름")));
                    if ui
                        .add_enabled(!m.save_name.trim().is_empty(), egui::Button::new(t!("저장")))
                        .clicked()
                    {
                        todo = Some(Do::Save);
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button(t!("가져오기…")).clicked() {
                        todo = Some(Do::Import);
                    }
                    if ui
                        .add_enabled(selected.is_some(), egui::Button::new(t!("내보내기…")))
                        .clicked()
                    {
                        todo = Some(Do::Export);
                    }
                    let user = selected.as_ref().is_some_and(|p| !p.builtin);
                    if ui.add_enabled(user, egui::Button::new(t!("삭제"))).clicked() {
                        todo = Some(Do::Delete);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(selected.is_some(), egui::Button::new(t!("확인")))
                            .clicked()
                        {
                            todo = Some(Do::Apply(m.selected.clone()));
                        }
                        close |= ui.button(t!("취소")).clicked();
                    });
                });
            });
        close |= !open || ctx.input(|i| i.key_pressed(Key::Escape));
        if let Some(todo) = todo {
            close |= self.preset_action(&mut m, todo);
        }
        self.preset_manager = (!close).then_some(m);
    }

    /// 창에서 누른 것을 한다. 창을 닫을 것이면 `true`.
    fn preset_action(&mut self, m: &mut PresetManager, todo: Do) -> bool {
        let result = match todo {
            Do::Favorite(name) => self.presets.toggle_favorite(&name).map(|_| None),
            Do::Save => self.presets.save(&m.save_name, &self.export_form.settings).map(|name| {
                m.selected = name.clone();
                m.save_name.clear();
                Some(tf!("사전 설정 ‘{name}’을(를) 저장했습니다.", name))
            }),
            Do::Delete => self.presets.delete(&m.selected).map(|()| {
                let name = std::mem::take(&mut m.selected);
                Some(tf!("사전 설정 ‘{name}’을(를) 지웠습니다.", name))
            }),
            Do::Import => match (self.services.pick_preset_import)() {
                Some(path) => self
                    .presets
                    .import(&path)
                    .map(|names| Some(tf!("사전 설정 {n}개를 가져왔습니다.", n = names.len()))),
                None => Ok(None),
            },
            Do::Export => match (self.services.pick_preset_export)(&format!("{}.json", m.selected)) {
                Some(path) => self
                    .presets
                    .export(&path, std::slice::from_ref(&m.selected))
                    .map(|_| Some(tf!("사전 설정을 내보냈습니다: {path}", path = path.display()))),
                None => Ok(None),
            },
            Do::Apply(name) => {
                let Some(preset) = self.presets.find(&name) else {
                    return false;
                };
                super::export_page::apply_preset(&mut self.export_form, &preset);
                return true;
            }
        };
        match result {
            Ok(Some(text)) => self.say(MessageKind::Success, text),
            Ok(None) => {}
            Err(error) => self.say(MessageKind::Error, error),
        }
        false
    }
}

/// 즐겨찾기 별(누르면 켜고 끈다). 눌렀으면 `true`.
fn star(ui: &mut Ui, on: bool, name: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, tf!("{name} 즐겨찾기", name)));
    let color = if on { STAR } else { theme::text_faint() };
    paint_star(ui.painter(), rect.shrink(2.0), on, color);
    response.on_hover_text(t!("사전 설정 메뉴에 표시")).clicked()
}

/// 다섯 꼭짓점 별. 채울 때는 가운데 오각형과 꼭짓점 삼각형 다섯 개로 나눠 칠한다(볼록한 조각만 칠할 수 있다).
fn paint_star(painter: &egui::Painter, rect: Rect, filled: bool, color: Color32) {
    let c = rect.center();
    let (outer, inner) = (
        rect.width().min(rect.height()) / 2.0,
        rect.width().min(rect.height()) / 5.0,
    );
    let point = |k: usize, r: f32| -> Pos2 {
        let a = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::PI / 5.0;
        c + vec2(a.cos(), a.sin()) * r
    };
    let points: Vec<Pos2> = (0..10)
        .map(|k| point(k, if k % 2 == 0 { outer } else { inner }))
        .collect();
    if filled {
        let middle: Vec<Pos2> = (0..5).map(|k| points[2 * k + 1]).collect();
        painter.add(Shape::convex_polygon(middle, color, Stroke::NONE));
        for k in 0..5 {
            let tip = vec![points[(2 * k + 9) % 10], points[2 * k], points[2 * k + 1]];
            painter.add(Shape::convex_polygon(tip, color, Stroke::NONE));
        }
    } else {
        painter.add(Shape::closed_line(points, Stroke::new(1.2, color)));
    }
}
