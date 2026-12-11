//! AAF 객체 → 구성 모델(craft-libs `craft-aaf`의 `aaf/read.rs`).
//!
//! 맨 위 구성(다른 구성이 쓰지 않는 것, 맨 위 표시가 있으면 그 가운데)을 읽는다. 흔한 변형도 읽는다: 시퀀스 안의
//! 시퀀스, 선택자, 클립을 감싼 연산 묶음, 옛 데이터 정의, 에센스 묶음, 프리미어 프로가 비디오 트랙마다 조각을 둔
//! 중첩 범위 하나. 다른 구성을 가리키는 클립(중첩 시퀀스)은 빈 곳으로 읽고 알린다.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use katarina_i18n::t;

use super::ids::{cls, ddef, def, pid};
use super::store::{self, Auid, Obj, Value, rational_of, utf16_of};
use crate::exchange::comp::{
    CClip, CItem, CKind, CMarker, CTrack, CTransition, Composition, Document, MAX_TIME, Source, track_length,
    units_to_ticks, warn,
};
use crate::exchange::{Gain, pcm, url_to_path};
use crate::time::FrameRate;

type MobId = [u8; 32];

#[derive(Clone, Copy, PartialEq, Eq)]
enum DataKind {
    Picture,
    Sound,
    Timecode,
    Other,
}

fn data_kind(o: &Obj) -> DataKind {
    match o.weak_key(pid::DATA_DEFINITION).and_then(|k| <Auid>::try_from(k).ok()) {
        Some(k) if k == ddef::PICTURE || k == ddef::LEGACY_PICTURE => DataKind::Picture,
        Some(k) if k == ddef::SOUND || k == ddef::LEGACY_SOUND => DataKind::Sound,
        Some(k) if k == ddef::TIMECODE || k == ddef::LEGACY_TIMECODE => DataKind::Timecode,
        _ => DataKind::Other,
    }
}

fn len_of(o: &Obj) -> i64 {
    o.i64(pid::LENGTH).unwrap_or(0).max(0)
}

/// 간접 속성의 (형식 ID, 바이트).
fn indirect(d: &[u8]) -> Option<(Auid, &[u8])> {
    if d.len() >= 17 && (d[0] == 0x4C || d[0] == 0x42) {
        return Some((d[1..17].try_into().ok()?, &d[17..]));
    }
    if d.len() >= 16 {
        return Some((d[..16].try_into().ok()?, &d[16..]));
    }
    None
}

fn tagged_values(o: &Obj, p: u16) -> Vec<(String, String)> {
    o.objs(p)
        .iter()
        .filter_map(|t| {
            let name = t.string(pid::TAG_NAME)?;
            let (ty, v) = indirect(t.data(pid::TAG_VALUE)?)?;
            let value = if ty == def::TYPE_STRING || v.len() % 2 == 0 {
                utf16_of(v)
            } else {
                String::new()
            };
            Some((name, value))
        })
        .collect()
}

/// 꼬리표 `names` 가운데 처음 있는 것의 값.
fn tag(tags: &[(String, String)], names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|n| tags.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()))
}

fn indirect_f64(d: &[u8]) -> Option<f64> {
    let (_, v) = indirect(d)?;
    match v.len() {
        8 => rational_of(v).filter(|r| r.1 != 0).map(|(n, d)| n as f64 / d as f64),
        4 => Some(f64::from(i32::from_le_bytes(v.try_into().ok()?))),
        _ => None,
    }
}

fn rate_of(o: &Obj, p: u16) -> Option<(i64, i64)> {
    o.rational(p).filter(|r| r.0 > 0 && r.1 > 0)
}

fn frame_rate(r: (i64, i64)) -> FrameRate {
    let fallback = FrameRate::new(25, 1).expect("valid");
    match (u32::try_from(r.0), u32::try_from(r.1)) {
        (Ok(n), Ok(d)) => FrameRate::new(n, d).unwrap_or(fallback),
        _ => fallback,
    }
}

struct R<'a, 'w> {
    warnings: &'w mut Vec<String>,
    base: &'a Path,
    mobs: HashMap<MobId, &'a Obj>,
    essence: HashMap<MobId, &'a [u8]>,
    doc: Document,
    /// (파일 몹 ID, 슬롯 ID, 마스터 키) → 원본 번호.
    sources: HashMap<(MobId, u32, String), usize>,
}

pub(crate) fn read(bytes: &[u8], base: &Path, warnings: &mut Vec<String>) -> Result<Document, String> {
    let root = store::read(bytes)?;
    let header = root.strong(pid::ROOT_HEADER).ok_or(t!("머리 객체가 없습니다"))?;
    let content = header.strong(pid::CONTENT).ok_or(t!("내용 저장소가 없습니다"))?;
    let mut mobs = HashMap::new();
    for m in content.objs(pid::MOBS) {
        if let Some(id) = m.mob_id(pid::MOB_ID) {
            mobs.insert(id, m);
        }
    }
    let mut essence = HashMap::new();
    for e in content.objs(pid::ESSENCE_DATA) {
        if let (Some(id), Some(d)) = (e.mob_id(pid::ESSENCE_MOB_ID), e.stream(pid::ESSENCE_STREAM)) {
            essence.insert(id, d);
        }
    }
    let mut r = R {
        warnings,
        base,
        mobs,
        essence,
        doc: Document::default(),
        sources: HashMap::new(),
    };
    // 맨 위 구성: 다른 구성이 쓰지 않는 것(맨 위 표시가 있으면 그 가운데에서). 서로만 쓰는 고리는 모두 센다.
    let comps: Vec<&Obj> = content
        .objs(pid::MOBS)
        .iter()
        .filter(|m| m.class == cls::COMPOSITION_MOB)
        .collect();
    let mut referenced = HashSet::new();
    for c in &comps {
        collect_refs(c, &mut referenced, 0);
    }
    let is_top = |c: &&Obj| {
        c.auid(pid::USAGE_CODE)
            .is_some_and(|u| u == def::USAGE_TOP_LEVEL || u == def::USAGE_TOP_LEVEL_OLD)
    };
    let tagged_top: Vec<&Obj> = comps.iter().copied().filter(is_top).collect();
    let pool = if tagged_top.is_empty() { comps } else { tagged_top };
    let unused: Vec<&Obj> = pool
        .iter()
        .copied()
        .filter(|c| c.mob_id(pid::MOB_ID).is_none_or(|id| !referenced.contains(&id)))
        .collect();
    let top = if unused.is_empty() { pool } else { unused };
    for c in top {
        let comp = r.composition(c);
        r.doc.compositions.push(comp);
    }
    if r.doc.compositions.is_empty() {
        return Err(t!("파일에 시퀀스가 없습니다").into());
    }
    Ok(r.doc)
}

fn collect_refs(o: &Obj, out: &mut HashSet<MobId>, depth: usize) {
    if depth > 200 {
        return;
    }
    if o.class == cls::SOURCE_CLIP
        && let Some(id) = o.mob_id(pid::SOURCE_ID)
    {
        out.insert(id);
    }
    for (_, v) in &o.props {
        match v {
            Value::Strong(c) => collect_refs(c, out, depth + 1),
            Value::StrongVec(v) | Value::StrongSet(v, _) => v.iter().for_each(|c| collect_refs(c, out, depth + 1)),
            _ => {}
        }
    }
}

impl R<'_, '_> {
    fn composition(&mut self, c: &Obj) -> Composition {
        let name = c.string(pid::MOB_NAME).unwrap_or_else(|| "Sequence".into());
        let slots = c.objs(pid::SLOTS);
        let pic_rate = slots
            .iter()
            .filter(|s| s.class == cls::TIMELINE_MOB_SLOT)
            .find(|s| {
                s.strong(pid::SEGMENT)
                    .is_some_and(|g| matches!(data_kind(g), DataKind::Picture | DataKind::Timecode))
            })
            .and_then(|s| rate_of(s, pid::EDIT_RATE))
            .or_else(|| slots.iter().find_map(|s| rate_of(s, pid::EDIT_RATE)))
            .unwrap_or((25, 1));
        let tags = tagged_values(c, pid::MOB_USER_COMMENTS);
        let (mut width, mut height) = tag(&tags, &[super::FRAME_SIZE_TAG, "FilmCraft Frame Size"])
            .and_then(|s| {
                let (a, b) = s.split_once('x')?;
                Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
            })
            .unwrap_or((0u32, 0u32));
        let mut sample_rate = tag(&tags, &[super::SAMPLE_RATE_TAG, "FilmCraft Audio Sample Rate"])
            .and_then(|s| s.parse().ok())
            .unwrap_or(0u32);
        let mut comp = Composition {
            name,
            rate: frame_rate(pic_rate),
            sample_rate: 48_000,
            width: 1920,
            height: 1080,
            start_tc: 0,
            drop: false,
            tracks: Vec::new(),
            markers: Vec::new(),
        };
        let (mut nv, mut na) = (0, 0);
        for s in slots {
            let Some(seg) = s.strong(pid::SEGMENT) else {
                continue;
            };
            if s.class == cls::EVENT_MOB_SLOT {
                let er = rate_of(s, pid::EVENT_EDIT_RATE).unwrap_or(pic_rate);
                comp.markers.extend(markers_of(seg, er));
                continue;
            }
            let er = rate_of(s, pid::EDIT_RATE).unwrap_or(pic_rate);
            let origin = s.i64(pid::ORIGIN).unwrap_or(0);
            match data_kind(seg) {
                DataKind::Timecode => {
                    if let Some(tc) = find_class(seg, cls::TIMECODE, 0) {
                        comp.start_tc = tc.i64(pid::TC_START).unwrap_or(0);
                        comp.drop = tc.u8(pid::TC_DROP).unwrap_or(0) != 0;
                    }
                }
                kind @ (DataKind::Picture | DataKind::Sound) => {
                    let ckind = if kind == DataKind::Picture {
                        CKind::Picture
                    } else {
                        CKind::Sound
                    };
                    if ckind == CKind::Sound && sample_rate == 0 && er.1 == 1 && er.0 >= 8000 {
                        sample_rate = er.0 as u32;
                    }
                    // 프리미어 프로는 비디오 트랙 모두를 한 슬롯에 쓴다: 트랙마다 조각을 둔 중첩 범위(아래
                    // 트랙이 먼저). 마지막 조각이 다른 것을 가리키는 범위는 레이어 위의 효과라 트랙 하나다.
                    let layers: Vec<&Obj> =
                        if ckind == CKind::Picture && seg.class == cls::NESTED_SCOPE && !refers_to_scope(seg, 0) {
                            seg.objs(pid::NESTED_SLOTS).iter().collect()
                        } else {
                            Vec::new()
                        };
                    let layered = !layers.is_empty();
                    let whole = units_to_ticks(len_of(seg), er.0, er.1);
                    for layer in if layered { layers } else { vec![seg] } {
                        let mut items = self.segment(layer, er, ckind, 0);
                        if layered {
                            fit(&mut items, whole);
                        }
                        if origin > 0 {
                            // 원점 앞의 것은 보이지 않는다.
                            trim_front(&mut items, units_to_ticks(origin, er.0, er.1));
                        }
                        let number = s.u32(pid::PHYSICAL_TRACK_NUMBER).unwrap_or(0);
                        let name = s.string(pid::SLOT_NAME).unwrap_or_default();
                        let channels = if ckind == CKind::Sound {
                            items
                                .iter()
                                .filter_map(|i| match i {
                                    CItem::Clip(c) => self.doc.sources.get(c.source).map(|s| s.channels),
                                    _ => None,
                                })
                                .max()
                                .unwrap_or(1)
                                .min(6)
                        } else {
                            0
                        };
                        let n = if ckind == CKind::Picture {
                            nv += 1;
                            nv
                        } else {
                            na += 1;
                            na
                        };
                        comp.tracks.push(CTrack {
                            kind: ckind,
                            name,
                            number: if number > 0 && !layered { number } else { n },
                            channels,
                            items,
                        });
                    }
                }
                DataKind::Other => {}
            }
        }
        if width == 0 {
            // 파일에 크기가 없으면 이 구성이 보이는 첫 그림의 크기.
            let pic = comp
                .tracks
                .iter()
                .filter(|t| t.kind == CKind::Picture)
                .flat_map(|t| &t.items)
                .find_map(|i| match i {
                    CItem::Clip(c) => self
                        .doc
                        .sources
                        .get(c.source)
                        .filter(|s| s.kind == CKind::Picture && s.width > 0),
                    _ => None,
                });
            (width, height) = pic.map_or((1920, 1080), |p| (p.width, p.height));
        }
        comp.width = width;
        comp.height = height;
        if sample_rate > 0 {
            comp.sample_rate = sample_rate;
        }
        comp
    }

    /// 조각(시퀀스나 컴포넌트 하나)의 것들.
    fn segment(&mut self, seg: &Obj, rate: (i64, i64), kind: CKind, depth: usize) -> Vec<CItem> {
        if depth > 32 {
            warn(self.warnings, t!("너무 깊이 들어 있는 조각은 빈 곳으로 가져왔습니다."));
            return vec![CItem::Filler(units_to_ticks(len_of(seg), rate.0, rate.1))];
        }
        if seg.class == cls::SEQUENCE {
            let mut out = Vec::new();
            for c in seg.objs(pid::COMPONENTS) {
                out.extend(self.component(c, rate, kind, depth + 1));
            }
            return out;
        }
        self.component(seg, rate, kind, depth + 1)
    }

    fn component(&mut self, c: &Obj, rate: (i64, i64), kind: CKind, depth: usize) -> Vec<CItem> {
        let len = units_to_ticks(len_of(c), rate.0, rate.1);
        match c.class {
            x if x == cls::FILLER => vec![CItem::Filler(len)],
            x if x == cls::SOURCE_CLIP => vec![self.clip(c, rate, kind)],
            x if x == cls::SEQUENCE => self.segment(c, rate, kind, depth),
            x if x == cls::TRANSITION => {
                let cut = units_to_ticks(c.i64(pid::CUT_POINT).unwrap_or(0), rate.0, rate.1);
                let og = c.strong(pid::OPERATION_GROUP);
                let named = og.and_then(|o| {
                    tag(
                        &tagged_values(o, pid::COMPONENT_USER_COMMENTS),
                        &[super::EFFECT_TAG, "FilmCraft Effect"],
                    )
                });
                let effect = named.unwrap_or_else(|| {
                    let op = og
                        .and_then(|o| o.weak_key(pid::OPERATION))
                        .and_then(|k| <Auid>::try_from(k).ok());
                    match (kind, op) {
                        (CKind::Sound, _) => "constant_power".into(),
                        (_, Some(o)) if o == def::VIDEO_FADE_TO_BLACK => "dip_to_black".into(),
                        (_, Some(o)) if o == def::SMPTE_VIDEO_WIPE => "wipe".into(),
                        _ => "cross_dissolve".into(),
                    }
                });
                vec![CItem::Transition(CTransition {
                    len,
                    cut: cut.clamp(0, len),
                    effect,
                })]
            }
            x if x == cls::OPERATION_GROUP => {
                let op = c.weak_key(pid::OPERATION).and_then(|k| <Auid>::try_from(k).ok());
                let Some(input) = c.objs(pid::INPUT_SEGMENTS).first() else {
                    return vec![CItem::Filler(len)];
                };
                let gain = if op == Some(def::MONO_AUDIO_GAIN) {
                    gain(c, len)
                } else {
                    warn(
                        self.warnings,
                        t!("오디오 게인이 아닌 효과는 가져오지 않았습니다(첫 입력만 썼습니다)."),
                    );
                    None
                };
                let mut items = self.segment(input, rate, kind, depth);
                fit(&mut items, len);
                if let Some(g) = gain {
                    match items.as_mut_slice() {
                        [CItem::Clip(cl)] => cl.gain = Some(g),
                        _ => warn(self.warnings, t!("여러 클립에 걸친 오디오 게인은 가져오지 않았습니다.")),
                    }
                }
                items
            }
            x if x == cls::SELECTOR => match c.strong(pid::SELECTED) {
                Some(s) => {
                    let mut items = self.segment(s, rate, kind, depth);
                    fit(&mut items, len);
                    items
                }
                None => vec![CItem::Filler(len)],
            },
            x if x == cls::NESTED_SCOPE => match c.objs(pid::NESTED_SLOTS).last() {
                Some(s) => {
                    let mut items = self.segment(s, rate, kind, depth);
                    fit(&mut items, len);
                    items
                }
                None => vec![CItem::Filler(len)],
            },
            _ => {
                warn(self.warnings, t!("읽지 못하는 조각은 빈 곳으로 가져왔습니다."));
                vec![CItem::Filler(len)]
            }
        }
    }

    fn clip(&mut self, c: &Obj, rate: (i64, i64), kind: CKind) -> CItem {
        let len = units_to_ticks(len_of(c), rate.0, rate.1);
        let (Some(id), Some(slot)) = (c.mob_id(pid::SOURCE_ID), c.u32(pid::SOURCE_MOB_SLOT_ID)) else {
            return CItem::Filler(len);
        };
        if id == [0; 32] {
            return CItem::Filler(len);
        }
        let name = tag(&tagged_values(c, pid::COMPONENT_USER_COMMENTS), &["Clip Name"])
            .or_else(|| self.mobs.get(&id).and_then(|mob| mob.string(pid::MOB_NAME)))
            .unwrap_or_default();
        if self.mobs.get(&id).is_some_and(|m| m.class == cls::COMPOSITION_MOB) {
            warn(self.warnings, t!("중첩 시퀀스는 빈 곳으로 가져왔습니다."));
            return CItem::Filler(len);
        }
        // 시작은 가리키는 슬롯의 편집 단위다.
        let source_rate = self.slot_rate(id, slot).unwrap_or(rate);
        let start = units_to_ticks(c.i64(pid::START_TIME).unwrap_or(0), source_rate.0, source_rate.1);
        match self.resolve(id, slot, start, kind, None, 0) {
            Some((source, t)) => CItem::Clip(CClip {
                len,
                source,
                start: t,
                gain: None,
                name,
            }),
            None => CItem::Filler(len),
        }
    }

    fn slot_rate(&self, id: MobId, slot: u32) -> Option<(i64, i64)> {
        self.mobs
            .get(&id)?
            .objs(pid::SLOTS)
            .iter()
            .find(|s| s.u32(pid::SLOT_ID) == Some(slot))
            .and_then(|s| rate_of(s, pid::EDIT_RATE))
    }

    /// 원본 참조를 따라 파일 원본 몹까지: (원본 번호, 파일 시각).
    fn resolve(
        &mut self,
        id: MobId,
        slot_id: u32,
        start: i64,
        kind: CKind,
        master_key: Option<String>,
        depth: usize,
    ) -> Option<(usize, i64)> {
        if depth > 16 {
            return None;
        }
        let Some(mob) = self.mobs.get(&id).copied() else {
            warn(
                self.warnings,
                t!("파일에 없는 미디어를 가리키는 클립은 빈 곳으로 가져왔습니다."),
            );
            return None;
        };
        let slot = mob
            .objs(pid::SLOTS)
            .iter()
            .find(|s| s.u32(pid::SLOT_ID) == Some(slot_id))?;
        let rate = rate_of(slot, pid::EDIT_RATE).unwrap_or((25, 1));
        let seg = slot.strong(pid::SEGMENT)?;
        if mob.class == cls::COMPOSITION_MOB {
            warn(self.warnings, t!("중첩 시퀀스는 빈 곳으로 가져왔습니다."));
            return None;
        }
        if mob.class == cls::MASTER_MOB {
            let key = master_key.unwrap_or_else(|| hex(&id));
            let clip = first_clip(seg, 0)?;
            let next = clip.mob_id(pid::SOURCE_ID)?;
            let next_slot = clip.u32(pid::SOURCE_MOB_SLOT_ID)?;
            if next == [0; 32] {
                return None;
            }
            let source_rate = self.slot_rate(next, next_slot).unwrap_or(rate);
            let inner = units_to_ticks(clip.i64(pid::START_TIME).unwrap_or(0), source_rate.0, source_rate.1);
            let r = self.resolve(next, next_slot, start.saturating_add(inner), kind, Some(key), depth + 1)?;
            let src = &mut self.doc.sources[r.0];
            if let Some(n) = mob.string(pid::MOB_NAME).filter(|n| !n.is_empty()) {
                src.name = n;
            }
            return Some(r);
        }
        // 원본 몹: 파일(파일 서술자가 있는 것)이나 물리 원본(테이프·가져오기).
        let desc = mob.strong(pid::ESSENCE_DESCRIPTION)?;
        let is_file =
            desc.get(pid::SAMPLE_RATE).is_some() || desc.get(pid::LOCATOR).is_some() || self.essence.contains_key(&id);
        if !is_file {
            return None;
        }
        let key = master_key.unwrap_or_else(|| hex(&id));
        let skey = (id, slot_id, key.clone());
        if let Some(&i) = self.sources.get(&skey) {
            return Some((i, start));
        }
        let seg_kind = match data_kind(seg) {
            DataKind::Picture => CKind::Picture,
            DataKind::Sound => CKind::Sound,
            _ => kind,
        };
        let path = desc
            .objs(pid::LOCATOR)
            .iter()
            .find_map(|l| l.string(pid::URL_STRING))
            .filter(|u| !u.trim().is_empty())
            .map(|u| url_to_path(&u, self.base));
        let file_rate = rate_of(desc, pid::SAMPLE_RATE).unwrap_or(rate);
        let length = desc
            .i64(pid::FILE_LENGTH)
            .map(|l| units_to_ticks(l, file_rate.0, file_rate.1))
            .unwrap_or_else(|| units_to_ticks(len_of(seg), rate.0, rate.1));
        let sound_slots = mob
            .objs(pid::SLOTS)
            .iter()
            .filter(|s| s.strong(pid::SEGMENT).is_some_and(|g| data_kind(g) == DataKind::Sound))
            .count();
        let file_channels = desc.u32(pid::CHANNELS).unwrap_or(1).clamp(1, 64);
        // 여러 채널 파일의 슬롯 하나는 모든 채널이다. 슬롯이 여럿이거나 번호가 1보다 크면 채널 하나다.
        let number = slot.u32(pid::PHYSICAL_TRACK_NUMBER).unwrap_or(slot_id);
        let channel = (seg_kind == CKind::Sound && file_channels > 1 && (sound_slots > 1 || number > 1))
            .then(|| number.saturating_sub(1).min(file_channels - 1));
        let layout = desc.u8(pid::FRAME_LAYOUT).filter(|&l| l <= 4).unwrap_or(0);
        let stored_h = desc.u32(pid::STORED_HEIGHT).unwrap_or(0);
        let mut s = Source {
            key,
            name: mob.string(pid::MOB_NAME).unwrap_or_default(),
            kind: seg_kind,
            path,
            channel,
            channels: if channel.is_some() { 1 } else { file_channels },
            file_channels,
            width: desc.u32(pid::STORED_WIDTH).unwrap_or(0),
            height: if matches!(layout, 1 | 3) {
                stored_h.saturating_mul(2)
            } else {
                stored_h
            },
            frame_rate: frame_rate(file_rate),
            sample_rate: desc
                .rational(pid::AUDIO_SAMPLING_RATE)
                .filter(|r| r.1 > 0 && r.0 > 0)
                .map_or(file_rate.0 as u32, |r| (r.0 / r.1) as u32),
            bits: desc.u32(pid::QUANTIZATION_BITS).unwrap_or(16).clamp(8, 32) as u16,
            length: length.clamp(0, MAX_TIME),
            offset: 0,
            embedded: None,
        };
        if s.kind == CKind::Sound
            && let Some(data) = self.essence.get(&id)
        {
            // 문서 안의 에센스는 맨 PCM이거나 WAVE·AIFF 파일 전체다.
            match pcm::parse_wav(data).or_else(|| pcm::parse_aiff(data)) {
                Some((pcm, ch, sr, bits)) => {
                    s.embedded = Some(pcm);
                    s.file_channels = u32::from(ch);
                    s.channels = if s.channel.is_some() { 1 } else { u32::from(ch) };
                    s.sample_rate = sr;
                    s.bits = bits;
                }
                None => s.embedded = Some(data.to_vec()),
            }
        }
        if s.kind == CKind::Picture && s.width == 0 {
            (s.width, s.height) = (1920, 1080);
        }
        let i = self.doc.sources.len();
        self.doc.sources.push(s);
        self.sources.insert(skey, i);
        Some((i, start))
    }
}

fn gain(og: &Obj, len: i64) -> Option<Gain> {
    let params = og.objs(pid::PARAMETERS);
    let p = params
        .iter()
        .find(|p| p.auid(pid::PARAMETER_DEFINITION) == Some(def::PARAM_AMPLITUDE))
        .or_else(|| params.first())?;
    if p.class == cls::CONSTANT_VALUE {
        return p.data(pid::CONSTANT_VALUE).and_then(indirect_f64).map(Gain::Constant);
    }
    if p.class == cls::VARYING_VALUE {
        let linear =
            p.weak_key(pid::INTERPOLATION).and_then(|k| <Auid>::try_from(k).ok()) != Some(def::INTERP_CONSTANT);
        let points: Vec<(i64, f64)> = p
            .objs(pid::POINT_LIST)
            .iter()
            .filter_map(|cp| {
                let (n, d) = cp.rational(pid::CP_TIME).filter(|r| r.1 != 0)?;
                let v = cp.data(pid::CP_VALUE).and_then(indirect_f64)?;
                let at = (i128::from(len) * i128::from(n) / i128::from(d))
                    .clamp(-i128::from(MAX_TIME), i128::from(MAX_TIME));
                Some((at as i64, v))
            })
            .collect();
        return (!points.is_empty()).then_some(Gain::Varying { linear, points });
    }
    None
}

/// 트랙 앞의 `t`를 버린다(슬롯 원점).
fn trim_front(items: &mut Vec<CItem>, mut t: i64) {
    while t > 0 && !items.is_empty() {
        let l = items[0].len();
        if matches!(items[0], CItem::Transition(_)) {
            items.remove(0);
            continue;
        }
        if l <= t {
            items.remove(0);
            t -= l;
        } else {
            match &mut items[0] {
                CItem::Filler(x) => *x -= t,
                CItem::Clip(c) => {
                    c.len -= t;
                    c.start += t;
                }
                CItem::Transition(_) => {}
            }
            t = 0;
        }
    }
}

/// 조각들을 꼭 `len` 길이로(연산 묶음·선택자는 자기 길이다).
fn fit(items: &mut Vec<CItem>, len: i64) {
    let total = track_length(items);
    if items.is_empty() {
        items.push(CItem::Filler(len));
        return;
    }
    if total == len {
        return;
    }
    if total < len {
        items.push(CItem::Filler(len - total));
        return;
    }
    let mut excess = total - len;
    while excess > 0 {
        match items.last_mut() {
            Some(CItem::Filler(x)) | Some(CItem::Clip(CClip { len: x, .. })) if *x > excess => {
                *x -= excess;
                excess = 0;
            }
            Some(CItem::Transition(_)) => {
                items.pop();
            }
            Some(other) => {
                excess -= other.len();
                items.pop();
            }
            None => break,
        }
    }
}

/// `o` 안에 범위 참조가 있는지(효과의 레이어로 쓰인 중첩 범위).
fn refers_to_scope(o: &Obj, depth: usize) -> bool {
    if o.class == cls::SCOPE_REFERENCE {
        return true;
    }
    if depth > 32 {
        return false;
    }
    o.props.iter().any(|(_, v)| match v {
        Value::Strong(c) => refers_to_scope(c, depth + 1),
        Value::StrongVec(v) | Value::StrongSet(v, _) => v.iter().any(|c| refers_to_scope(c, depth + 1)),
        _ => false,
    })
}

fn first_clip(seg: &Obj, depth: usize) -> Option<&Obj> {
    if depth > 64 {
        return None;
    }
    if seg.class == cls::SOURCE_CLIP {
        return Some(seg);
    }
    if seg.class == cls::SEQUENCE {
        return seg.objs(pid::COMPONENTS).iter().find_map(|c| first_clip(c, depth + 1));
    }
    // 에센스 묶음의 선택지, 연산 묶음의 입력.
    seg.objs(pid::CHOICES)
        .iter()
        .find_map(|c| first_clip(c, depth + 1))
        .or_else(|| {
            seg.objs(pid::INPUT_SEGMENTS)
                .iter()
                .find_map(|c| first_clip(c, depth + 1))
        })
}

fn find_class(seg: &Obj, class: Auid, depth: usize) -> Option<&Obj> {
    if seg.class == class {
        return Some(seg);
    }
    if depth > 64 {
        return None;
    }
    seg.objs(pid::COMPONENTS)
        .iter()
        .find_map(|c| find_class(c, class, depth + 1))
}

fn markers_of(seg: &Obj, rate: (i64, i64)) -> Vec<CMarker> {
    let events: Vec<&Obj> = if seg.class == cls::SEQUENCE {
        seg.objs(pid::COMPONENTS).iter().collect()
    } else {
        vec![seg]
    };
    events
        .into_iter()
        .filter(|e| {
            e.class == cls::COMMENT_MARKER || e.class == cls::DESCRIPTIVE_MARKER || e.get(pid::POSITION).is_some()
        })
        .map(|e| {
            let tags = tagged_values(e, pid::COMPONENT_USER_COMMENTS);
            let comment = e.string(pid::COMMENT).unwrap_or_default();
            CMarker {
                start: units_to_ticks(e.i64(pid::POSITION).unwrap_or(0), rate.0, rate.1),
                duration: units_to_ticks(e.i64(pid::LENGTH).unwrap_or(0).max(0), rate.0, rate.1),
                name: tag(&tags, &["Name"]).unwrap_or_else(|| comment.clone()),
                comment: tag(&tags, &["Comment"]).unwrap_or_else(|| {
                    if tags.is_empty() {
                        String::new()
                    } else {
                        comment.clone()
                    }
                }),
                color: tag(&tags, &["Color"]),
            }
        })
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
