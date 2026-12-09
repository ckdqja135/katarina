//! 프로젝트 항목(원본, 시퀀스, 소스 그래픽, 합성 항목, 빈)을 다루는 명령: 이름 바꾸기, 복제, 지우기, 빈, 하위 시퀀스
//! 만들기.
//! FilmCraft `crates/engine/src/commands.rs`(`edit.duplicate`, `project.delete`, `file.newBin`,
//! `project.moveToBin`)와 `crates/engine/src/sequence_tools.rs`(`make_subsequence`)를 따른다.
//!
//! - 빈은 프로젝트 패널의 폴더다. 원본·시퀀스와 같은 번호 공간을 쓰고, 항목(빈 포함)이 어느 빈에 있는지는 따로
//!   적는다(적히지 않은 항목은 맨 위에 있다). 빈을 지우면 그 안의 모든 것이 함께 지워진다.
//! - 복제한 항목은 "이름 복사본"이다. 시퀀스는 클립·전환·자막·마커까지 모두 새 번호로 복사한다.
//! - 지우면 그 항목을 쓰던 클립도 모든 시퀀스에서 빠진다(프리미어와 같다. FilmCraft는 쓰이는 원본을
//!   오프라인으로 남기지만 Katarina에는 오프라인 항목이 없다). 파일은 건드리지 않는다.
//! - 하위 시퀀스는 고른 클립(연결 클립 포함)이나, 고른 것이 없으면 대상 트랙의 클립을 복사한다. 시작·끝
//!   표시가 있으면 그 구간으로 자른다. 원래 시퀀스는 그대로다.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::edit::EditError;
use crate::graphic::SourceGraphic;
use crate::marker::Marker;
use crate::model::{AssetId, CaptionId, ClipId, MarkerId, MediaAsset, TrackId, TransitionId};
use crate::synthetic::SyntheticItem;
use crate::time::{SeqFrame, Tick};
use crate::timeline::{Ids, LinkMap, Marks, Sequence, TrackKind};

/// 복제한 항목 이름에 붙는 말(FilmCraft "Copy").
const COPY_SUFFIX: &str = "복사본";
/// 새 빈의 이름(FilmCraft "New Bin").
pub const NEW_BIN_NAME: &str = "새 빈";

/// 프로젝트 패널의 빈(폴더).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bin {
    pub id: AssetId,
    pub name: String,
}

/// 항목이 든 빈들: 가까운 것부터 맨 위 바로 아래의 빈까지. 고리가 있어도(망가진 파일) 끝난다.
pub(crate) fn ancestors(placed: &BTreeMap<AssetId, AssetId>, item: AssetId) -> Vec<AssetId> {
    let mut chain = Vec::new();
    let mut at = item;
    while let Some(&bin) = placed.get(&at) {
        if bin == item || chain.contains(&bin) {
            break;
        }
        chain.push(bin);
        at = bin;
    }
    chain
}

/// 빈 `bin`이 (빈을 거쳐서라도) 자기 안에 들어 있는지(망가진 파일).
pub(crate) fn inside_itself(placed: &BTreeMap<AssetId, AssetId>, bin: AssetId) -> bool {
    let mut seen = Vec::new();
    let mut at = bin;
    while let Some(&up) = placed.get(&at) {
        if up == bin {
            return true;
        }
        if seen.contains(&up) {
            return false;
        }
        seen.push(up);
        at = up;
    }
    false
}

/// 프로젝트 항목들. 문서의 필드를 빌려 온 것이다.
pub(crate) struct Items<'a> {
    pub assets: &'a mut Vec<MediaAsset>,
    pub sequences: &'a mut Vec<Arc<Sequence>>,
    pub source_graphics: &'a mut Vec<SourceGraphic>,
    pub synthetic: &'a mut Vec<SyntheticItem>,
    pub source_marks: &'a mut BTreeMap<AssetId, Marks<Tick>>,
    pub source_markers: &'a mut BTreeMap<AssetId, Vec<Marker<Tick>>>,
    pub bins: &'a mut Vec<Bin>,
    pub placed: &'a mut BTreeMap<AssetId, AssetId>,
    pub ids: &'a mut Ids,
}

impl Items<'_> {
    /// 빈이 아닌 항목의 이름.
    fn item_name(&self, item: AssetId) -> Option<String> {
        if let Some(asset) = self.assets.iter().find(|a| a.id == item) {
            return Some(asset.name());
        }
        if let Some(seq) = self.sequences.iter().find(|s| s.id == item) {
            return Some(seq.name.clone());
        }
        if let Some(item) = self.synthetic.iter().find(|g| g.id == item) {
            return Some(item.name.clone());
        }
        self.source_graphics
            .iter()
            .find(|g| g.id == item)
            .map(|g| g.name.clone())
    }

    fn name_of(&self, item: AssetId) -> Option<String> {
        self.item_name(item)
            .or_else(|| self.bins.iter().find(|b| b.id == item).map(|b| b.name.clone()))
    }

    fn is_bin(&self, item: AssetId) -> bool {
        self.bins.iter().any(|b| b.id == item)
    }

    /// 새 빈을 만든다(맨 위에. 보는 빈에 넣는 것은 [`crate::Project`]가 한다).
    pub fn new_bin(&mut self) {
        let id = AssetId(self.ids.fresh());
        self.bins.push(Bin {
            id,
            name: NEW_BIN_NAME.to_string(),
        });
    }

    /// 항목들(빈 포함)을 빈 `bin`으로(`None`이면 맨 위로) 옮긴다. 빈을 자기 안으로 옮길 수는 없다.
    pub fn move_to(&mut self, items: &[AssetId], bin: Option<AssetId>) -> Result<(), EditError> {
        if items.is_empty() {
            return Err(EditError::NothingSelected);
        }
        if let Some(bin) = bin.filter(|b| !self.is_bin(*b)) {
            return Err(EditError::UnknownAsset(bin));
        }
        if let Some(&unknown) = items.iter().find(|&&i| self.name_of(i).is_none()) {
            return Err(EditError::UnknownAsset(unknown));
        }
        if let Some(bin) = bin {
            let inside = ancestors(self.placed, bin);
            if items.iter().any(|i| *i == bin || inside.contains(i)) {
                return Err(EditError::BinInsideItself);
            }
        }
        let mut changed = false;
        for &item in items {
            if self.placed.get(&item).copied() != bin {
                changed = true;
                match bin {
                    Some(bin) => self.placed.insert(item, bin),
                    None => self.placed.remove(&item),
                };
            }
        }
        if changed { Ok(()) } else { Err(EditError::Unchanged) }
    }

    /// 항목 `item`의 이름을 `name`(앞뒤 공백 제외)으로 바꾼다.
    pub fn rename(&mut self, item: AssetId, name: &str) -> Result<(), EditError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(EditError::EmptyName);
        }
        if self.name_of(item).ok_or(EditError::UnknownAsset(item))? == name {
            return Err(EditError::Unchanged);
        }
        if let Some(asset) = self.assets.iter_mut().find(|a| a.id == item) {
            asset.name = Some(name.to_string());
        } else if let Some(seq) = self.sequences.iter_mut().find(|s| s.id == item) {
            Arc::make_mut(seq).name = name.to_string();
        } else if let Some(graphic) = self.source_graphics.iter_mut().find(|g| g.id == item) {
            graphic.name = name.to_string();
        } else if let Some(made) = self.synthetic.iter_mut().find(|g| g.id == item) {
            made.name = name.to_string();
        } else if let Some(bin) = self.bins.iter_mut().find(|b| b.id == item) {
            bin.name = name.to_string();
        }
        Ok(())
    }

    /// 항목들을 복제하고 새 항목들의 번호를 돌려준다. 원본의 소스 모니터 표시와 소스 마커도 함께 간다. 빈은
    /// 복제하지 않는다(FilmCraft와 같다).
    pub fn duplicate(&mut self, items: &[AssetId]) -> Result<Vec<AssetId>, EditError> {
        if items.is_empty() {
            return Err(EditError::NothingSelected);
        }
        let mut made = Vec::new();
        for &item in items {
            let name = format!(
                "{} {COPY_SUFFIX}",
                self.item_name(item).ok_or(EditError::UnknownAsset(item))?
            );
            let id = if let Some(asset) = self.assets.iter().find(|a| a.id == item) {
                let copy = MediaAsset {
                    id: AssetId(self.ids.fresh()),
                    name: Some(name),
                    ..asset.clone()
                };
                let id = copy.id;
                self.assets.push(copy);
                id
            } else if let Some(seq) = self.sequences.iter().find(|s| s.id == item) {
                let mut copy = seq.renumbered(self.ids);
                copy.name = name;
                let id = copy.id;
                self.sequences.push(Arc::new(copy));
                id
            } else if let Some(made) = self.synthetic.iter().find(|g| g.id == item) {
                let copy = SyntheticItem {
                    id: AssetId(self.ids.fresh()),
                    name,
                    ..made.clone()
                };
                let id = copy.id;
                self.synthetic.push(copy);
                id
            } else {
                let graphic = self.source_graphics.iter().find(|g| g.id == item).expect("named above");
                let copy = SourceGraphic {
                    id: AssetId(self.ids.fresh()),
                    name,
                    ..graphic.clone()
                };
                let id = copy.id;
                self.source_graphics.push(copy);
                id
            };
            if let Some(marks) = self.source_marks.get(&item).copied() {
                self.source_marks.insert(id, marks);
            }
            if let Some(markers) = self.source_markers.get(&item).cloned() {
                let markers = markers
                    .into_iter()
                    .map(|m| Marker {
                        id: MarkerId(self.ids.fresh()),
                        ..m
                    })
                    .collect();
                self.source_markers.insert(id, markers);
            }
            made.push(id);
        }
        Ok(made)
    }

    /// 항목들을 프로젝트에서 지운다. 빈은 그 안의 모든 것과 함께 지운다. 남는 시퀀스에서 지운 항목을 쓰던
    /// 클립(과 그 클립의 전환)도 지운다.
    pub fn clear(&mut self, items: &[AssetId]) -> Result<(), EditError> {
        if items.is_empty() {
            return Err(EditError::NothingSelected);
        }
        if let Some(&unknown) = items.iter().find(|&&i| self.name_of(i).is_none()) {
            return Err(EditError::UnknownAsset(unknown));
        }
        let items = with_contents(self.placed, items);
        let items = items.as_slice();
        self.assets.retain(|a| !items.contains(&a.id));
        self.sequences.retain(|s| !items.contains(&s.id));
        self.source_graphics.retain(|g| !items.contains(&g.id));
        self.synthetic.retain(|g| !items.contains(&g.id));
        self.bins.retain(|b| !items.contains(&b.id));
        for item in items {
            self.source_marks.remove(item);
            self.source_markers.remove(item);
            self.placed.remove(item);
        }
        for seq in self.sequences.iter_mut() {
            if seq.clips().any(|c| items.contains(&c.asset)) {
                let seq = Arc::make_mut(seq);
                for track in seq.video.iter_mut().chain(seq.audio.iter_mut()) {
                    track.clips.retain(|c| !items.contains(&c.asset));
                }
                seq.settle_transitions();
            }
        }
        Ok(())
    }
}

/// `items`와, 그 가운데 빈에 (빈을 거쳐서라도) 든 모든 항목.
pub(crate) fn with_contents(placed: &BTreeMap<AssetId, AssetId>, items: &[AssetId]) -> Vec<AssetId> {
    let mut all = items.to_vec();
    for &item in placed.keys() {
        if !all.contains(&item) && ancestors(placed, item).iter().any(|b| items.contains(b)) {
            all.push(item);
        }
    }
    all
}

/// 시퀀스 ▸ 하위 시퀀스 만들기: `parent`에서 `clips`(연결 클립 포함)를, 비었으면 대상 트랙의 모든 클립을
/// 복사한 새 시퀀스. 시작·끝 표시가 있으면 그 구간으로 자르고 구간의 시작이 0이 된다(없으면 가장 이른 클립이
/// 0에서 시작한다). 설정과 트랙 수·이름·채널 형식은 `parent`와 같고, 클립과 그 사이의 전환은 새 번호를 받는다.
/// 이름은 `{parent}_Sub_01`처럼 쓰지 않은 가장 작은 번호다(`taken`은 이미 있는 이름인지).
pub(crate) fn subsequence(
    parent: &Sequence,
    clips: &[ClipId],
    taken: impl Fn(&str) -> bool,
    ids: &mut Ids,
) -> Result<Sequence, EditError> {
    let group = if clips.is_empty() {
        None
    } else {
        Some(parent.with_links(clips)?)
    };
    let range = (!parent.marks.is_empty()).then(|| parent.marked_range());
    if group.is_none() && range.is_none() {
        return Err(EditError::NothingSelected);
    }
    let name = (1..)
        .map(|n| format!("{}_Sub_{n:02}", parent.name))
        .find(|name| !taken(name))
        .expect("some number is free");
    let mut sub = Sequence::new(name, parent.output(), parent.sample_rate(), ids);
    sub.id = AssetId(ids.fresh());
    let rate = parent.frame_rate();
    let mut links = LinkMap::default();
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let from = parent.tracks_of(kind);
        sub.tracks_of_mut(kind).truncate(from.len());
        while sub.tracks_of(kind).len() < from.len() {
            sub.add_track(kind, ids);
        }
        for (to, from) in sub.tracks_of_mut(kind).iter_mut().zip(from) {
            to.name = from.name.clone();
            to.channels = from.channels;
            to.transitions = from.transitions.clone();
            to.clips = match &group {
                Some(group) => from.clips.iter().filter(|c| group.contains(&c.id)).cloned().collect(),
                None if from.targeted => from.clips.clone(),
                None => Vec::new(),
            };
            if let Some((start, end)) = range {
                to.clear(SeqFrame(0), start, rate, ids, &mut links);
                to.clear(end, SeqFrame(i64::MAX / 2), rate, ids, &mut links);
            }
        }
    }
    let offset = match range {
        Some((start, _)) => start.0,
        None => sub.clips().map(|c| c.start.0).min().unwrap_or(0),
    };
    if sub.clips().next().is_none() {
        return Err(EditError::NothingSelected);
    }
    for track in sub.video.iter_mut().chain(sub.audio.iter_mut()) {
        track.shift(SeqFrame(0), -offset);
    }
    // 복사하지 않은 클립과의 전환은 사라진다(한쪽 끝의 페이드는 남는다).
    sub.settle_transitions();
    sub.renumber_clips(ids);
    Ok(sub)
}

impl Sequence {
    /// 모든 번호(시퀀스, 트랙, 클립, 연결, 전환, 자막, 마커)를 새로 받은 사본.
    pub(crate) fn renumbered(&self, ids: &mut Ids) -> Sequence {
        let mut copy = self.clone();
        copy.id = AssetId(ids.fresh());
        let mut tracks = HashMap::new();
        for track in copy.video.iter_mut().chain(copy.audio.iter_mut()) {
            let id = TrackId(ids.fresh());
            tracks.insert(track.id, id);
            track.id = id;
        }
        // 멀티 카메라 소스 시퀀스의 카메라는 사본의 트랙을 가리킨다.
        for camera in copy.multicam.iter_mut().flat_map(|m| m.cameras.iter_mut()) {
            camera.video = tracks.get(&camera.video).copied().unwrap_or(camera.video);
            for audio in &mut camera.audio {
                *audio = tracks.get(audio).copied().unwrap_or(*audio);
            }
        }
        for track in &mut copy.captions {
            track.id = TrackId(ids.fresh());
            for caption in &mut track.captions {
                caption.id = CaptionId(ids.fresh());
            }
        }
        for marker in &mut copy.markers {
            marker.id = MarkerId(ids.fresh());
        }
        copy.renumber_clips(ids);
        copy
    }

    /// 클립과 연결, 전환에 새 번호를 준다(전환은 새 클립 번호를 가리킨다).
    fn renumber_clips(&mut self, ids: &mut Ids) {
        let mut links = LinkMap::default();
        let mut renamed = HashMap::new();
        for track in self.video.iter_mut().chain(self.audio.iter_mut()) {
            for clip in &mut track.clips {
                let id = ClipId(ids.fresh());
                renamed.insert(clip.id, id);
                clip.id = id;
                clip.link = links.relink(clip.link, ids);
            }
        }
        for track in self.video.iter_mut().chain(self.audio.iter_mut()) {
            for transition in &mut track.transitions {
                transition.id = TransitionId(ids.fresh());
                transition.from = transition.from.and_then(|c| renamed.get(&c).copied());
                transition.to = transition.to.and_then(|c| renamed.get(&c).copied());
            }
        }
    }
}
