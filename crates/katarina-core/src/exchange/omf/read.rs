//! Bento 그릇 안의 OMF 2.0 객체 → 구성 모델(craft-libs `craft-aaf`의 `omf/read.rs`). 소리 슬롯만 읽는다.
//!
//! OMF 객체 참조는 공유될 수 있어서(같은 시퀀스를 여러 곳에서 가리킨다) 작은 파일도 끝없이 펼쳐질 수 있다. 그래서
//! 펼치는 컴포넌트 수와 원본 클립 찾기에 문서 전체의 한도를 둔다.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use katarina_i18n::{t, t_dyn, tn};

use super::bento::Container;
use crate::exchange::comp::{
    CClip, CItem, CKind, CTrack, CTransition, Composition, Document, MAX_TIME, Source, units_to_ticks, warn,
};
use crate::exchange::{Gain, pcm, url_to_path};
use crate::time::FrameRate;

type Uid = [u8; 12];

const MAX_REFERENCE_VISITS: usize = 65_536;
/// 한 문서가 타임라인 항목으로 펼칠 수 있는 컴포넌트 수.
const MAX_COMPONENT_VISITS: usize = 1_000_000;
/// 원본 클립 찾기 한 번이 쓸 수 있는 방문 수와 쌓을 수 있는 참조 수.
const MAX_CLIP_SEARCH_VISITS: usize = 100_000;
const MAX_CLIP_SEARCH_PENDING: usize = 1_000_000;
/// 한 문서의 원본 클립 찾기 모두가 함께 쓸 수 있는 일.
const MAX_DOCUMENT_SEARCH_WORK: usize = 2_000_000;
const BUDGET_WARNING: &str = tn!("OMF 시퀀스가 너무 커서 일부만 가져왔습니다(나머지는 버렸습니다).");

/// 원본 클립 찾기가 한도에 닿았다(답을 모른다).
#[derive(Clone, Copy, Debug, PartialEq)]
struct SearchLimit;

struct R<'a, 'b> {
    c: &'b Container<'a>,
    warnings: &'b mut Vec<String>,
    base: &'b Path,
    /// 빅 엔디언 값("MM"). "II" 파일은 리틀 엔디언이다.
    be: bool,
    mobs: HashMap<Uid, u32>,
    media: HashMap<Uid, u32>,
    doc: Document,
    sources: HashMap<(Uid, u32, String), usize>,
    budget: usize,
    clip_search: HashMap<u32, Result<Option<u32>, SearchLimit>>,
    search_budget: usize,
    /// 문서 안의 소리 바이트로 더 읽을 수 있는 양(정상 파일은 파일 크기를 넘지 않는다).
    media_budget: usize,
}

pub(crate) fn read(bytes: &[u8], base: &Path, warnings: &mut Vec<String>) -> Result<Document, String> {
    read_with_budget(bytes, base, warnings, MAX_COMPONENT_VISITS)
}

fn read_with_budget(bytes: &[u8], base: &Path, warnings: &mut Vec<String>, budget: usize) -> Result<Document, String> {
    let c = Container::open(bytes)?;
    let class_of = |o: u32| {
        c.get(o, "OMFI:OOBJ:ObjClass")
            .and_then(|v| v.get(..4).map(|b| [b[0], b[1], b[2], b[3]]))
    };
    let head = c
        .object_ids()
        .find(|&o| class_of(o) == Some(*b"HEAD"))
        .ok_or(t!("OMF 머리 객체가 없습니다"))?;
    let be = c
        .get(head, "OMFI:HEAD:ByteOrder")
        .is_none_or(|v| v.first() != Some(&0x49));
    let mut r = R {
        c: &c,
        warnings,
        base,
        be,
        mobs: HashMap::new(),
        media: HashMap::new(),
        doc: Document::default(),
        sources: HashMap::new(),
        budget,
        clip_search: HashMap::new(),
        search_budget: MAX_DOCUMENT_SEARCH_WORK,
        media_budget: bytes.len(),
    };
    let mob_list = r.refs(head, "OMFI:HEAD:Mobs");
    let mob_list = if mob_list.is_empty() {
        c.object_ids()
            .filter(|&o| matches!(class_of(o).as_ref(), Some(b"CMOB" | b"MMOB" | b"SMOB")))
            .collect()
    } else {
        mob_list
    };
    for &m in &mob_list {
        if let Some(id) = r.uid(m, "OMFI:MOBJ:MobID") {
            r.mobs.insert(id, m);
        }
    }
    let md = r.refs(head, "OMFI:HEAD:MediaData");
    let md = if md.is_empty() {
        c.object_ids()
            .filter(|&o| matches!(class_of(o).as_ref(), Some(b"WAVE" | b"AIFC")))
            .collect()
    } else {
        md
    };
    for m in md {
        if let Some(id) = r.uid(m, "OMFI:MDAT:MobID") {
            r.media.insert(id, m);
        }
    }
    let cmobs: Vec<u32> = mob_list
        .iter()
        .copied()
        .filter(|&m| class_of(m) == Some(*b"CMOB"))
        .collect();
    let mut referenced = HashSet::new();
    let mut visited = HashSet::new();
    let mut visits = 0;
    for &m in &cmobs {
        r.collect_refs(m, &mut referenced, &mut visited, &mut visits, 0);
    }
    let primary: Vec<u32> = r
        .refs(head, "OMFI:HEAD:PrimaryMobs")
        .into_iter()
        .filter(|m| cmobs.contains(m))
        .collect();
    let top: Vec<u32> = if primary.is_empty() {
        cmobs
            .iter()
            .copied()
            .filter(|m| r.uid(*m, "OMFI:MOBJ:MobID").is_none_or(|id| !referenced.contains(&id)))
            .collect()
    } else {
        primary
    };
    for m in top {
        // 구성 하나도 한도를 쓴다: 같은 것을 65,535번 적은 목록이 그만큼 구성을 만들지 않게.
        if r.budget == 0 && !r.doc.compositions.is_empty() {
            warn(r.warnings, t_dyn(BUDGET_WARNING));
            break;
        }
        let comp = r.composition(m);
        r.doc.compositions.push(comp);
        r.budget = r.budget.saturating_sub(1);
    }
    if r.doc.compositions.is_empty() {
        return Err(t!("파일에 시퀀스가 없습니다").into());
    }
    Ok(r.doc)
}

fn frame_rate(r: (i64, i64)) -> FrameRate {
    let fallback = FrameRate::new(25, 1).expect("valid");
    match (u32::try_from(r.0), u32::try_from(r.1)) {
        (Ok(n), Ok(d)) => FrameRate::new(n, d).unwrap_or(fallback),
        _ => fallback,
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl R<'_, '_> {
    fn class(&self, o: u32) -> [u8; 4] {
        self.c
            .get(o, "OMFI:OOBJ:ObjClass")
            .and_then(|v| v.get(..4).map(|b| [b[0], b[1], b[2], b[3]]))
            .unwrap_or(*b"????")
    }
    fn u32_of(&self, b: &[u8]) -> Option<u32> {
        let a: [u8; 4] = b.get(..4)?.try_into().ok()?;
        Some(if self.be {
            u32::from_be_bytes(a)
        } else {
            u32::from_le_bytes(a)
        })
    }
    fn i32(&self, o: u32, p: &str) -> Option<i64> {
        self.c
            .get(o, p)
            .and_then(|v| self.u32_of(&v))
            .map(|x| i64::from(x as i32))
    }
    fn u32(&self, o: u32, p: &str) -> Option<u32> {
        self.c.get(o, p).and_then(|v| self.u32_of(&v))
    }
    fn u16(&self, o: u32, p: &str) -> Option<u16> {
        let v = self.c.get(o, p)?;
        let a: [u8; 2] = v.get(..2)?.try_into().ok()?;
        Some(if self.be {
            u16::from_be_bytes(a)
        } else {
            u16::from_le_bytes(a)
        })
    }
    fn rational(&self, o: u32, p: &str) -> Option<(i64, i64)> {
        let v = self.c.get(o, p)?;
        self.rational_of(&v)
    }
    fn rational_of(&self, v: &[u8]) -> Option<(i64, i64)> {
        Some((
            i64::from(self.u32_of(v)? as i32),
            i64::from(self.u32_of(v.get(4..)?)? as i32),
        ))
    }
    fn rate(&self, o: u32, p: &str) -> Option<(i64, i64)> {
        self.rational(o, p).filter(|r| r.0 > 0 && r.1 > 0)
    }
    fn string(&self, o: u32, p: &str) -> Option<String> {
        self.c
            .get(o, p)
            .map(|v| String::from_utf8_lossy(&v).trim_end_matches('\0').to_string())
    }
    fn uid(&self, o: u32, p: &str) -> Option<Uid> {
        self.c
            .get(o, p)
            .and_then(|v| v.get(..12).and_then(|b| b.try_into().ok()))
    }
    fn r#ref(&self, o: u32, p: &str) -> Option<u32> {
        let v = self.c.get(o, p)?;
        let key = u32::from_be_bytes(v.get(..4)?.try_into().ok()?);
        Some(self.c.resolve(o, key))
    }
    fn refs(&self, o: u32, p: &str) -> Vec<u32> {
        let Some(v) = self.c.get(o, p) else {
            return Vec::new();
        };
        if v.len() < 2 {
            return Vec::new();
        }
        let n = usize::from(u16::from_be_bytes([v[0], v[1]]));
        v[2..]
            .as_chunks::<4>()
            .0
            .iter()
            .take(n)
            .map(|k| self.c.resolve(o, u32::from_be_bytes(*k)))
            .collect()
    }
    fn data_kind(&self, o: u32) -> String {
        self.r#ref(o, "OMFI:CPNT:DataKind")
            .and_then(|d| self.string(d, "OMFI:DDEF:DataKindID"))
            .unwrap_or_default()
    }
    fn len(&self, o: u32) -> i64 {
        self.i32(o, "OMFI:CPNT:Length").unwrap_or(0).max(0)
    }

    fn collect_refs(
        &self,
        o: u32,
        out: &mut HashSet<Uid>,
        visited: &mut HashSet<u32>,
        visits: &mut usize,
        depth: usize,
    ) {
        if depth > 64 || !visited.insert(o) || *visits >= MAX_REFERENCE_VISITS {
            return;
        }
        *visits += 1;
        if self.class(o) == *b"SCLP"
            && let Some(id) = self.uid(o, "OMFI:SCLP:SourceID")
        {
            out.insert(id);
        }
        for p in ["OMFI:MOBJ:Slots", "OMFI:SEQU:Components", "OMFI:EFFE:EffectSlots"] {
            for c in self.refs(o, p) {
                self.collect_refs(c, out, visited, visits, depth + 1);
            }
        }
        for p in ["OMFI:MSLT:Segment", "OMFI:ESLT:ArgValue"] {
            if let Some(c) = self.r#ref(o, p) {
                self.collect_refs(c, out, visited, visits, depth + 1);
            }
        }
    }

    fn composition(&mut self, m: u32) -> Composition {
        let name = self.string(m, "OMFI:MOBJ:Name").unwrap_or_else(|| "Sequence".into());
        let mut comp = Composition {
            name,
            rate: frame_rate((25, 1)),
            sample_rate: 48_000,
            width: 1920,
            height: 1080,
            start_tc: 0,
            drop: false,
            tracks: Vec::new(),
            markers: Vec::new(),
        };
        let mut na = 0;
        for s in self.refs(m, "OMFI:MOBJ:Slots") {
            if self.budget == 0 {
                warn(self.warnings, t_dyn(BUDGET_WARNING));
                break;
            }
            // 건너뛰는 슬롯도 한도를 쓴다.
            self.budget -= 1;
            let Some(seg) = self.r#ref(s, "OMFI:MSLT:Segment") else {
                continue;
            };
            let rate = self.rate(s, "OMFI:MSLT:EditRate").unwrap_or((25, 1));
            let kind = self.data_kind(seg);
            if self.class(seg) == *b"TCCP" || kind == "omfi:data:Timecode" {
                comp.rate = frame_rate(rate);
                if self.class(seg) == *b"TCCP" {
                    comp.start_tc = self.i32(seg, "OMFI:TCCP:Start").unwrap_or(0);
                    comp.drop = self
                        .c
                        .get(seg, "OMFI:TCCP:Drop")
                        .and_then(|v| v.first().copied())
                        .unwrap_or(0)
                        != 0;
                }
                continue;
            }
            match kind.as_str() {
                "omfi:data:Sound" => {}
                "omfi:data:Picture" | "omfi:data:PictureWithMatte" => {
                    warn(
                        self.warnings,
                        t!("OMF의 비디오 트랙은 가져오지 않았습니다(소리만 가져옵니다)."),
                    );
                    continue;
                }
                _ => continue,
            }
            if rate.1 == 1 && rate.0 >= 8000 {
                comp.sample_rate = rate.0 as u32;
            }
            let items = self.segment(seg, rate, 0);
            na += 1;
            let td = self.r#ref(s, "OMFI:MSLT:TrackDesc");
            let name = td
                .and_then(|t| self.string(t, "OMFI:TRKD:TrackName"))
                .unwrap_or_else(|| format!("A{na}"));
            let number = td.and_then(|t| self.u32(t, "OMFI:TRKD:PhysicalTrack")).unwrap_or(na);
            let channels = items
                .iter()
                .filter_map(|i| match i {
                    CItem::Clip(c) => self.doc.sources.get(c.source).map(|s| s.channels),
                    _ => None,
                })
                .max()
                .unwrap_or(1)
                .min(6);
            comp.tracks.push(CTrack {
                kind: CKind::Sound,
                name,
                number,
                channels,
                items,
            });
        }
        comp
    }

    fn segment(&mut self, seg: u32, rate: (i64, i64), depth: usize) -> Vec<CItem> {
        let len = units_to_ticks(self.len(seg), rate.0, rate.1);
        // 깊이만으로는 같은 컴포넌트를 층마다 여러 번 가리키는 그래프를 막지 못해서, 방문마다 문서의 한도를 쓴다.
        if self.budget == 0 {
            warn(self.warnings, t_dyn(BUDGET_WARNING));
            return vec![CItem::Filler(len)];
        }
        self.budget -= 1;
        if depth > 32 {
            return vec![CItem::Filler(len)];
        }
        match &self.class(seg) {
            b"SEQU" => {
                let mut out = Vec::new();
                let mut expanded = 0i64;
                for c in self.refs(seg, "OMFI:SEQU:Components") {
                    if self.budget == 0 {
                        // 나머지는 빈 곳 하나로 길이를 지킨다.
                        warn(self.warnings, t_dyn(BUDGET_WARNING));
                        let rest = self.len(seg).saturating_sub(expanded);
                        if rest > 0 {
                            out.push(CItem::Filler(units_to_ticks(rest, rate.0, rate.1)));
                        }
                        break;
                    }
                    expanded = expanded.saturating_add(self.len(c));
                    out.extend(self.segment(c, rate, depth + 1));
                }
                out
            }
            b"FILL" => vec![CItem::Filler(len)],
            b"SCLP" => vec![self.clip(seg, rate)],
            b"TRAN" => {
                let cut = units_to_ticks(self.i32(seg, "OMFI:TRAN:CutPoint").unwrap_or(0), rate.0, rate.1);
                let effect = self
                    .r#ref(seg, "OMFI:TRAN:Effect")
                    .and_then(|e| {
                        self.string(e, super::EFFECT_ID)
                            .or_else(|| self.string(e, "FilmCraft:EFFE:EffectID"))
                    })
                    .unwrap_or_else(|| "constant_power".into());
                vec![CItem::Transition(CTransition {
                    len,
                    cut: cut.clamp(0, len),
                    effect,
                })]
            }
            b"EFFE" => {
                let kind = self
                    .r#ref(seg, "OMFI:EFFE:EffectKind")
                    .and_then(|k| self.string(k, "OMFI:EDEF:EffectID"))
                    .unwrap_or_default();
                let slots = self.refs(seg, "OMFI:EFFE:EffectSlots");
                let arg = |r: &Self, id: i64| {
                    slots
                        .iter()
                        .copied()
                        .find(|&s| r.i32(s, "OMFI:ESLT:ArgID") == Some(id))
                        .and_then(|s| r.r#ref(s, "OMFI:ESLT:ArgValue"))
                };
                let gain_effect = kind == "omfi:effect:MonoAudioGain";
                let Some(input) = arg(self, -1).or_else(|| arg(self, 1).filter(|_| !gain_effect)) else {
                    return vec![CItem::Filler(len)];
                };
                let gain = if gain_effect {
                    arg(self, 1).and_then(|v| self.gain(v, len))
                } else {
                    warn(
                        self.warnings,
                        t!("OMF의 오디오 게인이 아닌 효과는 가져오지 않았습니다(입력만 썼습니다)."),
                    );
                    None
                };
                let mut items = self.segment(input, rate, depth + 1);
                if let (Some(g), [CItem::Clip(c)]) = (gain, items.as_mut_slice()) {
                    c.gain = Some(g);
                }
                items
            }
            _ => {
                warn(self.warnings, t!("읽지 못하는 OMF 조각은 빈 곳으로 가져왔습니다."));
                vec![CItem::Filler(len)]
            }
        }
    }

    fn amp(&self, v: &[u8]) -> Option<f64> {
        self.rational_of(v)
            .filter(|r| r.1 != 0)
            .map(|(n, d)| n as f64 / d as f64)
    }

    fn gain(&self, v: u32, len: i64) -> Option<Gain> {
        match &self.class(v) {
            b"CVAL" => self
                .c
                .get(v, "OMFI:CVAL:Value")
                .and_then(|d| self.amp(&d))
                .map(Gain::Constant),
            b"VVAL" => {
                let linear = self.u16(v, "OMFI:VVAL:Interpolation") != Some(1);
                let points: Vec<(i64, f64)> = self
                    .refs(v, "OMFI:VVAL:PointList")
                    .into_iter()
                    .filter_map(|p| {
                        let (n, d) = self.rational(p, "OMFI:CTLP:Time").filter(|r| r.1 != 0)?;
                        let a = self.c.get(p, "OMFI:CTLP:Value").and_then(|d| self.amp(&d))?;
                        let at = (i128::from(len) * i128::from(n) / i128::from(d))
                            .clamp(-i128::from(MAX_TIME), i128::from(MAX_TIME));
                        Some((at as i64, a))
                    })
                    .collect();
                (!points.is_empty()).then_some(Gain::Varying { linear, points })
            }
            _ => None,
        }
    }

    fn clip(&mut self, c: u32, rate: (i64, i64)) -> CItem {
        let len = units_to_ticks(self.len(c), rate.0, rate.1);
        let name = self
            .string(c, super::CLIP_NAME)
            .or_else(|| self.string(c, "FilmCraft:SCLP:ClipName"))
            .unwrap_or_default();
        let (Some(id), Some(track)) = (
            self.uid(c, "OMFI:SCLP:SourceID"),
            self.u32(c, "OMFI:SCLP:SourceTrackID"),
        ) else {
            return CItem::Filler(len);
        };
        if id == [0; 12] {
            return CItem::Filler(len);
        }
        // 시작은 가리키는 슬롯의 편집 단위다.
        let source_rate = self
            .mobs
            .get(&id)
            .and_then(|&m| self.slot_of(m, track))
            .and_then(|s| self.rate(s, "OMFI:MSLT:EditRate"))
            .unwrap_or(rate);
        let start = units_to_ticks(
            self.i32(c, "OMFI:SCLP:StartTime").unwrap_or(0),
            source_rate.0,
            source_rate.1,
        );
        match self.resolve(id, track, start, None, 0) {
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

    fn slot_of(&self, mob: u32, track: u32) -> Option<u32> {
        self.refs(mob, "OMFI:MOBJ:Slots").into_iter().find(|&s| {
            self.r#ref(s, "OMFI:MSLT:TrackDesc")
                .and_then(|t| self.u32(t, "OMFI:TRKD:TrackID"))
                == Some(track)
        })
    }

    /// `seg` 아래 첫 원본 클립(깊이 우선). 자기를 가리키는 시퀀스는 찾기를 끝낸다. 한도에 닿으면 `Err`.
    fn first_clip(&mut self, seg: u32) -> Result<Option<u32>, SearchLimit> {
        if let Some(found) = self.clip_search.get(&seg) {
            return *found;
        }
        let mut spent = 0;
        let found = if self.search_budget == 0 {
            Err(SearchLimit)
        } else {
            let visits = MAX_CLIP_SEARCH_VISITS.min(self.search_budget);
            let pending = MAX_CLIP_SEARCH_PENDING.min(self.search_budget);
            self.first_clip_within(seg, visits, pending, &mut spent)
        };
        self.search_budget = self.search_budget.saturating_sub(spent);
        self.clip_search.insert(seg, found);
        found
    }

    fn first_clip_within(
        &self,
        seg: u32,
        max_visits: usize,
        max_pending: usize,
        spent: &mut usize,
    ) -> Result<Option<u32>, SearchLimit> {
        let mut visited = HashSet::new();
        let mut todo = vec![seg];
        let mut queued = 1usize;
        let found = (|| {
            while let Some(seg) = todo.pop() {
                if !visited.insert(seg) {
                    continue;
                }
                if visited.len() > max_visits {
                    return Err(SearchLimit);
                }
                match &self.class(seg) {
                    b"SCLP" => return Ok(Some(seg)),
                    b"SEQU" => {
                        let comps = self.refs(seg, "OMFI:SEQU:Components");
                        queued = queued.saturating_add(comps.len());
                        if queued > max_pending {
                            return Err(SearchLimit);
                        }
                        todo.extend(comps.into_iter().rev());
                    }
                    _ => {}
                }
            }
            Ok(None)
        })();
        *spent = visited.len().saturating_add(queued);
        found
    }

    fn locator_path(&self, desc: u32) -> Option<PathBuf> {
        self.refs(desc, "OMFI:MDES:Locator").into_iter().find_map(|l| {
            let text = match &self.class(l) {
                b"UNXL" => self.string(l, "OMFI:UNXL:PathName"),
                b"DOSL" => self.string(l, "OMFI:DOSL:PathName"),
                b"MACL" => self.string(l, "OMFI:MACL:PathName"),
                b"TXTL" => self.string(l, "OMFI:TXTL:Name"),
                b"NETL" => self.string(l, "OMFI:NETL:URLString"),
                _ => None,
            }?;
            (!text.trim().is_empty()).then(|| url_to_path(&text, self.base))
        })
    }

    fn resolve(
        &mut self,
        id: Uid,
        track: u32,
        start: i64,
        master: Option<String>,
        depth: usize,
    ) -> Option<(usize, i64)> {
        if depth > 16 {
            return None;
        }
        let Some(&mob) = self.mobs.get(&id) else {
            warn(
                self.warnings,
                t!("파일에 없는 미디어를 가리키는 클립은 빈 곳으로 가져왔습니다."),
            );
            return None;
        };
        let slot = self.slot_of(mob, track)?;
        let rate = self.rate(slot, "OMFI:MSLT:EditRate").unwrap_or((48_000, 1));
        let seg = self.r#ref(slot, "OMFI:MSLT:Segment")?;
        match &self.class(mob) {
            b"MMOB" => {
                let key = master.unwrap_or_else(|| hex(&id));
                let clip = match self.first_clip(seg) {
                    Ok(c) => c?,
                    Err(SearchLimit) => {
                        warn(
                            self.warnings,
                            t!("원본 클립을 찾기에 너무 큰 마스터 몹은 빈 곳으로 가져왔습니다."),
                        );
                        return None;
                    }
                };
                let next = self.uid(clip, "OMFI:SCLP:SourceID")?;
                let next_track = self.u32(clip, "OMFI:SCLP:SourceTrackID")?;
                let inner_rate = self
                    .mobs
                    .get(&next)
                    .and_then(|&m| self.slot_of(m, next_track))
                    .and_then(|s| self.rate(s, "OMFI:MSLT:EditRate"))
                    .unwrap_or(rate);
                let inner = units_to_ticks(
                    self.i32(clip, "OMFI:SCLP:StartTime").unwrap_or(0),
                    inner_rate.0,
                    inner_rate.1,
                );
                let name = self.string(mob, "OMFI:MOBJ:Name").filter(|n| !n.is_empty());
                let r = self.resolve(next, next_track, start.saturating_add(inner), Some(key), depth + 1)?;
                if let Some(n) = name {
                    self.doc.sources[r.0].name = n;
                }
                Some(r)
            }
            b"SMOB" => {
                let desc = self.r#ref(mob, "OMFI:SMOB:MediaDescription")?;
                let sr = self.rate(desc, "OMFI:MDFL:SampleRate");
                if sr.is_none() && !self.media.contains_key(&id) {
                    return None; // 테이프·물리 원본
                }
                let key = master.unwrap_or_else(|| hex(&id));
                let skey = (id, track, key.clone());
                if let Some(&i) = self.sources.get(&skey) {
                    return Some((i, start));
                }
                let file_rate = sr.unwrap_or(rate);
                let length = units_to_ticks(
                    self.i32(desc, "OMFI:MDFL:Length").unwrap_or(0).max(0),
                    file_rate.0,
                    file_rate.1,
                );
                let summary = self
                    .c
                    .get(desc, "OMFI:WAVD:Summary")
                    .or_else(|| self.c.get(desc, "OMFI:AIFD:Summary"))
                    .unwrap_or_default();
                let fmt = pcm::parse_wav(&summary)
                    .or_else(|| pcm::parse_aiff(&summary))
                    .map(|(_, ch, sr, bits)| (u32::from(ch), sr, bits));
                let path = self.locator_path(desc);
                let sound_slots = self.refs(mob, "OMFI:MOBJ:Slots").len();
                let (file_channels, sample_rate, bits) = fmt.unwrap_or((1, file_rate.0 as u32, 16));
                let file_channels = file_channels.clamp(1, 64);
                // 여러 채널 파일의 슬롯 하나는 모든 채널이다. 슬롯이 여럿이거나 번호가 1보다 크면 채널 하나다.
                let channel = (file_channels > 1 && (sound_slots > 1 || track > 1))
                    .then(|| track.saturating_sub(1).min(file_channels - 1));
                let mut s = Source {
                    key,
                    name: self.string(mob, "OMFI:MOBJ:Name").unwrap_or_default(),
                    kind: CKind::Sound,
                    path,
                    channel,
                    channels: if channel.is_some() { 1 } else { file_channels },
                    file_channels,
                    width: 0,
                    height: 0,
                    frame_rate: frame_rate((25, 1)),
                    sample_rate,
                    bits: bits.clamp(8, 32),
                    length: length.clamp(0, MAX_TIME),
                    offset: 0,
                    embedded: None,
                };
                if let Some(&md) = self.media.get(&id) {
                    let prop = if self.class(md) == *b"AIFC" {
                        "OMFI:AIFC:Data"
                    } else {
                        "OMFI:WAVE:Data"
                    };
                    let size = self.c.len_of(md, prop);
                    let data = (size <= self.media_budget)
                        .then(|| self.c.get_large(md, prop, size))
                        .flatten();
                    self.media_budget = self.media_budget.saturating_sub(size);
                    match data
                        .as_deref()
                        .and_then(|d| pcm::parse_wav(d).or_else(|| pcm::parse_aiff(d)))
                    {
                        Some((pcm, ch, sr, b)) => {
                            s.embedded = Some(pcm);
                            s.file_channels = u32::from(ch);
                            s.channels = if s.channel.is_some() { 1 } else { u32::from(ch) };
                            s.sample_rate = sr;
                            s.bits = b;
                        }
                        None => warn(self.warnings, t!("읽지 못하는 형식의 OMF 안 소리는 건너뛰었습니다.")),
                    }
                }
                let i = self.doc.sources.len();
                self.doc.sources.push(s);
                self.sources.insert(skey, i);
                Some((i, start))
            }
            _ => {
                warn(self.warnings, t!("OMF의 중첩 시퀀스는 빈 곳으로 가져왔습니다."));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::bento::Writer;
    use super::*;

    fn obj(w: &mut Writer, class: &[u8; 4]) -> u32 {
        let id = w.new_object();
        w.set(id, "OMFI:OOBJ:ObjClass", "omfi:ClassID", class);
        id
    }

    fn list(w: &mut Writer, o: u32, p: &str, targets: &[u32]) {
        let mut v = (targets.len() as u16).to_be_bytes().to_vec();
        for t in targets {
            v.extend_from_slice(&t.to_be_bytes());
        }
        w.set(o, p, "omfi:ObjRefArray", &v);
    }

    fn reader<T>(bytes: &[u8], budget: usize, search_budget: usize, f: impl FnOnce(&mut R) -> T) -> (T, Vec<String>) {
        let c = Container::open(bytes).unwrap();
        let mut warnings = Vec::new();
        let mut r = R {
            c: &c,
            warnings: &mut warnings,
            base: Path::new("/"),
            be: true,
            mobs: HashMap::new(),
            media: HashMap::new(),
            doc: Document::default(),
            sources: HashMap::new(),
            budget,
            clip_search: HashMap::new(),
            search_budget,
            media_budget: bytes.len(),
        };
        let out = f(&mut r);
        (out, warnings)
    }

    #[test]
    fn clip_search_stops_at_its_limits() {
        let search = |visits: usize, pending: usize, build: &dyn Fn(&mut Writer) -> u32| {
            let mut w = Writer::new();
            let root = build(&mut w);
            let bytes = w.finish();
            reader(&bytes, 0, MAX_DOCUMENT_SEARCH_WORK, |r| {
                r.first_clip_within(root, visits, pending, &mut 0)
            })
            .0
        };
        assert!(matches!(
            search(10, 10, &|w| {
                let (s, c) = (obj(w, b"SEQU"), obj(w, b"SCLP"));
                list(w, s, "OMFI:SEQU:Components", &[c]);
                s
            }),
            Ok(Some(_))
        ));
        assert!(
            search(5, 1000, &|w| {
                let s = obj(w, b"SEQU");
                let f: Vec<u32> = (0..20).map(|_| obj(w, b"FILL")).collect();
                list(w, s, "OMFI:SEQU:Components", &f);
                s
            })
            .is_err()
        );
        assert!(
            search(1000, 500, &|w| {
                let f = obj(w, b"FILL");
                let inner: Vec<u32> = (0..20).map(|_| obj(w, b"SEQU")).collect();
                for &i in &inner {
                    list(w, i, "OMFI:SEQU:Components", &[f; 100]);
                }
                let s = obj(w, b"SEQU");
                list(w, s, "OMFI:SEQU:Components", &inner);
                s
            })
            .is_err()
        );
        assert_eq!(search(10, 10, &|w| obj(w, b"FILL")), Ok(None));
    }

    #[test]
    fn repeated_slots_and_compositions_spend_the_budget() {
        let mut w = Writer::new();
        let head = obj(&mut w, b"HEAD");
        let cm = obj(&mut w, b"CMOB");
        let dd = obj(&mut w, b"DDEF");
        w.set(dd, "OMFI:DDEF:DataKindID", "omfi:UniqueName", b"omfi:data:Sound\0");
        let fill = obj(&mut w, b"FILL");
        w.set(fill, "OMFI:CPNT:DataKind", "omfi:ObjRef", &dd.to_be_bytes());
        let slot = obj(&mut w, b"MSLT");
        w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &fill.to_be_bytes());
        list(&mut w, cm, "OMFI:MOBJ:Slots", &[slot; 200]);
        list(&mut w, head, "OMFI:HEAD:Mobs", &[cm]);
        list(&mut w, head, "OMFI:HEAD:PrimaryMobs", &[cm; 200]);
        let bytes = w.finish();
        let mut warnings = Vec::new();
        let doc = read_with_budget(&bytes, Path::new("/"), &mut warnings, 50).unwrap();
        let tracks: usize = doc.compositions.iter().map(|c| c.tracks.len()).sum();
        assert!(tracks <= 50, "{tracks} tracks from a budget of 50");
        assert!(doc.compositions.len() <= 2);
        assert!(warnings.iter().any(|w| w == BUDGET_WARNING));
    }

    #[test]
    fn depth_limited_components_spend_the_budget() {
        let mut w = Writer::new();
        let deep = obj(&mut w, b"SEQU");
        let chain: Vec<u32> = (0..33).map(|_| obj(&mut w, b"SEQU")).collect();
        for pair in chain.windows(2) {
            list(&mut w, pair[0], "OMFI:SEQU:Components", &[pair[1]]);
        }
        list(&mut w, chain[32], "OMFI:SEQU:Components", &[deep; 1000]);
        let bytes = w.finish();
        let (items, warnings) = reader(&bytes, 100, MAX_DOCUMENT_SEARCH_WORK, |r| {
            r.segment(chain[0], (48_000, 1), 0)
        });
        assert!(items.len() <= 100, "{} items from a budget of 100", items.len());
        assert!(warnings.iter().any(|w| w == BUDGET_WARNING));
    }

    #[test]
    fn clip_searches_share_a_document_budget() {
        let mut w = Writer::new();
        let fills: Vec<u32> = (0..50).map(|_| obj(&mut w, b"FILL")).collect();
        let shared = obj(&mut w, b"SEQU");
        list(&mut w, shared, "OMFI:SEQU:Components", &fills);
        let roots: Vec<u32> = (0..30).map(|_| obj(&mut w, b"SEQU")).collect();
        for &root in &roots {
            list(&mut w, root, "OMFI:SEQU:Components", &[shared]);
        }
        let bytes = w.finish();
        let all = |r: &mut R| roots.iter().map(|&root| r.first_clip(root)).collect::<Vec<_>>();
        let (results, _) = reader(&bytes, 0, 500, all);
        assert_eq!(results[0], Ok(None));
        assert!(results.iter().any(|r| r.is_err()));
        let (results, _) = reader(&bytes, 0, MAX_DOCUMENT_SEARCH_WORK, all);
        assert!(results.iter().all(|r| *r == Ok(None)));
    }
}
