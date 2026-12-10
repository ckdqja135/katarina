//! 편집 ▸ 찾기…(⌘F)·다음 찾기(FilmCraft `crates/engine/src/project_tools.rs`의 `find`·`find_next`, 창은
//! `crates/ui-egui/src/panels/menu_dialogs.rs`, MIT/Apache-2.0).
//!
//! 찾을 위치는 프로젝트나 타임라인이다(타임라인 패널에 초점이 있으면 타임라인). 프로젝트는 두 줄(열, 조건, 글자)을
//! 모두나 하나 이상 맞추는 항목을 모든 빈에서 찾아 그 항목을 고르고 그 빈을 보여 준다. 타임라인은 보는 시퀀스의
//! 클립 이름과 시퀀스 마커(이름이나 설명)에서 찾아 시간 순으로 놓고, 클립이면 고르고 재생 헤드를 그 시작으로,
//! 마커면 재생 헤드를 마커로 옮긴다. 찾으면 "{total}개 중 {n}번째 일치"가 보이고 창은 열려 있다(완료로 닫는다).
//! 다음 찾기는 마지막 찾기의 다음 결과로 간다(끝에서 처음으로).

use eframe::egui::{self, Color32, Key, RichText};
use katarina_core::{AssetId, ClipId, SeqFrame};

use super::KatarinaApp;
use super::project_panel::COLUMNS;
use crate::dock::Panel;
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Project,
    Timeline,
}

/// 타임라인에서 찾을 곳.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Within {
    All,
    Clips,
    Markers,
}

/// 줄의 조건.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Contains,
    Matches,
    BeginsWith,
    EndsWith,
    DoesNotContain,
}

impl Op {
    const ALL: [Op; 5] = [
        Op::Contains,
        Op::Matches,
        Op::BeginsWith,
        Op::EndsWith,
        Op::DoesNotContain,
    ];

    fn label(self) -> &'static str {
        match self {
            Op::Contains => "포함",
            Op::Matches => "일치",
            Op::BeginsWith => "다음으로 시작",
            Op::EndsWith => "다음으로 끝남",
            Op::DoesNotContain => "포함 안 함",
        }
    }

    fn test(self, hay: &str, needle: &str) -> bool {
        match self {
            Op::Contains => hay.contains(needle),
            Op::Matches => hay == needle,
            Op::BeginsWith => hay.starts_with(needle),
            Op::EndsWith => hay.ends_with(needle),
            Op::DoesNotContain => !hay.contains(needle),
        }
    }
}

/// 찾기 한 줄: 열(0은 모두, 나머지는 프로젝트 패널의 열), 조건, 글자.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    column: usize,
    op: Op,
    text: String,
}

impl Default for Row {
    fn default() -> Self {
        Self {
            column: 1,
            op: Op::Contains,
            text: String::new(),
        }
    }
}

/// 찾기 창의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FindDraft {
    scope: Scope,
    rows: [Row; 2],
    match_all: bool,
    case_sensitive: bool,
    within: Within,
    /// 마지막으로 찾은 결과의 알림.
    result: Option<String>,
    /// 글자 칸에 포커스를 줬는지.
    focused: bool,
}

/// 다음 찾기가 이어 가는 마지막 찾기와 그 결과 번호.
#[derive(Clone, Debug)]
pub(super) struct LastFind {
    draft: FindDraft,
    index: usize,
}

/// 찾은 것 하나.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Item(AssetId),
    Clip(ClipId, SeqFrame),
    Marker(SeqFrame),
}

impl FindDraft {
    /// 쓰는 줄: 타임라인은 첫 줄의 글자만(열은 이름).
    fn rows(&self) -> &[Row] {
        match self.scope {
            Scope::Project => &self.rows,
            Scope::Timeline => &self.rows[..1],
        }
    }

    fn is_empty(&self) -> bool {
        self.rows().iter().all(|r| r.text.is_empty())
    }

    /// 글자가 있는 줄들을 모두(하나 이상) 맞추는지. `cell`은 줄의 열에서 볼 글자들.
    fn test<'a>(&self, cells: impl Fn(&Row) -> Vec<&'a str>) -> bool {
        let fold = |s: &str| {
            if self.case_sensitive {
                s.to_string()
            } else {
                s.to_lowercase()
            }
        };
        let row_ok = |r: &Row| {
            let needle = fold(&r.text);
            let hays: Vec<String> = cells(r).into_iter().map(fold).collect();
            // 모두 열: "포함 안 함"은 어느 열에도 없을 때, 나머지는 어느 한 열이 맞을 때.
            if r.op == Op::DoesNotContain {
                hays.iter().all(|h| r.op.test(h, &needle))
            } else {
                hays.iter().any(|h| r.op.test(h, &needle))
            }
        };
        let rows = self.rows().iter().filter(|r| !r.text.is_empty());
        if self.match_all {
            rows.into_iter().all(row_ok)
        } else {
            rows.into_iter().any(row_ok)
        }
    }
}

impl KatarinaApp {
    /// 편집 ▸ 찾기…: 타임라인에 초점이 있으면 타임라인에서, 아니면 프로젝트에서 찾는다.
    pub(super) fn open_find(&mut self) {
        let timeline = self.focused_panel() == Some(Panel::Timeline) && self.project.sequence().is_some();
        let rows = match &self.last_find {
            Some(last) if last.draft.scope == Scope::Project => last.draft.rows.clone(),
            _ => Default::default(),
        };
        self.find = Some(FindDraft {
            scope: if timeline { Scope::Timeline } else { Scope::Project },
            rows,
            match_all: true,
            case_sensitive: false,
            within: Within::All,
            result: None,
            focused: false,
        });
    }

    pub(super) fn can_find_next(&self) -> bool {
        self.last_find.is_some()
    }

    /// 편집 ▸ 다음 찾기: 마지막 찾기의 다음 결과.
    pub(super) fn find_next(&mut self) {
        let Some(mut last) = self.last_find.take() else {
            return;
        };
        last.index += 1;
        if let Some((index, _)) = self.show_hit(&last.draft, last.index) {
            last.index = index;
        }
        self.last_find = Some(last);
    }

    /// 찾은 것들(프로젝트는 패널의 순서, 타임라인은 시간 순서).
    fn hits(&self, draft: &FindDraft) -> Vec<Hit> {
        if draft.is_empty() {
            return Vec::new();
        }
        match draft.scope {
            Scope::Project => self
                .every_item_cells()
                .into_iter()
                .filter(|(_, cells)| {
                    draft.test(|r| match r.column {
                        0 => cells.iter().map(String::as_str).collect(),
                        n => vec![cells[n - 1].as_str()],
                    })
                })
                .map(|(id, _)| Hit::Item(id))
                .collect(),
            Scope::Timeline => {
                let Some(seq) = self.project.sequence() else {
                    return Vec::new();
                };
                let mut hits: Vec<(SeqFrame, Hit)> = Vec::new();
                if draft.within != Within::Markers {
                    for clip in seq.clips() {
                        let name = clip.label(self.project.asset(clip.asset));
                        if draft.test(|_| vec![name.as_str()]) {
                            hits.push((clip.start, Hit::Clip(clip.id, clip.start)));
                        }
                    }
                }
                if draft.within != Within::Clips {
                    for m in seq.markers() {
                        let found = draft.test(|_| vec![m.name.as_str()])
                            || !m.comment.is_empty() && draft.test(|_| vec![m.comment.as_str()]);
                        if found {
                            hits.push((m.at, Hit::Marker(m.at)));
                        }
                    }
                }
                hits.sort_by_key(|(at, _)| *at);
                hits.into_iter().map(|(_, hit)| hit).collect()
            }
        }
    }

    /// `index`번째(끝에서 처음으로 돌아간다) 결과를 고르거나 그리로 간다. (번호, 모두 몇 개).
    fn show_hit(&mut self, draft: &FindDraft, index: usize) -> Option<(usize, usize)> {
        let hits = self.hits(draft);
        if hits.is_empty() {
            return None;
        }
        let index = index % hits.len();
        match hits[index] {
            Hit::Item(id) => {
                self.project.show_bin(self.project.bin_of(id));
                self.project_view.search.clear();
                self.chosen_assets = vec![id];
                self.chosen_anchor = Some(id);
            }
            Hit::Clip(clip, at) => {
                self.project.set_selection(vec![clip]);
                self.seek(at);
            }
            Hit::Marker(at) => self.seek(at),
        }
        Some((index, hits.len()))
    }

    /// 찾기 창의 찾기 단추: 첫 결과로 가고 알림을 단다.
    fn run_find(&mut self, draft: &mut FindDraft) {
        if draft.is_empty() {
            draft.result = Some("찾을 글자를 넣으세요.".into());
            return;
        }
        let shown = self.show_hit(draft, 0);
        draft.result = Some(match shown {
            Some((index, total)) => format!("{total}개 중 {}번째 일치", index + 1),
            None => "일치하는 항목이 없습니다.".into(),
        });
        self.last_find = Some(LastFind {
            draft: draft.clone(),
            index: 0,
        });
    }

    pub(super) fn find_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.find.clone() else {
            return;
        };
        let has_sequence = self.project.sequence().is_some();
        let (mut find, mut done) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("find"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new("찾기").font(theme::semibold(14.0)).color(theme::TEXT));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("찾을 위치:").color(theme::TEXT_DIM));
                    ui.radio_value(&mut draft.scope, Scope::Project, "프로젝트");
                    ui.add_enabled_ui(has_sequence, |ui| {
                        ui.radio_value(&mut draft.scope, Scope::Timeline, "타임라인");
                    });
                });
                ui.separator();
                let text_edit = |ui: &mut egui::Ui, text: &mut String, width: f32, focused: &mut bool, name: &str| {
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(width));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
                    if !*focused {
                        r.request_focus();
                        *focused = true;
                    }
                    r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
                };
                match draft.scope {
                    Scope::Timeline => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("찾기:").color(theme::TEXT_DIM));
                            find |= text_edit(ui, &mut draft.rows[0].text, 260.0, &mut draft.focused, "찾을 글자");
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("검색:").color(theme::TEXT_DIM));
                            ui.radio_value(&mut draft.within, Within::All, "클립 이름 및 마커");
                            ui.radio_value(&mut draft.within, Within::Clips, "클립 이름");
                            ui.radio_value(&mut draft.within, Within::Markers, "마커");
                        });
                    }
                    Scope::Project => {
                        for (n, row) in draft.rows.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                let column = match row.column {
                                    0 => "모두",
                                    c => COLUMNS[c - 1].0,
                                };
                                egui::ComboBox::from_id_salt(("find-column", n))
                                    .selected_text(column)
                                    .width(130.0)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut row.column, 0, "모두");
                                        for (c, (name, ..)) in COLUMNS.iter().enumerate() {
                                            ui.selectable_value(&mut row.column, c + 1, *name);
                                        }
                                    });
                                egui::ComboBox::from_id_salt(("find-op", n))
                                    .selected_text(row.op.label())
                                    .width(110.0)
                                    .show_ui(ui, |ui| {
                                        for op in Op::ALL {
                                            ui.selectable_value(&mut row.op, op, op.label());
                                        }
                                    });
                                let mut focused = n > 0 || draft.focused;
                                let name = if n == 0 {
                                    "찾을 글자"
                                } else {
                                    "두 번째 찾을 글자"
                                };
                                find |= text_edit(ui, &mut row.text, f32::INFINITY, &mut focused, name);
                                if n == 0 {
                                    draft.focused = focused;
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("일치:").color(theme::TEXT_DIM));
                            ui.radio_value(&mut draft.match_all, true, "모두");
                            ui.radio_value(&mut draft.match_all, false, "하나 이상");
                            ui.add_space(12.0);
                            ui.checkbox(&mut draft.case_sensitive, "대소문자 구분");
                        });
                    }
                }
                if let Some(result) = &draft.result {
                    ui.add_space(4.0);
                    ui.label(RichText::new(result).color(theme::TEXT_DIM));
                }
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let button = egui::Button::new(RichText::new("찾기").color(Color32::WHITE)).fill(theme::ACCENT);
                    find |= ui.add(button).clicked();
                    done |= ui.button("완료").clicked();
                });
            });
        if find {
            self.run_find(&mut draft);
        }
        self.find = (!done && !modal.should_close()).then_some(draft);
    }
}
