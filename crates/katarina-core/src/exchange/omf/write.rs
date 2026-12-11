//! 구성 모델 → Bento 그릇 안의 OMF 2.0 객체(craft-libs `craft-aaf`의 `omf/write.rs`).

use std::collections::HashMap;

use katarina_i18n::t;

use super::bento;
use crate::exchange::comp::{CItem, CKind, Document, Source, fnv, ticks_to_units, timecode_base, track_length, warn};
use crate::exchange::{Gain, path_to_url, pcm};

/// OMF 몹 ID(`omfi:UID`): 접두, 주, 부.
type Uid = [u8; 12];

fn uid(prefix: u32, major: u32, minor: u32) -> Uid {
    let mut u = [0u8; 12];
    u[..4].copy_from_slice(&prefix.to_be_bytes());
    u[4..8].copy_from_slice(&major.to_be_bytes());
    u[8..].copy_from_slice(&minor.to_be_bytes());
    u
}

struct W<'a> {
    b: bento::Writer,
    refs: HashMap<u32, Vec<u32>>,
    ddefs: HashMap<&'static str, u32>,
    edefs: HashMap<&'static str, u32>,
    defs: Vec<u32>,
    warnings: &'a mut Vec<String>,
    inexact: bool,
}

fn rational(n: i64, d: i64) -> Vec<u8> {
    let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let mut v = clamp(n).to_be_bytes().to_vec();
    v.extend_from_slice(&clamp(d).to_be_bytes());
    v
}

fn cstr(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn amp(a: f64) -> Vec<u8> {
    rational((a.max(0.0) * 65536.0).round().min(f64::from(i32::MAX)) as i64, 65536)
}

impl W<'_> {
    fn obj(&mut self, class: &[u8; 4]) -> u32 {
        let id = self.b.new_object();
        self.b.set(id, "OMFI:OOBJ:ObjClass", "omfi:ClassID", class);
        id
    }
    fn str(&mut self, o: u32, p: &str, v: &str) {
        self.b.set(o, p, "omfi:String", &cstr(v));
    }
    fn i32(&mut self, o: u32, p: &str, ty: &str, v: i64) {
        if v > i64::from(i32::MAX) || v < i64::from(i32::MIN) {
            warn(self.warnings, t!("OMF의 32비트 위치에 들지 않는 시간은 잘랐습니다."));
        }
        let v = v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        self.b.set(o, p, ty, &v.to_be_bytes());
    }
    fn r#ref(&mut self, o: u32, p: &str, target: u32) {
        self.b.set(o, p, "omfi:ObjRef", &target.to_be_bytes());
        self.refs.entry(o).or_default().push(target);
    }
    fn refs(&mut self, o: u32, p: &str, targets: &[u32]) {
        let mut v = (targets.len() as u16).to_be_bytes().to_vec();
        for t in targets {
            v.extend_from_slice(&t.to_be_bytes());
        }
        self.b.set(o, p, "omfi:ObjRefArray", &v);
        self.refs.entry(o).or_default().extend_from_slice(targets);
    }
    fn u(&mut self, t: i64, rate: (i64, i64)) -> i64 {
        let (n, exact) = ticks_to_units(t, rate.0, rate.1);
        self.inexact |= !exact;
        n
    }
    fn ddef(&mut self, kind: &'static str) -> u32 {
        if let Some(&d) = self.ddefs.get(kind) {
            return d;
        }
        let d = self.obj(b"DDEF");
        self.b.set(d, "OMFI:DDEF:DataKindID", "omfi:UniqueName", &cstr(kind));
        self.ddefs.insert(kind, d);
        self.defs.push(d);
        d
    }
    fn edef(&mut self, id: &'static str, name: &str) -> u32 {
        if let Some(&d) = self.edefs.get(id) {
            return d;
        }
        let d = self.obj(b"EDEF");
        self.b.set(d, "OMFI:EDEF:EffectID", "omfi:UniqueName", &cstr(id));
        self.str(d, "OMFI:EDEF:EffectName", name);
        self.b
            .set(d, "OMFI:EDEF:Bypass", "omfi:ArgIDType", &(-1i32).to_be_bytes());
        self.edefs.insert(id, d);
        self.defs.push(d);
        d
    }
    fn cpnt(&mut self, o: u32, kind: &'static str, len: i64) {
        let d = self.ddef(kind);
        self.r#ref(o, "OMFI:CPNT:DataKind", d);
        self.i32(o, "OMFI:CPNT:Length", "omfi:Length32", len);
    }
    fn mob(&mut self, class: &[u8; 4], id: Uid, name: &str, slots: &[u32]) -> u32 {
        let m = self.obj(class);
        self.b.set(m, "OMFI:MOBJ:MobID", "omfi:UID", &id);
        self.str(m, "OMFI:MOBJ:Name", name);
        self.refs(m, "OMFI:MOBJ:Slots", slots);
        self.b
            .set(m, "OMFI:MOBJ:LastModified", "omfi:TimeStamp", &[0, 0, 0, 0, 1]);
        self.b
            .set(m, "OMFI:MOBJ:CreationTime", "omfi:TimeStamp", &[0, 0, 0, 0, 1]);
        m
    }
    fn slot(&mut self, rate: (i64, i64), segment: u32, track_id: u32, name: &str, physical: u32) -> u32 {
        let t = self.obj(b"TRKD");
        self.i32(t, "OMFI:TRKD:Origin", "omfi:Position32", 0);
        self.b
            .set(t, "OMFI:TRKD:TrackID", "omfi:UInt32", &track_id.to_be_bytes());
        self.str(t, "OMFI:TRKD:TrackName", name);
        if physical > 0 {
            self.b
                .set(t, "OMFI:TRKD:PhysicalTrack", "omfi:UInt32", &physical.to_be_bytes());
        }
        let s = self.obj(b"MSLT");
        self.b
            .set(s, "OMFI:MSLT:EditRate", "omfi:Rational", &rational(rate.0, rate.1));
        self.r#ref(s, "OMFI:MSLT:Segment", segment);
        self.r#ref(s, "OMFI:MSLT:TrackDesc", t);
        s
    }
    fn sclp(&mut self, len: i64, source: Uid, track: u32, start: i64) -> u32 {
        let c = self.obj(b"SCLP");
        self.cpnt(c, "omfi:data:Sound", len);
        self.b.set(c, "OMFI:SCLP:SourceID", "omfi:UID", &source);
        self.b
            .set(c, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &track.to_be_bytes());
        self.i32(c, "OMFI:SCLP:StartTime", "omfi:Position32", start);
        c
    }
    fn value(&mut self, len: i64, g: &Gain, rate: (i64, i64), base: i64) -> u32 {
        match g {
            Gain::Constant(a) => {
                let v = self.obj(b"CVAL");
                self.cpnt(v, "omfi:data:Rational", len);
                self.b.set(v, "OMFI:CVAL:Value", "omfi:DataValue", &amp(*a));
                v
            }
            Gain::Varying { linear, points } => {
                let mut pts = Vec::new();
                for (off, a) in points {
                    let o = self.u(base + off, rate) - self.u(base, rate);
                    let p = self.obj(b"CTLP");
                    self.b
                        .set(p, "OMFI:CTLP:Time", "omfi:Rational", &rational(o, len.max(1)));
                    self.b.set(p, "OMFI:CTLP:Value", "omfi:DataValue", &amp(*a));
                    self.b.set(p, "OMFI:CTLP:EditHint", "omfi:EditHintType", &[0]);
                    pts.push(p);
                }
                let v = self.obj(b"VVAL");
                self.cpnt(v, "omfi:data:Rational", len);
                let interp: u16 = if *linear { 2 } else { 1 };
                self.b
                    .set(v, "OMFI:VVAL:Interpolation", "omfi:InterpKind", &interp.to_be_bytes());
                self.refs(v, "OMFI:VVAL:PointList", &pts);
                v
            }
        }
    }
}

fn rate_of(s: &Source) -> (i64, i64) {
    match s.kind {
        CKind::Picture => (i64::from(s.frame_rate.num()), i64::from(s.frame_rate.den())),
        CKind::Sound => (i64::from(s.sample_rate.max(1)), 1),
    }
}

/// 문서의 첫 구성의 소리를 OMF 2.0 파일로.
pub(crate) fn write(
    doc: &Document,
    product: &str,
    version: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<u8>, String> {
    let comp = doc.compositions.first().ok_or(t!("쓸 시퀀스가 없습니다"))?;
    let mut w = W {
        b: bento::Writer::new(),
        refs: HashMap::new(),
        ddefs: HashMap::new(),
        edefs: HashMap::new(),
        defs: Vec::new(),
        warnings,
        inexact: false,
    };
    let mut seed = fnv(comp.name.as_bytes(), 0xCBF2_9CE4_8422_2325);
    for s in &doc.sources {
        let path = s.path.as_deref().map(|p| p.to_string_lossy()).unwrap_or_default();
        seed = fnv(path.as_bytes(), fnv(s.key.as_bytes(), seed));
    }
    let major = (seed >> 32) as u32 ^ seed as u32;
    let mut minor = 0u32;
    let mut new_uid = || {
        minor += 1;
        // 접두 "KATA".
        uid(0x4B41_5441, major, minor)
    };
    let mut mobs = Vec::new();
    let mut media_data = Vec::new();
    let mut master_ref: HashMap<usize, (Uid, u32)> = HashMap::new();
    // 미디어: 소리만.
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, s) in doc.sources.iter().enumerate() {
        if s.kind != CKind::Sound {
            continue;
        }
        match groups.iter_mut().find(|(k, _)| *k == s.key) {
            Some((_, v)) => v.push(i),
            None => groups.push((&s.key, vec![i])),
        }
    }
    for (_, members) in &groups {
        let first = &doc.sources[members[0]];
        let master = new_uid();
        let mut master_slots = Vec::new();
        for (k, &si) in members.iter().enumerate() {
            let s = &doc.sources[si];
            let rate = rate_of(s);
            let len = w.u(s.length, rate);
            let file = new_uid();
            let file_track = s.channel.map_or(1, |c| c + 1);
            // 채널 하나를 듣는 몹은 파일의 채널마다 슬롯을 둔다(슬롯이 하나뿐인 여러 채널 파일은 모든 채널이다).
            let tracks = if s.channel.is_some() { s.file_channels.max(1) } else { 1 };
            let mut fslots = Vec::new();
            for n in 1..=tracks {
                let to_tape = w.sclp(len, uid(0, 0, 0), 0, 0);
                fslots.push(w.slot(rate, to_tape, n, &format!("A{n}"), n));
            }
            let desc = descriptor(&mut w, s, len);
            let fm = w.mob(b"SMOB", file, &s.name, &fslots);
            w.r#ref(fm, "OMFI:SMOB:MediaDescription", desc);
            mobs.push(fm);
            if let Some(pcm) = &s.embedded {
                let md = w.obj(b"WAVE");
                w.b.set(md, "OMFI:MDAT:MobID", "omfi:UID", &file);
                let channels = u16::try_from(s.file_channels.max(1)).unwrap_or(u16::MAX);
                let wav = pcm::wav_file(pcm, channels, s.sample_rate, s.bits);
                w.b.set(md, "OMFI:WAVE:Data", "omfi:DataValue", &wav);
                media_data.push(md);
            }
            let mclip = w.sclp(len, file, file_track, 0);
            let n = k as u32 + 1;
            master_slots.push(w.slot(rate, mclip, n, &format!("A{n}"), n));
            master_ref.insert(si, (master, n));
        }
        mobs.push(w.mob(b"MMOB", master, &first.name, &master_slots));
    }
    // 구성
    let comp_rate = (i64::from(comp.rate.num()), i64::from(comp.rate.den()));
    let total = comp.tracks.iter().map(|t| track_length(&t.items)).max().unwrap_or(0);
    let tl = w.u(total, comp_rate);
    let tcc = w.obj(b"TCCP");
    w.cpnt(tcc, "omfi:data:Timecode", tl);
    w.i32(tcc, "OMFI:TCCP:Start", "omfi:Position32", comp.start_tc);
    let fps = timecode_base(comp.rate).clamp(1, i64::from(u16::MAX)) as u16;
    w.b.set(tcc, "OMFI:TCCP:FPS", "omfi:UInt16", &fps.to_be_bytes());
    w.b.set(tcc, "OMFI:TCCP:Drop", "omfi:Boolean", &[u8::from(comp.drop)]);
    let mut slots = vec![w.slot(comp_rate, tcc, 1, "TC1", 0)];
    let rate = (i64::from(comp.sample_rate.max(1)), 1);
    for (track_id, t) in (2..).zip(comp.tracks.iter().filter(|t| t.kind == CKind::Sound)) {
        let mut comps = Vec::new();
        let mut cursor = 0i64;
        for it in &t.items {
            match it {
                CItem::Filler(l) => {
                    let n = w.u(cursor + l, rate) - w.u(cursor, rate);
                    cursor += l;
                    let f = w.obj(b"FILL");
                    w.cpnt(f, "omfi:data:Sound", n);
                    comps.push(f);
                }
                CItem::Clip(c) => {
                    let n = w.u(cursor + c.len, rate) - w.u(cursor, rate);
                    let (mid, mtrack) = master_ref.get(&c.source).copied().unwrap_or((uid(0, 0, 0), 0));
                    let start = w.u(c.start, rate_of(&doc.sources[c.source]));
                    let sc = w.sclp(n, mid, mtrack, start);
                    if !c.name.is_empty() {
                        w.str(sc, super::CLIP_NAME, &c.name);
                    }
                    let seg = match &c.gain {
                        Some(g) => {
                            let v = w.value(n, g, rate, cursor);
                            let input = w.obj(b"ESLT");
                            w.b.set(input, "OMFI:ESLT:ArgID", "omfi:ArgIDType", &(-1i32).to_be_bytes());
                            w.r#ref(input, "OMFI:ESLT:ArgValue", sc);
                            let level = w.obj(b"ESLT");
                            w.b.set(level, "OMFI:ESLT:ArgID", "omfi:ArgIDType", &1i32.to_be_bytes());
                            w.r#ref(level, "OMFI:ESLT:ArgValue", v);
                            let kind = w.edef("omfi:effect:MonoAudioGain", "Mono Audio Gain");
                            let e = w.obj(b"EFFE");
                            w.cpnt(e, "omfi:data:Sound", n);
                            w.r#ref(e, "OMFI:EFFE:EffectKind", kind);
                            w.refs(e, "OMFI:EFFE:EffectSlots", &[input, level]);
                            e
                        }
                        None => sc,
                    };
                    comps.push(seg);
                    cursor += c.len;
                }
                CItem::Transition(x) => {
                    let ts = cursor - x.len;
                    let n = w.u(cursor, rate) - w.u(ts, rate);
                    let cut = w.u(ts + x.cut, rate) - w.u(ts, rate);
                    cursor = ts;
                    let kind = w.edef("omfi:effect:SimpleMonoAudioDissolve", "Simple Mono Audio Dissolve");
                    let e = w.obj(b"EFFE");
                    w.cpnt(e, "omfi:data:Sound", n);
                    w.r#ref(e, "OMFI:EFFE:EffectKind", kind);
                    w.refs(e, "OMFI:EFFE:EffectSlots", &[]);
                    w.str(e, super::EFFECT_ID, &x.effect);
                    let tr = w.obj(b"TRAN");
                    w.cpnt(tr, "omfi:data:Sound", n);
                    w.i32(tr, "OMFI:TRAN:CutPoint", "omfi:Position32", cut);
                    w.r#ref(tr, "OMFI:TRAN:Effect", e);
                    comps.push(tr);
                }
            }
        }
        let len = w.u(cursor.max(0), rate);
        let seq = w.obj(b"SEQU");
        w.cpnt(seq, "omfi:data:Sound", len);
        w.refs(seq, "OMFI:SEQU:Components", &comps);
        slots.push(w.slot(rate, seq, track_id, &t.name, t.number));
    }
    let cmob = w.mob(b"CMOB", new_uid(), &comp.name, &slots);
    mobs.insert(0, cmob);
    if w.inexact {
        warn(w.warnings, t!("표본·프레임에 놓이지 않은 시간은 반올림했습니다."));
    }
    let ident = w.obj(b"IDNT");
    w.str(ident, "OMFI:IDNT:CompanyName", product);
    w.str(ident, "OMFI:IDNT:ProductName", product);
    w.str(ident, "OMFI:IDNT:ProductVersionString", version);
    w.str(ident, "OMFI:IDNT:Platform", std::env::consts::OS);
    w.b.set(ident, "OMFI:IDNT:Date", "omfi:TimeStamp", &[0, 0, 0, 0, 1]);
    let head = w.obj(b"HEAD");
    w.b.set(head, "OMFI:HEAD:ByteOrder", "omfi:Int16", &0x4D4Di16.to_be_bytes());
    w.b.set(head, "OMFI:HEAD:LastModified", "omfi:TimeStamp", &[0, 0, 0, 0, 1]);
    w.b.set(head, "OMFI:HEAD:Version", "omfi:VersionType", &[2, 0]);
    w.refs(head, "OMFI:HEAD:Mobs", &mobs);
    w.refs(head, "OMFI:HEAD:MediaData", &media_data);
    w.refs(head, "OMFI:HEAD:PrimaryMobs", &[cmob]);
    let defs = w.defs.clone();
    w.refs(head, "OMFI:HEAD:DefinitionObjects", &defs);
    w.refs(head, "OMFI:HEAD:IdentificationList", &[ident]);
    let refs = std::mem::take(&mut w.refs);
    let mut keys: Vec<_> = refs.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        let mut t = refs[&k].clone();
        t.sort_unstable();
        t.dedup();
        w.b.set_references(k, &t);
    }
    Ok(w.b.finish())
}

fn descriptor(w: &mut W<'_>, s: &Source, len: i64) -> u32 {
    let aiff = s.embedded.is_none()
        && s.path
            .as_deref()
            .and_then(|p| p.extension())
            .is_some_and(|e| ["aif", "aiff", "aifc"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    let d = w.obj(if aiff { b"AIFD" } else { b"WAVD" });
    w.b.set(d, "OMFI:MDFL:IsOMFI", "omfi:Boolean", &[u8::from(s.embedded.is_some())]);
    let r = rate_of(s);
    w.b.set(d, "OMFI:MDFL:SampleRate", "omfi:Rational", &rational(r.0, r.1));
    w.i32(d, "OMFI:MDFL:Length", "omfi:Length32", len);
    let frames = u32::try_from(len.max(0)).unwrap_or(u32::MAX);
    let bytes_per_frame = s.file_channels.max(1).saturating_mul(u32::from(s.bits).div_ceil(8));
    let channels = u16::try_from(s.file_channels.max(1)).unwrap_or(u16::MAX);
    if aiff {
        let summary = pcm::aiff_header(frames, channels, s.sample_rate, s.bits);
        w.b.set(d, "OMFI:AIFD:Summary", "omfi:DataValue", &summary);
    } else {
        let summary = pcm::wav_header(frames.saturating_mul(bytes_per_frame), channels, s.sample_rate, s.bits);
        w.b.set(d, "OMFI:WAVD:Summary", "omfi:DataValue", &summary);
    }
    if let Some(p) = &s.path {
        let text = p.to_string_lossy();
        let dos = text.len() > 2 && text.as_bytes()[1] == b':';
        let l = w.obj(if dos { b"DOSL" } else { b"UNXL" });
        let name = if dos {
            "OMFI:DOSL:PathName"
        } else {
            "OMFI:UNXL:PathName"
        };
        w.str(l, name, &text);
        let mut locs = vec![l];
        if p.is_absolute() || dos {
            let n = w.obj(b"NETL");
            w.str(n, "OMFI:NETL:URLString", &path_to_url(p, false));
            locs.push(n);
        }
        w.refs(d, "OMFI:MDES:Locator", &locs);
    }
    d
}
