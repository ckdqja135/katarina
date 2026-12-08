//! 색, 글꼴, 크기.
//!
//! 값은 FilmCraft(MIT/Apache-2.0)의 어두운 테마(`crates/ui-egui/src/theme.rs`)와 같다.
//! 글꼴은 Inter와 JetBrains Mono(OFL-1.1)이고, 한글은 운영체제 글꼴로 대신한다.

use std::sync::Arc;

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals};

/// 패널 사이 틈과 창 배경.
pub const APP_BG: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
/// 상단 바와 상태 표시줄.
pub const HEADER_BG: Color32 = Color32::from_rgb(0x1d, 0x1d, 0x1d);
pub const PANEL_BG: Color32 = Color32::from_rgb(0x1d, 0x1d, 0x1d);
pub const TAB_TEXT: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
pub const TAB_TEXT_ACTIVE: Color32 = Color32::from_rgb(0xd1, 0xd1, 0xd1);
/// 포커스를 가진 패널의 테두리.
pub const FOCUS: Color32 = Color32::from_rgb(0x57, 0x94, 0xec);
pub const ACCENT: Color32 = Color32::from_rgb(0x2f, 0x6b, 0xdf);
pub const TEXT: Color32 = Color32::from_rgb(0xd1, 0xd1, 0xd1);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x6e, 0x6e, 0x6e);
pub const HOVER: Color32 = Color32::from_rgb(0x2c, 0x2c, 0x2c);
pub const PRESSED: Color32 = Color32::from_rgb(0x4b, 0x4b, 0x4b);
pub const FIELD_BG: Color32 = Color32::from_rgb(0x0e, 0x0e, 0x0e);
pub const FIELD_BORDER: Color32 = Color32::from_rgb(0x30, 0x30, 0x30);
pub const SEPARATOR: Color32 = Color32::from_rgb(0x30, 0x30, 0x30);
pub const ROW_SELECTED: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
/// 목록의 홀수 줄.
pub const ROW_ALT: Color32 = Color32::from_rgb(0x21, 0x21, 0x21);
/// 메뉴 글자.
pub const MENU_TEXT: Color32 = Color32::from_rgb(0xde, 0xde, 0xde);
pub const MENU_TEXT_SIZE: f32 = 13.0;

// 타임라인
pub const RULER_TICK: Color32 = Color32::from_rgb(0x8d, 0x8d, 0x8d);
pub const RULER_TEXT: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
pub const PLAYHEAD: Color32 = Color32::from_rgb(0x58, 0x95, 0xec);
/// 트랙 헤더의 대상 지정 단추가 켜졌을 때.
pub const TRACK_TARGET: Color32 = Color32::from_rgb(0x26, 0x5b, 0xc1);
pub const CLIP_SELECTED_BORDER: Color32 = Color32::from_rgb(0xeb, 0xeb, 0xeb);
pub const CLIP_NAME: Color32 = Color32::from_rgb(0xd9, 0xd9, 0xd9);
/// 클립 라벨 색: 영상만(Violet), 소리만(Caribbean), 영상과 소리(Iris), 사진(Lavender).
pub const LABEL_VIDEO: Color32 = Color32::from_rgb(0x38, 0x0e, 0xa7);
pub const LABEL_AUDIO: Color32 = Color32::from_rgb(0x35, 0x54, 0x18);
pub const LABEL_MOVIE: Color32 = Color32::from_rgb(0x1d, 0x4a, 0x64);
pub const LABEL_STILL: Color32 = Color32::from_rgb(0x6b, 0x1c, 0x82);
/// 시퀀스(중첩 클립): FilmCraft의 Forest.
pub const LABEL_SEQUENCE: Color32 = Color32::from_rgb(0x40, 0x4a, 0x11);
/// 그래픽 클립(FilmCraft의 Rose).
pub const LABEL_GRAPHIC: Color32 = Color32::from_rgb(0x80, 0x18, 0x36);
/// 트랙 헤더의 M(음소거)과 S(솔로)가 켜졌을 때.
pub const MUTE_ON: Color32 = Color32::from_rgb(0x2d, 0x9d, 0x78);
pub const SOLO_ON: Color32 = Color32::from_rgb(0xf0, 0xf0, 0x4f);
/// 스냅 표시선.
pub const SNAP_LINE: Color32 = Color32::from_rgb(0xfa, 0xfa, 0xfa);
/// 편집점 괄호: 리플은 빨강, 다듬기·롤링은 노랑.
pub const TRIM_RIPPLE: Color32 = Color32::from_rgb(0xe5, 0x3e, 0x3e);
pub const TRIM_ROLL: Color32 = Color32::from_rgb(0xf2, 0xc4, 0x3d);
/// 시퀀스 시작·끝 표시: 트랙 음영과 눈금자 띠.
pub const IN_OUT_SHADE: Color32 = Color32::from_rgb(0x3f, 0x3f, 0x3f);
pub const IN_OUT_RULER: Color32 = Color32::from_rgb(0x5c, 0x5c, 0x5c);
/// 시퀀스 마커(FilmCraft 기본 마커 색인 초록 라벨).
pub const MARKER: Color32 = Color32::from_rgb(0x29, 0x5c, 0x2d);
/// 타임라인에서 고른 빈 구간.
pub const GAP_SELECTED: Color32 = Color32::from_gray(224);
/// 가로 스크롤 막대의 손잡이.
pub const SCROLL_THUMB: Color32 = Color32::from_rgb(0x4b, 0x4b, 0x4b);
pub const SCROLL_THUMB_HOVER: Color32 = Color32::from_rgb(0x6a, 0x6a, 0x6a);
pub const METER_BG: Color32 = Color32::BLACK;
/// 오디오 미터 아래 음량 수치 칸.
pub const METER_READOUT_BG: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);
/// 모니터 화면 칸(FilmCraft와 같이 패널과 같은 색, 검은 테두리 없음).
pub const MONITOR_BG: Color32 = Color32::from_rgb(0x1d, 0x1d, 0x1d);
/// 오디오 트랙 믹서(FilmCraft `theme.rs`의 control 토큰): 스트립 바탕, 페이더 홈, 홈 테두리, 페이더 손잡이의 바탕과
/// 선, 팬 노브, 스크롤 손잡이, 녹음(R).
pub const CONTROL_SURFACE: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
pub const CONTROL_WELL: Color32 = Color32::from_rgb(0x10, 0x10, 0x10);
pub const CONTROL_BORDER: Color32 = Color32::from_rgb(0x50, 0x50, 0x50);
pub const CONTROL_HANDLE_BG: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
pub const CONTROL_HANDLE: Color32 = Color32::from_rgb(0xe0, 0xe0, 0xe0);
pub const CONTROL_HANDLE_DIM: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
pub const FADER_KNOB: Color32 = Color32::from_rgb(0x5a, 0x5a, 0x5a);
pub const RECORD: Color32 = Color32::from_rgb(0xd8, 0x50, 0x3f);

/// 파란 타임코드와 값.
pub const TIMECODE: Color32 = Color32::from_rgb(0x40, 0x96, 0xf3);
pub const DANGER: Color32 = Color32::from_rgb(0xdc, 0x51, 0x3d);
pub const WARNING: Color32 = Color32::from_rgb(0xf0, 0xc0, 0x6a);
pub const SUCCESS: Color32 = Color32::from_rgb(0x2d, 0x9d, 0x78);

/// 패널 탭 줄의 높이.
pub const TAB_H: f32 = 32.0;
pub const RADIUS_SM: u8 = 4;

pub fn ui(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// 모니터와 타임라인 위의 큰 파란 타임코드.
pub fn timecode() -> FontId {
    ui(16.0)
}

/// 글꼴과 egui 스타일을 설치한다.
pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    let mut v = Visuals::dark();
    v.panel_fill = PANEL_BG;
    v.window_fill = PANEL_BG;
    v.extreme_bg_color = FIELD_BG;
    v.faint_bg_color = Color32::from_rgb(0x21, 0x21, 0x21);
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = TIMECODE;
    v.window_stroke = Stroke::new(1.0, FIELD_BORDER);
    v.window_corner_radius = egui::CornerRadius::same(6);
    v.menu_corner_radius = egui::CornerRadius::same(6);
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    v.window_shadow = v.popup_shadow;
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = egui::CornerRadius::same(RADIUS_SM);
    }
    v.widgets.noninteractive.bg_fill = PANEL_BG;
    v.widgets.noninteractive.weak_bg_fill = PANEL_BG;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, SEPARATOR);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.bg_fill = FIELD_BG;
    v.widgets.inactive.weak_bg_fill = FIELD_BG;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, FIELD_BORDER);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.bg_fill = HOVER;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, FIELD_BORDER);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, TAB_TEXT_ACTIVE);
    v.widgets.active.bg_fill = PRESSED;
    v.widgets.active.weak_bg_fill = PRESSED;
    v.widgets.active.fg_stroke = Stroke::new(1.0, TAB_TEXT_ACTIVE);
    v.widgets.open.bg_fill = HOVER;
    v.widgets.open.weak_bg_fill = HOVER;
    ctx.all_styles_mut(|s| {
        s.visuals = v.clone();
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(8.0, 3.0);
        s.spacing.interact_size.y = 24.0;
        s.spacing.menu_margin = egui::Margin::same(4);
        s.text_styles.insert(TextStyle::Body, ui(12.0));
        s.text_styles.insert(TextStyle::Button, ui(12.0));
        s.text_styles.insert(TextStyle::Small, ui(11.0));
        s.text_styles.insert(TextStyle::Heading, semibold(15.0));
        s.text_styles.insert(TextStyle::Monospace, mono(12.0));
        s.animation_time = 0.12;
    });
}

/// 메뉴 막대의 메뉴와 하위 메뉴 스타일.
pub fn menu_style(s: &mut egui::Style) {
    egui::containers::menu::menu_style(s);
    s.text_styles.insert(TextStyle::Button, ui(MENU_TEXT_SIZE));
    s.text_styles.insert(TextStyle::Body, ui(MENU_TEXT_SIZE));
    s.spacing.item_spacing.y = 0.0;
    s.visuals.override_text_color = Some(MENU_TEXT);
}

fn install_fonts(ctx: &egui::Context) {
    let font = |bytes: &'static [u8]| Arc::new(FontData::from_static(bytes));
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "inter".into(),
        font(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
    );
    fonts.font_data.insert(
        "inter-medium".into(),
        font(include_bytes!("../assets/fonts/Inter-Medium.ttf")),
    );
    fonts.font_data.insert(
        "inter-semibold".into(),
        font(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
    );
    fonts.font_data.insert(
        "jbmono".into(),
        font(include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf")),
    );
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "inter".into());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .insert(0, "jbmono".into());
    // 굵은 글꼴에 없는 글자는 기본 글꼴 묶음으로, 그래도 없으면(한글) 운영체제 글꼴로 대신한다.
    let rest: Vec<String> = fonts.families[&FontFamily::Proportional].clone();
    for (name, face) in [("semibold", "inter-semibold"), ("medium", "inter-medium")] {
        let mut stack = vec![face.to_string()];
        stack.extend(rest.iter().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), stack);
    }
    ctx.set_fonts(fonts);
}
