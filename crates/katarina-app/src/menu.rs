//! 메뉴와 단축키로 실행하는 명령, 그리고 메뉴 막대의 구성.
//!
//! 메뉴 이름, 위치, 단축키는 FilmCraft(프리미어 배치)와 같다. 한국어 표기는
//! FilmCraft의 한국어 번역(`crates/ui-egui/src/i18n/ko.tsv`, MIT/Apache-2.0)을 따른다.
//! 아직 만들지 않은 기능의 메뉴 항목은 넣지 않는다.

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use katarina_core::exchange::Format;
use katarina_i18n::{Language, t, t_dyn, tc, tf, tn};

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
    /// 파일 ▸ 새로 만들기 ▸ 검색 빈…: 찾기 조건을 저장한 빈을 만드는 창.
    NewSearchBin,
    /// 파일 ▸ 템플릿으로 저장…·새로 만들기 ▸ 템플릿에서 프로젝트….
    SaveAsTemplate,
    NewFromTemplate,
    /// 파일 ▸ 프로젝트 설정 ▸ 일반…·스크래치 디스크….
    ProjectSettingsGeneral,
    ProjectSettingsScratch,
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
    /// 편집 ▸ 언어 ▸ 그 언어(FilmCraft와 같다): 화면 언어를 바꾸고 설정 ▸ 일반 ▸ 인터페이스 언어에 남긴다.
    Language(Language),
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
    /// 파일 ▸ 내보내기 ▸ 유튜브 ▸ 현재 작업 영상 내보내기…: 지금 시퀀스를 내보내 유튜브에 올리는 창을 연다.
    UploadToYoutube,
    /// 파일 ▸ 내보내기 ▸ 유튜브 ▸ 외부 영상 파일 내보내기…: 고른 영상 파일을 유튜브에 올리는 창을 연다.
    UploadFileToYoutube,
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
    /// 보이스오버 녹음: 녹음 활성 트랙(없으면 대상 트랙, 그것도 없으면 A1)에 녹음을 시작하거나 녹음 중인 것을 멈춘다.
    VoiceOverRecord,
    /// 보이스오버 녹음 설정….
    VoiceOverSettings,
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
    /// 창 ▸ 작업 영역의 사용자 작업 영역(이름 순 번호, [`MenuState::workspaces`]).
    UserWorkspace(usize),
    /// 도움말 ▸ Katarina 정보.
    About,
    /// 비교 보기의 기준을 재생 헤드로(메뉴에는 없고 단축키로 쓴다, FilmCraft와 같다).
    SetComparisonReference,
    /// 프로그램 모니터 전체 화면: 화면 전체에 시퀀스 그림만 보인다(메뉴에는 없고 프로그램 모니터의 단추와 단축키로
    /// 쓴다). Esc로 끝낸다.
    FullScreenProgram,
    /// 창 ▸ 작업 영역 ▸ 이 작업 영역에 변경 사항 저장·새 작업 영역으로 저장…·작업 영역 편집….
    SaveWorkspace,
    SaveWorkspaceAs,
    EditWorkspaces,
    ShowPanel(Panel),
    /// 프리셋 ▸ 프리셋 패널 열기·프리셋 가져오기….
    OpenPresets,
    ImportPresets,
    FindShorts,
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
    /// AI ▸ 받아쓰기.
    Transcribe,
    /// AI ▸ 대본으로 자막 만들기.
    CaptionsFromTranscript,
    /// AI ▸ 추임새 제거.
    RemoveFillers,
    /// AI ▸ 일시 정지 구간 제거.
    RemovePauses,
    /// AI ▸ AI 설정….
    AiSettings,
}

impl Command {
    /// 메뉴 항목 이름.
    pub fn label(self) -> String {
        match self {
            Command::NewProject => t!("프로젝트…").into(),
            Command::NewSequence => t!("시퀀스…").into(),
            Command::NewBin => t!("빈").into(),
            Command::NewBinFromSelection => t!("선택 항목으로 빈 만들기").into(),
            Command::NewSearchBin => t!("검색 빈…").into(),
            Command::ProjectSettingsGeneral => t!("일반…").into(),
            Command::SaveAsTemplate => t!("템플릿으로 저장…").into(),
            Command::NewFromTemplate => t!("템플릿에서 프로젝트…").into(),
            Command::ProjectSettingsScratch => t!("스크래치 디스크…").into(),
            Command::SequenceFromClip => t!("클립으로 시퀀스 만들기").into(),
            Command::NewAdjustmentLayer => t!("조정 레이어…").into(),
            Command::NewBarsAndTone => t!("컬러 바 및 톤…").into(),
            Command::NewBlackVideo => t!("블랙 비디오…").into(),
            Command::NewColorMatte => t!("색상 매트…").into(),
            Command::NewCountingLeader => t!("범용 카운트다운 리더…").into(),
            Command::NewTransparentVideo => t!("투명 비디오…").into(),
            Command::OpenProject => t!("프로젝트 열기…").into(),
            Command::Close => t!("닫기").into(),
            Command::CloseProject => t!("프로젝트 닫기").into(),
            Command::CloseAllProjects => t!("모든 프로젝트 닫기").into(),
            Command::CloseAllOtherProjects => t!("다른 프로젝트 모두 닫기").into(),
            Command::OpenRecent(n) => tf!("최근 항목 {n}", n = n + 1),
            Command::ClearRecent => t!("최근 파일 목록 지우기").into(),
            Command::Save => t!("저장").into(),
            Command::SaveAs => t!("다른 이름으로 저장…").into(),
            Command::SaveCopy => t!("사본 저장…").into(),
            Command::SaveAll => t!("모두 저장").into(),
            Command::Revert => t!("되돌리기").into(),
            Command::RecoverUnsaved => t!("저장 안 된 변경 사항 복구…").into(),
            Command::LinkMedia => t!("미디어 연결…").into(),
            Command::MakeOffline => t!("오프라인으로 만들기…").into(),
            Command::Preferences(page) => format!("{}…", page.title()),
            Command::KeyboardShortcuts => t!("키보드 단축키…").into(),
            Command::Language(language) => language.name().into(),
            Command::Import => t!("가져오기…").into(),
            Command::ImportImageSequence => t!("이미지 시퀀스 가져오기…").into(),
            Command::ImportFromMediaBrowser => t!("미디어 브라우저에서 가져오기").into(),
            Command::ExportMedia => t!("미디어…").into(),
            Command::ExportEdl => "EDL…".into(),
            Command::RenderEffectsInToOut => t!("시작~끝 효과 렌더").into(),
            Command::RenderInToOut => t!("시작~끝 렌더").into(),
            Command::RenderSelection => t!("선택 영역 렌더").into(),
            Command::DeleteRenderFiles => t!("렌더 파일 삭제").into(),
            Command::DeleteRenderFilesInToOut => t!("시작~끝 렌더 파일 삭제").into(),
            Command::CreateProxies => t!("프록시 만들기…").into(),
            Command::ProjectManager => t!("프로젝트 관리자…").into(),
            Command::AttachProxy => t!("프록시 연결…").into(),
            Command::DetachProxies => t!("프록시 분리").into(),
            Command::ToggleProxies => t!("프록시 전환").into(),
            Command::ExportTimeline(format) => format!("{}…", format.name()),
            Command::ExportAle => "Avid Log Exchange…".into(),
            Command::ExportAaf => "AAF…".into(),
            Command::ExportOmf => "OMF…".into(),
            Command::ExportCaptions => t!("자막…").into(),
            Command::UploadToYoutube => t!("현재 작업 영상 내보내기…").into(),
            Command::UploadFileToYoutube => t!("외부 영상 파일 내보내기…").into(),
            Command::Undo => t!("실행 취소").into(),
            Command::Redo => t!("다시 실행").into(),
            Command::Cut => t!("잘라내기").into(),
            Command::Copy => t!("복사").into(),
            Command::Paste => t!("붙여넣기").into(),
            Command::PasteInsert => t!("삽입 붙여넣기").into(),
            Command::SelectAll => t!("모두 선택").into(),
            Command::DeselectAll => t!("모두 선택 해제").into(),
            Command::Enable => t!("사용").into(),
            Command::AddMarker => t!("마커 추가").into(),
            Command::AddRangeMarker => t!("범위 마커 추가").into(),
            Command::AddRangeMarkerInOut => t!("시작/끝에 범위 마커 추가").into(),
            Command::GoToNextMarker => t!("다음 마커로 이동").into(),
            Command::GoToPreviousMarker => t!("이전 마커로 이동").into(),
            Command::ClearMarker => t!("선택한 마커 지우기").into(),
            Command::ExportMarkersCsv => t!("마커를 CSV로 내보내기…").into(),
            Command::ClearMarkers => t!("마커 지우기").into(),
            Command::ShowAllMarkerColors => t!("모든 마커 색상 표시").into(),
            Command::AddChapterMarker => t!("챕터 마커 추가…").into(),
            Command::AddFlashCueMarker => t!("플래시 큐 마커 추가…").into(),
            Command::RippleSequenceMarkers => t!("시퀀스 마커 리플").into(),
            Command::CopyPasteMarkers => t!("복사/붙여넣기 시 시퀀스 마커 포함").into(),
            Command::Link => t!("연결").into(),
            Command::MatchFrame => t!("프레임 일치").into(),
            Command::SpeedDuration => t!("속도/지속 시간…").into(),
            Command::EnableRemix => t!("리믹스 사용").into(),
            Command::RemixProperties => t!("리믹스 속성…").into(),
            Command::RevertRemix => t!("리믹스 되돌리기").into(),
            Command::SceneEditDetection => t!("장면 편집 감지…").into(),
            Command::AudioGain => t!("오디오 게인…").into(),
            Command::ExtractAudio => t!("오디오 추출").into(),
            Command::RenameClip => t!("이름 바꾸기…").into(),
            Command::AudioChannels => t!("오디오 채널…").into(),
            Command::ModifyTimecode => t!("타임코드…").into(),
            Command::InterpretFootage => t!("푸티지 해석…").into(),
            Command::MakeSubclip => t!("하위 클립 만들기…").into(),
            Command::EditSubclip => t!("하위 클립 편집…").into(),
            Command::BreakoutToMono => t!("모노로 분리").into(),
            Command::Nest => t!("중첩…").into(),
            Command::RevealNested => t!("중첩 시퀀스 표시").into(),
            Command::MergeClips => t!("클립 병합…").into(),
            Command::CreateMulticam => t!("멀티 카메라 소스 시퀀스 만들기…").into(),
            Command::EnableMulticam => t!("사용").into(),
            Command::FlattenMulticam => t!("펼치기").into(),
            Command::EditCameras => t!("카메라 편집…").into(),
            Command::Synchronize => t!("동기화…").into(),
            Command::Camera(n) => tf!("카메라 {n}", n = n + 1),
            Command::SelectCamera(n) => tf!("카메라 {n} 선택", n = n + 1),
            // 3(삼)·6(육)은 받침이 있다.
            Command::CutToCamera(n) if matches!(n, 2 | 5) => tf!("카메라 {n}으로 전환", n = n + 1),
            Command::CutToCamera(n) => tf!("카메라 {n}로 전환", n = n + 1),
            Command::MulticamView => t!("멀티 카메라 보기").into(),
            Command::PlaybackResolution(1) | Command::PausedResolution(1) => t!("전체").into(),
            Command::PlaybackResolution(d) | Command::PausedResolution(d) => format!("1/{d}"),
            Command::HighQualityPlayback => t!("고품질 재생").into(),
            Command::DisplayMode(mode) => mode.label().into(),
            Command::TimeInterpolation(mode) => mode.label().into(),
            Command::Magnification(None) => t!("맞춤").into(),
            Command::Magnification(Some(p)) => format!("{p}%"),
            Command::SafeMargins => t!("세이프 마진").into(),
            Command::ShowRulers => t!("눈금자 표시").into(),
            Command::ShowGuides => t!("안내선 표시").into(),
            Command::LockGuides => t!("안내선 잠금").into(),
            Command::AddGuide => t!("안내선 추가…").into(),
            Command::ClearGuides => t!("안내선 지우기").into(),
            Command::SaveGuidesAsTemplate => t!("안내선을 템플릿으로 저장…").into(),
            Command::ManageGuides => t!("안내선 관리…").into(),
            Command::MulticamRecord => t!("멀티 카메라 녹화 켜기/끄기").into(),
            Command::VoiceOverRecord => t!("보이스오버 녹음").into(),
            Command::VoiceOverSettings => t!("보이스오버 녹음 설정…").into(),
            Command::AddFrameHold => t!("프레임 고정 추가").into(),
            Command::InsertFrameHoldSegment => t!("프레임 고정 세그먼트 삽입").into(),
            Command::FieldOptions => t!("필드 옵션…").into(),
            Command::ScaleToFrameSize => t!("프레임 크기로 비율 조정").into(),
            Command::FitToFrame => t!("프레임에 맞춤").into(),
            Command::FillFrame => t!("프레임 채우기").into(),
            Command::Clear => t!("지우기").into(),
            Command::RippleDelete => t!("리플 삭제").into(),
            Command::Insert => t!("삽입").into(),
            Command::Overwrite => t!("덮어쓰기").into(),
            Command::AddEdit => t!("편집점 추가").into(),
            Command::AddEditAllTracks => t!("모든 트랙에 편집점 추가").into(),
            Command::Lift => t!("구간 삭제 (간격 유지)").into(),
            Command::Extract => t!("구간 삭제 (간격 닫기)").into(),
            Command::ApplyVideoTransition => t!("비디오 전환 적용").into(),
            Command::ApplyAudioTransition => t!("오디오 전환 적용").into(),
            Command::CloseGap => t!("빈 구간 제거").into(),
            Command::GoToNextGap => t!("시퀀스의 다음 항목").into(),
            Command::GoToPreviousGap => t!("시퀀스의 이전 항목").into(),
            Command::GoToNextGapInTrack => t!("트랙의 다음 항목").into(),
            Command::GoToPreviousGapInTrack => t!("트랙의 이전 항목").into(),
            Command::MarkIn => t!("시작 표시").into(),
            Command::MarkOut => t!("끝 표시").into(),
            Command::MarkClip => t!("클립 표시").into(),
            Command::MarkSelection => t!("선택 영역 표시").into(),
            Command::MarkSplit(side) | Command::GoToSplit(side) => side.label().into(),
            Command::GoToIn => t!("시작 표시로 이동").into(),
            Command::GoToOut => t!("끝 표시로 이동").into(),
            Command::ClearIn => t!("시작 표시 지우기").into(),
            Command::ClearOut => t!("끝 표시 지우기").into(),
            Command::ClearInOut => t!("시작/끝 지우기").into(),
            Command::ToggleSnap => t!("타임라인에 스냅").into(),
            Command::ToggleLinkedSelection => t!("연결된 선택").into(),
            Command::AddCaption => t!("재생 헤드 위치에 자막 추가").into(),
            Command::AddCaptionTrack => t!("새 자막 트랙 추가").into(),
            Command::ShowAllCaptionTracks => t!("모든 자막 트랙 표시").into(),
            Command::HideAllCaptionTracks => t!("모든 자막 트랙 숨기기").into(),
            Command::NextCaption => t!("다음 자막 세그먼트로 이동").into(),
            Command::PreviousCaption => t!("이전 자막 세그먼트로 이동").into(),
            Command::MakeSubsequence => t!("하위 시퀀스 만들기").into(),
            Command::TrimEdit => t!("트림 편집").into(),
            Command::ToggleTrimType => t!("트림 유형 전환").into(),
            Command::TrimBackward => t!("뒤로 트림").into(),
            Command::TrimForward => t!("앞으로 트림").into(),
            Command::TrimBackwardMany => t!("여러 프레임 뒤로 트림").into(),
            Command::TrimForwardMany => t!("여러 프레임 앞으로 트림").into(),
            Command::ExtendSelectedEdit => t!("선택한 편집을 재생 헤드까지 확장").into(),
            Command::TrimToPlayhead(false, true) => t!("이전 편집점을 재생 헤드까지 리플 트림").into(),
            Command::TrimToPlayhead(true, true) => t!("다음 편집점을 재생 헤드까지 리플 트림").into(),
            Command::TrimToPlayhead(false, false) => t!("이전 편집점을 재생 헤드까지 트림").into(),
            Command::TrimToPlayhead(true, false) => t!("다음 편집점을 재생 헤드까지 트림").into(),
            Command::ExtendEdit(false) => t!("이전 편집을 재생 헤드까지 확장").into(),
            Command::ExtendEdit(true) => t!("다음 편집을 재생 헤드까지 확장").into(),
            Command::AddTracks => t!("트랙 추가…").into(),
            Command::SequenceSettings => t!("시퀀스 설정…").into(),
            Command::DeleteTracks => t!("트랙 삭제…").into(),
            Command::ZoomIn => t!("확대").into(),
            Command::ZoomOut => t!("축소").into(),
            Command::ZoomToSequence => t!("시퀀스에 맞게 확대/축소").into(),
            Command::WorkspaceEditing => tc!("workspace", "편집").into(),
            Command::WorkspaceColor => t!("색상").into(),
            Command::WorkspaceCaptions => t!("자막 및 그래픽").into(),
            Command::WorkspaceAssembly => t!("어셈블리").into(),
            Command::WorkspaceEffects => t!("효과").into(),
            Command::WorkspaceAudio => t!("오디오").into(),
            Command::WorkspaceVertical => t!("세로").into(),
            Command::WorkspaceAllPanels => t!("모든 패널").into(),
            Command::ResetWorkspace => t!("저장된 레이아웃으로 재설정").into(),
            Command::UserWorkspace(n) => tf!("작업 영역 {n}", n = n + 1),
            Command::SaveWorkspace => t!("이 작업 영역에 변경 사항 저장").into(),
            Command::SaveWorkspaceAs => t!("새 작업 영역으로 저장…").into(),
            Command::EditWorkspaces => t!("작업 영역 편집…").into(),
            Command::ShowPanel(panel) => panel.title().into(),
            Command::OpenPresets => t!("프리셋 패널 열기").into(),
            Command::ImportPresets => t!("프리셋 가져오기…").into(),
            Command::FindShorts => t!("쇼츠 후보 찾기…").into(),
            Command::ReportIssue => t!("문제 신고…").into(),
            Command::RevealLogFiles => t!("로그 파일 표시…").into(),
            Command::SystemReport => t!("시스템 호환성 보고서…").into(),
            Command::About => t!("Katarina 정보").into(),
            Command::SetComparisonReference => t!("비교 기준 설정").into(),
            Command::FullScreenProgram => t!("프로그램 모니터 전체 화면").into(),
            Command::CheckForUpdates => t!("업데이트 확인…").into(),
            Command::Quit => t!("Katarina 종료").into(),
            Command::PlayStop => t!("재생/정지").into(),
            Command::ShuttleForward => t!("오른쪽으로 셔틀").into(),
            Command::ShuttleReverse => t!("왼쪽으로 셔틀").into(),
            Command::ShuttleStop => t!("셔틀 정지").into(),
            Command::SlowForward => t!("오른쪽으로 느리게 셔틀").into(),
            Command::SlowReverse => t!("왼쪽으로 느리게 셔틀").into(),
            Command::StepBack => t!("1프레임 뒤로").into(),
            Command::StepForward => t!("1프레임 앞으로").into(),
            Command::StepBack5 => t!("5프레임 뒤로").into(),
            Command::StepForward5 => t!("5프레임 앞으로").into(),
            Command::PreviousEdit => t!("이전 편집 지점으로 이동").into(),
            Command::NextEdit => t!("다음 편집 지점으로 이동").into(),
            Command::GoToStart => t!("시퀀스 시작으로 이동").into(),
            Command::GoToEnd => t!("시퀀스 끝으로 이동").into(),
            Command::Tool(tool) => tool.name().into(),
            Command::NewLayer(what) => match what {
                NewLayer::Text => t!("텍스트"),
                NewLayer::VerticalText => t!("세로 텍스트"),
                NewLayer::FromFile => t!("파일에서…"),
                NewLayer::Rectangle => t!("사각형"),
                NewLayer::Ellipse => t!("타원"),
                NewLayer::Polygon => t!("다각형"),
            }
            .into(),
            Command::AlignFrame(edge) | Command::AlignSelection(edge) | Command::AlignGroup(edge) => {
                edge.label().into()
            }
            Command::Distribute(how) => how.label().into(),
            Command::Arrange(how) => how.label().into(),
            Command::SelectGraphic(next) => if next {
                t!("다음 그래픽 선택")
            } else {
                t!("이전 그래픽 선택")
            }
            .into(),
            Command::SelectLayer(next) => if next {
                t!("다음 레이어 선택")
            } else {
                t!("이전 레이어 선택")
            }
            .into(),
            Command::ResetGraphic => t!("모든 매개변수 재설정").into(),
            Command::ResetGraphicDuration => t!("지속 시간 재설정").into(),
            Command::UpgradeCaptions => t!("자막을 그래픽으로 변환").into(),
            Command::ClipVolume(up, many) => match (up, many) {
                (true, false) => t!("클립 볼륨 높이기"),
                (false, false) => t!("클립 볼륨 낮추기"),
                (true, true) => t!("클립 볼륨 크게 높이기"),
                (false, true) => t!("클립 볼륨 크게 낮추기"),
            }
            .into(),
            Command::UpgradeToSourceGraphic => t!("소스 그래픽으로 변환").into(),
            Command::ReplaceFonts => t!("프로젝트 글꼴 바꾸기…").into(),
            Command::ExportTemplate(false) => t!("모션 그래픽 템플릿으로 내보내기…").into(),
            Command::ExportTemplate(true) => t!("모션 그래픽 템플릿…").into(),
            Command::InstallTemplate => t!("모션 그래픽 템플릿 설치…").into(),
            Command::Deselect => t!("모두 선택 해제").into(),
            Command::MaximizeFrame => t!("활성 프레임 최대화/복원").into(),
            Command::MaximizeFrameUnderCursor => t!("커서 아래 프레임 최대화/복원").into(),
            Command::EditOriginal => t!("원본 편집").into(),
            Command::ExportFrame => t!("프레임 내보내기").into(),
            Command::RippleDeleteHead => t!("앞 프레임 리플 삭제").into(),
            Command::SelectAllMatching => t!("일치 항목 모두 선택").into(),
            Command::Duplicate => t!("복제").into(),
            Command::Label(label) => crate::theme::label_name(label),
            Command::SelectLabelGroup => t!("레이블 그룹 선택").into(),
            Command::RemoveUnused => t!("사용하지 않는 항목 제거").into(),
            Command::ConsolidateDuplicates => t!("중복 항목 통합").into(),
            Command::PasteAttributes => t!("특성 붙여넣기…").into(),
            Command::RemoveAttributes => t!("특성 제거…").into(),
            Command::Find => t!("찾기…").into(),
            Command::Group => t!("그룹").into(),
            Command::ShowThroughEdits => t!("연속 편집점 표시").into(),
            Command::NormalizeMix => t!("믹스 트랙 정규화…").into(),
            Command::AddSubmix => t!("오디오 서브믹스 트랙 추가").into(),
            Command::JoinThroughEdits => t!("통과 편집 결합").into(),
            Command::RevealInProject => t!("프로젝트에서 표시").into(),
            Command::ReverseMatchFrame => t!("역방향 프레임 일치").into(),
            Command::ApplyDefaultTransitions => t!("선택 항목에 기본 전환 적용").into(),
            Command::SelectionFollowsPlayhead => t!("재생 헤드 따라 선택").into(),
            Command::SimplifySequence => t!("시퀀스 단순화…").into(),
            Command::FrameHoldOptions => t!("프레임 고정 옵션…").into(),
            Command::AutomateToSequence => t!("시퀀스로 자동화…").into(),
            Command::ReplaceFromSource => t!("소스 모니터에서").into(),
            Command::ReplaceFromSourceMatchFrame => t!("소스 모니터에서, 프레임 일치").into(),
            Command::ReplaceFromBin => t!("빈에서").into(),
            Command::Ungroup => t!("그룹 해제").into(),
            Command::FindNext => t!("다음 찾기").into(),
            Command::Transcribe => t!("받아쓰기").into(),
            Command::CaptionsFromTranscript => t!("대본으로 자막 만들기").into(),
            Command::RemoveFillers => t!("추임새 제거").into(),
            Command::RemovePauses => t!("일시 정지 구간 제거").into(),
            Command::AiSettings => t!("AI 설정…").into(),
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
            Command::SequenceFromClip
            | Command::SaveAll
            | Command::Revert
            | Command::SceneEditDetection
            | Command::NewSearchBin
            | Command::ProjectSettingsGeneral
            | Command::ProjectSettingsScratch
            | Command::SaveAsTemplate
            | Command::NewFromTemplate => None,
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
            Command::Preferences(PrefsPage::General) => key(Modifiers::COMMAND, Key::Comma),
            Command::Preferences(_) => None,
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
            | Command::UploadToYoutube
            | Command::UploadFileToYoutube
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
            | Command::SetComparisonReference
            | Command::FullScreenProgram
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
            Command::VoiceOverRecord | Command::VoiceOverSettings => None,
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
            Command::UserWorkspace(_) | Command::SaveWorkspace | Command::SaveWorkspaceAs | Command::EditWorkspaces => {
                None
            }
            Command::ResetWorkspace => key(alt_shift, Key::Num0),
            Command::ShowPanel(panel) => panel.shortcut_digit().and_then(|digit| key(Modifiers::SHIFT, digit)),
            Command::ReportIssue
            | Command::RevealLogFiles
            | Command::SystemReport
            | Command::CheckForUpdates
            | Command::About
            | Command::OpenPresets
            | Command::ImportPresets
            | Command::FindShorts => None,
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
                Tool::RateStretch => key(Modifiers::NONE, Key::R),
                Tool::Razor => key(Modifiers::NONE, Key::C),
                Tool::Slip => key(Modifiers::NONE, Key::Y),
                Tool::Slide => key(Modifiers::NONE, Key::U),
                Tool::Hand => key(Modifiers::NONE, Key::H),
                Tool::Zoom => key(Modifiers::NONE, Key::Z),
                Tool::Pen => key(Modifiers::NONE, Key::P),
                Tool::Type => key(Modifiers::NONE, Key::T),
                Tool::Rectangle | Tool::Ellipse | Tool::VerticalType | Tool::Remix => None,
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
            Command::Transcribe
            | Command::CaptionsFromTranscript
            | Command::RemoveFillers
            | Command::RemovePauses
            | Command::AiSettings => None,
            Command::Language(_) => None,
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

/// 설정 창의 쪽(FilmCraft 설정의 범주, 같은 순서). 쪽을 더하면 [`SETTINGS`]에도 넣는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrefsPage {
    General,
    Appearance,
    Audio,
    AudioHardware,
    AutoSave,
    Color,
    Graphics,
    Labels,
    Media,
    MediaCache,
    Memory,
    Playback,
    Plugins,
    Timeline,
    Trim,
}

impl PrefsPage {
    pub const ALL: [PrefsPage; 15] = [
        PrefsPage::General,
        PrefsPage::Appearance,
        PrefsPage::Audio,
        PrefsPage::AudioHardware,
        PrefsPage::AutoSave,
        PrefsPage::Color,
        PrefsPage::Graphics,
        PrefsPage::Labels,
        PrefsPage::Media,
        PrefsPage::MediaCache,
        PrefsPage::Memory,
        PrefsPage::Playback,
        PrefsPage::Plugins,
        PrefsPage::Timeline,
        PrefsPage::Trim,
    ];

    pub fn title(self) -> &'static str {
        match self {
            PrefsPage::General => t!("일반"),
            PrefsPage::Appearance => t!("모양"),
            PrefsPage::Audio => t!("오디오"),
            PrefsPage::AudioHardware => t!("오디오 하드웨어"),
            PrefsPage::AutoSave => t!("자동 저장"),
            PrefsPage::Color => t!("색상"),
            PrefsPage::Graphics => t!("그래픽"),
            PrefsPage::Labels => tc!("preferences", "레이블"),
            PrefsPage::Media => t!("미디어"),
            PrefsPage::MediaCache => t!("미디어 캐시"),
            PrefsPage::Memory => t!("메모리"),
            PrefsPage::Playback => t!("재생"),
            PrefsPage::Plugins => t!("플러그인"),
            PrefsPage::Timeline => t!("타임라인"),
            PrefsPage::Trim => t!("트림"),
        }
    }
}

/// 설정 하위 메뉴의 항목(쪽마다 하나, 같은 순서).
pub const SETTINGS: &[Item] = &[
    Item::Command(Command::Preferences(PrefsPage::General)),
    Item::Command(Command::Preferences(PrefsPage::Appearance)),
    Item::Command(Command::Preferences(PrefsPage::Audio)),
    Item::Command(Command::Preferences(PrefsPage::AudioHardware)),
    Item::Command(Command::Preferences(PrefsPage::AutoSave)),
    Item::Command(Command::Preferences(PrefsPage::Color)),
    Item::Command(Command::Preferences(PrefsPage::Graphics)),
    Item::Command(Command::Preferences(PrefsPage::Labels)),
    Item::Command(Command::Preferences(PrefsPage::Media)),
    Item::Command(Command::Preferences(PrefsPage::MediaCache)),
    Item::Command(Command::Preferences(PrefsPage::Memory)),
    Item::Command(Command::Preferences(PrefsPage::Playback)),
    Item::Command(Command::Preferences(PrefsPage::Plugins)),
    Item::Command(Command::Preferences(PrefsPage::Timeline)),
    Item::Command(Command::Preferences(PrefsPage::Trim)),
];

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
            Edge::Left => t!("왼쪽"),
            Edge::HCenter => t!("가로 중앙"),
            Edge::Right => t!("오른쪽"),
            Edge::Top => t!("위쪽"),
            Edge::VCenter => t!("세로 중앙"),
            Edge::Bottom => t!("아래쪽"),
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
            Spread::Vertical => t!("세로 분포"),
            Spread::VerticalSpace => t!("세로 간격 분포"),
            Spread::Horizontal => t!("가로 분포"),
            Spread::HorizontalSpace => t!("가로 간격 분포"),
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
            Arrange::Front => t!("맨 앞으로 가져오기"),
            Arrange::Forward => t!("앞으로 가져오기"),
            Arrange::Backward => t!("뒤로 보내기"),
            Arrange::Back => t!("맨 뒤로 보내기"),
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
    /// 사용자 작업 영역 목록(이름 순, 지금 작업 영역이면 ✓).
    UserWorkspaces,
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

/// 편집 ▸ 언어: 화면 언어마다 하나, 그 언어로 쓴 이름(FilmCraft와 같다). 지금 언어에 ✓.
const LANGUAGE_ITEMS: &[Item] = &[
    Item::Check(Command::Language(Language::Ko)),
    Item::Check(Command::Language(Language::En)),
];

/// 레이블 색 하나의 메뉴 항목: 이름 앞에 색 견본을 그린다(FilmCraft와 같다).
pub fn label_button(ui: &mut egui::Ui, label: katarina_core::Label, enabled: bool) -> egui::Response {
    let name = crate::theme::label_name(label);
    let response = ui.add_enabled(enabled, egui::Button::new(format!("     {name}")));
    // 읽어 주는 이름에는 견본 자리의 빈칸을 넣지 않는다.
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
    let rect = response.rect;
    let swatch = egui::Rect::from_center_size(
        egui::pos2(rect.left() + ui.spacing().button_padding.x + 6.0, rect.center().y),
        egui::vec2(10.0, 10.0),
    );
    let [r, g, b] = crate::theme::label_rgb(label);
    let colour = egui::Color32::from_rgb(r, g, b);
    ui.painter()
        .rect_filled(swatch, 1.0, if enabled { colour } else { colour.gamma_multiply(0.4) });
    response
}

/// 클립·항목 메뉴의 레이블 하위 메뉴: 고른 색.
pub fn label_menu(ui: &mut egui::Ui, enabled: bool) -> Option<katarina_core::Label> {
    let mut chosen = None;
    ui.add_enabled_ui(enabled, |ui| {
        ui.menu_button(t!("레이블"), |ui| {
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
        title: tn!("파일"),
        items: &[
            Item::Submenu(
                tn!("새로 만들기"),
                &[
                    Item::Command(Command::NewProject),
                    Item::Command(Command::NewFromTemplate),
                    Item::Command(Command::NewSequence),
                    Item::Command(Command::SequenceFromClip),
                    Item::Command(Command::NewBin),
                    Item::Command(Command::NewBinFromSelection),
                    Item::Command(Command::NewSearchBin),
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
                tn!("최근 항목 열기"),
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
            Item::Command(Command::SaveAsTemplate),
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
                tn!("내보내기"),
                &[
                    Item::Command(Command::ExportEdl),
                    Item::Command(Command::ExportOmf),
                    Item::Command(Command::ExportAaf),
                    Item::Command(Command::ExportAle),
                    Item::Command(Command::ExportTimeline(Format::Otio)),
                    Item::Command(Command::ExportTimeline(Format::Fcp7Xml)),
                    Item::Command(Command::ExportTimeline(Format::Fcpxml)),
                    Item::Command(Command::ExportMedia),
                    Item::Submenu(
                        tn!("유튜브"),
                        &[
                            Item::Command(Command::UploadToYoutube),
                            Item::Command(Command::UploadFileToYoutube),
                        ],
                    ),
                    Item::Command(Command::ExportCaptions),
                    Item::Command(Command::ExportTemplate(true)),
                ],
            ),
            Item::Separator,
            Item::Submenu(
                tn!("프로젝트 설정"),
                &[
                    Item::Command(Command::ProjectSettingsGeneral),
                    Item::Command(Command::ProjectSettingsScratch),
                ],
            ),
            Item::Command(Command::ProjectManager),
        ],
    },
    Menu {
        title: tn!("편집"),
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
            Item::Submenu(tn!("레이블"), LABEL_ITEMS),
            Item::Separator,
            Item::Command(Command::RemoveUnused),
            Item::Command(Command::ConsolidateDuplicates),
            Item::Separator,
            Item::Command(Command::EditOriginal),
            Item::Separator,
            Item::Submenu(tn!("언어"), LANGUAGE_ITEMS),
            Item::Command(Command::KeyboardShortcuts),
            Item::Settings,
        ],
    },
    Menu {
        title: tn!("클립"),
        items: &[
            Item::Command(Command::RenameClip),
            Item::Command(Command::MakeSubclip),
            Item::Command(Command::EditSubclip),
            Item::Submenu(
                tn!("수정"),
                &[
                    Item::Command(Command::AudioChannels),
                    Item::Command(Command::InterpretFootage),
                    Item::Command(Command::ModifyTimecode),
                ],
            ),
            Item::Submenu(
                tn!("프록시"),
                &[
                    Item::Command(Command::CreateProxies),
                    Item::Command(Command::AttachProxy),
                    Item::Command(Command::DetachProxies),
                ],
            ),
            Item::Separator,
            Item::Submenu(
                tn!("비디오 옵션"),
                &[
                    Item::Command(Command::FrameHoldOptions),
                    Item::Command(Command::AddFrameHold),
                    Item::Command(Command::InsertFrameHoldSegment),
                    Item::Command(Command::FieldOptions),
                    Item::Submenu(
                        tn!("시간 보간"),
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
                tn!("오디오 옵션"),
                &[
                    Item::Command(Command::AudioGain),
                    Item::Command(Command::BreakoutToMono),
                    Item::Command(Command::ExtractAudio),
                ],
            ),
            Item::Separator,
            Item::Command(Command::SpeedDuration),
            Item::Submenu(
                tn!("리믹스"),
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
                tn!("멀티 카메라"),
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
                tn!("클립으로 바꾸기"),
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
        title: tn!("시퀀스"),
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
                tn!("빈 구간으로 이동"),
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
                tn!("자막"),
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
        title: tn!("마커"),
        items: &[
            Item::Command(Command::MarkIn),
            Item::Command(Command::MarkOut),
            Item::Command(Command::MarkClip),
            Item::Command(Command::MarkSelection),
            Item::Submenu(
                tn!("분할 표시"),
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
                tn!("분할 지점으로 이동"),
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
        title: tn!("그래픽"),
        items: &[
            Item::Submenu(
                tn!("새 레이어"),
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
                tn!("비디오 프레임에 정렬"),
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
                tn!("그룹으로 비디오 프레임에 정렬"),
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
                tn!("선택 영역에 정렬"),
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
                tn!("분포"),
                &[
                    Item::Command(Command::Distribute(Spread::Vertical)),
                    Item::Command(Command::Distribute(Spread::VerticalSpace)),
                    Item::Command(Command::Distribute(Spread::Horizontal)),
                    Item::Command(Command::Distribute(Spread::HorizontalSpace)),
                ],
            ),
            Item::Submenu(
                tn!("배치"),
                &[
                    Item::Command(Command::Arrange(Arrange::Front)),
                    Item::Command(Command::Arrange(Arrange::Forward)),
                    Item::Command(Command::Arrange(Arrange::Backward)),
                    Item::Command(Command::Arrange(Arrange::Back)),
                ],
            ),
            Item::Submenu(
                tn!("선택"),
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
        title: tn!("보기"),
        items: &[
            Item::Command(Command::ZoomIn),
            Item::Command(Command::ZoomOut),
            Item::Command(Command::ZoomToSequence),
            Item::Separator,
            Item::Submenu(
                tn!("재생 해상도"),
                &[
                    Item::Check(Command::PlaybackResolution(1)),
                    Item::Check(Command::PlaybackResolution(2)),
                    Item::Check(Command::PlaybackResolution(4)),
                    Item::Check(Command::PlaybackResolution(8)),
                    Item::Check(Command::PlaybackResolution(16)),
                ],
            ),
            Item::Submenu(
                tn!("일시 정지 해상도"),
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
                tn!("표시 모드"),
                &[
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Composite)),
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Alpha)),
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Red)),
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Green)),
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Blue)),
                    Item::Check(Command::DisplayMode(crate::monitor::DisplayMode::Comparison)),
                ],
            ),
            Item::Submenu(
                tn!("확대/축소 비율"),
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
                tn!("안내선 템플릿"),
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
        title: tn!("프리셋"),
        items: &[
            Item::Command(Command::OpenPresets),
            Item::Separator,
            Item::Command(Command::ImportPresets),
        ],
    },
    Menu {
        title: tn!("쇼츠"),
        items: &[Item::Command(Command::FindShorts)],
    },
    Menu {
        title: "AI",
        items: &[
            Item::Command(Command::Transcribe),
            Item::Command(Command::CaptionsFromTranscript),
            Item::Command(Command::RemoveFillers),
            Item::Command(Command::RemovePauses),
            Item::Separator,
            Item::Command(Command::AiSettings),
        ],
    },
    Menu {
        title: tn!("창"),
        items: &[
            Item::Submenu(
                tn!("작업 영역"),
                &[
                    Item::Check(Command::WorkspaceEditing),
                    Item::Check(Command::WorkspaceAssembly),
                    Item::Check(Command::WorkspaceColor),
                    Item::Check(Command::WorkspaceEffects),
                    Item::Check(Command::WorkspaceAudio),
                    Item::Check(Command::WorkspaceCaptions),
                    Item::Check(Command::WorkspaceVertical),
                    Item::Check(Command::WorkspaceAllPanels),
                    Item::UserWorkspaces,
                    Item::Separator,
                    Item::Command(Command::ResetWorkspace),
                    Item::Command(Command::SaveWorkspace),
                    Item::Command(Command::SaveWorkspaceAs),
                    Item::Command(Command::EditWorkspaces),
                ],
            ),
            Item::Separator,
            Item::Command(Command::ShowPanel(Panel::AudioMeters)),
            Item::Command(Command::ShowPanel(Panel::AudioTrackMixer)),
            Item::Command(Command::ShowPanel(Panel::ColorGrading)),
            Item::Command(Command::ShowPanel(Panel::EffectControls)),
            Item::Command(Command::ShowPanel(Panel::EffectPresets)),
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
        title: tn!("도움말"),
        items: &[
            Item::Command(Command::ReportIssue),
            Item::Command(Command::RevealLogFiles),
            Item::Command(Command::SystemReport),
            Item::Command(Command::CheckForUpdates),
            Item::Command(Command::About),
        ],
    },
];

/// 메뉴 항목들의 명령과 하위 메뉴 이름을 붙인 이름("새로 만들기 ▸ 빈").
fn walk(items: &[Item], path: &str, out: &mut Vec<(Command, String)>) {
    for item in items {
        match item {
            Item::Command(command) | Item::Check(command) => out.push((*command, format!("{path}{}", command.label()))),
            Item::Submenu(title, items) => walk(items, &format!("{path}{} ▸ ", t_dyn(title)), out),
            Item::Settings => walk(SETTINGS, &format!("{path}{} ▸ ", t!("설정")), out),
            Item::Separator | Item::Recent | Item::UserWorkspaces => {}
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
            SplitSide::VideoIn => t!("비디오 입력"),
            SplitSide::VideoOut => t!("비디오 출력"),
            SplitSide::AudioIn => t!("오디오 입력"),
            SplitSide::AudioOut => t!("오디오 출력"),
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
            (t_dyn(menu.title), commands)
        })
        .collect();
    let named = |commands: &[Command]| commands.iter().map(|c| (*c, c.label())).collect::<Vec<_>>();
    groups.push((
        t!("그 밖의 명령"),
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
            Command::SetComparisonReference,
            Command::FullScreenProgram,
            Command::MaximizeFrameUnderCursor,
            Command::MulticamRecord,
            Command::VoiceOverRecord,
            Command::VoiceOverSettings,
        ]),
    ));
    groups.push((
        t!("트리밍"),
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
    groups.push((t!("멀티 카메라"), named(&cameras)));
    let tools: Vec<Command> = Tool::GROUPS
        .iter()
        .flat_map(|g| g.iter())
        .map(|t| Command::Tool(*t))
        .collect();
    groups.push((t!("도구"), named(&tools)));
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
    /// 사용자 작업 영역의 이름(이름 순).
    pub workspaces: &'a [String],
}

/// 메뉴에 보이는 사용자 작업 영역의 수(macOS 메뉴 막대는 항목을 미리 만들어 둔다).
pub const USER_WORKSPACE_LIMIT: usize = 40;

/// 메뉴 막대를 창 안에 그린다(macOS가 아닌 운영체제). 고른 명령을 돌려준다.
pub fn menu_bar(ui: &mut egui::Ui, state: &MenuState<'_>) -> Option<Command> {
    let mut chosen = None;
    for menu in MENUS {
        ui.menu_button(t_dyn(menu.title), |ui| {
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
                ui.menu_button(t_dyn(title), |ui| {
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
                ui.menu_button(t!("설정"), |ui| {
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
            Item::UserWorkspaces => {
                for (n, name) in state.workspaces.iter().enumerate().take(USER_WORKSPACE_LIMIT) {
                    let command = Command::UserWorkspace(n);
                    let label = if (state.checked)(command) {
                        format!("✓ {name}")
                    } else {
                        name.clone()
                    };
                    if ui.button(label).clicked() {
                        chosen = Some(command);
                    }
                }
            }
        }
    }
    chosen
}
