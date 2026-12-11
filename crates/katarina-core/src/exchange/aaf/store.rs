//! 구조화 저장소 안의 AAF 객체(AAF Low-Level Container Specification, craft-libs `craft-aaf`의
//! `aaf/store.rs`·`properties.rs`): 객체마다 클래스 ID가 그 클래스 AUID인 저장소 하나와 `properties` 스트림이
//! 있다. 강한 참조는 자식 저장소, 모음은 색인 스트림, 약한 참조는 뿌리의 `referenced properties` 표로 대상
//! 모음의 키를 가리킨다.
//!
//! `properties` 스트림(리틀 엔디언):
//!
//! ```text
//! u8 바이트 순서(0x4C 'L')  u8 형식 버전(0x20)  u16 항목 수
//! 항목 수 × { u16 pid, u16 저장 형태, u16 값 길이 }   그 뒤 항목 순서대로 값들
//! ```
//!
//! | 저장 형태 | 값 |
//! |---|---|
//! | 0x82 데이터 | 속성의 바이트 |
//! | 0x22 강한 참조 | 자식 저장소의 UTF-16 이름 |
//! | 0x32 강한 참조 벡터 | UTF-16 모음 이름; 저장소 `이름{키}`, 스트림 `이름 index`: u32 수, u32 첫 빈 키, u32 마지막 빈 키, 수 × u32 키 |
//! | 0x3A 강한 참조 집합 | 벡터와 같고 색인에 u16 키 pid, u8 키 크기, 항목마다 u32 키, u32 참조 수, 키 바이트 |
//! | 0x02 약한 참조 | u16 참조 속성 태그, u16 키 pid, u8 키 크기, 키 |
//! | 0x12 / 0x1A 약한 참조 벡터·집합 | UTF-16 모음 이름; 스트림 `이름 index`: u32 수, u16 태그, u16 키 pid, u8 키 크기, 수 × 키 |
//! | 0x42 데이터 스트림 | u8 바이트 순서, 스트림의 UTF-16 이름 |

use std::collections::HashSet;

use katarina_i18n::{t, tf};

use crate::exchange::cfb::{CompoundFile, EntryKind, NodeId, Version, Writer};

pub(crate) type Auid = [u8; 16];

const SF_DATA: u16 = 0x82;
const SF_DATA_STREAM: u16 = 0x42;
const SF_STRONG: u16 = 0x22;
const SF_STRONG_VECTOR: u16 = 0x32;
const SF_STRONG_SET: u16 = 0x3A;
const SF_WEAK: u16 = 0x02;
const SF_WEAK_VECTOR: u16 = 0x12;
const SF_WEAK_SET: u16 = 0x1A;

const BYTE_ORDER_LE: u8 = 0x4C;
const FORMAT_VERSION: u8 = 0x20;

/// 속성 값.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Data(Vec<u8>),
    Strong(Box<Obj>),
    StrongVec(Vec<Obj>),
    /// 각 객체의 데이터 속성 `key_pid`로 열쇠를 삼는 집합.
    StrongSet(Vec<Obj>, u16),
    /// (뿌리에서 대상 모음까지의 pid 경로, 키 pid, 키)
    Weak(Vec<u16>, u16, Vec<u8>),
    WeakVec(Vec<u16>, u16, Vec<Vec<u8>>),
    Stream(Vec<u8>),
}

/// AAF 객체: 클래스와 속성들.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Obj {
    pub class: Auid,
    pub props: Vec<(u16, Value)>,
}

impl Obj {
    pub fn new(class: Auid) -> Obj {
        Obj {
            class,
            props: Vec::new(),
        }
    }
    pub fn set(&mut self, pid: u16, v: Value) -> &mut Obj {
        match self.props.iter_mut().find(|(p, _)| *p == pid) {
            Some(slot) => slot.1 = v,
            None => self.props.push((pid, v)),
        }
        self
    }
    pub fn with(mut self, pid: u16, v: Value) -> Obj {
        self.set(pid, v);
        self
    }
    pub fn data_prop(self, pid: u16, d: Vec<u8>) -> Obj {
        self.with(pid, Value::Data(d))
    }
    pub fn get(&self, pid: u16) -> Option<&Value> {
        self.props.iter().find(|(p, _)| *p == pid).map(|(_, v)| v)
    }
    pub fn data(&self, pid: u16) -> Option<&[u8]> {
        match self.get(pid)? {
            Value::Data(d) => Some(d),
            _ => None,
        }
    }
    pub fn strong(&self, pid: u16) -> Option<&Obj> {
        match self.get(pid)? {
            Value::Strong(o) => Some(o),
            _ => None,
        }
    }
    /// 강한 참조 벡터·집합의 원소(없으면 빈 것).
    pub fn objs(&self, pid: u16) -> &[Obj] {
        match self.get(pid) {
            Some(Value::StrongVec(v)) | Some(Value::StrongSet(v, _)) => v,
            _ => &[],
        }
    }
    pub fn weak_key(&self, pid: u16) -> Option<&[u8]> {
        match self.get(pid)? {
            Value::Weak(_, _, k) => Some(k),
            _ => None,
        }
    }
    pub fn stream(&self, pid: u16) -> Option<&[u8]> {
        match self.get(pid)? {
            Value::Stream(d) => Some(d),
            _ => None,
        }
    }
    pub fn u8(&self, pid: u16) -> Option<u8> {
        self.data(pid).and_then(|d| d.first().copied())
    }
    pub fn u32(&self, pid: u16) -> Option<u32> {
        self.data(pid)?.first_chunk::<4>().map(|c| u32::from_le_bytes(*c))
    }
    pub fn i64(&self, pid: u16) -> Option<i64> {
        let d = self.data(pid)?;
        match d.len() {
            8.. => d.first_chunk::<8>().map(|c| i64::from_le_bytes(*c)),
            4..=7 => d.first_chunk::<4>().map(|c| i64::from(i32::from_le_bytes(*c))),
            _ => None,
        }
    }
    pub fn rational(&self, pid: u16) -> Option<(i64, i64)> {
        self.data(pid).and_then(rational_of)
    }
    pub fn string(&self, pid: u16) -> Option<String> {
        self.data(pid).map(utf16_of)
    }
    pub fn auid(&self, pid: u16) -> Option<Auid> {
        self.data(pid)?.first_chunk::<16>().copied()
    }
    pub fn mob_id(&self, pid: u16) -> Option<[u8; 32]> {
        self.data(pid)?.first_chunk::<32>().copied()
    }
}

pub(crate) fn rational_of(d: &[u8]) -> Option<(i64, i64)> {
    let n = d.first_chunk::<4>()?;
    let m = d.get(4..)?.first_chunk::<4>()?;
    Some((i64::from(i32::from_le_bytes(*n)), i64::from(i32::from_le_bytes(*m))))
}

pub(crate) fn rational(num: i64, den: i64) -> Vec<u8> {
    let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let mut v = clamp(num).to_le_bytes().to_vec();
    v.extend_from_slice(&clamp(den).to_le_bytes());
    v
}

/// NUL로 끝나는 UTF-16LE.
pub(crate) fn utf16z(s: &str) -> Vec<u8> {
    let mut v: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
    v.extend_from_slice(&[0, 0]);
    v
}

pub(crate) fn utf16_of(d: &[u8]) -> String {
    let u: Vec<u16> = d
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&c| c != 0)
        .collect();
    String::from_utf16_lossy(&u)
}

/// 저장소·스트림 이름에 쓰는 짧은 속성 이름(아무 이름이나 된다: 읽는 쪽은 속성 값에 적힌 이름을 따른다).
fn prop_name(pid: u16) -> &'static str {
    match pid {
        0x0001 => "MetaDictionary",
        0x0002 => "Header",
        0x0003 => "ClassDefinitions",
        0x0004 => "TypeDefinitions",
        0x3B03 => "Content",
        0x3B04 => "Dictionary",
        0x3B06 => "IdentificationList",
        0x1901 => "Mobs",
        0x1902 => "EssenceData",
        0x2603 => "OperationDefinitions",
        0x2604 => "ParameterDefinitions",
        0x2605 => "DataDefinitions",
        0x2608 => "ContainerDefinitions",
        0x2609 => "InterpolationDefs",
        0x4403 => "Slots",
        0x4406 => "UserComments",
        0x4803 => "Segment",
        0x1001 => "Components",
        0x1801 => "OperationGroup",
        0x0B02 => "InputSegments",
        0x0B03 => "Parameters",
        0x4E02 => "PointList",
        0x4701 => "EssenceDescription",
        0x2F01 => "Locator",
        0x2702 => "Data",
        0x0204 => "ComponentComments",
        0x1E09 => "ParametersDefined",
        _ => "Property",
    }
}

/// 원소가 없는 강한 참조 집합의 키 크기: AUID(정의)는 16바이트, 몹 ID는 32바이트.
fn set_key_size(key_pid: u16) -> usize {
    match key_pid {
        0x0005 | 0x1B01 => 16,
        0x4401 | 0x2701 => 32,
        _ => 0,
    }
}

fn storage_name(pid: u16) -> String {
    let suffix = format!("-{pid:x}");
    let name: String = prop_name(pid).chars().take(22 - suffix.len()).collect();
    format!("{name}{suffix}")
}

// ---------------------------------------------------------------------------------------------
// 쓰기
// ---------------------------------------------------------------------------------------------

struct W {
    cfb: Writer,
    paths: Vec<Vec<u16>>,
}

/// 뿌리 객체(메타 사전 0x0001, 머리 0x0002)를 복합 파일로.
pub(crate) fn write(root: &Obj, version: Version) -> Result<Vec<u8>, String> {
    let mut w = W {
        cfb: Writer::new(version),
        paths: Vec::new(),
    };
    w.obj(Writer::ROOT, root)?;
    let mut rp = vec![BYTE_ORDER_LE];
    rp.extend_from_slice(&(w.paths.len() as u16).to_le_bytes());
    let n: usize = w.paths.iter().map(|p| p.len() + 1).sum();
    rp.extend_from_slice(&(n as u32).to_le_bytes());
    for p in &w.paths {
        for pid in p {
            rp.extend_from_slice(&pid.to_le_bytes());
        }
        rp.extend_from_slice(&0u16.to_le_bytes());
    }
    w.cfb.stream(Writer::ROOT, "referenced properties", rp)?;
    Ok(w.cfb.finish())
}

impl W {
    fn tag(&mut self, path: &[u16]) -> u16 {
        match self.paths.iter().position(|p| p == path) {
            Some(i) => i as u16,
            None => {
                self.paths.push(path.to_vec());
                (self.paths.len() - 1) as u16
            }
        }
    }

    fn obj(&mut self, node: NodeId, o: &Obj) -> Result<(), String> {
        self.cfb.set_clsid(node, o.class);
        let mut entries: Vec<(u16, u16, Vec<u8>)> = Vec::new();
        for (pid, v) in &o.props {
            let pid = *pid;
            let (sf, value) = match v {
                Value::Data(d) => (SF_DATA, d.clone()),
                Value::Strong(child) => {
                    let name = storage_name(pid);
                    let s = self.cfb.storage(node, &name, child.class)?;
                    self.obj(s, child)?;
                    (SF_STRONG, utf16z(&name))
                }
                Value::StrongVec(items) | Value::StrongSet(items, _) => {
                    let name = storage_name(pid);
                    let mut index = Vec::new();
                    index.extend_from_slice(&(items.len() as u32).to_le_bytes());
                    // 첫 빈 키, 마지막 빈 키
                    index.extend_from_slice(&(items.len() as u32).to_le_bytes());
                    index.extend_from_slice(&u32::MAX.to_le_bytes());
                    let set_key = match v {
                        Value::StrongSet(_, k) => Some(*k),
                        _ => None,
                    };
                    let key_size = set_key.map_or(0, |k| {
                        items
                            .first()
                            .and_then(|i| i.data(k))
                            .map_or_else(|| set_key_size(k), <[u8]>::len)
                    });
                    if let Some(k) = set_key {
                        index.extend_from_slice(&k.to_le_bytes());
                        index.push(key_size as u8);
                    }
                    for (i, item) in items.iter().enumerate() {
                        let s = self.cfb.storage(node, &format!("{name}{{{i:x}}}"), item.class)?;
                        self.obj(s, item)?;
                        index.extend_from_slice(&(i as u32).to_le_bytes());
                        if let Some(k) = set_key {
                            index.extend_from_slice(&1u32.to_le_bytes());
                            let mut key = item.data(k).unwrap_or(&[]).to_vec();
                            key.resize(key_size, 0);
                            index.extend_from_slice(&key);
                        }
                    }
                    self.cfb.stream(node, &format!("{name} index"), index)?;
                    let sf = if set_key.is_some() {
                        SF_STRONG_SET
                    } else {
                        SF_STRONG_VECTOR
                    };
                    (sf, utf16z(&name))
                }
                Value::Weak(path, key_pid, key) => {
                    let mut d = self.tag(path).to_le_bytes().to_vec();
                    d.extend_from_slice(&key_pid.to_le_bytes());
                    d.push(key.len() as u8);
                    d.extend_from_slice(key);
                    (SF_WEAK, d)
                }
                Value::WeakVec(path, key_pid, keys) => {
                    let name = storage_name(pid);
                    let tag = self.tag(path);
                    let size = keys.first().map_or(0, Vec::len);
                    let mut index = (keys.len() as u32).to_le_bytes().to_vec();
                    index.extend_from_slice(&tag.to_le_bytes());
                    index.extend_from_slice(&key_pid.to_le_bytes());
                    index.push(size as u8);
                    for k in keys {
                        let mut k = k.clone();
                        k.resize(size, 0);
                        index.extend_from_slice(&k);
                    }
                    self.cfb.stream(node, &format!("{name} index"), index)?;
                    (SF_WEAK_VECTOR, utf16z(&name))
                }
                Value::Stream(data) => {
                    let name = storage_name(pid);
                    self.cfb.stream(node, &name, data.clone())?;
                    let mut d = vec![BYTE_ORDER_LE];
                    d.extend_from_slice(&utf16z(&name));
                    (SF_DATA_STREAM, d)
                }
            };
            if value.len() > usize::from(u16::MAX) {
                return Err(tf!(
                    "속성 {pid}이(가) {n}바이트입니다(65535까지)",
                    pid = format!("{pid:#06x}"),
                    n = value.len()
                ));
            }
            entries.push((pid, sf, value));
        }
        let mut props = vec![BYTE_ORDER_LE, FORMAT_VERSION];
        props.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for (pid, sf, v) in &entries {
            props.extend_from_slice(&pid.to_le_bytes());
            props.extend_from_slice(&sf.to_le_bytes());
            props.extend_from_slice(&(v.len() as u16).to_le_bytes());
        }
        for (_, _, v) in &entries {
            props.extend_from_slice(v);
        }
        self.cfb.stream(node, "properties", props)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// 읽기
// ---------------------------------------------------------------------------------------------

struct R<'a> {
    cf: CompoundFile<'a>,
    paths: Vec<Vec<u16>>,
    objects: usize,
    stream_bytes: usize,
    /// 이미 읽은 저장소: 저장소는 부모 하나의 것이라 두 번째 강한 참조는 거절한다(하위 나무 전체를 다시 짓는다).
    owned: HashSet<usize>,
    /// 지금까지 나무에 복사한 약한 참조 경로의 바이트.
    path_bytes: usize,
}

const MAX_DEPTH: usize = 200;
const MAX_OBJECTS: usize = 2_000_000;
/// 읽어 들이는 스트림(속성, 색인, 에센스) 바이트의 합.
const MAX_STREAM_BYTES: usize = 2 << 30;
const MAX_PATH_BYTES: usize = 64 << 20;

/// AAF 복합 파일의 객체 나무(뿌리 객체).
pub(crate) fn read(bytes: &[u8]) -> Result<Obj, String> {
    let cf = CompoundFile::open(bytes)?;
    cf.validate_root_chain()?;
    let mut paths = Vec::new();
    if let Some(rp) = cf.find("referenced properties").and_then(|id| cf.read(id).ok())
        && rp.len() >= 7
    {
        let count = usize::from(u16::from_le_bytes([rp[1], rp[2]]));
        let mut cur = Vec::new();
        for c in rp[7..].as_chunks::<2>().0 {
            let pid = u16::from_le_bytes(*c);
            if pid == 0 {
                paths.push(std::mem::take(&mut cur));
                if paths.len() == count {
                    break;
                }
            } else {
                cur.push(pid);
            }
        }
    }
    let mut r = R {
        cf,
        paths,
        objects: 0,
        stream_bytes: 0,
        owned: HashSet::new(),
        path_bytes: 0,
    };
    r.obj(0, 0)
}

fn rd_u16(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..)?.first_chunk::<2>().map(|c| u16::from_le_bytes(*c))
}
fn rd_u32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..)?.first_chunk::<4>().map(|c| u32::from_le_bytes(*c))
}

impl R<'_> {
    fn child(&self, parent: usize, name: &str) -> Result<usize, String> {
        self.cf
            .child(parent, name)
            .ok_or_else(|| tf!("저장소나 스트림 \"{name}\"이(가) 없습니다", name))
    }

    fn stream(&mut self, parent: usize, name: &str) -> Result<Vec<u8>, String> {
        let id = self.child(parent, name)?;
        let data = self.cf.read(id)?;
        self.stream_bytes = self
            .stream_bytes
            .checked_add(data.len())
            .filter(|&n| n <= MAX_STREAM_BYTES)
            .ok_or(t!("AAF 스트림이 메모리 한계를 넘습니다"))?;
        Ok(data)
    }

    fn path(&mut self, tag: u16) -> Result<Vec<u16>, String> {
        let path = self.paths.get(usize::from(tag)).cloned().unwrap_or_default();
        self.path_bytes = self.path_bytes.saturating_add(path.len() * 2);
        if self.path_bytes > MAX_PATH_BYTES {
            return Err(t!("약한 참조 경로가 메모리 한계를 넘습니다").into());
        }
        Ok(path)
    }

    fn obj(&mut self, entry: usize, depth: usize) -> Result<Obj, String> {
        if depth > MAX_DEPTH {
            return Err(t!("객체가 너무 깊이 들어 있습니다").into());
        }
        if !self.owned.insert(entry) {
            return Err(t!("저장소 하나를 두 참조가 가집니다").into());
        }
        self.objects += 1;
        if self.objects > MAX_OBJECTS {
            return Err(t!("객체가 너무 많습니다").into());
        }
        let e = self.cf.entry(entry).ok_or(t!("잘못된 디렉터리 항목"))?;
        if !matches!(e.kind, EntryKind::Root | EntryKind::Storage) {
            return Err(tf!("\"{name}\"은(는) 저장소가 아닙니다", name = e.name));
        }
        let mut o = Obj::new(e.clsid);
        let props = self.stream(entry, "properties")?;
        let [order, _, lo, hi, tail @ ..] = props.as_slice() else {
            return Err(t!("짧은 properties 스트림").into());
        };
        if *order != BYTE_ORDER_LE {
            return Err(t!("빅 엔디언 AAF 파일은 읽지 못합니다").into());
        }
        let count = usize::from(u16::from_le_bytes([*lo, *hi]));
        let (headers, mut payload) = tail.split_at_checked(count * 6).ok_or(t!("잘린 속성 색인"))?;
        let mut seen = HashSet::with_capacity(count);
        for h in headers.as_chunks::<6>().0 {
            let pid = u16::from_le_bytes([h[0], h[1]]);
            let sf = u16::from_le_bytes([h[2], h[3]]);
            let len = usize::from(u16::from_le_bytes([h[4], h[5]]));
            if !seen.insert(pid) {
                return Err(t!("같은 속성 ID가 두 번 나옵니다").into());
            }
            let (v, rest) = payload.split_at_checked(len).ok_or(t!("잘린 속성 값"))?;
            payload = rest;
            let value = match sf {
                SF_STRONG => {
                    let c = self.child(entry, &utf16_of(v))?;
                    Value::Strong(Box::new(self.obj(c, depth + 1)?))
                }
                SF_STRONG_VECTOR | SF_STRONG_SET => {
                    let name = utf16_of(v);
                    let idx = self.stream(entry, &format!("{name} index"))?;
                    let count = rd_u32(&idx, 0).ok_or(t!("짧은 모음 색인"))? as usize;
                    let mut items = Vec::new();
                    if sf == SF_STRONG_VECTOR {
                        for k in 0..count {
                            let key = rd_u32(&idx, 12 + k * 4).ok_or(t!("짧은 벡터 색인"))?;
                            let c = self.child(entry, &format!("{name}{{{key:x}}}"))?;
                            items.push(self.obj(c, depth + 1)?);
                        }
                        Value::StrongVec(items)
                    } else {
                        let key_pid = rd_u16(&idx, 12).ok_or(t!("짧은 집합 색인"))?;
                        let key_size = usize::from(*idx.get(14).ok_or(t!("짧은 집합 색인"))?);
                        let stride = 8 + key_size;
                        for k in 0..count {
                            let key = rd_u32(&idx, 15 + k * stride).ok_or(t!("짧은 집합 색인"))?;
                            let c = self.child(entry, &format!("{name}{{{key:x}}}"))?;
                            items.push(self.obj(c, depth + 1)?);
                        }
                        Value::StrongSet(items, key_pid)
                    }
                }
                SF_WEAK => {
                    let (Some(tag), Some(key_pid), Some(&size)) = (rd_u16(v, 0), rd_u16(v, 2), v.get(4)) else {
                        return Err(t!("짧은 약한 참조").into());
                    };
                    let key = v.get(5..5 + usize::from(size)).ok_or(t!("짧은 약한 참조"))?.to_vec();
                    Value::Weak(self.path(tag)?, key_pid, key)
                }
                SF_WEAK_VECTOR | SF_WEAK_SET => {
                    let name = utf16_of(v);
                    let idx = self.stream(entry, &format!("{name} index"))?;
                    let (Some(count), Some(tag), Some(key_pid), Some(&size)) =
                        (rd_u32(&idx, 0), rd_u16(&idx, 4), rd_u16(&idx, 6), idx.get(8))
                    else {
                        return Err(t!("짧은 약한 모음 색인").into());
                    };
                    let size = usize::from(size);
                    if count > 0 && size == 0 {
                        return Err(t!("크기가 0인 약한 모음 키").into());
                    }
                    // 키는 모두 색인 안에 있어야 하므로 수가 아니라 색인 길이가 반복을 묶는다.
                    if (count as usize)
                        .checked_mul(size)
                        .and_then(|n| n.checked_add(9))
                        .is_none_or(|end| end > idx.len())
                    {
                        return Err(t!("짧은 약한 모음 색인").into());
                    }
                    let keys = (0..count as usize)
                        .map(|k| idx[9 + k * size..9 + (k + 1) * size].to_vec())
                        .collect();
                    Value::WeakVec(self.path(tag)?, key_pid, keys)
                }
                SF_DATA_STREAM => {
                    let name = utf16_of(v.get(1..).unwrap_or(&[]));
                    Value::Stream(self.stream(entry, &name)?)
                }
                _ => Value::Data(v.to_vec()),
            };
            o.props.push((pid, value));
        }
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_round_trip_through_structured_storage() {
        let leaf = |n: u8| {
            Obj::new([n; 16])
                .data_prop(0x1B01, vec![n; 16])
                .data_prop(0x1B02, utf16z("이름"))
        };
        let root = Obj::new([1; 16])
            .with(0x0002, Value::Strong(Box::new(leaf(2))))
            .with(0x1001, Value::StrongVec(vec![leaf(3), leaf(4)]))
            .with(0x2605, Value::StrongSet(vec![leaf(5)], 0x1B01))
            .with(0x0201, Value::Weak(vec![2, 0x3B04, 0x2605], 0x1B01, vec![5; 16]))
            .with(
                0x1E09,
                Value::WeakVec(vec![2, 0x3B04, 0x2604], 0x1B01, vec![vec![6; 16]]),
            )
            .with(0x2702, Value::Stream(vec![9; 5000]));
        for version in [Version::V3, Version::V4] {
            let bytes = write(&root, version).unwrap();
            assert_eq!(read(&bytes).unwrap(), root);
        }
    }
}
