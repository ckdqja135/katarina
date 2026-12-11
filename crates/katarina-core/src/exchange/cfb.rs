//! 복합 파일(Compound File Binary, "OLE 구조화 저장소") 읽기·쓰기: AAF 파일의 그릇이다. 마이크로소프트의 공개
//! 명세 [MS-CFB]를 따르고, 짜임은 craft-libs의 `craft-cfb`(MIT/Apache, FilmCraft가 쓰는 것)를 옮겼다.
//!
//! 복합 파일은 한 파일 안의 작은 FAT 파일 시스템이다. 고정 크기 섹터(버전 3은 512바이트, 4는 4096바이트)가
//! 할당표(FAT)로 이어지고, 128바이트 디렉터리 항목들이 저장소마다 형제의 레드-블랙 나무를 이루며, 4096바이트보다
//! 작은 스트림은 64바이트 미니 섹터의 "미니 스트림"에 들어간다.
//!
//! 읽기는 믿을 수 없는 입력이다: 모든 사슬은 범위와 고리를 검사하고, 망가진 파일은 패닉이나 끝없는 반복이 아니라
//! 오류가 된다.
//!
//! ```text
//!  머리 섹터 │ 스트림 섹터들 │ 미니 스트림 │ 미니 FAT │ 디렉터리 │ FAT │ (DIFAT)
//! ```

use std::cmp::Ordering;
use std::collections::HashMap;

use katarina_i18n::{t, tf};

/// 머리의 서명(§2.2).
pub const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const MAXREGSECT: u32 = 0xFFFF_FFFA;
const DIFSECT: u32 = 0xFFFF_FFFC;
const FATSECT: u32 = 0xFFFF_FFFD;
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const FREESECT: u32 = 0xFFFF_FFFF;
const NOSTREAM: u32 = 0xFFFF_FFFF;
/// 이보다 짧은 스트림은 미니 스트림에 산다.
const MINI_STREAM_CUTOFF: u32 = 4096;
const MINI_SECTOR_SIZE: usize = 64;
/// 항목 이름의 최대 길이(UTF-16 단위, 끝의 NUL 빼고).
const MAX_NAME_LEN: usize = 31;
/// 읽는 스트림 하나의 최대 크기.
const MAX_STREAM_SIZE: u64 = 1 << 31;
/// 디렉터리 항목 수의 한계.
const MAX_DIR_ENTRIES: usize = 1 << 20;

/// `head`가 복합 파일 서명으로 시작하는지.
pub fn sniff(head: &[u8]) -> bool {
    head.starts_with(&SIGNATURE)
}

fn upper(u: u16) -> u16 {
    if (u16::from(b'a')..=u16::from(b'z')).contains(&u) {
        return u - 32;
    }
    if u < 0x80 {
        return u;
    }
    match char::from_u32(u32::from(u)) {
        Some(c) => {
            let mut up = c.to_uppercase();
            match (up.next(), up.next()) {
                (Some(x), None) if (x as u32) <= 0xFFFF => x as u32 as u16,
                _ => u,
            }
        }
        None => u,
    }
}

/// 형제 항목의 순서(§2.6.4): 짧은 이름이 먼저, 같으면 대문자로 바꾼 UTF-16 단위끼리 비교.
fn compare_names(a: &str, b: &str) -> Ordering {
    let (la, lb) = (a.encode_utf16().count(), b.encode_utf16().count());
    la.cmp(&lb)
        .then_with(|| a.encode_utf16().map(upper).cmp(b.encode_utf16().map(upper)))
}

fn name_key(name: &str) -> Vec<u16> {
    name.encode_utf16().map(upper).collect()
}

/// 항목 이름 검사(§2.6.1): UTF-16 1–31단위, `/ \ : !`와 NUL이 없어야 한다.
fn validate_name(name: &str) -> Result<(), String> {
    let n = name.encode_utf16().count();
    if n == 0 || n > MAX_NAME_LEN || name.contains(['/', '\\', ':', '!', '\0']) {
        return Err(tf!("쓸 수 없는 항목 이름 {name}", name = format!("{name:?}")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// 쓰기
// ---------------------------------------------------------------------------------------------

/// 파일 형식 버전.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Version {
    /// 512바이트 섹터.
    V3,
    /// 4096바이트 섹터.
    #[default]
    V4,
}

impl Version {
    fn sector_size(self) -> usize {
        match self {
            Version::V3 => 512,
            Version::V4 => 4096,
        }
    }
}

/// [`Writer`]에 더한 저장소나 스트림.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeId(usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Root,
    Storage,
    Stream,
}

struct Node {
    name: String,
    kind: Kind,
    clsid: [u8; 16],
    data: Vec<u8>,
    children: Vec<usize>,
    /// 대문자로 바꾼 이름으로 찾는 자식(같은 이름 검사가 O(1)이다).
    child_keys: HashMap<Vec<u16>, usize>,
}

/// 메모리에서 복합 파일을 짓는다. 모든 사슬은 이어진 섹터에 놓이고, 형제 나무는 균형 잡힌 이진 탐색 나무를
/// 올바른 레드-블랙 나무로 칠한 것이다.
pub struct Writer {
    version: Version,
    nodes: Vec<Node>,
}

impl Writer {
    /// 뿌리 저장소.
    pub const ROOT: NodeId = NodeId(0);

    pub fn new(version: Version) -> Self {
        Writer {
            version,
            nodes: vec![Node {
                name: "Root Entry".into(),
                kind: Kind::Root,
                clsid: [0; 16],
                data: Vec::new(),
                children: Vec::new(),
                child_keys: HashMap::new(),
            }],
        }
    }

    fn add(
        &mut self,
        parent: NodeId,
        name: &str,
        kind: Kind,
        clsid: [u8; 16],
        data: Vec<u8>,
    ) -> Result<NodeId, String> {
        validate_name(name)?;
        let p = self.nodes.get(parent.0).ok_or(t!("없는 저장소"))?;
        if p.kind == Kind::Stream {
            return Err(tf!("{name}은(는) 저장소가 아닙니다", name = format!("{:?}", p.name)));
        }
        let key = name_key(name);
        if p.child_keys.contains_key(&key) {
            return Err(tf!("같은 이름의 항목 {name}", name = format!("{name:?}")));
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            name: name.to_string(),
            kind,
            clsid,
            data,
            children: Vec::new(),
            child_keys: HashMap::new(),
        });
        let p = &mut self.nodes[parent.0];
        p.children.push(id);
        p.child_keys.insert(key, id);
        Ok(NodeId(id))
    }

    /// `parent` 아래에 저장소를 더한다.
    pub fn storage(&mut self, parent: NodeId, name: &str, clsid: [u8; 16]) -> Result<NodeId, String> {
        self.add(parent, name, Kind::Storage, clsid, Vec::new())
    }

    /// `parent` 아래에 스트림을 더한다.
    pub fn stream(&mut self, parent: NodeId, name: &str, data: Vec<u8>) -> Result<NodeId, String> {
        self.add(parent, name, Kind::Stream, [0; 16], data)
    }

    /// 저장소(또는 뿌리)의 클래스 ID.
    pub fn set_clsid(&mut self, node: NodeId, clsid: [u8; 16]) {
        if let Some(n) = self.nodes.get_mut(node.0) {
            n.clsid = clsid;
        }
    }

    /// 배치하고 파일의 바이트를 돌려준다.
    pub fn finish(self) -> Vec<u8> {
        let ss = self.version.sector_size();
        let layout = self.layout();
        let fat = layout.fat(ss / 4);
        let minifat = layout.mini_fat(ss / 4);
        let dir = self.directory(&layout);
        let mut out = self.header(&layout);
        let pad = |out: &mut Vec<u8>, unit: usize| {
            let r = out.len() % unit;
            if r != 0 {
                out.resize(out.len() + unit - r, 0);
            }
        };
        let big = |n: &Node| n.kind == Kind::Stream && n.data.len() as u64 >= u64::from(MINI_STREAM_CUTOFF);
        let small = |n: &Node| n.kind == Kind::Stream && !n.data.is_empty() && !big(n);
        for &n in &layout.order {
            if big(&self.nodes[n]) {
                out.extend_from_slice(&self.nodes[n].data);
                pad(&mut out, ss);
            }
        }
        for &n in &layout.order {
            if small(&self.nodes[n]) {
                out.extend_from_slice(&self.nodes[n].data);
                pad(&mut out, MINI_SECTOR_SIZE);
            }
        }
        pad(&mut out, ss);
        for v in &minifat {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&dir);
        for v in &fat {
            out.extend_from_slice(&v.to_le_bytes());
        }
        layout.write_difat(&mut out, ss);
        debug_assert_eq!(out.len(), (layout.total + 1) * ss);
        out
    }

    /// 디렉터리 순서(뿌리부터 깊이 우선 전위)와 스트림마다 놓일 섹터.
    fn layout(&self) -> Layout {
        let ss = self.version.sector_size();
        let mut order = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![0usize];
        while let Some(n) = stack.pop() {
            order.push(n);
            stack.extend(self.nodes[n].children.iter().rev());
        }
        let mut dir_index = vec![0u32; self.nodes.len()];
        for (i, &n) in order.iter().enumerate() {
            dir_index[n] = i as u32;
        }
        let mut start = vec![ENDOFCHAIN; self.nodes.len()];
        let mut next_sector = 0u32;
        let mut big_chains = Vec::new();
        let mut next_mini = 0u32;
        let mut mini_chains = Vec::new();
        for &n in &order {
            let node = &self.nodes[n];
            if node.kind == Kind::Stream && node.data.len() as u64 >= u64::from(MINI_STREAM_CUTOFF) {
                let count = node.data.len().div_ceil(ss) as u32;
                start[n] = next_sector;
                big_chains.push((next_sector, count));
                next_sector += count;
            }
        }
        for &n in &order {
            let node = &self.nodes[n];
            if node.kind == Kind::Stream
                && !node.data.is_empty()
                && (node.data.len() as u64) < u64::from(MINI_STREAM_CUTOFF)
            {
                let count = node.data.len().div_ceil(MINI_SECTOR_SIZE) as u32;
                start[n] = next_mini;
                mini_chains.push((next_mini, count));
                next_mini += count;
            }
        }
        let mini_bytes = next_mini as usize * MINI_SECTOR_SIZE;
        let mini_stream_sectors = mini_bytes.div_ceil(ss) as u32;
        let mini_stream_start = if mini_stream_sectors > 0 {
            next_sector
        } else {
            ENDOFCHAIN
        };
        next_sector += mini_stream_sectors;
        let minifat_sectors = (next_mini as usize * 4).div_ceil(ss) as u32;
        let minifat_start = if minifat_sectors > 0 { next_sector } else { ENDOFCHAIN };
        next_sector += minifat_sectors;
        let dir_sectors = (order.len() * 128).div_ceil(ss) as u32;
        let dir_start = next_sector;
        next_sector += dir_sectors;
        let (fat_n, difat_n) = fat_sector_counts(next_sector as usize, ss / 4);
        let fat_start = next_sector;
        let difat_start = fat_start + fat_n as u32;
        Layout {
            order,
            dir_index,
            start,
            big_chains,
            mini_chains,
            mini_bytes,
            mini_stream_sectors,
            mini_stream_start,
            minifat_sectors,
            minifat_start,
            dir_sectors,
            dir_start,
            fat_n,
            difat_n,
            fat_start,
            difat_start,
            total: next_sector as usize + fat_n + difat_n,
        }
    }

    /// 디렉터리 섹터들: 디렉터리 순서대로 노드마다 128바이트, 남는 자리는 빈 항목.
    fn directory(&self, l: &Layout) -> Vec<u8> {
        let ss = self.version.sector_size();
        // (왼쪽, 오른쪽, 자식, 색)
        let mut tree = vec![(NOSTREAM, NOSTREAM, NOSTREAM, 1u8); self.nodes.len()];
        for (p, node) in self.nodes.iter().enumerate() {
            if node.kind == Kind::Stream || node.children.is_empty() {
                continue;
            }
            let mut kids = node.children.clone();
            kids.sort_by(|&a, &b| compare_names(&self.nodes[a].name, &self.nodes[b].name));
            let height = (usize::BITS - (kids.len() + 1).leading_zeros() - 1) as usize;
            let perfect = (1usize << height) - 1 == kids.len();
            tree[p].2 = build_tree(&kids, 0, perfect, height, &mut tree, &l.dir_index);
        }
        let mut dir = Vec::with_capacity(l.dir_sectors as usize * ss);
        for &n in &l.order {
            dir.extend_from_slice(&self.dir_entry(l, n, tree[n]));
        }
        while dir.len() < l.dir_sectors as usize * ss {
            let mut e = [0u8; 128];
            e[68..80].copy_from_slice(&[0xFF; 12]);
            dir.extend_from_slice(&e);
        }
        dir
    }

    fn dir_entry(&self, l: &Layout, n: usize, (left, right, child, colour): (u32, u32, u32, u8)) -> [u8; 128] {
        let node = &self.nodes[n];
        let mut e = [0u8; 128];
        let units: Vec<u16> = node.name.encode_utf16().collect();
        for (i, u) in units.iter().enumerate() {
            e[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        e[64..66].copy_from_slice(&(((units.len() + 1) * 2) as u16).to_le_bytes());
        e[66] = match node.kind {
            Kind::Root => 5,
            Kind::Storage => 1,
            Kind::Stream => 2,
        };
        e[67] = if node.kind == Kind::Root { 1 } else { colour };
        e[68..72].copy_from_slice(&left.to_le_bytes());
        e[72..76].copy_from_slice(&right.to_le_bytes());
        e[76..80].copy_from_slice(&child.to_le_bytes());
        e[80..96].copy_from_slice(&node.clsid);
        let (st, size) = match node.kind {
            Kind::Root => (l.mini_stream_start, l.mini_bytes as u64),
            Kind::Storage => (0, 0),
            Kind::Stream if node.data.is_empty() => (ENDOFCHAIN, 0),
            Kind::Stream => (l.start[n], node.data.len() as u64),
        };
        e[116..120].copy_from_slice(&st.to_le_bytes());
        e[120..128].copy_from_slice(&size.to_le_bytes());
        e
    }

    fn header(&self, l: &Layout) -> Vec<u8> {
        let ss = self.version.sector_size();
        let v3 = self.version == Version::V3;
        let mut out = Vec::with_capacity((l.total + 1) * ss);
        out.extend_from_slice(&SIGNATURE);
        out.extend_from_slice(&[0; 16]);
        out.extend_from_slice(&0x003Eu16.to_le_bytes());
        out.extend_from_slice(&(if v3 { 3u16 } else { 4u16 }).to_le_bytes());
        out.extend_from_slice(&0xFFFEu16.to_le_bytes());
        out.extend_from_slice(&(if v3 { 9u16 } else { 12u16 }).to_le_bytes());
        out.extend_from_slice(&6u16.to_le_bytes());
        out.extend_from_slice(&[0; 6]);
        out.extend_from_slice(&(if v3 { 0 } else { l.dir_sectors }).to_le_bytes());
        out.extend_from_slice(&(l.fat_n as u32).to_le_bytes());
        out.extend_from_slice(&l.dir_start.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&MINI_STREAM_CUTOFF.to_le_bytes());
        out.extend_from_slice(&l.minifat_start.to_le_bytes());
        out.extend_from_slice(&l.minifat_sectors.to_le_bytes());
        out.extend_from_slice(&(if l.difat_n > 0 { l.difat_start } else { ENDOFCHAIN }).to_le_bytes());
        out.extend_from_slice(&(l.difat_n as u32).to_le_bytes());
        for i in 0..109 {
            let v = if i < l.fat_n { l.fat_start + i as u32 } else { FREESECT };
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.resize(ss, 0);
        out
    }
}

/// 모든 것이 놓이는 자리.
struct Layout {
    order: Vec<usize>,
    dir_index: Vec<u32>,
    start: Vec<u32>,
    big_chains: Vec<(u32, u32)>,
    mini_chains: Vec<(u32, u32)>,
    mini_bytes: usize,
    mini_stream_sectors: u32,
    mini_stream_start: u32,
    minifat_sectors: u32,
    minifat_start: u32,
    dir_sectors: u32,
    dir_start: u32,
    fat_n: usize,
    difat_n: usize,
    fat_start: u32,
    difat_start: u32,
    /// 머리 뒤의 섹터 수.
    total: usize,
}

/// 다른 섹터 `base`개에 필요한 FAT·DIFAT 섹터 수(FAT는 자신도 가리켜야 한다).
fn fat_sector_counts(base: usize, per_sector: usize) -> (usize, usize) {
    let (mut fat_n, mut difat_n) = (1usize, 0usize);
    loop {
        let total = base + fat_n + difat_n;
        let need_fat = total.div_ceil(per_sector);
        let need_difat = if need_fat > 109 {
            (need_fat - 109).div_ceil(per_sector - 1)
        } else {
            0
        };
        if need_fat == fat_n && need_difat == difat_n {
            return (fat_n, difat_n);
        }
        fat_n = need_fat.max(fat_n);
        difat_n = need_difat.max(difat_n);
    }
}

impl Layout {
    fn fat(&self, per_sector: usize) -> Vec<u32> {
        let mut fat = vec![FREESECT; self.fat_n * per_sector];
        let chain = |first: u32, count: u32, fat: &mut [u32]| {
            for i in 0..count {
                fat[(first + i) as usize] = if i + 1 == count { ENDOFCHAIN } else { first + i + 1 };
            }
        };
        for &(f, c) in &self.big_chains {
            chain(f, c, &mut fat);
        }
        if self.mini_stream_sectors > 0 {
            chain(self.mini_stream_start, self.mini_stream_sectors, &mut fat);
        }
        if self.minifat_sectors > 0 {
            chain(self.minifat_start, self.minifat_sectors, &mut fat);
        }
        chain(self.dir_start, self.dir_sectors, &mut fat);
        for i in 0..self.fat_n {
            fat[self.fat_start as usize + i] = FATSECT;
        }
        for i in 0..self.difat_n {
            fat[self.difat_start as usize + i] = DIFSECT;
        }
        fat
    }

    fn mini_fat(&self, per_sector: usize) -> Vec<u32> {
        let mut minifat = vec![FREESECT; self.minifat_sectors as usize * per_sector];
        for &(f, c) in &self.mini_chains {
            for i in 0..c {
                minifat[(f + i) as usize] = if i + 1 == c { ENDOFCHAIN } else { f + i + 1 };
            }
        }
        minifat
    }

    /// 머리의 109칸 뒤의 FAT 섹터 번호를 담는 DIFAT 섹터들.
    fn write_difat(&self, out: &mut Vec<u8>, ss: usize) {
        let per_sector = ss / 4;
        let mut remaining: Vec<u32> = (109..self.fat_n).map(|i| self.fat_start + i as u32).collect();
        for i in 0..self.difat_n {
            let mut s = Vec::with_capacity(ss);
            let take = remaining.len().min(per_sector - 1);
            for v in remaining.drain(..take) {
                s.extend_from_slice(&v.to_le_bytes());
            }
            while s.len() < ss - 4 {
                s.extend_from_slice(&FREESECT.to_le_bytes());
            }
            let next = if i + 1 < self.difat_n {
                self.difat_start + i as u32 + 1
            } else {
                ENDOFCHAIN
            };
            s.extend_from_slice(&next.to_le_bytes());
            out.extend_from_slice(&s);
        }
    }
}

/// 정렬된 `kids`의 균형 이진 나무. 완전하지 않은 나무의 맨 아래 층은 빨강이라 뿌리에서 잎까지 검정의 수가 같다.
fn build_tree(
    kids: &[usize],
    depth: usize,
    perfect: bool,
    height: usize,
    tree: &mut [(u32, u32, u32, u8)],
    dir_index: &[u32],
) -> u32 {
    if kids.is_empty() {
        return NOSTREAM;
    }
    let mid = kids.len() / 2;
    let n = kids[mid];
    let left = build_tree(&kids[..mid], depth + 1, perfect, height, tree, dir_index);
    let right = build_tree(&kids[mid + 1..], depth + 1, perfect, height, tree, dir_index);
    tree[n].0 = left;
    tree[n].1 = right;
    tree[n].3 = if !perfect && depth == height { 0 } else { 1 };
    dir_index[n]
}

// ---------------------------------------------------------------------------------------------
// 읽기
// ---------------------------------------------------------------------------------------------

/// 디렉터리 항목의 종류(§2.6.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Root,
    Storage,
    Stream,
    /// 할당되지 않았거나 모르는 종류.
    Unknown,
}

/// 디렉터리 항목 하나.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    pub clsid: [u8; 16],
    start: u32,
    size: u64,
    /// 저장소의 자식들(형제 나무의 중위 순서).
    children: Vec<usize>,
    /// 이름으로 정렬한 `children`(이름 찾기가 이진 탐색이다).
    by_name: Vec<usize>,
    left: u32,
    right: u32,
    child: u32,
}

/// 빌린 바이트 위의 복합 파일.
pub struct CompoundFile<'a> {
    data: &'a [u8],
    sector_size: usize,
    mini_cutoff: u64,
    fat: Vec<u32>,
    minifat: Vec<u32>,
    mini_stream: Vec<u8>,
    /// 미니 스트림을 읽지 못한 까닭: 파일은 열리고(큰 스트림은 읽힌다), 미니 스트림의 스트림을 읽으면 이 오류다.
    mini_error: Option<String>,
    entries: Vec<Entry>,
}

// 넘치지 않는 리틀 엔디언 읽기: 끝을 넘으면 0이다.
fn u16_at(b: &[u8], at: usize) -> u16 {
    b.get(at..)
        .and_then(|s| s.first_chunk::<2>())
        .map_or(0, |c| u16::from_le_bytes(*c))
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..)
        .and_then(|s| s.first_chunk::<4>())
        .map_or(0, |c| u32::from_le_bytes(*c))
}
fn u64_at(b: &[u8], at: usize) -> u64 {
    b.get(at..)
        .and_then(|s| s.first_chunk::<8>())
        .map_or(0, |c| u64::from_le_bytes(*c))
}

/// 단위 `index + skip`의 바이트 범위(넘치면 `None`).
fn span(index: usize, skip: usize, unit: usize) -> Option<(usize, usize)> {
    let start = index.checked_add(skip)?.checked_mul(unit)?;
    Some((start, start.checked_add(unit)?))
}

/// `ids`에 두 번 나오는 첫 값.
fn repeated(ids: &[u32]) -> Option<u32> {
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    sorted.windows(2).find(|w| w[0] == w[1]).map(|w| w[0])
}

impl<'a> CompoundFile<'a> {
    /// 머리, FAT, 미니 FAT, 디렉터리, 미니 스트림을 읽는다.
    pub fn open(data: &'a [u8]) -> Result<CompoundFile<'a>, String> {
        if data.len() < 512 || !sniff(data) || u16_at(data, 28) != 0xFFFE {
            return Err(t!("복합 파일이 아닙니다").into());
        }
        let version = u16_at(data, 26);
        let shift = u16_at(data, 30);
        if shift != 9 && shift != 12 {
            return Err(tf!("섹터 크기 2^{shift}", shift));
        }
        if u16_at(data, 32) != 6 {
            return Err(t!("미니 섹터 크기가 64가 아닙니다").into());
        }
        let mut cf = CompoundFile {
            data,
            sector_size: 1usize << shift,
            mini_cutoff: u64::from(u32_at(data, 56)),
            fat: Vec::new(),
            minifat: Vec::new(),
            mini_stream: Vec::new(),
            mini_error: None,
            entries: Vec::new(),
        };
        cf.load_fat(u32_at(data, 44) as usize, u32_at(data, 68))?;
        let dir = cf.read_chain(u32_at(data, 48), None)?;
        let raw = dir.as_chunks::<128>().0;
        if raw.len() > MAX_DIR_ENTRIES {
            return Err(tf!("디렉터리 항목이 너무 많습니다({n}개)", n = raw.len()));
        }
        cf.entries = raw.iter().map(|e| parse_entry(e, version)).collect();
        let (root_start, root_size) = match cf.entries.first() {
            Some(root) if root.kind == EntryKind::Root => (root.start, root.size),
            _ => return Err(t!("첫 디렉터리 항목이 뿌리가 아닙니다").into()),
        };
        let first_minifat = u32_at(data, 60);
        if first_minifat <= MAXREGSECT {
            let mf = cf.read_chain(first_minifat, None)?;
            cf.minifat = mf.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        }
        if root_start <= MAXREGSECT && root_size > 0 {
            let size = root_size.min(data.len() as u64) as usize;
            match cf.read_chain(root_start, Some(size)) {
                Ok(m) => cf.mini_stream = m,
                Err(e) => cf.mini_error = Some(e),
            }
        }
        cf.build_tree()?;
        Ok(cf)
    }

    /// 한 사슬이 가질 수 있는 섹터 수의 상한: 파일의 섹터 수.
    fn max_sectors(&self) -> usize {
        self.data.len() / self.sector_size + 1
    }

    /// FAT: 머리의 109칸과 DIFAT 사슬이 가리키는 섹터들.
    fn load_fat(&mut self, n_fat: usize, first_difat: u32) -> Result<(), String> {
        let max_sectors = self.max_sectors();
        if n_fat > max_sectors {
            return Err(tf!("FAT 섹터 {n_fat}개는 파일보다 큽니다", n_fat));
        }
        let mut fat_sectors: Vec<u32> = (0..109)
            .map(|i| u32_at(self.data, 76 + i * 4))
            .filter(|&s| s <= MAXREGSECT)
            .collect();
        let mut d = first_difat;
        let mut seen = 0;
        while d <= MAXREGSECT && fat_sectors.len() < n_fat {
            seen += 1;
            if seen > max_sectors {
                return Err(t!("DIFAT 사슬이 고리를 이룹니다").into());
            }
            let s = self.sector(d)?;
            let per = self.sector_size / 4 - 1;
            fat_sectors.extend((0..per).map(|i| u32_at(s, i * 4)).filter(|&v| v <= MAXREGSECT));
            d = u32_at(s, per * 4);
        }
        fat_sectors.truncate(n_fat);
        if let Some(dup) = repeated(&fat_sectors) {
            return Err(tf!("FAT 섹터 {dup}이(가) 두 번 나옵니다", dup));
        }
        let mut fat = Vec::with_capacity(fat_sectors.len().saturating_mul(self.sector_size / 4));
        for s in fat_sectors {
            fat.extend(
                self.sector(s)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_le_bytes(*c)),
            );
        }
        self.fat = fat;
        Ok(())
    }

    /// 섹터 `n` 전체.
    fn sector(&self, n: u32) -> Result<&'a [u8], String> {
        let s = self.sector_tail(n)?;
        if s.len() < self.sector_size {
            return Err(tf!("섹터 {n}이(가) 파일 밖에 있습니다", n));
        }
        Ok(s)
    }

    /// 섹터 `n`, 파일이 그 안에서 끝나면 있는 만큼(비어 있지 않다).
    fn sector_tail(&self, n: u32) -> Result<&'a [u8], String> {
        let outside = || tf!("섹터 {n}이(가) 파일 밖에 있습니다", n);
        if n > MAXREGSECT {
            return Err(outside());
        }
        let (start, end) = span(n as usize, 1, self.sector_size).ok_or_else(outside)?;
        self.data
            .get(start..end.min(self.data.len()))
            .filter(|s| !s.is_empty())
            .ok_or_else(outside)
    }

    /// `start`에서 시작하는 사슬의 섹터 번호들(전부, 또는 앞의 `want`개).
    fn chain_ids(&self, start: u32, want: Option<usize>) -> Result<Vec<u32>, String> {
        let max_steps = self.max_sectors();
        let want = want.unwrap_or(usize::MAX);
        let mut ids = Vec::new();
        let mut s = start;
        while s != ENDOFCHAIN && ids.len() < want {
            if s > MAXREGSECT {
                return Err(tf!("사슬에 잘못된 섹터 {s}", s = format!("{s:#x}")));
            }
            if ids.len() >= max_steps {
                return Err(t!("섹터 사슬이 고리를 이룹니다").into());
            }
            ids.push(s);
            if ids.len() == want {
                break;
            }
            s = *self
                .fat
                .get(s as usize)
                .ok_or_else(|| tf!("섹터 {s}의 FAT 항목이 없습니다", s))?;
        }
        if repeated(&ids).is_some() {
            return Err(t!("섹터 사슬이 고리를 이룹니다").into());
        }
        Ok(ids)
    }

    /// 보통 섹터 사슬을 `limit`바이트까지 잇는다.
    fn read_chain(&self, start: u32, limit: Option<usize>) -> Result<Vec<u8>, String> {
        let ids = self.chain_ids(start, limit.map(|l| l.div_ceil(self.sector_size)))?;
        let cap = limit.unwrap_or(ids.len().saturating_mul(self.sector_size));
        let mut out = Vec::with_capacity(cap.min(self.data.len()));
        for (i, &s) in ids.iter().enumerate() {
            let b = self.sector_tail(s)?;
            if b.len() < self.sector_size && i + 1 != ids.len() {
                return Err(tf!("섹터 {s}이(가) 사슬 가운데에서 잘렸습니다", s));
            }
            out.extend_from_slice(b);
        }
        if let Some(l) = limit {
            out.truncate(l);
        }
        Ok(out)
    }

    /// 미니 스트림에 있는 스트림의 `size`바이트.
    fn read_mini_chain(&self, start: u32, size: usize) -> Result<Vec<u8>, String> {
        if let Some(e) = &self.mini_error {
            return Err(e.clone());
        }
        let want = size.div_ceil(MINI_SECTOR_SIZE);
        let mut ids = Vec::new();
        let mut s = start;
        while ids.len() < want {
            if s > MAXREGSECT {
                return Err(t!("미니 스트림 사슬이 일찍 끝납니다").into());
            }
            ids.push(s);
            s = *self.minifat.get(s as usize).ok_or(t!("미니 FAT 항목이 없습니다"))?;
        }
        if repeated(&ids).is_some() {
            return Err(t!("미니 섹터 사슬이 고리를 이룹니다").into());
        }
        let mut out = Vec::with_capacity(size);
        for (i, &s) in ids.iter().enumerate() {
            let b = span(s as usize, 0, MINI_SECTOR_SIZE)
                .and_then(|(start, end)| self.mini_stream.get(start..end.min(self.mini_stream.len())))
                .filter(|b| !b.is_empty())
                .ok_or(t!("미니 섹터가 미니 스트림 밖에 있습니다"))?;
            if b.len() < MINI_SECTOR_SIZE && i + 1 != ids.len() {
                return Err(t!("미니 섹터가 사슬 가운데에서 잘렸습니다").into());
            }
            out.extend_from_slice(b);
        }
        if out.len() < size {
            return Err(t!("스트림이 잘렸습니다").into());
        }
        out.truncate(size);
        Ok(out)
    }

    /// 뿌리가 닿는 저장소마다 자식과 이름 색인을 채운다. 고리나 두 부모를 가진 항목은 오류다.
    fn build_tree(&mut self) -> Result<(), String> {
        let n = self.entries.len();
        let mut owned = vec![false; n];
        owned[0] = true;
        let mut pending = vec![0usize];
        while let Some(parent) = pending.pop() {
            let mut kids = Vec::new();
            let mut stack: Vec<usize> = Vec::new();
            let mut cur = self.entries[parent].child;
            loop {
                while let Some(i) = Some(cur as usize).filter(|&i| i < n) {
                    if owned[i] {
                        return Err(tf!("디렉터리 항목 {i}을(를) 두 번 가리킵니다", i));
                    }
                    owned[i] = true;
                    stack.push(i);
                    cur = self.entries[i].left;
                }
                let Some(top) = stack.pop() else { break };
                kids.push(top);
                cur = self.entries[top].right;
            }
            for &k in &kids {
                if matches!(self.entries[k].kind, EntryKind::Root | EntryKind::Storage) {
                    pending.push(k);
                }
            }
            let mut by_name = kids.clone();
            by_name.sort_by(|&a, &b| compare_names(&self.entries[a].name, &self.entries[b].name));
            self.entries[parent].children = kids;
            self.entries[parent].by_name = by_name;
        }
        Ok(())
    }

    /// 뿌리 항목.
    pub fn root(&self) -> &Entry {
        &self.entries[0]
    }

    /// 미니 스트림 사슬 전체에 고리나 잘못된 고리가 없는지(여는 것은 너그럽다).
    pub fn validate_root_chain(&self) -> Result<(), String> {
        let root = self.root();
        if root.size > 0 {
            if root.start == ENDOFCHAIN {
                return Err(t!("미니 스트림의 사슬이 없습니다").into());
            }
            self.chain_ids(root.start, None)?;
        }
        Ok(())
    }

    pub fn entry(&self, id: usize) -> Option<&Entry> {
        self.entries.get(id)
    }

    /// 저장소 `parent`의 `name`이라는 자식(대소문자를 가리지 않는다).
    pub fn child(&self, parent: usize, name: &str) -> Option<usize> {
        let by_name = &self.entries.get(parent)?.by_name;
        let i = by_name.partition_point(|&c| compare_names(&self.entries[c].name, name).is_lt());
        by_name
            .get(i)
            .copied()
            .filter(|&c| compare_names(&self.entries[c].name, name).is_eq())
    }

    /// 뿌리 아래 `/`로 나눈 경로의 항목.
    pub fn find(&self, path: &str) -> Option<usize> {
        let mut cur = 0;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            cur = self.child(cur, part)?;
        }
        Some(cur)
    }

    /// 스트림 `id`의 내용.
    pub fn read(&self, id: usize) -> Result<Vec<u8>, String> {
        let e = self.entries.get(id).ok_or(t!("없는 항목"))?;
        if e.kind != EntryKind::Stream {
            return Err(tf!("{name}은(는) 스트림이 아닙니다", name = format!("{:?}", e.name)));
        }
        if e.size > MAX_STREAM_SIZE {
            return Err(tf!("스트림 {name}이(가) 너무 큽니다", name = format!("{:?}", e.name)));
        }
        if e.size == 0 {
            return Ok(Vec::new());
        }
        let size = usize::try_from(e.size)
            .ok()
            .filter(|&s| s <= self.data.len())
            .ok_or_else(|| tf!("스트림 {name}이(가) 파일보다 큽니다", name = format!("{:?}", e.name)))?;
        if e.size < self.mini_cutoff {
            return self.read_mini_chain(e.start, size);
        }
        let out = self.read_chain(e.start, Some(size))?;
        if out.len() < size {
            return Err(t!("스트림이 잘렸습니다").into());
        }
        Ok(out)
    }
}

fn entry_name(b: &[u8; 128]) -> String {
    let len = (u16_at(b, 64) as usize).min(64);
    let units: Vec<u16> = (0..len / 2).map(|i| u16_at(b, i * 2)).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

fn parse_entry(b: &[u8; 128], version: u16) -> Entry {
    let kind = match b[66] {
        5 => EntryKind::Root,
        1 => EntryKind::Storage,
        2 => EntryKind::Stream,
        _ => EntryKind::Unknown,
    };
    let size = u64_at(b, 120);
    let mut clsid = [0u8; 16];
    clsid.copy_from_slice(&b[80..96]);
    Entry {
        name: entry_name(b),
        kind,
        clsid,
        start: u32_at(b, 116),
        // 버전 4만 64비트 크기다. 이전 파일은 위쪽 절반에 쓰레기를 둘 수 있다(§2.6.3).
        size: if version >= 4 { size } else { size & 0xFFFF_FFFF },
        children: Vec::new(),
        by_name: Vec::new(),
        left: u32_at(b, 68),
        right: u32_at(b, 72),
        child: u32_at(b, 76),
    }
}

impl Entry {
    /// 저장소의 자식들(형제 나무 순서).
    #[cfg(test)]
    pub fn children(&self) -> &[usize] {
        &self.children
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(version: Version) -> Vec<u8> {
        let mut w = Writer::new(version);
        let s = w.storage(Writer::ROOT, "Header-2", [7; 16]).unwrap();
        w.stream(s, "small", vec![1, 2, 3]).unwrap();
        w.stream(s, "big", (0..10_000u32).map(|i| i as u8).collect()).unwrap();
        w.stream(Writer::ROOT, "empty", Vec::new()).unwrap();
        for i in 0..40 {
            w.stream(Writer::ROOT, &format!("item {i}"), vec![i as u8; i * 7])
                .unwrap();
        }
        w.finish()
    }

    #[test]
    fn streams_round_trip_in_both_versions() {
        for version in [Version::V3, Version::V4] {
            let bytes = build(version);
            let cf = CompoundFile::open(&bytes).unwrap();
            cf.validate_root_chain().unwrap();
            let s = cf.find("header-2").unwrap();
            assert_eq!(cf.entry(s).unwrap().clsid, [7; 16]);
            assert_eq!(cf.read(cf.find("Header-2/small").unwrap()).unwrap(), vec![1, 2, 3]);
            let big = cf.read(cf.find("Header-2/big").unwrap()).unwrap();
            assert_eq!(big.len(), 10_000);
            assert_eq!(big[9_999], (9_999u32) as u8);
            assert!(cf.read(cf.find("empty").unwrap()).unwrap().is_empty());
            for i in 0..40 {
                assert_eq!(
                    cf.read(cf.find(&format!("item {i}")).unwrap()).unwrap(),
                    vec![i as u8; i * 7]
                );
            }
            assert_eq!(cf.root().children().len(), 42);
        }
    }

    #[test]
    fn names_are_checked_and_unique() {
        let mut w = Writer::new(Version::V4);
        assert!(w.stream(Writer::ROOT, "a/b", vec![]).is_err());
        assert!(w.stream(Writer::ROOT, &"x".repeat(32), vec![]).is_err());
        w.stream(Writer::ROOT, "Name", vec![]).unwrap();
        assert!(w.stream(Writer::ROOT, "NAME", vec![]).is_err());
    }

    #[test]
    fn damaged_files_give_errors() {
        let bytes = build(Version::V3);
        assert!(CompoundFile::open(&bytes[..300]).is_err());
        assert!(CompoundFile::open(b"not a compound file at all").is_err());
        // 끝을 자르거나 바이트를 뒤집어도 패닉하지 않는다.
        for cut in (512..bytes.len()).step_by(997) {
            let _ = CompoundFile::open(&bytes[..cut]).map(|cf| cf.find("Header-2/big").map(|i| cf.read(i)));
        }
        let mut broken = bytes.clone();
        for i in (0..broken.len()).step_by(61) {
            broken[i] ^= 0xA5;
            let _ = CompoundFile::open(&broken).map(|cf| cf.find("Header-2/small").map(|i| cf.read(i)));
        }
    }
}
