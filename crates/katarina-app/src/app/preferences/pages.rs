//! 설정 창 쪽마다의 항목(FilmCraft `crates/engine/src/settings/schema.rs`의 `CATEGORIES`와 같은 순서, 컨트롤, 이름).
//!
//! 열쇠는 설정 파일(`preferences.json`)의 경로다: `timeline.still_image_duration`은 `timeline` 범주의
//! `still_image_duration`, `proxies`처럼 점이 없으면 파일 맨 위의 항목이다.

use katarina_i18n::tn;

use crate::menu::PrefsPage;
use crate::prefs::{self, Options};

/// 컨트롤의 종류.
#[derive(Clone, Copy)]
pub(super) enum Kind {
    Bool,
    /// 정수: 범위와 단위.
    Int {
        min: f64,
        max: f64,
        unit: &'static str,
    },
    /// 실수: 범위, 보이는 소수 자리, 단위.
    Float {
        min: f64,
        max: f64,
        decimals: usize,
        unit: &'static str,
    },
    Choice(Options),
    /// 단위(`frames`·`seconds`)를 열쇠 `unit_key`의 목록에서 고르는 길이.
    Duration {
        unit_key: &'static str,
    },
    /// 폴더. 비면 기본 위치.
    Path,
    /// `#rrggbb`.
    Color,
    /// 글꼴 패밀리 이름.
    Font,
    /// 오디오 장치(이 컴퓨터가 알려 주는 것).
    Device(Devices),
    /// 16가지 레이블 가운데 하나.
    Label,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Devices {
    Hosts,
    Inputs,
    Outputs,
}

#[derive(Clone, Copy)]
pub(super) struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// 앞 항목 아래에 들여 쓴다.
    pub indent: bool,
    /// 이 켜고 끄는 항목이 켜져 있을 때만 고칠 수 있다.
    pub enabled_by: Option<&'static str>,
    /// 뒤에 아무것도 없어 늘 흐리게 그린다("아직 사용할 수 없는 설정입니다."). 값은 남는다.
    pub unavailable: bool,
}

/// 쪽이 직접 그리는 부분.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Custom {
    /// 모양 모드와 밝은·어두운 테마 카드.
    AppearanceModes,
    /// 출력 매핑 설명(장치 채널 수).
    OutputMapping,
    /// 자동 저장 폴더와 마지막 저장 시각.
    AutoSaveStatus,
    /// 레이블 16가지의 이름과 색.
    LabelColors,
    /// 미디어 캐시의 위치와 크기.
    MediaCacheInfo,
}

#[derive(Clone, Copy)]
pub(super) enum Row {
    Field(Field),
    /// 제목이 붙은 묶음 상자.
    Group(&'static str, &'static [Row]),
    Note(&'static str),
    /// 미디어 캐시 ▸ 삭제….
    CleanCache,
    Custom(Custom),
}

const fn f(key: &'static str, label: &'static str, kind: Kind) -> Row {
    Row::Field(Field {
        key,
        label,
        kind,
        indent: false,
        enabled_by: None,
        unavailable: false,
    })
}

const fn b(key: &'static str, label: &'static str) -> Row {
    f(key, label, Kind::Bool)
}

const fn sub(key: &'static str, label: &'static str, kind: Kind, by: &'static str) -> Row {
    Row::Field(Field {
        key,
        label,
        kind,
        indent: true,
        enabled_by: Some(by),
        unavailable: false,
    })
}

const fn pending(key: &'static str, label: &'static str) -> Row {
    Row::Field(Field {
        key,
        label,
        kind: Kind::Bool,
        indent: false,
        enabled_by: None,
        unavailable: true,
    })
}

const fn int(min: f64, max: f64, unit: &'static str) -> Kind {
    Kind::Int { min, max, unit }
}

const fn float(min: f64, max: f64, decimals: usize, unit: &'static str) -> Kind {
    Kind::Float {
        min,
        max,
        decimals,
        unit,
    }
}

const GENERAL: &[Row] = &[
    f(
        "general.interface_language",
        tn!("인터페이스 언어"),
        Kind::Choice(prefs::LANGUAGES),
    ),
    f("general.at_startup", tn!("시작 시"), Kind::Choice(prefs::STARTUP)),
    f(
        "general.when_opening_project",
        tn!("프로젝트 열 때"),
        Kind::Choice(prefs::OPENING),
    ),
    Row::Group(
        tn!("빈"),
        &[
            f(
                "general.bins_double_click",
                tn!("더블클릭"),
                Kind::Choice(prefs::BIN_OPEN),
            ),
            f("general.bins_cmd_double_click", "+ Cmd", Kind::Choice(prefs::BIN_OPEN)),
            f("general.bins_opt_double_click", "+ Opt", Kind::Choice(prefs::BIN_OPEN)),
        ],
    ),
    Row::Group(
        tn!("프로젝트"),
        &[
            f(
                "general.projects_double_click",
                tn!("더블클릭"),
                Kind::Choice(prefs::PROJECT_OPEN),
            ),
            f(
                "general.projects_opt_double_click",
                "+ Opt",
                Kind::Choice(prefs::PROJECT_OPEN),
            ),
        ],
    ),
    b("general.show_event_indicator", tn!("이벤트 표시기 표시")),
    b("general.show_tool_tips", tn!("도구 설명 표시")),
    sub(
        "general.show_rich_tool_tips",
        tn!("상세 도구 설명 표시"),
        Kind::Bool,
        "general.show_tool_tips",
    ),
    b(
        "general.show_workspace_reset_warning",
        tn!("더블 클릭 시 작업 영역 재설정 경고 표시"),
    ),
    b(
        "general.show_project_load_errors",
        tn!("프로젝트 로드 오류 대화 상자 표시"),
    ),
    b(
        "general.show_compatibility_issues",
        tn!("시작 시 시스템 호환성 문제 표시"),
    ),
    b(
        "general.show_project_bin_in_tab",
        tn!("프로젝트 패널 탭에 \"프로젝트:\" 및 \"빈:\" 표시"),
    ),
    b("general.show_mask_tracker_preview", tn!("마스크 추적기 미리 보기 표시")),
];

const APPEARANCE: &[Row] = &[
    Row::Custom(Custom::AppearanceModes),
    b("appearance.accessible_contrast", tn!("접근성 색상 대비")),
    f("appearance.highlight_color", tn!("밝은 영역 색상"), Kind::Color),
    f("appearance.ui_scale", tn!("UI 배율"), Kind::Choice(prefs::UI_SCALES)),
    b("appearance.animations", tn!("확대/축소, 스크롤 및 메뉴 애니메이션")),
];

const AUDIO: &[Row] = &[
    f(
        "audio.automatch_time",
        tn!("자동 일치 시간"),
        float(0.0, 30.0, 3, tn!("초")),
    ),
    f(
        "audio.mixdown_type",
        tn!("5.1 믹스다운 유형"),
        Kind::Choice(prefs::MIXDOWN),
    ),
    f(
        "audio.large_volume_adjustment",
        tn!("큰 볼륨 조정"),
        float(0.0, 96.0, 0, "dB"),
    ),
    b(
        "audio.sum_to_mono_in_source",
        tn!("소스 모니터에서 다채널 출력을 모노로 합산"),
    ),
    b(
        "audio.scrub_audio",
        tn!("소스 및 프로그램 모니터에서 스크러빙 시 오디오 재생"),
    ),
    b("audio.maintain_pitch_shuttling", tn!("셔틀 시 피치 유지")),
    b("audio.mute_input_during_recording", tn!("타임라인 녹음 중 입력 음소거")),
    b("audio.generate_waveforms_on_import", tn!("가져오기 중 파형 자동 생성")),
    b(
        "audio.multithreaded_waveforms",
        tn!("멀티스레딩으로 파형 생성 및 오디오 컨폼"),
    ),
    b("audio.render_audio_with_video", tn!("비디오 렌더 시 오디오도 렌더")),
    b("audio.auto_tag_audio_types", tn!("타임라인의 오디오 유형 자동 태그")),
    b("audio.always_override_audio_tags", tn!("항상 오디오 태그 재정의")),
    Row::Group(
        tn!("자동화 키프레임 최적화"),
        &[
            b("audio.linear_keyframe_thinning", tn!("선형 키프레임 줄이기")),
            b("audio.minimum_time_interval_thinning", tn!("최소 시간 간격 줄이기")),
            sub(
                "audio.minimum_time_ms",
                tn!("최소 시간"),
                int(1.0, 10_000.0, tn!("밀리초")),
                "audio.minimum_time_interval_thinning",
            ),
        ],
    ),
    Row::Group(
        tn!("Audition에서 편집 파일 렌더 위치:"),
        &[f(
            "audio.edit_in_audition_location",
            tn!("위치"),
            Kind::Choice(prefs::AUDITION),
        )],
    ),
];

const AUDIO_HARDWARE: &[Row] = &[
    f(
        "audio_hardware.device_class",
        tn!("장치 클래스"),
        Kind::Device(Devices::Hosts),
    ),
    f(
        "audio_hardware.default_input",
        tn!("기본 입력"),
        Kind::Device(Devices::Inputs),
    ),
    f(
        "audio_hardware.default_output",
        tn!("기본 출력"),
        Kind::Device(Devices::Outputs),
    ),
    f(
        "audio_hardware.buffer_size",
        tn!("I/O 버퍼 크기"),
        Kind::Choice(prefs::BUFFERS),
    ),
    f(
        "audio_hardware.sample_rate",
        tn!("샘플 레이트"),
        Kind::Choice(prefs::RATES),
    ),
    b(
        "audio_hardware.force_document_rate",
        tn!("하드웨어를 문서 샘플 속도로 강제 시도"),
    ),
    Row::Group(
        tn!("출력 매핑"),
        &[
            f(
                "audio_hardware.map_left",
                tn!("왼쪽 채널을 장치 출력으로"),
                int(0.0, 63.0, ""),
            ),
            f(
                "audio_hardware.map_right",
                tn!("오른쪽 채널을 장치 출력으로"),
                int(0.0, 63.0, ""),
            ),
            Row::Custom(Custom::OutputMapping),
        ],
    ),
];

const AUTO_SAVE: &[Row] = &[
    Row::Group(
        tn!("로컬 프로젝트"),
        &[
            b("auto_save.enabled", tn!("프로젝트 자동 저장")),
            sub(
                "auto_save.interval_minutes",
                tn!("자동 저장 간격"),
                int(1.0, 1440.0, tn!("분")),
                "auto_save.enabled",
            ),
            sub(
                "auto_save.max_versions",
                tn!("최대 프로젝트 버전 수"),
                int(1.0, 1000.0, ""),
                "auto_save.enabled",
            ),
            sub(
                "auto_save.save_current_project",
                tn!("자동 저장 시 현재 프로젝트도 저장"),
                Kind::Bool,
                "auto_save.enabled",
            ),
        ],
    ),
    Row::Group(
        tn!("충돌 복구"),
        &[
            b("auto_save.recovery_journal", tn!("저장 안 된 변경 사항의 복구본 유지")),
            sub(
                "auto_save.recovery_interval_seconds",
                tn!("최소 업데이트 간격"),
                int(1.0, 600.0, tn!("초")),
                "auto_save.recovery_journal",
            ),
            Row::Note(tn!(
                "변경 사항은 편집 직후 백그라운드에서 복사됩니다. Katarina가 비정상 종료되면 다음 실행 시 복구할 수 \
                 있습니다."
            )),
            Row::Custom(Custom::AutoSaveStatus),
        ],
    ),
];

const COLOR: &[Row] = &[
    Row::Group(
        tn!("디스플레이 색상 설정"),
        &[
            b("color.display_color_management", tn!("디스플레이 색상 관리")),
            b("color.extended_dynamic_range", tn!("확장 다이내믹 레인지 모니터링")),
            f(
                "color.hdr_graphics_white",
                tn!("HDR 그래픽 흰색(Nits)"),
                Kind::Choice(prefs::HDR_WHITE),
            ),
        ],
    ),
    // FilmCraft는 색 보정 패널의 설정 탭을 가리키지만, Katarina의 색 관리는 시퀀스 설정과 푸티지 해석에 있다.
    Row::Note(tn!(
        "색 관리 매개변수는 시퀀스 설정과 푸티지 해석에서 변경할 수 있습니다."
    )),
];

const GRAPHICS: &[Row] = &[
    Row::Group(
        tn!("텍스트"),
        &[
            b("graphics.ligatures", tn!("합자")),
            b("graphics.hindi_digits", tn!("힌디어 숫자")),
            b("graphics.smart_quotes", tn!("스마트 따옴표")),
            f(
                "graphics.paragraph_direction",
                tn!("기본 단락 방향"),
                Kind::Choice(prefs::DIRECTION),
            ),
            f(
                "graphics.text_line_join",
                tn!("선 연결 모양"),
                Kind::Choice(prefs::JOIN),
            ),
            f(
                "graphics.text_miter_limit",
                tn!("마이터 한계"),
                float(1.0, 100.0, 1, ""),
            ),
            f("graphics.text_line_cap", tn!("선 끝 모양"), Kind::Choice(prefs::CAP)),
            f(
                "graphics.background_fill",
                tn!("배경 채우기"),
                Kind::Choice(prefs::BG_FILL),
            ),
            f("graphics.default_font", tn!("기본 자막 및 텍스트 글꼴"), Kind::Font),
            f("graphics.missing_font_replacement", tn!("누락된 글꼴 대체"), Kind::Font),
            f("graphics.emoji_font", tn!("기본 이모지 글꼴"), Kind::Font),
        ],
    ),
    Row::Group(
        tn!("모양"),
        &[
            f(
                "graphics.shape_line_join",
                tn!("선 연결 모양"),
                Kind::Choice(prefs::JOIN),
            ),
            f(
                "graphics.shape_miter_limit",
                tn!("마이터 한계"),
                float(1.0, 100.0, 1, ""),
            ),
            f("graphics.shape_line_cap", tn!("선 끝 모양"), Kind::Choice(prefs::CAP)),
        ],
    ),
    Row::Group(
        tn!("폐쇄 자막"),
        &[
            f("graphics.caption_font", tn!("기본 폐쇄 자막 글꼴"), Kind::Font),
            b("graphics.caption_monospace_only", tn!("고정폭만")),
            b(
                "graphics.cea708_wide",
                tn!("내장 CEA-708 자막을 항상 와이드 비율로 가져오기"),
            ),
        ],
    ),
];

const LABELS: &[Row] = &[
    Row::Custom(Custom::LabelColors),
    Row::Group(
        tn!("레이블 기본값"),
        &[
            f("labels.defaults.movie", tn!("동영상(오디오 및 비디오)"), Kind::Label),
            f("labels.defaults.video", tn!("비디오"), Kind::Label),
            f("labels.defaults.audio", tn!("오디오"), Kind::Label),
            f("labels.defaults.still", tn!("정지"), Kind::Label),
            f("labels.defaults.sequence", tn!("시퀀스"), Kind::Label),
            f("labels.defaults.dynamic_link", "Dynamic Link", Kind::Label),
            f("labels.defaults.bin", tn!("빈"), Kind::Label),
            f("labels.defaults.captions", tn!("자막"), Kind::Label),
        ],
    ),
];

const MEDIA: &[Row] = &[
    f(
        "media.indeterminate_timebase",
        tn!("불확정 미디어 타임베이스"),
        Kind::Choice(prefs::TIMEBASE),
    ),
    f("media.timecode", tn!("타임코드"), Kind::Choice(prefs::TIMECODE)),
    f("media.frame_count", tn!("프레임 수"), Kind::Choice(prefs::FRAME_COUNT)),
    f(
        "media.default_media_scaling",
        tn!("기본 미디어 비율"),
        Kind::Choice(prefs::SCALING),
    ),
    b("media.write_xmp_id", tn!("가져올 때 파일에 XMP ID 쓰기")),
    b(
        "media.validate_content_credentials",
        tn!("가져올 때 콘텐츠 자격 증명 확인"),
    ),
    b("media.write_clip_markers_to_xmp", tn!("클립 마커를 XMP에 쓰기")),
    b("media.enable_xmp_linking", tn!("클립 및 XMP 메타데이터 연결 사용")),
    b("media.include_captions_on_import", tn!("가져올 때 자막 포함")),
    b("proxies", tn!("프록시 사용")),
    b(
        "media.allow_duplicate_media",
        tn!("프로젝트 가져오기 시 중복 미디어 허용"),
    ),
    b(
        "media.create_folder_for_imported_projects",
        tn!("가져온 프로젝트용 폴더 만들기"),
    ),
    b("media.auto_hide_dependent_clips", tn!("종속 클립 자동 숨기기")),
    b(
        "media.import_image_sequences",
        tn!("번호가 매겨진 스틸을 이미지 시퀀스로 가져오기"),
    ),
    Row::Group(
        tn!("증가하는 파일"),
        &[
            b("media.refresh_growing_files", tn!("증가 중인 파일 자동 새로 고침")),
            b(
                "media.resume_growing_playback",
                tn!("소스 모니터에서 증가 중인 파일 재생 자동 재개"),
            ),
            sub(
                "media.growing_refresh_seconds",
                tn!("증가 중인 파일 새로 고침 간격"),
                int(1.0, 3600.0, tn!("초")),
                "media.refresh_growing_files",
            ),
        ],
    ),
    b("media.hardware_decoding", tn!("하드웨어 가속 디코딩 사용(재시작 필요)")),
    b(
        "media.prores_hardware_encoding",
        tn!("가능한 경우 ProRes 하드웨어 가속 인코딩 사용"),
    ),
];

const MEDIA_CACHE: &[Row] = &[
    Row::Group(
        tn!("미디어 캐시 파일"),
        &[
            f("media_cache.location", tn!("위치"), Kind::Path),
            b(
                "media_cache.save_next_to_media",
                tn!("가능하면 .cfa 및 .pek 미디어 캐시 파일을 원본 옆에 저장"),
            ),
            Row::CleanCache,
            Row::Custom(Custom::MediaCacheInfo),
        ],
    ),
    Row::Group(
        tn!("미디어 캐시 데이터베이스"),
        &[f("media_cache.database_location", tn!("위치"), Kind::Path)],
    ),
    Row::Group(
        tn!("미디어 캐시 관리"),
        &[
            f("media_cache.management", tn!("정책"), Kind::Choice(prefs::CACHE_MGMT)),
            f(
                "media_cache.older_than_days",
                tn!("다음보다 오래된 파일 삭제"),
                int(1.0, 3650.0, tn!("일")),
            ),
            f(
                "media_cache.max_size_gb",
                tn!("캐시가 다음을 초과하면 오래된 파일 삭제"),
                int(1.0, 100_000.0, "GB"),
            ),
        ],
    ),
    Row::Note(tn!(
        "미디어 캐시에는 저장되지 않은 프로젝트의 렌더 미리 보기 등 Katarina가 다시 만들 수 있는 파일이 있습니다. \
         삭제해도 안전하며 필요 시 Katarina가 다시 생성합니다."
    )),
];

const MEMORY: &[Row] = &[
    f(
        "memory.ram_reserved_gb",
        tn!("다른 응용 프로그램용 예약 RAM"),
        int(1.0, 1024.0, "GB"),
    ),
    f(
        "memory.frame_cache_mb",
        tn!("모니터 및 썸네일용 프레임 캐시"),
        int(64.0, 65_536.0, "MB"),
    ),
];

const PLAYBACK: &[Row] = &[
    f(
        "playback.preroll_seconds",
        tn!("프리롤"),
        float(0.0, 60.0, 0, tn!("초")),
    ),
    f(
        "playback.lined_script_preroll_seconds",
        tn!("대본 프리롤 재생"),
        float(0.0, 5.0, 1, tn!("초")),
    ),
    f(
        "playback.postroll_seconds",
        tn!("포스트롤"),
        float(0.0, 60.0, 0, tn!("초")),
    ),
    f(
        "playback.step_many_frames",
        tn!("여러 프레임 앞/뒤로 이동"),
        int(1.0, 1000.0, tn!("프레임")),
    ),
    b(
        "playback.pause_encoder_queue",
        tn!("재생 중 Media Encoder 대기열 일시 중지"),
    ),
    pending("playback.enable_transmit", tn!("외부 비디오 출력 사용")),
    b(
        "playback.disable_video_in_background",
        tn!("백그라운드에서 비디오 출력 끄기"),
    ),
    b(
        "playback.draft_decode",
        tn!("낮은 재생 해상도에서 드래프트 디코딩(H.264: 빠름, 일부 프레임 필터 감소)"),
    ),
    f(
        "playback.hardware_decoding",
        tn!("하드웨어 디코딩"),
        Kind::Choice(prefs::HW_DECODE),
    ),
];

const PLUGINS: &[Row] = &[
    Row::Group(tn!("플러그인"), &[b("plugins.developer_mode", tn!("개발자 모드 사용"))]),
    Row::Note(tn!(
        "설치된 플러그인이 없습니다. 변경 사항은 Katarina를 다음에 시작할 때 적용됩니다."
    )),
];

const TIMELINE: &[Row] = &[
    f(
        "timeline.video_transition_duration",
        tn!("비디오 전환 기본 길이"),
        Kind::Duration {
            unit_key: "timeline.video_transition_unit",
        },
    ),
    f(
        "timeline.audio_transition_duration",
        tn!("오디오 전환 기본 길이"),
        Kind::Duration {
            unit_key: "timeline.audio_transition_unit",
        },
    ),
    f(
        "timeline.still_image_duration",
        tn!("스틸 이미지 기본 길이"),
        Kind::Duration {
            unit_key: "timeline.still_image_unit",
        },
    ),
    f(
        "timeline.auto_scroll",
        tn!("타임라인 재생 자동 스크롤"),
        Kind::Choice(prefs::AUTO_SCROLL),
    ),
    f(
        "timeline.mouse_scrolling",
        tn!("타임라인 마우스 스크롤"),
        Kind::Choice(prefs::MOUSE_SCROLL),
    ),
    Row::Group(
        tn!("기본 오디오 트랙"),
        &[
            f(
                "timeline.mono_media_tracks",
                tn!("모노 미디어"),
                Kind::Choice(prefs::TRACKS),
            ),
            f(
                "timeline.stereo_media_tracks",
                tn!("스테레오 미디어"),
                Kind::Choice(prefs::TRACKS),
            ),
            f(
                "timeline.surround_media_tracks",
                tn!("5.1 미디어"),
                Kind::Choice(prefs::TRACKS),
            ),
            f(
                "timeline.multichannel_mono_media_tracks",
                tn!("멀티채널 모노 미디어"),
                Kind::Choice(prefs::TRACKS),
            ),
        ],
    ),
    b(
        "timeline.focus_timeline_on_edit",
        tn!("삽입/덮어쓰기 편집 시 타임라인에 포커스"),
    ),
    b(
        "timeline.snap_playhead",
        tn!("스냅 사용 시 타임라인에서 재생 헤드 스냅"),
    ),
    b(
        "timeline.return_to_beginning",
        tn!("재생 끝에서 다시 재생 시 처음으로 돌아가기"),
    ),
    b(
        "timeline.out_of_sync_unlinked",
        tn!("연결 해제된 클립의 동기화 불일치 표시"),
    ),
    b("timeline.play_after_rendering", tn!("미리 보기 렌더 후 재생")),
    b("timeline.clip_mismatch_warning", tn!("클립 불일치 경고 대화 상자 표시")),
    b("timeline.match_frame_sets_in", tn!("프레임 일치 시 시작 표시 설정")),
    b(
        "timeline.restore_open_sequences",
        tn!("프로젝트 열 때 열린 시퀀스 복원"),
    ),
    b(
        "timeline.add_tracks_automatically",
        tn!("소스 클립을 타임라인에 편집할 때 트랙 자동 추가"),
    ),
    b(
        "timeline.drop_import_to_timeline",
        tn!("타임라인에 놓은 파일을 타임라인에 바로 배치"),
    ),
    b("selection_follows_playhead", tn!("재생 헤드 따라 선택")),
];

const TRIM: &[Row] = &[
    f(
        "trim.large_trim_offset",
        tn!("큰 트림 오프셋"),
        int(1.0, 1000.0, tn!("프레임")),
    ),
    f(
        "trim.large_trim_offset_audio",
        "",
        int(1.0, 100_000.0, tn!("오디오 시간 단위")),
    ),
    b(
        "trim.selection_tool_roll_ripple",
        tn!("수정 키 없이 선택 도구로 롤 및 리플 트림 선택 허용"),
    ),
    b(
        "trim.tool_changes_trim_type",
        tn!("현재 도구로 이전 선택 편집점의 트림 유형 변경 허용"),
    ),
    b(
        "trim.shift_overlapping_clips",
        tn!("리플 트림 시 트림 지점과 겹치는 클립 이동"),
    ),
    sub(
        "trim.ripple_adds_edits",
        tn!("리플 트림 시 편집점을 추가해 양쪽 동기화 유지"),
        Kind::Bool,
        "trim.shift_overlapping_clips",
    ),
    b(
        "trim.playhead_determines_loop",
        tn!("재생 헤드 위치로 트림 모니터 루프 재생 결정"),
    ),
    b(
        "trim.dynamic_ripple_updates",
        tn!("리플 편집 중 타임라인 동적 업데이트."),
    ),
];

/// 쪽의 항목들.
pub(super) fn rows(page: PrefsPage) -> &'static [Row] {
    match page {
        PrefsPage::General => GENERAL,
        PrefsPage::Appearance => APPEARANCE,
        PrefsPage::Audio => AUDIO,
        PrefsPage::AudioHardware => AUDIO_HARDWARE,
        PrefsPage::AutoSave => AUTO_SAVE,
        PrefsPage::Color => COLOR,
        PrefsPage::Graphics => GRAPHICS,
        PrefsPage::Labels => LABELS,
        PrefsPage::Media => MEDIA,
        PrefsPage::MediaCache => MEDIA_CACHE,
        PrefsPage::Memory => MEMORY,
        PrefsPage::Playback => PLAYBACK,
        PrefsPage::Plugins => PLUGINS,
        PrefsPage::Timeline => TIMELINE,
        PrefsPage::Trim => TRIM,
    }
}

/// 쪽을 재설정…할 때 기본값으로 되돌리는 열쇠: 범주 하나와 그 쪽에 함께 있는 맨 위 항목.
pub(super) fn reset_keys(page: PrefsPage) -> &'static [&'static str] {
    match page {
        PrefsPage::General => &["general"],
        PrefsPage::Appearance => &["appearance"],
        PrefsPage::Audio => &["audio"],
        PrefsPage::AudioHardware => &["audio_hardware"],
        PrefsPage::AutoSave => &["auto_save"],
        PrefsPage::Color => &["color"],
        PrefsPage::Graphics => &["graphics"],
        PrefsPage::Labels => &["labels"],
        PrefsPage::Media => &["media", "proxies"],
        PrefsPage::MediaCache => &["media_cache"],
        PrefsPage::Memory => &["memory"],
        PrefsPage::Playback => &["playback"],
        PrefsPage::Plugins => &["plugins"],
        PrefsPage::Timeline => &["timeline", "selection_follows_playhead"],
        PrefsPage::Trim => &["trim"],
    }
}
