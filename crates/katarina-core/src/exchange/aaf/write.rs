//! 구성 모델 → AAF 객체(craft-libs `craft-aaf`의 `aaf/write.rs`).
//!
//! 맨 위 구성 몹 하나(Edit Protocol 용도 "맨 위"): 슬롯 1은 타임코드, 그 뒤로 트랙마다 타임라인 슬롯(빈칸·원본
//! 클립·전환의 시퀀스), 마커가 있으면 이벤트 슬롯. 클립 볼륨은 원본 클립을 감싼 `MonoAudioGain` 연산 묶음이다.
//! 미디어마다 마스터 몹 하나와 에센스마다 파일 원본 몹 하나(CDCI·PCM 서술자, 파일을 가리키는 네트워크 위치나
//! 문서 안의 `EssenceData`).

use std::collections::HashMap;

use katarina_i18n::t;

use super::ids::{META_DICTIONARY, ROOT, cls, ddef, def, path, pid};
use super::store::{self, Auid, Obj, Value, rational, utf16z};
use crate::exchange::cfb::Version;
use crate::exchange::comp::{
    CItem, CKind, CMarker, Composition, Document, Source, fnv, ticks_to_units, timecode_base, warn,
};
use crate::exchange::{Gain, path_to_url};

/// 쓴 프로그램이 누구인지(`Identification` 객체).
pub(crate) struct Identity {
    pub company: &'static str,
    pub product: &'static str,
    pub version: &'static str,
    pub platform: &'static str,
    pub product_id: [u8; 16],
}

/// UMID 꼴의 몹 ID(SMPTE 330 기본 UMID): 레이블, 길이 0x13, 인스턴스 0, 재료 번호.
fn mob_id(seed: u64, n: u64) -> [u8; 32] {
    let mut id = [0u8; 32];
    id[..12].copy_from_slice(&[0x06, 0x0A, 0x2B, 0x34, 0x01, 0x01, 0x01, 0x05, 0x01, 0x01, 0x0F, 0x20]);
    id[12] = 0x13;
    let a = mix(seed ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let b = mix(a ^ 0xD6E8_FEB8_6659_FD93);
    id[16..24].copy_from_slice(&a.to_le_bytes());
    id[24..32].copy_from_slice(&b.to_le_bytes());
    // 재료 번호는 RFC 4122 v4 꼴(올바른 UUID).
    id[22] = (id[22] & 0x0F) | 0x40;
    id[24] = (id[24] & 0x3F) | 0x80;
    id
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 1970-01-01 00:00:00.00: 쓴 파일이 늘 같다.
fn timestamp() -> Vec<u8> {
    let mut v = 1970i16.to_le_bytes().to_vec();
    v.extend_from_slice(&[1, 1, 0, 0, 0, 0]);
    v
}

fn weak(path: [u16; 3], key: Auid) -> Value {
    Value::Weak(path.to_vec(), pid::IDENTIFICATION, key.to_vec())
}

fn data_def(kind: CKind) -> Auid {
    match kind {
        CKind::Picture => ddef::PICTURE,
        CKind::Sound => ddef::SOUND,
    }
}

/// 간접 값: 바이트 순서, 형식 ID, 값.
fn indirect(ty: Auid, v: &[u8]) -> Vec<u8> {
    let mut d = vec![0x4C];
    d.extend_from_slice(&ty);
    d.extend_from_slice(v);
    d
}

fn tagged(name: &str, value: &str) -> Obj {
    Obj::new(cls::TAGGED_VALUE)
        .data_prop(pid::TAG_NAME, utf16z(name))
        .data_prop(pid::TAG_VALUE, indirect(def::TYPE_STRING, &utf16z(value)))
}

fn gain_rational(g: f64) -> Vec<u8> {
    rational((g.max(0.0) * 65536.0).round().min(f64::from(i32::MAX)) as i64, 65536)
}

fn definition(class: Auid, id: Auid, name: &str) -> Obj {
    Obj::new(class)
        .data_prop(pid::IDENTIFICATION, id.to_vec())
        .data_prop(pid::NAME, utf16z(name))
        .data_prop(pid::DESCRIPTION, utf16z(""))
}

fn source_rate(s: &Source) -> (i64, i64) {
    match s.kind {
        CKind::Picture => (i64::from(s.frame_rate.num()), i64::from(s.frame_rate.den())),
        CKind::Sound => (i64::from(s.sample_rate.max(1)), 1),
    }
}

struct W<'a> {
    warnings: &'a mut Vec<String>,
    inexact: bool,
    seed: u64,
    next: u64,
    used_ops: Vec<Auid>,
    uses_varying: bool,
}

impl W<'_> {
    /// `t`의 `rate` 편집 단위.
    fn u(&mut self, t: i64, rate: (i64, i64)) -> i64 {
        let (n, exact) = ticks_to_units(t, rate.0, rate.1);
        self.inexact |= !exact;
        n
    }

    fn id(&mut self) -> [u8; 32] {
        self.next += 1;
        mob_id(self.seed, self.next)
    }

    fn uses(&mut self, op: Auid) {
        if !self.used_ops.contains(&op) {
            self.used_ops.push(op);
        }
    }
}

/// 원본 번호 → (마스터 몹 ID, 슬롯 ID).
type MasterRefs = HashMap<usize, ([u8; 32], u32)>;

/// 미디어 몹들, 에센스 데이터, 원본마다 가리킬 마스터 몹 슬롯.
fn write_media(doc: &Document, w: &mut W<'_>) -> (Vec<Obj>, Vec<Obj>, MasterRefs) {
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, s) in doc.sources.iter().enumerate() {
        match groups.iter_mut().find(|(key, _)| *key == s.key) {
            Some((_, members)) => members.push(i),
            None => groups.push((&s.key, vec![i])),
        }
    }
    let (mut mobs, mut essence, mut refs) = (Vec::new(), Vec::new(), HashMap::new());
    for (_, members) in groups {
        let master_id = w.id();
        // 파일 원본 몹: (경로, 문서 안이면 원본 번호, 종류, 채널 하나만 듣는지)마다 하나, 그 슬롯들. 채널을
        // 듣는 몹은 파일의 채널마다 슬롯을 둔다: 슬롯이 하나뿐인 여러 채널 파일은 모든 채널로 읽히기 때문이다.
        type FileKey = (Option<std::path::PathBuf>, usize, CKind, bool);
        let mut files: Vec<(FileKey, [u8; 32], Vec<Obj>, usize)> = Vec::new();
        let mut master_slots = Vec::new();
        for (k, &si) in members.iter().enumerate() {
            let s = &doc.sources[si];
            let rate = source_rate(s);
            let key = (
                s.path.clone(),
                if s.embedded.is_some() { si } else { usize::MAX },
                s.kind,
                s.channel.is_some(),
            );
            let file_slot = s.channel.map_or(1, |c| c + 1);
            let len = w.u(s.length, rate);
            let f = match files.iter().position(|f| f.0 == key) {
                Some(f) => f,
                None => {
                    let id = w.id();
                    files.push((key, id, Vec::new(), si));
                    files.len() - 1
                }
            };
            let wanted = if s.channel.is_some() {
                1..=s.file_channels.max(1)
            } else {
                1..=1
            };
            for n in wanted {
                if !files[f].2.iter().any(|slot| slot.u32(pid::SLOT_ID) == Some(n)) {
                    let clip = source_clip(s.kind, len, [0; 32], 0, 0);
                    files[f].2.push(timeline_slot(n, &slot_name(s.kind, n), n, rate, clip));
                }
            }
            let master_slot = k as u32 + 1;
            let clip = source_clip(s.kind, len, files[f].1, file_slot, 0);
            master_slots.push(timeline_slot(
                master_slot,
                &slot_name(s.kind, master_slot),
                master_slot,
                rate,
                clip,
            ));
            refs.insert(si, (master_id, master_slot));
        }
        let first = &doc.sources[members[0]];
        mobs.push(
            Obj::new(cls::MASTER_MOB)
                .data_prop(pid::MOB_ID, master_id.to_vec())
                .data_prop(pid::MOB_NAME, utf16z(&first.name))
                .data_prop(pid::MOB_LAST_MODIFIED, timestamp())
                .data_prop(pid::MOB_CREATION_TIME, timestamp())
                .with(pid::SLOTS, Value::StrongVec(master_slots)),
        );
        for (_, file_id, slots, si) in files {
            let s = &doc.sources[si];
            let desc = descriptor(w, s);
            mobs.push(
                Obj::new(cls::SOURCE_MOB)
                    .data_prop(pid::MOB_ID, file_id.to_vec())
                    .data_prop(pid::MOB_NAME, utf16z(&s.name))
                    .data_prop(pid::MOB_LAST_MODIFIED, timestamp())
                    .data_prop(pid::MOB_CREATION_TIME, timestamp())
                    .with(pid::SLOTS, Value::StrongVec(slots))
                    .with(pid::ESSENCE_DESCRIPTION, Value::Strong(Box::new(desc))),
            );
            if let Some(data) = &s.embedded {
                essence.push(
                    Obj::new(cls::ESSENCE_DATA)
                        .data_prop(pid::ESSENCE_MOB_ID, file_id.to_vec())
                        .with(pid::ESSENCE_STREAM, Value::Stream(data.clone())),
                );
            }
        }
    }
    (mobs, essence, refs)
}

/// 문서의 첫 구성을 AAF 파일로. 편집 단위에 놓이지 않은 시간은 반올림하고 알린다.
pub(crate) fn write(
    doc: &Document,
    version: Version,
    identity: &Identity,
    warnings: &mut Vec<String>,
) -> Result<Vec<u8>, String> {
    let comp = doc.compositions.first().ok_or(t!("쓸 시퀀스가 없습니다"))?;
    let mut seed = fnv(comp.name.as_bytes(), 0xCBF2_9CE4_8422_2325);
    for s in &doc.sources {
        let path = s.path.as_deref().map(|p| p.to_string_lossy()).unwrap_or_default();
        seed = fnv(path.as_bytes(), fnv(s.key.as_bytes(), seed));
    }
    seed = fnv(&(comp.tracks.len() as u64).to_le_bytes(), seed);
    let mut w = W {
        warnings,
        inexact: false,
        seed,
        next: 0,
        used_ops: Vec::new(),
        uses_varying: false,
    };
    let (mut mobs, essence, refs) = write_media(doc, &mut w);
    let comp_id = w.id();
    let comp_mob = composition(&mut w, doc, &refs, comp, comp_id);
    mobs.insert(0, comp_mob);
    if w.inexact {
        warn(w.warnings, t!("편집 단위에 놓이지 않은 시간은 반올림했습니다."));
    }

    // 사전
    let ddefs = [
        (ddef::PICTURE, "Picture"),
        (ddef::SOUND, "Sound"),
        (ddef::TIMECODE, "Timecode"),
        (ddef::DESCRIPTIVE_METADATA, "DescriptiveMetadata"),
    ]
    .into_iter()
    .map(|(id, name)| definition(cls::DATA_DEFINITION, id, name))
    .collect();
    let mut opdefs = Vec::new();
    for op in &w.used_ops {
        let (name, dd, inputs) = match *op {
            x if x == def::VIDEO_DISSOLVE => ("Video Dissolve", ddef::PICTURE, 2i32),
            x if x == def::VIDEO_FADE_TO_BLACK => ("Video Fade To Black", ddef::PICTURE, 1),
            x if x == def::SMPTE_VIDEO_WIPE => ("SMPTE Video Wipe", ddef::PICTURE, 2),
            x if x == def::MONO_AUDIO_DISSOLVE => ("Mono Audio Dissolve", ddef::SOUND, 2),
            _ => ("Mono Audio Gain", ddef::SOUND, 1),
        };
        let params: Vec<Vec<u8>> = if *op == def::MONO_AUDIO_GAIN {
            vec![def::PARAM_AMPLITUDE.to_vec()]
        } else if *op == def::VIDEO_DISSOLVE {
            vec![def::PARAM_LEVEL.to_vec()]
        } else {
            Vec::new()
        };
        let mut o = definition(cls::OPERATION_DEFINITION, *op, name)
            .with(pid::OPDEF_DATA_DEFINITION, weak(path::DATA_DEFS, dd))
            .data_prop(pid::OPDEF_IS_TIME_WARP, vec![0])
            .data_prop(pid::OPDEF_NUMBER_INPUTS, inputs.to_le_bytes().to_vec());
        if !params.is_empty() {
            o.set(
                pid::OPDEF_PARAMETERS_DEFINED,
                Value::WeakVec(path::PARAMETER_DEFS.to_vec(), pid::IDENTIFICATION, params),
            );
        }
        opdefs.push(o);
    }
    let pdefs = vec![
        definition(cls::PARAMETER_DEFINITION, def::PARAM_LEVEL, "Level")
            .data_prop(pid::PARAMDEF_DISPLAY_UNITS, utf16z("")),
        definition(cls::PARAMETER_DEFINITION, def::PARAM_AMPLITUDE, "Amplitude")
            .data_prop(pid::PARAMDEF_DISPLAY_UNITS, utf16z("")),
    ];
    let cdefs = vec![
        definition(cls::CONTAINER_DEFINITION, def::CONTAINER_EXTERNAL, "External Container"),
        definition(cls::CONTAINER_DEFINITION, def::CONTAINER_AAF, "AAF Container"),
    ];
    let mut dict = Obj::new(cls::DICTIONARY)
        .with(pid::DATA_DEFINITIONS, Value::StrongSet(ddefs, pid::IDENTIFICATION))
        .with(pid::PARAMETER_DEFINITIONS, Value::StrongSet(pdefs, pid::IDENTIFICATION))
        .with(pid::CONTAINER_DEFINITIONS, Value::StrongSet(cdefs, pid::IDENTIFICATION));
    if !opdefs.is_empty() {
        dict.set(
            pid::OPERATION_DEFINITIONS,
            Value::StrongSet(opdefs, pid::IDENTIFICATION),
        );
    }
    if w.uses_varying || !w.used_ops.is_empty() {
        let idefs = vec![
            definition(cls::INTERPOLATION_DEFINITION, def::INTERP_LINEAR, "Linear"),
            definition(cls::INTERPOLATION_DEFINITION, def::INTERP_CONSTANT, "Constant"),
        ];
        dict.set(
            pid::INTERPOLATION_DEFINITIONS,
            Value::StrongSet(idefs, pid::IDENTIFICATION),
        );
    }
    let mut content = Obj::new(cls::CONTENT_STORAGE).with(pid::MOBS, Value::StrongSet(mobs, pid::MOB_ID));
    if !essence.is_empty() {
        content.set(pid::ESSENCE_DATA, Value::StrongSet(essence, pid::ESSENCE_MOB_ID));
    }
    let ident = Obj::new(cls::IDENTIFICATION)
        .data_prop(pid::COMPANY_NAME, utf16z(identity.company))
        .data_prop(pid::PRODUCT_NAME, utf16z(identity.product))
        .data_prop(pid::PRODUCT_VERSION_STRING, utf16z(identity.version))
        .data_prop(pid::PRODUCT_ID, identity.product_id.to_vec())
        .data_prop(pid::DATE, timestamp())
        .data_prop(pid::PLATFORM, utf16z(identity.platform))
        .data_prop(pid::GENERATION_AUID, mob_id(seed, 0)[16..].to_vec());
    let header = Obj::new(cls::HEADER)
        .data_prop(pid::BYTE_ORDER, 0x4949i16.to_le_bytes().to_vec())
        .data_prop(pid::LAST_MODIFIED, timestamp())
        .data_prop(pid::VERSION, vec![1, 1])
        .data_prop(pid::OBJECT_MODEL_VERSION, 1u32.to_le_bytes().to_vec())
        .data_prop(pid::OPERATIONAL_PATTERN, def::OP_EDIT_PROTOCOL.to_vec())
        .with(pid::CONTENT, Value::Strong(Box::new(content)))
        .with(pid::DICTIONARY, Value::Strong(Box::new(dict)))
        .with(pid::IDENTIFICATION_LIST, Value::StrongVec(vec![ident]));
    // 메타 사전은 기본 객체 모델의 확장만 담는다. 여기서 쓰는 것은 모두 기본이라 클래스·형식 정의 집합은 비어
    // 있지만, 그것을 읽는 프로그램(pyaaf2)을 위해 집합은 둔다.
    let meta = Obj::new(META_DICTIONARY)
        .with(
            pid::META_CLASS_DEFINITIONS,
            Value::StrongSet(Vec::new(), pid::META_IDENTIFICATION),
        )
        .with(
            pid::META_TYPE_DEFINITIONS,
            Value::StrongSet(Vec::new(), pid::META_IDENTIFICATION),
        );
    let root = Obj::new(ROOT)
        .with(pid::ROOT_META_DICTIONARY, Value::Strong(Box::new(meta)))
        .with(pid::ROOT_HEADER, Value::Strong(Box::new(header)));
    store::write(&root, version)
}

/// 구성 몹: 슬롯 1은 타임코드, 트랙은 슬롯 2부터.
fn composition(w: &mut W<'_>, doc: &Document, refs: &MasterRefs, comp: &Composition, id: [u8; 32]) -> Obj {
    let comp_rate = (i64::from(comp.rate.num()), i64::from(comp.rate.den()));
    let total = comp
        .tracks
        .iter()
        .map(|t| crate::exchange::comp::track_length(&t.items))
        .max()
        .unwrap_or(0);
    let total_units = w.u(total, comp_rate);
    let mut slots = vec![timeline_slot(
        1,
        "TC1",
        0,
        comp_rate,
        Obj::new(cls::TIMECODE)
            .with(pid::DATA_DEFINITION, weak(path::DATA_DEFS, ddef::TIMECODE))
            .data_prop(pid::LENGTH, total_units.to_le_bytes().to_vec())
            .data_prop(pid::TC_START, comp.start_tc.to_le_bytes().to_vec())
            .data_prop(
                pid::TC_FPS,
                (timecode_base(comp.rate).clamp(1, i64::from(u16::MAX)) as u16)
                    .to_le_bytes()
                    .to_vec(),
            )
            .data_prop(pid::TC_DROP, vec![u8::from(comp.drop)]),
    )];
    let mut slot_id = 2u32;
    for t in &comp.tracks {
        let rate = match t.kind {
            CKind::Picture => comp_rate,
            CKind::Sound => (i64::from(comp.sample_rate.max(1)), 1),
        };
        let dd = data_def(t.kind);
        let mut comps = Vec::new();
        let mut cursor = 0i64;
        for it in &t.items {
            match it {
                CItem::Filler(l) => {
                    let n = w.u(cursor + l, rate) - w.u(cursor, rate);
                    cursor += l;
                    comps.push(
                        Obj::new(cls::FILLER)
                            .with(pid::DATA_DEFINITION, weak(path::DATA_DEFS, dd))
                            .data_prop(pid::LENGTH, n.to_le_bytes().to_vec()),
                    );
                }
                CItem::Clip(c) => {
                    let n = w.u(cursor + c.len, rate) - w.u(cursor, rate);
                    let s = &doc.sources[c.source];
                    let (mid, mslot) = refs.get(&c.source).copied().unwrap_or(([0; 32], 0));
                    // 시작은 가리키는 슬롯(마스터 몹, 에센스의 레이트)의 편집 단위다.
                    let start = w.u(c.start, source_rate(s));
                    let mut sc = source_clip(t.kind, n, mid, mslot, start);
                    if !c.name.is_empty() && c.name != s.name {
                        sc.set(
                            pid::COMPONENT_USER_COMMENTS,
                            Value::StrongVec(vec![tagged("Clip Name", &c.name)]),
                        );
                    }
                    let seg = match (&c.gain, t.kind) {
                        (Some(g), CKind::Sound) => {
                            w.uses(def::MONO_AUDIO_GAIN);
                            let param = match g {
                                Gain::Constant(a) => Obj::new(cls::CONSTANT_VALUE)
                                    .data_prop(pid::PARAMETER_DEFINITION, def::PARAM_AMPLITUDE.to_vec())
                                    .data_prop(pid::CONSTANT_VALUE, indirect(def::TYPE_RATIONAL, &gain_rational(*a))),
                                Gain::Varying { linear, points } => {
                                    w.uses_varying = true;
                                    let pts = points
                                        .iter()
                                        .map(|(off, a)| {
                                            let o = w.u(cursor + off, rate) - w.u(cursor, rate);
                                            Obj::new(cls::CONTROL_POINT)
                                                .data_prop(pid::CP_TIME, rational(o, n.max(1)))
                                                .data_prop(
                                                    pid::CP_VALUE,
                                                    indirect(def::TYPE_RATIONAL, &gain_rational(*a)),
                                                )
                                                .data_prop(pid::CP_EDIT_HINT, vec![0])
                                        })
                                        .collect();
                                    let interp = if *linear {
                                        def::INTERP_LINEAR
                                    } else {
                                        def::INTERP_CONSTANT
                                    };
                                    Obj::new(cls::VARYING_VALUE)
                                        .data_prop(pid::PARAMETER_DEFINITION, def::PARAM_AMPLITUDE.to_vec())
                                        .with(pid::INTERPOLATION, weak(path::INTERPOLATION_DEFS, interp))
                                        .with(pid::POINT_LIST, Value::StrongVec(pts))
                                }
                            };
                            Obj::new(cls::OPERATION_GROUP)
                                .with(pid::DATA_DEFINITION, weak(path::DATA_DEFS, dd))
                                .data_prop(pid::LENGTH, n.to_le_bytes().to_vec())
                                .with(pid::OPERATION, weak(path::OPERATION_DEFS, def::MONO_AUDIO_GAIN))
                                .with(pid::INPUT_SEGMENTS, Value::StrongVec(vec![sc]))
                                .with(pid::PARAMETERS, Value::StrongVec(vec![param]))
                        }
                        _ => sc,
                    };
                    comps.push(seg);
                    cursor += c.len;
                }
                CItem::Transition(x) => {
                    let ts = cursor - x.len;
                    let n = w.u(cursor, rate) - w.u(ts, rate);
                    let cut = w.u(ts + x.cut, rate) - w.u(ts, rate);
                    cursor = ts;
                    let op = transition_op(t.kind, &x.effect);
                    w.uses(op);
                    let mut og = Obj::new(cls::OPERATION_GROUP)
                        .with(pid::DATA_DEFINITION, weak(path::DATA_DEFS, dd))
                        .data_prop(pid::LENGTH, n.to_le_bytes().to_vec())
                        .with(pid::OPERATION, weak(path::OPERATION_DEFS, op))
                        .with(
                            pid::COMPONENT_USER_COMMENTS,
                            Value::StrongVec(vec![tagged(super::EFFECT_TAG, &x.effect)]),
                        );
                    if op == def::VIDEO_DISSOLVE {
                        w.uses_varying = true;
                        let pts = [(0, 0), (1, 1)]
                            .iter()
                            .map(|&(t, v)| {
                                Obj::new(cls::CONTROL_POINT)
                                    .data_prop(pid::CP_TIME, rational(t, 1))
                                    .data_prop(pid::CP_VALUE, indirect(def::TYPE_RATIONAL, &rational(v, 1)))
                                    .data_prop(pid::CP_EDIT_HINT, vec![0])
                            })
                            .collect();
                        og.set(
                            pid::PARAMETERS,
                            Value::StrongVec(vec![
                                Obj::new(cls::VARYING_VALUE)
                                    .data_prop(pid::PARAMETER_DEFINITION, def::PARAM_LEVEL.to_vec())
                                    .with(pid::INTERPOLATION, weak(path::INTERPOLATION_DEFS, def::INTERP_LINEAR))
                                    .with(pid::POINT_LIST, Value::StrongVec(pts)),
                            ]),
                        );
                    }
                    comps.push(
                        Obj::new(cls::TRANSITION)
                            .with(pid::DATA_DEFINITION, weak(path::DATA_DEFS, dd))
                            .data_prop(pid::LENGTH, n.to_le_bytes().to_vec())
                            .data_prop(pid::CUT_POINT, cut.to_le_bytes().to_vec())
                            .with(pid::OPERATION_GROUP, Value::Strong(Box::new(og))),
                    );
                }
            }
        }
        let len: i64 = comps
            .iter()
            .map(|c| {
                let l = c.i64(pid::LENGTH).unwrap_or(0);
                if c.class == cls::TRANSITION { -l } else { l }
            })
            .sum();
        let seq = Obj::new(cls::SEQUENCE)
            .with(pid::DATA_DEFINITION, weak(path::DATA_DEFS, dd))
            .data_prop(pid::LENGTH, len.to_le_bytes().to_vec())
            .with(pid::COMPONENTS, Value::StrongVec(comps));
        slots.push(timeline_slot(slot_id, &t.name, t.number, rate, seq));
        slot_id += 1;
    }
    if !comp.markers.is_empty() {
        slots.push(event_slot(w, slot_id, comp_rate, &comp.markers));
    }
    Obj::new(cls::COMPOSITION_MOB)
        .data_prop(pid::MOB_ID, id.to_vec())
        .data_prop(pid::MOB_NAME, utf16z(&comp.name))
        .data_prop(pid::MOB_LAST_MODIFIED, timestamp())
        .data_prop(pid::MOB_CREATION_TIME, timestamp())
        .data_prop(pid::USAGE_CODE, def::USAGE_TOP_LEVEL.to_vec())
        .with(pid::SLOTS, Value::StrongVec(slots))
        .with(
            pid::MOB_USER_COMMENTS,
            Value::StrongVec(vec![
                tagged(super::FRAME_SIZE_TAG, &format!("{}x{}", comp.width, comp.height)),
                tagged(super::SAMPLE_RATE_TAG, &comp.sample_rate.to_string()),
            ]),
        )
}

fn slot_name(kind: CKind, n: u32) -> String {
    match kind {
        CKind::Picture => format!("V{n}"),
        CKind::Sound => format!("A{n}"),
    }
}

fn timeline_slot(id: u32, name: &str, number: u32, rate: (i64, i64), segment: Obj) -> Obj {
    let mut o = Obj::new(cls::TIMELINE_MOB_SLOT)
        .data_prop(pid::SLOT_ID, id.to_le_bytes().to_vec())
        .data_prop(pid::SLOT_NAME, utf16z(name))
        .data_prop(pid::EDIT_RATE, rational(rate.0, rate.1))
        .data_prop(pid::ORIGIN, 0i64.to_le_bytes().to_vec())
        .with(pid::SEGMENT, Value::Strong(Box::new(segment)));
    if number > 0 {
        o.set(pid::PHYSICAL_TRACK_NUMBER, Value::Data(number.to_le_bytes().to_vec()));
    }
    o
}

fn source_clip(kind: CKind, len: i64, source: [u8; 32], slot: u32, start: i64) -> Obj {
    Obj::new(cls::SOURCE_CLIP)
        .with(pid::DATA_DEFINITION, weak(path::DATA_DEFS, data_def(kind)))
        .data_prop(pid::LENGTH, len.to_le_bytes().to_vec())
        .data_prop(pid::SOURCE_ID, source.to_vec())
        .data_prop(pid::SOURCE_MOB_SLOT_ID, slot.to_le_bytes().to_vec())
        .data_prop(pid::START_TIME, start.to_le_bytes().to_vec())
}

fn event_slot(w: &mut W<'_>, id: u32, rate: (i64, i64), markers: &[CMarker]) -> Obj {
    let comps = markers
        .iter()
        .map(|m| {
            let pos = w.u(m.start, rate);
            let len = w.u(m.start + m.duration, rate) - pos;
            let mut tags = vec![tagged("Name", &m.name), tagged("Comment", &m.comment)];
            if let Some(c) = &m.color {
                tags.push(tagged("Color", c));
            }
            let comment = if m.comment.is_empty() { &m.name } else { &m.comment };
            Obj::new(cls::COMMENT_MARKER)
                .with(pid::DATA_DEFINITION, weak(path::DATA_DEFS, ddef::DESCRIPTIVE_METADATA))
                .data_prop(pid::LENGTH, len.to_le_bytes().to_vec())
                .data_prop(pid::POSITION, pos.to_le_bytes().to_vec())
                .data_prop(pid::COMMENT, utf16z(comment))
                .with(pid::COMPONENT_USER_COMMENTS, Value::StrongVec(tags))
        })
        .collect();
    Obj::new(cls::EVENT_MOB_SLOT)
        .data_prop(pid::SLOT_ID, id.to_le_bytes().to_vec())
        .data_prop(pid::SLOT_NAME, utf16z("Markers"))
        .data_prop(pid::EVENT_EDIT_RATE, rational(rate.0, rate.1))
        .with(
            pid::SEGMENT,
            Value::Strong(Box::new(
                Obj::new(cls::SEQUENCE)
                    .with(pid::DATA_DEFINITION, weak(path::DATA_DEFS, ddef::DESCRIPTIVE_METADATA))
                    .with(pid::COMPONENTS, Value::StrongVec(comps)),
            )),
        )
}

fn transition_op(kind: CKind, effect: &str) -> Auid {
    match kind {
        CKind::Sound => def::MONO_AUDIO_DISSOLVE,
        CKind::Picture => match effect {
            "dip_to_black" => def::VIDEO_FADE_TO_BLACK,
            e if e.contains("wipe") => def::SMPTE_VIDEO_WIPE,
            _ => def::VIDEO_DISSOLVE,
        },
    }
}

fn descriptor(w: &mut W<'_>, s: &Source) -> Obj {
    let rate = source_rate(s);
    let len = w.u(s.length, rate);
    let container = if s.embedded.is_some() {
        def::CONTAINER_AAF
    } else {
        def::CONTAINER_EXTERNAL
    };
    let mut d = match s.kind {
        CKind::Picture => {
            let mut line_map = 2u32.to_le_bytes().to_vec();
            line_map.extend_from_slice(&4u32.to_le_bytes());
            line_map.extend_from_slice(&0i32.to_le_bytes());
            line_map.extend_from_slice(&0i32.to_le_bytes());
            Obj::new(cls::CDCI_DESCRIPTOR)
                .data_prop(pid::STORED_WIDTH, s.width.to_le_bytes().to_vec())
                .data_prop(pid::STORED_HEIGHT, s.height.to_le_bytes().to_vec())
                .data_prop(pid::FRAME_LAYOUT, vec![0])
                .data_prop(
                    pid::IMAGE_ASPECT_RATIO,
                    rational(i64::from(s.width.max(1)), i64::from(s.height.max(1))),
                )
                .data_prop(pid::VIDEO_LINE_MAP, line_map)
                .data_prop(pid::COMPONENT_WIDTH, 8u32.to_le_bytes().to_vec())
                .data_prop(pid::HORIZONTAL_SUBSAMPLING, 2u32.to_le_bytes().to_vec())
        }
        CKind::Sound => {
            let block = s.file_channels.max(1).saturating_mul(u32::from(s.bits).div_ceil(8));
            Obj::new(cls::PCM_DESCRIPTOR)
                .data_prop(pid::AUDIO_SAMPLING_RATE, rational(i64::from(s.sample_rate), 1))
                .data_prop(pid::LOCKED, vec![1])
                .data_prop(pid::CHANNELS, s.file_channels.max(1).to_le_bytes().to_vec())
                .data_prop(pid::QUANTIZATION_BITS, u32::from(s.bits).to_le_bytes().to_vec())
                .data_prop(
                    pid::BLOCK_ALIGN,
                    u16::try_from(block).unwrap_or(u16::MAX).to_le_bytes().to_vec(),
                )
                .data_prop(
                    pid::AVERAGE_BPS,
                    block.saturating_mul(s.sample_rate).to_le_bytes().to_vec(),
                )
        }
    };
    d.set(pid::SAMPLE_RATE, Value::Data(rational(rate.0, rate.1)));
    d.set(pid::FILE_LENGTH, Value::Data(len.to_le_bytes().to_vec()));
    d.set(pid::CONTAINER_FORMAT, weak(path::CONTAINER_DEFS, container));
    if let Some(p) = &s.path {
        let url = path_to_url(p, false);
        d.set(
            pid::LOCATOR,
            Value::StrongVec(vec![
                Obj::new(cls::NETWORK_LOCATOR).data_prop(pid::URL_STRING, utf16z(&url)),
            ]),
        );
    }
    d
}
