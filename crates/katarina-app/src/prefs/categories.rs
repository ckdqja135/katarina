//! 설정 창의 범주별 값(FilmCraft `crates/engine/src/settings/prefs.rs`·`labels.rs`와 `autosave.rs`의
//! `MediaPrefs`·`AudioPrefs`·`PlaybackPrefs`·`TrimPrefs`). 기본값과 범위, 고를 수 있는 값은 FilmCraft와 같고, 파일에는
//! Katarina의 다른 설정처럼 snake_case 이름으로 쓴다. 고를 수 있는 값은 FilmCraft와 같은 글자(`pageScroll`)로 남기고,
//! 모르는 값이나 범위를 벗어난 값은 읽을 때 기본값이나 범위 안으로 고친다([`Settings::clamp`]). 형식이 틀린 값(글자
//! 자리의 숫자 등)은 그 항목만 기본값으로 읽는다([`lenient`]).

use std::collections::BTreeMap;

use katarina_core::Label;
pub use katarina_core::defaults::LabelDefaults;
use katarina_core::defaults::{EditDefaults, Length};
use katarina_i18n::{Language, t_dyn, tn};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

/// (파일에 남기는 값, 화면 이름).
pub type Options = &'static [(&'static str, &'static str)];

/// 설정 ▸ 일반 ▸ 인터페이스 언어: 시스템 언어와 화면이 가진 언어들(그 언어로 쓴 이름, 편집 ▸ 언어와 같은 차례).
pub const LANGUAGES: Options = &[
    ("system", tn!("시스템 언어")),
    (Language::Ko.code(), Language::Ko.name()),
    (Language::En.code(), Language::En.name()),
];
pub const STARTUP: Options = &[
    ("showHome", tn!("홈 표시")),
    ("openMostRecent", tn!("최근 항목 열기")),
    ("emptyProject", tn!("빈 프로젝트로 시작")),
];
pub const OPENING: Options = &[
    ("showOpenDialog", tn!("열기 대화 상자 표시")),
    ("showHome", tn!("홈 표시")),
];
pub const BIN_OPEN: Options = &[
    ("openInPlace", tn!("제자리에서 열기")),
    ("openNewTab", tn!("새 탭 열기")),
    ("openNewWindow", tn!("새 창에서 열기")),
];
pub const PROJECT_OPEN: Options = &[
    ("openNewTab", tn!("새 탭 열기")),
    ("openNewWindow", tn!("새 창에서 열기")),
];
pub const APPEARANCE_MODES: Options = &[
    ("auto", tn!("시스템과 동기화")),
    ("dark", tn!("어두움")),
    ("light", tn!("밝게")),
];
pub const DARK_THEMES: Options = &[("darkest", tn!("가장 어둡게")), ("dark", tn!("어두움"))];
pub const LIGHT_THEMES: Options = &[("light", tn!("밝게"))];
pub const UI_SCALES: Options = &[
    ("auto", tn!("자동 (시스템)")),
    ("75", "75%"),
    ("100", "100%"),
    ("125", "125%"),
    ("150", "150%"),
    ("175", "175%"),
    ("200", "200%"),
    ("250", "250%"),
    ("300", "300%"),
];
pub const MIXDOWN: Options = &[
    ("front", tn!("전면만")),
    ("frontRear", tn!("전면 + 후면")),
    ("frontLfe", tn!("전면 + LFE")),
    ("frontRearLfe", tn!("전면 + 후면 + LFE")),
];
pub const AUDITION: Options = &[
    ("scratch", tn!("캡처한 오디오의 스크래치 디스크 위치")),
    ("nextToMedia", tn!("원본 미디어 파일 옆")),
];
pub const BUFFERS: Options = &[
    ("64", "64"),
    ("128", "128"),
    ("256", "256"),
    ("512", "512"),
    ("1024", "1024"),
    ("2048", "2048"),
    ("4096", "4096"),
];
pub const RATES: Options = &[
    ("44100", "44100"),
    ("48000", "48000"),
    ("88200", "88200"),
    ("96000", "96000"),
];
pub const HDR_WHITE: Options = &[
    ("100", "100 (75% HLG, 58% PQ)"),
    ("203", "203 (75% HLG, 58% PQ)"),
    ("300", "300 (75% HLG, 58% PQ)"),
];
pub const DIRECTION: Options = &[("ltr", tn!("왼쪽에서 오른쪽")), ("rtl", tn!("오른쪽에서 왼쪽"))];
pub const JOIN: Options = &[
    ("miter", tn!("마이터 연결")),
    ("round", tn!("둥근 연결")),
    ("bevel", tn!("경사 연결")),
];
pub const CAP: Options = &[
    ("butt", tn!("버트 캡")),
    ("round", tn!("둥근 끝")),
    ("square", tn!("돌출 끝")),
];
pub const BG_FILL: Options = &[("allLines", tn!("모든 줄")), ("perLine", tn!("줄마다"))];
pub const TIMEBASE: Options = &[
    ("23.976", "23.976 fps"),
    ("24", "24 fps"),
    ("25", "25 fps"),
    ("29.97df", tn!("29.97 fps 드롭 프레임")),
    ("29.97", tn!("29.97 fps 논드롭 프레임")),
    ("30", "30 fps"),
    ("50", "50 fps"),
    ("59.94df", tn!("59.94 fps 드롭 프레임")),
    ("59.94", tn!("59.94 fps 논드롭 프레임")),
    ("60", "60 fps"),
];
pub const TIMECODE: Options = &[
    ("useMediaSource", tn!("미디어 소스 사용")),
    ("generate", tn!("타임코드 생성")),
];
pub const FRAME_COUNT: Options = &[
    ("startAt0", tn!("0에서 시작")),
    ("startAt1", tn!("1에서 시작")),
    ("timecodeConversion", tn!("타임코드 변환")),
];
pub const SCALING: Options = &[
    ("none", tn!("없음")),
    ("scaleToFrameSize", tn!("프레임 크기로 비율 조정")),
    ("setToFrameSize", tn!("프레임 크기로 설정")),
];
pub const CACHE_MGMT: Options = &[
    ("never", tn!("캐시 파일 자동 삭제 안 함")),
    ("olderThan", tn!("다음보다 오래된 캐시 파일 자동 삭제")),
    (
        "exceedsSize",
        tn!("캐시가 다음을 초과하면 가장 오래된 캐시 파일 자동 삭제"),
    ),
];
pub const HW_DECODE: Options = &[("auto", tn!("자동")), ("off", tn!("끔"))];
pub const AUTO_SCROLL: Options = &[
    ("noScroll", tn!("스크롤 없음")),
    ("pageScroll", tn!("페이지 스크롤")),
    ("smoothScroll", tn!("부드러운 스크롤")),
];
pub const MOUSE_SCROLL: Options = &[("vertical", tn!("세로")), ("horizontal", tn!("가로"))];
pub const TRACKS: Options = &[
    ("useFile", tn!("파일 사용")),
    ("mono", tn!("모노")),
    ("stereo", tn!("스테레오")),
    ("5.1", "5.1"),
    ("adaptive", tn!("적응형")),
];
pub const DURATION_UNITS: Options = &[("frames", tn!("프레임")), ("seconds", tn!("초"))];

/// 모르는 값이면 기본값으로.
fn choice(value: &mut String, options: Options, default: &str) {
    if !options.iter().any(|(v, _)| v == value) {
        *value = default.into();
    }
}

/// 유한한 실수는 범위 안으로, 아니면 기본값으로.
fn real(value: &mut f64, min: f64, max: f64, default: f64) {
    *value = if value.is_finite() {
        value.clamp(min, max)
    } else {
        default
    };
}

/// 설정 ▸ 일반.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralPrefs {
    /// "인터페이스 언어"([`LANGUAGES`]): `system`이면 운영체제의 언어, 아니면 그 언어([`Language::code`]).
    pub interface_language: String,
    /// "시작 시"([`STARTUP`]): `openMostRecent`면 가장 최근 프로젝트를 연다. 나머지는 빈 프로젝트로 시작한다.
    pub at_startup: String,
    /// "프로젝트 열 때"([`OPENING`]).
    pub when_opening_project: String,
    /// 빈 ▸ 더블클릭 / + Cmd / + Opt([`BIN_OPEN`]).
    pub bins_double_click: String,
    pub bins_cmd_double_click: String,
    pub bins_opt_double_click: String,
    /// 프로젝트 ▸ 더블클릭 / + Opt([`PROJECT_OPEN`]).
    pub projects_double_click: String,
    pub projects_opt_double_click: String,
    pub show_event_indicator: bool,
    /// "도구 설명 표시": 끄면 마우스를 올려도 도구 설명이 뜨지 않는다.
    pub show_tool_tips: bool,
    pub show_rich_tool_tips: bool,
    pub show_workspace_reset_warning: bool,
    pub show_project_load_errors: bool,
    pub show_compatibility_issues: bool,
    pub show_project_bin_in_tab: bool,
    pub show_mask_tracker_preview: bool,
}

impl Default for GeneralPrefs {
    fn default() -> Self {
        Self {
            interface_language: "system".into(),
            at_startup: "showHome".into(),
            when_opening_project: "showOpenDialog".into(),
            bins_double_click: "openInPlace".into(),
            bins_cmd_double_click: "openNewTab".into(),
            bins_opt_double_click: "openNewWindow".into(),
            projects_double_click: "openNewTab".into(),
            projects_opt_double_click: "openNewWindow".into(),
            show_event_indicator: true,
            show_tool_tips: true,
            show_rich_tool_tips: true,
            show_workspace_reset_warning: true,
            show_project_load_errors: true,
            show_compatibility_issues: true,
            show_project_bin_in_tab: true,
            show_mask_tracker_preview: true,
        }
    }
}

impl GeneralPrefs {
    fn clamp(&mut self) {
        let d = Self::default();
        choice(&mut self.interface_language, LANGUAGES, &d.interface_language);
        choice(&mut self.at_startup, STARTUP, &d.at_startup);
        choice(&mut self.when_opening_project, OPENING, &d.when_opening_project);
        choice(&mut self.bins_double_click, BIN_OPEN, &d.bins_double_click);
        choice(&mut self.bins_cmd_double_click, BIN_OPEN, &d.bins_cmd_double_click);
        choice(&mut self.bins_opt_double_click, BIN_OPEN, &d.bins_opt_double_click);
        choice(&mut self.projects_double_click, PROJECT_OPEN, &d.projects_double_click);
        choice(
            &mut self.projects_opt_double_click,
            PROJECT_OPEN,
            &d.projects_opt_double_click,
        );
    }
}

/// 설정 ▸ 모양.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearancePrefs {
    /// "모양 모드"([`APPEARANCE_MODES`]): `auto`는 운영체제를 따른다.
    pub appearance_mode: String,
    /// 어두운 모드의 테마([`DARK_THEMES`]).
    pub dark_theme: String,
    /// 밝은 모드의 테마([`LIGHT_THEMES`]).
    pub light_theme: String,
    /// "접근성 색상 대비": 흐린 글자와 테두리를 더 밝게.
    pub accessible_contrast: bool,
    /// "밝은 영역 색상": 선택·포커스·주 단추의 강조색(`#rrggbb`).
    pub highlight_color: String,
    /// "UI 배율"([`UI_SCALES`]): `auto`는 운영체제의 배율, 그 밖은 물리 픽셀 기준 백분율.
    pub ui_scale: String,
    /// "확대/축소, 스크롤 및 메뉴 애니메이션".
    pub animations: bool,
}

/// 기본 강조색(FilmCraft와 같다).
pub const DEFAULT_HIGHLIGHT: &str = "#2f6bdf";

impl Default for AppearancePrefs {
    fn default() -> Self {
        Self {
            appearance_mode: "dark".into(),
            dark_theme: "darkest".into(),
            light_theme: "light".into(),
            accessible_contrast: false,
            highlight_color: DEFAULT_HIGHLIGHT.into(),
            ui_scale: "auto".into(),
            animations: true,
        }
    }
}

impl AppearancePrefs {
    fn clamp(&mut self) {
        let d = Self::default();
        choice(&mut self.appearance_mode, APPEARANCE_MODES, &d.appearance_mode);
        choice(&mut self.dark_theme, DARK_THEMES, &d.dark_theme);
        choice(&mut self.light_theme, LIGHT_THEMES, &d.light_theme);
        choice(&mut self.ui_scale, UI_SCALES, &d.ui_scale);
        if parse_hex(&self.highlight_color).is_none() {
            self.highlight_color = d.highlight_color;
        }
    }

    /// 보일 테마(`darkest` | `dark` | `light`): 모드의 밝은 테마나 어두운 테마. 자동은 `system_light`(운영체제가
    /// 밝은 모양인지)를 따르고, 알 수 없으면 어둡다.
    pub fn shown_theme(&self, system_light: Option<bool>) -> &str {
        let light = match self.appearance_mode.as_str() {
            "light" => true,
            "auto" => system_light == Some(true),
            _ => false,
        };
        if light { &self.light_theme } else { &self.dark_theme }
    }

    /// "UI 배율"이 정한 물리 픽셀/포인트. `auto`면 `None`(운영체제의 배율).
    pub fn ui_scale_factor(&self) -> Option<f32> {
        self.ui_scale.parse::<f32>().ok().map(|pct| pct / 100.0)
    }
}

/// 설정 ▸ 오디오.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioPrefs {
    /// "자동 일치 시간"(초): 터치 자동화가 놓은 뒤 원래 값으로 돌아가는 시간(자동화를 쓰지 않아 저장만 한다).
    pub automatch_time: f64,
    /// "5.1 믹스다운 유형"([`MIXDOWN`], 5.1 마스터가 없어 저장만 한다).
    pub mixdown_type: String,
    /// "큰 볼륨 조정"(dB): 클립 볼륨 크게 높이기/낮추기.
    pub large_volume_adjustment: f64,
    pub sum_to_mono_in_source: bool,
    pub scrub_audio: bool,
    pub maintain_pitch_shuttling: bool,
    pub mute_input_during_recording: bool,
    pub generate_waveforms_on_import: bool,
    pub multithreaded_waveforms: bool,
    pub render_audio_with_video: bool,
    pub auto_tag_audio_types: bool,
    pub always_override_audio_tags: bool,
    /// 자동화 키프레임 최적화 ▸ "선형 키프레임 줄이기".
    pub linear_keyframe_thinning: bool,
    /// "최소 시간 간격 줄이기"와 그 간격(밀리초).
    pub minimum_time_interval_thinning: bool,
    pub minimum_time_ms: u32,
    /// "Audition에서 편집 파일 렌더 위치"([`AUDITION`]).
    pub edit_in_audition_location: String,
}

impl Default for AudioPrefs {
    fn default() -> Self {
        Self {
            automatch_time: 1.0,
            mixdown_type: "frontRear".into(),
            large_volume_adjustment: 6.0,
            sum_to_mono_in_source: true,
            scrub_audio: true,
            maintain_pitch_shuttling: true,
            mute_input_during_recording: false,
            generate_waveforms_on_import: true,
            multithreaded_waveforms: false,
            render_audio_with_video: false,
            auto_tag_audio_types: true,
            always_override_audio_tags: false,
            linear_keyframe_thinning: true,
            minimum_time_interval_thinning: false,
            minimum_time_ms: 20,
            edit_in_audition_location: "nextToMedia".into(),
        }
    }
}

impl AudioPrefs {
    fn clamp(&mut self) {
        let d = Self::default();
        real(&mut self.automatch_time, 0.0, 30.0, d.automatch_time);
        real(&mut self.large_volume_adjustment, 0.0, 96.0, d.large_volume_adjustment);
        self.minimum_time_ms = self.minimum_time_ms.clamp(1, 10_000);
        choice(&mut self.mixdown_type, MIXDOWN, &d.mixdown_type);
        choice(
            &mut self.edit_in_audition_location,
            AUDITION,
            &d.edit_in_audition_location,
        );
    }
}

/// 설정 ▸ 오디오 하드웨어(소리를 내는 장치).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioHardwarePrefs {
    /// "장치 클래스": 오디오 호스트 이름(`CoreAudio`, `WASAPI`, `ALSA`…). 비면 시스템 기본값.
    pub device_class: String,
    /// "기본 입력"·"기본 출력": 장치 이름. 비면 시스템 기본 장치.
    pub default_input: String,
    pub default_output: String,
    /// "I/O 버퍼 크기"(샘플, [`BUFFERS`]).
    pub buffer_size: u32,
    /// "샘플 레이트"(Hz, [`RATES`]).
    pub sample_rate: u32,
    /// "하드웨어를 문서 샘플 속도로 강제 시도": 장치를 시퀀스의 샘플 레이트로 연다.
    pub force_document_rate: bool,
    /// 출력 매핑: 프로그램의 왼쪽과 오른쪽을 보낼 장치 채널(0부터).
    pub map_left: u32,
    pub map_right: u32,
}

impl Default for AudioHardwarePrefs {
    fn default() -> Self {
        Self {
            device_class: String::new(),
            default_input: String::new(),
            default_output: String::new(),
            buffer_size: 512,
            sample_rate: 48_000,
            force_document_rate: false,
            map_left: 0,
            map_right: 1,
        }
    }
}

impl AudioHardwarePrefs {
    fn clamp(&mut self) {
        let d = Self::default();
        if !BUFFERS.iter().any(|(v, _)| *v == self.buffer_size.to_string()) {
            self.buffer_size = d.buffer_size;
        }
        if !RATES.iter().any(|(v, _)| *v == self.sample_rate.to_string()) {
            self.sample_rate = d.sample_rate;
        }
        self.map_left = self.map_left.min(63);
        self.map_right = self.map_right.min(63);
    }
}

/// 설정 ▸ 색상.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorPrefs {
    pub display_color_management: bool,
    pub extended_dynamic_range: bool,
    /// "HDR 그래픽 흰색(Nits)"([`HDR_WHITE`]).
    pub hdr_graphics_white: String,
}

impl Default for ColorPrefs {
    fn default() -> Self {
        Self {
            display_color_management: false,
            extended_dynamic_range: false,
            hdr_graphics_white: "203".into(),
        }
    }
}

impl ColorPrefs {
    fn clamp(&mut self) {
        choice(&mut self.hdr_graphics_white, HDR_WHITE, "203");
    }
}

/// 설정 ▸ 그래픽(텍스트, 모양, 폐쇄 자막).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphicsPrefs {
    /// "합자": 끄면 새 텍스트 레이어를 합자 없이 그린다.
    pub ligatures: bool,
    pub hindi_digits: bool,
    /// "스마트 따옴표": 새 그래픽 글자의 곧은 따옴표를 둥근 따옴표로(새 글자에 따옴표가 없어 저장만 한다).
    pub smart_quotes: bool,
    /// "기본 단락 방향"([`DIRECTION`]).
    pub paragraph_direction: String,
    /// 텍스트의 "선 연결 모양"([`JOIN`]), "마이터 한계", "선 끝 모양"([`CAP`]).
    pub text_line_join: String,
    pub text_miter_limit: f64,
    pub text_line_cap: String,
    /// "배경 채우기"([`BG_FILL`]).
    pub background_fill: String,
    /// "기본 자막 및 텍스트 글꼴": 새 텍스트 레이어의 글꼴(비면 Inter).
    pub default_font: String,
    pub missing_font_replacement: String,
    pub emoji_font: String,
    pub shape_line_join: String,
    pub shape_miter_limit: f64,
    pub shape_line_cap: String,
    pub caption_font: String,
    pub caption_monospace_only: bool,
    pub cea708_wide: bool,
}

impl Default for GraphicsPrefs {
    fn default() -> Self {
        Self {
            ligatures: true,
            hindi_digits: false,
            smart_quotes: true,
            paragraph_direction: "ltr".into(),
            text_line_join: "miter".into(),
            text_miter_limit: 2.5,
            text_line_cap: "butt".into(),
            background_fill: "allLines".into(),
            default_font: "Inter".into(),
            missing_font_replacement: "Inter".into(),
            emoji_font: String::new(),
            shape_line_join: "miter".into(),
            shape_miter_limit: 2.5,
            shape_line_cap: "butt".into(),
            caption_font: "JetBrains Mono".into(),
            caption_monospace_only: true,
            cea708_wide: false,
        }
    }
}

impl GraphicsPrefs {
    fn clamp(&mut self) {
        let d = Self::default();
        choice(&mut self.paragraph_direction, DIRECTION, &d.paragraph_direction);
        choice(&mut self.text_line_join, JOIN, &d.text_line_join);
        choice(&mut self.text_line_cap, CAP, &d.text_line_cap);
        choice(&mut self.background_fill, BG_FILL, &d.background_fill);
        choice(&mut self.shape_line_join, JOIN, &d.shape_line_join);
        choice(&mut self.shape_line_cap, CAP, &d.shape_line_cap);
        real(&mut self.text_miter_limit, 1.0, 100.0, d.text_miter_limit);
        real(&mut self.shape_miter_limit, 1.0, 100.0, d.shape_miter_limit);
    }
}

/// 레이블 하나의 이름과 색.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LabelColor {
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
}

impl Default for LabelColor {
    fn default() -> Self {
        Self {
            name: String::new(),
            color: "#808080".into(),
        }
    }
}

/// 설정 ▸ 레이블: 16가지 레이블의 이름과 색(레이블의 소문자 영어 이름이 열쇠, `violet`)과 레이블 기본값.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LabelPrefs {
    pub colors: BTreeMap<String, LabelColor>,
    pub defaults: LabelDefaults,
}

impl Default for LabelPrefs {
    fn default() -> Self {
        Self {
            colors: Label::ALL
                .iter()
                .map(|l| (label_id(*l), default_label_color(*l)))
                .collect(),
            defaults: LabelDefaults::default(),
        }
    }
}

/// [`LabelPrefs::colors`]의 열쇠(`violet`, `iris`, …).
pub fn label_id(label: Label) -> String {
    label.name().to_ascii_lowercase()
}

fn default_label_color(label: Label) -> LabelColor {
    LabelColor {
        name: label.title().into(),
        color: hex(label.rgb()),
    }
}

/// `#rrggbb`.
pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// `#rrggbb`(또는 `rrggbb`) → 바이트.
pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
    katarina_core::HexColor::parse(text).map(|c| c.0)
}

/// 레이블 이름의 최대 길이(글자).
const LABEL_NAME_MAX: usize = 64;

impl LabelPrefs {
    /// 레이블의 색(사용자가 고른 색, 없으면 원래 색).
    pub fn rgb(&self, label: Label) -> [u8; 3] {
        self.colors
            .get(&label_id(label))
            .and_then(|c| parse_hex(&c.color))
            .unwrap_or_else(|| label.rgb())
    }

    /// 레이블의 이름(비었으면 원래 이름). 원래 이름 그대로면(설정 파일에는 한국어로 남는다) 지금 언어로 보인다.
    pub fn name(&self, label: Label) -> String {
        let name = self
            .colors
            .get(&label_id(label))
            .map(|c| c.name.trim())
            .filter(|n| !n.is_empty())
            .unwrap_or(label.title());
        if name == label.title() { t_dyn(name) } else { name }.to_string()
    }

    /// 16가지가 모두 있고 색이 올바르며 이름이 너무 길지 않게.
    fn clamp(&mut self) {
        for label in Label::ALL {
            let c = self
                .colors
                .entry(label_id(label))
                .or_insert_with(|| default_label_color(label));
            if parse_hex(&c.color).is_none() {
                c.color = hex(label.rgb());
            }
            c.name = c.name.chars().take(LABEL_NAME_MAX).collect();
        }
        self.colors.retain(|k, _| Label::ALL.iter().any(|l| label_id(*l) == *k));
    }
}

/// 설정 ▸ 미디어. "프록시 사용"은 보기 ▸ 프록시 전환과 같은 [`crate::prefs::Prefs::proxies`]다.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaPrefs {
    /// "불확정 미디어 타임베이스"([`TIMEBASE`]): 앞으로 가져오는 사진과 이미지 시퀀스의 프레임 레이트.
    pub indeterminate_timebase: String,
    /// "타임코드"([`TIMECODE`]).
    pub timecode: String,
    /// "프레임 수"([`FRAME_COUNT`]).
    pub frame_count: String,
    /// "기본 미디어 비율"([`SCALING`]): 시퀀스에 놓는 클립의 비율(저장만 한다. 놓는 클립은 늘 프레임에 맞춘다).
    pub default_media_scaling: String,
    pub write_xmp_id: bool,
    pub validate_content_credentials: bool,
    pub write_clip_markers_to_xmp: bool,
    pub enable_xmp_linking: bool,
    pub include_captions_on_import: bool,
    pub allow_duplicate_media: bool,
    pub create_folder_for_imported_projects: bool,
    pub auto_hide_dependent_clips: bool,
    pub import_image_sequences: bool,
    /// 증가하는 파일 ▸ "증가 중인 파일 자동 새로 고침"과 그 간격(초).
    pub refresh_growing_files: bool,
    pub resume_growing_playback: bool,
    pub growing_refresh_seconds: u32,
    pub hardware_decoding: bool,
    pub prores_hardware_encoding: bool,
}

impl Default for MediaPrefs {
    fn default() -> Self {
        Self {
            indeterminate_timebase: "29.97df".into(),
            timecode: "useMediaSource".into(),
            frame_count: "startAt0".into(),
            default_media_scaling: "none".into(),
            write_xmp_id: false,
            validate_content_credentials: true,
            write_clip_markers_to_xmp: false,
            enable_xmp_linking: false,
            include_captions_on_import: true,
            allow_duplicate_media: false,
            create_folder_for_imported_projects: false,
            auto_hide_dependent_clips: false,
            import_image_sequences: false,
            refresh_growing_files: true,
            resume_growing_playback: false,
            growing_refresh_seconds: 60,
            hardware_decoding: true,
            prores_hardware_encoding: true,
        }
    }
}

impl MediaPrefs {
    /// "불확정 미디어 타임베이스"의 프레임 레이트(`num/den`). 드롭 프레임과 논드롭 프레임은 빠르기가 같다(FilmCraft
    /// `timebase_rate`와 같다).
    pub fn timebase(&self) -> (u32, u32) {
        match self.indeterminate_timebase.as_str() {
            "23.976" => (24_000, 1001),
            "24" => (24, 1),
            "25" => (25, 1),
            "30" => (30, 1),
            "50" => (50, 1),
            "59.94" | "59.94df" => (60_000, 1001),
            "60" => (60, 1),
            _ => (30_000, 1001),
        }
    }

    fn clamp(&mut self) {
        let d = Self::default();
        choice(&mut self.indeterminate_timebase, TIMEBASE, &d.indeterminate_timebase);
        choice(&mut self.timecode, TIMECODE, &d.timecode);
        choice(&mut self.frame_count, FRAME_COUNT, &d.frame_count);
        choice(&mut self.default_media_scaling, SCALING, &d.default_media_scaling);
        self.growing_refresh_seconds = self.growing_refresh_seconds.clamp(1, 3600);
    }
}

/// 설정 ▸ 미디어 캐시.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaCachePrefs {
    /// 미디어 캐시 파일의 위치. 비면 앱 데이터 폴더의 `Media Cache`.
    pub location: String,
    pub save_next_to_media: bool,
    /// 미디어 캐시 데이터베이스의 위치. 비면 파일 위치와 같다.
    pub database_location: String,
    /// "정책"([`CACHE_MGMT`]).
    pub management: String,
    pub older_than_days: u32,
    pub max_size_gb: u32,
}

impl Default for MediaCachePrefs {
    fn default() -> Self {
        Self {
            location: String::new(),
            save_next_to_media: false,
            database_location: String::new(),
            management: "never".into(),
            older_than_days: 90,
            max_size_gb: 92,
        }
    }
}

impl MediaCachePrefs {
    fn clamp(&mut self) {
        choice(&mut self.management, CACHE_MGMT, "never");
        self.older_than_days = self.older_than_days.clamp(1, 3650);
        self.max_size_gb = self.max_size_gb.clamp(1, 100_000);
    }
}

/// 설정 ▸ 메모리.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryPrefs {
    /// "다른 응용 프로그램용 예약 RAM"(GB).
    pub ram_reserved_gb: u32,
    /// "모니터 및 썸네일용 프레임 캐시"(MB).
    pub frame_cache_mb: u32,
}

impl Default for MemoryPrefs {
    fn default() -> Self {
        Self {
            ram_reserved_gb: 4,
            frame_cache_mb: 768,
        }
    }
}

impl MemoryPrefs {
    fn clamp(&mut self) {
        self.ram_reserved_gb = self.ram_reserved_gb.clamp(1, 1024);
        self.frame_cache_mb = self.frame_cache_mb.clamp(64, 65_536);
    }
}

/// 설정 ▸ 재생.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackPrefs {
    /// "프리롤"·"포스트롤"(초): 재생 헤드 주변 재생과 트림 모니터의 반복 재생(그 재생이 없어 저장만 한다).
    pub preroll_seconds: f64,
    pub lined_script_preroll_seconds: f64,
    pub postroll_seconds: f64,
    /// "여러 프레임 앞/뒤로 이동"(프레임).
    pub step_many_frames: u32,
    pub pause_encoder_queue: bool,
    /// "외부 비디오 출력 사용": 뒤에 아무것도 없어 늘 흐리게 그린다(FilmCraft와 같다).
    pub enable_transmit: bool,
    pub disable_video_in_background: bool,
    pub draft_decode: bool,
    /// "하드웨어 디코딩"([`HW_DECODE`]).
    pub hardware_decoding: String,
}

impl Default for PlaybackPrefs {
    fn default() -> Self {
        Self {
            preroll_seconds: 3.0,
            lined_script_preroll_seconds: 0.5,
            postroll_seconds: 2.0,
            step_many_frames: 5,
            pause_encoder_queue: true,
            enable_transmit: false,
            disable_video_in_background: true,
            draft_decode: false,
            hardware_decoding: "auto".into(),
        }
    }
}

impl PlaybackPrefs {
    fn clamp(&mut self) {
        let d = Self::default();
        real(&mut self.preroll_seconds, 0.0, 60.0, d.preroll_seconds);
        real(
            &mut self.lined_script_preroll_seconds,
            0.0,
            5.0,
            d.lined_script_preroll_seconds,
        );
        real(&mut self.postroll_seconds, 0.0, 60.0, d.postroll_seconds);
        self.step_many_frames = self.step_many_frames.clamp(1, 1000);
        choice(&mut self.hardware_decoding, HW_DECODE, &d.hardware_decoding);
    }
}

/// 설정 ▸ 플러그인.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginPrefs {
    pub developer_mode: bool,
}

/// 설정 ▸ 타임라인. "재생 헤드 따라 선택"은 시퀀스 메뉴와 같은 [`crate::prefs::Prefs::selection_follows_playhead`]다.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimelinePrefs {
    /// "비디오 전환 기본 길이"와 단위([`DURATION_UNITS`]).
    pub video_transition_duration: f64,
    pub video_transition_unit: String,
    /// "오디오 전환 기본 길이"와 단위.
    pub audio_transition_duration: f64,
    pub audio_transition_unit: String,
    /// "스틸 이미지 기본 길이"와 단위.
    pub still_image_duration: f64,
    pub still_image_unit: String,
    /// "타임라인 재생 자동 스크롤"([`AUTO_SCROLL`]).
    pub auto_scroll: String,
    /// "타임라인 마우스 스크롤"([`MOUSE_SCROLL`]): 휠이 트랙을 세로로 넘기는지 시간을 가로로 넘기는지.
    pub mouse_scrolling: String,
    /// 기본 오디오 트랙(미디어 종류마다, [`TRACKS`]).
    pub mono_media_tracks: String,
    pub stereo_media_tracks: String,
    pub surround_media_tracks: String,
    pub multichannel_mono_media_tracks: String,
    pub focus_timeline_on_edit: bool,
    /// "스냅 사용 시 타임라인에서 재생 헤드 스냅".
    pub snap_playhead: bool,
    /// "재생 끝에서 다시 재생 시 처음으로 돌아가기".
    pub return_to_beginning: bool,
    pub out_of_sync_unlinked: bool,
    /// "미리 보기 렌더 후 재생".
    pub play_after_rendering: bool,
    /// "클립 불일치 경고 대화 상자 표시"(그 대화 상자가 없어 저장만 한다).
    pub clip_mismatch_warning: bool,
    pub match_frame_sets_in: bool,
    pub restore_open_sequences: bool,
    pub add_tracks_automatically: bool,
    /// "타임라인에 놓은 파일을 타임라인에 바로 배치"(파일 끌어 놓기가 없어 저장만 한다).
    pub drop_import_to_timeline: bool,
}

impl Default for TimelinePrefs {
    fn default() -> Self {
        Self {
            video_transition_duration: 30.0,
            video_transition_unit: "frames".into(),
            audio_transition_duration: 1.0,
            audio_transition_unit: "seconds".into(),
            still_image_duration: 5.0,
            still_image_unit: "seconds".into(),
            auto_scroll: "pageScroll".into(),
            mouse_scrolling: "vertical".into(),
            mono_media_tracks: "useFile".into(),
            stereo_media_tracks: "useFile".into(),
            surround_media_tracks: "useFile".into(),
            multichannel_mono_media_tracks: "useFile".into(),
            focus_timeline_on_edit: false,
            snap_playhead: true,
            return_to_beginning: true,
            out_of_sync_unlinked: false,
            play_after_rendering: true,
            clip_mismatch_warning: true,
            match_frame_sets_in: false,
            restore_open_sequences: true,
            add_tracks_automatically: true,
            drop_import_to_timeline: true,
        }
    }
}

/// 길이 항목 하나(값과 단위)를 범위 안으로: 프레임은 1–100000의 정수, 초는 0.01–3600.
fn clamp_duration(value: &mut f64, unit: &mut String, default: (f64, &str)) {
    choice(unit, DURATION_UNITS, default.1);
    if !value.is_finite() {
        *value = default.0;
    }
    *value = if unit == "frames" {
        value.round().clamp(1.0, 100_000.0)
    } else {
        value.clamp(0.01, 3600.0)
    };
}

/// 길이 항목(값과 단위)을 코어의 길이로.
fn length(value: f64, unit: &str) -> Length {
    if unit == "frames" {
        Length::Frames(value.round() as i64)
    } else {
        Length::Seconds(value)
    }
}

impl TimelinePrefs {
    fn clamp(&mut self) {
        let d = Self::default();
        clamp_duration(
            &mut self.video_transition_duration,
            &mut self.video_transition_unit,
            (d.video_transition_duration, &d.video_transition_unit),
        );
        clamp_duration(
            &mut self.audio_transition_duration,
            &mut self.audio_transition_unit,
            (d.audio_transition_duration, &d.audio_transition_unit),
        );
        clamp_duration(
            &mut self.still_image_duration,
            &mut self.still_image_unit,
            (d.still_image_duration, &d.still_image_unit),
        );
        choice(&mut self.auto_scroll, AUTO_SCROLL, &d.auto_scroll);
        choice(&mut self.mouse_scrolling, MOUSE_SCROLL, &d.mouse_scrolling);
        choice(&mut self.mono_media_tracks, TRACKS, &d.mono_media_tracks);
        choice(&mut self.stereo_media_tracks, TRACKS, &d.stereo_media_tracks);
        choice(&mut self.surround_media_tracks, TRACKS, &d.surround_media_tracks);
        choice(
            &mut self.multichannel_mono_media_tracks,
            TRACKS,
            &d.multichannel_mono_media_tracks,
        );
    }
}

/// 설정 ▸ 트림.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrimPrefs {
    /// "큰 트림 오프셋"(프레임): 여러 프레임 트림 명령과 트림 모니터의 ±단추.
    pub large_trim_offset: u32,
    /// 오디오의 큰 트림 오프셋(오디오 시간 단위).
    pub large_trim_offset_audio: u32,
    /// "수정 키 없이 선택 도구로 롤 및 리플 트림 선택 허용".
    pub selection_tool_roll_ripple: bool,
    pub tool_changes_trim_type: bool,
    pub shift_overlapping_clips: bool,
    pub ripple_adds_edits: bool,
    /// "재생 헤드 위치로 트림 모니터 루프 재생 결정"(트림 모니터에 반복 재생이 없어 저장만 한다).
    pub playhead_determines_loop: bool,
    pub dynamic_ripple_updates: bool,
}

impl Default for TrimPrefs {
    fn default() -> Self {
        Self {
            large_trim_offset: 5,
            large_trim_offset_audio: 100,
            selection_tool_roll_ripple: false,
            tool_changes_trim_type: true,
            shift_overlapping_clips: false,
            ripple_adds_edits: false,
            playhead_determines_loop: false,
            dynamic_ripple_updates: true,
        }
    }
}

impl TrimPrefs {
    fn clamp(&mut self) {
        self.large_trim_offset = self.large_trim_offset.clamp(1, 1000);
        self.large_trim_offset_audio = self.large_trim_offset_audio.clamp(1, 100_000);
    }
}

/// 설정 창의 범주들(자동 저장을 뺀 것. 자동 저장은 원래 자리의 [`crate::prefs::Prefs::auto_save`]다).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(deserialize_with = "lenient")]
    pub general: GeneralPrefs,
    #[serde(deserialize_with = "lenient")]
    pub appearance: AppearancePrefs,
    #[serde(deserialize_with = "lenient")]
    pub audio: AudioPrefs,
    #[serde(deserialize_with = "lenient")]
    pub audio_hardware: AudioHardwarePrefs,
    #[serde(deserialize_with = "lenient")]
    pub color: ColorPrefs,
    #[serde(deserialize_with = "lenient")]
    pub graphics: GraphicsPrefs,
    #[serde(deserialize_with = "lenient")]
    pub labels: LabelPrefs,
    #[serde(deserialize_with = "lenient")]
    pub media: MediaPrefs,
    #[serde(deserialize_with = "lenient")]
    pub media_cache: MediaCachePrefs,
    #[serde(deserialize_with = "lenient")]
    pub memory: MemoryPrefs,
    #[serde(deserialize_with = "lenient")]
    pub playback: PlaybackPrefs,
    #[serde(deserialize_with = "lenient")]
    pub plugins: PluginPrefs,
    #[serde(deserialize_with = "lenient")]
    pub timeline: TimelinePrefs,
    #[serde(deserialize_with = "lenient")]
    pub trim: TrimPrefs,
}

/// 범주 하나를 읽는다. 형식이 틀린 항목은 기본값으로 두고 나머지 항목은 살린다(범주 하나의 값 하나가 틀렸다고 설정
/// 파일 전체를 기본값으로 읽지 않게).
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Serialize + DeserializeOwned,
{
    use serde_json::Value;
    let input = Value::deserialize(deserializer)?;
    if let Ok(value) = T::deserialize(&input) {
        return Ok(value);
    }
    let mut merged = serde_json::to_value(T::default()).unwrap_or_default();
    if let (Value::Object(fields), Value::Object(input)) = (&mut merged, input) {
        for (key, value) in input {
            let old = fields.insert(key.clone(), value);
            if T::deserialize(&Value::Object(fields.clone())).is_err() {
                match old {
                    Some(old) => fields.insert(key, old),
                    None => fields.remove(&key),
                };
            }
        }
    }
    Ok(T::deserialize(&merged).unwrap_or_default())
}

impl Settings {
    /// 모르는 값은 기본값으로, 범위를 벗어난 값은 범위 안으로.
    pub fn clamp(&mut self) {
        self.general.clamp();
        self.appearance.clamp();
        self.audio.clamp();
        self.audio_hardware.clamp();
        self.color.clamp();
        self.graphics.clamp();
        self.labels.clamp();
        self.media.clamp();
        self.media_cache.clamp();
        self.memory.clamp();
        self.playback.clamp();
        self.timeline.clamp();
        self.trim.clamp();
    }

    /// 코어의 편집 기본값: 설정 ▸ 타임라인의 기본 길이와 설정 ▸ 레이블의 레이블 기본값.
    pub fn edit_defaults(&self) -> EditDefaults {
        let t = &self.timeline;
        EditDefaults {
            still: length(t.still_image_duration, &t.still_image_unit),
            video_transition: length(t.video_transition_duration, &t.video_transition_unit),
            audio_transition: length(t.audio_transition_duration, &t.audio_transition_unit),
            labels: self.labels.defaults,
        }
    }
}
