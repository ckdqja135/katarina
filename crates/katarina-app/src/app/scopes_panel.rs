//! 비디오 스코프 패널(FilmCraft `crates/ui-egui/src/panels/scopes.rs`와 같다): 프로그램 모니터에 보이는 장의
//! 파형, 퍼레이드, 히스토그램, 벡터스코프. 계산은 [`crate::scopes`]가 한다.
//!
//! 오른쪽 클릭이나 아래 줄의 ≡ 메뉴로 보일 스코프, 사전 설정, 유형, 색 공간, 밝기, 눈금, 신호 제한을 고른다.
//! 아래 줄에는 색 공간 이름, 눈금(8비트·부동), 신호 제한이 있다. 처음에는 퍼레이드(RGB)만 보인다.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, Rect, Sense, Stroke, TextureOptions, Ui, pos2, vec2};
use katarina_i18n::{t, t_dyn, tf};
use katarina_media::VideoFrame;

use super::KatarinaApp;
use crate::scopes::{self as sc, ParadeType, ScopeKind, ScopesState, Targets};
use crate::theme;

const GRATICULE: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
const LABEL: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
const TITLE: Color32 = Color32::from_gray(110);
/// 아래 줄의 높이.
const FOOTER_H: f32 = 28.0;

/// 그린 스코프 그림(종류마다 하나): 무엇으로 그렸는지와 텍스처.
pub(super) type ScopeTextures = Vec<(ScopeKind, u64, egui::TextureHandle)>;

pub(super) fn show(app: &mut KatarinaApp, ui: &mut Ui) {
    let rect = ui.max_rect();
    let footer = Rect::from_min_max(pos2(rect.left(), rect.bottom() - FOOTER_H), rect.max);
    let area = Rect::from_min_max(rect.min, pos2(rect.right(), footer.top()));
    ui.painter().rect_filled(area, 0.0, Color32::BLACK);
    let response = ui.interact(area, egui::Id::unique("video-scopes"), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, t!("비디오 스코프")));
    response.context_menu(|ui| {
        theme::menu_style(ui.style_mut());
        settings_menu(&mut app.scopes, ui);
    });
    let frame = app.shown.clone();
    let shown = app.scopes.shown.clone();
    let cells = sc::layout(area, shown.len());
    if shown.len() > 1 {
        for cell in &cells {
            ui.painter().rect_stroke(
                *cell,
                0.0,
                Stroke::new(1.0, Color32::from_gray(40)),
                egui::StrokeKind::Inside,
            );
        }
    }
    let mut signal = None;
    for (cell, kind) in cells.into_iter().zip(shown) {
        draw_one(app, ui, cell, kind, frame.as_ref(), &mut signal);
    }
    // 그리지 않는 스코프의 텍스처는 놓는다.
    let shown = &app.scopes.shown;
    app.scope_textures.retain(|(k, _, _)| shown.contains(k));
    footer_row(app, ui, footer);
}

fn hash_of(value: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// 스코프 하나의 그림(같은 장·설정·크기면 다시 계산하지 않는다).
fn texture(
    app: &mut KatarinaApp,
    ctx: &egui::Context,
    kind: ScopeKind,
    rows: usize,
    frame: Option<&Arc<VideoFrame>>,
    signal: &mut Option<sc::Signal>,
) -> Option<egui::TextureId> {
    let frame = frame?;
    let key = hash_of((Arc::as_ptr(frame) as usize, frame.seq_frame.0, &app.scopes, rows));
    if let Some((_, k, texture)) = app.scope_textures.iter().find(|(k, _, _)| *k == kind)
        && *k == key
    {
        return Some(texture.id());
    }
    let signal = signal.get_or_insert_with(|| sc::signal(&frame.rgba, frame.width as usize, frame.height as usize));
    let st = &app.scopes;
    let gain = st.brightness.gain();
    let (w, h, px) = match kind {
        ScopeKind::Waveform => {
            let w = sc::waveform(signal, st.waveform_type, st.color_space, st.clamp, rows);
            let layers: Vec<(&sc::Grid, [f32; 3])> = w
                .traces
                .iter()
                .map(|grid| (grid, sc::trace_color(grid.name, Some(st.waveform_type))))
                .collect();
            sc::paint_grids(&layers, w.per_column, gain)
        }
        ScopeKind::Parade => sc::paint_parade(
            &sc::parade(signal, st.parade_type, st.color_space, st.clamp, rows),
            gain,
        ),
        ScopeKind::Histogram => sc::paint_histogram(&sc::histogram(signal), gain),
        ScopeKind::VectorscopeYuv | ScopeKind::VectorscopeHls => sc::paint_vectorscope(
            &sc::vectorscope(signal, kind == ScopeKind::VectorscopeHls, st.color_space, st.clamp),
            gain,
        ),
    };
    if w == 0 || h == 0 {
        return None;
    }
    let image = egui::ColorImage::from_rgba_premultiplied([w, h], &px);
    match app.scope_textures.iter_mut().find(|(k, _, _)| *k == kind) {
        Some((_, k, texture)) => {
            texture.set(image, TextureOptions::LINEAR);
            *k = key;
            Some(texture.id())
        }
        None => {
            let texture = ctx.load_texture(format!("scope-{kind:?}"), image, TextureOptions::LINEAR);
            let id = texture.id();
            app.scope_textures.push((kind, key, texture));
            Some(id)
        }
    }
}

fn draw_one(
    app: &mut KatarinaApp,
    ui: &mut Ui,
    cell: Rect,
    kind: ScopeKind,
    frame: Option<&Arc<VideoFrame>>,
    signal: &mut Option<sc::Signal>,
) {
    let ctx = ui.ctx().clone();
    let rows = ((cell.height() - 20.0) * ctx.pixels_per_point()).clamp(64.0, 256.0) as usize;
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    match kind {
        ScopeKind::Waveform | ScopeKind::Parade | ScopeKind::Histogram => {
            let plot = Rect::from_min_max(cell.min + vec2(34.0, 10.0), cell.max - vec2(34.0, 10.0));
            if plot.width() < 8.0 || plot.height() < 8.0 {
                return;
            }
            let range = if kind == ScopeKind::Histogram {
                (0.0, 1.0)
            } else {
                sc::range(app.scopes.clamp)
            };
            level_graticule(ui, plot, &app.scopes, range);
            if let Some(id) = texture(app, &ctx, kind, rows, frame, signal) {
                ui.painter().image(id, plot, uv, Color32::WHITE);
            }
            let st = &app.scopes;
            if kind == ScopeKind::Parade {
                let n = if st.parade_type == ParadeType::RgbWhite { 4 } else { 3 };
                for i in 1..n {
                    let x = plot.left() + plot.width() * i as f32 / n as f32;
                    ui.painter()
                        .vline(x, plot.y_range(), Stroke::new(1.0, Color32::from_gray(40)));
                }
            }
            let title = match kind {
                ScopeKind::Parade => tf!("퍼레이드({kind})", kind = st.parade_type.label()),
                ScopeKind::Waveform => tf!("파형({kind})", kind = st.waveform_type.label()),
                _ => kind.label().to_string(),
            };
            ui.painter().text(
                plot.left_top() + vec2(4.0, 2.0),
                Align2::LEFT_TOP,
                title,
                theme::ui(9.0),
                TITLE,
            );
        }
        ScopeKind::VectorscopeYuv | ScopeKind::VectorscopeHls => {
            let side = (cell.width().min(cell.height()) - 16.0).max(8.0);
            let square = Rect::from_center_size(cell.center(), vec2(side, side));
            vector_graticule(ui, square, &app.scopes, kind == ScopeKind::VectorscopeHls);
            if let Some(id) = texture(app, &ctx, kind, rows, frame, signal) {
                ui.painter().image(id, square, uv, Color32::WHITE);
            }
            ui.painter().text(
                cell.left_top() + vec2(6.0, 4.0),
                Align2::LEFT_TOP,
                kind.label(),
                theme::ui(9.0),
                TITLE,
            );
        }
    }
}

/// 값 눈금(가로줄)과 양옆의 숫자: 왼쪽은 0–100, 오른쪽은 8비트(0–255)나 부동(0.0–1.0).
fn level_graticule(ui: &Ui, plot: Rect, st: &ScopesState, (lo, hi): (f32, f32)) {
    let painter = ui.painter();
    let y_of = |v: f32| plot.bottom() - (v - lo) / (hi - lo) * plot.height();
    for i in 0..=10 {
        let v = i as f32 / 10.0;
        let y = y_of(v);
        painter.hline(plot.x_range(), y, Stroke::new(1.0, GRATICULE));
        painter.text(
            pos2(plot.left() - 4.0, y),
            Align2::RIGHT_CENTER,
            format!("{}", i * 10),
            theme::ui(10.0),
            LABEL,
        );
        let right = match st.scale {
            sc::Scale::Float => format!("{v:.1}"),
            sc::Scale::Bits8 => format!("{}", (v * 255.0).round() as i32),
        };
        painter.text(
            pos2(plot.right() + 4.0, y),
            Align2::LEFT_CENTER,
            right,
            theme::ui(10.0),
            LABEL,
        );
    }
}

/// 벡터스코프의 원, 축, 10° 눈금, 색 막대 표적(YUV)이나 색조 이름(HLS), 피부색 선.
fn vector_graticule(ui: &Ui, square: Rect, st: &ScopesState, hls: bool) {
    let painter = ui.painter();
    let c = square.center();
    let scale = square.width() / 2.0 / sc::VECTOR_EXTENT;
    let at = |cb: f32, cr: f32| pos2(c.x + cb * scale, c.y - cr * scale);
    let ring = 0.5 * scale;
    painter.circle_stroke(c, ring, Stroke::new(1.0, Color32::from_gray(64)));
    painter.circle_stroke(c, ring * 0.5, Stroke::new(1.0, GRATICULE));
    painter.hline(c.x - ring..=c.x + ring, c.y, Stroke::new(1.0, GRATICULE));
    painter.vline(c.x, c.y - ring..=c.y + ring, Stroke::new(1.0, GRATICULE));
    for d in (0..360).step_by(10) {
        let a = (d as f32).to_radians();
        let (x, y) = (a.cos(), a.sin());
        let inner = if d % 30 == 0 { 0.94 } else { 0.97 };
        painter.line_segment(
            [
                pos2(c.x + x * ring * inner, c.y - y * ring * inner),
                pos2(c.x + x * ring, c.y - y * ring),
            ],
            Stroke::new(1.0, Color32::from_gray(64)),
        );
    }
    if hls {
        for (name, cb, cr) in sc::hls_targets(st.color_space) {
            painter.text(
                at(cb * 1.12, cr * 1.12),
                Align2::CENTER_CENTER,
                name,
                theme::ui(10.0),
                LABEL,
            );
        }
        return;
    }
    let a = sc::SKIN_TONE_DEG.to_radians();
    painter.line_segment(
        [c, pos2(c.x + a.cos() * ring, c.y - a.sin() * ring)],
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(220, 170, 120, 110)),
    );
    for (amplitude, strong) in [
        (0.75, st.targets == Targets::Percent75),
        (1.0, st.targets == Targets::Percent100),
    ] {
        for (name, rgb, cb, cr) in sc::targets(st.color_space, amplitude) {
            let p = at(cb, cr);
            let tone = |v: f32| (v / amplitude * 200.0) as u8 + 40;
            let color = Color32::from_rgb(tone(rgb[0]), tone(rgb[1]), tone(rgb[2]));
            let (size, color) = if strong {
                (9.0, color)
            } else {
                (5.0, color.gamma_multiply(0.45))
            };
            painter.rect_stroke(
                Rect::from_center_size(p, vec2(size, size)),
                0.0,
                Stroke::new(1.0, color),
                egui::StrokeKind::Middle,
            );
            if strong {
                let off = vec2(cb, -cr).normalized() * 12.0;
                painter.text(p + off, Align2::CENTER_CENTER, name, theme::ui(10.0), color);
            }
        }
    }
}

/// 아래 줄: 왼쪽에 색 공간, 오른쪽에 ≡ 메뉴, 신호 제한, 눈금.
fn footer_row(app: &mut KatarinaApp, ui: &mut Ui, footer: Rect) {
    ui.painter().rect_filled(footer, 0.0, theme::panel_bg());
    let st = &mut app.scopes;
    let space = match st.color_space {
        sc::ColorSpace::Auto => "Rec. 709".to_string(),
        s => s.label().to_string(),
    };
    ui.painter().text(
        pos2(footer.left() + 8.0, footer.center().y),
        Align2::LEFT_CENTER,
        space,
        theme::ui(12.0),
        theme::text(),
    );
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(footer.shrink2(vec2(8.0, 3.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    let menu = row.menu_button("≡", |ui| {
        theme::menu_style(ui.style_mut());
        settings_menu(st, ui);
    });
    menu.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t!("스코프 설정")));
    let mut clamp = st.clamp;
    if row.checkbox(&mut clamp, t!("신호 제한")).changed() {
        st.clamp = clamp;
        st.preset = "";
    }
    let mut scale = st.scale;
    let combo = egui::ComboBox::from_id_salt("scopes-scale")
        .selected_text(scale.label())
        .show_ui(&mut row, |ui| {
            for s in sc::Scale::ALL {
                ui.selectable_value(&mut scale, s, s.label());
            }
        });
    combo
        .response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, t!("신호 배율")));
    if scale != st.scale {
        st.scale = scale;
        st.preset = "";
    }
}

/// 하위 메뉴 하나: 값들 가운데 하나를 고른다. 바뀌었으면 `true`.
fn pick<T: Copy + PartialEq>(
    ui: &mut Ui,
    title: &str,
    all: &[T],
    current: &mut T,
    label: fn(T) -> &'static str,
) -> bool {
    let mut changed = false;
    ui.menu_button(title, |ui| {
        theme::menu_style(ui.style_mut());
        for &value in all {
            if ui.selectable_label(*current == value, label(value)).clicked() {
                changed = *current != value;
                *current = value;
                ui.close();
            }
        }
    });
    changed
}

/// 스코프 설정 메뉴(오른쪽 클릭과 ≡).
fn settings_menu(st: &mut ScopesState, ui: &mut Ui) {
    ui.menu_button(t!("사전 설정"), |ui| {
        theme::menu_style(ui.style_mut());
        for preset in &sc::PRESETS {
            if ui.selectable_label(st.preset == preset.0, t_dyn(preset.0)).clicked() {
                st.apply_preset(preset);
                ui.close();
            }
        }
    });
    ui.separator();
    for kind in ScopeKind::ALL {
        let label = match kind {
            ScopeKind::Parade => tf!("퍼레이드({kind})", kind = st.parade_type.label()),
            ScopeKind::Waveform => tf!("파형({kind})", kind = st.waveform_type.label()),
            k => k.label().to_string(),
        };
        if ui.selectable_label(st.shown.contains(&kind), label).clicked() {
            let on = !st.shown.contains(&kind);
            let shown = st.shown.clone();
            st.shown = ScopeKind::ALL
                .into_iter()
                .filter(|k| if *k == kind { on } else { shown.contains(k) })
                .collect();
            st.preset = "";
            ui.close();
        }
    }
    ui.separator();
    let mut layout = false;
    layout |= pick(
        ui,
        t!("퍼레이드 유형"),
        &ParadeType::ALL,
        &mut st.parade_type,
        ParadeType::label,
    );
    layout |= pick(
        ui,
        t!("파형 유형"),
        &sc::WaveformType::ALL,
        &mut st.waveform_type,
        sc::WaveformType::label,
    );
    pick(
        ui,
        t!("벡터스코프 표적"),
        &Targets::ALL,
        &mut st.targets,
        Targets::label,
    );
    pick(
        ui,
        t!("색 공간"),
        &sc::ColorSpace::ALL,
        &mut st.color_space,
        sc::ColorSpace::label,
    );
    pick(
        ui,
        t!("밝기"),
        &sc::Brightness::ALL,
        &mut st.brightness,
        sc::Brightness::label,
    );
    layout |= pick(ui, t!("신호 배율"), &sc::Scale::ALL, &mut st.scale, sc::Scale::label);
    if ui.selectable_label(st.clamp, t!("신호 제한")).clicked() {
        st.clamp = !st.clamp;
        layout = true;
        ui.close();
    }
    // 색 공간, 밝기, 표적이 아닌 것을 바꾸면 사전 설정이 아니다.
    if layout {
        st.preset = "";
    }
}
