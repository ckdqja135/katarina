//! 메뉴와 단축키로 실행하는 명령, 그리고 메뉴 막대의 구성.
//!
//! 메뉴 이름, 위치, 단축키는 FilmCraft(프리미어 배치)와 같다. 한국어 표기는
//! FilmCraft의 한국어 번역(`crates/ui-egui/src/i18n/ko.tsv`, MIT/Apache-2.0)을 따른다.
//! 아직 만들지 않은 기능의 메뉴 항목은 넣지 않는다.

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use katarina_core::exchange::Format;

use crate::dock::Panel;
use crate::timeline::Tool;

/// 메뉴, 단축키, 상단 바가 실행하는 명령.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    /// 그래픽 ▸ 새 레이어(언제나 새 그래픽 클립).
    NewLayer(NewLayer),
    /// 그래픽 ▸ 비디오 프레임에 정렬.
    AlignFrame(Edge),
    /// 그래픽 ▸ 선택 영역에 정렬(레이어 둘 이상).
    AlignSelection(Edge),
    /// 그래픽 ▸ 그룹으로 비디오 프레임에 정렬(레이어 둘 이상, 함께 옮긴다).
    AlignGroup(Edge),
    /// 그래픽 ▸ 분포(레이어 셋 이상).
    Distribute(Spread),
    /// 그래픽 ▸ 배치.
    Arrange(Arrange),
    /// 그래픽 ▸ 선택 ▸ 다음(참)·이전 그래픽.
    SelectGraphic(bool),
    /// 그래픽 ▸ 선택 ▸ 다음(참)·이전 레이어.
    SelectLayer(bool),
    ResetGraphic,
    ResetGraphicDuration,
    /// 고른 오디오 클립의 볼륨: 참이면 높이기, 둘째가 참이면 크게(6 dB, 아니면 1 dB).
    ClipVolume(bool, bool),
    /// 그래픽 ▸ 자막을 그래픽으로 변환.
    UpgradeCaptions,
    /// 그래픽 ▸ 소스 그래픽으로 변환.
    UpgradeToSourceGraphic,
    /// 그래픽 ▸ 프로젝트 글꼴 바꾸기….
    ReplaceFonts,
    /// 그래픽 ▸ 모션 그래픽 템플릿으로 내보내기…(참이면 파일 ▸ 내보내기 ▸ 모션 그래픽 템플릿…).
    ExportTemplate(bool),
    /// 그래픽 ▸ 모션 그래픽 템플릿 설치….
    InstallTemplate,
    NewProject,
    NewSequence,
    /// 파일 ▸ 새로 만들기 ▸ 빈: 프로젝트 패널이 보는 빈 안에 새 빈.
    NewBin,
    /// 파일 ▸ 새로 만들기 ▸ 선택 항목으로 빈 만들기(⇧B)·클립으로 시퀀스 만들기.
    NewBinFromSelection,
    SequenceFromClip,
    /// 파일 ▸ 새로 만들기의 합성 항목: 조정 레이어·블랙 비디오·투명 비디오는 바로 만들고, 색상 매트는 창을 연다.
    NewAdjustmentLayer,
    NewBarsAndTone,
    NewBlackVideo,
    NewColorMatte,
    NewCountingLeader,
    NewTransparentVideo,
    OpenProject,
    /// 파일 ▸ 닫기(⌘W): 보는 시퀀스의 탭을 닫는다.
    Close,
    /// 파일 ▸ 프로젝트 닫기(⇧⌘W)·모든 프로젝트 닫기: 저장할지 물은 뒤 빈 프로젝트로. FilmCraft처럼 프로젝트는
    /// 하나만 열리므로 둘은 같다.
    CloseProject,
    CloseAllProjects,
    /// 파일 ▸ 다른 프로젝트 모두 닫기: 열린 프로젝트가 하나뿐이라 늘 꺼져 있다(FilmCraft와 같다).
    CloseAllOtherProjects,
    /// 최근 프로젝트 목록의 n번째(새것부터).
    OpenRecent(usize),
    ClearRecent,
    Save,
    SaveAs,
    /// 파일 ▸ 사본 저장…(⌥⌘S)·모두 저장·되돌리기.
    SaveCopy,
    SaveAll,
    Revert,
    /// 파일 ▸ 저장 안 된 변경 사항 복구…(끝난 세션이 남긴 복구 사본이 있을 때).
    RecoverUnsaved,
    /// 파일 ▸ 미디어 연결…: 파일이 없거나 오프라인인 항목을 다시 연결한다.
    LinkMedia,
    /// 파일 ▸ 오프라인으로 만들기…: 프로젝트 패널에서 고른 파일 항목을 오프라인으로 만든다.
    MakeOffline,
    /// 설정 창을 그 쪽으로 연다(macOS는 Katarina ▸ 설정, 그 밖에서는 편집 ▸ 설정).
    Preferences(PrefsPage),
    /// 편집 ▸ 키보드 단축키…(FilmCraft와 같다).
    KeyboardShortcuts,
    Import,
    /// 파일 ▸ 이미지 시퀀스 가져오기…: 고른 번호 붙은 사진부터의 사진들을 한 영상으로 가져온다(FilmCraft와 같다).
    ImportImageSequence,
    /// 파일 ▸ 프로젝트 관리자…: 고른 시퀀스들이 쓰는 파일을 한 폴더에 모은 새 프로젝트를 만든다(FilmCraft와 같다).
    ProjectManager,
    /// 파일 ▸ 미디어 브라우저에서 가져오기(⌥⌘I): 미디어 브라우저에서 고른 파일과 폴더를 가져온다(FilmCraft와 같다).
    ImportFromMediaBrowser,
    ExportMedia,
    /// 파일 ▸ 내보내기 ▸ EDL…, Avid Log Exchange…, 자막….
    ExportEdl,
    /// 시퀀스 ▸ 시작~끝 효과 렌더(Enter), 시작~끝 렌더, 선택 영역 렌더, 렌더 파일 삭제, 시작~끝 렌더 파일 삭제.
    RenderEffectsInToOut,
    RenderInToOut,
    RenderSelection,
    DeleteRenderFiles,
    DeleteRenderFilesInToOut,
    /// 클립 ▸ 프록시 ▸ 프록시 만들기…, 프록시 연결…, 프록시 분리.
    CreateProxies,
    AttachProxy,
    DetachProxies,
    /// 보기 ▸ 프록시 전환.
    ToggleProxies,
    /// 파일 ▸ 내보내기 ▸ OpenTimelineIO…, Final Cut Pro XML…, FCPXML…: 지금 시퀀스의 타임라인 문서.
    ExportTimeline(Format),
    /// 파일 ▸ 내보내기 ▸ AAF…·OMF…: 오디오 후반 작업용 지금 시퀀스(설정 창을 연다).
    ExportAaf,
    ExportOmf,
    ExportAle,
    ExportCaptions,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PasteInsert,
    SelectAll,
    DeselectAll,
    Enable,
    Link,
    MatchFrame,
    SpeedDuration,
    /// 클립 ▸ 리믹스 ▸ 리믹스 사용(고른 오디오 클립의 음악을 분석해 지금 길이로 리믹스한다).
    EnableRemix,
    /// 클립 ▸ 리믹스 ▸ 리믹스 속성…(목표 길이·세그먼트·변형).
    RemixProperties,
    /// 클립 ▸ 리믹스 ▸ 리믹스 되돌리기.
    RevertRemix,
    /// 클립 ▸ 장면 편집 감지…(고른 비디오 클립의 장면이 바뀌는 곳을 찾아 자르기·하위 클립·마커).
    SceneEditDetection,
    /// 클립 ▸ 오디오 옵션 ▸ 오디오 게인…(고른 오디오 클립의 게인).
    AudioGain,
    /// 클립 ▸ 오디오 옵션 ▸ 오디오 추출(고른 원본의 소리를 WAV로 써서 프로젝트에 더한다).
    ExtractAudio,
    /// 클립 ▸ 이름 바꾸기…(타임라인 클립의 이름).
    RenameClip,
    /// 클립 ▸ 수정 ▸ 오디오 채널…(프로젝트 항목의 채널 맵이나 고른 오디오 클립이 재생할 채널).
    AudioChannels,
    /// 클립 ▸ 수정 ▸ 타임코드….
    ModifyTimecode,
    /// 클립 ▸ 수정 ▸ 푸티지 해석…(원본 색 공간).
    InterpretFootage,
    /// 클립 ▸ 하위 클립 만들기…(소스 모니터 표시나 고른 클립의 구간을 새 항목으로).
    MakeSubclip,
    /// 클립 ▸ 하위 클립 편집…(구간·트림 제한, 마스터 클립으로 변환).
    EditSubclip,
    /// 클립 ▸ 오디오 옵션 ▸ 모노로 분리(프로젝트 항목의 채널마다 모노 항목).
    BreakoutToMono,
    Nest,
    RevealNested,
    /// 클립 ▸ 클립 병합…: 영상 클립 하나와 따로 녹음한 소리 클립들을 한 클립으로.
    MergeClips,
    /// 클립 ▸ 멀티 카메라 소스 시퀀스 만들기….
    CreateMulticam,
    /// 클립 ▸ 멀티 카메라 ▸ 사용.
    EnableMulticam,
    /// 클립 ▸ 멀티 카메라 ▸ 펼치기: 고른 멀티 카메라 클립을 보이는 카메라의 원래 클립들로 바꾼다.
    FlattenMulticam,
    /// 클립 ▸ 멀티 카메라 ▸ 카메라 편집…: 카메라 이름·보이기와 오디오 설정.
    EditCameras,
    /// 클립 ▸ 동기화…: 고른 클립들을 기준(시작·끝 표시, 타임코드, 클립 마커, 소리)에 맞춰 옮긴다.
    Synchronize,
    /// 클립 ▸ 멀티 카메라 ▸ 카메라 n+1: 고른 멀티 카메라 클립이 그 카메라를 보인다.
    Camera(u8),
    /// 카메라 n+1 선택(1–9): 재생 헤드의 멀티 카메라 클립이 그 카메라를 보인다. 녹화하며 재생 중이면 그 자리부터.
    SelectCamera(u8),
    /// 카메라 n+1로 전환(⌘1–9): 재생 헤드에서 멀티 카메라 클립을 자르고 뒤쪽이 그 카메라를 보인다.
    CutToCamera(u8),
    /// 보기 ▸ 멀티 카메라 보기: 프로그램 모니터 왼쪽에 카메라 격자.
    MulticamView,
    /// 보기 ▸ 재생 해상도(나눗수)·확대/축소 비율(`None`은 맞춤)·세이프 마진: 포커스가 있는 모니터(소스가 아니면
    /// 프로그램)에.
    PlaybackResolution(u32),
    PausedResolution(u32),
    HighQualityPlayback,
    DisplayMode(crate::monitor::DisplayMode),
    /// 클립 ▸ 비디오 옵션 ▸ 시간 보간.
    TimeInterpolation(katarina_core::TimeInterpolation),
    Magnification(Option<u32>),
    SafeMargins,
    ShowRulers,
    ShowGuides,
    LockGuides,
    AddGuide,
    ClearGuides,
    SaveGuidesAsTemplate,
    ManageGuides,
    /// 멀티 카메라 녹화 켜기/끄기(0).
    MulticamRecord,
    AddFrameHold,
    InsertFrameHoldSegment,
    /// 클립 ▸ 비디오 옵션 ▸ 필드 옵션….
    FieldOptions,
    /// 클립 ▸ 비디오 옵션 ▸ 프레임 크기로 비율 조정(켜기/끄기).
    ScaleToFrameSize,
    FitToFrame,
    FillFrame,
    Clear,
    RippleDelete,
    Insert,
    Overwrite,
    AddEdit,
    AddEditAllTracks,
    Lift,
    Extract,
    /// 재생 헤드의 편집점(고른 클립이 있으면 그 양 끝)에 기본 영상·소리 전환을 놓는다.
    ApplyVideoTransition,
    ApplyAudioTransition,
    /// 고른 빈 구간을 닫고, 고른 것이 없으면 시작·끝 표시 사이의 빈 구간을 모두 닫는다.
    CloseGap,
    GoToNextGap,
    GoToPreviousGap,
    /// 대상 트랙의 다음·이전 빈 구간으로 이동.
    GoToNextGapInTrack,
    GoToPreviousGapInTrack,
    MarkIn,
    MarkOut,
    MarkClip,
    /// 고른 클립들의 처음과 끝을 시작·끝으로 표시한다.
    MarkSelection,
    /// 마커 ▸ 분할 표시·분할 지점으로 이동(포커스가 있는 모니터에).
    MarkSplit(SplitSide),
    GoToSplit(SplitSide),
    GoToIn,
    GoToOut,
    ClearIn,
    ClearOut,
    ClearInOut,
    AddMarker,
    /// 재생 헤드에 1초짜리 범위 마커.
    AddRangeMarker,
    /// 시작 표시부터 끝 표시까지의 범위 마커.
    AddRangeMarkerInOut,
    GoToNextMarker,
    GoToPreviousMarker,
    ClearMarker,
    /// 시퀀스 마커를 CSV 파일로 내보낸다.
    ExportMarkersCsv,
    ClearMarkers,
    /// 마커 패널의 색 거르기를 모두 푼다.
    ShowAllMarkerColors,
    /// 재생 헤드에 챕터 마커(대화상자를 열지 않는다).
    AddChapterMarker,
    /// 이름과 설명을 물어 재생 헤드에 플래시 큐 마커.
    AddFlashCueMarker,
    /// 켜고 끄는 항목: 리플 편집이 시퀀스 마커를 옮긴다, 복사·붙여넣기에 시퀀스 마커가 함께 간다.
    RippleSequenceMarkers,
    CopyPasteMarkers,
    ToggleSnap,
    ToggleLinkedSelection,
    /// 재생 헤드 위치에 자막을 더하고(⌘⌥C), 새 자막 트랙을 더하고, 다음·이전 자막으로 간다.
    AddCaption,
    AddCaptionTrack,
    NextCaption,
    PreviousCaption,
    /// 시퀀스 ▸ 자막 ▸ 모든 자막 트랙 표시·숨기기.
    ShowAllCaptionTracks,
    HideAllCaptionTracks,
    /// 시퀀스 ▸ 하위 시퀀스 만들기: 고른 클립(없으면 시작~끝 표시의 대상 트랙)을 새 시퀀스로 복사한다.
    MakeSubsequence,
    /// 시퀀스 ▸ 트림 편집(⇧T): 재생 헤드에 가장 가까운 편집점을 고르고 프로그램 모니터가 트림 모니터가 된다.
    TrimEdit,
    /// 고른 편집점: 트림 유형 전환(⌃T), 뒤로·앞으로 트림(⌥←·⌥→, 여러 프레임은 ⇧도), 재생 헤드까지 확장(E).
    ToggleTrimType,
    TrimBackward,
    TrimForward,
    TrimBackwardMany,
    TrimForwardMany,
    ExtendSelectedEdit,
    /// 이전·다음(`true`) 편집점을 재생 헤드까지 리플 트림(Q·W, 두 번째가 `true`)·트림(⌥Q·⌥W).
    TrimToPlayhead(bool, bool),
    /// 이전·다음(`true`) 편집을 재생 헤드까지 확장(⇧Q·⇧W).
    ExtendEdit(bool),
    /// 트랙 추가·삭제 대화상자를 연다.
    AddTracks,
    SequenceSettings,
    DeleteTracks,
    ZoomIn,
    ZoomOut,
    ZoomToSequence,
    WorkspaceEditing,
    WorkspaceColor,
    WorkspaceCaptions,
    WorkspaceAssembly,
    WorkspaceEffects,
    WorkspaceAudio,
    WorkspaceVertical,
    WorkspaceAllPanels,
    ResetWorkspace,
    ShowPanel(Panel),
    ReportIssue,
    RevealLogFiles,
    SystemReport,
    CheckForUpdates,
    Quit,
    // 메뉴에는 없고 단축키로만 실행한다.
    PlayStop,
    /// L: 앞으로 재생, 다시 누르면 2배씩 빠르게(8배까지).
    ShuttleForward,
    /// J: 거꾸로 재생, 다시 누르면 2배씩 빠르게(8배까지).
    ShuttleReverse,
    /// K: 멈춤.
    ShuttleStop,
    /// ⇧L·⇧J: 0.25배로 앞으로·거꾸로.
    SlowForward,
    SlowReverse,
    StepBack,
    StepForward,
    StepBack5,
    StepForward5,
    PreviousEdit,
    NextEdit,
    GoToStart,
    GoToEnd,
    Tool(Tool),
    Deselect,
    /// 포커스를 가진 패널을 최대화하거나 배치를 되돌린다(Shift+`, 메뉴 없음, FilmCraft와 같다).
    MaximizeFrame,
    /// 포인터 아래의 패널을 최대화하거나 배치를 되돌린다(`, 메뉴 없음).
    MaximizeFrameUnderCursor,
    /// 고른 항목(프로젝트 패널, 아니면 타임라인 클립)의 원본 파일을 기본 앱으로 연다.
    EditOriginal,
    /// 모니터의 지금 프레임을 그림 파일로 내보낸다(모니터의 카메라 단추). FilmCraft처럼 메뉴와 기본 단축키가
    /// 없다(Shift+E는 클립 ▸ 사용).
    ExportFrame,
    /// 편집 ▸ 앞 프레임 리플 삭제.
    RippleDeleteHead,
    /// 편집 ▸ 일치 항목 모두 선택: 고른 클립과 같은 원본의 클립을 모두 고른다.
    SelectAllMatching,
    /// 편집 ▸ 복제(프로젝트 패널에서 고른 항목).
    Duplicate,
    /// 편집 ▸ 레이블 ▸ 색.
    Label(katarina_core::Label),
    /// 편집 ▸ 레이블 ▸ 레이블 그룹 선택.
    SelectLabelGroup,
    /// 편집 ▸ 사용하지 않는 항목 제거.
    RemoveUnused,
    /// 편집 ▸ 중복 항목 통합.
    ConsolidateDuplicates,
    /// 편집 ▸ 특성 붙여넣기….
    PasteAttributes,
    /// 편집 ▸ 특성 제거….
    RemoveAttributes,
    /// 클립 ▸ 클립으로 바꾸기 ▸ 소스 모니터에서·소스 모니터에서, 프레임 일치·빈에서.
    ReplaceFromSource,
    ReplaceFromSourceMatchFrame,
    ReplaceFromBin,
    /// 시퀀스 ▸ 연속 편집점 표시(켜고 끄기).
    ShowThroughEdits,
    /// 시퀀스 ▸ 믹스 트랙 정규화…: 믹스 전체의 피크를 재고 믹스 페이더를 목표에 맞춘다.
    NormalizeMix,
    /// 시퀀스 ▸ 오디오 서브믹스 트랙 추가(스테레오).
    AddSubmix,
    /// 클립 메뉴 ▸ 통과 편집 결합.
    JoinThroughEdits,
    /// 클립 메뉴 ▸ 프로젝트에서 표시.
    RevealInProject,
    /// 시퀀스 ▸ 역방향 프레임 일치(⇧R).
    ReverseMatchFrame,
    /// 시퀀스 ▸ 선택 항목에 기본 전환 적용(⇧D).
    ApplyDefaultTransitions,
    /// 시퀀스 ▸ 재생 헤드 따라 선택(켜고 끄기).
    SelectionFollowsPlayhead,
    /// 시퀀스 ▸ 시퀀스 단순화….
    SimplifySequence,
    /// 클립 ▸ 비디오 옵션 ▸ 프레임 고정 옵션….
    FrameHoldOptions,
    AutomateToSequence,
    /// 클립 ▸ 그룹·그룹 해제.
    Group,
    Ungroup,
    /// 편집 ▸ 찾기….
    Find,
    /// 편집 ▸ 다음 찾기.
    FindNext,
}

impl Command {
    /// 메뉴 항목 이름.
    pub fn label(self) -> String {
        match self {
            Command::NewProject => "프로젝트…".into(),
            Command::NewSequence => "시퀀스…".into(),
            Command::NewBin => "빈".into(),
            Command::NewBinFromSelection => "선택 항목으로 빈 만들기".into(),
            Command::SequenceFromClip => "클립으로 시퀀스 만들기".into(),
            Command::NewAdjustmentLayer => "조정 레이어…".into(),
            Command::NewBarsAndTone => "컬러 바 및 톤…".into(),
            Command::NewBlackVideo => "블랙 비디오…".into(),
            Command::NewColorMatte => "색상 매트…".into(),
            Command::NewCountingLeader => "범용 카운트다운 리더…".into(),
            Command::NewTransparentVideo => "투명 비디오…".into(),
            Command::OpenProject => "프로젝트 열기…".into(),
            Command::Close => "닫기".into(),
            Command::CloseProject => "프로젝트 닫기".into(),
            Command::CloseAllProjects => "모든 프로젝트 닫기".into(),
            Command::CloseAllOtherProjects => "다른 프로젝트 모두 닫기".into(),
            Command::OpenRecent(n) => format!("최근 항목 {}", n + 1),
            Command::ClearRecent => "최근 파일 목록 지우기".into(),
            Command::Save => "저장".into(),
            Command::SaveAs => "다른 이름으로 저장…".into(),
            Command::SaveCopy => "사본 저장…".into(),
            Command::SaveAll => "모두 저장".into(),
            Command::Revert => "되돌리기".into(),
            Command::RecoverUnsaved => "저장 안 된 변경 사항 복구…".into(),
            Command::LinkMedia => "미디어 연결…".into(),
            Command::MakeOffline => "오프라인으로 만들기…".into(),
            Command::Preferences(page) => format!("{}…", page.title()),
            Command::KeyboardShortcuts => "키보드 단축키…".into(),
            Command::Import => "가져오기…".into(),
            Command::ImportImageSequence => "이미지 시퀀스 가져오기…".into(),
            Command::ImportFromMediaBrowser => "미디어 브라우저에서 가져오기".into(),
            Command::ExportMedia => "미디어…".into(),
            Command::ExportEdl => "EDL…".into(),
            Command::RenderEffectsInToOut => "시작~끝 효과 렌더".into(),
            Command::RenderInToOut => "시작~끝 렌더".into(),
            Command::RenderSelection => "선택 영역 렌더".into(),
            Command::DeleteRenderFiles => "렌더 파일 삭제".into(),
            Command::DeleteRenderFilesInToOut => "시작~끝 렌더 파일 삭제".into(),
            Command::CreateProxies => "프록시 만들기…".into(),
            Command::ProjectManager => "프로젝트 관리자…".into(),
            Command::AttachProxy => "프록시 연결…".into(),
            Command::DetachProxies => "프록시 분리".into(),
            Command::ToggleProxies => "프록시 전환".into(),
            Command::ExportTimeline(format) => format!("{}…", format.name()),
            Command::ExportAle => "Avid Log Exchange…".into(),
            Command::ExportAaf => "AAF…".into(),
            Command::ExportOmf => "OMF…".into(),
            Command::ExportCaptions => "자막…".into(),
            Command::Undo => "실행 취소".into(),
            Command::Redo => "다시 실행".into(),
            Command::Cut => "잘라내기".into(),
            Command::Copy => "복사".into(),
            Command::Paste => "붙여넣기".into(),
            Command::PasteInsert => "삽입 붙여넣기".into(),
            Command::SelectAll => "모두 선택".into(),
            Command::DeselectAll => "모두 선택 해제".into(),
            Command::Enable => "사용".into(),
            Command::AddMarker => "마커 추가".into(),
            Command::AddRangeMarker => "범위 마커 추가".into(),
            Command::AddRangeMarkerInOut => "시작/끝에 범위 마커 추가".into(),
            Command::GoToNextMarker => "다음 마커로 이동".into(),
            Command::GoToPreviousMarker => "이전 마커로 이동".into(),
            Command::ClearMarker => "선택한 마커 지우기".into(),
            Command::ExportMarkersCsv => "마커를 CSV로 내보내기…".into(),
            Command::ClearMarkers => "마커 지우기".into(),
            Command::ShowAllMarkerColors => "모든 마커 색상 표시".into(),
            Command::AddChapterMarker => "챕터 마커 추가…".into(),
            Command::AddFlashCueMarker => "플래시 큐 마커 추가…".into(),
            Command::RippleSequenceMarkers => "시퀀스 마커 리플".into(),
            Command::CopyPasteMarkers => "복사/붙여넣기 시 시퀀스 마커 포함".into(),
            Command::Link => "연결".into(),
            Command::MatchFrame => "프레임 일치".into(),
            Command::SpeedDuration => "속도/지속 시간…".into(),
            Command::EnableRemix => "리믹스 사용".into(),
            Command::RemixProperties => "리믹스 속성…".into(),
            Command::RevertRemix => "리믹스 되돌리기".into(),
            Command::SceneEditDetection => "장면 편집 감지…".into(),
            Command::AudioGain => "오디오 게인…".into(),
            Command::ExtractAudio => "오디오 추출".into(),
            Command::RenameClip => "이름 바꾸기…".into(),
            Command::AudioChannels => "오디오 채널…".into(),
            Command::ModifyTimecode => "타임코드…".into(),
            Command::InterpretFootage => "푸티지 해석…".into(),
            Command::MakeSubclip => "하위 클립 만들기…".into(),
            Command::EditSubclip => "하위 클립 편집…".into(),
            Command::BreakoutToMono => "모노로 분리".into(),
            Command::Nest => "중첩…".into(),
            Command::RevealNested => "중첩 시퀀스 표시".into(),
            Command::MergeClips => "클립 병합…".into(),
            Command::CreateMulticam => "멀티 카메라 소스 시퀀스 만들기…".into(),
            Command::EnableMulticam => "사용".into(),
            Command::FlattenMulticam => "펼치기".into(),
            Command::EditCameras => "카메라 편집…".into(),
            Command::Synchronize => "동기화…".into(),
            Command::Camera(n) => format!("카메라 {}", n + 1),
            Command::SelectCamera(n) => format!("카메라 {} 선택", n + 1),
            // 3(삼)·6(육)은 받침이 있다.
            Command::CutToCamera(n) => format!(
                "카메라 {}{} 전환",
                n + 1,
                if matches!(n, 2 | 5) { "으로" } else { "로" }
            ),
            Command::MulticamView => "멀티 카메라 보기".into(),
            Command::PlaybackResolution(1) | Command::PausedResolution(1) => "전체".into(),
            Command::PlaybackResolution(d) | Command::PausedResolution(d) => format!("1/{d}"),
            Command::HighQualityPlayback => "고품질 재생".into(),
            Command::DisplayMode(mode) => mode.label().into(),
            Command::TimeInterpolation(mode) => mode.label().into(),
            Command::Magnification(None) => "맞춤".into(),
            Command::Magnification(Some(p)) => format!("{p}%"),
            Command::SafeMargins => "세이프 마진".into(),
            Command::ShowRulers => "눈금자 표시".into(),
            Command::ShowGuides => "안내선 표시".into(),
            Command::LockGuides => "안내선 잠금".into(),
            Command::AddGuide => "안내선 추가…".into(),
            Command::ClearGuides => "안내선 지우기".into(),
            Command::SaveGuidesAsTemplate => "안내선을 템플릿으로 저장…".into(),
            Command::ManageGuides => "안내선 관리…".into(),
            Command::MulticamRecord => "멀티 카메라 녹화 켜기/끄기".into(),
            Command::AddFrameHold => "프레임 고정 추가".into(),
            Command::InsertFrameHoldSegment => "프레임 고정 세그먼트 삽입".into(),
            Command::FieldOptions => "필드 옵션…".into(),
            Command::ScaleToFrameSize => "프레임 크기로 비율 조정".into(),
            Command::FitToFrame => "프레임에 맞춤".into(),
            Command::FillFrame => "프레임 채우기".into(),
            Command::Clear => "지우기".into(),
            Command::RippleDelete => "리플 삭제".into(),
            Command::Insert => "삽입".into(),
            Command::Overwrite => "덮어쓰기".into(),
            Command::AddEdit => "편집점 추가".into(),
            Command::AddEditAllTracks => "모든 트랙에 편집점 추가".into(),
            Command::Lift => "구간 삭제 (간격 유지)".into(),
            Command::Extract => "구간 삭제 (간격 닫기)".into(),
            Command::ApplyVideoTransition => "비디오 전환 적용".into(),
            Command::ApplyAudioTransition => "오디오 전환 적용".into(),
            Command::CloseGap => "빈 구간 제거".into(),
            Command::GoToNextGap => "시퀀스의 다음 항목".into(),
            Command::GoToPreviousGap => "시퀀스의 이전 항목".into(),
            Command::GoToNextGapInTrack => "트랙의 다음 항목".into(),
            Command::GoToPreviousGapInTrack => "트랙의 이전 항목".into(),
            Command::MarkIn => "시작 표시".into(),
            Command::MarkOut => "끝 표시".into(),
            Command::MarkClip => "클립 표시".into(),
            Command::MarkSelection => "선택 영역 표시".into(),
            Command::MarkSplit(side) | Command::GoToSplit(side) => side.label().into(),
            Command::GoToIn => "시작 표시로 이동".into(),
            Command::GoToOut => "끝 표시로 이동".into(),
            Command::ClearIn => "시작 표시 지우기".into(),
            Command::ClearOut => "끝 표시 지우기".into(),
            Command::ClearInOut => "시작/끝 지우기".into(),
            Command::ToggleSnap => "타임라인에 스냅".into(),
            Command::ToggleLinkedSelection => "연결된 선택".into(),
            Command::AddCaption => "재생 헤드 위치에 자막 추가".into(),
            Command::AddCaptionTrack => "새 자막 트랙 추가".into(),
            Command::ShowAllCaptionTracks => "모든 자막 트랙 표시".into(),
            Command::HideAllCaptionTracks => "모든 자막 트랙 숨기기".into(),
            Command::NextCaption => "다음 자막 세그먼트로 이동".into(),
            Command::PreviousCaption => "이전 자막 세그먼트로 이동".into(),
            Command::MakeSubsequence => "하위 시퀀스 만들기".into(),
            Command::TrimEdit => "트림 편집".into(),
            Command::ToggleTrimType => "트림 유형 전환".into(),
            Command::TrimBackward => "뒤로 트림".into(),
            Command::TrimForward => "앞으로 트림".into(),
            Command::TrimBackwardMany => "여러 프레임 뒤로 트림".into(),
            Command::TrimForwardMany => "여러 프레임 앞으로 트림".into(),
            Command::ExtendSelectedEdit => "선택한 편집을 재생 헤드까지 확장".into(),
            Command::TrimToPlayhead(false, true) => "이전 편집점을 재생 헤드까지 리플 트림".into(),
            Command::TrimToPlayhead(true, true) => "다음 편집점을 재생 헤드까지 리플 트림".into(),
            Command::TrimToPlayhead(false, false) => "이전 편집점을 재생 헤드까지 트림".into(),
            Command::TrimToPlayhead(true, false) => "다음 편집점을 재생 헤드까지 트림".into(),
            Command::ExtendEdit(false) => "이전 편집을 재생 헤드까지 확장".into(),
            Command::ExtendEdit(true) => "다음 편집을 재생 헤드까지 확장".into(),
            Command::AddTracks => "트랙 추가…".into(),
            Command::SequenceSettings => "시퀀스 설정…".into(),
            Command::DeleteTracks => "트랙 삭제…".into(),
            Command::ZoomIn => "확대".into(),
            Command::ZoomOut => "축소".into(),
            Command::ZoomToSequence => "시퀀스에 맞게 확대/축소".into(),
            Command::WorkspaceEditing => "편집".into(),
            Command::WorkspaceColor => "색상".into(),
            Command::WorkspaceCaptions => "자막 및 그래픽".into(),
            Command::WorkspaceAssembly => "어셈블리".into(),
            Command::WorkspaceEffects => "효과".into(),
            Command::WorkspaceAudio => "오디오".into(),
            Command::WorkspaceVertical => "세로".into(),
            Command::WorkspaceAllPanels => "모든 패널".into(),
            Command::ResetWorkspace => "저장된 레이아웃으로 재설정".into(),
            Command::ShowPanel(panel) => panel.title().into(),
            Command::ReportIssue => "문제 신고…".into(),
            Command::RevealLogFiles => "로그 파일 표시…".into(),
            Command::SystemReport => "시스템 호환성 보고서…".into(),
            Command::CheckForUpdates => "업데이트 확인…".into(),
            Command::Quit => "Katarina 종료".into(),
            Command::PlayStop => "재생/정지".into(),
            Command::ShuttleForward => "오른쪽으로 셔틀".into(),
            Command::ShuttleReverse => "왼쪽으로 셔틀".into(),
            Command::ShuttleStop => "셔틀 정지".into(),
            Command::SlowForward => "오른쪽으로 느리게 셔틀".into(),
            Command::SlowReverse => "왼쪽으로 느리게 셔틀".into(),
            Command::StepBack => "1프레임 뒤로".into(),
            Command::StepForward => "1프레임 앞으로".into(),
            Command::StepBack5 => "5프레임 뒤로".into(),
            Command::StepForward5 => "5프레임 앞으로".into(),
            Command::PreviousEdit => "이전 편집 지점으로 이동".into(),
            Command::NextEdit => "다음 편집 지점으로 이동".into(),
            Command::GoToStart => "시퀀스 시작으로 이동".into(),
            Command::GoToEnd => "시퀀스 끝으로 이동".into(),
            Command::Tool(tool) => tool.name().into(),
            Command::NewLayer(what) => match what {
                NewLayer::Text => "텍스트",
                NewLayer::VerticalText => "세로 텍스트",
                NewLayer::FromFile => "파일에서…",
                NewLayer::Rectangle => "사각형",
                NewLayer::Ellipse => "타원",
                NewLayer::Polygon => "다각형",
            }
            .into(),
            Command::AlignFrame(edge) | Command::AlignSelection(edge) | Command::AlignGroup(edge) => {
                edge.label().into()
            }
            Command::Distribute(how) => how.label().into(),
            Command::Arrange(how) => how.label().into(),
            Command::SelectGraphic(next) => if next {
                "다음 그래픽 선택"
            } else {
                "이전 그래픽 선택"
            }
            .into(),
            Command::SelectLayer(next) => if next {
                "다음 레이어 선택"
            } else {
                "이전 레이어 선택"
            }
            .into(),
            Command::ResetGraphic => "모든 매개변수 재설정".into(),
            Command::ResetGraphicDuration => "지속 시간 재설정".into(),
            Command::UpgradeCaptions => "자막을 그래픽으로 변환".into(),
            Command::ClipVolume(up, many) => match (up, many) {
                (true, false) => "클립 볼륨 높이기",
                (false, false) => "클립 볼륨 낮추기",
                (true, true) => "클립 볼륨 크게 높이기",
                (false, true) => "클립 볼륨 크게 낮추기",
            }
            .into(),
            Command::UpgradeToSourceGraphic => "소스 그래픽으로 변환".into(),
            Command::ReplaceFonts => "프로젝트 글꼴 바꾸기…".into(),
            Command::ExportTemplate(false) => "모션 그래픽 템플릿으로 내보내기…".into(),
            Command::ExportTemplate(true) => "모션 그래픽 템플릿…".into(),
            Command::InstallTemplate => "모션 그래픽 템플릿 설치…".into(),
            Command::Deselect => "모두 선택 해제".into(),
            Command::MaximizeFrame => "활성 프레임 최대화/복원".into(),
            Command::MaximizeFrameUnderCursor => "커서 아래 프레임 최대화/복원".into(),
            Command::EditOriginal => "원본 편집".into(),
            Command::ExportFrame => "프레임 내보내기".into(),
            Command::RippleDeleteHead => "앞 프레임 리플 삭제".into(),
            Command::SelectAllMatching => "일치 항목 모두 선택".into(),
            Command::Duplicate => "복제".into(),
            Command::Label(label) => label.title().into(),
            Command::SelectLabelGroup => "레이블 그룹 선택".into(),
            Command::RemoveUnused => "사용하지 않는 항목 제거".into(),
            Command::ConsolidateDuplicates => "중복 항목 통합".into(),
            Command::PasteAttributes => "특성 붙여넣기…".into(),
            Command::RemoveAttributes => "특성 제거…".into(),
            Command::Find => "찾기…".into(),
            Command::Group => "그룹".into(),
            Command::ShowThroughEdits => "연속 편집점 표시".into(),
            Command::NormalizeMix => "믹스 트랙 정규화…".into(),
            Command::AddSubmix => "오디오 서브믹스 트랙 추가".into(),
            Command::JoinThroughEdits => "통과 편집 결합".into(),
            Command::RevealInProject => "프로젝트에서 표시".into(),
            Command::ReverseMatchFrame => "역방향 프레임 일치".into(),
            Command::ApplyDefaultTransitions => "선택 항목에 기본 전환 적용".into(),
            Command::SelectionFollowsPlayhead => "재생 헤드 따라 선택".into(),
            Command::SimplifySequence => "시퀀스 단순화…".into(),
            Command::FrameHoldOptions => "프레임 고정 옵션…".into(),
            Command::AutomateToSequence => "시퀀스로 자동화…".into(),
            Command::ReplaceFromSource => "소스 모니터에서".into(),
            Command::ReplaceFromSourceMatchFrame => "소스 모니터에서, 프레임 일치".into(),
            Command::ReplaceFromBin => "빈에서".into(),
            Command::Ungroup => "그룹 해제".into(),
            Command::FindNext => "다음 찾기".into(),
        }
    }

    /// 기본 단축키. FilmCraft의 기본 단축키 표와 같다.
    pub fn shortcut(self) -> Option<KeyboardShortcut> {
        let key = |modifiers: Modifiers, key: Key| Some(KeyboardShortcut::new(modifiers, key));
        let alt_shift = Modifiers::ALT | Modifiers::SHIFT;
        match self {
            Command::NewProject => key(Modifiers::COMMAND | Modifiers::ALT, Key::N),
            Command::NewSequence => key(Modifiers::COMMAND, Key::N),
            Command::NewBin => key(Modifiers::COMMAND, Key::B),
            Command::NewBinFromSelection => key(Modifiers::SHIFT, Key::B),
            Command::SaveCopy => key(Modifiers::COMMAND | Modifiers::ALT, Key::S),
            Command::SequenceFromClip | Command::SaveAll | Command::Revert | Command::SceneEditDetection => None,
            Command::NewAdjustmentLayer
            | Command::NewBarsAndTone
            | Command::NewBlackVideo
            | Command::NewColorMatte
            | Command::NewCountingLeader
            | Command::NewTransparentVideo => None,
            Command::OpenProject => key(Modifiers::COMMAND, Key::O),
            Command::Close => key(Modifiers::COMMAND, Key::W),
            Command::CloseProject => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::W),
            Command::CloseAllProjects | Command::CloseAllOtherProjects => None,
            Command::OpenRecent(_) | Command::ClearRecent => None,
            Command::Save => key(Modifiers::COMMAND, Key::S),
            Command::SaveAs => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::S),
            Command::RecoverUnsaved | Command::LinkMedia | Command::MakeOffline => None,
            // ⌘,는 설정의 첫 쪽(FilmCraft는 일반).
            Command::Preferences(PrefsPage::AutoSave) => key(Modifiers::COMMAND, Key::Comma),
            Command::KeyboardShortcuts => key(Modifiers::COMMAND | Modifiers::ALT, Key::K),
            Command::Import => key(Modifiers::COMMAND, Key::I),
            Command::ImportImageSequence => None,
            Command::ImportFromMediaBrowser => key(Modifiers::COMMAND | Modifiers::ALT, Key::I),
            Command::ProjectManager => None,
            Command::ExportMedia => key(Modifiers::COMMAND, Key::M),
            Command::ExportEdl
            | Command::ExportTimeline(_)
            | Command::ExportAle
            | Command::ExportCaptions
            | Command::ExportAaf
            | Command::ExportOmf => None,
            Command::CreateProxies | Command::AttachProxy | Command::DetachProxies | Command::ToggleProxies => None,
            Command::RenderEffectsInToOut => key(Modifiers::NONE, Key::Enter),
            Command::RenderInToOut
            | Command::RenderSelection
            | Command::DeleteRenderFiles
            | Command::DeleteRenderFilesInToOut => None,
            Command::Undo => key(Modifiers::COMMAND, Key::Z),
            Command::Redo => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z),
            Command::Cut => key(Modifiers::COMMAND, Key::X),
            Command::Copy => key(Modifiers::COMMAND, Key::C),
            Command::Paste => key(Modifiers::COMMAND, Key::V),
            Command::PasteInsert => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::V),
            Command::SelectAll => key(Modifiers::COMMAND, Key::A),
            Command::DeselectAll => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::A),
            Command::Enable => key(Modifiers::SHIFT, Key::E),
            Command::AddMarker => key(Modifiers::NONE, Key::M),
            Command::GoToNextMarker => key(Modifiers::SHIFT, Key::M),
            Command::GoToPreviousMarker => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::M),
            Command::ClearMarker => key(Modifiers::COMMAND | Modifiers::ALT, Key::M),
            Command::ClearMarkers => key(Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT, Key::M),
            // Ctrl은 macOS의 ⌃다. 다른 운영체제에서는 Ctrl이 ⌘ 자리라 ⌘M(미디어 내보내기)·⌘⇧M(이전 마커로 이동)이
            // 이기므로 키가 없다(FilmCraft와 같다).
            Command::AddRangeMarker if cfg!(target_os = "macos") => key(Modifiers::CTRL | Modifiers::SHIFT, Key::M),
            Command::AddRangeMarkerInOut if cfg!(target_os = "macos") => key(Modifiers::CTRL, Key::M),
            Command::AddRangeMarker
            | Command::AddRangeMarkerInOut
            | Command::ExportMarkersCsv
            | Command::ShowAllMarkerColors
            | Command::AddChapterMarker
            | Command::AddFlashCueMarker
            | Command::RippleSequenceMarkers
            | Command::CopyPasteMarkers => None,
            Command::Link => key(Modifiers::COMMAND, Key::L),
            Command::MatchFrame => key(Modifiers::NONE, Key::F),
            Command::SpeedDuration => key(Modifiers::COMMAND, Key::R),
            Command::EnableRemix | Command::RemixProperties | Command::RevertRemix => None,
            Command::AudioGain => key(Modifiers::NONE, Key::G),
            Command::AudioChannels => key(Modifiers::SHIFT, Key::G),
            Command::ExtractAudio | Command::RenameClip | Command::BreakoutToMono => None,
            Command::Nest => key(Modifiers::ALT, Key::G),
            Command::RevealNested => key(Modifiers::COMMAND | Modifiers::ALT, Key::F),
            Command::MergeClips
            | Command::CreateMulticam
            | Command::EnableMulticam
            | Command::FlattenMulticam
            | Command::EditCameras
            | Command::Synchronize
            | Command::Camera(_)
            | Command::PlaybackResolution(_)
            | Command::PausedResolution(_)
            | Command::HighQualityPlayback
            | Command::DisplayMode(_)
            | Command::TimeInterpolation(_)
            | Command::Magnification(_)
            | Command::SafeMargins
            | Command::ShowRulers
            | Command::ShowGuides
            | Command::LockGuides
            | Command::AddGuide
            | Command::ClearGuides
            | Command::SaveGuidesAsTemplate
            | Command::ManageGuides
            | Command::ModifyTimecode
            | Command::InterpretFootage
            | Command::EditSubclip => None,
            Command::MakeSubclip => key(Modifiers::COMMAND, Key::U),
            Command::SelectCamera(n) => key(Modifiers::NONE, digit(n + 1)?),
            Command::CutToCamera(n) => key(Modifiers::COMMAND, digit(n + 1)?),
            Command::MulticamView => key(Modifiers::SHIFT, Key::Num0),
            Command::MulticamRecord => key(Modifiers::NONE, Key::Num0),
            Command::AddFrameHold
            | Command::InsertFrameHoldSegment
            | Command::FieldOptions
            | Command::ScaleToFrameSize
            | Command::FitToFrame
            | Command::FillFrame => None,
            Command::Clear => key(Modifiers::NONE, Key::Delete),
            Command::RippleDelete => key(Modifiers::SHIFT, Key::Delete),
            Command::Insert => key(Modifiers::NONE, Key::Comma),
            Command::Overwrite => key(Modifiers::NONE, Key::Period),
            Command::AddEdit => key(Modifiers::COMMAND, Key::K),
            Command::AddEditAllTracks => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::K),
            Command::Lift => key(Modifiers::NONE, Key::Semicolon),
            Command::Extract => key(Modifiers::NONE, Key::Quote),
            Command::ApplyVideoTransition => key(Modifiers::COMMAND, Key::D),
            Command::ApplyAudioTransition => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::D),
            Command::CloseGap | Command::GoToNextGapInTrack | Command::GoToPreviousGapInTrack => None,
            Command::GoToNextGap => key(Modifiers::SHIFT, Key::Semicolon),
            Command::GoToPreviousGap => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Semicolon),
            Command::MarkIn => key(Modifiers::NONE, Key::I),
            Command::MarkOut => key(Modifiers::NONE, Key::O),
            Command::MarkClip => key(Modifiers::NONE, Key::X),
            Command::MarkSelection => key(Modifiers::NONE, Key::Slash),
            Command::MarkSplit(_) | Command::GoToSplit(_) => None,
            Command::GoToIn => key(Modifiers::SHIFT, Key::I),
            Command::GoToOut => key(Modifiers::SHIFT, Key::O),
            Command::ClearIn => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::I),
            Command::ClearOut => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::O),
            Command::ClearInOut => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::X),
            Command::ToggleSnap => key(Modifiers::NONE, Key::S),
            Command::MakeSubsequence => key(Modifiers::SHIFT, Key::U),
            Command::ToggleLinkedSelection | Command::AddTracks | Command::DeleteTracks | Command::SequenceSettings => {
                None
            }
            Command::AddCaptionTrack => key(Modifiers::COMMAND | Modifiers::ALT, Key::A),
            Command::ShowAllCaptionTracks | Command::HideAllCaptionTracks => None,
            Command::AddCaption => key(Modifiers::COMMAND | Modifiers::ALT, Key::C),
            Command::NextCaption => key(Modifiers::COMMAND | Modifiers::ALT, Key::ArrowDown),
            Command::PreviousCaption => key(Modifiers::COMMAND | Modifiers::ALT, Key::ArrowUp),
            Command::ZoomIn => key(Modifiers::NONE, Key::Equals),
            Command::ZoomOut => key(Modifiers::NONE, Key::Minus),
            Command::ZoomToSequence => key(Modifiers::NONE, Key::Backslash),
            Command::WorkspaceEditing => key(alt_shift, Key::Num1),
            Command::WorkspaceColor => key(alt_shift, Key::Num3),
            Command::WorkspaceCaptions => key(alt_shift, Key::Num6),
            Command::WorkspaceAssembly => key(alt_shift, Key::Num2),
            Command::WorkspaceEffects => key(alt_shift, Key::Num4),
            Command::WorkspaceAudio => key(alt_shift, Key::Num5),
            Command::WorkspaceVertical | Command::WorkspaceAllPanels => None,
            Command::ResetWorkspace => key(alt_shift, Key::Num0),
            Command::ShowPanel(panel) => panel.shortcut_digit().and_then(|digit| key(Modifiers::SHIFT, digit)),
            Command::ReportIssue | Command::RevealLogFiles | Command::SystemReport | Command::CheckForUpdates => None,
            Command::Quit => key(Modifiers::COMMAND, Key::Q),
            Command::PlayStop => key(Modifiers::NONE, Key::Space),
            Command::ShuttleForward => key(Modifiers::NONE, Key::L),
            Command::ShuttleReverse => key(Modifiers::NONE, Key::J),
            Command::ShuttleStop => key(Modifiers::NONE, Key::K),
            Command::SlowForward => key(Modifiers::SHIFT, Key::L),
            Command::SlowReverse => key(Modifiers::SHIFT, Key::J),
            Command::StepBack => key(Modifiers::NONE, Key::ArrowLeft),
            Command::StepForward => key(Modifiers::NONE, Key::ArrowRight),
            Command::StepBack5 => key(Modifiers::SHIFT, Key::ArrowLeft),
            Command::StepForward5 => key(Modifiers::SHIFT, Key::ArrowRight),
            Command::PreviousEdit => key(Modifiers::NONE, Key::ArrowUp),
            Command::NextEdit => key(Modifiers::NONE, Key::ArrowDown),
            Command::GoToStart => key(Modifiers::NONE, Key::Home),
            Command::GoToEnd => key(Modifiers::NONE, Key::End),
            Command::NewLayer(NewLayer::Text) => key(Modifiers::COMMAND, Key::T),
            Command::NewLayer(NewLayer::Rectangle) => key(Modifiers::COMMAND | Modifiers::ALT, Key::R),
            Command::NewLayer(NewLayer::Ellipse) => key(Modifiers::COMMAND | Modifiers::ALT, Key::E),
            Command::Arrange(Arrange::Front) => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::CloseBracket),
            Command::Arrange(Arrange::Forward) => key(Modifiers::COMMAND, Key::CloseBracket),
            Command::Arrange(Arrange::Backward) => key(Modifiers::COMMAND, Key::OpenBracket),
            Command::Arrange(Arrange::Back) => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::OpenBracket),
            Command::SelectLayer(true) => key(Modifiers::COMMAND | Modifiers::ALT, Key::CloseBracket),
            Command::SelectLayer(false) => key(Modifiers::COMMAND | Modifiers::ALT, Key::OpenBracket),
            Command::ClipVolume(true, false) => key(Modifiers::NONE, Key::CloseBracket),
            Command::ClipVolume(false, false) => key(Modifiers::NONE, Key::OpenBracket),
            Command::ClipVolume(true, true) => key(Modifiers::SHIFT, Key::CloseBracket),
            Command::ClipVolume(false, true) => key(Modifiers::SHIFT, Key::OpenBracket),
            Command::NewLayer(_)
            | Command::AlignFrame(_)
            | Command::AlignSelection(_)
            | Command::AlignGroup(_)
            | Command::Distribute(_)
            | Command::SelectGraphic(_)
            | Command::ResetGraphic
            | Command::ResetGraphicDuration
            | Command::UpgradeCaptions
            | Command::UpgradeToSourceGraphic
            | Command::ReplaceFonts
            | Command::ExportTemplate(_)
            | Command::InstallTemplate => None,
            Command::Tool(tool) => match tool {
                Tool::Selection => key(Modifiers::NONE, Key::V),
                Tool::TrackSelectForward => key(Modifiers::NONE, Key::A),
                Tool::TrackSelectBackward => key(Modifiers::SHIFT, Key::A),
                Tool::Ripple => key(Modifiers::NONE, Key::B),
                Tool::Rolling => key(Modifiers::NONE, Key::N),
                Tool::Razor => key(Modifiers::NONE, Key::C),
                Tool::Slip => key(Modifiers::NONE, Key::Y),
                Tool::Slide => key(Modifiers::NONE, Key::U),
                Tool::Hand => key(Modifiers::NONE, Key::H),
                Tool::Zoom => key(Modifiers::NONE, Key::Z),
                Tool::Pen => key(Modifiers::NONE, Key::P),
                Tool::Type => key(Modifiers::NONE, Key::T),
                Tool::Rectangle | Tool::Ellipse | Tool::VerticalType => None,
            },
            Command::Deselect => key(Modifiers::NONE, Key::Escape),
            Command::MaximizeFrame => key(Modifiers::SHIFT, Key::Backtick),
            Command::MaximizeFrameUnderCursor => key(Modifiers::NONE, Key::Backtick),
            Command::EditOriginal => key(Modifiers::COMMAND, Key::E),
            Command::ExportFrame => None,
            Command::Duplicate => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Slash),
            Command::PasteAttributes => key(Modifiers::COMMAND | Modifiers::ALT, Key::V),
            Command::Find => key(Modifiers::COMMAND, Key::F),
            Command::Group => key(Modifiers::COMMAND, Key::G),
            Command::ReverseMatchFrame => key(Modifiers::SHIFT, Key::R),
            Command::ApplyDefaultTransitions => key(Modifiers::SHIFT, Key::D),
            // 트림 편집(FilmCraft 기본 단축키).
            Command::TrimEdit => key(Modifiers::SHIFT, Key::T),
            Command::ToggleTrimType if cfg!(target_os = "macos") => key(Modifiers::CTRL, Key::T),
            Command::ToggleTrimType => None,
            Command::TrimBackward => key(Modifiers::ALT, Key::ArrowLeft),
            Command::TrimForward => key(Modifiers::ALT, Key::ArrowRight),
            Command::TrimBackwardMany => key(Modifiers::ALT | Modifiers::SHIFT, Key::ArrowLeft),
            Command::TrimForwardMany => key(Modifiers::ALT | Modifiers::SHIFT, Key::ArrowRight),
            Command::ExtendSelectedEdit => key(Modifiers::NONE, Key::E),
            Command::TrimToPlayhead(next, ripple) => key(
                if ripple { Modifiers::NONE } else { Modifiers::ALT },
                if next { Key::W } else { Key::Q },
            ),
            Command::ExtendEdit(next) => key(Modifiers::SHIFT, if next { Key::W } else { Key::Q }),
            Command::ShowThroughEdits
            | Command::NormalizeMix
            | Command::AddSubmix
            | Command::JoinThroughEdits
            | Command::RevealInProject
            | Command::SelectionFollowsPlayhead
            | Command::SimplifySequence
            | Command::FrameHoldOptions
            | Command::AutomateToSequence => None,
            Command::Ungroup => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::G),
            Command::RemoveAttributes | Command::FindNext => None,
            Command::ReplaceFromSource | Command::ReplaceFromSourceMatchFrame | Command::ReplaceFromBin => None,
            Command::RippleDeleteHead
            | Command::SelectAllMatching
            | Command::Label(_)
            | Command::SelectLabelGroup
            | Command::RemoveUnused
            | Command::ConsolidateDuplicates => None,
        }
    }

    /// 단축키 뒤에 덧붙이는 다른 키. Mac 키보드의 delete 키는 Backspace로 들어온다.
    pub fn extra_keys(self) -> &'static [(Modifiers, Key)] {
        match self {
            Command::Clear => &[(Modifiers::NONE, Key::Backspace)],
            Command::RippleDelete => &[(Modifiers::SHIFT, Key::Backspace), (Modifiers::ALT, Key::Backspace)],
            _ => &[],
        }
    }

    /// 메뉴에 보이는 단축키 `shortcut`을 macOS 메뉴 막대가 대신 받는지. ⌘·Ctrl·⌥가 붙은 단축키만 메뉴가
    /// 받고, 수식 키 없는 키와 Shift 조합은 입력란에 글자를 칠 수 있게 앱 안에서 처리한다.
    pub fn handled_by_native_menu(self, shortcut: KeyboardShortcut) -> bool {
        let m = shortcut.modifiers;
        (m.command || m.ctrl || m.alt) && (self == Command::Quit || menu_commands().contains(&self))
    }
}

/// 숫자 키 `n`(0–9).
fn digit(n: u8) -> Option<Key> {
    Some(match n {
        0 => Key::Num0,
        1 => Key::Num1,
        2 => Key::Num2,
        3 => Key::Num3,
        4 => Key::Num4,
        5 => Key::Num5,
        6 => Key::Num6,
        7 => Key::Num7,
        8 => Key::Num8,
        9 => Key::Num9,
        _ => return None,
    })
}

/// 새 레이어의 종류(메뉴).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NewLayer {
    Text,
    VerticalText,
    /// 파일에서…: 가져온 그림·영상을 재생 헤드의 클립들 위에 놓는다(그래픽 레이어가 아니다).
    FromFile,
    Rectangle,
    Ellipse,
    Polygon,
}

/// 설정 창의 쪽(FilmCraft 설정의 범주). 쪽을 더하면 [`SETTINGS`]에도 넣는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrefsPage {
    AutoSave,
}

impl PrefsPage {
    pub const ALL: [PrefsPage; 1] = [PrefsPage::AutoSave];

    pub fn title(self) -> &'static str {
        match self {
            PrefsPage::AutoSave => "자동 저장",
        }
    }
}

/// 설정 하위 메뉴의 항목.
pub const SETTINGS: &[Item] = &[Item::Command(Command::Preferences(PrefsPage::AutoSave))];

/// 정렬할 가장자리.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Left,
    HCenter,
    Right,
    Top,
    VCenter,
    Bottom,
}

impl Edge {
    pub const ALL: [Edge; 6] = [
        Edge::Left,
        Edge::HCenter,
        Edge::Right,
        Edge::Top,
        Edge::VCenter,
        Edge::Bottom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Edge::Left => "왼쪽",
            Edge::HCenter => "가로 중앙",
            Edge::Right => "오른쪽",
            Edge::Top => "위쪽",
            Edge::VCenter => "세로 중앙",
            Edge::Bottom => "아래쪽",
        }
    }
}

/// 분포.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Spread {
    Vertical,
    VerticalSpace,
    Horizontal,
    HorizontalSpace,
}

impl Spread {
    pub const ALL: [Spread; 4] = [
        Spread::Vertical,
        Spread::VerticalSpace,
        Spread::Horizontal,
        Spread::HorizontalSpace,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Spread::Vertical => "세로 분포",
            Spread::VerticalSpace => "세로 간격 분포",
            Spread::Horizontal => "가로 분포",
            Spread::HorizontalSpace => "가로 간격 분포",
        }
    }
}

/// 배치(앞뒤 순서).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Arrange {
    Front,
    Forward,
    Backward,
    Back,
}

impl Arrange {
    pub fn label(self) -> &'static str {
        match self {
            Arrange::Front => "맨 앞으로 가져오기",
            Arrange::Forward => "앞으로 가져오기",
            Arrange::Backward => "뒤로 보내기",
            Arrange::Back => "맨 뒤로 보내기",
        }
    }
}

/// 메뉴 막대의 메뉴 하나.
pub struct Menu {
    pub title: &'static str,
    pub items: &'static [Item],
}

pub enum Item {
    Command(Command),
    /// 켜고 끄는 항목(켜져 있으면 ✓).
    Check(Command),
    /// 최근 프로젝트 목록(파일 이름).
    Recent,
    Submenu(&'static str, &'static [Item]),
    Separator,
    /// 구분선과 설정 하위 메뉴([`SETTINGS`]). macOS에서는 여기 대신 Katarina 메뉴에 둔다(FilmCraft와 같다).
    Settings,
}

/// 편집 ▸ 레이블: 레이블 그룹 선택과 16가지 색(FilmCraft와 같은 순서).
const LABEL_ITEMS: &[Item] = &[
    Item::Command(Command::SelectLabelGroup),
    Item::Separator,
    Item::Command(Command::Label(katarina_core::Label::Violet)),
    Item::Command(Command::Label(katarina_core::Label::Iris)),
    Item::Command(Command::Label(katarina_core::Label::Caribbean)),
    Item::Command(Command::Label(katarina_core::Label::Lavender)),
    Item::Command(Command::Label(katarina_core::Label::Cerulean)),
    Item::Command(Command::Label(katarina_core::Label::Forest)),
    Item::Command(Command::Label(katarina_core::Label::Rose)),
    Item::Command(Command::Label(katarina_core::Label::Mango)),
    Item::Command(Command::Label(katarina_core::Label::Purple)),
    Item::Command(Command::Label(katarina_core::Label::Blue)),
    Item::Command(Command::Label(katarina_core::Label::Teal)),
    Item::Command(Command::Label(katarina_core::Label::Magenta)),
    Item::Command(Command::Label(katarina_core::Label::Tan)),
    Item::Command(Command::Label(katarina_core::Label::Green)),
    Item::Command(Command::Label(katarina_core::Label::Brown)),
    Item::Command(Command::Label(katarina_core::Label::Yellow)),
];

/// 레이블 색 하나의 메뉴 항목: 이름 앞에 색 견본을 그린다(FilmCraft와 같다).
pub fn label_button(ui: &mut egui::Ui, label: katarina_core::Label, enabled: bool) -> egui::Response {
    let response = ui.add_enabled(enabled, egui::Button::new(format!("     {}", label.title())));
    // 읽어 주는 이름에는 견본 자리의 빈칸을 넣지 않는다.
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label.title()));
    let rect = response.rect;
    let swatch = egui::Rect::from_center_size(
        egui::pos2(rect.left() + ui.spacing().button_padding.x + 6.0, rect.center().y),
        egui::vec2(10.0, 10.0),
    );
    let [r, g, b] = label.rgb();
    let colour = egui::Color32::from_rgb(r, g, b);
    ui.painter()
        .rect_filled(swatch, 1.0, if enabled { colour } else { colour.gamma_multiply(0.4) });
    response
}

/// 클립·항목 메뉴의 레이블 하위 메뉴: 고른 색.
pub fn label_menu(ui: &mut egui::Ui, enabled: bool) -> Option<katarina_core::Label> {
    let mut chosen = None;
    ui.add_enabled_ui(enabled, |ui| {
        ui.menu_button("레이블", |ui| {
            crate::theme::menu_style(ui.style_mut());
            ui.set_min_width(160.0);
            for label in katarina_core::Label::ALL {
                if label_button(ui, label, true).clicked() {
                    chosen = Some(label);
                    ui.close();
                }
            }
        });
    });
    chosen
}

/// 메뉴 막대. 순서는 FilmCraft와 같고, 항목이 없는 메뉴(그래픽)는 아직 넣지 않는다.
pub const MENUS: &[Menu] = &[
    Menu {
        title: "파일",
        items: &[
            Item::Submenu(
                "새로 만들기",
                &[
                    Item::Command(Command::NewProject),
                    Item::Command(Command::NewSequence),
                    Item::Command(Command::SequenceFromClip),
                    Item::Command(Command::NewBin),
                    Item::Command(Command::NewBinFromSelection),
                    Item::Separator,
                    Item::Command(Command::NewAdjustmentLayer),
                    Item::Command(Command::NewBarsAndTone),
                    Item::Command(Command::NewBlackVideo),
                    Item::Command(Command::NewColorMatte),
                    Item::Command(Command::NewCountingLeader),
                    Item::Command(Command::NewTransparentVideo),
                ],
            ),
            Item::Command(Command::OpenProject),
            Item::Submenu(
                "최근 항목 열기",
                &[Item::Recent, Item::Separator, Item::Command(Command::ClearRecent)],
            ),
            Item::Separator,
            Item::Command(Command::Close),
            Item::Command(Command::CloseProject),
            Item::Command(Command::CloseAllProjects),
            Item::Command(Command::CloseAllOtherProjects),
            Item::Separator,
            Item::Command(Command::Save),
            Item::Command(Command::SaveAs),
            Item::Command(Command::SaveCopy),
            Item::Command(Command::SaveAll),
            Item::Command(Command::Revert),
            Item::Command(Command::RecoverUnsaved),
            Item::Separator,
            Item::Command(Command::LinkMedia),
            Item::Command(Command::MakeOffline),
            Item::Separator,
            Item::Command(Command::Import),
            Item::Command(Command::ImportFromMediaBrowser),
            Item::Command(Command::ImportImageSequence),
            Item::Separator,
            Item::Submenu(
                "내보내기",
                &[
                    Item::Command(Command::ExportEdl),
                    Item::Command(Command::ExportOmf),
                    Item::Command(Command::ExportAaf),
                    Item::Command(Command::ExportAle),
                    Item::Command(Command::ExportTimeline(Format::Otio)),
                    Item::Command(Command::ExportTimeline(Format::Fcp7Xml)),
                    Item::Command(Command::ExportTimeline(Format::Fcpxml)),
                    Item::Command(Command::ExportMedia),
                    Item::Command(Command::ExportCaptions),
                    Item::Command(Command::ExportTemplate(true)),
                ],
            ),
            Item::Separator,
            Item::Command(Command::ProjectManager),
        ],
    },
    Menu {
        title: "편집",
        items: &[
            Item::Command(Command::Undo),
            Item::Command(Command::Redo),
            Item::Separator,
            Item::Command(Command::Cut),
            Item::Command(Command::Copy),
            Item::Command(Command::Paste),
            Item::Command(Command::PasteInsert),
            Item::Command(Command::PasteAttributes),
            Item::Command(Command::RemoveAttributes),
            Item::Separator,
            Item::Command(Command::Clear),
            Item::Command(Command::RippleDelete),
            Item::Command(Command::RippleDeleteHead),
            Item::Separator,
            Item::Command(Command::SelectAll),
            Item::Command(Command::SelectAllMatching),
            Item::Command(Command::DeselectAll),
            Item::Separator,
            Item::Command(Command::Find),
            Item::Command(Command::FindNext),
            Item::Separator,
            Item::Command(Command::Duplicate),
            Item::Submenu("레이블", LABEL_ITEMS),
            Item::Separator,
            Item::Command(Command::RemoveUnused),
            Item::Command(Command::ConsolidateDuplicates),
            Item::Separator,
            Item::Command(Command::EditOriginal),
            Item::Separator,
            Item::Command(Command::KeyboardShortcuts),
            Item::Settings,
        ],
    },
    Menu {
        title: "클립",
        items: &[
            Item::Command(Command::RenameClip),
            Item::Command(Command::MakeSubclip),
            Item::Command(Command::EditSubclip),
            Item::Submenu(
                "수정",
                &[
                    Item::Command(Command::AudioChannels),
                    Item::Command(Command::InterpretFootage),
                    Item::Command(Command::ModifyTimecode),
                ],
            ),
            Item::Submenu(
                "프록시",
                &[
                    Item::Command(Command::CreateProxies),
                    Item::Command(Command::AttachProxy),
                    Item::Command(Command::DetachProxies),
                ],
            ),
            Item::Separator,
            Item::Submenu(
                "비디오 옵션",
                &[
                    Item::Command(Command::FrameHoldOptions),
                    Item::Command(Command::AddFrameHold),
                    Item::Command(Command::InsertFrameHoldSegment),
                    Item::Command(Command::FieldOptions),
                    Item::Submenu(
                        "시간 보간",
                        &[
                            Item::Check(Command::TimeInterpolation(
                                katarina_core::TimeInterpolation::FrameSampling,
                            )),
                            Item::Check(Command::TimeInterpolation(
                                katarina_core::TimeInterpolation::FrameBlending,
                            )),
                            Item::Check(Command::TimeInterpolation(
                                katarina_core::TimeInterpolation::OpticalFlow,
                            )),
                        ],
                    ),
                    Item::Separator,
                    Item::Check(Command::ScaleToFrameSize),
                    Item::Command(Command::FitToFrame),
                    Item::Command(Command::FillFrame),
                ],
            ),
            Item::Submenu(
                "오디오 옵션",
                &[
                    Item::Command(Command::AudioGain),
                    Item::Command(Command::BreakoutToMono),
                    Item::Command(Command::ExtractAudio),
                ],
            ),
            Item::Separator,
            Item::Command(Command::SpeedDuration),
            Item::Submenu(
                "리믹스",
                &[
                    Item::Command(Command::EnableRemix),
                    Item::Command(Command::RemixProperties),
                    Item::Command(Command::RevertRemix),
                ],
            ),
            Item::Command(Command::SceneEditDetection),
            Item::Separator,
            Item::Command(Command::Synchronize),
            Item::Command(Command::MergeClips),
            Item::Command(Command::Nest),
            Item::Command(Command::RevealNested),
            Item::Command(Command::CreateMulticam),
            Item::Submenu(
                "멀티 카메라",
                &[
                    Item::Check(Command::EnableMulticam),
                    Item::Command(Command::FlattenMulticam),
                    Item::Command(Command::EditCameras),
                    Item::Separator,
                    Item::Check(Command::Camera(0)),
                    Item::Check(Command::Camera(1)),
                    Item::Check(Command::Camera(2)),
                    Item::Check(Command::Camera(3)),
                    Item::Check(Command::Camera(4)),
                    Item::Check(Command::Camera(5)),
                    Item::Check(Command::Camera(6)),
                    Item::Check(Command::Camera(7)),
                    Item::Check(Command::Camera(8)),
                ],
            ),
            Item::Separator,
            Item::Command(Command::Insert),
            Item::Command(Command::Overwrite),
            Item::Command(Command::AutomateToSequence),
            Item::Submenu(
                "클립으로 바꾸기",
                &[
                    Item::Command(Command::ReplaceFromSource),
                    Item::Command(Command::ReplaceFromSourceMatchFrame),
                    Item::Command(Command::ReplaceFromBin),
                ],
            ),
            Item::Separator,
            Item::Check(Command::Enable),
            Item::Command(Command::Link),
            Item::Command(Command::Group),
            Item::Command(Command::Ungroup),
        ],
    },
    Menu {
        title: "시퀀스",
        items: &[
            Item::Command(Command::SequenceSettings),
            Item::Separator,
            Item::Command(Command::RenderEffectsInToOut),
            Item::Command(Command::RenderInToOut),
            Item::Command(Command::RenderSelection),
            Item::Command(Command::DeleteRenderFiles),
            Item::Command(Command::DeleteRenderFilesInToOut),
            Item::Separator,
            Item::Command(Command::AddEdit),
            Item::Command(Command::AddEditAllTracks),
            Item::Command(Command::TrimEdit),
            Item::Separator,
            Item::Command(Command::Lift),
            Item::Command(Command::Extract),
            Item::Separator,
            Item::Command(Command::ApplyVideoTransition),
            Item::Command(Command::ApplyAudioTransition),
            Item::Command(Command::ApplyDefaultTransitions),
            Item::Separator,
            Item::Command(Command::CloseGap),
            Item::Submenu(
                "빈 구간으로 이동",
                &[
                    Item::Command(Command::GoToNextGap),
                    Item::Command(Command::GoToPreviousGap),
                    Item::Command(Command::GoToNextGapInTrack),
                    Item::Command(Command::GoToPreviousGapInTrack),
                ],
            ),
            Item::Separator,
            Item::Check(Command::ToggleSnap),
            Item::Check(Command::ToggleLinkedSelection),
            Item::Check(Command::SelectionFollowsPlayhead),
            Item::Check(Command::ShowThroughEdits),
            Item::Command(Command::NormalizeMix),
            Item::Separator,
            Item::Command(Command::MakeSubsequence),
            Item::Command(Command::SimplifySequence),
            Item::Separator,
            Item::Command(Command::AddTracks),
            Item::Command(Command::DeleteTracks),
            Item::Command(Command::AddSubmix),
            Item::Separator,
            Item::Submenu(
                "자막",
                &[
                    Item::Command(Command::AddCaptionTrack),
                    Item::Command(Command::AddCaption),
                    Item::Separator,
                    Item::Command(Command::NextCaption),
                    Item::Command(Command::PreviousCaption),
                    Item::Separator,
                    Item::Command(Command::ShowAllCaptionTracks),
                    Item::Command(Command::HideAllCaptionTracks),
                ],
            ),
            Item::Separator,
            Item::Command(Command::MatchFrame),
            Item::Command(Command::ReverseMatchFrame),
        ],
    },
    Menu {
        title: "마커",
        items: &[
            Item::Command(Command::MarkIn),
            Item::Command(Command::MarkOut),
            Item::Command(Command::MarkClip),
            Item::Command(Command::MarkSelection),
            Item::Submenu(
                "분할 표시",
                &[
                    Item::Command(Command::MarkSplit(SplitSide::VideoIn)),
                    Item::Command(Command::MarkSplit(SplitSide::VideoOut)),
                    Item::Command(Command::MarkSplit(SplitSide::AudioIn)),
                    Item::Command(Command::MarkSplit(SplitSide::AudioOut)),
                ],
            ),
            Item::Separator,
            Item::Command(Command::GoToIn),
            Item::Command(Command::GoToOut),
            Item::Submenu(
                "분할 지점으로 이동",
                &[
                    Item::Command(Command::GoToSplit(SplitSide::VideoIn)),
                    Item::Command(Command::GoToSplit(SplitSide::VideoOut)),
                    Item::Command(Command::GoToSplit(SplitSide::AudioIn)),
                    Item::Command(Command::GoToSplit(SplitSide::AudioOut)),
                ],
            ),
            Item::Separator,
            Item::Command(Command::ClearIn),
            Item::Command(Command::ClearOut),
            Item::Command(Command::ClearInOut),
            Item::Separator,
            Item::Command(Command::AddMarker),
            Item::Command(Command::AddRangeMarker),
            Item::Command(Command::AddRangeMarkerInOut),
            Item::Command(Command::GoToNextMarker),
            Item::Command(Command::GoToPreviousMarker),
            Item::Command(Command::ClearMarker),
            Item::Command(Command::ExportMarkersCsv),
            Item::Command(Command::ClearMarkers),
            Item::Command(Command::ShowAllMarkerColors),
            Item::Command(Command::AddChapterMarker),
            Item::Command(Command::AddFlashCueMarker),
            Item::Separator,
            Item::Check(Command::RippleSequenceMarkers),
            Item::Check(Command::CopyPasteMarkers),
        ],
    },
    Menu {
        title: "그래픽",
        items: &[
            Item::Submenu(
                "새 레이어",
                &[
                    Item::Command(Command::NewLayer(NewLayer::Text)),
                    Item::Command(Command::NewLayer(NewLayer::VerticalText)),
                    Item::Command(Command::NewLayer(NewLayer::Rectangle)),
                    Item::Command(Command::NewLayer(NewLayer::Ellipse)),
                    Item::Command(Command::NewLayer(NewLayer::Polygon)),
                    Item::Command(Command::NewLayer(NewLayer::FromFile)),
                ],
            ),
            Item::Submenu(
                "비디오 프레임에 정렬",
                &[
                    Item::Command(Command::AlignFrame(Edge::Left)),
                    Item::Command(Command::AlignFrame(Edge::HCenter)),
                    Item::Command(Command::AlignFrame(Edge::Right)),
                    Item::Command(Command::AlignFrame(Edge::Top)),
                    Item::Command(Command::AlignFrame(Edge::VCenter)),
                    Item::Command(Command::AlignFrame(Edge::Bottom)),
                ],
            ),
            Item::Submenu(
                "그룹으로 비디오 프레임에 정렬",
                &[
                    Item::Command(Command::AlignGroup(Edge::Left)),
                    Item::Command(Command::AlignGroup(Edge::HCenter)),
                    Item::Command(Command::AlignGroup(Edge::Right)),
                    Item::Command(Command::AlignGroup(Edge::Top)),
                    Item::Command(Command::AlignGroup(Edge::VCenter)),
                    Item::Command(Command::AlignGroup(Edge::Bottom)),
                ],
            ),
            Item::Submenu(
                "선택 영역에 정렬",
                &[
                    Item::Command(Command::AlignSelection(Edge::Left)),
                    Item::Command(Command::AlignSelection(Edge::HCenter)),
                    Item::Command(Command::AlignSelection(Edge::Right)),
                    Item::Command(Command::AlignSelection(Edge::Top)),
                    Item::Command(Command::AlignSelection(Edge::VCenter)),
                    Item::Command(Command::AlignSelection(Edge::Bottom)),
                ],
            ),
            Item::Submenu(
                "분포",
                &[
                    Item::Command(Command::Distribute(Spread::Vertical)),
                    Item::Command(Command::Distribute(Spread::VerticalSpace)),
                    Item::Command(Command::Distribute(Spread::Horizontal)),
                    Item::Command(Command::Distribute(Spread::HorizontalSpace)),
                ],
            ),
            Item::Submenu(
                "배치",
                &[
                    Item::Command(Command::Arrange(Arrange::Front)),
                    Item::Command(Command::Arrange(Arrange::Forward)),
                    Item::Command(Command::Arrange(Arrange::Backward)),
                    Item::Command(Command::Arrange(Arrange::Back)),
                ],
            ),
            Item::Submenu(
                "선택",
                &[
                    Item::Command(Command::SelectGraphic(true)),
                    Item::Command(Command::SelectGraphic(false)),
                    Item::Command(Command::SelectLayer(true)),
                    Item::Command(Command::SelectLayer(false)),
                ],
            ),
            Item::Command(Command::ResetGraphic),
            Item::Command(Command::ResetGraphicDuration),
            Item::Command(Command::ExportTemplate(false)),
            Item::Command(Command::InstallTemplate),
            Item::Command(Command::UpgradeCaptions),
            Item::Command(Command::UpgradeToSourceGraphic),
            Item::Command(Command::ReplaceFonts),
        ],
    },
    Menu {
        title: "보기",
        items: &[
            Item::Command(Command::ZoomIn),
            Item::Command(Command::ZoomOut),
            Item::Command(Command::ZoomToSequence),
            Item::Separator,
            Item::Submenu(
                "재생 해상도",
                &[
                    Item::Check(Command::PlaybackResolution(1)),
                    Item::Check(Command::PlaybackResolution(2)),
                    Item::Check(Command::PlaybackResolution(4)),
                    Item::Check(Command::PlaybackResolution(8)),
                    Item::Check(Command::PlaybackResolution(16)),
                ],
            ),
            Item::Submenu(
                "일시 정지 해상도",
                &[
                    Item::Check(Command::PausedResolution(1)),
                    Item::Check(Command::PausedResolution(2)),
                    Item::Check(Command::PausedResolution(4)),
                    Item::Check(Command::PausedResolution(8)),
                    Item::Check(Command::PausedResolution(16)),
                ],
            ),
            Item::Check(Command::HighQualityPlayback),
            Item::Check(Command::ToggleProxies),
            Item::Submenu(
                "표시 모드",
                &[
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Composite)),
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Alpha)),
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Red)),
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Green)),
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Blue)),
                ],
            ),
            Item::Submenu(
                "확대/축소 비율",
                &[
                    Item::Check(Command::Magnification(None)),
                    Item::Separator,
                    Item::Check(Command::Magnification(Some(10))),
                    Item::Check(Command::Magnification(Some(25))),
                    Item::Check(Command::Magnification(Some(50))),
                    Item::Check(Command::Magnification(Some(75))),
                    Item::Check(Command::Magnification(Some(100))),
                    Item::Check(Command::Magnification(Some(150))),
                    Item::Check(Command::Magnification(Some(200))),
                    Item::Check(Command::Magnification(Some(400))),
                    Item::Check(Command::Magnification(Some(800))),
                    Item::Check(Command::Magnification(Some(1600))),
                ],
            ),
            Item::Separator,
            Item::Check(Command::ShowRulers),
            Item::Check(Command::ShowGuides),
            Item::Check(Command::LockGuides),
            Item::Command(Command::AddGuide),
            Item::Command(Command::ClearGuides),
            Item::Separator,
            Item::Check(Command::MulticamView),
            Item::Separator,
            Item::Submenu(
                "안내선 템플릿",
                &[
                    Item::Check(Command::SafeMargins),
                    Item::Separator,
                    Item::Command(Command::SaveGuidesAsTemplate),
                    Item::Command(Command::ManageGuides),
                ],
            ),
        ],
    },
    Menu {
        title: "창",
        items: &[
            Item::Submenu(
                "작업 영역",
                &[
                    Item::Check(Command::WorkspaceEditing),
                    Item::Check(Command::WorkspaceAssembly),
                    Item::Check(Command::WorkspaceColor),
                    Item::Check(Command::WorkspaceEffects),
                    Item::Check(Command::WorkspaceAudio),
                    Item::Check(Command::WorkspaceCaptions),
                    Item::Check(Command::WorkspaceVertical),
                    Item::Check(Command::WorkspaceAllPanels),
                    Item::Separator,
                    Item::Command(Command::ResetWorkspace),
                ],
            ),
            Item::Separator,
            Item::Command(Command::ShowPanel(Panel::AudioMeters)),
            Item::Command(Command::ShowPanel(Panel::AudioTrackMixer)),
            Item::Command(Command::ShowPanel(Panel::ColorGrading)),
            Item::Command(Command::ShowPanel(Panel::EffectControls)),
            Item::Command(Command::ShowPanel(Panel::Effects)),
            Item::Command(Command::ShowPanel(Panel::EssentialGraphics)),
            Item::Command(Command::ShowPanel(Panel::EssentialSound)),
            Item::Command(Command::ShowPanel(Panel::History)),
            Item::Command(Command::ShowPanel(Panel::Info)),
            Item::Command(Command::ShowPanel(Panel::Markers)),
            Item::Command(Command::ShowPanel(Panel::MediaBrowser)),
            Item::Command(Command::ShowPanel(Panel::Program)),
            Item::Command(Command::ShowPanel(Panel::Project)),
            Item::Command(Command::ShowPanel(Panel::Properties)),
            Item::Command(Command::ShowPanel(Panel::Source)),
            Item::Command(Command::ShowPanel(Panel::Text)),
            Item::Command(Command::ShowPanel(Panel::Timeline)),
            Item::Command(Command::ShowPanel(Panel::Tools)),
            Item::Command(Command::ShowPanel(Panel::VideoScopes)),
        ],
    },
    Menu {
        title: "도움말",
        items: &[
            Item::Command(Command::ReportIssue),
            Item::Command(Command::RevealLogFiles),
            Item::Command(Command::SystemReport),
            Item::Command(Command::CheckForUpdates),
        ],
    },
];

/// 메뉴 항목들의 명령과 하위 메뉴 이름을 붙인 이름("새로 만들기 ▸ 빈").
fn walk(items: &[Item], path: &str, out: &mut Vec<(Command, String)>) {
    for item in items {
        match item {
            Item::Command(command) | Item::Check(command) => out.push((*command, format!("{path}{}", command.label()))),
            Item::Submenu(title, items) => walk(items, &format!("{path}{title} ▸ "), out),
            Item::Settings => walk(SETTINGS, &format!("{path}설정 ▸ "), out),
            Item::Separator | Item::Recent => {}
        }
    }
}

/// 분할 표시의 쪽(FilmCraft `Side`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SplitSide {
    VideoIn,
    VideoOut,
    AudioIn,
    AudioOut,
}

impl SplitSide {
    pub fn label(self) -> &'static str {
        match self {
            SplitSide::VideoIn => "비디오 입력",
            SplitSide::VideoOut => "비디오 출력",
            SplitSide::AudioIn => "오디오 입력",
            SplitSide::AudioOut => "오디오 출력",
        }
    }

    /// 분할 표시에서 이 쪽의 자리.
    pub fn of<T>(self, split: &mut katarina_core::SplitMarks<T>) -> &mut Option<T> {
        match self {
            SplitSide::VideoIn => &mut split.video_in,
            SplitSide::VideoOut => &mut split.video_out,
            SplitSide::AudioIn => &mut split.audio_in,
            SplitSide::AudioOut => &mut split.audio_out,
        }
    }

    /// 이 쪽의 분할 지점: 분할 표시가 없으면 보통 표시(시작 또는 끝).
    pub fn get<T: Copy>(self, mut split: katarina_core::SplitMarks<T>, marks: katarina_core::Marks<T>) -> Option<T> {
        let normal = match self {
            SplitSide::VideoIn | SplitSide::AudioIn => marks.mark_in,
            SplitSide::VideoOut | SplitSide::AudioOut => marks.mark_out,
        };
        self.of(&mut split).or(normal)
    }
}

/// 작업 영역 명령과 그 배치(창 ▸ 작업 영역의 순서, FilmCraft와 같다).
pub const WORKSPACES: [(Command, crate::dock::Workspace); 8] = [
    (Command::WorkspaceEditing, crate::dock::Workspace::Editing),
    (Command::WorkspaceAssembly, crate::dock::Workspace::Assembly),
    (Command::WorkspaceColor, crate::dock::Workspace::Color),
    (Command::WorkspaceEffects, crate::dock::Workspace::Effects),
    (Command::WorkspaceAudio, crate::dock::Workspace::Audio),
    (Command::WorkspaceCaptions, crate::dock::Workspace::CaptionsAndGraphics),
    (Command::WorkspaceVertical, crate::dock::Workspace::Vertical),
    (Command::WorkspaceAllPanels, crate::dock::Workspace::AllPanels),
];

/// 모든 메뉴 항목의 명령.
pub fn menu_commands() -> Vec<Command> {
    let mut out = Vec::new();
    for menu in MENUS {
        walk(menu.items, "", &mut out);
    }
    out.into_iter().map(|(command, _)| command).collect()
}

/// 단축키로 실행할 수 있는 모든 명령.
pub fn shortcut_commands() -> Vec<Command> {
    shortcut_groups()
        .into_iter()
        .flat_map(|(_, commands)| commands)
        .map(|(command, _)| command)
        .collect()
}

/// 단축키로 실행할 수 있는 명령과 그 이름을 묶음(메뉴, 그 밖의 명령, 도구)으로. 두 메뉴에 있는 명령은 앞의 것에만
/// 둔다.
pub fn shortcut_groups() -> Vec<(&'static str, Vec<(Command, String)>)> {
    let mut groups: Vec<(&'static str, Vec<(Command, String)>)> = MENUS
        .iter()
        .map(|menu| {
            let mut commands = Vec::new();
            walk(menu.items, "", &mut commands);
            (menu.title, commands)
        })
        .collect();
    let named = |commands: &[Command]| commands.iter().map(|c| (*c, c.label())).collect::<Vec<_>>();
    groups.push((
        "그 밖의 명령",
        named(&[
            Command::Quit,
            Command::PlayStop,
            Command::ShuttleForward,
            Command::ShuttleReverse,
            Command::ShuttleStop,
            Command::SlowForward,
            Command::SlowReverse,
            Command::StepBack,
            Command::StepForward,
            Command::StepBack5,
            Command::StepForward5,
            Command::PreviousEdit,
            Command::NextEdit,
            Command::GoToStart,
            Command::GoToEnd,
            Command::Deselect,
            Command::ClipVolume(true, false),
            Command::ClipVolume(false, false),
            Command::ClipVolume(true, true),
            Command::ClipVolume(false, true),
            Command::MaximizeFrame,
            Command::MaximizeFrameUnderCursor,
            Command::MulticamRecord,
        ]),
    ));
    groups.push((
        "트리밍",
        named(&[
            Command::ToggleTrimType,
            Command::TrimBackward,
            Command::TrimForward,
            Command::TrimBackwardMany,
            Command::TrimForwardMany,
            Command::ExtendSelectedEdit,
            Command::TrimToPlayhead(false, true),
            Command::TrimToPlayhead(true, true),
            Command::TrimToPlayhead(false, false),
            Command::TrimToPlayhead(true, false),
            Command::ExtendEdit(false),
            Command::ExtendEdit(true),
        ]),
    ));
    let cameras: Vec<Command> = (0..9)
        .map(Command::SelectCamera)
        .chain((0..9).map(Command::CutToCamera))
        .collect();
    groups.push(("멀티 카메라", named(&cameras)));
    let tools: Vec<Command> = Tool::GROUPS
        .iter()
        .flat_map(|g| g.iter())
        .map(|t| Command::Tool(*t))
        .collect();
    groups.push(("도구", named(&tools)));
    let mut seen = std::collections::HashSet::new();
    for (_, commands) in &mut groups {
        commands.retain(|(c, _)| seen.insert(*c));
    }
    groups
}

/// 메뉴 항목의 상태: 쓸 수 있는지, 켜져 있는지.
pub struct MenuState<'a> {
    pub enabled: &'a dyn Fn(Command) -> bool,
    pub checked: &'a dyn Fn(Command) -> bool,
    /// 메뉴에 보이는 단축키(키보드 단축키에서 바꾼 것).
    pub shortcut: &'a dyn Fn(Command) -> Option<KeyboardShortcut>,
    /// 최근 프로젝트의 파일 이름(새것부터).
    pub recent: &'a [String],
}

/// 메뉴 막대를 창 안에 그린다(macOS가 아닌 운영체제). 고른 명령을 돌려준다.
pub fn menu_bar(ui: &mut egui::Ui, state: &MenuState<'_>) -> Option<Command> {
    let mut chosen = None;
    for menu in MENUS {
        ui.menu_button(menu.title, |ui| {
            theme_menu(ui);
            if let Some(command) = items(ui, menu.items, state) {
                chosen = Some(command);
                ui.close();
            }
        });
    }
    chosen
}

fn theme_menu(ui: &mut egui::Ui) {
    crate::theme::menu_style(ui.style_mut());
    ui.set_min_width(220.0);
}

fn items(ui: &mut egui::Ui, items: &[Item], state: &MenuState<'_>) -> Option<Command> {
    let mut chosen = None;
    for item in items {
        match item {
            Item::Command(Command::Label(label)) => {
                if label_button(ui, *label, (state.enabled)(Command::Label(*label))).clicked() {
                    chosen = Some(Command::Label(*label));
                }
            }
            Item::Command(command) | Item::Check(command) => {
                let label = match item {
                    Item::Check(_) if (state.checked)(*command) => format!("✓ {}", command.label()),
                    _ => command.label(),
                };
                let mut button = egui::Button::new(label);
                if let Some(shortcut) = (state.shortcut)(*command) {
                    button = button.shortcut_text(ui.ctx().format_shortcut(&shortcut));
                }
                if ui.add_enabled((state.enabled)(*command), button).clicked() {
                    chosen = Some(*command);
                }
            }
            Item::Submenu(title, sub) => {
                ui.menu_button(*title, |ui| {
                    theme_menu(ui);
                    if let Some(command) = self::items(ui, sub, state) {
                        chosen = Some(command);
                        ui.close();
                    }
                });
            }
            Item::Separator => {
                ui.separator();
            }
            Item::Settings => {
                ui.separator();
                ui.menu_button("설정", |ui| {
                    theme_menu(ui);
                    if let Some(command) = self::items(ui, SETTINGS, state) {
                        chosen = Some(command);
                        ui.close();
                    }
                });
            }
            Item::Recent => {
                for (n, name) in state.recent.iter().enumerate() {
                    if ui.button(name).clicked() {
                        chosen = Some(Command::OpenRecent(n));
                    }
                }
            }
        }
    }
    chosen
}
