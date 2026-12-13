//! 효과 패널: 검색 칸과 사전 설정·효과·전환 폴더(사전 설정, 오디오 효과, 오디오 전환, 비디오 효과, 비디오 전환,
//! 레거시).
//!
//! 구성과 이름은 FilmCraft(`crates/ui-egui/src/panels/effects.rs`)·프리미어와 같고, Katarina에 있는
//! 효과와 전환만 넣는다. 비디오 효과의 아래 폴더와 효과는 영어 이름 순서이고(사용 안 함 폴더는 맨 끝), 오디오
//! 효과의 아래 폴더는 FilmCraft의 정의 순서다. 폴더는 처음에 닫혀 있고, 검색하면(한국어나 영어 이름) 맞는 항목이
//! 든 폴더가 모두 열리고 나머지는 숨는다.
//!
//! - **효과**: 두 번 누르면 고른 클립에 적용한다(비디오 효과는 영상 클립, 오디오 효과는 소리 클립). 타임라인의
//!   클립으로 끌어 놓아도 된다.
//! - **전환**: 타임라인의 클립 끝이나 컷으로 끌어 놓거나, 두 번 눌러 고른 클립(없으면 재생 헤드의 편집점)에
//!   적용한다.
//! - **사전 설정**(프리미어와 같이 맨 위): 앱에 들어 있는 것과 저장하거나 가져온 것을 폴더째 보인다. 두 번 누르면
//!   고른 클립에, 타임라인의 클립이나 효과 컨트롤로 끌어 놓으면 그 클립에 적용한다. 오른쪽 클릭 메뉴로
//!   내보내고, 저장하거나 가져온 것은 이름을 바꾸거나 지운다. 첫 줄 "사전 설정 가져오기…"는 프리미어에서
//!   내보낸 `.prfpset`과 Katarina 사전 설정 파일을 가져온다.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Id, Rect, Sense, Ui, pos2, vec2};
use katarina_core::{EditCommand, EffectPreset, FxKind, TransitionKind};
use katarina_i18n::{t, t_dyn, tc, tn};

use super::{Action, KatarinaApp};
use crate::theme;

/// 패널의 한 항목.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Effect(FxKind),
    Transition(TransitionKind),
}

impl Entry {
    fn name(self) -> &'static str {
        match self {
            Entry::Effect(kind) => kind.name(),
            Entry::Transition(kind) => kind.name(),
        }
    }

    /// 검색어(소문자)에 맞는지: 한국어 이름이나 영어 이름, 화면에 보이는 이름에 들어 있다.
    fn matches(self, query: &str) -> bool {
        let english = match self {
            Entry::Effect(kind) => kind.english(),
            Entry::Transition(_) => "",
        };
        query.is_empty()
            || self.name().to_lowercase().contains(query)
            || english.to_lowercase().contains(query)
            || t_dyn(self.name()).to_lowercase().contains(query)
    }
}

/// 위 폴더 하나와 그 아래 폴더들(이름, 항목). 이름이 빈 아래 폴더는 위 폴더에 바로 놓인다. 이름은 한국어 원문이고
/// ([`FxKind::folder`]와 견준다) 그릴 때 옮긴다.
type Folder = (&'static str, Vec<(&'static str, Vec<Entry>)>);

/// 폴더 나무(프리미어의 순서: 오디오 효과, 오디오 전환, 비디오 효과, 비디오 전환). 효과의 아래 폴더는
/// [`FxKind::folder`]가 정하고, 이름 순서로 놓는다.
fn tree() -> Vec<Folder> {
    let effects = |top: &str| {
        // (한국어 이름, 정렬 열쇠, 효과들).
        let mut folders: Vec<(&'static str, &'static str, Vec<FxKind>)> = Vec::new();
        for kind in FxKind::ALL.into_iter().filter(|k| k.folder().0 == top) {
            let (_, sub, key) = kind.folder();
            match folders.iter_mut().find(|(name, _, _)| *name == sub) {
                Some((_, _, kinds)) => kinds.push(kind),
                None => folders.push((sub, key, vec![kind])),
            }
        }
        // 사용 안 함(Obsolete)은 FilmCraft처럼 맨 끝이다.
        folders.sort_by_key(|f| (f.1 == "Obsolete", f.1));
        folders
            .into_iter()
            .map(|(name, _, mut kinds)| {
                kinds.sort_by_key(|k| k.english());
                (name, kinds.into_iter().map(Entry::Effect).collect())
            })
            .collect::<Vec<_>>()
    };
    vec![
        (tn!("오디오 효과"), effects(tn!("오디오 효과"))),
        (
            tn!("오디오 전환"),
            vec![(
                tn!("크로스페이드"),
                vec![
                    Entry::Transition(TransitionKind::ConstantGain),
                    Entry::Transition(TransitionKind::ConstantPower),
                    Entry::Transition(TransitionKind::ExponentialFade),
                ],
            )],
        ),
        (tn!("비디오 효과"), effects(tn!("비디오 효과"))),
        (
            tn!("비디오 전환"),
            vec![(
                tn!("디졸브"),
                vec![
                    Entry::Transition(TransitionKind::CrossDissolve),
                    Entry::Transition(TransitionKind::DipToBlack),
                ],
            )],
        ),
        (tn!("레거시"), effects(tn!("레거시"))),
    ]
}

pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let rect = ui.max_rect().shrink2(vec2(8.0, 6.0));
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let search = inner.add(
        egui::TextEdit::singleline(&mut app.effects_search)
            .hint_text(t!("효과 검색"))
            .desired_width(rect.width()),
    );
    search.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t!("효과 검색")));
    inner.add_space(6.0);
    let query = app.effects_search.trim().to_lowercase();
    let matches = |entry: &Entry| entry.matches(&query);
    let open = (!query.is_empty()).then_some(true);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut inner, |ui| {
            presets(app, ui, &query, open, actions);
            for (top, folders) in tree() {
                if !folders.iter().any(|(_, entries)| entries.iter().any(matches)) {
                    continue;
                }
                egui::CollapsingHeader::new(t_dyn(top))
                    .id_salt(("effects", top))
                    .open(open)
                    .show(ui, |ui| {
                        for (folder, entries) in &folders {
                            let shown: Vec<Entry> = entries.iter().copied().filter(matches).collect();
                            if shown.is_empty() {
                                continue;
                            }
                            if folder.is_empty() {
                                for entry in shown {
                                    item(app, ui, entry, actions);
                                }
                                continue;
                            }
                            egui::CollapsingHeader::new(t_dyn(folder))
                                .id_salt(("effects", top, *folder))
                                .open(open)
                                .show(ui, |ui| {
                                    for entry in shown {
                                        item(app, ui, entry, actions);
                                    }
                                });
                        }
                    });
            }
        });
}

/// 목록의 한 줄: 아이콘 칸과 이름을 그리고, 아이콘 칸과 응답을 돌려준다(아이콘 안은 부르는 쪽이 그린다).
fn row(ui: &mut Ui, label: &str, icon_color: Color32) -> (Rect, egui::Response) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, label));
    if response.hovered() {
        ui.painter().rect_filled(rect, 2.0, theme::hover());
    }
    let icon = Rect::from_center_size(pos2(rect.left() + 10.0, rect.center().y), vec2(12.0, 10.0));
    let stroke = egui::Stroke::new(1.0, icon_color);
    ui.painter().rect_stroke(icon, 1.0, stroke, egui::StrokeKind::Inside);
    ui.painter().text(
        pos2(rect.left() + 22.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        theme::ui(12.0),
        theme::text(),
    );
    (icon, response)
}

/// 항목 한 줄. 끌면 타임라인으로 가져가고, 두 번 누르면 고른 클립에 적용한다.
fn item(app: &KatarinaApp, ui: &mut Ui, entry: Entry, actions: &mut Vec<Action>) {
    let (icon, response) = row(ui, t_dyn(entry.name()), theme::text_dim());
    let stroke = egui::Stroke::new(1.0, theme::text_dim());
    match entry {
        // 전환 아이콘: 두 칸이 비스듬히 겹친 모양.
        Entry::Transition(_) => {
            ui.painter()
                .line_segment([icon.left_bottom(), icon.right_top()], stroke);
        }
        // 효과 아이콘: 칸 안의 "fx".
        Entry::Effect(_) => {
            ui.painter().text(
                icon.center(),
                egui::Align2::CENTER_CENTER,
                "fx",
                theme::ui(8.0),
                theme::text_dim(),
            );
        }
    }
    if response.drag_started_by(egui::PointerButton::Primary) {
        actions.push(match entry {
            Entry::Effect(kind) => Action::DragFx(kind),
            Entry::Transition(kind) => Action::DragTransition(kind),
        });
    }
    if response.double_clicked() {
        let clips = app.project.selection().to_vec();
        actions.push(Action::Edit(Box::new(match entry {
            Entry::Effect(kind) => EditCommand::ApplyFx { clips, kind },
            Entry::Transition(kind) => EditCommand::ApplyTransition {
                kind,
                at: app.project.playhead(),
                clips,
            },
        })));
    }
}

/// 사전 설정 폴더 나무의 한 마디: 아래 폴더(보이는 이름 순서)와 사전 설정들.
#[derive(Default)]
struct PresetNode<'a> {
    folders: BTreeMap<String, PresetNode<'a>>,
    presets: Vec<&'a EffectPreset>,
}

/// 사전 설정의 이름이나 폴더 이름의 보이는 글자(앱에 들어 있는 것은 지금 언어로 옮긴다).
pub(super) fn shown<'a>(preset: &EffectPreset, text: &'a str) -> &'a str {
    if preset.builtin { t_dyn(text) } else { text }
}

/// 검색어(소문자)에 맞는 사전 설정들의 나무.
fn preset_tree<'a>(presets: impl Iterator<Item = &'a EffectPreset>, query: &str) -> PresetNode<'a> {
    let mut root = PresetNode::default();
    for preset in presets {
        let matches = query.is_empty()
            || std::iter::once(preset.name.as_str())
                .chain(preset.folder.iter().map(String::as_str))
                .any(|text| text.to_lowercase().contains(query) || shown(preset, text).to_lowercase().contains(query));
        if !matches {
            continue;
        }
        let mut node = &mut root;
        for folder in &preset.folder {
            node = node.folders.entry(shown(preset, folder).to_string()).or_default();
        }
        node.presets.push(preset);
    }
    root
}

/// 사전 설정 폴더. 검색하면 맞는 사전 설정이 없을 때 숨는다.
fn presets(app: &KatarinaApp, ui: &mut Ui, query: &str, open: Option<bool>, actions: &mut Vec<Action>) {
    let library = &app.effect_presets;
    let tree = preset_tree(library.builtin().iter().chain(library.user()), query);
    if !query.is_empty() && tree.folders.is_empty() && tree.presets.is_empty() {
        return;
    }
    egui::CollapsingHeader::new(tc!("effects_folder", "프리셋"))
        .id_salt(("effects", "presets"))
        .open(open)
        .show(ui, |ui| {
            if query.is_empty() {
                let (icon, response) = row(ui, t!("프리셋 가져오기…"), theme::text_dim());
                ui.painter().text(
                    icon.center(),
                    egui::Align2::CENTER_CENTER,
                    "+",
                    theme::ui(10.0),
                    theme::text_dim(),
                );
                if response.clicked() {
                    actions.push(Action::ImportEffectPresets);
                }
            }
            preset_node(ui, &tree, &mut Vec::new(), open, actions);
        });
}

fn preset_node(
    ui: &mut Ui,
    node: &PresetNode<'_>,
    path: &mut Vec<String>,
    open: Option<bool>,
    actions: &mut Vec<Action>,
) {
    for (name, child) in &node.folders {
        path.push(name.clone());
        egui::CollapsingHeader::new(name.as_str())
            .id_salt(("effects", "presets", path.join("\u{1f}")))
            .open(open)
            .show(ui, |ui| preset_node(ui, child, path, open, actions));
        path.pop();
    }
    for preset in &node.presets {
        preset_item(ui, preset, actions);
    }
}

/// 사전 설정 한 줄. 끌면 클립에 놓을 수 있고, 두 번 누르면 고른 클립에 적용한다.
fn preset_item(ui: &mut Ui, preset: &EffectPreset, actions: &mut Vec<Action>) {
    let (icon, response) = row(ui, shown(preset, &preset.name), theme::accent());
    ui.painter().text(
        icon.center(),
        egui::Align2::CENTER_CENTER,
        "fx",
        theme::ui(8.0),
        theme::accent(),
    );
    let response = response.on_hover_text(preset_tip(preset));
    if response.drag_started_by(egui::PointerButton::Primary) {
        actions.push(Action::DragPreset(Box::new(preset.clone())));
    }
    if response.double_clicked() {
        actions.push(Action::ApplyPreset(Box::new(preset.clone())));
    }
    preset_menu(&response, preset, actions);
}

/// 사전 설정의 풍선 도움말: 설명과 담은 효과들.
pub(super) fn preset_tip(preset: &EffectPreset) -> String {
    let effects: Vec<&str> = preset.effect_names().into_iter().map(t_dyn).collect();
    let description = shown(preset, &preset.description);
    if description.is_empty() {
        effects.join(", ")
    } else {
        format!("{description}\n{}", effects.join(", "))
    }
}

/// 사전 설정의 오른쪽 클릭 메뉴: 내보내기, 저장하거나 가져온 것은 이름 바꾸기와 삭제.
pub(super) fn preset_menu(response: &egui::Response, preset: &EffectPreset, actions: &mut Vec<Action>) {
    response.context_menu(|ui| {
        theme::menu_style(ui.style_mut());
        if ui.button(t!("프리셋 내보내기…")).clicked() {
            actions.push(Action::ExportEffectPreset(Box::new(preset.clone())));
            ui.close();
        }
        if !preset.builtin {
            if ui.button(t!("이름 바꾸기…")).clicked() {
                actions.push(Action::RenameEffectPreset(preset.path()));
                ui.close();
            }
            if ui.button(t!("삭제")).clicked() {
                actions.push(Action::DeleteEffectPreset(preset.path()));
                ui.close();
            }
        }
    });
}

/// 끄는 효과나 전환, 사전 설정의 이름을 포인터 옆에 띄운다. 버튼을 놓거나 Esc를 누르면 끝난다(놓을 자리는
/// 타임라인과 효과 컨트롤이 받는다).
pub(super) fn drag_ghost(app: &mut KatarinaApp, ctx: &egui::Context) {
    let name = match (app.fx_drag, app.transition_drag, &app.preset_drag) {
        (Some(kind), ..) => kind.name(),
        (None, Some(kind), _) => kind.name(),
        (None, None, Some(preset)) => shown(preset, &preset.name),
        (None, None, None) => return,
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape) || !i.pointer.any_down()) {
        app.transition_drag = None;
        app.fx_drag = None;
        app.preset_drag = None;
        return;
    }
    let Some(p) = ctx.pointer_hover_pos() else {
        return;
    };
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        Id::unique("effect-drag-ghost"),
    ));
    let galley = painter.layout_no_wrap(name.to_string(), theme::ui(11.5), Color32::WHITE);
    let rect = Rect::from_min_size(p + vec2(12.0, 8.0), vec2(galley.size().x + 16.0, 20.0));
    painter.rect_filled(rect, 4.0, Color32::from_black_alpha(200));
    painter.galley(rect.center() - galley.size() / 2.0, galley, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obsolete_effects_come_last_among_the_video_folders() {
        let tree = tree();
        let video = &tree.iter().find(|(top, _)| *top == "비디오 효과").unwrap().1;
        let names: Vec<&str> = video.iter().map(|(name, _)| *name).collect();
        assert_eq!(names.last(), Some(&"사용 안 함"), "{names:?}");
        // 나머지는 영어 이름 순서다(유틸리티는 변형 뒤).
        let at = |n: &str| names.iter().position(|x| *x == n).unwrap();
        assert!(at("변형") < at("유틸리티") && at("조정") < at("흐림 및 선명"));
        let obsolete = &video.last().unwrap().1;
        assert_eq!(obsolete.first(), Some(&Entry::Effect(FxKind::ChangeToColor)));
        // 에코는 색상 균형(Color Balance)과 엠보스(Emboss) 사이다.
        let at = |k: FxKind| obsolete.iter().position(|e| *e == Entry::Effect(k)).unwrap();
        assert_eq!(at(FxKind::Echo), at(FxKind::ColorBalance) + 1);
        assert_eq!(at(FxKind::Emboss), at(FxKind::Echo) + 1);
    }

    #[test]
    fn point_effects_sit_in_filmcrafts_folders_and_order() {
        let tree = tree();
        let folder = |top: &str, name: &str| -> Vec<Entry> {
            let sub = &tree.iter().find(|(t, _)| *t == top).unwrap().1;
            sub.iter().find(|(n, _)| *n == name).unwrap().1.clone()
        };
        let effects = |kinds: &[FxKind]| kinds.iter().map(|k| Entry::Effect(*k)).collect::<Vec<_>>();
        // 생성 폴더는 왜곡 뒤, 이미지 컨트롤 앞(영어 이름 순서)이고 4색 그라디언트가 먼저다.
        let video = &tree.iter().find(|(top, _)| *top == "비디오 효과").unwrap().1;
        let names: Vec<&str> = video.iter().map(|(name, _)| *name).collect();
        let at = |n: &str| names.iter().position(|x| *x == n).unwrap();
        assert!(at("왜곡") < at("생성") && at("생성") < at("이미지 컨트롤"), "{names:?}");
        assert_eq!(
            folder("비디오 효과", "생성"),
            effects(&[FxKind::FourColorGradient, FxKind::Gradient])
        );
        // 변형은 3D 회전부터, 왜곡과 유틸리티는 영어 이름 순서.
        assert_eq!(folder("비디오 효과", "변형")[0], Entry::Effect(FxKind::Rotate3d));
        assert_eq!(
            folder("비디오 효과", "왜곡"),
            effects(&[
                FxKind::CornerPin,
                FxKind::LensDistortion,
                FxKind::Magnify,
                FxKind::Mirror,
                FxKind::Spherize,
                FxKind::Twirl,
                FxKind::WarpStabilizer,
                FxKind::WaveWarp
            ])
        );
        assert_eq!(
            folder("비디오 효과", "유틸리티"),
            effects(&[
                FxKind::AutoAlign,
                FxKind::CineonConverter,
                FxKind::Clone,
                FxKind::SimpleText,
                FxKind::Stroke
            ])
        );
        assert!(folder("비디오 효과", "흐림 및 선명").contains(&Entry::Effect(FxKind::FocusBlur)));
        assert!(folder("비디오 효과", "원근").contains(&Entry::Effect(FxKind::Basic3d)));
        // 레거시: 돋보기(레거시), 램프, 소용돌이(레거시).
        let legacy = folder("레거시", "비디오 효과");
        let at = |k: FxKind| legacy.iter().position(|e| *e == Entry::Effect(k)).unwrap();
        assert!(at(FxKind::MagnifyLegacy) < at(FxKind::Ramp) && at(FxKind::Ramp) < at(FxKind::TwirlLegacy));
        // 다른 트랙을 읽는 효과: 그레이디언트 와이프(레거시), 복합 흐림, 트랙 매트 키(영어 이름 순서).
        assert!(at(FxKind::GaussianBlurLegacy) < at(FxKind::GradientWipeLegacy));
        assert!(at(FxKind::GradientWipeLegacy) < at(FxKind::MagnifyLegacy));
        let blur = folder("비디오 효과", "흐림 및 선명");
        assert_eq!(
            blur[..3],
            effects(&[FxKind::BokehBlur, FxKind::ChannelBlur, FxKind::CompoundBlur])
        );
        let keying = folder("비디오 효과", "키잉");
        assert_eq!(
            keying[keying.len() - 2..],
            effects(&[FxKind::TrackMatteKey, FxKind::UltraKey])
        );
    }

    #[test]
    fn animated_presets_sit_in_filmcrafts_folders_and_order() {
        use FxKind::*;
        let tree = tree();
        let video = &tree.iter().find(|(top, _)| *top == "비디오 효과").unwrap().1;
        let folder = |name: &str| video.iter().find(|(n, _)| *n == name).unwrap().1.clone();
        let effects = |kinds: &[FxKind]| kinds.iter().map(|k| Entry::Effect(*k)).collect::<Vec<_>>();
        // 새 폴더 시간(Time)과 조명 및 글로우(Lights & Glows)도 영어 이름 순서다.
        let names: Vec<&str> = video.iter().map(|(name, _)| *name).collect();
        let at = |n: &str| names.iter().position(|x| *x == n).unwrap();
        assert!(
            at("키잉") < at("조명 및 글로우") && at("조명 및 글로우") < at("노이즈 및 그레인"),
            "{names:?}"
        );
        assert!(at("스타일화") < at("시간") && at("시간") < at("변형"), "{names:?}");
        assert_eq!(folder("시간"), effects(&[PosterizeTime]));
        assert_eq!(
            folder("조명 및 글로우"),
            effects(&[
                EchoGlow,
                EdgeGlow,
                Glint,
                LensFlare,
                LightLeaks,
                RgbSplit,
                VolumetricRays,
                WonderGlow
            ])
        );
        assert!(folder("스타일화").contains(&Entry::Effect(StrobeLight)));
        // 변형은 3D 회전, 자동 리프레임, 카메라 흔들림, 확대, 가로 뒤집기, 이동, 오프셋, 축소, 스페이서, 회전, 변형, 세로
        // 뒤집기, 흔들기.
        assert_eq!(
            folder("변형"),
            effects(&[
                Rotate3d,
                AutoReframe,
                CameraShake,
                Grow,
                HorizontalFlip,
                Move,
                Offset,
                Shrink,
                Spacer,
                Spin,
                Transform,
                VerticalFlip,
                Wiggle
            ])
        );
        // 검색은 영어 이름으로도 찾는다(회전은 FilmCraft처럼 한국어 이름이 모션의 회전과 같다).
        assert!(Entry::Effect(Spin).matches("spin") && Entry::Effect(Spin).matches("회전"));
    }
}
