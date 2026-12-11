//! 오디오 트랙 믹서 패널(Shift+6, FilmCraft `crates/ui-egui/src/panels/mixer.rs`의 `track_mixer`).
//!
//! ```text
//!  ☰ ┌──────────┐┌──────────┐┌──────────┐
//!    │ [믹스   ▾]││ [믹스   ▾]││          │ ← 출력 지정(믹스나 서브믹스)
//!    │    ◯     ││    ◯     ││          │ ← 팬 노브(L·R)와 팬 값
//!    │  [ 0.0 ] ││  [ 0.0 ] ││          │
//!    │ [읽기  ▾]││ [읽기  ▾]││ [읽기  ▾]│ ← 자동화 모드
//!    │ [M][S][R]││ [M][S][R]││          │
//!    │dB  ┃     ││dB  ┃     ││dB  ┃     │ ← 페이더(눈금은 타임라인 볼륨 선과 같다)
//!    │15 ─┃     ││15 ─┃     ││15 ─┃     │
//!    │ 0 ─▇     ││ 0 ─▇     ││ 0 ─▇     │
//!    │[ 0.0 ]   ││[ 0.0 ]   ││[ 0.0 ]   │ ← 볼륨 값
//!    │A1        ││A2        ││   믹스   │
//!    └──────────┘└──────────┘└──────────┘
//!   00:00:01:12     [⇤][⇥][▶][●]    00:00:12:00
//! ```
//!
//! - 스트립은 오디오 트랙(A1…), 서브믹스, 믹스. 서브믹스는 M·S만 있고, 이름을 오른쪽 단추로 누르면 지울 수 있다. 너비 98, 간격 100이고, 넘치면 가로로(⇧ 휠도), 높이가 모자라면 세로로 스크롤한다.
//! - 페이더·팬 노브·값 칸을 끄는 동안의 값은 화면에만 잡고 있다가 놓을 때 한 번 바꾼다(트랙 믹서 조정, 작업 내역 한
//!   단계). 재생 중이면 멈추지 않고 지금 자리부터 새 소리로 이어 간다(끄는 동안에는 들리지 않는다). 값을 입력하면 바로
//!   바꾼다. 줄에 트랙 키프레임이 있고 자동화를 읽으면 재생 헤드 자리의 키프레임이 바뀐다.
//! - 페이더: 끌면 눈금을 따라(⌘는 열 배 곱게), 두 번 누르면 0 dB. 팬 노브: 오른쪽·위로 끌면 오른쪽, 두 번 누르면 가운데.
//! - M·S는 타임라인 헤더의 음소거·솔로와 같다. R은 녹음 활성화: 아래 줄의 녹음 단추가 그 트랙에 보이스오버를 녹음한다.
//! - 자동화 모드는 저장만 한다(끔이면 트랙 키프레임을 읽지 않는다). 래치·터치·쓰기의 기록은 아직 없다.
//! - ☰ 메뉴 ▸ 트랙 표시/숨기기…로 스트립을 숨긴다(믹스는 숨기지 않는다, 저장하지 않는다).
//! - 아래 줄은 재생 헤드 타임코드, 시작·끝 표시로 이동, 재생/정지, 녹음(보이스오버, 녹음 중이면 빨간 점), 시퀀스 길이.

use eframe::egui::{self, Align2, Color32, DragValue, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use katarina_core::{AutomationMode, EditCommand, Lane, Sequence, Strip, TrackChange, TrackId};
use katarina_i18n::{t, t_dyn, tf};

use super::{Action, KatarinaApp};
use crate::fader::{RANGE, db_to_pos, pos_to_db};
use crate::icons::{self, Icon};
use crate::menu::Command;
use crate::text::smpte;
use crate::theme;

/// 스트립 너비와 간격.
const STRIP_W: f32 = 98.0;
const STRIP_PITCH: f32 = 100.0;
/// 스트립 왼쪽의 단추 칸.
const GUTTER: f32 = 18.0;
/// 아래 재생 줄.
const FOOTER_H: f32 = 34.0;
/// 페이더 눈금 글.
const SCALE: [f64; 10] = [15.0, 6.0, 0.0, -6.0, -12.0, -20.0, -30.0, -40.0, -60.0, -96.0];
/// 스트립이 쓸 만한 페이더를 갖는 높이: 위 여백 4, 출력 26, 팬 62, 모드 26, M·S·R 24, 페이더 6 + 170, 값과 이름 42.
const NEED: f32 = 4.0 + 26.0 + 62.0 + 26.0 + 24.0 + 6.0 + 170.0 + 42.0;

/// 패널의 보기 상태(저장하지 않는다).
#[derive(Default)]
pub(super) struct MixerUi {
    /// 숨긴 트랙.
    hidden: Vec<TrackId>,
    show_hide: bool,
    /// 끄는 동안 잡고 있는 컨트롤의 값(dB나 팬, 놓을 때 바꾼다).
    held: Option<(Strip, Lane, f64)>,
    hscroll: f32,
    vscroll: f32,
}

/// 줄 이름(A1, 믹스).
fn label(seq: &Sequence, strip: Strip) -> String {
    match strip {
        Strip::Track(id) => seq.track(id).map(|t| t.name.clone()).unwrap_or_default(),
        Strip::Mix => t!("믹스").to_string(),
    }
}

fn set(strip: Strip, lane: Lane, value: f64, at: katarina_core::Tick) -> Action {
    Action::Edit(Box::new(EditCommand::SetStripValue {
        strip,
        lane,
        value: (value * 10.0).round() as i32,
        at,
    }))
}

/// 펼침 상자(FilmCraft `dropdown_text`): 둥근 4, 입력란 바탕, 글 12 pt, 오른쪽에 화살촉.
fn dropdown(ui: &mut Ui, rect: Rect, text: &str, name: &str, id: egui::Id) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
    let p = ui.painter();
    p.rect_filled(rect, 4.0, theme::field_bg());
    let border = if response.hovered() {
        theme::pressed()
    } else {
        theme::field_border()
    };
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, border), StrokeKind::Inside);
    p.with_clip_rect(rect.shrink(1.0)).text(
        pos2(rect.left() + 9.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        theme::ui(12.0),
        theme::text(),
    );
    icons::paint(
        p,
        Rect::from_center_size(pos2(rect.right() - 11.0, rect.center().y), vec2(9.0, 9.0)),
        Icon::ChevronDown,
        theme::text_dim(),
    );
    response
}

/// M·S·R 단추(18×16): 켜면 색으로 채우고 검은 글자, 끄면 테두리와 흐린 글자.
fn letter(ui: &mut Ui, rect: Rect, text: &str, on: bool, color: Color32, name: &str, id: egui::Id) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    let p = ui.painter();
    if on {
        p.rect_filled(rect, 2.0, color);
    } else {
        if response.hovered() {
            p.rect_filled(rect, 2.0, theme::hover());
        }
        p.rect_stroke(rect, 2.0, Stroke::new(1.0, theme::separator()), StrokeKind::Inside);
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        theme::semibold(10.5),
        if on { Color32::BLACK } else { theme::text_dim() },
    );
    response
}

/// 값 칸(끌기·입력). 바꾼 값과, 끄는 중인지, 끌기를 놓았는지.
fn hot_number(
    ui: &mut Ui,
    rect: Rect,
    value: f64,
    speed: f64,
    range: (f64, f64),
    name: &str,
) -> (Option<f64>, bool, bool) {
    let mut v = value;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let response = child.add(
        DragValue::new(&mut v)
            .speed(speed)
            .range(range.0..=range.1)
            .fixed_decimals(1)
            .custom_parser(crate::text::calc)
            // 입력은 Enter나 칸을 나올 때 한 번 바꾼다(작업 내역 한 단계).
            .update_while_editing(false),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name));
    (
        response.changed().then_some(v),
        response.dragged(),
        response.drag_stopped(),
    )
}

impl KatarinaApp {
    /// 컨트롤이 보이는 값: 끄는 중이면 잡은 값, 아니면 재생 헤드 자리에서 들리는 값.
    fn mixer_value(&self, seq: &Sequence, strip: Strip, lane: Lane) -> f64 {
        if let Some((s, l, v)) = self.mixer.held
            && s == strip
            && l == lane
        {
            return v;
        }
        let at = seq.frame_rate().frame_to_tick(self.project.playhead().0);
        seq.strip_value(strip, lane, at).unwrap_or(0.0) / 10.0
    }

    /// 끄는 컨트롤의 값을 잡고, 놓으면 한 번 바꾼다.
    fn hold(&mut self, strip: Strip, lane: Lane, value: f64, released: bool, actions: &mut Vec<Action>) {
        if released {
            let at = self
                .project
                .sequence()
                .map(|s| s.frame_rate().frame_to_tick(self.project.playhead().0))
                .unwrap_or_default();
            actions.push(set(strip, lane, value, at));
            self.mixer.held = None;
        } else {
            self.mixer.held = Some((strip, lane, value));
        }
    }

    /// 트랙 표시/숨기기 창.
    fn show_hide_tracks(&mut self, ctx: &egui::Context, seq: &Sequence) {
        if !self.mixer.show_hide {
            return;
        }
        let mut open = true;
        let mut close = false;
        let hidden = &mut self.mixer.hidden;
        egui::Window::new(t!("트랙 표시/숨기기"))
            .id(egui::Id::unique("mixer-show-hide"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                for track in seq.audio_tracks().iter().chain(seq.submix_tracks()) {
                    // FilmCraft는 "A1  이름"이지만 Katarina의 트랙 이름은 늘 A1, A2…(서브믹스는 그 이름)이다.
                    let mut shown = !hidden.contains(&track.id);
                    if ui.checkbox(&mut shown, &track.name).changed() {
                        if shown {
                            hidden.retain(|h| *h != track.id);
                        } else if !hidden.contains(&track.id) {
                            hidden.push(track.id);
                        }
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button(t!("모두 표시")).clicked() {
                        hidden.clear();
                    }
                    if ui.button(t!("확인")).clicked() {
                        close = true;
                    }
                });
            });
        self.mixer.show_hide = open && !close;
    }
}

/// 오디오 트랙 믹서 패널.
pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0.0, theme::panel_bg());
    let Some(seq) = app.project.sequence().cloned() else {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            t!("(시퀀스 없음)"),
            theme::ui(12.0),
            theme::text_faint(),
        );
        return;
    };
    // 없어진 트랙은 숨긴 목록에서 뺀다.
    app.mixer.hidden.retain(|id| seq.track(*id).is_some());
    let footer = Rect::from_min_max(pos2(rect.left(), rect.bottom() - FOOTER_H), rect.max);
    let body = Rect::from_min_max(pos2(rect.left(), rect.top() + 2.0), pos2(rect.right(), footer.top()));

    // 패널 메뉴(☰): 트랙 표시/숨기기….
    let menu = Rect::from_min_size(pos2(body.left() + 2.0, body.top() + 26.0), vec2(14.0, 18.0));
    let response = ui
        .interact(menu, egui::Id::unique("mixer-menu"), Sense::click())
        .on_hover_text(t!("오디오 트랙 믹서 메뉴"));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("오디오 트랙 믹서 메뉴")));
    let color = if response.hovered() {
        theme::tab_text_active()
    } else {
        theme::text_dim()
    };
    icons::paint(ui.painter(), menu.shrink(2.0), Icon::Hamburger, color);
    egui::Popup::menu(&response).show(|ui| {
        theme::menu_style(ui.style_mut());
        if ui.button(t!("트랙 표시/숨기기…")).clicked() {
            app.mixer.show_hide = true;
            ui.close();
        }
    });
    app.show_hide_tracks(ui.ctx(), &seq);

    let strips: Vec<Strip> = seq
        .audio_tracks()
        .iter()
        .chain(seq.submix_tracks())
        .filter(|t| !app.mixer.hidden.contains(&t.id))
        .map(|t| Strip::Track(t.id))
        .chain([Strip::Mix])
        .collect();
    let x0 = body.left() + GUTTER;
    // 가로 스크롤(휠의 가로, ⇧+휠).
    let total = strips.len() as f32 * STRIP_PITCH;
    let avail = body.right() - x0 - 2.0;
    let max_h = (total - avail).max(0.0);
    let pointer_in = ui.rect_contains_pointer(body);
    if pointer_in {
        let d = ui.input(|i| i.smooth_scroll_delta);
        let shift = ui.input(|i| i.modifiers.shift);
        app.mixer.hscroll -= d.x + if shift { d.y } else { 0.0 };
    }
    app.mixer.hscroll = app.mixer.hscroll.clamp(0.0, max_h);
    let bar_h = if max_h > 0.0 { 12.0 } else { 0.0 };
    if max_h > 0.0 {
        let bar = Rect::from_min_max(
            pos2(x0, body.bottom() - 10.0),
            pos2(body.right() - 4.0, body.bottom() - 2.0),
        );
        ui.painter().rect_filled(bar, 4.0, theme::field_bg());
        let kw = (bar.width() * avail / total).max(20.0);
        let kx = bar.left() + (bar.width() - kw) * app.mixer.hscroll / max_h;
        let knob = Rect::from_min_size(pos2(kx, bar.top()), vec2(kw, bar.height()));
        let r = ui.interact(knob, egui::Id::unique("mixer-hscroll"), Sense::drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ScrollBar, true, t!("스트립 가로 스크롤")));
        ui.painter().rect_filled(
            knob,
            4.0,
            if r.dragged() {
                theme::accent()
            } else {
                theme::fader_knob()
            },
        );
        if r.dragged() {
            app.mixer.hscroll = (app.mixer.hscroll + r.drag_delta().x * total / bar.width()).clamp(0.0, max_h);
        }
    }
    // 세로 스크롤: 스트립은 컨트롤과 쓸 만한 페이더보다 낮아지지 않는다.
    let clip = Rect::from_min_max(pos2(x0, body.top()), pos2(body.right() - 8.0, body.bottom() - bar_h));
    let max_v = (NEED - (clip.height() - 4.0)).max(0.0);
    if pointer_in && !ui.input(|i| i.modifiers.shift) {
        app.mixer.vscroll -= ui.input(|i| i.smooth_scroll_delta.y);
    }
    app.mixer.vscroll = app.mixer.vscroll.clamp(0.0, max_v);
    if max_v > 0.0 {
        let bar = Rect::from_min_max(
            pos2(body.right() - 7.0, clip.top() + 2.0),
            pos2(body.right() - 2.0, clip.bottom() - 2.0),
        );
        ui.painter().rect_filled(bar, 3.0, theme::field_bg());
        let kh = (bar.height() * clip.height() / (NEED + 4.0)).max(20.0);
        let ky = bar.top() + (bar.height() - kh) * app.mixer.vscroll / max_v;
        let knob = Rect::from_min_size(pos2(bar.left(), ky), vec2(bar.width(), kh));
        let r = ui.interact(knob, egui::Id::unique("mixer-vscroll"), Sense::drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ScrollBar, true, t!("스트립 세로 스크롤")));
        ui.painter().rect_filled(
            knob,
            3.0,
            if r.dragged() {
                theme::accent()
            } else {
                theme::fader_knob()
            },
        );
        if r.dragged() {
            app.mixer.vscroll = (app.mixer.vscroll + r.drag_delta().y * (NEED + 4.0) / bar.height()).clamp(0.0, max_v);
        }
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(clip).id_salt("mixer-strips"));
    child.set_clip_rect(clip.intersect(ui.clip_rect()));
    for (i, strip) in strips.iter().enumerate() {
        let x = x0 + i as f32 * STRIP_PITCH - app.mixer.hscroll;
        if x + STRIP_W < clip.left() || x > clip.right() {
            continue;
        }
        let rect = Rect::from_min_size(
            pos2(x, clip.top() + 2.0 - app.mixer.vscroll),
            vec2(STRIP_W, (clip.height() - 4.0).max(NEED)),
        );
        strip_ui(app, &mut child, &seq, *strip, rect, actions);
    }
    transport(app, ui, &seq, footer, actions);
}

/// 스트립 하나.
fn strip_ui(app: &mut KatarinaApp, ui: &mut Ui, seq: &Sequence, strip: Strip, sr: Rect, actions: &mut Vec<Action>) {
    let track = match strip {
        Strip::Track(id) => seq.track(id).cloned(),
        Strip::Mix => None,
    };
    let name = label(seq, strip);
    let id = |what: &str| egui::Id::unique(("mixer", format!("{strip:?}"), what));
    ui.painter().rect_filled(sr, 3.0, theme::control_surface());
    ui.painter().line_segment(
        [pos2(sr.right() + 1.0, sr.top()), pos2(sr.right() + 1.0, sr.bottom())],
        Stroke::new(1.0, theme::separator()),
    );
    let (x, w) = (sr.left(), sr.width());
    let mut y = sr.top() + 4.0;
    let submix = track
        .as_ref()
        .filter(|t| seq.submix_tracks().iter().any(|s| s.id == t.id));

    // 출력 지정: 믹스나 서브믹스(서브믹스는 그 뒤의 서브믹스로만, FilmCraft와 같다).
    if let Some(t) = &track {
        let output = t.output.and_then(|o| seq.track(o));
        let or = Rect::from_min_size(pos2(x + 4.0, y), vec2(w - 8.0, 20.0));
        let shown = output.map_or(t!("믹스"), |o| o.name.as_str());
        let response = dropdown(ui, or, shown, &tf!("{name} 출력 지정", name), id("output"));
        let me = seq.submix_tracks().iter().position(|s| s.id == t.id);
        egui::Popup::menu(&response).show(|ui| {
            theme::menu_style(ui.style_mut());
            let pick = |output: Option<TrackId>| Action::Edit(Box::new(EditCommand::SetOutput { track: t.id, output }));
            if ui.selectable_label(t.output.is_none(), t!("믹스")).clicked() {
                actions.push(pick(None));
            }
            for (i, target) in seq.submix_tracks().iter().enumerate() {
                if me.is_some_and(|m| i <= m) {
                    continue;
                }
                if ui.selectable_label(t.output == Some(target.id), &target.name).clicked() {
                    actions.push(pick(Some(target.id)));
                }
            }
        });
    }
    y += 26.0;

    // 팬 노브(믹스는 빈 칸).
    if track.is_some() {
        pan_knob(app, ui, seq, strip, &name, sr, y, actions);
    }
    y += 62.0;

    // 자동화 모드.
    let mode = match &track {
        Some(t) => t.automation,
        None => seq.mix().automation,
    };
    let mr = Rect::from_min_size(pos2(x + 4.0, y), vec2(w - 8.0, 20.0));
    let response = dropdown(ui, mr, t_dyn(mode.name()), &tf!("{name} 자동화 모드", name), id("mode"));
    egui::Popup::menu(&response).show(|ui| {
        theme::menu_style(ui.style_mut());
        for m in AutomationMode::ALL {
            if ui.selectable_label(m == mode, t_dyn(m.name())).clicked() {
                actions.push(Action::Edit(Box::new(EditCommand::SetAutomation { strip, mode: m })));
            }
        }
    });
    y += 26.0;

    // M·S·R.
    if let Some(t) = &track {
        let at = seq.frame_rate().frame_to_tick(app.project.playhead().0);
        let muted = t.lane_value(Lane::Mute, at) >= 0.5;
        let bw = 18.0;
        let bx = sr.center().x - bw * 1.5 - 6.0;
        let b = |i: f32| Rect::from_min_size(pos2(bx + i * (bw + 6.0), y), vec2(bw, 16.0));
        let change = |change: TrackChange| Action::Edit(Box::new(EditCommand::Track { track: t.id, change }));
        // 서브믹스는 M·S만 있다(가운데로).
        let b = |i: f32| if submix.is_some() { b(i + 0.5) } else { b(i) };
        if letter(
            ui,
            b(0.0),
            "M",
            muted,
            theme::MUTE_ON,
            &tf!("{name} 트랙 음소거", name),
            id("M"),
        )
        .clicked()
        {
            actions.push(change(TrackChange::Mute(!t.muted)));
        }
        if letter(
            ui,
            b(1.0),
            "S",
            t.solo,
            theme::SOLO_ON,
            &tf!("{name} 트랙 솔로", name),
            id("S"),
        )
        .clicked()
        {
            actions.push(change(TrackChange::Solo(!t.solo)));
        }
        if submix.is_none()
            && letter(
                ui,
                b(2.0),
                "R",
                t.record_arm,
                theme::RECORD,
                &tf!("{name} 녹음 활성화", name),
                id("R"),
            )
            .on_hover_text(t!("트랙 녹음 활성화"))
            .clicked()
        {
            actions.push(change(TrackChange::RecordArm(!t.record_arm)));
        }
    }
    y += 24.0;

    // 페이더와 눈금.
    let (name_h, value_h) = (20.0, 18.0);
    let area = Rect::from_min_max(pos2(x, y + 6.0), pos2(sr.right(), sr.bottom() - name_h - value_h - 4.0));
    if area.height() > 40.0 {
        fader(app, ui, seq, strip, &name, area, actions);
        // 볼륨 값(−∞는 −96.0으로 보인다, FilmCraft와 같다).
        let vol = app.mixer_value(seq, strip, Lane::Volume).max(RANGE.0);
        let vr = Rect::from_min_size(pos2(x + 4.0, sr.bottom() - name_h - value_h), vec2(56.0, value_h));
        let (changed, dragging, stopped) = hot_number(ui, vr, vol, 0.1, RANGE, &tf!("{name} 볼륨", name));
        match changed {
            Some(v) if dragging => app.hold(strip, Lane::Volume, v, false, actions),
            Some(v) => app.hold(strip, Lane::Volume, v, true, actions),
            None if stopped && app.mixer.held.is_some_and(|(s, l, _)| s == strip && l == Lane::Volume) => {
                app.hold(strip, Lane::Volume, vol, true, actions)
            }
            None => {}
        }
    }

    // 이름 줄.
    let nr = Rect::from_min_max(pos2(x, sr.bottom() - name_h), sr.max);
    ui.painter().line_segment(
        [pos2(nr.left() + 4.0, nr.top()), pos2(nr.right() - 4.0, nr.top())],
        Stroke::new(1.0, theme::separator()),
    );
    let p = ui.painter().with_clip_rect(nr.intersect(ui.clip_rect()));
    match strip {
        Strip::Mix => {
            p.text(
                nr.center(),
                Align2::CENTER_CENTER,
                t!("믹스"),
                theme::ui(12.0),
                theme::text(),
            );
        }
        Strip::Track(_) => {
            p.text(
                pos2(nr.left() + 6.0, nr.center().y),
                Align2::LEFT_CENTER,
                &name,
                theme::ui(12.0),
                theme::text(),
            );
        }
    }
    // 서브믹스 이름을 오른쪽 단추로 누르면 지운다.
    if let Some(t) = submix {
        let response = ui.interact(nr, id("name"), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tf!("{name} 서브믹스", name)));
        response.context_menu(|ui| {
            theme::menu_style(ui.style_mut());
            if ui.button(t!("서브믹스 트랙 삭제")).clicked() {
                actions.push(Action::Edit(Box::new(EditCommand::DeleteSubmix { track: t.id })));
                ui.close();
            }
        });
    }
}

/// 페이더: 홈, 손잡이, dB 눈금.
fn fader(
    app: &mut KatarinaApp,
    ui: &mut Ui,
    seq: &Sequence,
    strip: Strip,
    name: &str,
    area: Rect,
    actions: &mut Vec<Action>,
) {
    let x = area.left();
    let track = Rect::from_min_max(pos2(x + 33.0, area.top() + 8.0), pos2(x + 37.0, area.bottom() - 8.0));
    let ypos = |db: f64| track.bottom() - db_to_pos(db) as f32 * track.height();
    let tall = track.height() > 150.0;
    let p = ui.painter();
    p.text(
        pos2(x + 26.0, area.top() - 2.0),
        Align2::RIGHT_CENTER,
        "dB",
        theme::ui(9.0),
        theme::text_dim(),
    );
    for d in SCALE
        .iter()
        .copied()
        .filter(|d| tall || [15.0, 0.0, -12.0, -30.0, -96.0].contains(d))
    {
        let yy = ypos(d);
        let text = if d <= RANGE.0 {
            "-∞".to_string()
        } else {
            format!("{}", d as i32)
        };
        p.text(
            pos2(x + 26.0, yy),
            Align2::RIGHT_CENTER,
            text,
            theme::ui(9.0),
            theme::text_dim(),
        );
        p.line_segment(
            [pos2(x + 28.0, yy), pos2(x + 31.0, yy)],
            Stroke::new(1.0, theme::text_faint()),
        );
    }
    p.rect_filled(track, 2.0, theme::control_well());
    p.rect_stroke(
        track,
        2.0,
        Stroke::new(1.0, theme::control_border()),
        StrokeKind::Inside,
    );
    let vol = app.mixer_value(seq, strip, Lane::Volume);
    let cy = ypos(vol);
    let cap = Rect::from_center_size(pos2(track.center().x, cy), vec2(18.0, 26.0));
    let response = ui
        .interact(
            cap.expand(3.0),
            egui::Id::unique(("mixer-fader", format!("{strip:?}"))),
            Sense::click_and_drag(),
        )
        .on_hover_text(t!("볼륨(드래그, 더블클릭: 0 dB)"));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, tf!("{name} 볼륨 페이더", name)));
    let held = app.mixer.held.is_some_and(|(s, l, _)| s == strip && l == Lane::Volume);
    let color = if response.dragged() || held {
        theme::accent()
    } else {
        theme::control_handle()
    };
    let p = ui.painter();
    p.rect_filled(cap, 3.0, theme::control_handle_bg());
    p.rect_stroke(cap, 3.0, Stroke::new(2.0, color), StrokeKind::Inside);
    p.line_segment(
        [pos2(cap.left() + 5.0, cy), pos2(cap.right() - 5.0, cy)],
        Stroke::new(2.0, color),
    );
    if response.dragged() {
        let dy = response.drag_delta().y;
        let fine = if ui.input(|i| i.modifiers.command) { 0.1 } else { 1.0 };
        let next = pos_to_db(db_to_pos(vol) - f64::from(dy * fine / track.height()));
        app.hold(strip, Lane::Volume, next, false, actions);
    }
    if response.drag_stopped() && held {
        app.hold(strip, Lane::Volume, vol, true, actions);
    }
    if response.double_clicked() {
        app.mixer.held = None;
        app.hold(strip, Lane::Volume, 0.0, true, actions);
    }
}

/// 팬 노브와 팬 값(트랙만).
#[allow(clippy::too_many_arguments)]
fn pan_knob(
    app: &mut KatarinaApp,
    ui: &mut Ui,
    seq: &Sequence,
    strip: Strip,
    name: &str,
    sr: Rect,
    y: f32,
    actions: &mut Vec<Action>,
) {
    let pan = app.mixer_value(seq, strip, Lane::Pan);
    let kc = pos2(sr.center().x, y + 20.0);
    let kr = Rect::from_center_size(kc, vec2(38.0, 38.0));
    let response = ui
        .interact(
            kr,
            egui::Id::unique(("mixer-pan", format!("{strip:?}"))),
            Sense::click_and_drag(),
        )
        .on_hover_text(t!("팬/밸런스(드래그, 더블클릭: 중앙)"));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, tf!("{name} 팬 노브", name)));
    let ring = if response.hovered() || response.dragged() {
        theme::tab_text_active()
    } else {
        theme::control_handle_dim()
    };
    let p = ui.painter();
    p.circle_stroke(kc, 16.0, Stroke::new(2.0, ring));
    let angle = (pan / 100.0) as f32 * 135f32.to_radians();
    p.line_segment(
        [kc, kc + vec2(angle.sin(), -angle.cos()) * 14.0],
        Stroke::new(2.0, ring),
    );
    for (dx, text) in [(-22.0, "L"), (22.0, "R")] {
        p.text(
            pos2(kc.x + dx, kc.y + 17.0),
            Align2::CENTER_CENTER,
            text,
            theme::ui(11.0),
            theme::timecode_color(),
        );
    }
    if response.dragged() {
        let d = response.drag_delta();
        let next = (pan + f64::from(d.x - d.y)).clamp(-100.0, 100.0);
        app.hold(strip, Lane::Pan, next, false, actions);
    }
    let held = app.mixer.held.is_some_and(|(s, l, _)| s == strip && l == Lane::Pan);
    if response.drag_stopped() && held {
        app.hold(strip, Lane::Pan, pan, true, actions);
    }
    if response.double_clicked() {
        app.mixer.held = None;
        app.hold(strip, Lane::Pan, 0.0, true, actions);
    }
    let vr = Rect::from_center_size(pos2(kc.x, y + 48.0), vec2(56.0, 16.0));
    let (changed, dragging, stopped) = hot_number(ui, vr, pan, 1.0, (-100.0, 100.0), &tf!("{name} 팬", name));
    match changed {
        Some(v) if dragging => app.hold(strip, Lane::Pan, v, false, actions),
        Some(v) => app.hold(strip, Lane::Pan, v, true, actions),
        None if stopped && held => app.hold(strip, Lane::Pan, pan, true, actions),
        None => {}
    }
}

/// 아래 재생 줄: 타임코드, 시작·끝 표시로 이동, 재생/정지, 녹음, 시퀀스 길이.
fn transport(app: &KatarinaApp, ui: &mut Ui, seq: &Sequence, row: Rect, actions: &mut Vec<Action>) {
    let p = ui.painter();
    p.line_segment(
        [pos2(row.left(), row.top() + 0.5), pos2(row.right(), row.top() + 0.5)],
        Stroke::new(1.0, theme::separator()),
    );
    let rate = seq.frame_rate();
    p.text(
        pos2(row.left() + 12.0, row.center().y),
        Align2::LEFT_CENTER,
        smpte(app.project.playhead().0, rate),
        theme::mono(13.0),
        theme::timecode_color(),
    );
    p.text(
        pos2(row.right() - 12.0, row.center().y),
        Align2::RIGHT_CENTER,
        smpte(seq.duration(), rate),
        theme::mono(12.0),
        theme::text_dim(),
    );
    let playing = app.playing();
    let buttons = [
        (Icon::GoToIn, Command::GoToIn, t!("시작 표시(In)로 이동")),
        (Icon::GoToOut, Command::GoToOut, t!("끝 표시(Out)로 이동")),
        (
            if playing { Icon::Pause } else { Icon::Play },
            Command::PlayStop,
            t!("재생/정지 전환(Space)"),
        ),
        (
            Icon::Mic,
            Command::VoiceOverRecord,
            t!("녹음(녹음 활성 트랙에 내레이션)"),
        ),
    ];
    let bw = 30.0;
    let mut x = row.center().x - bw * buttons.len() as f32 / 2.0;
    for (icon, command, tip) in buttons {
        let r = Rect::from_min_size(pos2(x, row.top() + 4.0), vec2(bw - 2.0, 26.0));
        let response = ui
            .interact(r, egui::Id::unique(("mixer-transport", tip)), Sense::click())
            .on_hover_text(tip);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
        if response.hovered() {
            ui.painter().rect_filled(r, 4.0, theme::hover());
        }
        let color = if response.hovered() {
            theme::tab_text_active()
        } else {
            theme::text_dim()
        };
        if command == Command::VoiceOverRecord {
            // 녹음 단추는 빨간 점(녹음 중이면 밝게, FilmCraft와 같다).
            let on = app.voice_over_track().is_some();
            ui.painter().circle_filled(
                r.center(),
                6.0,
                if on {
                    theme::RECORD
                } else {
                    theme::RECORD.gamma_multiply(0.55)
                },
            );
        } else {
            icons::paint(
                ui.painter(),
                Rect::from_center_size(r.center(), vec2(14.0, 14.0)),
                icon,
                color,
            );
        }
        if response.clicked() {
            actions.push(Action::Command(command));
        }
        x += bw;
    }
}
