//! Bento 그릇(애플 *Bento Specification* 1.0d5): OMF Interchange 2.0 파일의 저장 층(craft-libs `craft-aaf`의
//! `omf/bento.rs`).
//!
//! 그릇은 값 바이트의 더미, 모든 객체의 모든 값을 적은 목차(TOC), 파일 맨 끝의 고정 크기 레이블이다:
//!
//! ```text
//! 레이블(24바이트, 빅 엔디언): 마법수 A4 'C' 'M' A5 'H' 'd' 'r' D7, u16 플래그, u16 버퍼 크기(KiB),
//!                              u16 주 버전(1), u16 부 버전(0), u32 TOC 위치, u32 TOC 크기
//! ```
//!
//! 값마다 (객체 ID, 속성 ID, 형식 ID)에 속한다. 속성과 형식도 전역 이름(`"OMFI:CPNT:Length"`,
//! `"omfi:Length32"`)을 가진 객체다. TOC는 한 바이트 연산과 그 피연산자(빅 엔디언)가 이어진 것이다:
//!
//! | 연산 | 피연산자 | 뜻 |
//! |---|---|---|
//! | 1 새 객체 | u32 ID | 뒤의 것은 이 객체의 것 |
//! | 2 새 속성 | u32 ID | … 이 속성의 것 |
//! | 3 새 형식 | u32 ID | 이 형식의 새 값 |
//! | 4 세대 | u32 | 값의 세대 |
//! | 5 위치4·길이4 | u32 위치, u32 길이 | 파일 안의 값 조각 |
//! | 6 이어지는 위치4·길이4 | u32 위치, u32 길이 | 이어지는 조각 |
//! | 7·8 위치8·길이4 | u64 위치, u32 길이 | 4GiB 너머의 조각 |
//! | 9–13 즉시값 0–4 | 4바이트 | TOC에 든 0–4바이트 값 |
//! | 14 이어지는 즉시값 | 4바이트 | 이어지는 값 |
//! | 15 참조 목록 ID | u32 ID | 이 값의 참조 목록을 가진 객체 |
//! | 24 버퍼 끝 | — | 지금 TOC 버퍼의 끝으로 건너뛴다 |
//! | 0xFF 채움 | — | 무시 |
//!
//! 객체 참조(OMF `omfi:ObjRef`)는 참조하는 객체의 참조 목록(표준 속성 22: u32 키, u32 객체 ID 쌍)으로 푸는 4바이트
//! 키다. 쓸 때는 대상 객체의 ID를 키로 쓴다.

use std::collections::{BTreeMap, HashMap};

use katarina_i18n::{t, tf};

/// Bento 그릇을 여는 8바이트 마법수.
const MAGIC: [u8; 8] = [0xA4, b'C', b'M', 0xA5, b'H', b'd', b'r', 0xD7];
const LABEL_SIZE: usize = 24;

// 표준 객체 ID
const TOC_OBJECT: u32 = 1;
const TOC_SEED: u32 = 2;
const TOC_MIN_SEED: u32 = 3;
const TOC_TYPE: u32 = 19;
const TYPE_7BIT_ASCII: u32 = 21;
const OBJ_REFERENCES: u32 = 22;
const GLOBAL_TYPE_NAME: u32 = 23;
const GLOBAL_PROP_NAME: u32 = 24;
const MIN_USER_ID: u32 = 100;

const OP_NEW_OBJECT: u8 = 1;
const OP_NEW_PROPERTY: u8 = 2;
const OP_NEW_TYPE: u8 = 3;
const OP_EXPLICIT_GEN: u8 = 4;
const OP_OFFSET4_LEN4: u8 = 5;
const OP_CONTD_OFFSET4_LEN4: u8 = 6;
const OP_OFFSET8_LEN4: u8 = 7;
const OP_CONTD_OFFSET8_LEN4: u8 = 8;
const OP_IMMEDIATE0: u8 = 9;
const OP_IMMEDIATE4: u8 = 13;
const OP_CONTD_IMMEDIATE4: u8 = 14;
const OP_REFERENCE_LIST_ID: u8 = 15;
const OP_END_OF_BUFFER: u8 = 24;
const OP_PADDING: u8 = 0xFF;

const TOC_BUFFER_KIB: u16 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Seg {
    Imm(Vec<u8>),
    At(u64, u32),
}

/// 메타데이터 값 하나의 최대 크기: 같은 범위를 여러 번 가리켜 작은 파일이 큰 할당을 부르지 않게.
const MAX_VALUE_BYTES: usize = 16 << 20;
/// 전역 이름(속성·형식 이름) 바이트의 합.
const MAX_NAME_BYTES: usize = 4 << 20;

/// Bento 그릇을 짓는다.
pub(crate) struct Writer {
    data: Vec<u8>,
    names: HashMap<(u32, String), u32>,
    next: u32,
    /// (객체, 속성, 형식, 조각들)
    entries: Vec<(u32, u32, u32, Vec<Seg>)>,
}

impl Writer {
    pub fn new() -> Writer {
        Writer {
            data: Vec::new(),
            names: HashMap::new(),
            next: MIN_USER_ID,
            entries: Vec::new(),
        }
    }

    fn named(&mut self, kind: u32, name: &str) -> u32 {
        if let Some(&id) = self.names.get(&(kind, name.to_string())) {
            return id;
        }
        let id = self.new_object();
        let mut v = name.as_bytes().to_vec();
        v.push(0);
        let seg = self.store(&v);
        self.entries.push((id, kind, TYPE_7BIT_ASCII, vec![seg]));
        self.names.insert((kind, name.to_string()), id);
        id
    }

    /// 다음 빈 사용자 객체 ID.
    pub fn new_object(&mut self) -> u32 {
        let id = self.next;
        self.next += 1;
        id
    }

    fn store(&mut self, v: &[u8]) -> Seg {
        if v.len() <= 4 {
            return Seg::Imm(v.to_vec());
        }
        let at = self.data.len() as u64;
        self.data.extend_from_slice(v);
        Seg::At(at, v.len() as u32)
    }

    /// `obj`의 값(4GiB 넘는 값은 OMF가 담지 못한다).
    pub fn set(&mut self, obj: u32, property: &str, ty: &str, value: &[u8]) {
        let p = self.named(GLOBAL_PROP_NAME, property);
        let t = self.named(GLOBAL_TYPE_NAME, ty);
        let seg = self.store(value);
        self.entries.push((obj, p, t, vec![seg]));
    }

    /// `obj`의 참조 목록(키는 객체 ID).
    pub fn set_references(&mut self, obj: u32, targets: &[u32]) {
        let mut v = Vec::with_capacity(targets.len() * 8);
        for t in targets {
            v.extend_from_slice(&t.to_be_bytes());
            v.extend_from_slice(&t.to_be_bytes());
        }
        let seg = self.store(&v);
        self.entries.push((obj, OBJ_REFERENCES, TYPE_7BIT_ASCII, vec![seg]));
    }

    /// 그릇을 끝내고 바이트를 돌려준다.
    pub fn finish(mut self) -> Vec<u8> {
        let seed = self.next;
        self.entries.push((
            TOC_OBJECT,
            TOC_SEED,
            TOC_TYPE,
            vec![Seg::Imm(seed.to_be_bytes().to_vec())],
        ));
        self.entries.push((
            TOC_OBJECT,
            TOC_MIN_SEED,
            TOC_TYPE,
            vec![Seg::Imm(MIN_USER_ID.to_be_bytes().to_vec())],
        ));
        self.entries.sort_by_key(|e| (e.0, e.1, e.2));
        let mut toc = Vec::new();
        let (mut cur_obj, mut cur_prop) = (u32::MAX, u32::MAX);
        for (obj, prop, ty, segs) in &self.entries {
            if *obj != cur_obj {
                toc.push(OP_NEW_OBJECT);
                toc.extend_from_slice(&obj.to_be_bytes());
                cur_obj = *obj;
                cur_prop = u32::MAX;
            }
            if *prop != cur_prop {
                toc.push(OP_NEW_PROPERTY);
                toc.extend_from_slice(&prop.to_be_bytes());
                cur_prop = *prop;
            }
            toc.push(OP_NEW_TYPE);
            toc.extend_from_slice(&ty.to_be_bytes());
            for (i, s) in segs.iter().enumerate() {
                match s {
                    Seg::Imm(b) => {
                        toc.push(if i > 0 {
                            OP_CONTD_IMMEDIATE4
                        } else {
                            OP_IMMEDIATE0 + b.len() as u8
                        });
                        let mut w = [0u8; 4];
                        w[..b.len()].copy_from_slice(b);
                        toc.extend_from_slice(&w);
                    }
                    Seg::At(off, len) => match u32::try_from(*off) {
                        Ok(off) => {
                            toc.push(if i > 0 { OP_CONTD_OFFSET4_LEN4 } else { OP_OFFSET4_LEN4 });
                            toc.extend_from_slice(&off.to_be_bytes());
                            toc.extend_from_slice(&len.to_be_bytes());
                        }
                        Err(_) => {
                            toc.push(if i > 0 { OP_CONTD_OFFSET8_LEN4 } else { OP_OFFSET8_LEN4 });
                            toc.extend_from_slice(&off.to_be_bytes());
                            toc.extend_from_slice(&len.to_be_bytes());
                        }
                    },
                }
            }
        }
        let mut out = self.data;
        let toc_at = out.len() as u64;
        out.extend_from_slice(&toc);
        let mut label = MAGIC.to_vec();
        label.extend_from_slice(&0u16.to_be_bytes());
        label.extend_from_slice(&TOC_BUFFER_KIB.to_be_bytes());
        label.extend_from_slice(&1u16.to_be_bytes());
        label.extend_from_slice(&0u16.to_be_bytes());
        label.extend_from_slice(&(toc_at.min(u64::from(u32::MAX)) as u32).to_be_bytes());
        label.extend_from_slice(&(toc.len() as u32).to_be_bytes());
        out.extend_from_slice(&label);
        out
    }
}

/// 읽은 객체의 값 하나.
#[derive(Clone, Debug)]
struct Prop {
    prop: u32,
    segs: Vec<Seg>,
}

/// 읽은 Bento 그릇.
pub(crate) struct Container<'a> {
    data: &'a [u8],
    objects: BTreeMap<u32, Vec<Prop>>,
    by_name: HashMap<String, u32>,
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..)?.first_chunk::<4>().map(|c| u32::from_be_bytes(*c))
}

/// `b`가 Bento 레이블로 끝나는지.
pub(crate) fn sniff(b: &[u8]) -> bool {
    b.len() >= LABEL_SIZE && b[b.len() - LABEL_SIZE..b.len() - LABEL_SIZE + 8] == MAGIC
}

impl<'a> Container<'a> {
    /// 객체 ID들(오름차순).
    pub fn object_ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.objects.keys().copied()
    }

    /// `data`를 Bento 그릇으로 연다.
    pub fn open(data: &'a [u8]) -> Result<Container<'a>, String> {
        if !sniff(data) {
            return Err(t!("파일 끝에 Bento 레이블이 없습니다").into());
        }
        let l = &data[data.len() - LABEL_SIZE..];
        let buf = usize::from(u16::from_be_bytes([l[10], l[11]])).max(1) * 1024;
        let toc_at = be32(l, 16).unwrap_or(0) as usize;
        let toc_len = be32(l, 20).unwrap_or(0) as usize;
        let toc = data
            .get(toc_at..toc_at.checked_add(toc_len).ok_or(t!("잘못된 TOC 크기"))?)
            .ok_or(t!("TOC가 파일 밖에 있습니다"))?;
        let mut c = Container {
            data,
            objects: BTreeMap::new(),
            by_name: HashMap::new(),
        };
        let (mut obj, mut prop) = (0u32, 0u32);
        let mut i = 0;
        while i < toc.len() {
            let op = toc[i];
            i += 1;
            let need =
                |n: usize| -> Result<&[u8], String> { toc.get(i..i + n).ok_or_else(|| t!("잘린 TOC").to_string()) };
            match op {
                OP_NEW_OBJECT => {
                    obj = be32(need(4)?, 0).unwrap_or(0);
                    i += 4;
                }
                OP_NEW_PROPERTY => {
                    prop = be32(need(4)?, 0).unwrap_or(0);
                    i += 4;
                }
                OP_NEW_TYPE => {
                    need(4)?;
                    i += 4;
                    c.objects.entry(obj).or_default().push(Prop { prop, segs: Vec::new() });
                }
                OP_EXPLICIT_GEN | OP_REFERENCE_LIST_ID => {
                    need(4)?;
                    i += 4;
                }
                OP_OFFSET4_LEN4 | OP_CONTD_OFFSET4_LEN4 => {
                    let b = need(8)?;
                    let seg = Seg::At(u64::from(be32(b, 0).unwrap_or(0)), be32(b, 4).unwrap_or(0));
                    i += 8;
                    c.push_seg(obj, seg)?;
                }
                OP_OFFSET8_LEN4 | OP_CONTD_OFFSET8_LEN4 => {
                    let b = need(12)?;
                    let off = u64::from_be_bytes(b[..8].try_into().map_err(|_| t!("잘린 TOC"))?);
                    let seg = Seg::At(off, be32(b, 8).unwrap_or(0));
                    i += 12;
                    c.push_seg(obj, seg)?;
                }
                x @ (OP_IMMEDIATE0..=OP_IMMEDIATE4 | OP_CONTD_IMMEDIATE4) => {
                    let b = need(4)?;
                    let n = if x == OP_CONTD_IMMEDIATE4 {
                        4
                    } else {
                        usize::from(x - OP_IMMEDIATE0)
                    };
                    let seg = Seg::Imm(b[..n].to_vec());
                    i += 4;
                    c.push_seg(obj, seg)?;
                }
                // 이 TOC 버퍼의 나머지는 쓰지 않는다.
                OP_END_OF_BUFFER => i = (i - 1) / buf * buf + buf,
                OP_PADDING | 0 => {}
                other => return Err(tf!("모르는 TOC 연산 {other}", other)),
            }
        }
        // 전역 이름
        let mut name_bytes = 0usize;
        let mut names = Vec::new();
        for (&id, props) in &c.objects {
            let name = props
                .iter()
                .find(|p| p.prop == GLOBAL_PROP_NAME || p.prop == GLOBAL_TYPE_NAME)
                .and_then(|p| c.value(p, MAX_VALUE_BYTES).ok());
            if let Some(n) = name {
                name_bytes = name_bytes.saturating_add(n.len());
                if name_bytes > MAX_NAME_BYTES {
                    return Err(t!("Bento 전역 이름이 한계를 넘습니다").into());
                }
                names.push((String::from_utf8_lossy(&n).trim_end_matches('\0').to_string(), id));
            }
        }
        c.by_name.extend(names);
        Ok(c)
    }

    fn push_seg(&mut self, obj: u32, seg: Seg) -> Result<(), String> {
        let p = self
            .objects
            .get_mut(&obj)
            .and_then(|v| v.last_mut())
            .ok_or(t!("TOC에 형식 없는 값"))?;
        if p.segs.len() > 1 << 20 {
            return Err(t!("값 조각이 너무 많습니다").into());
        }
        p.segs.push(seg);
        Ok(())
    }

    /// 값의 바이트(`cap`바이트까지).
    fn value(&self, p: &Prop, cap: usize) -> Result<Vec<u8>, String> {
        let total = p.segs.iter().try_fold(0usize, |total, s| {
            let len = match s {
                Seg::Imm(b) => b.len(),
                Seg::At(_, len) => *len as usize,
            };
            total.checked_add(len).ok_or(t!("Bento 값 길이가 넘칩니다"))
        })?;
        if total > cap {
            return Err(t!("Bento 값이 한계를 넘습니다").into());
        }
        let mut out = Vec::new();
        out.try_reserve_exact(total)
            .map_err(|_| t!("Bento 값을 담을 메모리가 없습니다"))?;
        for s in &p.segs {
            match s {
                Seg::Imm(b) => out.extend_from_slice(b),
                Seg::At(off, len) => {
                    let start = usize::try_from(*off).map_err(|_| t!("값 위치가 너무 큽니다"))?;
                    let end = start.checked_add(*len as usize).ok_or(t!("잘못된 값 길이"))?;
                    out.extend_from_slice(self.data.get(start..end).ok_or(t!("값이 파일 밖에 있습니다"))?);
                }
            }
        }
        Ok(out)
    }

    fn find(&self, obj: u32, name: &str) -> Option<&Prop> {
        let pid = *self.by_name.get(name)?;
        self.objects.get(&obj)?.iter().find(|p| p.prop == pid)
    }

    /// `obj`의 속성 `name`의 첫 값.
    pub fn get(&self, obj: u32, name: &str) -> Option<Vec<u8>> {
        self.value(self.find(obj, name)?, MAX_VALUE_BYTES).ok()
    }

    /// 큰 값(문서 안의 소리): `cap`바이트까지.
    pub fn get_large(&self, obj: u32, name: &str, cap: usize) -> Option<Vec<u8>> {
        self.value(self.find(obj, name)?, cap).ok()
    }

    /// 큰 값의 바이트 수.
    pub fn len_of(&self, obj: u32, name: &str) -> usize {
        self.find(obj, name).map_or(0, |p| {
            p.segs
                .iter()
                .map(|s| match s {
                    Seg::Imm(b) => b.len(),
                    Seg::At(_, len) => *len as usize,
                })
                .fold(0usize, usize::saturating_add)
        })
    }

    /// `obj`의 참조 목록으로 객체 참조 키를 푼다.
    pub fn resolve(&self, obj: u32, key: u32) -> u32 {
        if let Some(p) = self
            .objects
            .get(&obj)
            .and_then(|v| v.iter().find(|p| p.prop == OBJ_REFERENCES))
            && let Ok(v) = self.value(p, MAX_VALUE_BYTES)
        {
            for pair in v.as_chunks::<8>().0 {
                if be32(pair, 0) == Some(key) {
                    return be32(pair, 4).unwrap_or(key);
                }
            }
        }
        key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_references_round_trip() {
        let mut w = Writer::new();
        let a = w.new_object();
        let b = w.new_object();
        w.set(a, "OMFI:OOBJ:ObjClass", "omfi:ClassID", b"CMOB");
        w.set(a, "OMFI:MOBJ:Name", "omfi:String", "이름\0".as_bytes());
        w.set(a, "OMFI:MSLT:Segment", "omfi:ObjRef", &b.to_be_bytes());
        w.set(b, "OMFI:WAVE:Data", "omfi:DataValue", &[7u8; 100_000]);
        w.set_references(a, &[b]);
        let bytes = w.finish();
        let c = Container::open(&bytes).unwrap();
        assert_eq!(c.get(a, "OMFI:OOBJ:ObjClass").unwrap(), b"CMOB");
        assert_eq!(c.get(a, "OMFI:MOBJ:Name").unwrap(), "이름\0".as_bytes());
        let key = u32::from_be_bytes(c.get(a, "OMFI:MSLT:Segment").unwrap()[..4].try_into().unwrap());
        assert_eq!(c.resolve(a, key), b);
        assert_eq!(c.len_of(b, "OMFI:WAVE:Data"), 100_000);
        assert!(c.get_large(b, "OMFI:WAVE:Data", 1000).is_none());
        assert_eq!(c.get_large(b, "OMFI:WAVE:Data", 100_000).unwrap().len(), 100_000);
        assert!(c.object_ids().count() > 2);
        // 끝을 잘라도 패닉하지 않는다.
        for cut in (0..bytes.len()).step_by(1009) {
            let _ = Container::open(&bytes[..cut]);
        }
    }
}
