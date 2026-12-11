//! 편집 ▸ 찾기…(⌘F)·다음 찾기(FilmCraft `crates/engine/src/project_tools.rs`의 `find`·`find_next`, 창은
//! `crates/ui-egui/src/panels/menu_dialogs.rs`, MIT/Apache-2.0).
//!
//! 찾을 위치는 프로젝트나 타임라인이다(타임라인 패널에 초점이 있으면 타임라인). 프로젝트는 두 줄(열, 조건, 글자)을
//! 모두나 하나 이상 맞추는 항목을 모든 빈에서 찾아 그 항목을 고르고 그 빈을 보여 준다. 타임라인은 보는 시퀀스의
//! 클립 이름과 시퀀스 마커(이름이나 설명)에서 찾아 시간 순으로 놓고, 클립이면 고르고 재생 헤드를 그 시작으로,
//! 마커면 재생 헤드를 마커로 옮긴다. 찾으면 "{total}개 중 {n}번째 일치"가 보이고 창은 열려 있다(완료로 닫는다).
//! 다음 찾기는 마지막 찾기의 다음 결과로 간다(끝에서 처음으로).

use eframe::egui::{self, Color32, Key, RichText};
use katarina_core::{AssetId, ClipId, EditCommand, FindOp, FindQuery, FindRow, SeqFrame};
use katarina_i18n::{t, t_dyn, tc, tf};

use super::KatarinaApp;
use super::project_panel::{COLUMNS, column_key, row_cells};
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

/// 줄의 조건 이름.
fn op_label(op: FindOp) -> &'static str {
    match op {
        FindOp::Contains => tc!("find_op", "포함"),
        FindOp::Matches => t!("일치"),
        FindOp::BeginsWith => t!("다음으로 시작"),
        FindOp::EndsWith => t!("다음으로 끝남"),
        FindOp::DoesNotContain => t!("포함 안 함"),
    }
}

/// 찾기 한 줄: 열(0은 모두, 나머지는 프로젝트 패널의 열), 조건, 글자.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    column: usize,
    op: FindOp,
    text: String,
}

impl Default for Row {
    fn default() -> Self {
        Self {
            column: 1,
            op: FindOp::Contains,
            text: String::new(),
        }
    }
}

impl Row {
    fn to_core(&self) -> FindRow {
        FindRow {
            column: column_key(self.column).to_string(),
            op: self.op,
            text: self.text.clone(),
        }
    }
}

/// 열 칸과 조건 칸(찾기 창과 검색 빈 만들기 창).
fn column_and_op(ui: &mut egui::Ui, salt: usize, row: &mut Row) {
    let column = match row.column {
        0 => t!("모두"),
        c => t_dyn(COLUMNS[c - 1].0),
    };
    egui::ComboBox::from_id_salt(("find-column", salt))
        .selected_text(column)
        .width(130.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut row.column, 0, t!("모두"));
            for (c, (name, ..)) in COLUMNS.iter().enumerate() {
                ui.selectable_value(&mut row.column, c + 1, t_dyn(name));
            }
        });
    egui::ComboBox::from_id_salt(("find-op", salt))
        .selected_text(op_label(row.op))
        .width(110.0)
        .show_ui(ui, |ui| {
            for op in FindOp::ALL {
                ui.selectable_value(&mut row.op, op, op_label(op));
            }
        });
}

/// 검색 빈 만들기 창의 입력.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchBinDraft {
    name: String,
    row: Row,
    /// 글자 칸에 포커스를 줬는지.
    focused: bool,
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

    /// 찾기 조건(검색 빈과 같은 것).
    fn query(&self) -> FindQuery {
        FindQuery {
            rows: self.rows().iter().map(Row::to_core).collect(),
            match_all: self.match_all,
            case_sensitive: self.case_sensitive,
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
            Scope::Project => {
                let query = draft.query();
                self.every_item_cells()
                    .into_iter()
                    .filter(|(_, cells)| query.matches(|r| row_cells(cells, r)))
                    .map(|(id, _)| Hit::Item(id))
                    .collect()
            }
            Scope::Timeline => {
                let Some(seq) = self.project.sequence() else {
                    return Vec::new();
                };
                let query = draft.query();
                let mut hits: Vec<(SeqFrame, Hit)> = Vec::new();
                if draft.within != Within::Markers {
                    for clip in seq.clips() {
                        let name = clip.label(self.project.asset(clip.asset));
                        if query.matches(|_| vec![name.as_str()]) {
                            hits.push((clip.start, Hit::Clip(clip.id, clip.start)));
                        }
                    }
                }
                if draft.within != Within::Clips {
                    for m in seq.markers() {
                        let found = query.matches(|_| vec![m.name.as_str()])
                            || !m.comment.is_empty() && query.matches(|_| vec![m.comment.as_str()]);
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
            draft.result = Some(t!("찾을 글자를 넣으세요.").into());
            return;
        }
        let shown = self.show_hit(draft, 0);
        draft.result = Some(match shown {
            Some((index, total)) => tf!("{total}개 중 {n}번째 일치", total, n = index + 1),
            None => t!("일치하는 항목이 없습니다.").into(),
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
                ui.label(
                    RichText::new(t!("찾기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t!("찾을 위치:")).color(theme::text_dim()));
                    ui.radio_value(&mut draft.scope, Scope::Project, t!("프로젝트"));
                    ui.add_enabled_ui(has_sequence, |ui| {
                        ui.radio_value(&mut draft.scope, Scope::Timeline, t!("타임라인"));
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
                            ui.label(RichText::new(t!("찾기:")).color(theme::text_dim()));
                            find |= text_edit(ui, &mut draft.rows[0].text, 260.0, &mut draft.focused, t!("찾을 글자"));
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t!("검색:")).color(theme::text_dim()));
                            ui.radio_value(&mut draft.within, Within::All, t!("클립 이름 및 마커"));
                            ui.radio_value(&mut draft.within, Within::Clips, t!("클립 이름"));
                            ui.radio_value(&mut draft.within, Within::Markers, t!("마커"));
                        });
                    }
                    Scope::Project => {
                        for (n, row) in draft.rows.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                column_and_op(ui, n, row);
                                let mut focused = n > 0 || draft.focused;
                                let name = if n == 0 {
                                    t!("찾을 글자")
                                } else {
                                    t!("두 번째 찾을 글자")
                                };
                                find |= text_edit(ui, &mut row.text, f32::INFINITY, &mut focused, name);
                                if n == 0 {
                                    draft.focused = focused;
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t!("일치:")).color(theme::text_dim()));
                            ui.radio_value(&mut draft.match_all, true, t!("모두"));
                            ui.radio_value(&mut draft.match_all, false, t!("하나 이상"));
                            ui.add_space(12.0);
                            ui.checkbox(&mut draft.case_sensitive, t!("대소문자 구분"));
                        });
                    }
                }
                if let Some(result) = &draft.result {
                    ui.add_space(4.0);
                    ui.label(RichText::new(result).color(theme::text_dim()));
                }
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let button =
                        egui::Button::new(RichText::new(t!("찾기")).color(Color32::WHITE)).fill(theme::accent());
                    find |= ui.add(button).clicked();
                    done |= ui.button(t!("완료")).clicked();
                });
            });
        if find {
            self.run_find(&mut draft);
        }
        self.find = (!done && !modal.should_close()).then_some(draft);
    }
}

impl KatarinaApp {
    /// 파일 ▸ 새로 만들기 ▸ 검색 빈…: 찾을 글자는 프로젝트 패널의 검색 글자로 시작한다(FilmCraft와 같다).
    pub(super) fn open_search_bin_dialog(&mut self) {
        self.search_bin_dialog = Some(SearchBinDraft {
            name: String::new(),
            row: Row {
                column: 0,
                op: FindOp::Contains,
                text: self.project_view.search.trim().to_string(),
            },
            focused: false,
        });
    }

    /// 검색 빈 만들기 창: 이름(비면 찾을 글자), 열과 조건, 찾을 글자. 확인하면 프로젝트 패널 맨 위에 검색 빈이 생긴다.
    pub(super) fn search_bin_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.search_bin_dialog.clone() else {
            return;
        };
        let mut done = None;
        let modal = egui::Modal::new(egui::Id::unique("search-bin"))
            .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new(t!("검색 빈 만들기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                egui::Grid::new("search-bin-grid")
                    .num_columns(2)
                    .spacing([8.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new(t!("이름:")).color(theme::text_dim()));
                        let name = ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(260.0));
                        name.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("검색 빈 이름")));
                        ui.end_row();
                        ui.label(RichText::new(t!("검색:")).color(theme::text_dim()));
                        ui.horizontal(|ui| column_and_op(ui, 0, &mut draft.row));
                        ui.end_row();
                        ui.label(RichText::new(t!("찾기:")).color(theme::text_dim()));
                        let text = ui.add(egui::TextEdit::singleline(&mut draft.row.text).desired_width(260.0));
                        text.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("찾을 글자")));
                        if !draft.focused {
                            text.request_focus();
                            draft.focused = true;
                        }
                        if text.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            done = Some(true);
                        }
                        ui.end_row();
                    });
                if let Some(pressed) = super::tracks_dialog::buttons(ui, !draft.row.text.trim().is_empty()) {
                    done = Some(pressed);
                }
            });
        match done {
            Some(true) if draft.row.text.trim().is_empty() => {
                self.say(super::MessageKind::Error, t!("찾을 글자를 입력하세요."));
                self.search_bin_dialog = Some(draft);
            }
            Some(true) => {
                self.search_bin_dialog = None;
                self.edit(EditCommand::NewSearchBin {
                    name: draft.name.trim().to_string(),
                    query: FindQuery {
                        rows: vec![draft.row.to_core()],
                        match_all: true,
                        case_sensitive: false,
                    },
                });
            }
            Some(false) => self.search_bin_dialog = None,
            None => self.search_bin_dialog = (!modal.should_close()).then_some(draft),
        }
    }
}
