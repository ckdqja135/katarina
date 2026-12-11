//! 편집 ▸ 키보드 단축키…(⌥⌘K, FilmCraft·프리미어와 같다): 메뉴별로 묶은 명령 목록(이름이나 키로 찾는다)과
//! 명령마다의 단축키. 단축키를 누른 뒤 키를 누르면 바뀌고(Esc는 취소), +는 하나 더하고, ×는 뺀다. 다른 명령이
//! 쓰던 키면 그 명령에서 빼고 알린다. 고친 것은 사본에 두었다가 확인을 누르면 설정 파일에 남긴다. 취소와 Esc는
//! 버린다.

use eframe::egui::{
    self, Align, Align2, Event, Key, KeyboardShortcut, Layout, Rect, RichText, Sense, Stroke, Ui, vec2,
};

use katarina_i18n::{t, tf};

use super::KatarinaApp;
use super::preferences::title_bar;
use super::recovery::{modal_frame, pill};
use crate::keymap::{Chord, Keymap};
use crate::menu::{Command, shortcut_groups};
use crate::theme;

const W: f32 = 760.0;
const BODY_H: f32 = 520.0;
const ROW_H: f32 = 26.0;
/// 단축키 칸이 시작하는 자리(목록 너비에 대한 비율).
const KEYS_AT: f32 = 0.5;

/// 열려 있는 키보드 단축키 창.
pub(super) struct Editor {
    draft: Keymap,
    search: String,
    /// 키를 기다리는 명령과 바꿀 단축키의 자리(`None`이면 더한다).
    recording: Option<(Command, Option<usize>)>,
    /// 맨 아래 알림(다른 명령에서 뺀 키 따위).
    message: String,
}

enum Done {
    Ok,
    Cancel,
}

/// 단축키 글자(macOS는 ⌥⌘K, 그 밖에서는 Ctrl+Alt+K).
fn shortcut_text(ctx: &egui::Context, (modifiers, key): Chord) -> String {
    ctx.format_shortcut(&KeyboardShortcut::new(modifiers, key))
}

/// 목록에 보이는 명령 이름("새로 만들기 ▸ 빈").
fn name_of(command: Command) -> String {
    shortcut_groups()
        .into_iter()
        .flat_map(|(_, commands)| commands)
        .find(|(c, _)| *c == command)
        .map_or_else(|| command.label(), |(_, name)| name)
}

impl KatarinaApp {
    pub(super) fn open_shortcuts(&mut self) {
        self.shortcut_editor = Some(Editor {
            draft: self.keymap.clone(),
            search: String::new(),
            recording: None,
            message: String::new(),
        });
    }

    /// 키를 기다리면 이번에 누른 키를 받는다(다른 곳이 쓰지 않게 지운다). 수식 키만 누른 것은 사건이 아니라
    /// 그 키와 함께 누른 키에 붙어 온다.
    pub(super) fn record_shortcut(&mut self, ctx: &egui::Context) {
        let Some(editor) = &mut self.shortcut_editor else {
            return;
        };
        let Some((command, slot)) = editor.recording else {
            return;
        };
        let got = ctx.input_mut(|input| {
            let held = input.modifiers;
            let mut got = None;
            input.events.retain(|event| {
                let chord = match event {
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => (*modifiers, *key),
                    Event::Key { .. } | Event::Text(_) => return false,
                    // Windows·Linux의 Ctrl+X·C·V 따위는 키 대신 이렇게 들어온다.
                    _ => match crate::keymap::clipboard_chord(event, held) {
                        Some(chord) => chord,
                        None => return true,
                    },
                };
                got = got.or(Some(chord));
                false
            });
            got
        });
        let Some((modifiers, key)) = got else {
            return;
        };
        editor.recording = None;
        editor.message.clear();
        if key == Key::Escape && !modifiers.any() {
            return;
        }
        if let Some(other) = editor.draft.assign(command, slot, (modifiers, key)) {
            editor.message = tf!(
                "'{command}'에서 {keys} 단축키를 뺐습니다.",
                command = name_of(other),
                keys = shortcut_text(ctx, (modifiers, key))
            );
        }
    }

    pub(super) fn shortcuts_window(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.shortcut_editor.take() else {
            return;
        };
        // 작은 창에서도 아래 단추가 보이게 목록 높이를 줄인다.
        let body_h = (ctx.content_rect().height() - 200.0).clamp(200.0, BODY_H);
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("shortcuts-modal"))
            .frame(modal_frame())
            .show(ctx, |ui| {
                ui.set_width(W);
                title_bar(ui, W, t!("키보드 단축키"));
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    let search = ui.add(
                        egui::TextEdit::singleline(&mut editor.search)
                            .hint_text(t!("명령이나 단축키 찾기"))
                            .desired_width(320.0),
                    );
                    search.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("명령이나 단축키 찾기"))
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        // 찾아서 줄이 줄어도 창 크기는 그대로다.
                        ui.set_width(W - 40.0);
                        ui.set_height(body_h + 22.0);
                        list(ui, &mut editor, body_h);
                    });
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    let (text, color) = if editor.recording.is_some() {
                        (t!("누를 키를 기다립니다. Esc는 취소합니다.").to_string(), theme::text())
                    } else if editor.message.is_empty() {
                        (
                            t!("단축키를 누른 뒤 새 키를 누르면 바뀝니다. +는 단축키를 더하고, ×는 뺍니다.")
                                .to_string(),
                            theme::text_dim(),
                        )
                    } else {
                        (editor.message.clone(), theme::WARNING)
                    };
                    ui.label(RichText::new(text).size(12.0).color(color));
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    // 모두 기본값으로(확인을 눌러야 남는다).
                    if pill(ui, t!("모두 기본값으로"), false) {
                        editor.draft = Keymap::default();
                        editor.recording = None;
                        editor.message.clear();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(20.0);
                        if pill(ui, t!("확인"), true) {
                            done = Some(Done::Ok);
                        }
                        if pill(ui, t!("취소"), false) {
                            done = Some(Done::Cancel);
                        }
                    });
                });
                ui.add_space(14.0);
            });
        // 창 밖을 누르거나 Esc를 누르면 닫는다(키를 기다리는 Esc는 그 전에 받았다).
        if done.is_none() && modal.should_close() && !ctx.input(|i| i.pointer.any_down()) {
            done = Some(Done::Cancel);
        }
        match done {
            Some(Done::Ok) => self.apply_shortcuts(editor.draft),
            Some(Done::Cancel) => {}
            None => self.shortcut_editor = Some(editor),
        }
    }

    /// 확인: 쓰고 설정 파일에 남긴다.
    fn apply_shortcuts(&mut self, draft: Keymap) {
        if draft == self.keymap {
            return;
        }
        self.keymap = draft;
        self.prefs.shortcuts = self.keymap.to_prefs();
        self.save_prefs();
    }
}

/// 명령 목록: 머리 줄, 묶음 이름, 명령마다 한 줄.
fn list(ui: &mut Ui, editor: &mut Editor, height: f32) {
    let w = ui.available_width();
    let (head, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
    for (text, x) in [(t!("명령"), head.min.x + 8.0), (t!("단축키"), head.min.x + w * KEYS_AT)] {
        ui.painter().text(
            egui::pos2(x, head.center().y),
            Align2::LEFT_CENTER,
            text,
            theme::semibold(12.0),
            theme::text_dim(),
        );
    }
    let query = editor.search.trim().to_lowercase();
    egui::ScrollArea::vertical()
        .id_salt("shortcuts-list")
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut stripe = 0;
            for (title, commands) in shortcut_groups() {
                let shown: Vec<(Command, String)> = commands
                    .into_iter()
                    .filter(|(c, name)| {
                        query.is_empty()
                            || name.to_lowercase().contains(&query)
                            || editor
                                .draft
                                .keys(*c)
                                .into_iter()
                                .any(|k| shortcut_text(ui.ctx(), k).to_lowercase().contains(&query))
                    })
                    .collect();
                if shown.is_empty() {
                    continue;
                }
                let (bar, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
                ui.painter().text(
                    bar.left_center() + vec2(8.0, 0.0),
                    Align2::LEFT_CENTER,
                    title,
                    theme::semibold(12.5),
                    theme::text(),
                );
                for (command, name) in shown {
                    row(ui, editor, command, &name, stripe % 2 == 1);
                    stripe += 1;
                }
            }
            if stripe == 0 {
                ui.label(
                    RichText::new(t!("찾는 명령이 없습니다."))
                        .size(12.0)
                        .color(theme::text_dim()),
                );
            }
        });
}

/// 명령 한 줄: 이름, 단축키들(누르면 바꾸고 ×는 뺀다), 더하기.
fn row(ui: &mut Ui, editor: &mut Editor, command: Command, label: &str, alt: bool) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
    if alt {
        ui.painter().rect_filled(r, 0.0, theme::row_alt());
    }
    ui.painter().text(
        r.left_center() + vec2(22.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        theme::ui(12.5),
        theme::text(),
    );
    let painter = ui.painter().with_clip_rect(r);
    let mut x = r.min.x + w * KEYS_AT;
    let mut chip = |text: &str, recording: bool| {
        let galley = painter.layout_no_wrap(text.to_string(), theme::ui(12.0), theme::text());
        let rect = Rect::from_min_size(egui::pos2(x, r.min.y + 3.0), vec2(galley.size().x + 30.0, ROW_H - 6.0));
        let stroke = if recording {
            Stroke::new(1.5, theme::accent())
        } else {
            Stroke::new(1.0, theme::field_border())
        };
        painter.rect(rect, 3.0, theme::field_bg(), stroke, egui::StrokeKind::Inside);
        painter.galley(
            rect.left_center() + vec2(8.0, -galley.size().y / 2.0),
            galley,
            if recording { theme::focus() } else { theme::text() },
        );
        x = rect.max.x + 6.0;
        rect
    };
    let keys = editor.draft.keys(command);
    let mut remove = None;
    for (i, k) in keys.iter().enumerate() {
        let recording = editor.recording == Some((command, Some(i)));
        let text = if recording {
            t!("키를 누르세요…").to_string()
        } else {
            shortcut_text(ui.ctx(), *k)
        };
        let rect = chip(&text, recording);
        let (body, cross) = (rect.with_max_x(rect.max.x - 18.0), rect.with_min_x(rect.max.x - 18.0));
        let pick = ui.interact(body, egui::Id::unique(("shortcut-key", command, i)), Sense::click());
        pick.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, tf!("{label} 단축키 {n}", label, n = i + 1))
        });
        if pick.clicked() {
            editor.recording = Some((command, Some(i)));
            editor.message.clear();
        }
        let out = ui
            .interact(cross, egui::Id::unique(("shortcut-remove", command, i)), Sense::click())
            .on_hover_text(t!("단축키 빼기"));
        out.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                tf!("{label} 단축키 {n} 빼기", label, n = i + 1),
            )
        });
        painter.text(
            cross.center(),
            Align2::CENTER_CENTER,
            "×",
            theme::ui(12.0),
            if out.hovered() {
                theme::text()
            } else {
                theme::text_faint()
            },
        );
        if out.clicked() {
            remove = Some(i);
        }
    }
    if editor.recording == Some((command, None)) {
        chip(t!("키를 누르세요…"), true);
    }
    let plus = Rect::from_min_size(egui::pos2(x, r.min.y + 3.0), vec2(20.0, ROW_H - 6.0));
    let add = ui
        .interact(plus, egui::Id::unique(("shortcut-add", command)), Sense::click())
        .on_hover_text(t!("단축키 더하기"));
    add.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tf!("{label} 단축키 더하기", label)));
    painter.text(
        plus.center(),
        Align2::CENTER_CENTER,
        "+",
        theme::semibold(14.0),
        if add.hovered() {
            theme::text()
        } else {
            theme::text_faint()
        },
    );
    if add.clicked() {
        editor.recording = Some((command, None));
        editor.message.clear();
    }
    if let Some(i) = remove {
        editor.draft.remove(command, i);
        editor.recording = None;
        editor.message.clear();
    }
}
