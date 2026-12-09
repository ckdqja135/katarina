//! 메뉴와 단축키로 실행하는 명령, 그리고 메뉴 막대의 구성.
//!
//! 메뉴 이름, 위치, 단축키는 FilmCraft(프리미어 배치)와 같다. 한국어 표기는
//! FilmCraft의 한국어 번역(`crates/ui-egui/src/i18n/ko.tsv`, MIT/Apache-2.0)을 따른다.
//! 아직 만들지 않은 기능의 메뉴 항목은 넣지 않는다.

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};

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
    /// 파일 ▸ 새로 만들기의 합성 항목: 조정 레이어·블랙 비디오·투명 비디오는 바로 만들고, 색상 매트는 창을 연다.
    NewAdjustmentLayer,
    NewBarsAndTone,
    NewBlackVideo,
    NewColorMatte,
    NewCountingLeader,
    NewTransparentVideo,
    OpenProject,
    /// 최근 프로젝트 목록의 n번째(새것부터).
    OpenRecent(usize),
    ClearRecent,
    Save,
    SaveAs,
    /// 파일 ▸ 저장 안 된 변경 사항 복구…(끝난 세션이 남긴 복구 사본이 있을 때).
    RecoverUnsaved,
    /// 설정 창을 그 쪽으로 연다(macOS는 Katarina ▸ 설정, 그 밖에서는 편집 ▸ 설정).
    Preferences(PrefsPage),
    /// 편집 ▸ 키보드 단축키…(FilmCraft와 같다).
    KeyboardShortcuts,
    Import,
    ExportMedia,
    /// 파일 ▸ 내보내기 ▸ EDL…, Avid Log Exchange…, 자막….
    ExportEdl,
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
    /// 클립 ▸ 오디오 옵션 ▸ 오디오 게인…(고른 오디오 클립의 게인).
    AudioGain,
    /// 클립 ▸ 오디오 옵션 ▸ 오디오 추출(고른 원본의 소리를 WAV로 써서 프로젝트에 더한다).
    ExtractAudio,
    /// 클립 ▸ 이름 바꾸기…(타임라인 클립의 이름).
    RenameClip,
    /// 클립 ▸ 수정 ▸ 오디오 채널…(프로젝트 항목의 채널 맵이나 고른 오디오 클립이 재생할 채널).
    AudioChannels,
    /// 클립 ▸ 오디오 옵션 ▸ 모노로 분리(프로젝트 항목의 채널마다 모노 항목).
    BreakoutToMono,
    Nest,
    RevealNested,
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
    /// 멀티 카메라 녹화 켜기/끄기(0).
    MulticamRecord,
    AddFrameHold,
    InsertFrameHoldSegment,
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
    /// 시퀀스 ▸ 하위 시퀀스 만들기: 고른 클립(없으면 시작~끝 표시의 대상 트랙)을 새 시퀀스로 복사한다.
    MakeSubsequence,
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
    ResetWorkspace,
    ShowPanel(Panel),
    ReportIssue,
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
}

impl Command {
    /// 메뉴 항목 이름.
    pub fn label(self) -> String {
        match self {
            Command::NewProject => "프로젝트…".into(),
            Command::NewSequence => "시퀀스…".into(),
            Command::NewBin => "빈".into(),
            Command::NewAdjustmentLayer => "조정 레이어…".into(),
            Command::NewBarsAndTone => "컬러 바 및 톤…".into(),
            Command::NewBlackVideo => "블랙 비디오…".into(),
            Command::NewColorMatte => "색상 매트…".into(),
            Command::NewCountingLeader => "범용 카운트다운 리더…".into(),
            Command::NewTransparentVideo => "투명 비디오…".into(),
            Command::OpenProject => "프로젝트 열기…".into(),
            Command::OpenRecent(n) => format!("최근 항목 {}", n + 1),
            Command::ClearRecent => "최근 파일 목록 지우기".into(),
            Command::Save => "저장".into(),
            Command::SaveAs => "다른 이름으로 저장…".into(),
            Command::RecoverUnsaved => "저장 안 된 변경 사항 복구…".into(),
            Command::Preferences(page) => format!("{}…", page.title()),
            Command::KeyboardShortcuts => "키보드 단축키…".into(),
            Command::Import => "가져오기…".into(),
            Command::ExportMedia => "미디어…".into(),
            Command::ExportEdl => "EDL…".into(),
            Command::ExportAle => "Avid Log Exchange…".into(),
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
            Command::AudioGain => "오디오 게인…".into(),
            Command::ExtractAudio => "오디오 추출".into(),
            Command::RenameClip => "이름 바꾸기…".into(),
            Command::AudioChannels => "오디오 채널…".into(),
            Command::BreakoutToMono => "모노로 분리".into(),
            Command::Nest => "중첩…".into(),
            Command::RevealNested => "중첩 시퀀스 표시".into(),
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
            Command::MulticamRecord => "멀티 카메라 녹화 켜기/끄기".into(),
            Command::AddFrameHold => "프레임 고정 추가".into(),
            Command::InsertFrameHoldSegment => "프레임 고정 세그먼트 삽입".into(),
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
            Command::GoToIn => "시작 표시로 이동".into(),
            Command::GoToOut => "끝 표시로 이동".into(),
            Command::ClearIn => "시작 표시 지우기".into(),
            Command::ClearOut => "끝 표시 지우기".into(),
            Command::ClearInOut => "시작/끝 지우기".into(),
            Command::ToggleSnap => "타임라인에 스냅".into(),
            Command::ToggleLinkedSelection => "연결된 선택".into(),
            Command::AddCaption => "재생 헤드 위치에 자막 추가".into(),
            Command::AddCaptionTrack => "새 자막 트랙 추가".into(),
            Command::NextCaption => "다음 자막 세그먼트로 이동".into(),
            Command::PreviousCaption => "이전 자막 세그먼트로 이동".into(),
            Command::MakeSubsequence => "하위 시퀀스 만들기".into(),
            Command::AddTracks => "트랙 추가…".into(),
            Command::SequenceSettings => "시퀀스 설정…".into(),
            Command::DeleteTracks => "트랙 삭제…".into(),
            Command::ZoomIn => "확대".into(),
            Command::ZoomOut => "축소".into(),
            Command::ZoomToSequence => "시퀀스에 맞게 확대/축소".into(),
            Command::WorkspaceEditing => "편집".into(),
            Command::WorkspaceColor => "색상".into(),
            Command::WorkspaceCaptions => "자막 및 그래픽".into(),
            Command::ResetWorkspace => "저장된 레이아웃으로 재설정".into(),
            Command::ShowPanel(panel) => panel.title().into(),
            Command::ReportIssue => "문제 신고…".into(),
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
            Command::NewAdjustmentLayer
            | Command::NewBarsAndTone
            | Command::NewBlackVideo
            | Command::NewColorMatte
            | Command::NewCountingLeader
            | Command::NewTransparentVideo => None,
            Command::OpenProject => key(Modifiers::COMMAND, Key::O),
            Command::OpenRecent(_) | Command::ClearRecent => None,
            Command::Save => key(Modifiers::COMMAND, Key::S),
            Command::SaveAs => key(Modifiers::COMMAND | Modifiers::SHIFT, Key::S),
            Command::RecoverUnsaved => None,
            // ⌘,는 설정의 첫 쪽(FilmCraft는 일반).
            Command::Preferences(PrefsPage::AutoSave) => key(Modifiers::COMMAND, Key::Comma),
            Command::KeyboardShortcuts => key(Modifiers::COMMAND | Modifiers::ALT, Key::K),
            Command::Import => key(Modifiers::COMMAND, Key::I),
            Command::ExportMedia => key(Modifiers::COMMAND, Key::M),
            Command::ExportEdl | Command::ExportAle | Command::ExportCaptions => None,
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
            Command::AudioGain => key(Modifiers::NONE, Key::G),
            Command::AudioChannels => key(Modifiers::SHIFT, Key::G),
            Command::ExtractAudio | Command::RenameClip | Command::BreakoutToMono => None,
            Command::Nest => key(Modifiers::ALT, Key::G),
            Command::RevealNested => key(Modifiers::COMMAND | Modifiers::ALT, Key::F),
            Command::CreateMulticam
            | Command::EnableMulticam
            | Command::FlattenMulticam
            | Command::EditCameras
            | Command::Synchronize
            | Command::Camera(_) => None,
            Command::SelectCamera(n) => key(Modifiers::NONE, digit(n + 1)?),
            Command::CutToCamera(n) => key(Modifiers::COMMAND, digit(n + 1)?),
            Command::MulticamView => key(Modifiers::SHIFT, Key::Num0),
            Command::MulticamRecord => key(Modifiers::NONE, Key::Num0),
            Command::AddFrameHold | Command::InsertFrameHoldSegment | Command::FitToFrame | Command::FillFrame => None,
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
            Command::AddCaption => key(Modifiers::COMMAND | Modifiers::ALT, Key::C),
            Command::NextCaption => key(Modifiers::COMMAND | Modifiers::ALT, Key::ArrowDown),
            Command::PreviousCaption => key(Modifiers::COMMAND | Modifiers::ALT, Key::ArrowUp),
            Command::ZoomIn => key(Modifiers::NONE, Key::Equals),
            Command::ZoomOut => key(Modifiers::NONE, Key::Minus),
            Command::ZoomToSequence => key(Modifiers::NONE, Key::Backslash),
            Command::WorkspaceEditing => key(alt_shift, Key::Num1),
            Command::WorkspaceColor => key(alt_shift, Key::Num3),
            Command::WorkspaceCaptions => key(alt_shift, Key::Num6),
            Command::ResetWorkspace => key(alt_shift, Key::Num0),
            Command::ShowPanel(panel) => panel.shortcut_digit().and_then(|digit| key(Modifiers::SHIFT, digit)),
            Command::ReportIssue | Command::CheckForUpdates => None,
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
                    Item::Command(Command::NewBin),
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
            Item::Command(Command::Save),
            Item::Command(Command::SaveAs),
            Item::Command(Command::RecoverUnsaved),
            Item::Separator,
            Item::Command(Command::Import),
            Item::Separator,
            Item::Submenu(
                "내보내기",
                &[
                    Item::Command(Command::ExportEdl),
                    Item::Command(Command::ExportAle),
                    Item::Command(Command::ExportMedia),
                    Item::Command(Command::ExportCaptions),
                    Item::Command(Command::ExportTemplate(true)),
                ],
            ),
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
            Item::Separator,
            Item::Command(Command::Clear),
            Item::Command(Command::RippleDelete),
            Item::Separator,
            Item::Command(Command::SelectAll),
            Item::Command(Command::DeselectAll),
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
            Item::Submenu("수정", &[Item::Command(Command::AudioChannels)]),
            Item::Separator,
            Item::Submenu(
                "비디오 옵션",
                &[
                    Item::Command(Command::AddFrameHold),
                    Item::Command(Command::InsertFrameHoldSegment),
                    Item::Separator,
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
            Item::Separator,
            Item::Command(Command::Synchronize),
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
            Item::Separator,
            Item::Check(Command::Enable),
            Item::Command(Command::Link),
        ],
    },
    Menu {
        title: "시퀀스",
        items: &[
            Item::Command(Command::SequenceSettings),
            Item::Separator,
            Item::Command(Command::AddEdit),
            Item::Command(Command::AddEditAllTracks),
            Item::Separator,
            Item::Command(Command::Lift),
            Item::Command(Command::Extract),
            Item::Separator,
            Item::Command(Command::ApplyVideoTransition),
            Item::Command(Command::ApplyAudioTransition),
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
            Item::Separator,
            Item::Command(Command::MakeSubsequence),
            Item::Separator,
            Item::Command(Command::AddTracks),
            Item::Command(Command::DeleteTracks),
            Item::Separator,
            Item::Submenu(
                "자막",
                &[
                    Item::Command(Command::AddCaptionTrack),
                    Item::Command(Command::AddCaption),
                    Item::Separator,
                    Item::Command(Command::NextCaption),
                    Item::Command(Command::PreviousCaption),
                ],
            ),
            Item::Separator,
            Item::Command(Command::MatchFrame),
        ],
    },
    Menu {
        title: "마커",
        items: &[
            Item::Command(Command::MarkIn),
            Item::Command(Command::MarkOut),
            Item::Command(Command::MarkClip),
            Item::Command(Command::MarkSelection),
            Item::Separator,
            Item::Command(Command::GoToIn),
            Item::Command(Command::GoToOut),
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
            Item::Check(Command::MulticamView),
        ],
    },
    Menu {
        title: "창",
        items: &[
            Item::Submenu(
                "작업 영역",
                &[
                    Item::Check(Command::WorkspaceEditing),
                    Item::Check(Command::WorkspaceColor),
                    Item::Check(Command::WorkspaceCaptions),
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
