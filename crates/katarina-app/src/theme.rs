//! 색, 글꼴, 크기.
//!
//! 값은 FilmCraft(MIT/Apache-2.0)의 테마(`crates/ui-egui/src/theme.rs`)와 같다. 설정 ▸ 모양에서 고르는 색은
//! [`Palette`]에 있고, 나머지는 테마와 상관없는 상수다.
//! 글꼴은 Inter와 JetBrains Mono(OFL-1.1)이고, 한글은 운영체제 글꼴로 대신한다.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals};
use katarina_core::{Label, Marker};

use crate::prefs::LabelPrefs;

/// 테마마다 다른 색(설정 ▸ 모양). 지금 테마의 값은 같은 이름의 함수(`theme::text()`)로 읽는다.
///
/// 값은 FilmCraft `Tokens::for_kind`와 `with_appearance`와 같다: 가장 어둡게(기본)가 바탕이고, 어두움은 바탕색만,
/// 밝게는 바탕·글자·입력란·컨트롤 색을 바꾼다. 강조색과 접근성 색상 대비는 그 위에 얹는다([`Palette::new`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// 밝은 테마인지(egui의 밝은 기본 스타일을 쓴다).
    pub light: bool,
    /// 패널 사이 틈과 창 배경.
    pub app_bg: Color32,
    /// 상단 바와 상태 표시줄.
    pub header_bg: Color32,
    pub panel_bg: Color32,
    pub tab_text: Color32,
    pub tab_text_active: Color32,
    /// 포커스를 가진 패널의 테두리.
    pub focus: Color32,
    /// 강조색(선택, 주 단추).
    pub accent: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub field_bg: Color32,
    pub field_border: Color32,
    pub separator: Color32,
    pub row_selected: Color32,
    /// 목록의 홀수 줄.
    pub row_alt: Color32,
    /// 타임라인 눈금자의 눈금과 글자.
    pub ruler_tick: Color32,
    pub ruler_text: Color32,
    pub playhead: Color32,
    /// 트랙 헤더의 대상 지정 단추가 켜졌을 때.
    pub track_target: Color32,
    /// 시퀀스 시작·끝 표시의 트랙 음영.
    pub in_out_shade: Color32,
    /// 가로 스크롤 막대의 손잡이.
    pub scroll_thumb: Color32,
    pub scroll_thumb_hover: Color32,
    pub meter_bg: Color32,
    /// 오디오 미터 아래 음량 수치 칸.
    pub meter_readout_bg: Color32,
    /// 모니터 화면 칸(FilmCraft와 같이 패널과 같은 색, 검은 테두리 없음).
    pub monitor_bg: Color32,
    /// 오디오 트랙 믹서(FilmCraft `theme.rs`의 control 토큰): 스트립 바탕, 페이더 홈, 홈 테두리, 페이더 손잡이의 바탕과
    /// 선, 팬 노브.
    pub control_surface: Color32,
    pub control_well: Color32,
    pub control_border: Color32,
    pub control_handle_bg: Color32,
    pub control_handle: Color32,
    pub control_handle_dim: Color32,
    pub fader_knob: Color32,
    /// 파란 타임코드와 값.
    pub timecode: Color32,
}

impl Palette {
    /// 가장 어둡게(Premiere 26 "Darkest"를 잰 값, FilmCraft의 어두운 테마).
    pub const DARKEST: Palette = Palette {
        light: false,
        app_bg: Color32::from_rgb(0x00, 0x00, 0x00),
        header_bg: Color32::from_rgb(0x1d, 0x1d, 0x1d),
        panel_bg: Color32::from_rgb(0x1d, 0x1d, 0x1d),
        tab_text: Color32::from_rgb(0xb0, 0xb0, 0xb0),
        tab_text_active: Color32::from_rgb(0xd1, 0xd1, 0xd1),
        focus: Color32::from_rgb(0x57, 0x94, 0xec),
        accent: Color32::from_rgb(0x2f, 0x6b, 0xdf),
        text: Color32::from_rgb(0xd1, 0xd1, 0xd1),
        text_dim: Color32::from_rgb(0xb0, 0xb0, 0xb0),
        text_faint: Color32::from_rgb(0x6e, 0x6e, 0x6e),
        hover: Color32::from_rgb(0x2c, 0x2c, 0x2c),
        pressed: Color32::from_rgb(0x4b, 0x4b, 0x4b),
        field_bg: Color32::from_rgb(0x0e, 0x0e, 0x0e),
        field_border: Color32::from_rgb(0x30, 0x30, 0x30),
        separator: Color32::from_rgb(0x30, 0x30, 0x30),
        row_selected: Color32::from_rgb(0x33, 0x33, 0x33),
        row_alt: Color32::from_rgb(0x21, 0x21, 0x21),
        ruler_tick: Color32::from_rgb(0x8d, 0x8d, 0x8d),
        ruler_text: Color32::from_rgb(0xb0, 0xb0, 0xb0),
        playhead: Color32::from_rgb(0x58, 0x95, 0xec),
        track_target: Color32::from_rgb(0x26, 0x5b, 0xc1),
        in_out_shade: Color32::from_rgb(0x3f, 0x3f, 0x3f),
        scroll_thumb: Color32::from_rgb(0x4b, 0x4b, 0x4b),
        scroll_thumb_hover: Color32::from_rgb(0x6a, 0x6a, 0x6a),
        meter_bg: Color32::BLACK,
        meter_readout_bg: Color32::from_rgb(0x14, 0x14, 0x14),
        monitor_bg: Color32::from_rgb(0x1d, 0x1d, 0x1d),
        control_surface: Color32::from_rgb(0x24, 0x24, 0x24),
        control_well: Color32::from_rgb(0x10, 0x10, 0x10),
        control_border: Color32::from_rgb(0x50, 0x50, 0x50),
        control_handle_bg: Color32::from_rgb(0x2a, 0x2a, 0x2a),
        control_handle: Color32::from_rgb(0xe0, 0xe0, 0xe0),
        control_handle_dim: Color32::from_rgb(0xb0, 0xb0, 0xb0),
        fader_knob: Color32::from_rgb(0x5a, 0x5a, 0x5a),
        timecode: Color32::from_rgb(0x40, 0x96, 0xf3),
    };

    /// 어두움(프리미어의 밝기 막대 가운데): 바탕만 조금 밝다.
    const DARK: Palette = Palette {
        app_bg: Color32::from_rgb(20, 20, 20),
        header_bg: Color32::from_rgb(0x32, 0x32, 0x32),
        panel_bg: Color32::from_rgb(0x32, 0x32, 0x32),
        monitor_bg: Color32::from_rgb(0x32, 0x32, 0x32),
        field_bg: Color32::from_rgb(0x22, 0x22, 0x22),
        row_alt: Color32::from_rgb(50, 50, 50),
        hover: Color32::from_rgb(64, 64, 64),
        ..Palette::DARKEST
    };

    /// 밝게.
    const LIGHT: Palette = Palette {
        light: true,
        app_bg: Color32::from_rgb(180, 180, 180),
        header_bg: Color32::from_rgb(214, 214, 214),
        panel_bg: Color32::from_rgb(232, 232, 232),
        tab_text: Color32::from_rgb(90, 90, 90),
        tab_text_active: Color32::from_rgb(20, 20, 20),
        text: Color32::from_rgb(34, 34, 34),
        text_dim: Color32::from_rgb(90, 90, 90),
        text_faint: Color32::from_rgb(140, 140, 140),
        hover: Color32::from_rgb(210, 210, 210),
        pressed: Color32::from_rgb(196, 196, 196),
        field_bg: Color32::from_rgb(250, 250, 250),
        field_border: Color32::from_rgb(170, 170, 170),
        separator: Color32::from_rgb(200, 200, 200),
        row_alt: Color32::from_rgb(224, 224, 224),
        row_selected: Color32::from_rgb(170, 200, 240),
        ruler_text: Color32::from_rgb(80, 80, 80),
        in_out_shade: Color32::from_gray(185),
        scroll_thumb: Color32::from_gray(150),
        scroll_thumb_hover: Color32::from_gray(130),
        meter_bg: Color32::from_rgb(205, 205, 205),
        meter_readout_bg: Color32::from_rgb(218, 218, 218),
        control_surface: Color32::from_rgb(218, 218, 218),
        control_well: Color32::from_rgb(196, 196, 196),
        control_border: Color32::from_rgb(150, 150, 150),
        control_handle_bg: Color32::from_rgb(205, 205, 205),
        control_handle: Color32::from_rgb(50, 50, 50),
        control_handle_dim: Color32::from_rgb(85, 85, 85),
        fader_knob: Color32::from_gray(140),
        ..Palette::DARKEST
    };

    /// 테마(`darkest` | `dark` | `light`, 모르는 이름은 가장 어둡게)에 강조색과 접근성 색상 대비를 얹는다.
    ///
    /// 사용자가 고른 강조색은 테마의 다른 파란색(포커스, 재생 헤드, 타임코드, 트랙 대상)도 같은 색조로 바꾼다. 각 색이
    /// 원래 강조색보다 채도·명도가 높거나 낮은 만큼 그대로 둔다. 테마의 원래 강조색이면 그 색들은 손대지 않는다.
    pub fn new(theme: &str, highlight: Option<[u8; 3]>, accessible_contrast: bool) -> Palette {
        let mut p = match theme {
            "dark" => Palette::DARK,
            "light" => Palette::LIGHT,
            _ => Palette::DARKEST,
        };
        if let Some([r, g, b]) = highlight {
            let c = Color32::from_rgb(r, g, b);
            if c != p.accent {
                let tint = |s: f32, v: f32| {
                    let mut h = egui::ecolor::HsvaGamma::from(c);
                    h.s = (h.s * s).clamp(0.0, 1.0);
                    h.v = (h.v * v).clamp(0.0, 1.0);
                    Color32::from(h)
                };
                p.focus = tint(0.92, 1.06);
                p.playhead = p.focus;
                p.timecode = tint(0.98, 1.09);
                p.track_target = tint(1.0, 0.865);
            }
            p.accent = c;
        }
        if accessible_contrast {
            if p.light {
                p.text_dim = Color32::from_rgb(40, 40, 40);
                p.text_faint = Color32::from_rgb(80, 80, 80);
                p.field_border = Color32::from_rgb(110, 110, 110);
            } else {
                p.text_dim = p.text;
                p.text_faint = Color32::from_rgb(0xa8, 0xa8, 0xa8);
                p.tab_text = p.tab_text_active;
                p.field_border = Color32::from_rgb(0x6a, 0x6a, 0x6a);
                p.separator = Color32::from_rgb(0x50, 0x50, 0x50);
            }
        }
        p
    }
}

thread_local! {
    /// 지금 테마의 색. 화면은 한 스레드에서 그리므로 스레드마다 둔다(테스트마다 따로다).
    static PALETTE: Cell<Palette> = const { Cell::new(Palette::DARKEST) };
}

/// 지금 테마의 색들.
pub fn palette() -> Palette {
    PALETTE.with(Cell::get)
}

macro_rules! palette_colors {
    ($($name:ident),* $(,)?) => {
        $(
            #[doc = concat!("지금 테마의 [`Palette::", stringify!($name), "`].")]
            pub fn $name() -> Color32 {
                palette().$name
            }
        )*
    };
}

palette_colors!(
    app_bg,
    header_bg,
    panel_bg,
    tab_text,
    tab_text_active,
    focus,
    accent,
    text,
    text_dim,
    text_faint,
    hover,
    pressed,
    field_bg,
    field_border,
    separator,
    row_selected,
    row_alt,
    ruler_tick,
    ruler_text,
    playhead,
    track_target,
    in_out_shade,
    scroll_thumb,
    scroll_thumb_hover,
    meter_bg,
    meter_readout_bg,
    monitor_bg,
    control_surface,
    control_well,
    control_border,
    control_handle_bg,
    control_handle,
    control_handle_dim,
    fader_knob,
);

/// 지금 테마의 [`Palette::timecode`](글꼴은 [`timecode`]).
pub fn timecode_color() -> Color32 {
    palette().timecode
}

thread_local! {
    /// 설정 ▸ 레이블. 없으면 레이블의 원래 색과 이름.
    static LABELS: RefCell<Option<LabelPrefs>> = const { RefCell::new(None) };
}

/// 설정 ▸ 레이블의 색과 이름을 이 스레드가 그리는 화면(타임라인, 프로젝트 패널, 마커, 레이블 메뉴)에 쓴다.
pub fn set_labels(labels: &LabelPrefs) {
    LABELS.with(|c| *c.borrow_mut() = Some(labels.clone()));
}

/// 레이블의 색(설정 ▸ 레이블에서 고른 색).
pub fn label_rgb(label: Label) -> [u8; 3] {
    LABELS.with(|c| c.borrow().as_ref().map_or_else(|| label.rgb(), |l| l.rgb(label)))
}

/// 레이블의 이름(설정 ▸ 레이블에서 고친 이름).
pub fn label_name(label: Label) -> String {
    LABELS.with(|c| {
        c.borrow()
            .as_ref()
            .map_or_else(|| katarina_i18n::t_dyn(label.title()).to_string(), |l| l.name(label))
    })
}

/// 마커의 색: 사용자 지정 색, 아니면 그 레이블의 색([`label_rgb`]).
pub fn marker_rgb<T>(marker: &Marker<T>) -> [u8; 3] {
    marker.custom_color.map_or_else(|| label_rgb(marker.color), |c| c.0)
}

/// 메뉴 글자(어두운 테마. 밝은 테마는 egui의 글자색).
pub const MENU_TEXT: Color32 = Color32::from_rgb(0xde, 0xde, 0xde);
pub const MENU_TEXT_SIZE: f32 = 13.0;

// 타임라인(테마와 상관없다)
pub const CLIP_SELECTED_BORDER: Color32 = Color32::from_rgb(0xeb, 0xeb, 0xeb);
pub const CLIP_NAME: Color32 = Color32::from_rgb(0xd9, 0xd9, 0xd9);
/// 소리만 있는 원본의 기본 레이블(FilmCraft의 Caribbean).
pub const LABEL_AUDIO: Color32 = Color32::from_rgb(0x35, 0x54, 0x18);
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
/// 시퀀스 시작·끝 표시의 눈금자 띠.
pub const IN_OUT_RULER: Color32 = Color32::from_rgb(0x5c, 0x5c, 0x5c);
/// 렌더 막대: 렌더해야 실시간(빨강), 실시간(노랑), 렌더 파일이 있다(초록). FilmCraft와 같다.
pub const RENDER_RED: Color32 = Color32::from_rgb(0xe3, 0x48, 0x50);
pub const RENDER_YELLOW: Color32 = Color32::from_rgb(0xf0, 0xf0, 0x4f);
pub const RENDER_GREEN: Color32 = Color32::from_rgb(0x2d, 0x9d, 0x78);
/// 타임라인에서 고른 빈 구간.
pub const GAP_SELECTED: Color32 = Color32::from_gray(224);
/// 오디오 트랙 믹서의 녹음(R).
pub const RECORD: Color32 = Color32::from_rgb(0xd8, 0x50, 0x3f);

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

/// egui가 메뉴·접히는 칸·도구 설명을 움직이는 시간. 설정 ▸ 모양 ▸ 애니메이션을 끄면 0이다.
pub const ANIMATION_TIME: f32 = 0.12;
/// 마우스를 멈춘 뒤 도구 설명이 뜨기까지(초, egui 기본값).
const TOOLTIP_DELAY: f32 = 0.5;
/// 설정 ▸ 일반 ▸ 도구 설명 표시를 끄면: 뜨지 않을 만큼 긴 시간(무한대는 egui가 계산하다 NaN이 된다).
const NO_TOOLTIPS: f32 = 1.0e9;

/// 글꼴과 기본 테마(가장 어둡게)의 egui 스타일을 설치한다.
pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    set_palette(ctx, Palette::DARKEST);
}

/// 테마를 바꾼다: 이 스레드가 그리는 색([`palette`])과 egui 스타일.
pub fn set_palette(ctx: &egui::Context, p: Palette) {
    PALETTE.with(|c| c.set(p));
    // 밝고 어두운 것은 Katarina가 정한다(설정 ▸ 모양 ▸ 모양 모드): 운영체제를 따라 egui가 바꾸지 않게.
    ctx.set_theme(if p.light { egui::Theme::Light } else { egui::Theme::Dark });
    let mut v = if p.light { Visuals::light() } else { Visuals::dark() };
    v.panel_fill = p.panel_bg;
    v.window_fill = p.panel_bg;
    v.extreme_bg_color = p.field_bg;
    v.faint_bg_color = p.row_alt;
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.hyperlink_color = p.timecode;
    v.window_stroke = Stroke::new(1.0, p.field_border);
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
    v.widgets.noninteractive.bg_fill = p.panel_bg;
    v.widgets.noninteractive.weak_bg_fill = p.panel_bg;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.separator);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.inactive.bg_fill = p.field_bg;
    v.widgets.inactive.weak_bg_fill = p.field_bg;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.field_border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.field_border);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.tab_text_active);
    v.widgets.active.bg_fill = p.pressed;
    v.widgets.active.weak_bg_fill = p.pressed;
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.tab_text_active);
    v.widgets.open.bg_fill = p.hover;
    v.widgets.open.weak_bg_fill = p.hover;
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
        s.animation_time = ANIMATION_TIME;
    });
}

/// 설정 ▸ 모양 ▸ "확대/축소, 스크롤 및 메뉴 애니메이션"과 설정 ▸ 일반 ▸ "도구 설명 표시". [`set_palette`]가 스타일을
/// 새로 만들므로 그 뒤에 부른다.
pub fn set_motion(ctx: &egui::Context, animations: bool, tool_tips: bool) {
    ctx.all_styles_mut(|s| {
        s.animation_time = if animations { ANIMATION_TIME } else { 0.0 };
        s.interaction.tooltip_delay = if tool_tips { TOOLTIP_DELAY } else { NO_TOOLTIPS };
    });
}

/// 메뉴 막대의 메뉴와 하위 메뉴 스타일.
pub fn menu_style(s: &mut egui::Style) {
    egui::containers::menu::menu_style(s);
    s.text_styles.insert(TextStyle::Button, ui(MENU_TEXT_SIZE));
    s.text_styles.insert(TextStyle::Body, ui(MENU_TEXT_SIZE));
    s.spacing.item_spacing.y = 0.0;
    if s.visuals.dark_mode {
        s.visuals.override_text_color = Some(MENU_TEXT);
    }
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
