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
use crate::multicam::MAX_CAMERAS;
use crate::render::{RenderError, RenderPlan};
use crate::synthetic::{SYNTHETIC_DEFAULT_SECONDS, Synthetic, SyntheticItem};
use crate::time::{FrameRate, SeqFrame, Tick};
use crate::timeline::{
    AutomationMode, Ids, Lane, Marks, OutputSettings, Sequence, Strip, TrackChannels, TrackKind, TransitionKind,
};
use crate::transition::Align;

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
                self.placed.insert(item, bin);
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
    /// 프레임 고정 추가: 재생 헤드 `at`의 영상 클립들을 나누고 뒤쪽을 그 한 장으로 멈춘다.
    AddFrameHold {
        clips: Vec<ClipId>,
        at: SeqFrame,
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
    /// 시퀀스 설정: 이름, 프레임 크기, 오디오 샘플 레이트. `scale_motion`이면 프레임 크기를 바꿀 때 위치를 새
    /// 화면에 맞춰 옮긴다.
    SequenceSettings {
        name: String,
        width: u32,
        height: u32,
        sample_rate: u32,
        scale_motion: bool,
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
    /// 파일 ▸ 새로 만들기 ▸ 빈: 프로젝트 패널이 보는 빈 안에 "새 빈"을 만든다.
    NewBin,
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
    /// 클립 ▸ 멀티 카메라 소스 시퀀스 만들기…: 원본들을 `sync`로 시간을 맞춰 새 멀티 카메라 소스 시퀀스에 놓는다.
    /// 이름을 비우면 "<첫 카메라> 멀티캠"이다.
    CreateMulticam {
        items: Vec<AssetId>,
        name: String,
        sync: crate::sync::SyncPoint,
        audio: crate::multicam::MulticamAudio,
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
    /// 클립 ▸ 동기화…: 고른 클립들(연결 묶음마다)을 기준 묶음에 맞춰 옮긴다.
    Synchronize {
        clips: Vec<ClipId>,
        point: crate::sync::SyncPoint,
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
            EditCommand::Import(_) => "가져오기",
            EditCommand::AddEdit { .. } => "편집점 추가",
            EditCommand::AddEditAllTracks { .. } => "모든 트랙에 편집점 추가",
            EditCommand::Razor { .. } => "자르기",
            EditCommand::Clear { .. } | EditCommand::RemoveTransitions { .. } => "지우기",
            EditCommand::ApplyTransition { kind, .. } | EditCommand::PlaceTransition { kind, .. } => {
                match kind.track() {
                    TrackKind::Video => "비디오 전환 적용",
                    TrackKind::Audio => "오디오 전환 적용",
                }
            }
            EditCommand::SetTransitionSpan { .. } => "전환 지속 시간 설정",
            EditCommand::AddCaption { .. } => "자막 추가",
            EditCommand::AddCaptionTrack => "자막 트랙 추가",
            EditCommand::SetCaptionText { .. } => "자막 텍스트 편집",
            EditCommand::MoveCaptions { .. } => "자막 이동",
            EditCommand::TrimCaption { .. } => "자막 다듬기",
            EditCommand::DeleteCaptions { .. } => "자막 삭제",
            EditCommand::ImportCaptions { .. } => "자막 가져오기",
            EditCommand::SetEffects { edit, .. } => edit.label(),
            EditCommand::ToggleAnimation { .. } | EditCommand::ToggleFxAnimation { .. } => "애니메이션 전환",
            EditCommand::ToggleKeyframe { .. } | EditCommand::ToggleFxKeyframe { .. } => "키프레임 추가/제거",
            EditCommand::SequenceSettings { .. } => "시퀀스 설정",
            EditCommand::SetSpeed { .. } => "속도/지속 시간",
            EditCommand::AddFrameHold { .. } => "프레임 고정 추가",
            EditCommand::InsertFrameHoldSegment { .. } => "프레임 고정 세그먼트 삽입",
            EditCommand::FitFrame { fill: false, .. } => "프레임에 맞춤",
            EditCommand::FitFrame { fill: true, .. } => "프레임 채우기",
            EditCommand::SetTransitionKind { kind, .. } => match kind {
                TransitionKind::CrossDissolve => "교차 디졸브 적용",
                TransitionKind::DipToBlack => "검정으로 물들이기 적용",
                TransitionKind::ConstantPower => "일정 파워 적용",
                TransitionKind::ConstantGain => "일정 게인 적용",
                TransitionKind::ExponentialFade => "지수 페이드 적용",
            },
            EditCommand::RippleDelete { .. } | EditCommand::CloseGap { .. } => "리플 삭제",
            EditCommand::CloseGaps => "빈 구간 제거",
            EditCommand::Insert { .. } => "삽입",
            EditCommand::Overwrite { .. } => "덮어쓰기",
            EditCommand::Cut { .. } => "잘라내기",
            EditCommand::Enable { .. } => "사용",
            EditCommand::AddMarker { .. } => "마커 추가",
            EditCommand::ClearMarker { .. } => "선택한 마커 지우기",
            EditCommand::ClearMarkers => "마커 지우기",
            EditCommand::AddRangeMarker { .. } => "범위 마커 추가",
            EditCommand::AddChapterMarker { .. } => "챕터 마커 추가",
            EditCommand::AddFlashCueMarker { .. } => "플래시 큐 마커 추가",
            EditCommand::EditMarkers { .. } => "마커 편집",
            EditCommand::DeleteMarkers { .. } => "마커 삭제",
            EditCommand::AddSourceMarker { .. } => "소스 마커 추가",
            EditCommand::ClearSourceMarkers { .. } => "소스 마커 지우기",
            EditCommand::Paste { insert: false, .. } => "붙여넣기",
            EditCommand::Paste { insert: true, .. } => "삽입 붙여넣기",
            EditCommand::Place { .. } => "클립 놓기",
            EditCommand::Lift { .. } => "구간 삭제 (간격 유지)",
            EditCommand::Extract { .. } => "구간 삭제 (간격 닫기)",
            EditCommand::Move { copy: false, .. } => "클립 이동",
            EditCommand::Move { copy: true, .. } => "클립 복사",
            EditCommand::Trim { ripple: false, .. } => "다듬기",
            EditCommand::Trim { ripple: true, .. } => "리플 편집",
            EditCommand::Roll { .. } => "롤링 편집",
            EditCommand::Slip { .. } => "밀어넣기",
            EditCommand::Slide { .. } => "슬라이드",
            EditCommand::SequenceMarks(_) | EditCommand::SourceMarks { .. } => "표시",
            EditCommand::ApplyFx { .. } => "효과 적용",
            EditCommand::NewGraphic { .. } => "새 그래픽",
            EditCommand::SetCaptionStyle { .. } => "자막 스타일",
            EditCommand::AddGraphicLayer { .. } => "그래픽 레이어 추가",
            EditCommand::SetGraphicLayers { edit, .. } => edit.label(),
            EditCommand::RemoveGraphicLayer { .. } => "그래픽 레이어 삭제",
            EditCommand::MoveGraphicLayer { .. } => "그래픽 레이어 배치",
            EditCommand::ResetGraphicDuration { .. } => "지속 시간 재설정",
            EditCommand::SetRoll { .. } => "롤/크롤 옵션",
            EditCommand::UpgradeCaptions { .. } => "자막을 그래픽으로 변환",
            EditCommand::ApplyTemplate { .. } => "그래픽 템플릿 적용",
            EditCommand::UpgradeToSourceGraphic { .. } => "소스 그래픽으로 변환",
            EditCommand::AdjustClipVolume { delta, .. } if *delta > 0 => "클립 볼륨 높이기",
            EditCommand::AdjustClipVolume { .. } => "클립 볼륨 낮추기",
            EditCommand::AudioGain { .. } => "오디오 게인",
            EditCommand::ExtractAudio(_) => "오디오 추출",
            EditCommand::RenameClips { .. } => "이름 바꾸기",
            EditCommand::SetChannelMap { .. } | EditCommand::SetClipChannels { .. } => "오디오 채널 수정",
            EditCommand::BreakoutToMono { .. } => "모노로 분리",
            EditCommand::SetStripValue { .. } => "트랙 믹서 조정",
            EditCommand::SetAutomation { .. } => "트랙 믹서 설정",
            EditCommand::AddTrackKeyframe { .. } => "트랙 키프레임 추가",
            EditCommand::MoveTrackKeyframe { .. } => "트랙 키프레임 이동",
            EditCommand::DeleteTrackKeyframe { .. } => "트랙 키프레임 삭제",
            EditCommand::DeleteKeyframe { .. } | EditCommand::DeleteKeyframes { .. } => "키프레임 지우기",
            EditCommand::PasteKeyframes { .. } => "키프레임 붙여넣기",
            EditCommand::ToggleRemap { .. } => "시간 다시 매기기",
            EditCommand::ToggleRemapKey { .. } => "키프레임 추가/제거",
            EditCommand::SetRemapSpeed { .. } => "시간 다시 매기기 속도",
            EditCommand::SetRemapRamp { .. } => "속도 전환",
            EditCommand::MoveKeyframes { .. } => "키프레임 이동",
            EditCommand::SetInterpolation { .. } => "키프레임 보간",
            EditCommand::SetKeyframe { .. } => "키프레임 편집",
            EditCommand::ReplaceFonts { .. } => "글꼴 바꾸기",
            EditCommand::SetResponsiveTime { .. } => "반응형 디자인 - 시간",
            EditCommand::SetFx { reset: false, .. } | EditCommand::SetFxExtra { .. } => "효과 매개변수 변경",
            EditCommand::SetFx { reset: true, .. } => "효과 재설정",
            EditCommand::ToggleFx { .. } => "효과 켜기/끄기",
            EditCommand::RemoveFx { .. } => "효과 제거",
            EditCommand::Mask { edit, .. } => edit.label(),
            EditCommand::NewSequence { .. } => "새 시퀀스",
            EditCommand::Nest { .. } => "중첩",
            EditCommand::RenameItem { .. } => "이름 바꾸기",
            EditCommand::DuplicateItems { .. } => "복제",
            EditCommand::ClearItems { .. } => "지우기",
            EditCommand::NewBin => "새 빈",
            EditCommand::NewSynthetic { kind, .. } => match kind {
                crate::synthetic::Synthetic::Adjustment => "새 조정 레이어",
                crate::synthetic::Synthetic::ColorMatte { .. } => "새 색상 매트",
                crate::synthetic::Synthetic::BlackVideo => "새 블랙 비디오",
                crate::synthetic::Synthetic::TransparentVideo => "새 투명 비디오",
                crate::synthetic::Synthetic::BarsAndTone => "새 컬러 바 및 톤",
                crate::synthetic::Synthetic::CountingLeader => "새 범용 카운트다운 리더",
            },
            EditCommand::SetMatteColor { .. } => "색상 매트 색상",
            EditCommand::MoveToBin { .. } => "빈으로 이동",
            EditCommand::MakeSubsequence { .. } => "하위 시퀀스 만들기",
            EditCommand::CreateMulticam { .. } => "멀티 카메라 소스 시퀀스 만들기",
            EditCommand::SwitchCamera { .. } => "카메라 바꾸기",
            EditCommand::CutToCamera { .. } => "카메라로 자르기",
            EditCommand::RecordCameras { .. } => "멀티 카메라 녹화",
            EditCommand::ToggleMulticam { .. } => "멀티 카메라 사용",
            EditCommand::FlattenMulticam { .. } => "멀티카메라 클립 펼치기",
            EditCommand::EditCameras { .. } => "카메라 편집",
            EditCommand::Synchronize { .. } => "동기화",
            EditCommand::SetAudioType { kind, .. } => kind.assign_label(),
            EditCommand::ClearAudioType { .. } => "오디오 유형 지우기",
            EditCommand::SetEssential { .. } => "기본 사운드",
            EditCommand::ApplySoundPreset { .. } => "사운드 사전 설정 적용",
            EditCommand::NameSoundPreset { .. } => "사운드 사전 설정 저장",
            EditCommand::MatchLoudness { .. } => "라우드니스 자동 일치",
            EditCommand::GenerateDucking { .. } => "더킹 키프레임 생성",
            EditCommand::AddTracks { .. } => "트랙 추가",
            EditCommand::DeleteTracks { .. } => "트랙 삭제",
            EditCommand::Link { .. } => "연결",
            EditCommand::Unlink { .. } => "연결 해제",
            EditCommand::Track { change, .. } => match change {
                TrackChange::Lock(_) => "트랙 잠금",
                TrackChange::Enable(_) => "트랙 출력",
                TrackChange::Mute(_) => "음소거",
                TrackChange::Solo(_) => "솔로",
                TrackChange::SyncLock(_) => "동기화 잠금",
                TrackChange::Target(_) => "트랙 대상",
                TrackChange::Patch(_) => "소스 패치",
                TrackChange::Channels(_) | TrackChange::RecordArm(_) => "트랙 믹서 설정",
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
        if self.doc.synthetic.is_empty() {
            return std::borrow::Cow::Borrowed(&self.doc.assets);
        }
        let made = self.doc.synthetic.iter().map(SyntheticItem::as_source);
        std::borrow::Cow::Owned(self.doc.assets.iter().cloned().chain(made).collect())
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

    /// 멀티 카메라 보기의 카메라 격자 계획(보는 시퀀스와 같은 시간)과 한 줄의 칸 수. 멀티 카메라 클립이 없으면
    /// `None`.
    pub fn camera_grid(&self, at: SeqFrame) -> Option<(RenderPlan, usize)> {
        let shown = |id: AssetId| Some(self.doc.sequence(id)?.multicam()?.shown());
        let (grid, columns) = self.sequence()?.camera_grid(at, shown)?;
        Some((self.plan_of(&grid).ok()?, columns))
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
        format!("시퀀스 {:02}", self.doc.sequences.len() + 1)
    }

    /// 중첩으로 만들 시퀀스에 붙일 이름: 쓰지 않은 가장 작은 번호의 "중첩 시퀀스 01".
    pub fn next_nested_name(&self) -> String {
        crate::nest::next_name(&self.doc.sequences, "중첩 시퀀스")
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

    /// 원본 파일의 새 위치를 알려 준다(파일을 옮긴 뒤 다시 찾기). 같은 원본이어야 한다:
    /// 종류, 프레임 레이트, 해상도가 같고 시퀀스가 쓰는 구간보다 짧지 않아야 한다.
    /// 되돌리기 기록에는 남지 않지만 바뀐 내용으로 친다.
    pub fn relink(&mut self, asset: AssetId, info: MediaInfo) -> Result<(), RelinkError> {
        let current = self.asset(asset).ok_or(RelinkError::UnknownAsset)?;
        let old = &current.info;
        let size = |i: &MediaInfo| i.video.as_ref().map(|v| (v.width, v.height));
        if old.kind != info.kind || old.frame_rate != info.frame_rate || size(old) != size(&info) {
            return Err(RelinkError::DifferentMedia);
        }
        for seq in &self.doc.sequences {
            let rate = seq.frame_rate();
            let used = seq
                .clips()
                .filter(|c| c.asset == asset)
                .map(|c| c.source_out(rate))
                .max();
            if used.is_some_and(|end| end > info.duration()) {
                return Err(RelinkError::TooShort);
            }
        }
        let slot = self.doc.assets.iter_mut().find(|a| a.id == asset).expect("found above");
        slot.info = info;
        // 바뀐 문서는 모두 새 상태 번호를 받는다(같은 번호는 같은 문서: 자동 저장이 이것으로 바뀜을 안다).
        self.state = self.next_state;
        self.next_state += 1;
        for step in self.past.iter_mut().chain(self.future.iter_mut()) {
            if let Some(a) = step.doc.assets.iter_mut().find(|a| a.id == asset) {
                a.info = slot.info.clone();
                step.state = self.next_state;
                self.next_state += 1;
            }
        }
        // 기록에 없는 변경이므로 저장한 상태와 다르다고 표시한다.
        self.saved_state = u64::MAX;
        Ok(())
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
            let bad_cameras = seq
                .multicam()
                .is_some_and(|m| m.cameras.is_empty() || m.cameras.len() > MAX_CAMERAS)
                || seq
                    .clips()
                    .any(|c| c.multicam.is_some_and(|m| usize::from(m.angle) >= MAX_CAMERAS));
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelinkError {
    UnknownAsset,
    /// 프레임 레이트나 해상도가 다른 영상이다.
    DifferentMedia,
    /// 시퀀스가 쓰는 구간보다 짧다.
    TooShort,
}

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
fn execute(
    doc: &mut Document,
    active: Option<AssetId>,
    command: EditCommand,
    marker_ripple: bool,
) -> Result<Effect, EditError> {
    let Document {
        assets,
        sequences,
        ids,
        source_marks: doc_marks,
        source_graphics,
        source_markers,
        bins,
        placed,
        synthetic,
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
    if let EditCommand::Import(info) = command {
        let asset = AssetId(ids.fresh());
        assets.push(MediaAsset {
            id: asset,
            info,
            name: None,
            channel_map: None,
        });
        let mut effect = Effect::default();
        if sequences.is_empty() {
            let info = &assets.last().expect("just pushed").info;
            let output = first_sequence_output(info);
            let mut seq = Sequence::new(
                "시퀀스 01",
                output,
                info.audio.as_ref().map_or(DEFAULT_SAMPLE_RATE, |a| a.sample_rate),
                ids,
            );
            let source = SourceRange {
                asset,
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
        }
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
                    (2, 0) => "왼쪽".to_string(),
                    (2, 1) => "오른쪽".to_string(),
                    _ => format!("채널 {}", c + 1),
                };
                made.push(MediaAsset {
                    id: AssetId(0),
                    info: asset.info.clone(),
                    name: Some(format!("{} {suffix}", asset.name())),
                    channel_map: Some(ChannelMap {
                        format: AudioChannels::Mono,
                        clips: vec![vec![c]],
                    }),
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
            // 5초를 가장 가까운 프레임 수로(사진과 같다: 29.97fps에서 150프레임).
            None => {
                let (n, d) = (SYNTHETIC_DEFAULT_SECONDS * i64::from(rate.num()), i64::from(rate.den()));
                ((2 * n + d) / (2 * d)).max(1)
            }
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
            seq.name = format!("시퀀스 {:02}", sequences.len() + 1);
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
            sync,
            *audio,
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
        ids,
    };
    match &command {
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
    let lengths = |id: AssetId| assets.iter().find(|a| a.id == id).map(|a| a.info.duration());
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
        | EditCommand::ExtractAudio(_)
        | EditCommand::SetChannelMap { .. }
        | EditCommand::BreakoutToMono { .. }
        | EditCommand::NewSequence { .. }
        | EditCommand::Nest { .. }
        | EditCommand::RenameItem { .. }
        | EditCommand::DuplicateItems { .. }
        | EditCommand::ClearItems { .. }
        | EditCommand::NewBin
        | EditCommand::NewSynthetic { .. }
        | EditCommand::SetMatteColor { .. }
        | EditCommand::MoveToBin { .. }
        | EditCommand::MakeSubsequence { .. }
        | EditCommand::CreateMulticam { .. }
        | EditCommand::EditCameras { .. }
        | EditCommand::ReplaceFonts { .. }
        | EditCommand::EditMarkers { .. }
        | EditCommand::DeleteMarkers { .. }
        | EditCommand::AddSourceMarker { .. }
        | EditCommand::ClearSourceMarkers { .. } => {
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
        EditCommand::Synchronize { clips, point } => {
            let source = |id: AssetId| {
                let asset = assets.iter().find(|a| a.id == id)?;
                let markers = source_markers
                    .get(&id)
                    .map_or_else(Vec::new, |l| l.iter().map(|m| m.at).collect());
                Some((&asset.info, markers))
            };
            seq.synchronize(&clips, &point, source, ids)?;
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
                name: format!("챕터 {n}"),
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
                    format!("큐 포인트 {n}")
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
            effect.select_captions = Some(vec![seq.add_caption(at, NEW_CAPTION_TEXT, ids)?]);
        }
        EditCommand::AddCaptionTrack => {
            seq.add_caption_track(ids);
        }
        EditCommand::SetCaptionText { caption, text } => seq.set_caption_text(caption, &text)?,
        EditCommand::MoveCaptions { captions, delta } => seq.move_captions(&captions, delta)?,
        EditCommand::TrimCaption { caption, edge, delta } => seq.trim_caption(caption, edge, delta)?,
        EditCommand::DeleteCaptions { captions } => seq.delete_captions(&captions)?,
        EditCommand::ImportCaptions { cues } => {
            seq.import_captions(&cues, ids)?;
        }
        EditCommand::SetEffects { clip, effects, at, .. } => seq.set_effects(clip, effects, at)?,
        EditCommand::ToggleAnimation { clip, property, at } => seq.toggle_animation(clip, property, at)?,
        EditCommand::ApplyFx { clips, kind } => seq.apply_fx(&clips, kind)?,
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
        EditCommand::AddFrameHold { clips, at } => {
            effect.select = Some(seq.add_frame_hold(&clips, at, ids)?);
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
        EditCommand::SequenceSettings {
            name,
            width,
            height,
            sample_rate,
            scale_motion,
        } => seq.set_settings(&name, (width, height), sample_rate, scale_motion)?,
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
        EditCommand::Lift { start, end } => seq.lift(start, end, ids)?,
        EditCommand::Extract { start, end } => {
            effect.removed.push(seq.extract(start, end, ids)?);
            // 표시는 지우고 재생 헤드는 구간 시작으로 간다(FilmCraft와 같다).
            seq.marks = Marks::default();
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
        EditCommand::SequenceMarks(marks) => seq.marks = marks,
        EditCommand::SourceMarks { asset, marks } => {
            if !assets.iter().any(|a| a.id == asset) {
                return Err(EditError::UnknownAsset(asset));
            }
            if marks.is_empty() {
                doc_marks.remove(&asset);
            } else {
                doc_marks.insert(asset, marks);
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
        Some(c) => crate::marker::edit(list, chosen, c, Some(asset.info.duration().0)),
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
    if at.0 < 0 || at >= found.info.duration() {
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
