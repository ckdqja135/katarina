//! 그래픽 템플릿(FilmCraft `crates/ui-egui/src/panels/graphics_templates.rs`): 기본 그래픽 ▸ 찾아보기, 템플릿
//! 속성, 설치·내보내기·제거, 타임라인에 끌어 놓기.
//!
//! ```text
//! [템플릿 검색        ] [모든 범주 ▾] [설치…]
//! ┌────────┐ ┌────────┐ ┌────────┐
//! │ 미리보기 │ │ 미리보기 │ │ 미리보기 │   누르면 고르고, 두 번 누르면 재생 헤드에 놓고,
//! │하단 자막–판│ │제목–가운데│ │  …     │   끌어서 타임라인에 놓는다.
//! └────────┘ └────────┘ └────────┘
//! [적용] [제거]  편집 가능 속성 7개
//! ```
//!
//! 템플릿은 내장 8개와 사용자 템플릿 폴더의 `.kgt` 파일이다. 읽을 수 없는 파일은 조용히 건너뛴다.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use katarina_core::graphic::GraphicEdit;
use katarina_core::graphic_design::RollMode;
use katarina_core::template::{
    self as tpl, ControlKind, ControlValue, GraphicTemplate, TemplateControl, TemplateLink, kind_for, slug, soft_range,
};
use katarina_core::{Clip, EditCommand, FrameRate, GraphicLayer, SeqFrame, TrackId};
use katarina_i18n::{t, t_dyn, tf};

use super::graphics::{self, GraphicAction};
use super::{Action, KatarinaApp, MessageKind};
use crate::theme;

/// 라이브러리의 템플릿 하나(내장이면 파일이 없다).
#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub template: GraphicTemplate,
    pub path: Option<PathBuf>,
}

/// 템플릿 내보내기 대화상자.
#[derive(Clone, Debug)]
pub(super) struct ExportDialog {
    clip: katarina_core::ClipId,
    name: String,
    category: String,
    description: String,
    /// (내놓기, 이름, 레이어 uid, 매개변수).
    rows: Vec<(bool, String, u64, String)>,
    error: Option<String>,
}

/// 템플릿 라이브러리와 찾아보기 상태.
#[derive(Default)]
pub(super) struct Templates {
    entries: Vec<Entry>,
    read_at: Option<Instant>,
    search: String,
    category: Option<String>,
    /// 고른 템플릿(id).
    selected: Option<String>,
    /// 타임라인으로 끄는 템플릿(id).
    pub drag: Option<String>,
    thumbs: HashMap<(String, u64), egui::TextureHandle>,
    pub export: Option<ExportDialog>,
}

/// 기본 그래픽의 탭.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tab {
    Browse,
    Edit,
}

fn hash_of(t: &GraphicTemplate) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.to_bytes().hash(&mut h);
    h.finish()
}

impl Templates {
    /// 라이브러리: 내장 템플릿, 그다음 사용자 폴더의 `.kgt`(파일 이름 순). 2초에 한 번까지만 다시 읽는다.
    pub fn library(&mut self, folder: Option<&std::path::Path>) -> &[Entry] {
        if self.read_at.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            let mut entries: Vec<Entry> = tpl::builtins()
                .into_iter()
                .map(|template| Entry { template, path: None })
                .collect();
            if let Some(dir) = folder
                && let Ok(read) = std::fs::read_dir(dir)
            {
                let mut files: Vec<PathBuf> = read
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(tpl::EXTENSION)))
                    .collect();
                files.sort();
                for path in files {
                    if let Some(template) = std::fs::read(&path)
                        .ok()
                        .and_then(|b| GraphicTemplate::from_bytes(&b).ok())
                    {
                        entries.push(Entry {
                            template,
                            path: Some(path),
                        });
                    }
                }
            }
            self.entries = entries;
            self.read_at = Some(Instant::now());
        }
        &self.entries
    }

    /// 다음에 라이브러리를 다시 읽는다.
    pub fn refresh(&mut self) {
        self.read_at = None;
    }

    /// id의 템플릿.
    pub fn find(&mut self, folder: Option<&std::path::Path>, id: &str) -> Option<Entry> {
        self.library(folder).iter().find(|e| e.template.id == id).cloned()
    }

    /// 미리보기 그림(192 너비, 길이의 절반과 1초 중 이른 때, 롤은 끄고).
    fn thumbnail(&mut self, ctx: &egui::Context, t: &GraphicTemplate) -> egui::TextureHandle {
        let key = (t.id.clone(), hash_of(t));
        if self.thumbs.len() > 256 {
            self.thumbs.clear();
        }
        self.thumbs
            .entry(key)
            .or_insert_with(|| {
                let w = 192u32;
                let aspect = f64::from(t.canvas.0.max(1)) / f64::from(t.canvas.1.max(1));
                let h = ((f64::from(w) / aspect).round() as u32).clamp(1, 1920);
                let mut g = t.instantiate(w, h);
                g.roll.mode = RollMode::Off;
                let rate = FrameRate::new(30, 1).expect("a valid rate");
                let at = (t.duration / 2).min(katarina_core::TICKS_PER_SECOND as i64);
                let rgba = katarina_media::graphic::render_at(&g, rate.tick_to_frame(katarina_core::Tick(at)), rate);
                let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                ctx.load_texture(format!("template-{}", t.id), image, egui::TextureOptions::LINEAR)
            })
            .clone()
    }
}

impl KatarinaApp {
    fn template_folder(&self) -> Option<PathBuf> {
        self.services.templates.clone()
    }

    /// 템플릿을 놓는다: `at`(없으면 재생 헤드), `track`(없으면 새 그래픽처럼). 놓으면 그 클립을 고르고 레이어
    /// 선택은 놓는다(템플릿 속성과 반응형 디자인 - 시간이 보인다). 기본 그래픽은 편집 탭으로.
    pub(super) fn apply_template(&mut self, id: &str, at: Option<SeqFrame>, track: Option<TrackId>) {
        let folder = self.template_folder();
        let Some(entry) = self.templates.find(folder.as_deref(), id) else {
            self.say(MessageKind::Error, tf!("그래픽 템플릿 ‘{id}’이(가) 없습니다.", id));
            return;
        };
        let steps = self.project.history().len();
        let at = at.unwrap_or(self.project.playhead());
        self.edit(EditCommand::ApplyTemplate {
            template: Box::new(entry.template),
            at,
            track,
        });
        if self.project.history().len() != steps
            && let Some(&clip) = self.project.selection().last()
        {
            self.graphics.clip = Some(clip);
            self.graphics.layers.clear();
            self.graphics.edit = None;
            self.graphics.tab = Some(Tab::Edit);
        }
    }

    /// 그래픽 ▸ 모션 그래픽 템플릿 설치…: 파일을 읽고 검사해 사용자 폴더에 이름표 이름으로 쓴다(같은 이름은
    /// 덮어쓴다).
    pub(super) fn install_template(&mut self) {
        let Some(path) = (self.services.pick_template)() else {
            return;
        };
        match self.install_template_file(&path) {
            Ok(name) => self.say(
                MessageKind::Success,
                tf!("그래픽 템플릿 ‘{name}’을(를) 설치했습니다.", name),
            ),
            Err(e) => self.say(MessageKind::Error, e),
        }
    }

    fn install_template_file(&mut self, path: &std::path::Path) -> Result<String, String> {
        let shown = path.display();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mogrt")) {
            return Err(t!(
                "Katarina는 Adobe .mogrt 파일(다른 앱의 템플릿 패키지)을 열지 않습니다. 자기 그래픽 템플릿(.kgt)만 \
                        읽습니다."
            )
            .into());
        }
        let bytes = std::fs::read(path).map_err(|e| format!("{shown}: {e}"))?;
        let mut template = GraphicTemplate::from_bytes(&bytes).map_err(|e| format!("{shown}: {e}"))?;
        if !template.id.starts_with("user:") {
            template.id = format!("user:{}", slug(&template.name));
        }
        let folder = self.template_folder().ok_or(t!("템플릿 폴더가 없습니다."))?;
        let _ = std::fs::create_dir_all(&folder);
        let to = folder.join(format!("{}.{}", slug(&template.name), tpl::EXTENSION));
        std::fs::write(&to, template.to_bytes()).map_err(|e| format!("{}: {e}", to.display()))?;
        self.templates.refresh();
        Ok(template.name)
    }

    /// 사용자 템플릿을 지운다(되돌릴 수 없다). 내장 템플릿은 지울 수 없다.
    pub(super) fn remove_template(&mut self, id: &str) {
        let folder = self.template_folder();
        let Some(entry) = self.templates.find(folder.as_deref(), id) else {
            return;
        };
        let Some(path) = entry.path else {
            self.say(MessageKind::Error, t!("내장 템플릿은 제거할 수 없습니다."));
            return;
        };
        if let Err(e) = std::fs::remove_file(&path) {
            self.say(MessageKind::Error, format!("{}: {e}", path.display()));
        }
        self.templates.selected = None;
        self.templates.refresh();
    }

    /// 그래픽 ▸ 모션 그래픽 템플릿으로 내보내기…: 고른 그래픽 클립으로 대화상자를 연다.
    pub(super) fn open_template_export(&mut self) {
        let Some(clip) = graphics::target_graphic(self) else {
            self.say(MessageKind::Error, t!("그래픽 클립을 고르세요."));
            return;
        };
        let Some(g) = clip.graphic.as_ref() else { return };
        let mut rows = Vec::new();
        for (i, l) in g.layers.iter().enumerate() {
            let n = l.display_name(i);
            if l.as_text().is_some() {
                rows.push((true, n.clone(), l.uid, "text".to_string()));
                rows.push((false, tf!("{n} 글꼴", n), l.uid, "font".into()));
                rows.push((false, tf!("{n} 크기", n), l.uid, "size".into()));
            }
            rows.push((false, tf!("{n} 색상", n), l.uid, "fill_color".into()));
            rows.push((false, tf!("{n} 위치", n), l.uid, "position".into()));
            rows.push((false, tf!("{n} 표시", n), l.uid, "enabled".into()));
        }
        self.templates.export = Some(ExportDialog {
            clip: clip.id,
            name: g.clip_name(),
            category: t_dyn(tpl::MY_TEMPLATES).into(),
            description: String::new(),
            rows,
            error: None,
        });
    }

    /// 대화상자의 값으로 템플릿 파일을 쓴다. 쓴 경로.
    fn export_template(&mut self, d: &ExportDialog) -> Result<PathBuf, String> {
        let name = d.name.trim();
        if name.is_empty() {
            return Err(t!("이름을 쓰세요.").into());
        }
        let seq = self.project.sequence().ok_or(t!("시퀀스가 없습니다."))?;
        let rate = seq.frame_rate();
        let clip = seq
            .clip(d.clip)
            .map(|(_, c)| c.clone())
            .ok_or(t!("그래픽 클립이 없습니다."))?;
        let g = clip.graphic.as_ref().ok_or(t!("그래픽 클립이 없습니다."))?;
        if g.layers.is_empty() {
            return Err(t!("그래픽에 레이어가 없습니다.").into());
        }
        // 키프레임과 반응형 디자인 - 시간을 클립 시작 기준으로.
        let shift = clip.source_in.0;
        let mut layers = g.layers.clone();
        for l in &mut layers {
            for keys in l.keys.values_mut() {
                for k in keys {
                    k.at -= shift;
                }
            }
        }
        let mut time = g.time;
        if time.is_on() {
            time.design_in -= shift;
        }
        let mut controls: Vec<TemplateControl> = Vec::new();
        for (k, (on, label, uid, param)) in d.rows.iter().enumerate() {
            if !on {
                continue;
            }
            let base = slug(label).replace('-', "_");
            let id = if controls.iter().any(|c| c.id == base) {
                format!("{base}_{k}")
            } else {
                base
            };
            let kind = kind_for(param);
            let (min, max) = if kind == ControlKind::Slider {
                let (a, b) = soft_range(param);
                (Some(a), Some(b))
            } else {
                (None, None)
            };
            controls.push(TemplateControl {
                id,
                name: label.clone(),
                kind,
                layer: *uid,
                param: param.clone(),
                min,
                max,
            });
        }
        let template = GraphicTemplate {
            id: format!("user:{}", slug(name)),
            name: name.into(),
            category: d.category.trim().to_string(),
            description: d.description.trim().to_string(),
            canvas: (g.width, g.height),
            duration: rate.frame_to_tick(clip.frames).0,
            layers,
            roll: g.roll,
            time,
            controls,
            ..GraphicTemplate::default()
        };
        template.validate()?;
        let folder = self.template_folder().ok_or(t!("템플릿 폴더가 없습니다."))?;
        let _ = std::fs::create_dir_all(&folder);
        let path = folder.join(format!("{}.{}", slug(name), tpl::EXTENSION));
        std::fs::write(&path, template.to_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        self.templates.refresh();
        Ok(path)
    }

    /// 템플릿 내보내기 대화상자.
    pub(super) fn template_export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.templates.export.clone() else {
            return;
        };
        let mut done = None;
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(18));
        let modal = egui::Modal::new(egui::Id::unique("template-export"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(
                    RichText::new(t!("모션 그래픽 템플릿으로 내보내기"))
                        .font(theme::semibold(14.0))
                        .color(theme::text()),
                );
                ui.add_space(8.0);
                egui::Grid::new("template-export-fields").num_columns(2).show(ui, |ui| {
                    for (label, value) in [
                        (t!("이름:"), &mut d.name),
                        (t!("범주:"), &mut d.category),
                        (t!("설명:"), &mut d.description),
                    ] {
                        ui.label(label);
                        let r = ui.add(egui::TextEdit::singleline(value).desired_width(260.0));
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
                        ui.end_row();
                    }
                });
                ui.separator();
                ui.label(t!("편집 가능 속성:"));
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for (on, name, _, param) in &mut d.rows {
                        ui.horizontal(|ui| {
                            let label = name.clone();
                            let r = ui.checkbox(on, "");
                            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, &label));
                            let r = ui.add(egui::TextEdit::singleline(name).desired_width(220.0));
                            r.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::TextInput, true, tf!("{label} 이름", label))
                            });
                            ui.label(RichText::new(param.replace('_', " ")).weak());
                        });
                    }
                });
                ui.label(
                    RichText::new(t!("템플릿 폴더에 Katarina 그래픽 템플릿(.kgt)으로 저장합니다."))
                        .weak()
                        .size(11.0),
                );
                if let Some(e) = &d.error {
                    ui.label(RichText::new(e).color(Color32::from_rgb(0xff, 0x80, 0x80)));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(t!("내보내기")).clicked() {
                        done = Some(true);
                    }
                    if ui.button(t!("취소")).clicked() {
                        done = Some(false);
                    }
                });
            });
        if modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => match self.export_template(&d) {
                Ok(path) => {
                    self.templates.export = None;
                    self.say(
                        MessageKind::Success,
                        tf!("그래픽 템플릿을 {path}에 내보냈습니다.", path = path.display()),
                    );
                }
                Err(e) => {
                    d.error = Some(e);
                    self.templates.export = Some(d);
                }
            },
            Some(false) => self.templates.export = None,
            None => self.templates.export = Some(d),
        }
    }
}

/// 기본 그래픽 ▸ 찾아보기.
pub(super) fn browse(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let folder = app.template_folder();
    let entries = app.templates.library(folder.as_deref()).to_vec();
    let body = ui.available_rect_before_wrap().shrink2(vec2(10.0, 6.0));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(body));
    let ui = &mut ui;
    // 위 줄: 검색, 범주, 설치….
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 230.0).max(110.0);
        let r = ui.add(
            egui::TextEdit::singleline(&mut app.templates.search)
                .hint_text(t!("템플릿 검색"))
                .desired_width(width),
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SearchInput, true, t!("템플릿 검색")));
        let mut categories: Vec<String> = entries.iter().map(|e| e.template.category.clone()).collect();
        categories.sort();
        categories.dedup();
        let shown = app
            .templates
            .category
            .as_deref()
            .map_or(t!("모든 범주"), t_dyn)
            .to_string();
        let r = egui::ComboBox::from_id_salt("template-category")
            .width(130.0)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                theme::menu_style(ui.style_mut());
                ui.selectable_value(&mut app.templates.category, None, t!("모든 범주"));
                for c in categories {
                    let label = t_dyn(&c).to_string();
                    ui.selectable_value(&mut app.templates.category, Some(c), label);
                }
            });
        r.response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("범주")));
        if ui
            .button(t!("설치…"))
            .on_hover_text(t!("모션 그래픽 템플릿 설치(.kgt)"))
            .clicked()
        {
            actions.push(Action::Command(crate::menu::Command::InstallTemplate));
        }
    });
    ui.add_space(6.0);
    let query = app.templates.search.trim().to_lowercase();
    let shown: Vec<&Entry> = entries
        .iter()
        .filter(|e| {
            app.templates
                .category
                .as_ref()
                .is_none_or(|c| &e.template.category == c)
        })
        .filter(|e| {
            let t = &e.template;
            query.is_empty()
                || [&t.name, &t.category, &t.description]
                    .into_iter()
                    .chain(&t.tags)
                    .any(|s| s.to_lowercase().contains(&query))
        })
        .collect();
    let height = (ui.available_height() - 40.0).max(60.0);
    egui::ScrollArea::vertical()
        .max_height(height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            if shown.is_empty() {
                ui.label(RichText::new(t!("일치하는 템플릿 없음.")).color(theme::text_faint()));
                return;
            }
            let columns = (((ui.available_width() + 8.0) / 168.0).floor() as usize).max(1);
            for row in shown.chunks(columns) {
                ui.horizontal(|ui| {
                    for entry in row {
                        card(app, ui, entry, actions);
                    }
                });
                ui.add_space(6.0);
            }
        });
    // 아래 줄: 적용, 제거, 편집 가능 속성 수.
    let selected = app
        .templates
        .selected
        .as_ref()
        .and_then(|id| entries.iter().find(|e| &e.template.id == id))
        .cloned();
    ui.horizontal(|ui| {
        let can_apply = selected.is_some() && app.project.sequence().is_some();
        if ui.add_enabled(can_apply, egui::Button::new(t!("적용"))).clicked()
            && let Some(e) = &selected
        {
            actions.push(Action::ApplyTemplate(e.template.id.clone(), None, None));
        }
        let user = selected.as_ref().is_some_and(|e| e.path.is_some());
        if ui.add_enabled(user, egui::Button::new(t!("제거"))).clicked()
            && let Some(e) = &selected
        {
            actions.push(Action::RemoveTemplate(e.template.id.clone()));
        }
        if let Some(e) = &selected {
            ui.label(
                RichText::new(tf!("편집 가능 속성 {n}개", n = e.template.controls.len())).color(theme::text_faint()),
            );
        }
    });
}

/// 템플릿 카드(160×124): 미리보기, 이름, 범주. 누르면 고르고, 두 번 누르면 놓고, 끌면 타임라인으로.
fn card(app: &mut KatarinaApp, ui: &mut Ui, entry: &Entry, actions: &mut Vec<Action>) {
    let t = &entry.template;
    let (r, response) = ui.allocate_exact_size(vec2(160.0, 124.0), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &t.name));
    let chosen = app.templates.selected.as_deref() == Some(t.id.as_str());
    let fill = if chosen {
        Color32::from_rgb(0x33, 0x33, 0x33)
    } else if response.hovered() {
        Color32::from_rgb(0x2c, 0x2c, 0x2c)
    } else {
        Color32::from_rgb(0x0e, 0x0e, 0x0e)
    };
    let painter = ui.painter();
    painter.rect_filled(r, 4.0, fill);
    if chosen {
        painter.rect_stroke(r, 4.0, Stroke::new(1.5, theme::accent()), egui::StrokeKind::Inside);
    }
    let thumb_box = Rect::from_min_size(r.min + vec2(5.0, 5.0), vec2(150.0, 84.0));
    painter.rect_filled(thumb_box, 2.0, Color32::from_rgb(0x2a, 0x30, 0x3a));
    let texture = app.templates.thumbnail(ui.ctx(), t);
    let size = texture.resolution_vec2();
    let k = (thumb_box.width() / size.x).min(thumb_box.height() / size.y);
    let image = Rect::from_center_size(thumb_box.center(), size * k);
    ui.painter().image(
        texture.id(),
        image,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    ui.painter().text(
        r.min + vec2(6.0, 95.0),
        egui::Align2::LEFT_TOP,
        &t.name,
        theme::ui(11.5),
        theme::text(),
    );
    let sub = if entry.path.is_some() {
        tf!("{category} · 내 템플릿", category = t_dyn(&t.category))
    } else {
        t_dyn(&t.category).to_string()
    };
    ui.painter().text(
        r.min + vec2(6.0, 109.0),
        egui::Align2::LEFT_TOP,
        sub,
        theme::ui(10.0),
        theme::text_faint(),
    );
    let response = if t.description.is_empty() {
        response
    } else {
        response.on_hover_text(&t.description)
    };
    if response.drag_started() {
        app.templates.drag = Some(t.id.clone());
    }
    if response.double_clicked() {
        app.templates.selected = Some(t.id.clone());
        actions.push(Action::ApplyTemplate(t.id.clone(), None, None));
    } else if response.clicked() {
        app.templates.selected = Some(t.id.clone());
    }
}

/// 끄는 템플릿의 이름을 포인터 옆에 띄운다. 버튼을 놓거나 Esc를 누르면 끝난다(놓을 자리는 타임라인이 받는다).
pub(super) fn drag_ghost(app: &mut KatarinaApp, ctx: &egui::Context) {
    let Some(id) = app.templates.drag.clone() else {
        return;
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape) || !i.pointer.any_down()) {
        app.templates.drag = None;
        return;
    }
    let Some(p) = ctx.pointer_hover_pos() else {
        return;
    };
    let name = app
        .templates
        .entries
        .iter()
        .find(|e| e.template.id == id)
        .map_or(id.clone(), |e| e.template.name.clone());
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("template-drag-ghost"),
    ));
    let galley = painter.layout_no_wrap(name, theme::ui(12.0), theme::text());
    let rect = Rect::from_min_size(p + vec2(14.0, 10.0), galley.size() + vec2(12.0, 6.0));
    painter.rect_filled(rect, 3.0, theme::panel_bg());
    painter.rect_stroke(rect, 3.0, Stroke::new(1.0, theme::accent()), egui::StrokeKind::Inside);
    painter.galley(rect.min + vec2(6.0, 3.0), galley, theme::text());
}

/// 템플릿 속성: 템플릿에서 놓은 그래픽 클립이면 레이어 목록 바로 아래(레이어를 고르지 않아도). 값은 재생 헤드
/// 자리의 것이고, 바꾸면 그 자리에 쓴다(키프레임이 있는 값은 키프레임으로).
pub(super) fn properties(app: &KatarinaApp, ui: &mut Ui, clip: &Clip, link: &TemplateLink, actions: &mut Vec<Action>) {
    if !super::graphics_panel::section(ui, "template", t!("템플릿 속성")) {
        return;
    }
    ui.label(
        RichText::new(tf!("   템플릿: {name}", name = link.name))
            .size(11.0)
            .color(theme::text_faint()),
    );
    let Some(shown) = graphics::shown(app, clip) else {
        return;
    };
    let time = graphics::time_of(app, clip);
    let canvas = (shown.width, shown.height);
    for c in &link.controls {
        let Some(index) = shown.layers.iter().position(|l| l.uid == c.layer) else {
            continue;
        };
        let layer: &GraphicLayer = &shown.layers[index];
        let Some(value) = c.get(layer, canvas) else { continue };
        let mut changed: Option<(ControlValue, bool)> = None;
        let multiline = matches!(&value, ControlValue::Text(s) if s.contains('\n'));
        if multiline {
            ui.label(
                RichText::new(format!("    {}", c.name))
                    .size(12.0)
                    .color(theme::text_dim()),
            );
            let ControlValue::Text(mut s) = value.clone() else {
                unreachable!()
            };
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                let rows = s.lines().count().clamp(2, 8);
                let r = ui.add(
                    egui::TextEdit::multiline(&mut s)
                        .desired_rows(rows)
                        .desired_width(ui.available_width() - 8.0),
                );
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, &c.name));
                if r.changed() {
                    changed = Some((ControlValue::Text(s.clone()), false));
                }
            });
        } else {
            super::graphics_panel::row(ui, &c.name, |ui| {
                changed = control_widget(ui, c, &value, actions);
            });
        }
        if let Some((value, dragging)) = changed
            && let Some(new) = c.set(layer, &value)
        {
            actions.push(Action::Graphic(GraphicAction::Set {
                clip: clip.id,
                layers: vec![(index, new)],
                edit: GraphicEdit::TemplateProperty,
                dragging,
                at: Some(time),
            }));
        }
    }
}

/// 컨트롤 하나의 입력. 바뀌면 (새 값, 끄는 중인지).
fn control_widget(
    ui: &mut Ui,
    c: &TemplateControl,
    value: &ControlValue,
    actions: &mut Vec<Action>,
) -> Option<(ControlValue, bool)> {
    let label = c.name.as_str();
    match value {
        ControlValue::Bool(on) => {
            let mut v = *on;
            let r = ui.checkbox(&mut v, "");
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, v, label));
            r.changed().then_some((ControlValue::Bool(v), false))
        }
        ControlValue::Text(s) => {
            let mut s = s.clone();
            let r = ui.add(egui::TextEdit::singleline(&mut s).desired_width(ui.available_width() - 4.0));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
            r.changed().then_some((ControlValue::Text(s), false))
        }
        ControlValue::Color(c) => {
            let mut rgb = [c[0], c[1], c[2]];
            let r = egui::color_picker::color_edit_button_srgb(ui, &mut rgb);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, true, label));
            r.changed()
                .then_some((ControlValue::Color([rgb[0], rgb[1], rgb[2], 255]), false))
        }
        ControlValue::Number(n) => {
            let (lo, hi) = (c.min.unwrap_or(0), c.max.unwrap_or(100));
            let mut v = *n;
            let r = ui.add(egui::Slider::new(&mut v, f64::from(lo)..=f64::from(hi.max(lo))).fixed_decimals(0));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, label));
            if r.drag_started() {
                actions.push(Action::EffectsDragStarted);
            }
            r.changed().then_some((ControlValue::Number(v), r.dragged()))
        }
        ControlValue::Font { family, .. } => {
            let mut chosen = None;
            let r = egui::ComboBox::from_id_salt(("template-font", &c.id))
                .width(170.0)
                .height(360.0)
                .selected_text(family)
                .show_ui(ui, |ui| {
                    theme::menu_style(ui.style_mut());
                    for (f, _) in katarina_text::fonts::families() {
                        if ui.selectable_label(f.eq_ignore_ascii_case(family), &f).clicked() {
                            chosen = Some(f);
                        }
                    }
                });
            r.response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
            chosen.map(|f| {
                (
                    ControlValue::Font {
                        family: f,
                        style: String::new(),
                    },
                    false,
                )
            })
        }
        ControlValue::Point(x, y) => {
            let (mut x, mut y) = (*x, *y);
            let rx = ui.add(egui::DragValue::new(&mut x).speed(1.0).prefix("X "));
            rx.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, format!("{label} X")));
            let ry = ui.add(egui::DragValue::new(&mut y).speed(1.0).prefix("Y "));
            ry.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, format!("{label} Y")));
            if rx.drag_started() || ry.drag_started() {
                actions.push(Action::EffectsDragStarted);
            }
            (rx.changed() || ry.changed()).then_some((ControlValue::Point(x, y), rx.dragged() || ry.dragged()))
        }
    }
}
