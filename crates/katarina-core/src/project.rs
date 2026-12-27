//! 프로젝트: 문서(원본과 시퀀스들), 되돌리기 기록, 열린 시퀀스, 재생 헤드와 선택.
//!
//! 모든 편집은 [`EditCommand`]로만 일어난다. 명령을 실행하기 전의 문서를 기록에 남겨
//! 되돌리고(최대 200단계), 편집으로 타임라인이 바뀔 때 재생 헤드와 선택을 어떻게
//! 옮길지도 여기서 정한다. 파일로 저장하는 내용은 문서, 열린 시퀀스, 재생 헤드다.
//!
//! 시퀀스는 여러 개일 수 있고, 편집은 지금 보는 시퀀스(타임라인에 열려 앞에 나온 것)에 일어난다. 다른
//! 시퀀스는 원본처럼 클립으로 놓을 수 있다(중첩, [`crate::nest`]).

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use katarina_i18n::{t, t_dyn, tc, tf};
use serde::{Deserialize, Serialize};

use crate::captions::{Cue, NEW_CAPTION_TEXT};
use crate::edit::{Clipboard, Edge, EditError, Removed, SourceRange};
use crate::effects::{EffectEdit, Effects, Property, fill_scale};
use crate::essential::{AudioType, DuckKeys, EssentialSound, LoudnessMatch, Setting};
use crate::fx::{Extra, FxKind};
use crate::items::Bin;
use crate::marker::{Marker, MarkerChange, MarkerKind, MarkerOwner};
use crate::model::{
    AssetId, AudioChannels, CaptionId, ChannelMap, ClipId, MarkerId, MediaAsset, MediaInfo, MediaKind, TrackId,
    TransitionId,
};
use crate::render::{RenderError, RenderPlan};
use crate::synthetic::{Synthetic, SyntheticItem};
use crate::time::{FrameRate, SeqFrame, Tick};
use crate::timeline::{
    AutomationMode, Ids, Lane, Marks, OutputSettings, Sequence, Strip, TrackChannels, TrackKind, TransitionKind,
};
use crate::transition::Align;

mod manager;
mod shorts;
pub use manager::{ManagedFile, ManagerPlan, Moved};
pub use shorts::SHORTS_SIZE;

/// 되돌릴 수 있는 단계 수.
pub const HISTORY_LIMIT: usize = 200;
/// 프로젝트 파일 형식 이름과 판.
pub const FILE_FORMAT: &str = "katarina.project";
pub const FILE_VERSION: u32 = 2;
/// 오디오가 없는 원본으로 만든 시퀀스의 샘플 레이트.
const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// 저장되는 내용: 원본, 시퀀스들, ID 발급기.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    assets: Vec<MediaAsset>,
    /// 시퀀스가 하나뿐이던 옛 파일(1판)의 시퀀스. 읽은 뒤 `sequences`로 옮긴다.
    #[serde(default, skip_serializing)]
    sequence: Option<Sequence>,
    /// 프로젝트의 시퀀스들(만든 순서). 되돌리기 기록의 문서들이 바뀌지 않은 시퀀스를 함께 쓰도록 `Arc`에
    /// 담고, 바꿀 때 떼어 낸다(`Arc::make_mut`).
    #[serde(default)]
    sequences: Vec<Arc<Sequence>>,
    ids: Ids,
    /// 원본마다 소스 모니터에서 찍은 시작·끝 표시(원본 시각).
    #[serde(default)]
    source_marks: BTreeMap<AssetId, Marks<Tick>>,
    /// 원본마다 소스 모니터에서 찍은 분할 표시(원본 시각).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    source_splits: BTreeMap<AssetId, crate::SplitMarks<Tick>>,
    /// 소스 그래픽: 여러 그래픽 클립이 함께 쓰는 그래픽(프로젝트 패널의 항목).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    source_graphics: Vec<crate::graphic::SourceGraphic>,
    /// 원본마다 소스 모니터에서 찍은 소스 마커(원본 시각, 시간순). 시퀀스의 소스 마커는 그 시퀀스 마커다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    source_markers: BTreeMap<AssetId, Vec<Marker<Tick>>>,
    /// 프로젝트 패널의 빈(폴더, [`crate::items`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bins: Vec<Bin>,
    /// 합성 항목(조정 레이어, 색상 매트…, [`crate::synthetic`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    synthetic: Vec<SyntheticItem>,
    /// 빈에 든 항목(원본, 시퀀스, 소스 그래픽, 빈) → 그 빈. 없는 항목은 맨 위에 있다.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    placed: BTreeMap<AssetId, AssetId>,
    /// 편집 ▸ 레이블로 항목(빈 포함)에 붙인 색. 없는 항목은 종류의 기본 레이블이다([`Project::item_label`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    labels: BTreeMap<AssetId, crate::label::Label>,
    /// AI ▸ 받아쓰기로 만든 원본별 대본([`crate::transcript`], 원본 시각).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    transcripts: crate::transcript::Transcripts,
    /// 프로젝트 패널 맨 위의 검색 빈([`crate::search_bin`], 만든 순서).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    search_bins: Vec<crate::search_bin::SearchBin>,
    /// 파일 ▸ 프로젝트 설정([`crate::project_settings`]).
    #[serde(default)]
    settings: crate::project_settings::ProjectSettings,
}

impl Document {
    fn sequence(&self, id: AssetId) -> Option<&Sequence> {
        self.sequences.iter().find(|s| s.id == id).map(|s| &**s)
    }

    /// 프로젝트 패널의 모든 항목(원본, 시퀀스, 소스 그래픽, 합성 항목, 빈).
    fn item_ids(&self) -> Vec<AssetId> {
        let assets = self.assets.iter().map(|a| a.id);
        let sequences = self.sequences.iter().map(|s| s.id);
        let graphics = self.source_graphics.iter().map(|g| g.id);
        let synthetic = self.synthetic.iter().map(|g| g.id);
        let bins = self.bins.iter().map(|b| b.id);
        assets
            .chain(sequences)
            .chain(graphics)
            .chain(synthetic)
            .chain(bins)
            .collect()
    }

    /// 편집으로 새로 생긴 항목(`before`에 없던 것)을 빈 `bin`에 넣는다(프로젝트 패널이 보던 빈).
    fn file_new_items(&mut self, before: &[AssetId], bin: Option<AssetId>) {
        let Some(bin) = bin.filter(|b| self.bins.iter().any(|x| x.id == *b)) else {
            return;
        };
        for item in self.item_ids() {
            if !before.contains(&item) {
                self.placed.entry(item).or_insert(bin);
            }
        }
    }
}

/// 트랙 헤더의 단추들.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackChange {
    Lock(bool),
    /// 비디오는 눈, 오디오는 트랙 켜기.
    Enable(bool),
    Mute(bool),
    Solo(bool),
    SyncLock(bool),
    /// 트랙 대상. 되돌리기 기록에 남지 않는다(FilmCraft와 같다).
    Target(bool),
    /// 소스 패치. 켜면 같은 종류의 다른 트랙에서는 꺼진다. 되돌리기 기록에 남지 않는다.
    Patch(bool),
    /// 오디오 트랙의 채널 형식(트랙 유형).
    Channels(TrackChannels),
    /// 녹음 활성화(믹서의 R).
    RecordArm(bool),
}

impl TrackChange {
    /// 문서 내용이 아니라 편집할 자리를 고르는 설정이라 되돌리기와 저장 여부에 들어가지 않는다.
    fn is_targeting(self) -> bool {
        matches!(self, TrackChange::Target(_) | TrackChange::Patch(_))
    }
}

/// 끌어 놓은 원본이 갈 트랙: 있는 트랙이거나, 맨 위 비디오 트랙 위·맨 아래 오디오 트랙 아래에
/// 새로 만드는 트랙.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceTrack {
    Track(TrackId),
    New,
}

/// 문서를 바꾸는 명령. 실패하면 아무것도 바뀌지 않는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditCommand {
    /// 원본을 프로젝트에 가져온다. 시퀀스가 없으면 그 원본의 설정으로 시퀀스를 만들고 전체를 놓는다.
    Import(MediaInfo),
    /// 대상 트랙에서 `at`을 품은 클립을 나눈다.
    AddEdit {
        at: SeqFrame,
    },
    /// 잠기지 않은 모든 트랙에서 `at`을 품은 클립을 나눈다(⇧ 자르기, ⌘⇧K).
    AddEditAllTracks {
        at: SeqFrame,
    },
    /// 클립(과 연결 클립)을 `at`에서 나눈다.
    Razor {
        clip: ClipId,
        at: SeqFrame,
    },
    /// 클립을 지우고 간격을 남긴다.
    Clear {
        clips: Vec<ClipId>,
    },
    /// `at`에 시퀀스 마커를 더한다.
    AddMarker {
        at: SeqFrame,
    },
    /// `at`에 있는 마커를 지운다.
    ClearMarker {
        at: SeqFrame,
    },
    /// 모든 마커를 지운다.
    ClearMarkers,
    /// 마커 ▸ 범위 마커 추가·시작/끝에 범위 마커 추가: `at`부터 `len`프레임인 마커.
    AddRangeMarker {
        at: SeqFrame,
        len: i64,
    },
    /// 마커 ▸ 챕터 마커 추가…: `at`에 "챕터 n" 챕터 마커(대화상자는 열지 않는다, FilmCraft와 같다).
    AddChapterMarker {
        at: SeqFrame,
    },
    /// 마커 ▸ 플래시 큐 마커 추가…: `at`에 플래시 큐 마커. 이름이 비면 "큐 포인트 n".
    AddFlashCueMarker {
        at: SeqFrame,
        name: String,
        comment: String,
    },
    /// 마커 편집: 주인의 마커 `ids`를 한 단계로 고친다(시간과 길이는 마커 하나만).
    EditMarkers {
        owner: MarkerOwner,
        ids: Vec<MarkerId>,
        change: Box<MarkerChange>,
    },
    /// 주인의 마커 `ids`를 지운다.
    DeleteMarkers {
        owner: MarkerOwner,
        ids: Vec<MarkerId>,
    },
    /// 소스 모니터의 마커 추가: 원본 시각 `at`(원본 안)에 소스 마커.
    AddSourceMarker {
        asset: AssetId,
        at: Tick,
    },
    /// 소스 모니터의 선택한 마커 지우기(`at`의 마커)·마커 지우기(`None`이면 모두).
    ClearSourceMarkers {
        asset: AssetId,
        at: Option<Tick>,
    },
    /// 클립을 쓰거나 쓰지 않게 뒤집는다.
    Enable {
        clips: Vec<ClipId>,
    },
    /// 잘라내기: 지우기와 같다(복사는 앱이 먼저 한다).
    Cut {
        clips: Vec<ClipId>,
    },
    /// 복사한 클립을 `at`에 붙여 넣는다. `insert`면 뒤를 민다.
    Paste {
        clipboard: Clipboard,
        at: SeqFrame,
        insert: bool,
    },
    /// 클립을 지우고 뒤를 당긴다.
    RippleDelete {
        clips: Vec<ClipId>,
    },
    /// 재생 헤드 `at`의 편집점에, `clips`가 있으면 그 클립들의 양 끝에 `kind` 전환을 놓는다
    /// (⌘D·⌘⇧D, 효과 패널에서 두 번 누르기).
    ApplyTransition {
        kind: TransitionKind,
        at: SeqFrame,
        clips: Vec<ClipId>,
    },
    /// 효과 패널에서 끌어 놓은 전환: `clip`의 시작이나 끝 편집점에 `kind`를 `align`대로 놓는다.
    PlaceTransition {
        kind: TransitionKind,
        clip: ClipId,
        edge: Edge,
        align: Align,
    },
    /// 전환이 컷 앞 `before`, 뒤 `after`프레임에 걸치게 한다(끝을 끌거나 길이를 입력).
    SetTransitionSpan {
        transition: TransitionId,
        before: i64,
        after: i64,
    },
    /// 전환을 지운다.
    RemoveTransitions {
        transitions: Vec<TransitionId>,
    },
    /// 전환의 종류를 바꾼다(같은 트랙 종류의 전환으로만).
    SetTransitionKind {
        transitions: Vec<TransitionId>,
        kind: TransitionKind,
    },
    /// 재생 헤드 `at`에 3초짜리 자막을 넣는다(첫 자막 트랙, 없으면 만든다).
    AddCaption {
        at: SeqFrame,
    },
    /// 새 자막 트랙을 더한다.
    AddCaptionTrack,
    /// 시퀀스 ▸ 자막 ▸ 모든 자막 트랙 표시·숨기기: 모든 자막 트랙의 눈을 켜거나 끈다.
    ShowCaptionTracks {
        on: bool,
    },
    /// 자막 글을 바꾼다.
    SetCaptionText {
        caption: CaptionId,
        text: String,
    },
    /// 자막들을 옮긴다.
    MoveCaptions {
        captions: Vec<CaptionId>,
        delta: i64,
    },
    /// 자막의 시작이나 끝을 옮긴다.
    TrimCaption {
        caption: CaptionId,
        edge: Edge,
        delta: i64,
    },
    /// 자막들을 지운다.
    DeleteCaptions {
        captions: Vec<CaptionId>,
    },
    /// 자막 파일(SRT)의 자막으로 새 자막 트랙을 만든다.
    ImportCaptions {
        cues: Vec<Cue>,
    },
    /// AI ▸ 받아쓰기: 원본들의 대본을 넣는다(있던 대본은 바꾼다).
    SetTranscripts {
        transcripts: Vec<(AssetId, Arc<crate::transcript::Transcript>)>,
    },
    /// 대본 탭: 원본 `asset`의 대본(없으면 같은 파일 항목의 대본, [`Project::transcript`])에서 화자 `speaker`의
    /// 이름을 바꾼다. 그 화자의 모든 낱말이 새 이름으로 보인다.
    RenameSpeaker {
        asset: AssetId,
        speaker: u32,
        name: String,
    },
    /// AI ▸ 대본으로 자막 만들기: 대본에서 나눈 자막으로 새 자막 트랙을 만든다.
    CaptionsFromTranscript {
        cues: Vec<Cue>,
    },
    /// AI ▸ 추임새 제거: 시퀀스 구간들(`[start, end)`)을 잠기지 않은 모든 트랙에서 뒤 구간부터 리플 삭제한다.
    RemoveFillers {
        ranges: Vec<(SeqFrame, SeqFrame)>,
    },
    /// AI ▸ 일시 정지 구간 제거: [`EditCommand::RemoveFillers`]와 같이 지운다.
    RemovePauses {
        ranges: Vec<(SeqFrame, SeqFrame)>,
    },
    /// 클립의 모션·불투명도·볼륨을 재생 헤드 `at`의 값으로 바꾼다(효과 컨트롤). 시계가 켜진 속성은 `at`의
    /// 키프레임이 된다. `edit`은 무엇을 바꿨는지다.
    SetEffects {
        clip: ClipId,
        effects: Effects,
        edit: EffectEdit,
        at: SeqFrame,
    },
    /// 속성의 시계(애니메이션)를 켜거나 끈다(`at`에 첫 키프레임, 끄면 `at`의 값이 남는다).
    ToggleAnimation {
        clip: ClipId,
        property: Property,
        at: SeqFrame,
    },
    /// `at`의 키프레임을 넣거나 뺀다.
    ToggleKeyframe {
        clip: ClipId,
        property: Property,
        at: SeqFrame,
    },
    /// 속도/지속 시간: 클립들(연결 클립도)의 속도(0.01% 단위)와 방향, 오디오 피치 유지. `duration`이 있으면
    /// 그 길이로 맞춘다. `ripple`이면 뒤 클립들을 민다.
    SetSpeed {
        clips: Vec<ClipId>,
        speed: u32,
        reverse: bool,
        maintain_pitch: bool,
        ripple: bool,
        duration: Option<i64>,
    },
    /// 속도 조정 도구: 클립의 `edge`를 `delta`프레임 끌어 같은 원본 구간을 새 길이에 보이도록 속도를 바꾼다.
    /// `linked`면 연결 클립도 함께.
    RateStretch {
        clip: ClipId,
        edge: Edge,
        delta: i64,
        linked: bool,
    },
    /// 클립 ▸ 리믹스: 오디오 클립을 `remix`로 리믹스하거나(`None`이면) 리믹스하기 전으로 되돌린다.
    Remix {
        clip: ClipId,
        remix: Option<crate::remix::Remix>,
    },
    /// 프레임 고정 추가: 재생 헤드 `at`의 영상 클립들을 나누고 뒤쪽을 그 한 장으로 멈춘다.
    AddFrameHold {
        clips: Vec<ClipId>,
        at: SeqFrame,
    },
    /// 클립 ▸ 비디오 옵션 ▸ 프레임 고정 옵션…: 고른 영상 클립을 `hold`의 프레임으로 고정하거나(`None`이면) 푼다.
    FrameHoldOptions {
        clips: Vec<ClipId>,
        hold: Option<crate::speed::HoldOn>,
    },
    /// 프레임 고정 세그먼트 삽입: `at`에 그 자리의 한 장을 2초 보이는 조각을 끼워 넣는다.
    InsertFrameHoldSegment {
        clip: ClipId,
        at: SeqFrame,
    },
    /// 프레임에 맞춤(`fill`이 아니면)·프레임 채우기: 영상 클립들의 비율을 화면에 맞추거나 남는 곳 없이
    /// 채우고 가운데에 둔다(재생 헤드 `at`의 값, 시계가 켜진 속성은 키프레임).
    FitFrame {
        clips: Vec<ClipId>,
        at: SeqFrame,
        fill: bool,
    },
    /// 클립 ▸ 수정 ▸ 타임코드…(FilmCraft `modify_timecode`): 항목의 시작 타임코드(`None`이면 파일의 것으로
    /// 되돌린다)와 테이프 이름(비우면 지운다).
    ModifyTimecode {
        asset: AssetId,
        timecode: Option<String>,
        tape_name: String,
    },
    /// 클립 ▸ 수정 ▸ 푸티지 해석…(FilmCraft `clip.interpretFootage`의 색 공간): 파일 항목들(영상이 있는 것)의 원본
    /// 색 공간을 정한다(`None`이면 파일 메타데이터대로 되돌린다).
    InterpretFootage {
        items: Vec<AssetId>,
        color_space: Option<crate::ColorSpace>,
    },
    /// 클립 ▸ 장면 편집 감지…의 결과(FilmCraft `crates/engine/src/scene_detect.rs`의 `apply_results`): 클립마다 새
    /// 장면이 시작하는 시퀀스 프레임들. `cuts`면 그 자리에서 클립(연결 클립 포함)을 자르고, `markers`면 클립의 원본
    /// 항목에 "장면 편집" 마커를, `subclips`면 맨 위의 새 빈 "이름 장면"에 장면마다 하위 클립("이름 장면 01")을
    /// 만든다. 마커와 하위 클립은 동영상 파일 항목에만 만든다.
    SceneEditDetection {
        scenes: Vec<(ClipId, Vec<SeqFrame>)>,
        cuts: bool,
        subclips: bool,
        markers: bool,
    },
    /// 파일 ▸ 미디어 연결…(FilmCraft `crates/engine/src/relink.rs`의 `apply`): 항목마다 다시 찾은 파일의 정보로
    /// 바꾸고 오프라인을 푼다. 같은 파일을 쓰는 다른 항목(하위 클립, 모노로 분리한 항목)도 함께 바뀐다. 파일은
    /// 미리 검사해 둔다([`crate::relink::check`]).
    LinkMedia {
        links: Vec<(AssetId, MediaInfo)>,
    },
    /// 파일 ▸ 오프라인으로 만들기…(FilmCraft `make_offline`, 미디어 연결의 오프라인·모두 오프라인): 파일에서 온
    /// 항목들을 오프라인으로 만든다. 같은 파일을 쓰는 다른 항목도 함께다.
    MakeOffline {
        items: Vec<AssetId>,
    },
    /// 클립 ▸ 프록시 ▸ 프록시 연결…과 프록시 만들기…가 끝났을 때(FilmCraft `crates/engine/src/proxies.rs`의
    /// `attach`): 항목마다 프록시 파일을 붙인다. 같은 파일을 쓰는 다른 항목(하위 클립, 모노로 분리한 항목)도 함께다.
    AttachProxies {
        pairs: Vec<(AssetId, PathBuf)>,
    },
    /// 클립 ▸ 프록시 ▸ 프록시 분리: 항목들(과 같은 파일을 쓰는 항목)의 프록시를 뗀다. 파일은 지우지 않는다.
    DetachProxies {
        items: Vec<AssetId>,
    },
    /// 클립 ▸ 하위 클립 만들기…(FilmCraft `crates/engine/src/clip_ops/subclip.rs`의 `make_subclip`): 동영상·소리
    /// 파일 항목 `item`(하위 클립이어도 된다)의 구간을 새 하위 클립 항목 `name`으로 만든다. 라벨과 구간 안의 소스
    /// 마커를 물려받고, 원래 항목이 든 빈에 들어간다.
    MakeSubclip {
        item: AssetId,
        name: String,
        subclip: crate::Subclip,
    },
    /// 클립 ▸ 하위 클립 편집…(FilmCraft `edit_subclip`): 하위 클립의 구간과 트림 제한을 바꾸거나, `None`이면
    /// 마스터 클립으로 바꾼다(파일 전체가 보이고 지금 구간이 표시가 된다).
    EditSubclip {
        item: AssetId,
        subclip: Option<crate::Subclip>,
    },
    /// 클립 ▸ 비디오 옵션 ▸ 시간 보간(FilmCraft `clip.setTimeInterpolation`): 영상 클립들(동영상 원본)의 시간 보간을
    /// 정한다.
    TimeInterpolation {
        clips: Vec<ClipId>,
        mode: crate::TimeInterpolation,
    },
    /// 클립 ▸ 비디오 옵션 ▸ 필드 옵션…: 영상 클립들의 필드 옵션을 정한다.
    FieldOptions {
        clips: Vec<ClipId>,
        options: crate::FieldOptions,
    },
    /// 클립 ▸ 비디오 옵션 ▸ 프레임 크기로 비율 조정: 영상 클립들의 기준 크기를 화면에 맞춘 크기(`on`)나 원본
    /// 크기로 바꾼다. 비율 값은 그대로 둔다.
    ScaleToFrame {
        clips: Vec<ClipId>,
        on: bool,
    },
    /// 시퀀스 설정: 이름, 프레임 크기, 오디오 샘플 레이트. `scale_motion`이면 프레임 크기를 바꿀 때 위치를 새
    /// 화면에 맞춰 옮긴다.
    SequenceSettings {
        name: String,
        width: u32,
        height: u32,
        sample_rate: u32,
        scale_motion: bool,
        /// 색상 관리(HDR·로그 원본을 SDR로 바꾸는 방법).
        sdr: crate::SdrConversion,
    },
    /// `track`에서 `at`을 품은 빈 구간을 닫는다(빈 구간에 리플 삭제).
    CloseGap {
        track: TrackId,
        at: SeqFrame,
    },
    /// 시작·끝 표시 사이(표시가 없으면 시퀀스 전체)에서 어느 트랙에도 클립이 없는 구간을 모두 닫는다.
    CloseGaps,
    /// 원본의 `[source_in, source_in + frames)`을 `at`에 삽입한다.
    Insert {
        asset: AssetId,
        source_in: Tick,
        frames: i64,
        at: SeqFrame,
    },
    /// 원본 구간으로 `at`부터 덮어쓴다.
    Overwrite {
        asset: AssetId,
        source_in: Tick,
        frames: i64,
        at: SeqFrame,
    },
    /// 원본 구간을 정한 트랙의 `at`에 놓는다(타임라인으로 끌어 놓기). 영상은 `video` 트랙에,
    /// 소리는 `audio` 트랙에 간다. `insert`면 뒤를 밀고, 아니면 덮어쓴다.
    Place {
        asset: AssetId,
        source_in: Tick,
        frames: i64,
        at: SeqFrame,
        video: Option<PlaceTrack>,
        audio: Option<PlaceTrack>,
        insert: bool,
    },
    /// 보이스오버 녹음(FilmCraft `crates/engine/src/voiceover.rs`): 녹음한 소리 파일을 가져와 오디오 트랙 `track`의
    /// `at`에 덮어쓴다. 가져오기와 놓기가 작업 내역 한 단계다.
    RecordVoiceOver {
        info: MediaInfo,
        track: TrackId,
        at: SeqFrame,
    },
    /// 대상 트랙의 구간을 지우고 간격을 남긴다.
    Lift {
        start: SeqFrame,
        end: SeqFrame,
    },
    /// 구간을 지우고 뒤를 당긴다.
    Extract {
        start: SeqFrame,
        end: SeqFrame,
    },
    /// 클립을 옮긴다. 연결 클립은 `clips`에 넣어야 함께 옮겨진다. 놓는 자리는 덮어쓰거나
    /// (`insert`이면) 밀어낸다. `copy`이면 원래 클립을 두고 복사본을 놓는다.
    Move {
        clips: Vec<ClipId>,
        delta: i64,
        video_tracks: isize,
        audio_tracks: isize,
        insert: bool,
        copy: bool,
    },
    /// 클립의 시작이나 끝을 옮긴다. `linked`이면 연결 클립도 함께 옮긴다.
    Trim {
        clip: ClipId,
        edge: Edge,
        delta: i64,
        ripple: bool,
        linked: bool,
    },
    /// 클립 끝과 바로 뒤 클립 사이의 편집점을 옮긴다.
    Roll {
        clip: ClipId,
        delta: i64,
    },
    /// 자리는 그대로 두고 소스 구간을 옮긴다.
    Slip {
        clip: ClipId,
        delta: i64,
    },
    /// 클립을 옮기고 붙은 이웃을 맞춘다.
    Slide {
        clip: ClipId,
        delta: i64,
    },
    Link {
        clips: Vec<ClipId>,
    },
    Unlink {
        clips: Vec<ClipId>,
    },
    Track {
        track: TrackId,
        change: TrackChange,
    },
    /// 비디오 트랙 `video`개를 비디오 트랙 `video_after`개 뒤에, 오디오 트랙 `audio`개를 오디오
    /// 트랙 `audio_after`개 뒤에 넣는다.
    AddTracks {
        video: usize,
        video_after: usize,
        audio: usize,
        audio_after: usize,
        /// 새 오디오 트랙의 유형.
        audio_channels: TrackChannels,
    },
    /// 트랙과 그 클립을 지운다. 종류마다 한 트랙은 남는다.
    DeleteTracks {
        tracks: Vec<TrackId>,
    },
    /// 시퀀스의 시작·끝 표시를 바꾼다.
    SequenceMarks(Marks<SeqFrame>),
    /// 원본의 시작·끝 표시(소스 모니터)를 바꾼다.
    SourceMarks {
        asset: AssetId,
        marks: Marks<Tick>,
    },
    /// 마커 ▸ 분할 표시: 시퀀스의 분할 표시를 바꾼다.
    SequenceSplit(crate::SplitMarks<SeqFrame>),
    /// 마커 ▸ 분할 표시: 원본의 분할 표시(소스 모니터)를 바꾼다.
    SourceSplit {
        asset: AssetId,
        split: crate::SplitMarks<Tick>,
    },
    /// 클립 ▸ 시퀀스로 자동화…: `items`(이 순서로)를 보는 시퀀스에 놓는다. 차례로 놓기는 `at`부터이고, 정지
    /// 이미지는 `still_frames`프레임(없으면 기본 길이)이다. 원본의 시작·끝 표시 구간을 쓴다.
    AutomateToSequence {
        items: Vec<AssetId>,
        at: SeqFrame,
        still_frames: Option<i64>,
        options: crate::Automate,
    },
    /// 분할 표시가 있는 원본의 삽입·덮어쓰기(J·L 컷): 영상은 `[source_in, source_in + frames)`를 `at`에,
    /// 소리는 `[audio_in, audio_in + audio_frames)`를 `audio_at`에 놓고 서로 연결한다.
    PlaceSplit {
        asset: AssetId,
        source_in: Tick,
        frames: i64,
        at: SeqFrame,
        audio_in: Tick,
        audio_frames: i64,
        audio_at: SeqFrame,
        insert: bool,
    },
    /// 자막 트랙의 스타일을 바꾼다.
    SetCaptionStyle {
        track: TrackId,
        style: Box<crate::captions::CaptionStyle>,
    },
    /// 그래픽 클립을 새로 만들어 레이어 하나를 넣는다(재생 헤드 `at`부터 5초). 새 클립을 고른다.
    NewGraphic {
        layer: Box<crate::graphic::GraphicLayer>,
        at: SeqFrame,
    },
    /// 그래픽 클립의 맨 앞에 레이어를 더한다.
    AddGraphicLayer {
        clip: ClipId,
        layer: Box<crate::graphic::GraphicLayer>,
    },
    /// 그래픽 클립의 레이어들을 바꾼다(자리, 새 레이어).
    SetGraphicLayers {
        clip: ClipId,
        layers: Vec<(usize, crate::graphic::GraphicLayer)>,
        edit: crate::graphic::GraphicEdit,
    },
    RemoveGraphicLayer {
        clip: ClipId,
        index: usize,
    },
    /// 레이어의 순서를 바꾼다(0이 맨 뒤).
    MoveGraphicLayer {
        clip: ClipId,
        from: usize,
        to: usize,
    },
    ResetGraphicDuration {
        clip: ClipId,
    },
    /// 그래픽 ▸ 프로젝트 글꼴 바꾸기: 모든 시퀀스의 글자 레이어·글자별 스타일·자막 트랙에서 글꼴 `from`(대소문자
    /// 무시)을 `to`로.
    ReplaceFonts {
        from: String,
        to: String,
    },
    /// 그래픽 템플릿을 `at`에 놓는다(`track`이 없으면 새 그래픽처럼 트랙을 고른다). 새 클립을 고른다.
    ApplyTemplate {
        template: Box<crate::template::GraphicTemplate>,
        at: SeqFrame,
        track: Option<TrackId>,
    },
    /// 고른 오디오 클립들의 볼륨을 `delta`(0.1 dB)만큼(키프레임도 함께).
    AdjustClipVolume {
        clips: Vec<ClipId>,
        delta: i32,
    },
    /// 클립 ▸ 오디오 옵션 ▸ 오디오 게인: 고른 클립 가운데 오디오 클립들의 게인을 `mode`대로.
    AudioGain {
        clips: Vec<ClipId>,
        mode: crate::effects::GainMode,
    },
    /// 클립 ▸ 오디오 옵션 ▸ 오디오 추출: 원본의 소리를 따로 쓴 WAV 파일들을 프로젝트에 더한다(한 단계).
    ExtractAudio(Vec<MediaInfo>),
    /// 클립 ▸ 이름 바꾸기…: 클립들(연결된 영상과 소리)의 이름을 바꾼다.
    RenameClips {
        clips: Vec<ClipId>,
        name: String,
    },
    /// 클립 ▸ 수정 ▸ 오디오 채널…(프로젝트 패널 항목): 원본의 채널 맵을 바꾼다(`None`이나 기본 스테레오 맵이면
    /// 맵을 지운다). 이미 놓인 클립은 그대로다.
    SetChannelMap {
        asset: AssetId,
        map: Option<ChannelMap>,
    },
    /// 클립 ▸ 수정 ▸ 오디오 채널…(타임라인): 고른 클립 가운데 오디오 클립들이 재생할 원본 채널(비면 기본).
    SetClipChannels {
        clips: Vec<ClipId>,
        channels: Vec<u16>,
    },
    /// 클립 ▸ 오디오 옵션 ▸ 모노로 분리: 원본의 채널마다 그 채널만 재생하는 프로젝트 항목을 만든다.
    BreakoutToMono {
        assets: Vec<AssetId>,
    },
    /// 오디오 트랙 믹서의 컨트롤을 놓거나 값을 입력했다: 줄에 키프레임이 있고 자동화를 읽으면 `at`(시퀀스 시각)의
    /// 키프레임, 아니면 고정 값.
    SetStripValue {
        strip: Strip,
        lane: Lane,
        value: i32,
        at: Tick,
    },
    /// 믹서 줄의 자동화 모드.
    SetAutomation {
        strip: Strip,
        mode: AutomationMode,
    },
    /// 시퀀스 ▸ 오디오 서브믹스 트랙 추가(FilmCraft와 같다): 믹서의 믹스 앞에 새 서브믹스.
    AddSubmix {
        channels: TrackChannels,
    },
    /// 믹서 ▸ 서브믹스 트랙 삭제: 그리로 보내던 줄은 믹스로 보낸다.
    DeleteSubmix {
        track: TrackId,
    },
    /// 믹서의 출력 지정: 오디오 트랙이나 서브믹스의 소리를 서브믹스(없으면 믹스)로 보낸다.
    SetOutput {
        track: TrackId,
        output: Option<TrackId>,
    },
    /// 시퀀스 ▸ 믹스 트랙 정규화…: 잰 피크가 목표가 되도록 믹스 페이더(고정 값과 키프레임 모두)를 `gain`(0.1 dB)만큼
    /// 옮긴다(FilmCraft와 같다).
    NormalizeMix {
        gain: i32,
    },
    /// 트랙 키프레임을 넣는다(같은 시각이면 값을 바꾼다).
    AddTrackKeyframe {
        strip: Strip,
        lane: Lane,
        at: Tick,
        value: i32,
    },
    /// 트랙 키프레임 `at`을 `to`로 옮기고 값을 `value`로.
    MoveTrackKeyframe {
        strip: Strip,
        lane: Lane,
        at: Tick,
        to: Tick,
        value: i32,
    },
    DeleteTrackKeyframe {
        strip: Strip,
        lane: Lane,
        at: Tick,
    },
    /// 키프레임 하나를 지운다(마지막이면 그 값이 고정 값으로 남는다).
    DeleteKeyframe {
        key: crate::keyframe_edit::KeyRef,
    },
    /// 시간 다시 매기기의 시계를 켜거나 끈다(켜면 재생 헤드 `at`에 첫 키프레임, 끄면 속도 100%).
    ToggleRemap {
        clip: ClipId,
        at: SeqFrame,
    },
    /// 시간 다시 매기기의 `at` 키프레임을 넣거나 뺀다.
    ToggleRemapKey {
        clip: ClipId,
        at: SeqFrame,
    },
    /// 시간 다시 매기기: 구간(0은 첫 키프레임 앞, `i`는 `i`번째 키프레임 뒤)의 속도(0.01% 단위).
    SetRemapSpeed {
        clip: ClipId,
        segment: usize,
        speed: u32,
    },
    /// 시간 다시 매기기: `at`의 키프레임의 속도 전환 길이(클립 프레임).
    SetRemapRamp {
        clip: ClipId,
        at: SeqFrame,
        ramp: i64,
    },
    /// 시간 다시 매기기: `key`번째 키프레임을 시퀀스 프레임 `to`에 보이게 옮긴다.
    MoveRemapKey {
        clip: ClipId,
        key: usize,
        to: SeqFrame,
    },
    /// 시간 다시 매기기: `key`번째 키프레임에 정지 구간이나 거꾸로 재생을 두거나, 그 속도 전환의 곡선을 바꾼다.
    SetRemapKey {
        clip: ClipId,
        key: usize,
        change: crate::remap::RemapKeyChange,
    },
    /// 키프레임들을 지운다(효과 컨트롤의 지우기·잘라내기).
    DeleteKeyframes {
        keys: Vec<crate::keyframe_edit::KeyRef>,
    },
    /// 복사한 키프레임을 `clips`(효과 컨트롤에 보이는 클립)에 붙여 넣는다: 가장 앞 키프레임이 재생 헤드 `at`에.
    PasteKeyframes {
        clips: Vec<ClipId>,
        keys: crate::keyframe_edit::KeyClipboard,
        at: SeqFrame,
    },
    /// 키프레임들을 시퀀스 프레임 `delta`만큼 함께 옮긴다.
    MoveKeyframes {
        keys: Vec<crate::keyframe_edit::KeyRef>,
        delta: i64,
    },
    /// 키프레임들의 보간을 바꾼다.
    SetInterpolation {
        keys: Vec<crate::keyframe_edit::KeyRef>,
        interp: crate::keyframe::Interp,
    },
    /// 키프레임의 값이나 영향을 고친다.
    SetKeyframe {
        key: crate::keyframe_edit::KeyRef,
        change: crate::keyframe_edit::KeyChange,
    },
    /// 그래픽 ▸ 소스 그래픽으로 변환: 클립의 그래픽을 프로젝트 패널 항목으로 만들어 함께 쓰게 한다.
    UpgradeToSourceGraphic {
        clip: ClipId,
    },
    /// 그래픽 ▸ 자막을 그래픽으로 변환.
    UpgradeCaptions {
        captions: Vec<CaptionId>,
    },
    /// 롤·크롤 설정.
    SetRoll {
        clip: ClipId,
        roll: crate::graphic_design::Roll,
    },
    /// 반응형 디자인 - 시간(인트로·아웃트로, 틱. `None`은 그대로).
    SetResponsiveTime {
        clip: ClipId,
        intro: Option<i64>,
        outro: Option<i64>,
    },
    /// 효과 패널의 효과를 고른 클립들에 적용한다: 비디오 효과는 영상 클립, 오디오 효과는 소리 클립의 효과
    /// 목록 끝에 더한다.
    ApplyFx {
        clips: Vec<ClipId>,
        kind: FxKind,
    },
    /// 효과 패널의 사전 설정을 고른 클립들(연결 클립 포함)에 적용한다.
    ApplyPreset {
        clips: Vec<ClipId>,
        preset: Box<crate::effect_preset::EffectPreset>,
    },
    /// 사전 설정을 비디오 트랙의 빈 곳에 끌어 놓았다: 보는 시퀀스의 프레임 크기로 `frames` 길이의 조정 레이어를 만들어
    /// `track`의 `at`에 덮어 놓고 사전 설정을 적용한다(놓은 조정 레이어를 고른다). 작업 내역 한 단계다.
    PresetLayer {
        preset: Box<crate::effect_preset::EffectPreset>,
        at: SeqFrame,
        frames: i64,
        track: PlaceTrack,
    },
    /// 클립의 `index`번째 효과의 매개변수 값을 재생 헤드 `at`의 값으로 바꾼다(효과 컨트롤, 시계가 켜진 것은
    /// `at`의 키프레임). `reset`이면 기본값으로 되돌린 것이다.
    SetFx {
        clip: ClipId,
        index: usize,
        values: Vec<i32>,
        reset: bool,
        at: SeqFrame,
    },
    /// 효과 매개변수의 시계를 켜거나 끈다(`at`에 첫 키프레임, 끄면 `at`의 값이 남는다).
    ToggleFxAnimation {
        clip: ClipId,
        index: usize,
        param: usize,
        at: SeqFrame,
    },
    /// 효과 매개변수의 `at` 키프레임을 넣거나 뺀다.
    ToggleFxKeyframe {
        clip: ClipId,
        index: usize,
        param: usize,
        at: SeqFrame,
    },
    /// 효과의 곡선·휠·LUT 매개변수 하나를 바꾼다(색 보정 패널). `None`이면 기본값으로.
    SetFxExtra {
        clip: ClipId,
        index: usize,
        param: usize,
        extra: Option<Extra>,
    },
    /// 효과를 켜거나 끈다(fx 단추).
    ToggleFx {
        clip: ClipId,
        index: usize,
    },
    /// 효과를 지운다.
    RemoveFx {
        clip: ClipId,
        index: usize,
    },
    /// 영상 클립의 마스크를 고친다(효과 컨트롤, 프로그램 모니터). 시계가 켜진 값은 재생 헤드 `at`의 키프레임이
    /// 된다.
    Mask {
        clip: ClipId,
        owner: crate::mask::MaskOwner,
        edit: crate::mask::MaskEdit,
        at: SeqFrame,
    },
    /// 빈 시퀀스를 만들어 타임라인에 연다. 이름을 비우면 "시퀀스 02"처럼 다음 번호를 붙인다.
    NewSequence {
        name: String,
        width: u32,
        height: u32,
        frame_rate: FrameRate,
        sample_rate: u32,
    },
    /// 고른 클립들을 새 시퀀스로 옮기고, 그 자리에 새 시퀀스를 클립으로 놓는다(중첩). 이름을 비우면
    /// "중첩 시퀀스 01"처럼 다음 번호를 붙인다.
    Nest {
        clips: Vec<ClipId>,
        name: String,
    },
    /// 프로젝트 항목(원본, 시퀀스, 소스 그래픽)의 이름을 바꾼다([`crate::items`]).
    RenameItem {
        item: AssetId,
        name: String,
    },
    /// 프로젝트 항목들을 "이름 복사본"으로 복제한다.
    DuplicateItems {
        items: Vec<AssetId>,
    },
    /// 프로젝트 항목들을 지운다. 그 항목을 쓰던 클립도 모든 시퀀스에서 빠진다. 빈은 그 안의 것과 함께 지운다.
    ClearItems {
        items: Vec<AssetId>,
    },
    /// 편집 ▸ 레이블: 항목들과 클립들(어느 시퀀스에 있든)에 레이블을 붙인다.
    SetLabel {
        items: Vec<AssetId>,
        clips: Vec<ClipId>,
        label: crate::label::Label,
    },
    /// 편집 ▸ 사용하지 않는 항목 제거: 어느 시퀀스도 쓰지 않는 원본과 합성 항목을 지운다.
    RemoveUnused,
    /// 편집 ▸ 중복 항목 통합: 같은 원본을 가리키는 항목들을 가장 먼저 들어온 것 하나로 합친다.
    ConsolidateDuplicates,
    /// 트림 편집(FilmCraft `trim.nudge`·`trim.extendToPlayhead`): 고른 편집점들을 옮긴다(⌥←·⌥→ 한 프레임,
    /// ⌥⇧←·⌥⇧→ 여러 프레임, E 재생 헤드까지). 연결 클립은 `linked`면 함께다.
    TrimEditPoints {
        points: Vec<crate::EditPoint>,
        by: crate::TrimBy,
        linked: bool,
    },
    /// 이전·다음 편집점을 재생 헤드까지 리플 트림(Q·W, `ripple`)·트림(⌥Q·⌥W): 고른 클립 `clips`(연결 클립 포함)가
    /// 재생 헤드 `at` 아래에 있으면 그 트랙, 아니면 대상 트랙에서.
    TrimToPlayhead {
        clips: Vec<ClipId>,
        at: SeqFrame,
        next: bool,
        ripple: bool,
    },
    /// 트림 모니터의 기본 전환 적용(FilmCraft `trim.applyDefaultTransition`): 고른 편집점(클립의 끝)마다 그 트랙의
    /// 기본 전환을 컷 중앙에 놓는다.
    ApplyTransitionsAtEdits {
        edits: Vec<(ClipId, Edge)>,
    },
    /// 이전·다음 편집을 재생 헤드 `at`까지 확장(⇧Q·⇧W): 대상 트랙마다 가장 가까운 편집점을 옮긴다.
    ExtendEdit {
        at: SeqFrame,
        next: bool,
    },
    /// 편집 ▸ 앞 프레임 리플 삭제: 고른 클립(연결 클립 포함)의 시작부터 재생 헤드 `at`까지를 지우고 뒤를 당긴다.
    /// 재생 헤드가 묶음의 끝을 지나면 묶음을 통째로 리플 삭제한다.
    RippleDeleteHead {
        clips: Vec<ClipId>,
        at: SeqFrame,
    },
    /// 클립 ▸ 클립으로 바꾸기 ▸ 소스 모니터에서·프레임 일치·빈에서: 고른 클립(연결 클립 포함)의 원본을 `item`으로
    /// 바꾼다. `matched`는 (소스 모니터의 원본 시각, 시퀀스 재생 헤드).
    ReplaceWithClip {
        clips: Vec<ClipId>,
        item: AssetId,
        source_in: Tick,
        matched: Option<(Tick, SeqFrame)>,
    },
    /// 시퀀스 ▸ 선택 항목에 기본 전환 적용(⇧D): 고른 클립의 양 끝에 기본 영상·소리 전환을 놓는다.
    ApplyDefaultTransitions {
        clips: Vec<ClipId>,
    },
    /// 통과 편집점 결합: `clips`(비면 모두)가 낀 통과 편집점을 이어 붙인다.
    JoinThroughEdits {
        clips: Vec<ClipId>,
    },
    /// 클립 ▸ 그룹(⌘G).
    Group {
        clips: Vec<ClipId>,
    },
    /// 클립 ▸ 그룹 해제(⇧⌘G).
    Ungroup {
        clips: Vec<ClipId>,
    },
    /// 편집 ▸ 특성 붙여넣기…: 복사한 첫 영상·소리 클립의 특성을 고른 클립(연결 클립 포함)에 붙여 넣는다.
    /// `scale_times`는 키프레임을 원본 구간의 비율로 옮길지.
    PasteAttributes {
        clips: Vec<ClipId>,
        clipboard: Clipboard,
        what: crate::attributes::Attributes,
        scale_times: bool,
    },
    /// 편집 ▸ 특성 제거…: 고른 클립(연결 클립 포함)의 특성을 기본값으로 되돌린다.
    RemoveAttributes {
        clips: Vec<ClipId>,
        what: crate::attributes::Attributes,
    },
    /// 파일 ▸ 새로 만들기 ▸ 빈: 프로젝트 패널이 보는 빈 안에 "새 빈"을 만든다.
    NewBin,
    /// 파일 ▸ 새로 만들기 ▸ 검색 빈: 찾기 조건을 저장한 빈을 프로젝트 패널의 맨 위에 만든다. 이름이 비면 처음 찾을
    /// 글자가 이름이다.
    NewSearchBin {
        name: String,
        query: crate::search_bin::FindQuery,
    },
    /// 검색 빈 삭제(그 안에 보이던 항목은 그대로다).
    DeleteSearchBin {
        bin: AssetId,
    },
    /// 파일 ▸ 프로젝트 설정의 확인: 설정 전체를 바꾼다.
    SetProjectSettings {
        settings: Box<crate::project_settings::ProjectSettings>,
    },
    /// 파일 ▸ 새로 만들기 ▸ 선택 항목으로 빈 만들기(⇧B): 새 빈을 만들고 고른 항목을 그 안으로 옮긴다.
    NewBinFromSelection {
        items: Vec<AssetId>,
    },
    /// 파일 ▸ 새로 만들기 ▸ 클립으로 시퀀스 만들기: 항목의 이름과 크기·프레임 레이트(시퀀스면 그 설정)로 새
    /// 시퀀스를 만들어 항목 전체를 0에 놓고 연다.
    SequenceFromClip {
        item: AssetId,
    },
    /// 쇼츠 ▸ 세로 쇼츠 만들기: 원본의 `[start, end)`(파일 처음부터의 틱)로 9:16 새 시퀀스를 만들어 자동
    /// 리프레임을 걸고 연다([`SHORTS_SIZE`]). `captions`면 원본의 대본으로 그 구간의 자막 트랙도 만든다(대본이
    /// 없으면 자막 없이).
    ShortsDraft {
        asset: AssetId,
        start: Tick,
        end: Tick,
        captions: bool,
    },
    /// 파일 ▸ 새로 만들기 ▸ 조정 레이어·색상 매트…·블랙 비디오·투명 비디오: 합성 항목을 만든다. 크기는 `size`(없으면
    /// 보는 시퀀스의 프레임 크기), 프레임 레이트는 보는 시퀀스의 것, 처음 놓을 때의 길이는 `duration`(없으면 5초),
    /// 이름이 비면 종류의 이름이다.
    NewSynthetic {
        kind: crate::synthetic::Synthetic,
        name: String,
        size: Option<(u32, u32)>,
        duration: Option<Tick>,
    },
    /// 색상 매트의 색을 바꾼다(프로젝트 패널에서 두 번 누르기).
    SetMatteColor {
        item: AssetId,
        color: [u8; 3],
    },
    /// 항목들(빈 포함)을 빈 `bin`으로(`None`이면 프로젝트 맨 위로) 옮긴다.
    MoveToBin {
        items: Vec<AssetId>,
        bin: Option<AssetId>,
    },
    /// 시퀀스 ▸ 하위 시퀀스 만들기: 고른 클립(비면 대상 트랙의 클립)을 시작·끝 표시 구간으로 잘라 새 시퀀스에
    /// 복사한다. 보는 시퀀스는 그대로다.
    MakeSubsequence {
        clips: Vec<ClipId>,
    },
    /// 시퀀스 ▸ 시퀀스 단순화…: 보는 시퀀스를 정리한 사본을 만든다([`crate::simplify`]).
    SimplifySequence {
        options: crate::simplify::Simplify,
    },
    /// 파일 ▸ 가져오기…로 고른 타임라인 문서(FCP7 XML, FCPXML, OTIO): 문서의 파일들을 프로젝트에 더하고(같은 파일의
    /// 항목이 이미 있으면 그것을 쓴다) 새 시퀀스를 만들어 연다. `media[i]`가 `timeline.media[i]`의 정보다.
    ImportTimeline {
        timeline: Box<crate::exchange::Timeline>,
        media: Vec<MediaInfo>,
    },
    /// 미디어 브라우저 ▸ 가져오기(FilmCraft `media_browser.rs`): 파일들을 맨 위에, 폴더는 그 이름의 빈으로(하위
    /// 폴더는 그 안의 빈으로) 한 번에 가져온다. 시퀀스가 없으면 [`EditCommand::Import`]처럼 영상이 있는 첫 파일로
    /// 시퀀스를 만든다.
    ImportMedia {
        files: Vec<MediaInfo>,
        folders: Vec<ImportFolder>,
    },
    /// 클립 ▸ 멀티 카메라 소스 시퀀스 만들기…: 원본들을 `sync`로 시간을 맞춰 새 멀티 카메라 소스 시퀀스에 놓는다.
    /// 이름을 비우면 "<첫 카메라> 멀티캠"이다.
    CreateMulticam {
        items: Vec<AssetId>,
        name: String,
        sync: crate::sync::SyncPoint,
        /// 첫 카메라가 아닌 원본들을 그만큼(프레임) 뒤에 놓는다.
        offset: i64,
        audio: crate::multicam::MulticamAudio,
    },
    /// 클립 ▸ 클립 병합…: 영상 클립 하나(없어도 된다)와 따로 녹음한 소리 클립들을 `sync`로 시간을 맞춰 새 시퀀스(병합된
    /// 클립)에 연결된 클립들로 놓는다. 이름을 비우면 "<첫 클립> - 병합됨"이고, `remove_video_audio`면 영상 클립의
    /// 소리는 넣지 않는다.
    MergeClips {
        items: Vec<AssetId>,
        name: String,
        sync: crate::sync::SyncPoint,
        /// 기준 클립이 아닌 클립들을 그만큼(프레임) 뒤에 놓는다.
        offset: i64,
        remove_video_audio: bool,
    },
    /// 멀티 카메라 클립들(과 연결 클립)이 카메라 `angle`(0부터)을 보이게 한다.
    SwitchCamera {
        clips: Vec<ClipId>,
        angle: u16,
    },
    /// 카메라로 자르기: `at`의 멀티 카메라 클립을 `at`에서 나누고 뒤쪽이 카메라 `angle`을 보이게 한다.
    CutToCamera {
        at: SeqFrame,
        angle: u16,
    },
    /// 멀티 카메라 녹화를 멈출 때: 재생하며 고른 카메라들(시퀀스 위치, 카메라)을 `end`까지 한꺼번에.
    RecordCameras {
        source: AssetId,
        cuts: Vec<(SeqFrame, u16)>,
        end: SeqFrame,
    },
    /// 클립 ▸ 멀티 카메라 ▸ 사용: 고른 멀티 카메라 클립들을 켜거나 끈다.
    ToggleMulticam {
        clips: Vec<ClipId>,
    },
    /// 클립 ▸ 멀티 카메라 ▸ 멀티카메라 클립 펼치기: 고른 멀티 카메라 클립들을 보이는 카메라의 원래 클립들로 바꾼다.
    FlattenMulticam {
        clips: Vec<ClipId>,
    },
    /// 카메라 편집: 멀티 카메라 소스 시퀀스 `sequence`의 카메라마다 (이름, 켜기)와 오디오 설정.
    EditCameras {
        sequence: AssetId,
        cameras: Vec<(String, bool)>,
        audio: crate::multicam::MulticamAudio,
    },
    /// 클립 ▸ 동기화…: 고른 클립들(연결 묶음마다)을 기준 묶음에 맞춰 옮긴다. 기준 묶음은 `reference` 트랙의 것(없으면
    /// 가장 아래 비디오 트랙의 것)이고, 다른 묶음은 맞춘 자리에서 `offset`프레임 더 뒤에 놓는다.
    Synchronize {
        clips: Vec<ClipId>,
        point: crate::sync::SyncPoint,
        offset: i64,
        reference: Option<TrackId>,
    },
    /// 기본 사운드: 고른 오디오 클립들의 오디오 유형을 지정한다(이미 그 유형인 클립은 설정을 지킨다). 바뀐 값은 재생
    /// 헤드 `at`에 쓴다.
    SetAudioType {
        clips: Vec<ClipId>,
        kind: AudioType,
        at: SeqFrame,
    },
    /// 기본 사운드: 오디오 유형을 지운다(그 효과·일치 게인·클립 볼륨을 되돌린다, 더킹 키프레임은 남는다).
    ClearAudioType {
        clips: Vec<ClipId>,
        at: SeqFrame,
    },
    /// 기본 사운드의 설정 하나를 고른 오디오 클립 모두에 바꾼다(슬라이더를 끄는 동안은 한 단계로 합친다).
    SetEssential {
        clips: Vec<ClipId>,
        setting: Setting,
        at: SeqFrame,
    },
    /// 사운드 사전 설정(유형과 설정, 이름은 `preset.preset`)을 적용한다.
    ApplySoundPreset {
        clips: Vec<ClipId>,
        preset: Box<EssentialSound>,
        at: SeqFrame,
    },
    /// 사운드 사전 설정을 저장한 뒤 그 유형인 고른 클립들이 저장한 이름을 보이게 한다(사전 설정은 앱 설정에 남는다).
    NameSoundPreset {
        clips: Vec<ClipId>,
        kind: AudioType,
        name: String,
    },
    /// 라우드니스 자동 일치: 클립마다 잰 값으로 일치 게인을 쓴다.
    MatchLoudness {
        matches: Vec<LoudnessMatch>,
        at: SeqFrame,
    },
    /// 더킹 키프레임 생성: 클립마다 볼륨 키프레임을 바꾼다.
    GenerateDucking {
        keys: Vec<DuckKeys>,
    },
}

impl EditCommand {
    /// 그래픽 클립 하나의 그래픽을 고치는 명령이면 그 클립.
    fn graphic_clip(&self) -> Option<ClipId> {
        match self {
            EditCommand::AddGraphicLayer { clip, .. }
            | EditCommand::SetGraphicLayers { clip, .. }
            | EditCommand::RemoveGraphicLayer { clip, .. }
            | EditCommand::MoveGraphicLayer { clip, .. }
            | EditCommand::SetRoll { clip, .. }
            | EditCommand::SetResponsiveTime { clip, .. } => Some(*clip),
            _ => None,
        }
    }

    /// 작업 내역 패널에 보이는 이름(FilmCraft 한국어 용어).
    pub fn label(&self) -> &'static str {
        match self {
            EditCommand::Import(_) | EditCommand::ImportMedia { .. } => t!("가져오기"),
            EditCommand::AddEdit { .. } => t!("편집점 추가"),
            EditCommand::AddEditAllTracks { .. } => t!("모든 트랙에 편집점 추가"),
            EditCommand::Razor { .. } => tc!("history", "자르기"),
            EditCommand::Clear { .. } | EditCommand::RemoveTransitions { .. } => t!("지우기"),
            EditCommand::ApplyTransition { kind, .. } | EditCommand::PlaceTransition { kind, .. } => {
                match kind.track() {
                    TrackKind::Video => t!("비디오 전환 적용"),
                    TrackKind::Audio => t!("오디오 전환 적용"),
                }
            }
            EditCommand::SetTransitionSpan { .. } => t!("전환 지속 시간 설정"),
            EditCommand::AddCaption { .. } => t!("자막 추가"),
            EditCommand::AddCaptionTrack => t!("자막 트랙 추가"),
            EditCommand::ShowCaptionTracks { on: true } => t!("모든 자막 트랙 표시"),
            EditCommand::ShowCaptionTracks { on: false } => t!("모든 자막 트랙 숨기기"),
            EditCommand::SetCaptionText { .. } => t!("자막 텍스트 편집"),
            EditCommand::MoveCaptions { .. } => t!("자막 이동"),
            EditCommand::TrimCaption { .. } => t!("자막 다듬기"),
            EditCommand::DeleteCaptions { .. } => t!("자막 삭제"),
            EditCommand::ImportCaptions { .. } => t!("자막 가져오기"),
            EditCommand::SetTranscripts { .. } => t!("받아쓰기"),
            EditCommand::RenameSpeaker { .. } => t!("화자 이름 바꾸기"),
            EditCommand::CaptionsFromTranscript { .. } => t!("대본으로 자막 만들기"),
            EditCommand::RemoveFillers { .. } => t!("추임새 제거"),
            EditCommand::RemovePauses { .. } => t!("일시 정지 구간 제거"),
            EditCommand::SetEffects { edit, .. } => edit.label(),
            EditCommand::ToggleAnimation { .. } | EditCommand::ToggleFxAnimation { .. } => t!("애니메이션 전환"),
            EditCommand::ToggleKeyframe { .. } | EditCommand::ToggleFxKeyframe { .. } => t!("키프레임 추가/제거"),
            EditCommand::SequenceSettings { .. } => t!("시퀀스 설정"),
            EditCommand::SetSpeed { .. } => t!("속도/지속 시간"),
            EditCommand::RateStretch { .. } => t!("속도 조정"),
            EditCommand::Remix { remix: Some(_), .. } => t!("리믹스"),
            EditCommand::Remix { remix: None, .. } => t!("리믹스 되돌리기"),
            EditCommand::AddFrameHold { .. } => t!("프레임 고정 추가"),
            EditCommand::FrameHoldOptions { .. } => t!("프레임 고정 옵션"),
            EditCommand::InsertFrameHoldSegment { .. } => t!("프레임 고정 세그먼트 삽입"),
            EditCommand::FitFrame { fill: false, .. } => t!("프레임에 맞춤"),
            EditCommand::FitFrame { fill: true, .. } => t!("프레임 채우기"),
            EditCommand::ScaleToFrame { .. } => t!("프레임 크기로 비율 조정"),
            EditCommand::FieldOptions { .. } => t!("필드 옵션"),
            EditCommand::TimeInterpolation { mode, .. } => match mode {
                crate::TimeInterpolation::FrameSampling => t!("시간 보간: 프레임 샘플링"),
                crate::TimeInterpolation::FrameBlending => t!("시간 보간: 프레임 혼합"),
                crate::TimeInterpolation::OpticalFlow => t!("시간 보간: 광학 흐름"),
            },
            EditCommand::ModifyTimecode { .. } => t!("클립 수정: 타임코드"),
            EditCommand::InterpretFootage { .. } => t!("푸티지 해석"),
            EditCommand::LinkMedia { .. } => t!("미디어 연결"),
            EditCommand::MakeOffline { .. } => t!("오프라인으로 만들기"),
            EditCommand::AttachProxies { .. } => t!("프록시 연결"),
            EditCommand::DetachProxies { .. } => t!("프록시 분리"),
            EditCommand::MakeSubclip { .. } => t!("하위 클립 만들기"),
            EditCommand::SceneEditDetection { .. } => t!("장면 편집 감지"),
            EditCommand::EditSubclip { .. } => t!("하위 클립 편집"),
            EditCommand::SetTransitionKind { kind, .. } => match kind {
                TransitionKind::CrossDissolve => t!("교차 디졸브 적용"),
                TransitionKind::DipToBlack => t!("검정으로 물들이기 적용"),
                TransitionKind::ConstantPower => t!("일정 파워 적용"),
                TransitionKind::ConstantGain => t!("일정 게인 적용"),
                TransitionKind::ExponentialFade => t!("지수 페이드 적용"),
            },
            EditCommand::RippleDelete { .. } | EditCommand::CloseGap { .. } => t!("리플 삭제"),
            EditCommand::CloseGaps => t!("빈 구간 제거"),
            EditCommand::Insert { .. } => t!("삽입"),
            EditCommand::Overwrite { .. } => t!("덮어쓰기"),
            EditCommand::Cut { .. } => t!("잘라내기"),
            EditCommand::Enable { .. } => t!("사용"),
            EditCommand::AddMarker { .. } => t!("마커 추가"),
            EditCommand::ClearMarker { .. } => t!("선택한 마커 지우기"),
            EditCommand::ClearMarkers => t!("마커 지우기"),
            EditCommand::AddRangeMarker { .. } => t!("범위 마커 추가"),
            EditCommand::AddChapterMarker { .. } => t!("챕터 마커 추가"),
            EditCommand::AddFlashCueMarker { .. } => t!("플래시 큐 마커 추가"),
            EditCommand::EditMarkers { .. } => t!("마커 편집"),
            EditCommand::DeleteMarkers { .. } => t!("마커 삭제"),
            EditCommand::AddSourceMarker { .. } => t!("소스 마커 추가"),
            EditCommand::ClearSourceMarkers { .. } => t!("소스 마커 지우기"),
            EditCommand::Paste { insert: false, .. } => t!("붙여넣기"),
            EditCommand::Paste { insert: true, .. } => t!("삽입 붙여넣기"),
            EditCommand::Place { .. } => t!("클립 놓기"),
            EditCommand::RecordVoiceOver { .. } => t!("보이스오버 녹음"),
            EditCommand::Lift { .. } => t!("구간 삭제 (간격 유지)"),
            EditCommand::Extract { .. } => t!("구간 삭제 (간격 닫기)"),
            EditCommand::Move { copy: false, .. } => t!("클립 이동"),
            EditCommand::Move { copy: true, .. } => t!("클립 복사"),
            EditCommand::Trim { ripple: false, .. } => tc!("history", "다듬기"),
            EditCommand::Trim { ripple: true, .. } => t!("리플 편집"),
            EditCommand::Roll { .. } => t!("롤링 편집"),
            EditCommand::Slip { .. } => t!("밀어넣기"),
            EditCommand::Slide { .. } => t!("슬라이드"),
            EditCommand::SequenceMarks(_) | EditCommand::SourceMarks { .. } => tc!("history", "표시"),
            EditCommand::SequenceSplit(_) | EditCommand::SourceSplit { .. } => t!("분할 표시"),
            EditCommand::AutomateToSequence { .. } => t!("시퀀스로 자동화"),
            EditCommand::PlaceSplit { insert: true, .. } => t!("삽입"),
            EditCommand::PlaceSplit { insert: false, .. } => t!("덮어쓰기"),
            EditCommand::ApplyFx { .. } => t!("효과 적용"),
            EditCommand::ApplyPreset { .. } => t!("프리셋 적용"),
            EditCommand::PresetLayer { .. } => t!("프리셋 조정 레이어"),
            EditCommand::NewGraphic { .. } => t!("새 그래픽"),
            EditCommand::SetCaptionStyle { .. } => t!("자막 스타일"),
            EditCommand::AddGraphicLayer { .. } => t!("그래픽 레이어 추가"),
            EditCommand::SetGraphicLayers { edit, .. } => edit.label(),
            EditCommand::RemoveGraphicLayer { .. } => t!("그래픽 레이어 삭제"),
            EditCommand::MoveGraphicLayer { .. } => t!("그래픽 레이어 배치"),
            EditCommand::ResetGraphicDuration { .. } => t!("지속 시간 재설정"),
            EditCommand::SetRoll { .. } => t!("롤/크롤 옵션"),
            EditCommand::UpgradeCaptions { .. } => t!("자막을 그래픽으로 변환"),
            EditCommand::ApplyTemplate { .. } => t!("그래픽 템플릿 적용"),
            EditCommand::UpgradeToSourceGraphic { .. } => t!("소스 그래픽으로 변환"),
            EditCommand::AdjustClipVolume { delta, .. } if *delta > 0 => t!("클립 볼륨 높이기"),
            EditCommand::AdjustClipVolume { .. } => t!("클립 볼륨 낮추기"),
            EditCommand::AudioGain { .. } => t!("오디오 게인"),
            EditCommand::ExtractAudio(_) => t!("오디오 추출"),
            EditCommand::RenameClips { .. } => t!("이름 바꾸기"),
            EditCommand::SetChannelMap { .. } | EditCommand::SetClipChannels { .. } => t!("오디오 채널 수정"),
            EditCommand::BreakoutToMono { .. } => t!("모노로 분리"),
            EditCommand::SetStripValue { .. } => t!("트랙 믹서 조정"),
            EditCommand::SetAutomation { .. } | EditCommand::SetOutput { .. } => t!("트랙 믹서 설정"),
            EditCommand::AddSubmix { .. } => t!("오디오 서브믹스 트랙 추가"),
            EditCommand::NormalizeMix { .. } => t!("믹스 트랙 노멀라이즈"),
            EditCommand::DeleteSubmix { .. } => t!("서브믹스 트랙 삭제"),
            EditCommand::AddTrackKeyframe { .. } => t!("트랙 키프레임 추가"),
            EditCommand::MoveTrackKeyframe { .. } => t!("트랙 키프레임 이동"),
            EditCommand::DeleteTrackKeyframe { .. } => t!("트랙 키프레임 삭제"),
            EditCommand::DeleteKeyframe { .. } | EditCommand::DeleteKeyframes { .. } => t!("키프레임 지우기"),
            EditCommand::PasteKeyframes { .. } => t!("키프레임 붙여넣기"),
            EditCommand::ToggleRemap { .. } => t!("시간 다시 매기기"),
            EditCommand::ToggleRemapKey { .. } => t!("키프레임 추가/제거"),
            EditCommand::SetRemapSpeed { .. } => t!("시간 다시 매기기 속도"),
            EditCommand::SetRemapRamp { .. } => t!("속도 전환"),
            EditCommand::MoveRemapKey { .. } => t!("키프레임 이동"),
            EditCommand::SetRemapKey { change, .. } => match change {
                crate::remap::RemapKeyChange::Hold(_) => t!("정지 구간"),
                crate::remap::RemapKeyChange::Reverse(_) => t!("거꾸로 재생"),
                crate::remap::RemapKeyChange::Ease(_) => t!("속도 전환 곡선"),
            },
            EditCommand::MoveKeyframes { .. } => t!("키프레임 이동"),
            EditCommand::SetInterpolation { .. } => t!("키프레임 보간"),
            EditCommand::SetKeyframe { .. } => t!("키프레임 편집"),
            EditCommand::ReplaceFonts { .. } => t!("글꼴 바꾸기"),
            EditCommand::SetResponsiveTime { .. } => t!("반응형 디자인 - 시간"),
            EditCommand::SetFx { reset: false, .. } | EditCommand::SetFxExtra { .. } => t!("효과 매개변수 변경"),
            EditCommand::SetFx { reset: true, .. } => t!("효과 재설정"),
            EditCommand::ToggleFx { .. } => t!("효과 켜기/끄기"),
            EditCommand::RemoveFx { .. } => t!("효과 제거"),
            EditCommand::Mask { edit, .. } => edit.label(),
            EditCommand::NewSequence { .. } => t!("새 시퀀스"),
            EditCommand::Nest { .. } => t!("중첩"),
            EditCommand::RenameItem { .. } => t!("이름 바꾸기"),
            EditCommand::DuplicateItems { .. } => t!("복제"),
            EditCommand::ClearItems { .. } => t!("지우기"),
            EditCommand::SetLabel { .. } => t!("레이블"),
            EditCommand::RemoveUnused => t!("사용하지 않는 항목 제거"),
            EditCommand::ConsolidateDuplicates => t!("중복 항목 통합"),
            EditCommand::RippleDeleteHead { .. } => t!("앞 프레임 리플 삭제"),
            EditCommand::TrimEditPoints {
                by: crate::TrimBy::To(_),
                ..
            } => t!("선택한 편집을 재생 헤드까지 확장"),
            EditCommand::TrimEditPoints {
                by: crate::TrimBy::Frames(n),
                ..
            } => match n {
                ..-2 => t!("여러 프레임 뒤로 트림"),
                ..0 => t!("뒤로 트림"),
                0..2 => t!("앞으로 트림"),
                _ => t!("여러 프레임 앞으로 트림"),
            },
            EditCommand::TrimToPlayhead {
                next: false,
                ripple: true,
                ..
            } => t!("이전 편집점을 재생 헤드까지 리플 트림"),
            EditCommand::TrimToPlayhead {
                next: true,
                ripple: true,
                ..
            } => t!("다음 편집점을 재생 헤드까지 리플 트림"),
            EditCommand::TrimToPlayhead {
                next: false,
                ripple: false,
                ..
            } => t!("이전 편집점을 재생 헤드까지 트림"),
            EditCommand::TrimToPlayhead {
                next: true,
                ripple: false,
                ..
            } => t!("다음 편집점을 재생 헤드까지 트림"),
            EditCommand::ApplyTransitionsAtEdits { .. } => t!("기본 전환 적용"),
            EditCommand::ExtendEdit { next: false, .. } => t!("이전 편집을 재생 헤드까지 확장"),
            EditCommand::ExtendEdit { next: true, .. } => t!("다음 편집을 재생 헤드까지 확장"),
            EditCommand::PasteAttributes { .. } => t!("특성 붙여넣기"),
            EditCommand::Group { .. } => t!("그룹"),
            EditCommand::JoinThroughEdits { .. } => t!("통과 편집 결합"),
            EditCommand::ApplyDefaultTransitions { .. } => t!("선택 항목에 기본 전환 적용"),
            EditCommand::ReplaceWithClip { .. } => t!("클립으로 바꾸기"),
            EditCommand::Ungroup { .. } => t!("그룹 해제"),
            EditCommand::RemoveAttributes { .. } => t!("특성 제거"),
            EditCommand::NewBin => t!("새 빈"),
            EditCommand::NewSearchBin { .. } => t!("새 검색 빈"),
            EditCommand::DeleteSearchBin { .. } => t!("검색 빈 삭제"),
            EditCommand::SetProjectSettings { .. } => t!("프로젝트 설정"),
            EditCommand::NewBinFromSelection { .. } => t!("선택 항목으로 빈 만들기"),
            EditCommand::SequenceFromClip { .. } => t!("클립으로 시퀀스 만들기"),
            EditCommand::ShortsDraft { .. } => t!("세로 쇼츠 만들기"),
            EditCommand::NewSynthetic { kind, .. } => match kind {
                crate::synthetic::Synthetic::Adjustment => t!("새 조정 레이어"),
                crate::synthetic::Synthetic::ColorMatte { .. } => t!("새 색상 매트"),
                crate::synthetic::Synthetic::BlackVideo => t!("새 블랙 비디오"),
                crate::synthetic::Synthetic::TransparentVideo => t!("새 투명 비디오"),
                crate::synthetic::Synthetic::BarsAndTone => t!("새 컬러 바 및 톤"),
                crate::synthetic::Synthetic::CountingLeader => t!("새 범용 카운트다운 리더"),
            },
            EditCommand::SetMatteColor { .. } => t!("색상 매트 색상"),
            EditCommand::MoveToBin { .. } => t!("빈으로 이동"),
            EditCommand::MakeSubsequence { .. } => t!("하위 시퀀스 만들기"),
            EditCommand::SimplifySequence { .. } => t!("시퀀스 단순화"),
            EditCommand::CreateMulticam { .. } => t!("멀티 카메라 소스 시퀀스 만들기"),
            EditCommand::ImportTimeline { .. } => t!("타임라인 가져오기"),
            EditCommand::MergeClips { .. } => t!("클립 병합"),
            EditCommand::SwitchCamera { .. } => t!("카메라 바꾸기"),
            EditCommand::CutToCamera { .. } => t!("카메라로 자르기"),
            EditCommand::RecordCameras { .. } => t!("멀티 카메라 녹화"),
            EditCommand::ToggleMulticam { .. } => t!("멀티 카메라 사용"),
            EditCommand::FlattenMulticam { .. } => t!("멀티카메라 클립 펼치기"),
            EditCommand::EditCameras { .. } => t!("카메라 편집"),
            EditCommand::Synchronize { .. } => t!("동기화"),
            EditCommand::SetAudioType { kind, .. } => kind.assign_label(),
            EditCommand::ClearAudioType { .. } => t!("오디오 유형 지우기"),
            EditCommand::SetEssential { .. } => t!("기본 사운드"),
            EditCommand::ApplySoundPreset { .. } => t!("사운드 사전 설정 적용"),
            EditCommand::NameSoundPreset { .. } => t!("사운드 사전 설정 저장"),
            EditCommand::MatchLoudness { .. } => t!("라우드니스 자동 일치"),
            EditCommand::GenerateDucking { .. } => t!("더킹 키프레임 생성"),
            EditCommand::AddTracks { .. } => t!("트랙 추가"),
            EditCommand::DeleteTracks { .. } => t!("트랙 삭제"),
            EditCommand::Link { .. } => t!("연결"),
            EditCommand::Unlink { .. } => t!("연결 해제"),
            EditCommand::Track { change, .. } => match change {
                TrackChange::Lock(_) => t!("트랙 잠금"),
                TrackChange::Enable(_) => t!("트랙 출력"),
                TrackChange::Mute(_) => t!("음소거"),
                TrackChange::Solo(_) => t!("솔로"),
                TrackChange::SyncLock(_) => t!("동기화 잠금"),
                TrackChange::Target(_) => t!("트랙 대상"),
                TrackChange::Patch(_) => t!("소스 패치"),
                TrackChange::Channels(_) | TrackChange::RecordArm(_) => t!("트랙 믹서 설정"),
            },
        }
    }
}

/// 되돌리기 기록의 한 단계: 명령 이름과 그 명령을 실행하기 **전**의 문서.
#[derive(Clone, Debug)]
struct Step {
    label: &'static str,
    doc: Document,
    state: u64,
}

/// 작업 내역 패널의 한 줄.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub label: &'static str,
    /// 지금 상태에 반영돼 있는지(되돌린 단계는 `false`).
    pub applied: bool,
}

#[derive(Clone, Debug)]
pub struct Project {
    doc: Document,
    past: Vec<Step>,
    future: Vec<Step>,
    /// 지금 문서 상태의 번호. 저장한 상태의 번호와 같으면 바뀐 내용이 없다.
    state: u64,
    saved_state: u64,
    next_state: u64,
    /// 지금 보는 시퀀스(편집·미리보기·내보내기의 대상). 열린 시퀀스가 없으면 `None`.
    active: Option<AssetId>,
    /// 타임라인에 열린 시퀀스들(탭 순서).
    open: Vec<AssetId>,
    /// 열려 있다가 되돌리기로 없어진 시퀀스들. 다시 실행으로 돌아오면 다시 연다.
    lost: Vec<AssetId>,
    /// 다른 시퀀스로 갔다 올 때 되돌릴 재생 헤드(시퀀스마다).
    playheads: HashMap<AssetId, SeqFrame>,
    /// 시퀀스들을 원본처럼 본 것([`Sequence::as_source`]). 문서가 바뀔 때마다 다시 만든다.
    nested: Vec<MediaAsset>,
    /// 현재 시퀀스 위치. 유효 범위는 `[0, 시퀀스 길이]`.
    playhead: SeqFrame,
    /// 고른 클립(연결 클립 포함).
    selection: Vec<ClipId>,
    /// 고른 빈 구간. 클립 선택과 함께 있지 않다.
    gap: Option<Gap>,
    /// 고른 전환. 클립·빈 구간 선택과 함께 있지 않다.
    transitions: Vec<TransitionId>,
    /// 고른 자막. 다른 선택과 함께 있지 않다.
    captions: Vec<CaptionId>,
    /// 마커 ▸ 시퀀스 마커 리플: 리플 편집이 시퀀스 마커를 옮긴다. 문서가 아니라 이 프로젝트를 여는 동안의
    /// 설정이라 저장하지 않고 되돌리기에도 들어가지 않는다(FilmCraft와 같이 꺼진 채 시작한다).
    ripple_markers: bool,
    /// 마커 ▸ 복사/붙여넣기 시 시퀀스 마커 포함(위와 같은 세션 설정).
    copy_markers: bool,
    /// 프로젝트 패널이 보는 빈(`None`이면 맨 위). 새로 생기는 항목이 여기에 들어간다. 저장하지 않는다.
    bin: Option<AssetId>,
    /// 마지막으로 살펴봤을 때 없던 파일들([`Project::refresh_missing`]). 그 파일의 클립은 오프라인 화면과 무음으로
    /// 그린다. 경로로 적어 두므로 다시 연결을 되돌려 옛 경로로 돌아가도 오프라인이다. 저장하지 않는다.
    missing_files: std::collections::HashSet<PathBuf>,
}

/// 타임라인에서 고른 빈 구간: 한 트랙의 `[start, end)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub track: TrackId,
    pub start: SeqFrame,
    pub end: SeqFrame,
}

impl Default for Project {
    fn default() -> Self {
        Self::from_document(Document::default(), Vec::new(), None, SeqFrame(0))
    }
}

/// [`EditCommand::PresetLayer`]: 조정 레이어를 만들어 `[at, at + frames)`에 놓고 사전 설정을 적용한다. 한
/// 단계라 하나라도 실패하면 아무것도 바뀌지 않는다(부르는 쪽이 문서 사본에 하고 성공할 때만 남긴다).
fn preset_layer(
    doc: &mut Document,
    active: Option<AssetId>,
    preset: crate::effect_preset::EffectPreset,
    (at, frames): (SeqFrame, i64),
    track: PlaceTrack,
    marker_ripple: bool,
) -> Result<Effect, EditError> {
    let sequence = active.ok_or(EditError::NoSequence)?;
    let rate = doc.sequence(sequence).ok_or(EditError::NoSequence)?.frame_rate();
    let before = doc.synthetic.len();
    let layer = EditCommand::NewSynthetic {
        kind: crate::synthetic::Synthetic::Adjustment,
        name: String::new(),
        size: None,
        duration: Some(rate.frame_to_tick(frames)),
    };
    execute(doc, active, layer, marker_ripple)?;
    let item = doc.synthetic.get(before).ok_or(EditError::BadSyntheticItem)?;
    let (item, frames) = (item.id, item.frames);
    let place = EditCommand::Place {
        asset: item,
        source_in: Tick(0),
        frames,
        at,
        video: Some(track),
        audio: None,
        insert: false,
    };
    let effect = execute(doc, active, place, marker_ripple)?;
    let clip = doc
        .sequence(sequence)
        .and_then(|s| {
            s.video_tracks()
                .iter()
                .flat_map(|t| t.clips())
                .find(|c| c.asset == item)
        })
        .map(|c| c.id)
        .ok_or(EditError::NoClipForEffect)?;
    let apply = EditCommand::ApplyPreset {
        clips: vec![clip],
        preset: Box::new(preset),
    };
    execute(doc, active, apply, marker_ripple)?;
    Ok(Effect {
        select: Some(vec![clip]),
        ..effect
    })
}

/// 편집이 재생 헤드와 선택에 주는 영향.
#[derive(Default)]
struct Effect {
    playhead: Option<SeqFrame>,
    removed: Vec<Removed>,
    /// 편집 뒤에 타임라인에 열 시퀀스(새로 만든 시퀀스).
    open: Option<AssetId>,
    clear_selection: bool,
    /// 편집 뒤에 고를 클립(옮기거나 복사해 놓은 클립).
    select: Option<Vec<ClipId>>,
    /// 편집 뒤에 고를 자막(추가한 자막).
    select_captions: Option<Vec<CaptionId>>,
}

impl Project {
    pub fn new() -> Self {
        Self::default()
    }

    /// 문서로 프로젝트를 만든다. `open`은 열린 시퀀스들, `active`는 그중 보는 것이다(없는 시퀀스는 뺀다).
    /// 열린 것이 없으면 첫 시퀀스를 연다.
    fn from_document(doc: Document, open: Vec<AssetId>, active: Option<AssetId>, playhead: SeqFrame) -> Self {
        let mut project = Self {
            doc,
            past: Vec::new(),
            future: Vec::new(),
            state: 0,
            saved_state: 0,
            next_state: 1,
            active,
            open,
            lost: Vec::new(),
            playheads: HashMap::new(),
            nested: Vec::new(),
            playhead: SeqFrame(0),
            selection: Vec::new(),
            gap: None,
            transitions: Vec::new(),
            captions: Vec::new(),
            ripple_markers: false,
            copy_markers: false,
            bin: None,
            missing_files: Default::default(),
        };
        let mut seen = Vec::new();
        project.open.retain(|id| {
            !seen.contains(id) && {
                seen.push(*id);
                true
            }
        });
        project.open.retain(|id| project.doc.sequence(*id).is_some());
        if project.open.is_empty() {
            project.open.extend(project.doc.sequences.first().map(|s| s.id));
        }
        project.active = active
            .filter(|id| project.open.contains(id))
            .or(project.open.last().copied());
        project.settle(playhead);
        project
    }

    /// 새 프로젝트에 원본을 가져와 시퀀스를 만든다(테스트와 예제용 지름길).
    pub fn load_media(&mut self, info: MediaInfo) {
        *self = Self::new();
        self.apply(EditCommand::Import(info))
            .expect("importing into an empty project cannot fail");
    }

    pub fn assets(&self) -> &[MediaAsset] {
        &self.doc.assets
    }

    /// 원본 `asset`의 대본. 없으면 같은 파일을 가리키는 다른 항목(하위 클립과 그 원본)의 대본.
    pub fn transcript(&self, asset: AssetId) -> Option<Arc<crate::transcript::Transcript>> {
        let owner = transcript_owner(&self.doc.assets, &self.doc.transcripts, asset)?;
        self.doc.transcripts.get(&owner).cloned()
    }

    /// 보는 시퀀스의 대본([`crate::transcript::sequence_words`]). 시퀀스가 없으면 비어 있다.
    pub fn sequence_words(&self) -> Vec<crate::transcript::SeqWord> {
        self.sequence()
            .map(|seq| crate::transcript::sequence_words(seq, &|id| self.transcript(id)))
            .unwrap_or_default()
    }

    /// 소스 그래픽들(프로젝트 패널에 그래픽 크기의 원본처럼 보인다).
    pub fn source_graphics(&self) -> Vec<MediaAsset> {
        self.doc.source_graphics.iter().map(|s| s.as_source()).collect()
    }

    /// 합성 항목들(조정 레이어, 색상 매트…, 만든 순서).
    pub fn synthetic_items(&self) -> &[SyntheticItem] {
        &self.doc.synthetic
    }

    /// 합성 항목 `id`.
    pub fn synthetic_item(&self, id: AssetId) -> Option<&SyntheticItem> {
        self.doc.synthetic.iter().find(|s| s.id == id)
    }

    /// 프로젝트 패널의 빈들(만든 순서).
    pub fn bins(&self) -> &[Bin] {
        &self.doc.bins
    }

    /// 파일 ▸ 프로젝트 설정의 값.
    pub fn settings(&self) -> &crate::project_settings::ProjectSettings {
        &self.doc.settings
    }

    /// 프로젝트 패널 맨 위의 검색 빈들(만든 순서).
    pub fn search_bins(&self) -> &[crate::search_bin::SearchBin] {
        &self.doc.search_bins
    }

    /// 항목(빈 포함)의 레이블: 편집 ▸ 레이블로 붙인 색, 없으면 종류의 기본 레이블(설정 ▸ 레이블 ▸ 레이블 기본값,
    /// [`crate::defaults`]: 기본값은 영상과 소리가 다 있는 원본과 병합된 클립 Iris, 영상만 Violet, 소리만 Caribbean,
    /// 사진 Lavender, 시퀀스 Forest, 빈 Mango). 합성 항목은 Lavender, 그래픽은 Rose다(FilmCraft와 같다).
    pub fn item_label(&self, item: AssetId) -> crate::label::Label {
        use crate::label::Label;
        if let Some(label) = self.doc.labels.get(&item) {
            return *label;
        }
        let defaults = crate::defaults::get().labels;
        if self.doc.bins.iter().any(|b| b.id == item) {
            return defaults.bin;
        }
        if self.sequence_by_id(item).is_some_and(Sequence::is_merged) {
            return defaults.movie;
        }
        if item == crate::graphic::GRAPHIC_ASSET || self.doc.source_graphics.iter().any(|g| g.id == item) {
            return Label::Rose;
        }
        if self.doc.synthetic.iter().any(|g| g.id == item) {
            return Label::Lavender;
        }
        match self.asset(item).map(|a| &a.info) {
            Some(info) if info.kind == MediaKind::Still => defaults.still,
            Some(info) if info.kind == MediaKind::Synthetic => Label::Lavender,
            Some(info) if info.kind == MediaKind::Graphic => Label::Rose,
            Some(info) if info.kind == MediaKind::Sequence => defaults.sequence,
            Some(info) if info.video.is_some() && info.audio.is_some() => defaults.movie,
            Some(info) if info.video.is_some() => defaults.video,
            _ => defaults.audio,
        }
    }

    /// 클립의 레이블: 붙인 색, 없으면 원본 항목의 레이블.
    pub fn clip_label(&self, clip: &crate::timeline::Clip) -> crate::label::Label {
        clip.label.unwrap_or_else(|| self.item_label(clip.asset))
    }

    /// 항목(빈 포함)이 든 빈. 맨 위에 있으면 `None`.
    pub fn bin_of(&self, item: AssetId) -> Option<AssetId> {
        self.doc.placed.get(&item).copied()
    }

    /// 빈 `bin`까지 들어가는 빈들(가장 바깥부터 `bin`까지, 경로 표시용).
    pub fn bin_path(&self, bin: AssetId) -> Vec<&Bin> {
        let mut chain = crate::items::ancestors(&self.doc.placed, bin);
        chain.reverse();
        chain.push(bin);
        chain
            .iter()
            .filter_map(|id| self.doc.bins.iter().find(|b| b.id == *id))
            .collect()
    }

    /// 항목이 빈 `bin` 안에 (빈을 거쳐서라도) 있는지. `bin`이 `None`(맨 위)이면 언제나 그렇다.
    pub fn is_under(&self, item: AssetId, bin: Option<AssetId>) -> bool {
        bin.is_none_or(|bin| crate::items::ancestors(&self.doc.placed, item).contains(&bin))
    }

    /// 항목들과, 그 가운데 빈에 든 모든 항목(빈을 지울 때 함께 지워지는 것).
    pub fn with_contents(&self, items: &[AssetId]) -> Vec<AssetId> {
        crate::items::with_contents(&self.doc.placed, items)
    }

    /// 프로젝트 패널이 보는 빈(`None`이면 맨 위). 새로 생기는 항목이 여기에 들어간다.
    pub fn shown_bin(&self) -> Option<AssetId> {
        self.bin
    }

    /// 프로젝트 패널이 볼 빈을 바꾼다(편집이 아니다). 없는 빈이면 `false`.
    pub fn show_bin(&mut self, bin: Option<AssetId>) -> bool {
        if bin.is_some_and(|b| !self.doc.bins.iter().any(|x| x.id == b)) {
            return false;
        }
        self.bin = bin;
        true
    }

    /// 원본. 시퀀스의 번호면 그 시퀀스를 원본처럼 본 것이다(중첩 클립의 원본).
    pub fn asset(&self, id: AssetId) -> Option<&MediaAsset> {
        self.doc.assets.iter().chain(&self.nested).find(|a| a.id == id)
    }

    /// 지금 보는 시퀀스.
    pub fn sequence(&self) -> Option<&Sequence> {
        self.active.and_then(|id| self.doc.sequence(id))
    }

    /// 프로젝트의 모든 시퀀스(만든 순서).
    pub fn sequences(&self) -> impl Iterator<Item = &Sequence> {
        self.doc.sequences.iter().map(|s| &**s)
    }

    pub fn sequence_by_id(&self, id: AssetId) -> Option<&Sequence> {
        self.doc.sequence(id)
    }

    /// 지금 보는 시퀀스의 번호.
    pub fn active_sequence(&self) -> Option<AssetId> {
        self.active
    }

    /// 타임라인에 열린 시퀀스들(탭 순서).
    pub fn open_sequences(&self) -> &[AssetId] {
        &self.open
    }

    /// 시퀀스를 타임라인에 열어 앞에 내놓는다(이미 열려 있으면 그 탭으로 간다). 재생 헤드는 그 시퀀스를
    /// 마지막으로 보던 자리로 가고 선택은 풀린다. 없는 시퀀스면 `false`.
    pub fn open_sequence(&mut self, id: AssetId) -> bool {
        if self.doc.sequence(id).is_none() {
            return false;
        }
        if !self.open.contains(&id) {
            self.open.push(id);
        }
        self.show(Some(id));
        true
    }

    /// 시퀀스의 탭을 닫는다(시퀀스는 프로젝트에 남는다). 보던 시퀀스면 옆 탭으로 간다.
    pub fn close_sequence(&mut self, id: AssetId) {
        let Some(i) = self.open.iter().position(|s| *s == id) else {
            return;
        };
        self.open.remove(i);
        // 보던 탭을 닫으면 남은 맨 오른쪽 탭으로 간다(FilmCraft와 같다).
        if self.active == Some(id) {
            self.show(self.open.last().copied());
        }
    }

    /// 보는 시퀀스를 바꾼다: 보던 시퀀스의 재생 헤드를 기억하고, 새 시퀀스의 것을 되살린다.
    fn show(&mut self, id: Option<AssetId>) {
        if self.active == id {
            return;
        }
        if let Some(old) = self.active {
            self.playheads.insert(old, self.playhead);
        }
        self.active = id;
        self.selection.clear();
        self.gap = None;
        self.transitions.clear();
        self.captions.clear();
        let at = id
            .and_then(|id| self.playheads.get(&id).copied())
            .unwrap_or(SeqFrame(0));
        self.set_playhead(at);
    }

    /// 시퀀스 길이(프레임). 시퀀스가 없으면 0.
    pub fn duration(&self) -> i64 {
        self.sequence().map_or(0, Sequence::duration)
    }

    pub fn playhead(&self) -> SeqFrame {
        self.playhead
    }

    /// 재생 헤드를 옮긴다. 범위를 벗어난 값은 `[0, 시퀀스 길이]`로 맞춘다.
    pub fn set_playhead(&mut self, at: SeqFrame) {
        self.playhead = SeqFrame(at.0.clamp(0, self.duration()));
    }

    /// 고른 클립(연결 클립 포함).
    pub fn selection(&self) -> &[ClipId] {
        &self.selection
    }

    /// 클립을 고른다. 연결 클립도 함께 고른다. 시퀀스에 없는 클립이나 `None`이면 선택을 비운다.
    pub fn select(&mut self, clip: Option<ClipId>) {
        self.gap = None;
        self.transitions.clear();
        self.captions.clear();
        self.selection = match (clip, self.sequence()) {
            (Some(id), Some(seq)) => seq.linked(id),
            _ => Vec::new(),
        };
    }

    /// 편집 명령을 실행했을 때의 시퀀스. 프로젝트는 바뀌지 않는다(끌기 중 미리 보기에 쓴다).
    pub fn preview(&self, command: EditCommand) -> Result<Sequence, EditError> {
        let mut doc = self.doc.clone();
        execute(&mut doc, self.active, command, self.ripple_markers)?;
        self.active
            .and_then(|id| doc.sequence(id))
            .cloned()
            .ok_or(EditError::NoSequence)
    }

    /// 시퀀스의 시작·끝 표시.
    pub fn sequence_marks(&self) -> Marks<SeqFrame> {
        self.sequence().map(Sequence::marks).unwrap_or_default()
    }

    /// 원본의 시작·끝 표시(소스 모니터).
    pub fn source_marks(&self, asset: AssetId) -> Marks<Tick> {
        self.doc.source_marks.get(&asset).copied().unwrap_or_default()
    }

    /// 원본의 분할 표시(소스 모니터).
    pub fn source_split(&self, asset: AssetId) -> crate::SplitMarks<Tick> {
        self.doc.source_splits.get(&asset).copied().unwrap_or_default()
    }

    /// 마커 ▸ 시퀀스 마커 리플이 켜져 있는지.
    pub fn ripple_markers(&self) -> bool {
        self.ripple_markers
    }

    pub fn set_ripple_markers(&mut self, on: bool) {
        self.ripple_markers = on;
    }

    /// 마커 ▸ 복사/붙여넣기 시 시퀀스 마커 포함이 켜져 있는지.
    pub fn copy_markers(&self) -> bool {
        self.copy_markers
    }

    pub fn set_copy_markers(&mut self, on: bool) {
        self.copy_markers = on;
    }

    /// 주인의 마커(시간순)를 원본 시각으로 본 것. 시퀀스 마커는 그 시퀀스의 프레임 레이트로 바꾼다. 없는 주인이면
    /// `None`(그래픽처럼 마커가 없는 원본도).
    pub fn markers_of(&self, owner: MarkerOwner) -> Option<Vec<Marker<Tick>>> {
        let id = match owner {
            MarkerOwner::Sequence(id) | MarkerOwner::Source(id) => id,
        };
        if let Some(seq) = self.doc.sequence(id) {
            let rate = seq.frame_rate();
            let ticks = |f: i64| rate.frame_to_tick(f);
            return Some(
                seq.markers()
                    .iter()
                    .map(|m| m.retimed(ticks(m.at.0), ticks(m.at.0 + m.len).0 - ticks(m.at.0).0))
                    .collect(),
            );
        }
        match owner {
            MarkerOwner::Sequence(_) => None,
            MarkerOwner::Source(id) => self
                .doc
                .assets
                .iter()
                .any(|a| a.id == id && a.info.kind != MediaKind::Graphic)
                .then(|| self.doc.source_markers.get(&id).cloned().unwrap_or_default()),
        }
    }

    /// 고른 클립을 그대로 정한다(연결 클립을 더하지 않는다). 시퀀스에 없는 클립은 뺀다.
    /// 고른 빈 구간은 풀린다.
    pub fn set_selection(&mut self, clips: Vec<ClipId>) {
        self.gap = None;
        self.transitions.clear();
        self.captions.clear();
        let sequence = self.sequence();
        let mut selection: Vec<ClipId> = Vec::new();
        for id in clips {
            if sequence.is_some_and(|s| s.clip(id).is_some()) && !selection.contains(&id) {
                selection.push(id);
            }
        }
        self.selection = selection;
    }

    /// 대상 트랙에서 재생 헤드에 편집점을 추가할 수 있는지.
    pub fn can_add_edit(&self) -> bool {
        let at = self.playhead;
        self.sequence().is_some_and(|s| {
            s.tracks()
                .any(|t| t.targeted && !t.locked && t.clips().iter().any(|c| c.start < at && at < c.end()))
        })
    }

    /// 잠기지 않은 트랙 어디에서든 재생 헤드에 편집점을 추가할 수 있는지.
    pub fn can_add_edit_all_tracks(&self) -> bool {
        let at = self.playhead;
        self.sequence().is_some_and(|s| {
            s.tracks()
                .any(|t| !t.locked && t.clips().iter().any(|c| c.start < at && at < c.end()))
        })
    }

    pub fn can_delete(&self) -> bool {
        !self.selection.is_empty()
    }

    /// 고른 빈 구간.
    pub fn gap(&self) -> Option<Gap> {
        self.gap
    }

    /// `track`에서 `at`을 품은 빈 구간을 고른다(빈 곳 누르기). 고른 클립은 풀린다. 잠긴
    /// 트랙이거나 빈 구간이 아니면(마지막 클립 뒤 포함) 고른 빈 구간도 풀고 `false`.
    pub fn select_gap(&mut self, track: TrackId, at: SeqFrame) -> bool {
        self.gap = self
            .sequence()
            .and_then(|s| s.track(track))
            .filter(|t| !t.locked)
            .and_then(|t| t.gaps().into_iter().find(|&(s, e)| s <= at && at < e))
            .map(|(start, end)| Gap { track, start, end });
        if self.gap.is_some() {
            self.selection.clear();
            self.transitions.clear();
            self.captions.clear();
        }
        self.gap.is_some()
    }

    /// 고른 자막.
    pub fn selected_captions(&self) -> &[CaptionId] {
        &self.captions
    }

    /// 자막을 고른다(`add`면 더하거나 뺀다). 다른 선택은 풀린다.
    pub fn select_caption(&mut self, id: CaptionId, add: bool) {
        if self.sequence().and_then(|s| s.caption(id)).is_none() {
            return;
        }
        self.selection.clear();
        self.gap = None;
        self.transitions.clear();
        if !add {
            self.captions = vec![id];
        } else if let Some(i) = self.captions.iter().position(|c| *c == id) {
            self.captions.remove(i);
        } else {
            self.captions.push(id);
        }
    }

    /// 고른 전환.
    pub fn selected_transitions(&self) -> &[TransitionId] {
        &self.transitions
    }

    /// 전환을 고른다(`add`면 더하거나 뺀다). 고른 클립과 빈 구간은 풀린다.
    pub fn select_transition(&mut self, id: TransitionId, add: bool) {
        if self.sequence().and_then(|s| s.transition(id)).is_none() {
            return;
        }
        self.selection.clear();
        self.gap = None;
        self.captions.clear();
        if !add {
            self.transitions = vec![id];
        } else if let Some(i) = self.transitions.iter().position(|t| *t == id) {
            self.transitions.remove(i);
        } else {
            self.transitions.push(id);
        }
    }

    /// 고른 빈 구간을 닫을 수 있는지(동기화 잠금된 트랙의 클립이 막으면 닫을 수 없다).
    pub fn can_close_gap(&self) -> bool {
        self.gap
            .zip(self.sequence())
            .is_some_and(|(g, s)| s.closable_gap(g.track, g.start).is_ok())
    }

    pub fn can_export(&self) -> bool {
        self.render_plan().is_ok()
    }

    /// 렌더 계획이 읽는 원본: 파일 원본과 합성 항목.
    fn plan_sources(&self) -> std::borrow::Cow<'_, [MediaAsset]> {
        let offline = |a: &MediaAsset| a.has_file() && (a.offline || self.missing_files.contains(&a.info.path));
        if self.doc.synthetic.is_empty() && !self.doc.assets.iter().any(offline) {
            return std::borrow::Cow::Borrowed(&self.doc.assets);
        }
        let assets = self
            .doc
            .assets
            .iter()
            .map(|a| if offline(a) { a.as_offline() } else { a.clone() });
        let made = self.doc.synthetic.iter().map(SyntheticItem::as_source);
        std::borrow::Cow::Owned(assets.chain(made).collect())
    }

    /// 지금 보는 시퀀스의 스냅샷(그 안에 놓인 다른 시퀀스들의 계획 포함).
    pub fn render_plan(&self) -> Result<RenderPlan, RenderError> {
        let sequence = self.sequence().ok_or(RenderError::Empty)?;
        crate::nest::plan(
            sequence,
            &self.plan_sources(),
            &self.doc.sequences,
            &mut HashMap::new(),
            false,
        )
    }

    /// 프로젝트의 원본과 시퀀스로 `sequence`(프로젝트에 없는 것이어도 된다)의 계획을 만든다.
    pub(crate) fn plan_of(&self, sequence: &Sequence) -> Result<RenderPlan, RenderError> {
        crate::nest::plan(
            sequence,
            &self.plan_sources(),
            &self.doc.sequences,
            &mut HashMap::new(),
            false,
        )
    }

    /// 멀티 카메라 소스 시퀀스 `asset`의 카메라 수.
    pub fn camera_count(&self, asset: AssetId) -> Option<usize> {
        self.doc.sequence(asset)?.multicam().map(|m| m.cameras.len())
    }

    /// 보는 시퀀스에서 `at`을 품은 멀티 카메라 클립(사용 중인 것)과 그 원본의 카메라들.
    pub fn multicam_at(&self, at: SeqFrame) -> Option<(&crate::timeline::Clip, &crate::multicam::MulticamSource)> {
        let clip = self.sequence()?.multicam_clip_at(at, |id| self.camera_count(id))?;
        Some((clip, self.doc.sequence(clip.asset)?.multicam()?))
    }

    /// 멀티 카메라 보기의 카메라 격자 `page`쪽의 계획(보는 시퀀스와 같은 시간)과 그 쪽. 멀티 카메라 클립이 없으면
    /// `None`.
    pub fn camera_grid(&self, at: SeqFrame, page: usize) -> Option<(RenderPlan, crate::multicam::CameraPage)> {
        let shown = |id: AssetId| Some(self.doc.sequence(id)?.multicam()?.shown());
        let (grid, layout) = self.sequence()?.camera_grid(at, page, shown)?;
        Some((self.plan_of(&grid).ok()?, layout))
    }

    /// 시퀀스 `id`의 스냅샷(보는 시퀀스가 아니어도 된다: 소스 모니터에 연 시퀀스).
    pub fn sequence_plan(&self, id: AssetId) -> Result<RenderPlan, RenderError> {
        let sequence = self.doc.sequence(id).ok_or(RenderError::Empty)?;
        crate::nest::plan(
            sequence,
            &self.plan_sources(),
            &self.doc.sequences,
            &mut HashMap::new(),
            false,
        )
    }

    /// 새 시퀀스에 붙일 이름: "시퀀스 02"(시퀀스 수 + 1, FilmCraft와 같다).
    pub fn next_sequence_name(&self) -> String {
        tf!("시퀀스 {n}", n = format!("{:02}", self.doc.sequences.len() + 1))
    }

    /// 중첩으로 만들 시퀀스에 붙일 이름: 쓰지 않은 가장 작은 번호의 "중첩 시퀀스 01".
    pub fn next_nested_name(&self) -> String {
        crate::nest::next_name(&self.doc.sequences, t!("중첩 시퀀스"))
    }

    /// 고른 중첩 클립, 없으면 재생 헤드 아래 대상 트랙의 맨 위 중첩 클립(중첩 시퀀스 표시의 대상).
    pub fn nested_clip(&self) -> Option<ClipId> {
        let seq = self.sequence()?;
        let nested = |id: AssetId| self.doc.sequence(id).is_some();
        let mut chosen = self.selection.iter().copied();
        chosen
            .find(|id| seq.clip(*id).is_some_and(|(_, c)| nested(c.asset)))
            .or_else(|| {
                let video = seq.video_tracks().iter().rev();
                video
                    .chain(seq.audio_tracks())
                    .filter(|t| t.targeted)
                    .filter_map(|t| t.clip_at(self.playhead))
                    .find(|c| nested(c.asset))
                    .map(|c| c.id)
            })
    }

    /// 중첩 클립의 시퀀스를 타임라인에 열고, 그 재생 헤드를 바깥 재생 헤드가 보던 자리(클립 밖이면 클립의
    /// 가장 가까운 끝)로 옮긴다. 연 시퀀스를 돌려준다. 중첩 클립이 아니면 `None`.
    pub fn reveal_nested(&mut self, clip: ClipId) -> Option<AssetId> {
        let seq = self.sequence()?;
        let (_, clip) = seq.clip(clip)?;
        let inner = self.doc.sequence(clip.asset)?;
        let at = SeqFrame(self.playhead.0.clamp(clip.start.0, clip.end().0 - 1));
        let frame = inner.frame_rate().tick_to_frame(clip.source_at(at, seq.frame_rate()));
        let id = inner.id;
        self.open_sequence(id);
        self.set_playhead(SeqFrame(frame));
        Some(id)
    }

    /// 편집 명령을 실행하고 되돌리기 기록에 남긴다. 실패하면 아무것도 바뀌지 않는다.
    /// 트랙 대상과 소스 패치는 기록에 남기지 않고, 되돌려도 그대로 둔다.
    pub fn apply(&mut self, command: EditCommand) -> Result<(), EditError> {
        if let EditCommand::Track { track, change } = command
            && change.is_targeting()
        {
            let id = self.active.ok_or(EditError::NoSequence)?;
            // 기록 속 문서에도 적용한다. 그 트랙이 없는 문서(트랙을 더하기 전·지운 뒤)는 건너뛴다. 문서들이
            // 함께 쓰던 시퀀스는 바꾼 뒤에도 함께 쓴다.
            let docs =
                std::iter::once(&mut self.doc).chain(self.past.iter_mut().chain(&mut self.future).map(|s| &mut s.doc));
            let mut changed: Vec<(Arc<Sequence>, Arc<Sequence>)> = Vec::new();
            for (n, doc) in docs.enumerate() {
                let Some(slot) = doc.sequences.iter_mut().find(|s| s.id == id) else {
                    if n == 0 {
                        return Err(EditError::NoSequence);
                    }
                    continue;
                };
                if let Some((_, after)) = changed.iter().find(|(before, _)| Arc::ptr_eq(before, slot)) {
                    *slot = after.clone();
                } else if n == 0 || slot.track(track).is_some() {
                    let before = slot.clone();
                    Arc::make_mut(slot).retarget(track, change)?;
                    changed.push((before, slot.clone()));
                }
            }
            return Ok(());
        }
        let label = command.label();
        let mut doc = self.doc.clone();
        let items = doc.item_ids();
        let effect = execute(&mut doc, self.active, command, self.ripple_markers)?;
        doc.file_new_items(&items, self.bin);
        let before = std::mem::replace(&mut self.doc, doc);
        self.past.push(Step {
            label,
            doc: before,
            state: self.state,
        });
        if self.past.len() > HISTORY_LIMIT {
            self.past.remove(0);
        }
        self.future.clear();
        self.after_edit(effect);
        Ok(())
    }

    /// 끌기처럼 이어지는 편집의 다음 변경: 새 단계를 만들지 않고 마지막 단계에 합친다(되돌리면
    /// 끌기 전으로 간다). 마지막 단계가 같은 이름이 아니거나 되돌린 단계가 있으면 [`Self::apply`]와 같다.
    pub fn apply_continuing(&mut self, command: EditCommand) -> Result<(), EditError> {
        let label = command.label();
        if !self.future.is_empty() || self.past.last().is_none_or(|s| s.label != label) {
            return self.apply(command);
        }
        let mut doc = self.doc.clone();
        let items = doc.item_ids();
        let effect = execute(&mut doc, self.active, command, self.ripple_markers)?;
        doc.file_new_items(&items, self.bin);
        self.doc = doc;
        self.after_edit(effect);
        Ok(())
    }

    /// 편집한 뒤: 새 상태 번호를 주고 재생 헤드와 선택을 맞춘다.
    fn after_edit(&mut self, effect: Effect) {
        self.state = self.next_state;
        self.next_state += 1;

        // 새로 만든 시퀀스는 타임라인에 열어 앞에 내놓는다.
        if let Some(id) = effect.open {
            self.open.push(id);
            self.show(Some(id));
        }
        let mut playhead = effect.playhead.unwrap_or(self.playhead);
        for removed in &effect.removed {
            playhead = playhead_after_removal(playhead, removed.start, removed.len);
        }
        if effect.clear_selection {
            self.selection.clear();
        }
        if let Some(clips) = effect.select {
            self.selection = clips;
        }
        if let Some(captions) = effect.select_captions {
            self.selection.clear();
            self.gap = None;
            self.transitions.clear();
            self.captions = captions;
        }
        // 지운 자막은 선택에서 뺀다.
        if let Some(seq) = self.sequence() {
            let alive = |id: &CaptionId| {
                seq.caption_tracks()
                    .iter()
                    .any(|t| t.captions().iter().any(|c| c.id == *id))
            };
            let kept: Vec<CaptionId> = self.captions.iter().copied().filter(alive).collect();
            self.captions = kept;
        }
        self.settle(playhead);
    }

    /// 편집이나 되돌리기 뒤에 재생 헤드를 범위 안으로, 선택을 남아 있는 클립으로 맞춘다.
    /// 고른 빈 구간이 더는 그 자리에 없으면 푼다. 없어진 시퀀스(만들기를 되돌린 것)의 탭은 닫고, 다시
    /// 생기면(다시 실행) 다시 연다.
    fn settle(&mut self, playhead: SeqFrame) {
        // 보던 빈이 없어졌으면(만들기를 되돌림, 지움) 맨 위를 본다.
        let bins = &self.doc.bins;
        self.bin = self.bin.filter(|b| bins.iter().any(|x| x.id == *b));
        self.nested = self.doc.sequences.iter().map(|s| s.as_source()).collect();
        self.nested
            .extend(self.doc.source_graphics.iter().map(|s| s.as_source()));
        self.nested.extend(self.doc.synthetic.iter().map(|s| s.as_source()));
        // 그래픽 클립의 캔버스: 보는 시퀀스의 프레임 크기.
        let output = self
            .active
            .and_then(|id| self.doc.sequence(id))
            .or(self.doc.sequences.first().map(|s| &**s))
            .map(|s| s.output());
        if let Some(o) = output {
            self.nested
                .push(crate::graphic::canvas(o.width, o.height, o.frame_rate));
        }
        let (doc, lost) = (&self.doc, &mut self.lost);
        self.open.retain(|id| {
            doc.sequence(*id).is_some() || {
                lost.push(*id);
                false
            }
        });
        let back: Vec<AssetId> = lost.iter().copied().filter(|id| doc.sequence(*id).is_some()).collect();
        lost.retain(|id| !back.contains(id));
        self.open.extend(&back);
        let mut playhead = playhead;
        if self.active.is_none_or(|id| !self.open.contains(&id)) && (self.active.is_some() || !back.is_empty()) {
            if let Some(old) = self.active {
                self.playheads.insert(old, playhead);
            }
            self.active = back.last().or(self.open.last()).copied();
            playhead = self
                .active
                .and_then(|id| self.playheads.get(&id).copied())
                .unwrap_or(SeqFrame(0));
        }
        let sequence = self.active.and_then(|id| self.doc.sequence(id));
        self.selection
            .retain(|id| sequence.is_some_and(|s| s.clip(*id).is_some()));
        self.gap = self.gap.filter(|g| {
            sequence
                .and_then(|s| s.track(g.track))
                .is_some_and(|t| t.gaps().contains(&(g.start, g.end)))
        });
        self.transitions
            .retain(|id| sequence.is_some_and(|s| s.transition(*id).is_some()));
        self.captions
            .retain(|id| sequence.is_some_and(|s| s.caption(*id).is_some()));
        self.set_playhead(playhead);
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// 마지막 편집을 되돌린다. 되돌린 명령 이름을 돌려준다.
    pub fn undo(&mut self) -> Option<&'static str> {
        let step = self.past.pop()?;
        let current = std::mem::replace(&mut self.doc, step.doc);
        self.future.push(Step {
            label: step.label,
            doc: current,
            state: self.state,
        });
        self.state = step.state;
        self.settle(self.playhead);
        Some(step.label)
    }

    /// 되돌린 편집을 다시 실행한다.
    pub fn redo(&mut self) -> Option<&'static str> {
        let step = self.future.pop()?;
        let current = std::mem::replace(&mut self.doc, step.doc);
        self.past.push(Step {
            label: step.label,
            doc: current,
            state: self.state,
        });
        self.state = step.state;
        self.settle(self.playhead);
        Some(step.label)
    }

    /// 작업 내역: 반영된 단계 다음에 되돌린 단계(다시 실행할 순서).
    pub fn history(&self) -> Vec<HistoryEntry> {
        let applied = self.past.iter().map(|s| HistoryEntry {
            label: s.label,
            applied: true,
        });
        let undone = self.future.iter().rev().map(|s| HistoryEntry {
            label: s.label,
            applied: false,
        });
        applied.chain(undone).collect()
    }

    /// 작업 내역의 `applied`번째 단계까지 반영된 상태로 간다(0이면 처음 상태).
    pub fn go_to_history(&mut self, applied: usize) {
        while self.past.len() > applied && self.undo().is_some() {}
        while self.past.len() < applied && self.redo().is_some() {}
    }

    /// 저장한 뒤로 바뀐 내용이 있는지.
    pub fn is_dirty(&self) -> bool {
        self.state != self.saved_state
    }

    /// 지금 상태를 저장한 것으로 표시한다.
    pub fn mark_saved(&mut self) {
        self.saved_state = self.state;
    }

    /// 저장하지 않은 것으로 표시한다(복구한 변경 사항은 파일에 없다).
    pub fn mark_unsaved(&mut self) {
        self.saved_state = u64::MAX;
    }

    /// 지금 문서 상태의 번호. 편집하면 바뀌고, 되돌리면 그 상태의 번호로 돌아간다(같은 번호는 같은 문서).
    pub fn revision(&self) -> u64 {
        self.state
    }

    /// 원본 파일이 있는지 다시 살펴본다(`exists`): 없는 파일을 적어 두고(전에 없던 파일은 아직 없으면 그대로
    /// 둔다) 파일이 없는 항목을 돌려준다([`Project::missing_media`]). 프로젝트를 열 때와 미디어 연결 창을 열 때
    /// 부른다. 그린 계획이 바뀔 수 있다.
    pub fn refresh_missing(&mut self, exists: impl Fn(&std::path::Path) -> bool) -> Vec<AssetId> {
        self.missing_files.retain(|p| !exists(p));
        for a in self.doc.assets.iter().filter(|a| a.has_file()) {
            if !self.missing_files.contains(&a.info.path) && !exists(&a.info.path) {
                self.missing_files.insert(a.info.path.clone());
            }
        }
        self.missing_media()
    }

    /// 파일이 없는 항목(오프라인으로 만든 것 제외): 같은 파일을 쓰는 항목(하위 클립, 모노로 분리한 항목) 가운데
    /// 하나만, 프로젝트 순서로.
    pub fn missing_media(&self) -> Vec<AssetId> {
        self.file_items(|a| !a.offline && self.missing_files.contains(&a.info.path))
    }

    /// 항목의 파일이 마지막으로 살펴봤을 때 없었는지.
    pub fn is_missing(&self, asset: AssetId) -> bool {
        self.asset(asset)
            .is_some_and(|a| a.has_file() && self.missing_files.contains(&a.info.path))
    }

    /// 오프라인으로 만든 항목(같은 파일을 쓰는 항목 가운데 하나만, 프로젝트 순서로).
    pub fn offline_media(&self) -> Vec<AssetId> {
        self.file_items(|a| a.offline)
    }

    fn file_items(&self, pick: impl Fn(&MediaAsset) -> bool) -> Vec<AssetId> {
        let mut seen: Vec<&std::path::Path> = Vec::new();
        let mut out = Vec::new();
        // 같은 파일이면 원래 항목(하위 클립도 이름을 붙인 것도 아닌 것)을 앞세운다.
        let mut files: Vec<&MediaAsset> = self.doc.assets.iter().filter(|a| a.has_file() && pick(a)).collect();
        files.sort_by_key(|a| a.subclip.is_some() || a.name.is_some());
        for a in files {
            if !seen.contains(&a.info.path.as_path()) {
                seen.push(&a.info.path);
                out.push(a.id);
            }
        }
        out.sort_by_key(|id| self.doc.assets.iter().position(|a| a.id == *id));
        out
    }

    /// 시퀀스들이 `asset`의 파일(같은 파일을 쓰는 항목 포함)에서 쓰는 구간의 끝(파일 시각). 다시 연결할 파일이
    /// 이보다 짧으면 안 된다.
    pub fn media_used_until(&self, asset: AssetId) -> Option<Tick> {
        let path = &self.asset(asset)?.info.path;
        let users: Vec<AssetId> = self
            .doc
            .assets
            .iter()
            .filter(|a| a.has_file() && a.info.path == *path)
            .map(|a| a.id)
            .collect();
        self.doc
            .sequences
            .iter()
            .flat_map(|seq| {
                let rate = seq.frame_rate();
                seq.clips()
                    .filter(|c| users.contains(&c.asset))
                    .map(move |c| c.source_out(rate))
                    .collect::<Vec<_>>()
            })
            .max()
    }

    /// 프로젝트 파일 내용(JSON).
    pub fn to_json(&self) -> String {
        self.snapshot().to_json()
    }

    /// 파일에 쓸 내용만 떼어 낸 사본. 시퀀스는 `Arc`로 함께 쓰므로 편집 한 번만큼 가볍고, JSON으로 만드는
    /// 일은 받은 쪽(자동 저장 작업 스레드)이 한다.
    pub fn snapshot(&self) -> ProjectSnapshot {
        ProjectSnapshot(ProjectFile {
            format: FILE_FORMAT.to_string(),
            version: FILE_VERSION,
            document: self.doc.clone(),
            playhead: self.playhead,
            open: self.open.clone(),
            active: self.active,
        })
    }

    /// 프로젝트 파일을 읽는다. 되돌리기 기록은 비어 있고, 바뀐 내용이 없는 상태로 시작한다.
    pub fn from_json(text: &str) -> Result<Project, ProjectFileError> {
        let value: serde_json::Value = serde_json::from_str(text).map_err(|_| ProjectFileError::NotAProject)?;
        if value.get("format").and_then(|f| f.as_str()) != Some(FILE_FORMAT) {
            return Err(ProjectFileError::NotAProject);
        }
        match value.get("version").and_then(|v| v.as_u64()) {
            Some(v) if v > u64::from(FILE_VERSION) => return Err(ProjectFileError::NewerVersion(v)),
            Some(_) => {}
            None => return Err(ProjectFileError::NotAProject),
        }
        let file: ProjectFile = serde_json::from_value(value).map_err(|e| ProjectFileError::Damaged(e.to_string()))?;
        let mut doc = file.document;
        // 1판: 시퀀스가 하나였다.
        doc.sequences.extend(doc.sequence.take().map(Arc::new));
        if !doc.synthetic.iter().all(SyntheticItem::is_valid) {
            return Err(ProjectFileError::Damaged("bad synthetic item".into()));
        }
        // 장마다 목록을 만들므로 가져올 때와 같은 상한을 지킨다.
        let too_long =
            |i: &MediaInfo| i.image_sequence.is_some() && i.frame_count > crate::image_sequence::MAX_FRAMES as i64;
        if doc.assets.iter().any(|a| too_long(&a.info)) {
            return Err(ProjectFileError::Damaged("image sequence with too many frames".into()));
        }
        let largest_asset = doc
            .assets
            .iter()
            .map(|a| a.id)
            .chain(doc.source_graphics.iter().map(|s| s.id))
            .chain(doc.synthetic.iter().map(|s| s.id))
            .chain(doc.bins.iter().map(|b| b.id))
            .map(|id| id.0)
            .max()
            .unwrap_or(0);
        doc.ids.at_least(largest_asset);
        for seq in &doc.sequences {
            doc.ids.at_least(seq.largest_id().max(seq.id.0));
        }
        for m in doc.source_markers.values().flatten() {
            doc.ids.at_least(m.id.0);
        }
        // 번호가 없는 옛 마커(0)와 번호가 겹치는 마커에는 새 번호를 준다. 목록은 시간순으로 맞춘다.
        let bad_marker = || ProjectFileError::Damaged("marker with a negative or overflowing time".into());
        for list in doc.source_markers.values_mut() {
            if !crate::marker::settle_loaded(list, || doc.ids.fresh()) {
                return Err(bad_marker());
            }
        }
        doc.source_markers.retain(|_, list| !list.is_empty());
        for seq in &mut doc.sequences {
            let seq = Arc::make_mut(seq);
            if seq.id == crate::timeline::no_id() {
                seq.id = AssetId(doc.ids.fresh());
            }
            if !crate::marker::settle_loaded(&mut seq.markers, || doc.ids.fresh())
                || seq.markers.iter().any(|m| m.len > crate::marker::MARKER_FRAMES_MAX)
            {
                return Err(bad_marker());
            }
            // 맞지 않는 전환(없는 클립, 떨어진 클립)은 버린다.
            seq.settle_transitions();
        }
        for seq in &doc.sequences {
            if !seq.is_well_formed() {
                return Err(ProjectFileError::Damaged("overlapping or unordered clips".into()));
            }
            // 원본 파일, 시퀀스(중첩), 소스 그래픽. 그래픽 클립은 내용을 가지고 있다.
            let known = |c: &crate::timeline::Clip| {
                let id = c.asset;
                doc.assets.iter().any(|a| a.id == id)
                    || doc.sequence(id).is_some()
                    || doc.source_graphics.iter().any(|s| s.id == id)
                    || doc.synthetic.iter().any(|s| s.id == id)
                    || (id == crate::graphic::GRAPHIC_ASSET && c.graphic.is_some())
            };
            // 시간 다시 매기기는 속도/지속 시간을 바꾸지 않은 영상 클립에만 있다.
            let bad_remap = seq.tracks().any(|t| {
                t.clips().iter().any(|c| {
                    c.remap
                        .as_ref()
                        .is_some_and(|r| !r.is_valid() || t.kind != TrackKind::Video || !c.pace.is_normal())
                })
            });
            if bad_remap {
                return Err(ProjectFileError::Damaged("bad time remapping".into()));
            }
            // 멀티 카메라 클립은 그 원본에 있는 카메라를 보인다.
            let bad_cameras = seq.multicam().is_some_and(|m| m.cameras.is_empty())
                || seq.clips().any(|c| {
                    let cameras = doc
                        .sequence(c.asset)
                        .and_then(|s| s.multicam())
                        .map(|m| m.cameras.len());
                    c.multicam.zip(cameras).is_some_and(|(m, n)| usize::from(m.angle) >= n)
                });
            if bad_cameras {
                return Err(ProjectFileError::Damaged("bad multi-camera settings".into()));
            }
            if let Some(clip) = seq.clips().find(|c| !known(c)) {
                return Err(ProjectFileError::Damaged(format!(
                    "clip {} uses a missing asset",
                    clip.id.0
                )));
            }
            if crate::nest::contains(&doc.sequences, seq.id, seq.id) {
                return Err(ProjectFileError::Damaged(format!(
                    "sequence {} contains itself",
                    seq.id.0
                )));
            }
        }
        // 빈: 없는 항목이나 빈이 아닌 곳을 가리키는 자리는 버리고(그 항목은 맨 위에 보인다), 고리는 받지 않는다.
        let items = doc.item_ids();
        let bins: Vec<AssetId> = doc.bins.iter().map(|b| b.id).collect();
        doc.placed
            .retain(|item, bin| items.contains(item) && bins.contains(bin));
        doc.labels.retain(|item, _| items.contains(item));
        doc.transcripts.retain(|item, _| items.contains(item));
        if bins.iter().any(|b| crate::items::inside_itself(&doc.placed, *b)) {
            return Err(ProjectFileError::Damaged("a bin inside itself".into()));
        }
        Ok(Self::from_document(doc, file.open, file.active, file.playhead))
    }

    /// 원본 파일 경로들(다시 찾기·확인용).
    pub fn media_paths(&self) -> Vec<(AssetId, PathBuf)> {
        self.doc.assets.iter().map(|a| (a.id, a.info.path.clone())).collect()
    }
}

/// [`Project::snapshot`]: 어느 스레드에서든 프로젝트 파일 내용(JSON)으로 만들 수 있다.
#[derive(Clone, Debug)]
pub struct ProjectSnapshot(ProjectFile);

impl ProjectSnapshot {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.0).expect("a project always serializes")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ProjectFile {
    format: String,
    version: u32,
    document: Document,
    #[serde(default)]
    playhead: SeqFrame,
    /// 타임라인에 열린 시퀀스들(탭 순서)과 그중 보던 것.
    #[serde(default)]
    open: Vec<AssetId>,
    #[serde(default)]
    active: Option<AssetId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectFileError {
    /// JSON이 아니거나 Katarina 프로젝트가 아니다.
    NotAProject,
    /// 더 새 판의 Katarina가 만든 파일이다.
    NewerVersion(u64),
    /// 형식은 맞지만 내용이 망가졌다.
    Damaged(String),
}

impl fmt::Display for ProjectFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ProjectFileError {}

/// 처음 가져온 원본으로 만드는 시퀀스의 영상 설정(FilmCraft의 New Sequence From Clip과 같다).
/// 영상은 그 크기와 프레임 레이트, 사진은 그 크기에 29.97fps, 소리 파일은 FilmCraft의 기본
/// 시퀀스(1920×1080, 23.976fps)다. H.264로 내보낼 수 있게 크기는 짝수로 내린다.
fn first_sequence_output(info: &MediaInfo) -> OutputSettings {
    let even = |n: u32| (n & !1).max(2);
    match &info.video {
        Some(video) => OutputSettings {
            width: even(video.width),
            height: even(video.height),
            frame_rate: info.frame_rate,
        },
        None => OutputSettings {
            width: 1920,
            height: 1080,
            frame_rate: FrameRate::new(24_000, 1001).expect("valid"),
        },
    }
}

/// 원본의 `[source_in, source_in + frames)`. 원본 밖으로 나가면 거부한다.
fn source_range<'a>(
    assets: &'a [MediaAsset],
    seq: &Sequence,
    asset: AssetId,
    source_in: Tick,
    frames: i64,
) -> Result<SourceRange<'a>, EditError> {
    let found = assets
        .iter()
        .find(|a| a.id == asset)
        .ok_or(EditError::UnknownAsset(asset))?;
    if source_in.0 < 0 || Tick(source_in.0 + seq.frame_rate().frame_to_tick(frames).0) > found.info.duration() {
        return Err(EditError::SourceRange(asset));
    }
    Ok(SourceRange {
        asset,
        info: &found.info,
        source_in,
        frames,
        channels: found.channel_map.as_ref().map_or(&[], |m| m.clips.as_slice()),
    })
}

/// `active`(지금 보는 시퀀스)에 명령을 실행한다. `marker_ripple`이면 리플 편집이 시퀀스 마커를 옮긴다.
/// 가져온 파일의 항목(이름·해석 없이).
fn imported(id: AssetId, info: MediaInfo) -> MediaAsset {
    MediaAsset {
        id,
        info,
        name: None,
        channel_map: None,
        timecode: None,
        tape_name: None,
        color_space: None,
        subclip: None,
        offline: false,
        proxy: None,
    }
}

/// 시퀀스가 없을 때 가져온 항목으로 첫 시퀀스를 만들어 그 전체를 놓고 연다.
fn first_sequence(
    asset: &MediaAsset,
    sequences: &mut Vec<Arc<Sequence>>,
    ids: &mut Ids,
    effect: &mut Effect,
) -> Result<(), EditError> {
    let info = &asset.info;
    let output = first_sequence_output(info);
    let mut seq = Sequence::new(
        t!("시퀀스 01"),
        output,
        info.audio.as_ref().map_or(DEFAULT_SAMPLE_RATE, |a| a.sample_rate),
        ids,
    );
    let source = SourceRange {
        asset: asset.id,
        info,
        source_in: Tick(0),
        frames: info.placement_frames(output.frame_rate),
        channels: &[],
    };
    seq.insert(&source, SeqFrame(0), ids)?;
    seq.id = AssetId(ids.fresh());
    effect.open = Some(seq.id);
    sequences.push(Arc::new(seq));
    effect.playhead = Some(SeqFrame(0));
    effect.clear_selection = true;
    Ok(())
}

/// 가져오는 폴더(미디어 브라우저): 빈 이름, 그 안의 파일, 하위 폴더.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportFolder {
    pub name: String,
    pub media: Vec<MediaInfo>,
    pub folders: Vec<ImportFolder>,
}

/// 원본 `asset`의 대본이 들어 있는 항목: 그 항목, 없으면 같은 파일을 가리키는 다른 항목(하위 클립과 그 원본).
fn transcript_owner(
    assets: &[MediaAsset],
    transcripts: &crate::transcript::Transcripts,
    asset: AssetId,
) -> Option<AssetId> {
    if transcripts.contains_key(&asset) {
        return Some(asset);
    }
    let path = &assets.iter().find(|a| a.id == asset)?.info.path;
    assets
        .iter()
        .filter(|a| a.info.path == *path)
        .map(|a| a.id)
        .find(|id| transcripts.contains_key(id))
}

fn execute(
    doc: &mut Document,
    active: Option<AssetId>,
    command: EditCommand,
    marker_ripple: bool,
) -> Result<Effect, EditError> {
    if let EditCommand::PresetLayer {
        preset,
        at,
        frames,
        track,
    } = command
    {
        return preset_layer(doc, active, *preset, (at, frames), track, marker_ripple);
    }
    if let EditCommand::ShortsDraft {
        asset,
        start,
        end,
        captions,
    } = command
    {
        return shorts::draft(doc, asset, (start, end), captions);
    }
    let Document {
        assets,
        sequences,
        ids,
        source_marks: doc_marks,
        source_splits,
        source_graphics,
        source_markers,
        bins,
        placed,
        synthetic,
        labels,
        transcripts,
        search_bins,
        settings: project_settings,
        ..
    } = doc;
    if let EditCommand::ReplaceFonts { from, to } = &command {
        if from.trim().is_empty() || to.trim().is_empty() {
            return Err(EditError::EmptyFontName);
        }
        for seq in sequences.iter_mut() {
            if (**seq).clone().replace_font(from, to) > 0 {
                Arc::make_mut(seq).replace_font(from, to);
            }
        }
        for source in source_graphics.iter_mut() {
            source.graphic.replace_font(from, to);
        }
        return Ok(Effect::default());
    }
    if let EditCommand::NewSearchBin { name, query } = command {
        let first = query.rows.iter().find(|r| !r.text.is_empty()).map(|r| r.text.clone());
        let Some(first) = first else {
            return Err(EditError::EmptySearch);
        };
        let name = name.trim();
        search_bins.push(crate::search_bin::SearchBin {
            id: AssetId(ids.fresh()),
            name: if name.is_empty() { first } else { name.to_string() },
            query,
        });
        return Ok(Effect::default());
    }
    if let EditCommand::SetProjectSettings { settings } = command {
        let settings = settings.clamped();
        if *project_settings == settings {
            return Err(EditError::Unchanged);
        }
        *project_settings = settings;
        return Ok(Effect::default());
    }
    if let EditCommand::DeleteSearchBin { bin } = command {
        let before = search_bins.len();
        search_bins.retain(|b| b.id != bin);
        if search_bins.len() == before {
            return Err(EditError::UnknownAsset(bin));
        }
        return Ok(Effect::default());
    }
    if let EditCommand::SetTranscripts { transcripts: made } = command {
        if made.is_empty() {
            return Err(EditError::NothingSelected);
        }
        if let Some((id, _)) = made.iter().find(|(id, _)| !assets.iter().any(|a| a.id == *id)) {
            return Err(EditError::UnknownAsset(*id));
        }
        transcripts.extend(made);
        return Ok(Effect::default());
    }
    if let EditCommand::RenameSpeaker { asset, speaker, name } = command {
        let name = name.trim();
        if name.is_empty() {
            return Err(EditError::EmptyName);
        }
        let owner = transcript_owner(assets, transcripts, asset).ok_or(EditError::UnknownAsset(asset))?;
        let transcript = transcripts.get_mut(&owner).ok_or(EditError::UnknownAsset(asset))?;
        let old = transcript
            .speakers
            .get(speaker as usize)
            .ok_or(EditError::NothingSelected)?;
        if old.name == name {
            return Err(EditError::Unchanged);
        }
        Arc::make_mut(transcript).speakers[speaker as usize].name = name.to_string();
        return Ok(Effect::default());
    }
    if let EditCommand::Import(info) = command {
        let asset = AssetId(ids.fresh());
        assets.push(imported(asset, info));
        let mut effect = Effect::default();
        if sequences.is_empty() {
            first_sequence(assets.last().expect("just pushed"), sequences, ids, &mut effect)?;
        }
        return Ok(effect);
    }
    if let EditCommand::ImportMedia { files, folders } = command {
        if files.is_empty() && folders.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let first = assets.len();
        for info in files {
            assets.push(imported(AssetId(ids.fresh()), info));
        }
        // 폴더는 빈으로: 깊이 우선, 만든 순서대로.
        let mut todo: Vec<(ImportFolder, Option<AssetId>)> = folders.into_iter().rev().map(|f| (f, None)).collect();
        while let Some((folder, parent)) = todo.pop() {
            let bin = AssetId(ids.fresh());
            bins.push(Bin {
                id: bin,
                name: folder.name,
            });
            if let Some(parent) = parent {
                placed.insert(bin, parent);
            }
            for info in folder.media {
                let asset = AssetId(ids.fresh());
                assets.push(imported(asset, info));
                placed.insert(asset, bin);
            }
            todo.extend(folder.folders.into_iter().rev().map(|f| (f, Some(bin))));
        }
        let mut effect = Effect::default();
        if sequences.is_empty()
            && let Some(asset) = assets[first..].iter().find(|a| a.info.video.is_some())
        {
            first_sequence(asset, sequences, ids, &mut effect)?;
        }
        return Ok(effect);
    }
    if let EditCommand::ImportTimeline { timeline, media } = command {
        if media.len() != timeline.media.len() {
            return Err(EditError::EmptyRange);
        }
        let mut chosen = Vec::with_capacity(media.len());
        for info in media {
            let found = assets
                .iter()
                .find(|a| a.info.path == info.path && a.subclip.is_none() && a.info.image_sequence.is_none());
            let source = |a: &MediaAsset| crate::exchange::Source {
                asset: a.id,
                picture: a.info.video.is_some(),
                sound: a.info.audio.is_some(),
            };
            let source = match found {
                Some(a) => source(a),
                None => {
                    let id = AssetId(ids.fresh());
                    assets.push(MediaAsset {
                        id,
                        info,
                        name: None,
                        channel_map: None,
                        timecode: None,
                        tape_name: None,
                        color_space: None,
                        subclip: None,
                        offline: false,
                        proxy: None,
                    });
                    source(assets.last().expect("pushed above"))
                }
            };
            chosen.push(source);
        }
        let seq = timeline.build(&chosen, ids);
        let effect = Effect {
            open: Some(seq.id),
            playhead: Some(SeqFrame(0)),
            clear_selection: true,
            ..Effect::default()
        };
        sequences.push(Arc::new(seq));
        return Ok(effect);
    }
    if let EditCommand::SequenceFromClip { item } = &command {
        let mut sources = assets.clone();
        sources.extend(sequences.iter().map(|s| s.as_source()));
        sources.extend(synthetic.iter().map(|s| s.as_source()));
        let found = sources
            .iter()
            .find(|a| a.id == *item)
            .ok_or(EditError::UnknownAsset(*item))?;
        let (output, sample_rate) = match sequences.iter().find(|s| s.id == *item) {
            Some(s) => (s.output(), s.sample_rate()),
            None => (
                first_sequence_output(&found.info),
                found.info.audio.as_ref().map_or(DEFAULT_SAMPLE_RATE, |a| a.sample_rate),
            ),
        };
        let mut seq = Sequence::new(found.name(), output, sample_rate, ids);
        let source = SourceRange {
            asset: *item,
            info: &found.info,
            source_in: found.source_offset(),
            frames: found.placement_frames(output.frame_rate),
            channels: found.channel_map.as_ref().map_or(&[], |m| m.clips.as_slice()),
        };
        let video = found.info.video.is_some().then_some(seq.video_tracks()[0].id);
        let audio = found.info.audio.is_some().then_some(seq.audio_tracks()[0].id);
        seq.place(&source, SeqFrame(0), (video, audio), false, true, ids)?;
        seq.id = AssetId(ids.fresh());
        let mut effect = Effect {
            open: Some(seq.id),
            playhead: Some(SeqFrame(0)),
            ..Effect::default()
        };
        effect.clear_selection = true;
        sequences.push(Arc::new(seq));
        return Ok(effect);
    }
    if let EditCommand::SetChannelMap { asset, map } = &command {
        let found = assets
            .iter_mut()
            .find(|a| a.id == *asset)
            .ok_or(EditError::UnknownAsset(*asset))?;
        let channels = found.info.audio.as_ref().ok_or(EditError::NoAudio)?.channels;
        if let Some(map) = map
            && !map.fits(channels)
        {
            return Err(EditError::BadChannels { channels });
        }
        // 기본 스테레오 맵은 맵이 없는 것과 같다(FilmCraft와 같다).
        let map = map
            .clone()
            .filter(|m| *m != ChannelMap::for_format(AudioChannels::Stereo, 2));
        if found.channel_map == map {
            return Err(EditError::Unchanged);
        }
        found.channel_map = map;
        return Ok(Effect::default());
    }
    if let EditCommand::ModifyTimecode {
        asset,
        timecode,
        tape_name,
    } = &command
    {
        let found = assets
            .iter_mut()
            .find(|a| a.id == *asset)
            .ok_or(EditError::UnknownAsset(*asset))?;
        // 파일에서 온 항목만(시퀀스·그래픽·합성 항목에는 타임코드가 없다).
        let file =
            found.info.synthetic.is_none() && !matches!(found.info.kind, MediaKind::Sequence | MediaKind::Graphic);
        let timecode = timecode.as_deref().map(str::trim);
        if !file || timecode.is_some_and(|tc| crate::sync::parse_timecode(tc).is_none()) {
            return Err(EditError::BadTimecode);
        }
        let timecode = timecode.map(str::to_string);
        let tape_name = Some(tape_name.trim().to_string()).filter(|t| !t.is_empty());
        if (&found.timecode, &found.tape_name) == (&timecode, &tape_name) {
            return Err(EditError::Unchanged);
        }
        (found.timecode, found.tape_name) = (timecode, tape_name);
        return Ok(Effect::default());
    }
    if let EditCommand::InterpretFootage { items, color_space } = &command {
        let mut changed = false;
        for id in items {
            let found = assets
                .iter_mut()
                .find(|a| a.id == *id)
                .ok_or(EditError::UnknownAsset(*id))?;
            // 영상이 있는 파일 항목만(시퀀스·그래픽·합성 항목은 색 공간이 없다).
            let file = found.info.synthetic.is_none()
                && !matches!(found.info.kind, MediaKind::Sequence | MediaKind::Graphic)
                && found.info.video.is_some();
            if file && found.color_space != *color_space {
                found.color_space = *color_space;
                changed = true;
            }
        }
        return if changed {
            Ok(Effect::default())
        } else {
            Err(EditError::Unchanged)
        };
    }
    if let EditCommand::LinkMedia { links } = &command {
        let mut changed = false;
        for (id, info) in links {
            let found = assets
                .iter()
                .find(|a| a.id == *id)
                .ok_or(EditError::UnknownAsset(*id))?;
            if !found.has_file() {
                return Err(EditError::UnknownAsset(*id));
            }
            let old = found.info.path.clone();
            for a in assets.iter_mut().filter(|a| a.has_file() && a.info.path == old) {
                changed |= a.offline || a.info != *info;
                a.info = info.clone();
                a.offline = false;
            }
        }
        return if changed {
            Ok(Effect::default())
        } else {
            Err(EditError::Unchanged)
        };
    }
    if let EditCommand::MakeOffline { items } = &command {
        let paths: Vec<PathBuf> = items
            .iter()
            .filter_map(|id| assets.iter().find(|a| a.id == *id))
            .filter(|a| a.has_file())
            .map(|a| a.info.path.clone())
            .collect();
        if paths.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let mut changed = false;
        for a in assets
            .iter_mut()
            .filter(|a| a.has_file() && paths.contains(&a.info.path))
        {
            changed |= !a.offline;
            a.offline = true;
        }
        return if changed {
            Ok(Effect::default())
        } else {
            Err(EditError::Unchanged)
        };
    }
    if let EditCommand::AttachProxies { pairs } = &command {
        let mut changed = false;
        for (item, proxy) in pairs {
            let path = assets
                .iter()
                .find(|a| a.id == *item && a.has_file())
                .map(|a| a.info.path.clone())
                .ok_or(EditError::UnknownAsset(*item))?;
            for a in assets.iter_mut().filter(|a| a.has_file() && a.info.path == path) {
                changed |= a.proxy.as_ref() != Some(proxy);
                a.proxy = Some(proxy.clone());
            }
        }
        return if changed {
            Ok(Effect::default())
        } else {
            Err(EditError::Unchanged)
        };
    }
    if let EditCommand::DetachProxies { items } = &command {
        let paths: Vec<PathBuf> = items
            .iter()
            .filter_map(|id| assets.iter().find(|a| a.id == *id && a.proxy.is_some()))
            .map(|a| a.info.path.clone())
            .collect();
        let mut changed = false;
        for a in assets.iter_mut().filter(|a| paths.contains(&a.info.path)) {
            changed |= a.proxy.take().is_some();
        }
        return if changed {
            Ok(Effect::default())
        } else {
            Err(EditError::Unchanged)
        };
    }
    if let EditCommand::MakeSubclip { item, name, subclip } = &command {
        let found = assets
            .iter()
            .find(|a| a.id == *item)
            .ok_or(EditError::UnknownAsset(*item))?;
        check_subclip(found, subclip)?;
        let id = AssetId(ids.fresh());
        let offset = found.source_offset();
        let markers: Vec<Marker<Tick>> = source_markers
            .get(item)
            .into_iter()
            .flatten()
            .filter(|m| {
                let at = Tick(m.at.0 + offset.0);
                at >= subclip.start && at < subclip.end
            })
            .map(|m| Marker {
                id: MarkerId(ids.fresh()),
                at: Tick(m.at.0 + offset.0 - subclip.start.0),
                ..m.clone()
            })
            .collect();
        if !markers.is_empty() {
            source_markers.insert(id, markers);
        }
        assets.push(MediaAsset {
            id,
            name: Some(match name.trim() {
                "" => format!("{}.Subclip", found.name()),
                name => name.to_string(),
            }),
            subclip: Some(*subclip),
            ..found.clone()
        });
        if let Some(label) = labels.get(item).copied() {
            labels.insert(id, label);
        }
        if let Some(bin) = placed.get(item).copied() {
            placed.insert(id, bin);
        }
        return Ok(Effect::default());
    }
    if let EditCommand::EditSubclip { item, subclip } = &command {
        let found = assets
            .iter_mut()
            .find(|a| a.id == *item)
            .ok_or(EditError::UnknownAsset(*item))?;
        let old = found.subclip.ok_or(EditError::BadSubclip)?;
        if let Some(new) = subclip {
            check_subclip(found, new)?;
        }
        if found.subclip == *subclip {
            return Err(EditError::Unchanged);
        }
        // 소스 모니터의 시각은 하위 클립의 시작부터 센다: 표시와 마커를 새 시작에 맞춰 옮긴다.
        let (start, length) = match subclip {
            Some(new) => (new.start, Tick(new.end.0 - new.start.0)),
            None => (Tick(0), found.info.duration()),
        };
        let shift = |t: Tick| Some(Tick(t.0 + old.start.0 - start.0)).filter(|t| t.0 >= 0 && *t < length);
        let marks = match subclip {
            Some(_) => {
                let marks = doc_marks.get(item).copied().unwrap_or_default();
                Marks {
                    mark_in: marks.mark_in.and_then(shift),
                    mark_out: marks.mark_out.and_then(shift),
                }
            }
            // 마스터 클립: 지금 구간이 표시가 된다(끝 표시는 마지막 프레임).
            None => {
                let rate = found.info.monitor_rate(active_rate(active, sequences));
                Marks {
                    mark_in: Some(old.start),
                    mark_out: Some(
                        rate.frame_to_tick((rate.tick_to_frame(old.end) - 1).max(rate.tick_to_frame(old.start))),
                    ),
                }
            }
        };
        if marks == Marks::default() {
            doc_marks.remove(item);
        } else {
            doc_marks.insert(*item, marks);
        }
        if let Some(list) = source_markers.get_mut(item) {
            list.retain_mut(|m| match shift(m.at) {
                Some(at) => {
                    m.at = at;
                    true
                }
                None => false,
            });
            if list.is_empty() {
                source_markers.remove(item);
            }
        }
        found.subclip = *subclip;
        return Ok(Effect::default());
    }
    if let EditCommand::BreakoutToMono { assets: chosen } = &command {
        let mut made = Vec::new();
        for id in chosen {
            let Some(asset) = assets.iter().find(|a| a.id == *id) else {
                continue;
            };
            let Some(audio) = asset.info.audio.as_ref() else {
                continue;
            };
            if matches!(asset.info.kind, MediaKind::Sequence | MediaKind::Graphic) {
                continue;
            }
            let n = audio.channels.max(1);
            for c in 0..n {
                // FilmCraft는 "Left"/"Right"/"Ch N"(번역 없음)을 붙인다.
                let suffix = match (n, c) {
                    (2, 0) => t!("왼쪽").to_string(),
                    (2, 1) => t!("오른쪽").to_string(),
                    _ => tf!("채널 {n}", n = c + 1),
                };
                made.push(MediaAsset {
                    id: AssetId(0),
                    info: asset.info.clone(),
                    name: Some(format!("{} {suffix}", asset.name())),
                    channel_map: Some(ChannelMap {
                        format: AudioChannels::Mono,
                        clips: vec![vec![c]],
                    }),
                    timecode: None,
                    tape_name: None,
                    color_space: None,
                    subclip: None,
                    offline: false,
                    proxy: asset.proxy.clone(),
                });
            }
        }
        if made.is_empty() {
            return Err(EditError::NoAudio);
        }
        for mut asset in made {
            asset.id = AssetId(ids.fresh());
            assets.push(asset);
        }
        return Ok(Effect::default());
    }
    if let EditCommand::ExtractAudio(infos) = command {
        if infos.is_empty() {
            return Err(EditError::NothingSelected);
        }
        for info in infos {
            assets.push(MediaAsset {
                id: AssetId(ids.fresh()),
                info,
                name: None,
                channel_map: None,
                timecode: None,
                tape_name: None,
                color_space: None,
                subclip: None,
                offline: false,
                proxy: None,
            });
        }
        return Ok(Effect::default());
    }
    if let EditCommand::NewSynthetic {
        kind,
        name,
        size,
        duration,
    } = &command
    {
        // 보는 시퀀스(없으면 첫 시퀀스, 그것도 없으면 기본 시퀀스)의 프레임 크기와 프레임 레이트.
        let output = active
            .and_then(|id| sequences.iter().find(|s| s.id == id))
            .or(sequences.first())
            .map(|s| s.output())
            .unwrap_or(OutputSettings {
                width: 1920,
                height: 1080,
                frame_rate: FrameRate::new(24_000, 1001).expect("valid"),
            });
        let (width, height) = size.unwrap_or((output.width, output.height));
        let rate = output.frame_rate;
        let frames = match duration {
            Some(t) => rate.tick_to_frame(*t).max(1),
            // 사진과 같은 기본 길이(기본값 5초: 29.97fps에서 150프레임).
            None => crate::defaults::get().still.frames(rate),
        };
        let item = SyntheticItem {
            id: AssetId(ids.fresh()),
            name: match name.trim() {
                "" => kind.default_name().to_string(),
                name => name.to_string(),
            },
            kind: *kind,
            width,
            height,
            frame_rate: rate,
            frames,
        };
        if !item.is_valid() {
            return Err(EditError::BadSyntheticItem);
        }
        synthetic.push(item);
        return Ok(Effect::default());
    }
    if let EditCommand::SetMatteColor { item, color } = &command {
        let matte = synthetic
            .iter_mut()
            .find(|s| s.id == *item)
            .ok_or(EditError::UnknownAsset(*item))?;
        let Synthetic::ColorMatte { color: old } = &mut matte.kind else {
            return Err(EditError::UnknownAsset(*item));
        };
        if old == color {
            return Err(EditError::Unchanged);
        }
        *old = *color;
        return Ok(Effect::default());
    }
    if let EditCommand::NewSequence {
        name,
        width,
        height,
        frame_rate,
        sample_rate,
    } = command
    {
        let output = OutputSettings {
            width,
            height,
            frame_rate,
        };
        let mut seq = Sequence::new(name.trim(), output, DEFAULT_SAMPLE_RATE, ids);
        seq.id = AssetId(ids.fresh());
        // 시퀀스 설정과 같은 검사(프레임 크기, 샘플 레이트).
        seq.set_frame_size(width, height, false)?;
        if !(8_000..=192_000).contains(&sample_rate) {
            return Err(EditError::BadSampleRate);
        }
        seq.sample_rate = sample_rate;
        if seq.name.is_empty() {
            // FilmCraft와 같이 시퀀스 수 + 1([`Project::next_sequence_name`]).
            seq.name = tf!("시퀀스 {n}", n = format!("{:02}", sequences.len() + 1));
        }
        let effect = Effect {
            open: Some(seq.id),
            ..Effect::default()
        };
        sequences.push(Arc::new(seq));
        return Ok(effect);
    }

    if let EditCommand::CreateMulticam {
        items: chosen,
        name,
        sync,
        offset,
        audio,
    } = &command
    {
        let output = |a: &MediaAsset| {
            let rate = a.info.audio.as_ref().map_or(DEFAULT_SAMPLE_RATE, |x| x.sample_rate);
            (first_sequence_output(&a.info), rate)
        };
        // 시퀀스와 소스 그래픽은 카메라가 될 수 없다.
        if chosen
            .iter()
            .any(|id| sequences.iter().any(|s| s.id == *id) || source_graphics.iter().any(|g| g.id == *id))
        {
            return Err(EditError::NoCameraClips);
        }
        let made = crate::multicam::create(
            assets,
            doc_marks,
            source_markers,
            chosen,
            name,
            (sync, *offset),
            *audio,
            output,
            ids,
        )?;
        sequences.push(Arc::new(made));
        return Ok(Effect::default());
    }
    if let EditCommand::MergeClips {
        items: chosen,
        name,
        sync,
        offset,
        remove_video_audio,
    } = &command
    {
        let output = |a: &MediaAsset| {
            let rate = a.info.audio.as_ref().map_or(DEFAULT_SAMPLE_RATE, |x| x.sample_rate);
            (first_sequence_output(&a.info), rate)
        };
        let made = crate::multicam::merge(
            assets,
            doc_marks,
            source_markers,
            chosen,
            name,
            (sync, *offset),
            *remove_video_audio,
            output,
            ids,
        )?;
        sequences.push(Arc::new(made));
        return Ok(Effect::default());
    }
    if let EditCommand::EditCameras {
        sequence,
        cameras,
        audio,
    } = &command
    {
        let found = sequences
            .iter_mut()
            .find(|s| s.id == *sequence)
            .ok_or(EditError::NotMulticam)?;
        Arc::make_mut(found).edit_cameras(cameras, *audio)?;
        return Ok(Effect::default());
    }

    // 프로젝트 항목(보는 시퀀스가 아니어도 된다).
    let mut items = crate::items::Items {
        assets,
        sequences,
        source_graphics,
        synthetic,
        source_marks: doc_marks,
        source_markers,
        bins,
        placed,
        labels,
        ids,
    };
    match &command {
        EditCommand::SetLabel {
            items: chosen,
            clips,
            label,
        } => {
            items.set_label(chosen, clips, *label)?;
            return Ok(Effect::default());
        }
        EditCommand::RemoveUnused => {
            items.remove_unused()?;
            return Ok(Effect::default());
        }
        EditCommand::ConsolidateDuplicates => {
            items.consolidate_duplicates()?;
            return Ok(Effect::default());
        }
        EditCommand::RenameItem { item, name } => {
            items.rename(*item, name)?;
            return Ok(Effect::default());
        }
        EditCommand::DuplicateItems { items: chosen } => {
            items.duplicate(chosen)?;
            return Ok(Effect::default());
        }
        EditCommand::ClearItems { items: chosen } => {
            items.clear(chosen)?;
            return Ok(Effect::default());
        }
        EditCommand::NewBinFromSelection { items: chosen } => {
            if chosen.is_empty() {
                return Err(EditError::NothingSelected);
            }
            items.new_bin();
            let bin = items.bins.last().expect("just made").id;
            items.move_to(chosen, Some(bin))?;
            return Ok(Effect::default());
        }
        EditCommand::NewBin => {
            items.new_bin();
            return Ok(Effect::default());
        }
        EditCommand::MoveToBin { items: chosen, bin } => {
            items.move_to(chosen, *bin)?;
            return Ok(Effect::default());
        }
        _ => {}
    }

    // 주인을 밝힌 마커 편집(보는 시퀀스가 아니어도 된다)과 소스 마커.
    match command {
        EditCommand::EditMarkers {
            owner,
            ids: chosen,
            change,
        } => {
            owned_markers(assets, sequences, source_markers, owner, &chosen, Some(&change))?;
            return Ok(Effect::default());
        }
        EditCommand::DeleteMarkers { owner, ids: chosen } => {
            owned_markers(assets, sequences, source_markers, owner, &chosen, None)?;
            return Ok(Effect::default());
        }
        EditCommand::AddSourceMarker { asset, at } => {
            add_source_marker(assets, sequences, source_markers, ids, asset, at)?;
            return Ok(Effect::default());
        }
        EditCommand::ClearSourceMarkers { asset, at } => {
            clear_source_markers(assets, sequences, source_markers, asset, at)?;
            return Ok(Effect::default());
        }
        _ => {}
    }

    let active = active.ok_or(EditError::NoSequence)?;
    let index = sequences
        .iter()
        .position(|s| s.id == active)
        .ok_or(EditError::NoSequence)?;
    if let EditCommand::SceneEditDetection {
        scenes,
        cuts,
        subclips,
        markers,
    } = &command
    {
        if !(*cuts || *subclips || *markers) || scenes.iter().all(|(_, at)| at.is_empty()) {
            return Err(EditError::Unchanged);
        }
        let rate = sequences[index].frame_rate();
        // 자르기 전에 원본 시각을 읽는다: 클립의 원본 항목, 그 클립이 보이는 원본 구간, 컷마다의 원본 시각.
        let mut found = Vec::new();
        for (clip, at) in scenes {
            let (_, c) = sequences[index].clip(*clip).ok_or(EditError::ClipNotFound(*clip))?;
            let times: Vec<Tick> = at.iter().map(|f| c.source_at(*f, rate)).collect();
            found.push((c.asset, (c.source_in, c.source_out(rate)), times));
        }
        for (asset, (lo, hi), times) in found {
            let Some(item) = assets
                .iter()
                .find(|a| a.id == asset && a.info.kind == MediaKind::Movie && a.info.synthetic.is_none())
                .cloned()
            else {
                continue;
            };
            let offset = item.source_offset();
            if *markers {
                let list = source_markers.entry(asset).or_default();
                for t in &times {
                    let at = Tick(t.0 - offset.0);
                    if at.0 < 0 || list.iter().any(|m| m.at == at) {
                        continue;
                    }
                    list.push(Marker {
                        id: MarkerId(ids.fresh()),
                        name: t!("장면 편집").to_string(),
                        ..Marker::new(at)
                    });
                }
                list.sort_by_key(|m| m.at);
            }
            if *subclips {
                let base = item.name();
                let bin = AssetId(ids.fresh());
                bins.push(crate::items::Bin {
                    id: bin,
                    name: tf!("{base} 장면", base),
                });
                let mut bounds = vec![lo, hi];
                bounds.extend(times.iter().copied().filter(|t| lo < *t && *t < hi));
                bounds.sort();
                bounds.dedup();
                for (n, pair) in bounds.windows(2).enumerate() {
                    let subclip = crate::Subclip {
                        start: pair[0],
                        end: pair[1],
                        restrict_trims: false,
                    };
                    if check_subclip(&item, &subclip).is_err() {
                        continue;
                    }
                    let id = AssetId(ids.fresh());
                    assets.push(MediaAsset {
                        id,
                        name: Some(tf!("{base} 장면 {n}", base, n = format!("{:02}", n + 1))),
                        subclip: Some(subclip),
                        ..item.clone()
                    });
                    if let Some(label) = labels.get(&asset).copied() {
                        labels.insert(id, label);
                    }
                    placed.insert(id, bin);
                }
            }
        }
        if *cuts {
            let seq = Arc::make_mut(&mut sequences[index]);
            for (clip, at) in scenes {
                let mut at = at.clone();
                at.sort();
                at.dedup();
                // 늦은 컷부터: 왼쪽 조각이 클립의 번호를 지녀 앞의 컷도 같은 클립을 자른다.
                for frame in at.into_iter().rev() {
                    seq.razor(*clip, frame, ids)?;
                }
            }
        }
        return Ok(Effect::default());
    }
    // 보이스오버 녹음: 녹음한 파일을 먼저 프로젝트 항목으로 더하고 아래에서 놓는다.
    let recorded = match &command {
        EditCommand::RecordVoiceOver { info, .. } => {
            let asset = AssetId(ids.fresh());
            assets.push(imported(asset, info.clone()));
            Some(asset)
        }
        _ => None,
    };
    // 시퀀스는 원본처럼 놓을 수 있다(중첩). 자기 자신을 품게 되는 편집은 끝에서 거부한다.
    let mut sources = assets.clone();
    sources.extend(sequences.iter().map(|s| s.as_source()));
    sources.extend(source_graphics.iter().map(|s| s.as_source()));
    sources.extend(synthetic.iter().map(|s| s.as_source()));
    // 그래픽을 고치는 명령이면 그 클립(소스 그래픽이면 원본이 된다).
    let edited = command.graphic_clip();
    // 그래픽 클립의 캔버스(사진처럼 길이가 정해져 있지 않다).
    let output = sequences[index].output();
    sources.push(crate::graphic::canvas(output.width, output.height, output.frame_rate));
    let assets = &sources;
    let lengths = |id: AssetId| assets.iter().find(|a| a.id == id).map(MediaAsset::trim_bounds);
    // 멀티 카메라 소스 시퀀스의 카메라 수.
    let counts: HashMap<AssetId, usize> = sequences
        .iter()
        .filter_map(|s| s.multicam().map(|m| (s.id, m.cameras.len())))
        .collect();
    let cameras = |id: AssetId| counts.get(&id).copied();
    // 펼칠 멀티 카메라 소스 시퀀스들(보는 시퀀스를 고치는 동안 읽는다).
    let sources_of_multicam: HashMap<AssetId, Arc<Sequence>> = sequences
        .iter()
        .filter(|s| s.multicam().is_some())
        .map(|s| (s.id, s.clone()))
        .collect();
    let mut effect = Effect::default();
    if let EditCommand::MakeSubsequence { clips } = command {
        // `assets`에는 시퀀스와 소스 그래픽도 원본처럼 들어 있다.
        let taken = |name: &str| assets.iter().any(|a| a.name() == name);
        let made = crate::items::subsequence(&sequences[index], &clips, taken, ids)?;
        sequences.push(Arc::new(made));
        return Ok(effect);
    }
    if let EditCommand::SimplifySequence { options } = &command {
        let graphics: std::collections::HashSet<AssetId> = source_graphics.iter().map(|g| g.id).collect();
        let is_graphic = |c: &crate::timeline::Clip| c.graphic.is_some() || graphics.contains(&c.asset);
        let made = crate::simplify::simplified(&sequences[index], options, is_graphic, ids)?;
        sequences.push(Arc::new(made));
        return Ok(effect);
    }
    if let EditCommand::Nest { clips, name } = command {
        let inner = crate::nest::nest(sequences, index, &clips, &name, ids)?;
        sequences.push(Arc::new(inner));
        // 타임라인에서는 아무것도 고르지 않은 채로 남는다(FilmCraft와 같다).
        effect.clear_selection = true;
        return Ok(effect);
    }
    let seq = Arc::make_mut(&mut sequences[index]);
    // 삽입·리플 다듬기가 시퀀스를 민 자리와 양(시퀀스 마커 리플).
    let mut pushed: Option<(i64, i64)> = None;
    match command {
        EditCommand::Import(_)
        | EditCommand::ImportMedia { .. }
        | EditCommand::ExtractAudio(_)
        | EditCommand::SetChannelMap { .. }
        | EditCommand::ModifyTimecode { .. }
        | EditCommand::InterpretFootage { .. }
        | EditCommand::LinkMedia { .. }
        | EditCommand::MakeOffline { .. }
        | EditCommand::AttachProxies { .. }
        | EditCommand::DetachProxies { .. }
        | EditCommand::MakeSubclip { .. }
        | EditCommand::EditSubclip { .. }
        | EditCommand::SceneEditDetection { .. }
        | EditCommand::BreakoutToMono { .. }
        | EditCommand::NewSequence { .. }
        | EditCommand::Nest { .. }
        | EditCommand::RenameItem { .. }
        | EditCommand::DuplicateItems { .. }
        | EditCommand::ClearItems { .. }
        | EditCommand::SetLabel { .. }
        | EditCommand::RemoveUnused
        | EditCommand::ConsolidateDuplicates
        | EditCommand::NewBin
        | EditCommand::NewBinFromSelection { .. }
        | EditCommand::SequenceFromClip { .. }
        | EditCommand::ShortsDraft { .. }
        | EditCommand::NewSynthetic { .. }
        | EditCommand::PresetLayer { .. }
        | EditCommand::SetMatteColor { .. }
        | EditCommand::MoveToBin { .. }
        | EditCommand::MakeSubsequence { .. }
        | EditCommand::SimplifySequence { .. }
        | EditCommand::CreateMulticam { .. }
        | EditCommand::ImportTimeline { .. }
        | EditCommand::MergeClips { .. }
        | EditCommand::EditCameras { .. }
        | EditCommand::ReplaceFonts { .. }
        | EditCommand::EditMarkers { .. }
        | EditCommand::DeleteMarkers { .. }
        | EditCommand::AddSourceMarker { .. }
        | EditCommand::ClearSourceMarkers { .. }
        | EditCommand::SetTranscripts { .. }
        | EditCommand::RenameSpeaker { .. }
        | EditCommand::NewSearchBin { .. }
        | EditCommand::DeleteSearchBin { .. }
        | EditCommand::SetProjectSettings { .. } => {
            unreachable!("handled above")
        }
        EditCommand::AddEdit { at } => {
            seq.add_edit(at, false, ids)?;
        }
        EditCommand::SwitchCamera { clips, angle } => seq.switch_camera(&clips, angle, cameras)?,
        EditCommand::CutToCamera { at, angle } => seq.cut_to_camera(at, angle, cameras, ids)?,
        EditCommand::RecordCameras { source, cuts, end } => seq.record_cameras(source, &cuts, end, cameras, ids)?,
        EditCommand::ToggleMulticam { clips } => seq.toggle_multicam(&clips, cameras)?,
        EditCommand::FlattenMulticam { clips } => {
            let made = seq.flatten_multicam(&clips, |id| sources_of_multicam.get(&id).map(|s| &**s), ids)?;
            effect.select = Some(made);
        }
        EditCommand::Synchronize {
            clips,
            point,
            offset,
            reference,
        } => {
            let source = |id: AssetId| {
                let asset = assets.iter().find(|a| a.id == id)?;
                let offset = asset.source_offset();
                let markers = source_markers.get(&id).map_or_else(Vec::new, |l| {
                    l.iter().map(|m| (Tick(m.at.0 + offset.0), m.name.as_str())).collect()
                });
                Some((asset, markers))
            };
            seq.synchronize(&clips, &point, offset, reference, source, ids)?;
        }
        EditCommand::AddEditAllTracks { at } => {
            seq.add_edit(at, true, ids)?;
        }
        EditCommand::Razor { clip, at } => {
            seq.razor(clip, at, ids)?;
        }
        EditCommand::Enable { clips } => seq.toggle_enabled(&clips)?,
        EditCommand::AddMarker { at } => {
            if at.0 < 0 {
                return Err(EditError::BeforeStart);
            }
            seq.add_marker(new_marker(at, ids));
        }
        EditCommand::AddRangeMarker { at, len } => {
            if at.0 < 0 {
                return Err(EditError::BeforeStart);
            }
            if !(1..=crate::marker::MARKER_FRAMES_MAX).contains(&len) {
                return Err(EditError::BadMarker);
            }
            seq.add_marker(Marker {
                len,
                ..new_marker(at, ids)
            });
        }
        EditCommand::AddChapterMarker { at } => {
            if at.0 < 0 {
                return Err(EditError::BeforeStart);
            }
            // FilmCraft의 "Chapter {n}"(n = 시퀀스의 챕터 마커 수 + 1).
            let n = seq.markers.iter().filter(|m| m.kind == MarkerKind::Chapter).count() + 1;
            seq.add_marker(Marker {
                name: tf!("챕터 {n}", n),
                kind: MarkerKind::Chapter,
                ..new_marker(at, ids)
            });
        }
        EditCommand::AddFlashCueMarker { at, name, comment } => {
            if at.0 < 0 {
                return Err(EditError::BeforeStart);
            }
            if name.len() > crate::marker::MARKER_TEXT_MAX || comment.len() > crate::marker::MARKER_TEXT_MAX {
                return Err(EditError::BadMarker);
            }
            // FilmCraft의 "Cue Point {n}"(n = 시퀀스의 플래시 큐 마커 수 + 1).
            let n = seq.markers.iter().filter(|m| m.kind == MarkerKind::FlashCue).count() + 1;
            seq.add_marker(Marker {
                name: if name.is_empty() {
                    tf!("큐 포인트 {n}", n)
                } else {
                    name
                },
                comment,
                kind: MarkerKind::FlashCue,
                ..new_marker(at, ids)
            });
        }
        EditCommand::ClearMarker { at } => {
            if !seq.clear_marker(at) {
                return Err(EditError::NoMarker);
            }
        }
        EditCommand::ClearMarkers => {
            if seq.markers.is_empty() {
                return Err(EditError::NoMarker);
            }
            seq.markers.clear();
        }
        EditCommand::Clear { clips } | EditCommand::Cut { clips } => {
            seq.clear(&clips)?;
            effect.clear_selection = true;
        }
        EditCommand::Paste { clipboard, at, insert } => {
            let placed = seq.paste(&clipboard, at, insert, ids)?;
            // 붙여 넣은 클립이 선택되고 재생 헤드는 그 끝으로 간다(FilmCraft와 같다).
            let end = placed.iter().filter_map(|id| seq.clip(*id).map(|(_, c)| c.end())).max();
            if insert
                && marker_ripple
                && let Some(end) = end
            {
                crate::marker::ripple_markers(&mut seq.markers, at.0, end.0 - at.0);
            }
            // 함께 복사한 마커는 붙여 넣는 자리에 새 번호로 더한다(있던 마커는 그대로 둔다).
            for m in clipboard.markers {
                seq.add_marker(Marker {
                    id: MarkerId(ids.fresh()),
                    at: SeqFrame(m.at.0 + at.0),
                    ..m
                });
            }
            effect.playhead = end;
            effect.select = Some(placed);
        }
        EditCommand::RippleDelete { clips } => {
            effect.removed = seq.ripple_delete(&clips)?;
            effect.clear_selection = true;
        }
        EditCommand::RippleDeleteHead { clips, at } => {
            effect.removed = seq.ripple_delete_head(&clips, at, &lengths)?;
        }
        EditCommand::TrimEditPoints { points, by, linked } => {
            seq.trim_edit_points(&points, by, linked, &lengths)?;
        }
        EditCommand::TrimToPlayhead {
            clips,
            at,
            next,
            ripple,
        } => {
            let (start, end) = seq.trim_to_playhead(at, next, ripple, &clips, ids)?;
            if ripple {
                // 재생 헤드는 지운 구간의 시작(이전 편집점)으로 간다.
                effect.removed.push(Removed {
                    start,
                    len: end.0 - start.0,
                });
            }
        }
        EditCommand::ExtendEdit { at, next } => seq.extend_edit(at, next, &lengths)?,
        EditCommand::ApplyTransitionsAtEdits { edits } => {
            // 한 컷의 두 편집점(롤)이나 연결된 영상·소리는 한 번만 놓인다: 놓을 수 없는 것은 건너뛴다.
            let mut placed = false;
            for (clip, edge) in edits {
                let Some((track, _)) = seq.clip(clip) else { continue };
                let kind = TransitionKind::for_track(track.kind);
                placed |= seq.place_transition_at(kind, clip, edge, Align::Center, ids).is_ok();
            }
            if !placed {
                return Err(EditError::NoEditPoint);
            }
        }
        EditCommand::PasteAttributes {
            clips,
            clipboard,
            what,
            scale_times,
        } => {
            let first = |kind| clipboard.clips.iter().find(|(k, ..)| *k == kind).map(|(.., c)| c);
            let (video, audio) = (first(TrackKind::Video), first(TrackKind::Audio));
            seq.paste_attributes(&clips, video, audio, &what, scale_times, &lengths)?;
        }
        EditCommand::RemoveAttributes { clips, what } => seq.remove_attributes(&clips, &what, &lengths)?,
        EditCommand::Group { clips } => seq.group_clips(&clips, ids)?,
        EditCommand::ApplyDefaultTransitions { clips } => {
            let clips = seq.with_links(&clips)?;
            let placed: Vec<bool> = [TrackKind::Video, TrackKind::Audio]
                .into_iter()
                .map(|kind| {
                    seq.apply_transitions_to_clips(TransitionKind::for_track(kind), &clips, ids)
                        .is_ok()
                })
                .collect();
            if !placed.contains(&true) {
                return Err(EditError::NoEditPoint);
            }
        }
        EditCommand::JoinThroughEdits { clips } => {
            let only = if clips.is_empty() {
                clips
            } else {
                seq.with_links(&clips)?
            };
            seq.join_through_edits(&only)?;
        }
        EditCommand::ReplaceWithClip {
            clips,
            item,
            source_in,
            matched,
        } => {
            let item = assets
                .iter()
                .find(|a| a.id == item)
                .ok_or(EditError::UnknownAsset(item))?;
            seq.replace_with_clip(&clips, item, source_in, matched)?;
        }
        EditCommand::Ungroup { clips } => seq.ungroup_clips(&clips)?,
        EditCommand::CloseGap { track, at } => effect.removed.push(seq.close_gap(track, at)?),
        EditCommand::ApplyTransition { kind, at, clips } => {
            if clips.is_empty() {
                seq.apply_transition(kind, at, ids)?;
            } else {
                seq.apply_transitions_to_clips(kind, &clips, ids)?;
            }
        }
        EditCommand::PlaceTransition {
            kind,
            clip,
            edge,
            align,
        } => {
            seq.place_transition_at(kind, clip, edge, align, ids)?;
        }
        EditCommand::SetTransitionSpan {
            transition,
            before,
            after,
        } => seq.set_transition_span(transition, before, after)?,
        EditCommand::RemoveTransitions { transitions } => seq.remove_transitions(&transitions)?,
        EditCommand::AddCaption { at } => {
            effect.select_captions = Some(vec![seq.add_caption(at, t_dyn(NEW_CAPTION_TEXT), ids)?]);
        }
        EditCommand::AddCaptionTrack => {
            seq.add_caption_track(ids);
        }
        EditCommand::ShowCaptionTracks { on } => {
            if seq.caption_tracks().iter().all(|t| t.visible == on) {
                return Err(EditError::Unchanged);
            }
            for t in &mut seq.captions {
                t.visible = on;
            }
        }
        EditCommand::SetCaptionText { caption, text } => seq.set_caption_text(caption, &text)?,
        EditCommand::MoveCaptions { captions, delta } => seq.move_captions(&captions, delta)?,
        EditCommand::TrimCaption { caption, edge, delta } => seq.trim_caption(caption, edge, delta)?,
        EditCommand::DeleteCaptions { captions } => seq.delete_captions(&captions)?,
        EditCommand::ImportCaptions { cues } | EditCommand::CaptionsFromTranscript { cues } => {
            seq.import_captions(&cues, ids)?;
        }
        EditCommand::RemoveFillers { ranges } | EditCommand::RemovePauses { ranges } => {
            effect.removed = crate::transcript::ripple_delete_ranges(seq, &ranges, ids)?;
        }
        EditCommand::SetEffects { clip, effects, at, .. } => seq.set_effects(clip, effects, at)?,
        EditCommand::ToggleAnimation { clip, property, at } => seq.toggle_animation(clip, property, at)?,
        EditCommand::ApplyFx { clips, kind } => seq.apply_fx(&clips, kind)?,
        EditCommand::ApplyPreset { clips, preset } => seq.apply_preset(&clips, &preset)?,
        EditCommand::SetCaptionStyle { track, style } => seq.set_caption_style(track, &style)?,
        EditCommand::NewGraphic { layer, at } => {
            let clip = seq.new_graphic(*layer, at, ids)?;
            effect.select = Some(vec![clip]);
        }
        EditCommand::AddGraphicLayer { clip, layer } => {
            seq.add_graphic_layer(clip, *layer)?;
        }
        EditCommand::SetGraphicLayers { clip, layers, .. } => seq.set_graphic_layers(clip, &layers)?,
        EditCommand::RemoveGraphicLayer { clip, index } => seq.remove_graphic_layer(clip, index)?,
        EditCommand::MoveGraphicLayer { clip, from, to } => seq.move_graphic_layer(clip, from, to)?,
        EditCommand::ResetGraphicDuration { clip } => seq.reset_graphic_duration(clip)?,
        EditCommand::SetRoll { clip, roll } => seq.set_roll(clip, roll)?,
        EditCommand::ApplyTemplate { template, at, track } => {
            let clip = seq.apply_template(&template, at, track, ids)?;
            effect.select = Some(vec![clip]);
        }
        EditCommand::AdjustClipVolume { clips, delta } => seq.adjust_clip_volume(&clips, delta)?,
        EditCommand::AudioGain { clips, mode } => seq.audio_gain(&clips, &mode)?,
        EditCommand::SetAudioType { clips, kind, at } => seq.set_audio_type(&clips, kind, at)?,
        EditCommand::ClearAudioType { clips, at } => seq.clear_audio_type(&clips, at)?,
        EditCommand::SetEssential { clips, setting, at } => seq.set_essential(&clips, &setting, at)?,
        EditCommand::ApplySoundPreset { clips, preset, at } => seq.apply_sound_preset(&clips, &preset, at)?,
        EditCommand::NameSoundPreset { clips, kind, name } => seq.name_sound_preset(&clips, kind, &name)?,
        EditCommand::MatchLoudness { matches, at } => seq.match_loudness(&matches, at)?,
        EditCommand::GenerateDucking { keys } => seq.write_ducking(&keys)?,
        EditCommand::RenameClips { clips, name } => seq.rename_clips(&clips, &name)?,
        EditCommand::SetClipChannels { clips, channels } => seq.set_clip_channels(&clips, &channels)?,
        EditCommand::SetStripValue { strip, lane, value, at } => seq.set_strip_value(strip, lane, value, at)?,
        EditCommand::SetAutomation { strip, mode } => seq.set_automation(strip, mode)?,
        EditCommand::AddSubmix { channels } => {
            seq.add_submix(channels, ids);
        }
        EditCommand::DeleteSubmix { track } => seq.delete_submix(track)?,
        EditCommand::SetOutput { track, output } => seq.set_output(track, output)?,
        EditCommand::NormalizeMix { gain } => seq.shift_mix(gain)?,
        EditCommand::AddTrackKeyframe { strip, lane, at, value } => seq.add_lane_key(strip, lane, at, value)?,
        EditCommand::MoveTrackKeyframe {
            strip,
            lane,
            at,
            to,
            value,
        } => seq.move_lane_key(strip, lane, at, to, value)?,
        EditCommand::DeleteTrackKeyframe { strip, lane, at } => seq.delete_lane_key(strip, lane, at)?,
        EditCommand::DeleteKeyframe { key } => seq.delete_keyframe(key)?,
        EditCommand::DeleteKeyframes { keys } => seq.delete_keyframes(&keys)?,
        EditCommand::PasteKeyframes { clips, keys, at } => seq.paste_keyframes(&clips, &keys, at)?,
        EditCommand::ToggleRemap { clip, at } => seq.toggle_remap(clip, at, &lengths)?,
        EditCommand::ToggleRemapKey { clip, at } => seq.toggle_remap_key(clip, at, &lengths)?,
        EditCommand::SetRemapSpeed { clip, segment, speed } => seq.set_remap_speed(clip, segment, speed, &lengths)?,
        EditCommand::SetRemapRamp { clip, at, ramp } => seq.set_remap_ramp(clip, at, ramp, &lengths)?,
        EditCommand::MoveRemapKey { clip, key, to } => seq.move_remap_key(clip, key, to, &lengths)?,
        EditCommand::SetRemapKey { clip, key, change } => seq.set_remap_key(clip, key, change, &lengths)?,
        EditCommand::MoveKeyframes { keys, delta } => seq.move_keyframes(&keys, delta)?,
        EditCommand::SetInterpolation { keys, interp } => seq.set_interpolation(&keys, interp)?,
        EditCommand::SetKeyframe { key, change } => seq.set_keyframe(key, change)?,
        EditCommand::UpgradeToSourceGraphic { clip } => {
            let (_, c) = seq.clip(clip).ok_or(EditError::ClipNotFound(clip))?;
            let graphic = c.graphic.as_ref().ok_or(EditError::NoGraphic)?;
            if source_graphics.iter().any(|s| s.id == c.asset) {
                return Err(EditError::AlreadySourceGraphic);
            }
            let mut master = (**graphic).clone();
            master.placement = None;
            let id = AssetId(ids.fresh());
            source_graphics.push(crate::graphic::SourceGraphic {
                id,
                name: master.clip_name(),
                rate: seq.frame_rate(),
                graphic: master,
            });
            seq.fx_target(clip)?.asset = id;
        }
        EditCommand::UpgradeCaptions { captions } => {
            let placed = seq.upgrade_captions(&captions, ids)?;
            effect.select = placed.last().map(|c| vec![*c]);
        }
        EditCommand::SetResponsiveTime { clip, intro, outro } => seq.set_responsive_time(clip, intro, outro)?,
        EditCommand::SetFx {
            clip,
            index,
            values,
            at,
            ..
        } => seq.set_fx(clip, index, &values, at)?,
        EditCommand::ToggleFxAnimation { clip, index, param, at } => seq.toggle_fx_animation(clip, index, param, at)?,
        EditCommand::ToggleFxKeyframe { clip, index, param, at } => seq.toggle_fx_keyframe(clip, index, param, at)?,
        EditCommand::SetFxExtra {
            clip,
            index,
            param,
            extra,
        } => seq.set_fx_extra(clip, index, param, extra)?,
        EditCommand::ToggleFx { clip, index } => seq.toggle_fx(clip, index)?,
        EditCommand::RemoveFx { clip, index } => seq.remove_fx(clip, index)?,
        EditCommand::Mask { clip, owner, edit, at } => seq.edit_mask(clip, owner, edit, at)?,
        EditCommand::ToggleKeyframe { clip, property, at } => seq.toggle_keyframe(clip, property, at)?,
        EditCommand::SetSpeed {
            clips,
            speed,
            reverse,
            maintain_pitch,
            ripple,
            duration,
        } => seq.set_speed(&clips, speed, reverse, maintain_pitch, ripple, duration, &lengths)?,
        EditCommand::RateStretch {
            clip,
            edge,
            delta,
            linked,
        } => seq.rate_stretch(clip, edge, delta, linked, &lengths)?,
        EditCommand::Remix { clip, remix } => seq.remix(clip, remix)?,
        EditCommand::AddFrameHold { clips, at } => {
            effect.select = Some(seq.add_frame_hold(&clips, at, ids)?);
        }
        EditCommand::FrameHoldOptions { clips, hold } => {
            let source = |id: AssetId| {
                assets
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| (a.info.frame_rate, a.info.duration()))
            };
            seq.frame_hold_options(&clips, hold, &source)?;
        }
        EditCommand::InsertFrameHoldSegment { clip, at } => {
            effect.select = Some(vec![seq.insert_frame_hold_segment(clip, at, ids)?]);
        }
        EditCommand::FitFrame { clips, at, fill } => {
            let output = seq.output();
            let mut changed = 0;
            for id in clips {
                let Some((track, clip)) = seq.clip(id) else {
                    return Err(EditError::ClipNotFound(id));
                };
                let video = assets
                    .iter()
                    .find(|a| a.id == clip.asset)
                    .and_then(|a| a.info.video.as_ref());
                let (Some(video), TrackKind::Video) = (video, track.kind) else {
                    continue;
                };
                let scale = if fill {
                    fill_scale((video.width, video.height), (output.width, output.height))
                } else {
                    Effects::default().scale
                };
                let effects = Effects {
                    scale,
                    position: None,
                    scale_to_frame: true,
                    ..clip.effects_at(at, output.frame_rate)
                };
                match seq.set_effects(id, effects, at) {
                    Ok(()) => changed += 1,
                    Err(EditError::Unchanged) => {}
                    Err(e) => return Err(e),
                }
            }
            if changed == 0 {
                return Err(EditError::Unchanged);
            }
        }
        EditCommand::FieldOptions { clips, options } => {
            let mut changed = 0;
            for id in clips {
                let (track, _) = seq.clip(id).ok_or(EditError::ClipNotFound(id))?;
                if track.kind != TrackKind::Video {
                    continue;
                }
                let clip = seq.clip_mut(id).expect("found above");
                if clip.effects.field != options {
                    clip.effects.field = options;
                    changed += 1;
                }
            }
            if changed == 0 {
                return Err(EditError::Unchanged);
            }
        }
        EditCommand::TimeInterpolation { clips, mode } => {
            let mut changed = 0;
            for id in clips {
                let (track, clip) = seq.clip(id).ok_or(EditError::ClipNotFound(id))?;
                // 동영상만(스틸·그래픽·합성 항목·중첩 시퀀스는 사이 장이 없다).
                let movie = assets
                    .iter()
                    .any(|a| a.id == clip.asset && a.info.kind == MediaKind::Movie && a.info.synthetic.is_none());
                if track.kind != TrackKind::Video || !movie {
                    continue;
                }
                let clip = seq.clip_mut(id).expect("found above");
                if clip.effects.interpolation != mode {
                    clip.effects.interpolation = mode;
                    changed += 1;
                }
            }
            if changed == 0 {
                return Err(EditError::Unchanged);
            }
        }
        EditCommand::ScaleToFrame { clips, on } => {
            let rate = seq.frame_rate();
            let mut changed = 0;
            for id in clips {
                let Some((track, clip)) = seq.clip(id) else {
                    return Err(EditError::ClipNotFound(id));
                };
                let video = assets.iter().any(|a| a.id == clip.asset && a.info.video.is_some());
                if track.kind != TrackKind::Video || !video {
                    continue;
                }
                // 키프레임이 있는 속성은 그 자리의 값 그대로라 바뀌지 않는다.
                let effects = Effects {
                    scale_to_frame: on,
                    ..clip.effects_at(clip.start, rate)
                };
                match seq.set_effects(id, effects, clip.start) {
                    Ok(()) => changed += 1,
                    Err(EditError::Unchanged) => {}
                    Err(e) => return Err(e),
                }
            }
            if changed == 0 {
                return Err(EditError::Unchanged);
            }
        }
        EditCommand::SequenceSettings {
            name,
            width,
            height,
            sample_rate,
            scale_motion,
            sdr,
        } => seq.set_settings(&name, (width, height), sample_rate, scale_motion, sdr)?,
        EditCommand::SetTransitionKind { transitions, kind } => seq.set_transition_kind(&transitions, kind)?,
        EditCommand::CloseGaps => {
            let (start, end) = seq.marked_range();
            effect.removed = seq.close_gaps(start, end)?;
        }
        EditCommand::Insert {
            asset,
            source_in,
            frames,
            at,
        }
        | EditCommand::Overwrite {
            asset,
            source_in,
            frames,
            at,
        } => {
            let insert = matches!(command, EditCommand::Insert { .. });
            let source = source_range(assets, seq, asset, source_in, frames)?;
            let placed = if insert {
                pushed = Some((at.0, frames));
                seq.insert(&source, at, ids)?
            } else {
                seq.overwrite(&source, at, ids)?
            };
            // 재생 헤드는 놓은 클립 끝으로 가고, 놓은 클립이 선택된다(FilmCraft와 같다).
            effect.playhead = Some(SeqFrame(at.0 + frames));
            effect.select = Some(placed);
        }
        EditCommand::AutomateToSequence {
            items,
            at,
            still_frames,
            options,
        } => {
            let rate = seq.frame_rate();
            let mut sources = Vec::new();
            for item in items.iter().filter(|i| **i != seq.id) {
                let Some(found) = assets.iter().find(|a| a.id == *item) else {
                    continue;
                };
                if found.info.kind == MediaKind::Graphic {
                    continue;
                }
                // 소스 모니터와 같은 구간: 표시(없으면 전체), 끝 표시 프레임까지.
                let marks = doc_marks.get(item).copied().unwrap_or_default();
                let monitor = found.info.monitor_rate(rate);
                let start = marks.mark_in.unwrap_or(Tick(0));
                let end = marks
                    .mark_out
                    .map_or(monitor.frame_to_tick(found.placement_frames(monitor).max(1)), |o| {
                        monitor.frame_to_tick(monitor.tick_to_frame(o) + 1)
                    });
                let frames = match still_frames {
                    Some(n) if found.info.kind == MediaKind::Still => n.max(1),
                    _ => rate.tick_to_frame(Tick(end.0 - start.0)).max(1),
                };
                let start = Tick(start.0 + found.source_offset().0);
                sources.push(source_range(assets, seq, *item, start, frames)?);
            }
            let (placed, span) = seq.automate(&sources, at, &options, ids)?;
            pushed = span.map(|(at, len)| (at.0, len));
            effect.select = Some(placed);
        }
        EditCommand::PlaceSplit {
            asset,
            source_in,
            frames,
            at,
            audio_in,
            audio_frames,
            audio_at,
            insert,
        } => {
            let source = source_range(assets, seq, asset, source_in, frames)?;
            let (placed, span) = seq.place_split(&source, at, (audio_in, audio_frames, audio_at), insert, ids)?;
            if insert {
                pushed = Some((span.0.0, span.1.0 - span.0.0));
            }
            effect.playhead = Some(span.1);
            effect.select = Some(placed);
        }
        EditCommand::Place {
            asset,
            source_in,
            frames,
            at,
            video,
            audio,
            insert,
        } => {
            let source = source_range(assets, seq, asset, source_in, frames)?;
            // 새 트랙은 원본에 그 종류가 있을 때만 만든다.
            let mut resolve = |dest: Option<PlaceTrack>, kind: TrackKind, has: bool| match dest.filter(|_| has) {
                Some(PlaceTrack::Track(track)) => Some(track),
                Some(PlaceTrack::New) => Some(seq.add_track(kind, ids)),
                None => None,
            };
            let video = resolve(video, TrackKind::Video, source.info.video.is_some());
            let audio = resolve(audio, TrackKind::Audio, source.info.audio.is_some());
            // 놓은 클립이 선택되고 재생 헤드는 그대로다(FilmCraft와 같다).
            effect.select = Some(seq.place(&source, at, (video, audio), insert, true, ids)?);
            if insert {
                pushed = Some((at.0, frames));
            }
        }
        EditCommand::RecordVoiceOver { track, at, .. } => {
            let asset = recorded.expect("added above");
            let frames = assets
                .iter()
                .find(|a| a.id == asset)
                .map_or(0, |a| a.info.placement_frames(seq.frame_rate()));
            let source = source_range(assets, seq, asset, Tick(0), frames)?;
            // FilmCraft처럼 그 트랙의 자리를 덮어쓴다(앞뒤 클립과 겹쳐도 전환은 만들지 않는다).
            effect.select = Some(seq.place(&source, at, (None, Some(track)), false, false, ids)?);
        }
        EditCommand::Lift { start, end } => seq.lift(start, end, ids)?,
        EditCommand::Extract { start, end } => {
            effect.removed.push(seq.extract(start, end, ids)?);
            // 표시는 지우고 재생 헤드는 구간 시작으로 간다(FilmCraft와 같다).
            seq.marks = Marks::default();
            seq.split = crate::SplitMarks::default();
            effect.playhead = Some(start);
        }
        EditCommand::AddTracks {
            video,
            video_after,
            audio,
            audio_after,
            audio_channels,
        } => {
            if video + audio == 0 {
                return Err(EditError::NoTracks);
            }
            seq.insert_tracks(TrackKind::Video, video, video_after, ids);
            for id in seq.insert_tracks(TrackKind::Audio, audio, audio_after, ids) {
                seq.track_mut(id).expect("just made").channels = audio_channels;
            }
        }
        EditCommand::DeleteTracks { tracks } => {
            seq.delete_tracks(&tracks)?;
        }
        EditCommand::SequenceMarks(marks) => {
            let old = seq.marks;
            seq.split.follow(old, marks);
            seq.marks = marks;
        }
        EditCommand::SequenceSplit(split) => seq.split = split,
        EditCommand::SourceMarks { asset, marks } => {
            if !assets.iter().any(|a| a.id == asset) {
                return Err(EditError::UnknownAsset(asset));
            }
            if let Some(split) = source_splits.get_mut(&asset) {
                split.follow(doc_marks.get(&asset).copied().unwrap_or_default(), marks);
                if split.is_empty() {
                    source_splits.remove(&asset);
                }
            }
            if marks.is_empty() {
                doc_marks.remove(&asset);
            } else {
                doc_marks.insert(asset, marks);
            }
        }
        EditCommand::SourceSplit { asset, split } => {
            if !assets.iter().any(|a| a.id == asset) {
                return Err(EditError::UnknownAsset(asset));
            }
            if split.is_empty() {
                source_splits.remove(&asset);
            } else {
                source_splits.insert(asset, split);
            }
        }
        EditCommand::Move {
            clips,
            delta,
            video_tracks,
            audio_tracks,
            insert,
            copy,
        } => {
            let placed = seq.move_clips(&clips, delta, video_tracks, audio_tracks, insert, copy, ids)?;
            effect.select = Some(placed);
        }
        EditCommand::Trim {
            clip,
            edge,
            delta,
            ripple,
            linked,
        } => {
            let before = seq.clip(clip).map(|(_, c)| (c.start.0, c.end().0));
            seq.trim(clip, edge, delta, ripple, linked, &lengths)?;
            // 리플 다듬기가 민 자리(FilmCraft `timeline.trim`과 같다).
            if ripple && let Some((start, end)) = before {
                pushed = Some(match edge {
                    Edge::In if delta > 0 => (start + delta, -delta),
                    Edge::In => (start, -delta),
                    Edge::Out => (end, delta),
                });
            }
        }
        EditCommand::Roll { clip, delta } => seq.roll(clip, delta, &lengths)?,
        EditCommand::Slip { clip, delta } => seq.slip(clip, delta, &lengths)?,
        EditCommand::Slide { clip, delta } => seq.slide(clip, delta, &lengths)?,
        EditCommand::Link { clips } => seq.link(&clips, ids)?,
        EditCommand::Unlink { clips } => {
            seq.unlink(&clips)?;
            // 선택을 풀어, 다음에 누르는 클립(영상이나 소리) 하나만 골라 따로 끌 수 있게 한다.
            effect.clear_selection = true;
        }
        // 자막 트랙은 잠금·눈·동기화 잠금만 있다.
        EditCommand::Track { track, change } if seq.caption_track_mut(track).is_some() => {
            let t = seq.caption_track_mut(track).expect("found above");
            match change {
                TrackChange::Lock(on) => t.locked = on,
                TrackChange::Enable(on) => t.visible = on,
                TrackChange::SyncLock(on) => t.sync_lock = on,
                _ => return Err(EditError::NoSuchTrack),
            }
        }
        EditCommand::Track { track, change } => {
            let t = seq.track_mut(track).ok_or(EditError::NoSuchTrack)?;
            match change {
                TrackChange::Lock(on) => t.locked = on,
                TrackChange::Enable(on) => t.enabled = on,
                TrackChange::Mute(on) => t.muted = on,
                TrackChange::Solo(on) => t.solo = on,
                TrackChange::SyncLock(on) => t.sync_lock = on,
                TrackChange::Channels(c) if t.kind == TrackKind::Audio => t.channels = c,
                TrackChange::RecordArm(on) if t.kind == TrackKind::Audio => t.record_arm = on,
                TrackChange::Channels(_) | TrackChange::RecordArm(_) => return Err(EditError::NoSuchTrack),
                TrackChange::Target(_) | TrackChange::Patch(_) => {
                    unreachable!("handled by Project::apply without history")
                }
            }
        }
    }
    // 마커 ▸ 시퀀스 마커 리플: 리플 삭제·빈 구간 닫기·구간 삭제(간격 닫기)가 당긴 구간(뒤 구간부터)과 삽입·리플
    // 다듬기가 민 자리를 따라 마커를 옮긴다.
    if marker_ripple {
        for r in &effect.removed {
            crate::marker::ripple_markers(&mut seq.markers, r.start.0 + r.len, -r.len);
        }
        if let Some((from, shift)) = pushed {
            crate::marker::ripple_markers(&mut seq.markers, from, shift);
        }
    }
    // 전환은 클립을 따라간다(지워진 클립의 전환은 사라진다).
    seq.settle_transitions();
    // 시퀀스가 자기 자신을 (다른 시퀀스를 거쳐서라도) 품을 수는 없다.
    if crate::nest::contains(sequences, active, active) {
        return Err(EditError::NestsItself);
    }
    sync_source_graphics(sequences, source_graphics, edited.map(|c| (index, c)));
    Ok(effect)
}

/// 번호를 받은 새 초록 점 주석 마커.
fn new_marker(at: SeqFrame, ids: &mut Ids) -> Marker {
    Marker {
        id: MarkerId(ids.fresh()),
        ..Marker::new(at)
    }
}

/// 하위 클립으로 만들 수 있는 항목(동영상·소리 파일)과 구간(파일 안, 끝이 시작 뒤)인지.
fn check_subclip(asset: &MediaAsset, subclip: &crate::Subclip) -> Result<(), EditError> {
    if !matches!(asset.info.kind, MediaKind::Movie | MediaKind::AudioOnly) || asset.info.synthetic.is_some() {
        return Err(EditError::BadSubclip);
    }
    if subclip.end <= subclip.start {
        return Err(EditError::EmptyRange);
    }
    if subclip.start.0 < 0 || subclip.end > asset.info.duration() {
        return Err(EditError::SourceRange(asset.id));
    }
    Ok(())
}

/// 보는 시퀀스(없으면 첫 시퀀스)의 프레임 레이트. 시퀀스가 없으면 30fps.
fn active_rate(active: Option<AssetId>, sequences: &[Arc<Sequence>]) -> FrameRate {
    active
        .and_then(|id| sequences.iter().find(|s| s.id == id))
        .or(sequences.first())
        .map_or(FrameRate::new(30, 1).expect("valid"), |s| s.frame_rate())
}

/// 주인의 마커를 고치거나(`change`) 지운다. 원본이 시퀀스면 그 시퀀스 마커를 고치고, 바꿀 시간(틱)은 그 시퀀스의
/// 프레임으로 바꾼다. 소스 마커는 원본 안(`[0, 길이)`)에 있어야 한다.
fn owned_markers(
    assets: &[MediaAsset],
    sequences: &mut [Arc<Sequence>],
    source_markers: &mut BTreeMap<AssetId, Vec<Marker<Tick>>>,
    owner: MarkerOwner,
    chosen: &[MarkerId],
    change: Option<&MarkerChange>,
) -> Result<(), EditError> {
    let (id, source) = match owner {
        MarkerOwner::Sequence(id) => (id, false),
        MarkerOwner::Source(id) => (id, true),
    };
    if let Some(slot) = sequences.iter_mut().find(|s| s.id == id) {
        let (rate, duration) = (slot.frame_rate(), slot.duration());
        let change = change.map(|c| {
            let mut c = c.clone();
            if source {
                c.at = c.at.map(|t| rate.tick_to_frame(Tick(t)));
                c.len = c.len.map(|t| rate.tick_to_frame(Tick(t)));
            }
            c
        });
        let list = &mut Arc::make_mut(slot).markers;
        return match change {
            Some(c) => crate::marker::edit(list, chosen, &c, source.then_some(duration)),
            None => crate::marker::delete(list, chosen),
        };
    }
    if !source {
        return Err(EditError::NoSequence);
    }
    let asset = assets
        .iter()
        .find(|a| a.id == id && a.info.kind != MediaKind::Graphic)
        .ok_or(EditError::UnknownAsset(id))?;
    let list = source_markers.entry(id).or_default();
    let done = match change {
        Some(c) => crate::marker::edit(list, chosen, c, Some(asset.marker_length().0)),
        None => crate::marker::delete(list, chosen),
    };
    if list.is_empty() {
        source_markers.remove(&id);
    }
    done
}

/// 소스 마커를 더한다: 원본 시각 `at`(원본 안)에 초록 점 주석 마커. 시퀀스면 그 시퀀스의 프레임에 시퀀스 마커로.
fn add_source_marker(
    assets: &[MediaAsset],
    sequences: &mut [Arc<Sequence>],
    source_markers: &mut BTreeMap<AssetId, Vec<Marker<Tick>>>,
    ids: &mut Ids,
    asset: AssetId,
    at: Tick,
) -> Result<(), EditError> {
    if let Some(slot) = sequences.iter_mut().find(|s| s.id == asset) {
        let frame = slot.frame_rate().tick_to_frame(at);
        if at.0 < 0 || frame >= slot.duration() {
            return Err(EditError::BadMarker);
        }
        Arc::make_mut(slot).add_marker(new_marker(SeqFrame(frame), ids));
        return Ok(());
    }
    let found = assets
        .iter()
        .find(|a| a.id == asset && a.info.kind != MediaKind::Graphic)
        .ok_or(EditError::UnknownAsset(asset))?;
    if at.0 < 0 || at >= found.marker_length() {
        return Err(EditError::BadMarker);
    }
    let list = source_markers.entry(asset).or_default();
    list.push(Marker {
        id: MarkerId(ids.fresh()),
        ..Marker::new(at)
    });
    list.sort_by_key(|m| m.at);
    Ok(())
}

/// 소스 마커를 지운다: `at`에 있는 것, `None`이면 모두. 지운 것이 없으면 [`EditError::NoMarker`].
fn clear_source_markers(
    assets: &[MediaAsset],
    sequences: &mut [Arc<Sequence>],
    source_markers: &mut BTreeMap<AssetId, Vec<Marker<Tick>>>,
    asset: AssetId,
    at: Option<Tick>,
) -> Result<(), EditError> {
    if let Some(slot) = sequences.iter_mut().find(|s| s.id == asset) {
        let frame = at.map(|t| SeqFrame(slot.frame_rate().tick_to_frame(t)));
        let kept = |m: &Marker| frame.is_some_and(|f| m.at != f);
        if slot.markers.iter().all(kept) {
            return Err(EditError::NoMarker);
        }
        Arc::make_mut(slot).markers.retain(kept);
        return Ok(());
    }
    if !assets.iter().any(|a| a.id == asset) {
        return Err(EditError::UnknownAsset(asset));
    }
    let list = source_markers.get_mut(&asset).ok_or(EditError::NoMarker)?;
    let before = list.len();
    list.retain(|m| at.is_some_and(|t| m.at != t));
    if list.len() == before {
        return Err(EditError::NoMarker);
    }
    if list.is_empty() {
        source_markers.remove(&asset);
    }
    Ok(())
}

/// 소스 그래픽 맞추기: 고친 클립(`edited`, 시퀀스 자리와 클립)이 소스 그래픽의 것이면 그 그래픽이 원본이 되고,
/// 모든 시퀀스에서 소스 그래픽을 쓰는 클립은 원본과 같아진다(새로 놓은 클립은 원본을 받는다).
fn sync_source_graphics(
    sequences: &mut [Arc<Sequence>],
    masters: &mut [crate::graphic::SourceGraphic],
    edited: Option<(usize, ClipId)>,
) {
    if masters.is_empty() {
        return;
    }
    if let Some((index, clip)) = edited
        && let Some((_, c)) = sequences[index].clip(clip)
        && let Some(g) = &c.graphic
        && let Some(master) = masters.iter_mut().find(|m| m.id == c.asset)
    {
        master.graphic = crate::graphic::Graphic {
            placement: None,
            ..(**g).clone()
        };
    }
    let stale = |c: &crate::timeline::Clip| {
        masters
            .iter()
            .find(|m| m.id == c.asset)
            .filter(|m| c.graphic.as_deref() != Some(&m.graphic))
    };
    for seq in sequences.iter_mut() {
        if !seq.clips().any(|c| stale(c).is_some()) {
            continue;
        }
        let seq = Arc::make_mut(seq);
        for track in &mut seq.video {
            for c in &mut track.clips {
                if let Some(m) = stale(c) {
                    c.graphic = Some(Arc::new(m.graphic.clone()));
                }
            }
        }
    }
}

/// `[start, start + len)`이 리플 삭제된 뒤의 재생 헤드 위치.
/// 지워진 구간 안에 있었으면 이음매로, 그 뒤에 있었으면 같은 내용을 따라 앞으로 옮긴다.
pub fn playhead_after_removal(playhead: SeqFrame, start: SeqFrame, len: i64) -> SeqFrame {
    if playhead.0 < start.0 {
        playhead
    } else if playhead.0 < start.0 + len {
        start
    } else {
        SeqFrame(playhead.0 - len)
    }
}
