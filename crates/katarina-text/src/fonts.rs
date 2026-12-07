//! 글꼴 목록: 내장 글꼴과 시스템 글꼴, 글꼴·스타일 이름으로 면(face) 고르기, 글자마다 대체 글꼴.
//!
//! FilmCraft(`crates/text/src/fonts.rs`)와 같다.
//!
//! - 내장 글꼴 일곱(Inter Regular·Medium·SemiBold·Bold·Italic, JetBrains Mono, Noto Serif)을 이 순서로 먼저
//!   넣는다. 기본은 Inter Regular다.
//! - 시스템 글꼴은 한 번만, 필요할 때 찾는다(글꼴 목록을 열 때, 또는 내장에 없는 글꼴을 고를 때). 폴더를 네 단계
//!   깊이까지 돌며 `ttf·otf·ttc·otc`(또는 확장자 없이 글꼴 머리를 가진 파일)를 이름 순서로 읽는다. 이미 있는
//!   (글꼴, 스타일)은 건너뛴다(대소문자 무시).
//! - 이름은 `name` 표의 16번(없으면 1번)이 글꼴, 17번(없으면 2번, 없으면 "Regular")이 스타일이다. 굵기는
//!   OS/2의 `usWeightClass`, 기울임은 `fsSelection` 0번 비트이거나 스타일 이름에 italic·oblique가 있을 때다.
//!   윤곽선 표(`glyf`·`CFF `·`CFF2`·`VARC`)가 없는 면(비트맵 글꼴)은 넣지 않는다.
//! - 고르기: 글꼴 이름이 같은(대소문자 무시) 면 가운데 스타일 이름이 같은 것, 없으면 스타일 이름에서 읽은
//!   굵기·기울임에 가장 가까운 것(기울임이 다르면 1000점, 굵기 차이만큼 점수). 원하는 굵기가 600 이상인데 고른
//!   면이 500 이하면 굵게, 원하는 기울임이 없으면 기울여 만든다. 없는 글꼴은 Inter로 대신한다.
//! - 대체: 고른 면에 없는 글자는 내장 글꼴 순서대로, 그다음 [`CJK_FAMILIES`](한글·한자·가나가 있는 시스템
//!   글꼴, 굵기가 가까운 것부터), 그다음 이미 읽은 시스템 글꼴, 마지막으로 Pretendard에서 찾는다. FilmCraft는
//!   내장 다음에 이미 읽은 글꼴만 보므로 한글이 어떤 글꼴로 나올지 그때그때 다르다. Katarina는 한글을 늘 같은
//!   글꼴로 그리도록 이 둘을 더했다.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use skrifa::{FontRef, MetadataProvider, raw::TableProvider};

/// 기본 글꼴.
pub const DEFAULT_FAMILY: &str = "Inter";
/// 기본 스타일.
pub const DEFAULT_STYLE: &str = "Regular";

const INTER_REGULAR: &[u8] = include_bytes!("../../katarina-app/assets/fonts/Inter-Regular.ttf");
const INTER_MEDIUM: &[u8] = include_bytes!("../../katarina-app/assets/fonts/Inter-Medium.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../katarina-app/assets/fonts/Inter-SemiBold.ttf");
const INTER_BOLD: &[u8] = include_bytes!("../../katarina-app/assets/fonts/Inter-Bold.ttf");
const INTER_ITALIC: &[u8] = include_bytes!("../../katarina-app/assets/fonts/Inter-Italic.ttf");
const JETBRAINS_MONO: &[u8] = include_bytes!("../../katarina-app/assets/fonts/JetBrainsMono-Regular.ttf");
const NOTO_SERIF: &[u8] = include_bytes!("../../katarina-app/assets/fonts/NotoSerif-Regular.ttf");
const PRETENDARD_SEMIBOLD: &[u8] = include_bytes!("../../katarina-app/assets/fonts/Pretendard-SemiBold.otf");

/// 한글·한자·가나를 대신 그릴 때 먼저 보는 시스템 글꼴(있는 것만).
pub const CJK_FAMILIES: &[&str] = &[
    "Apple SD Gothic Neo",
    "Malgun Gothic",
    "Noto Sans CJK KR",
    "Noto Sans KR",
    "Hiragino Sans",
    "Yu Gothic",
    "PingFang SC",
    "Microsoft YaHei",
];

/// 면 번호. 프로세스가 끝날 때까지 바뀌지 않는다.
pub type FaceId = usize;

/// 면이 어디서 왔는지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// 앱에 들어 있는 글꼴. 대체 글꼴로 먼저 쓴다.
    Bundled,
    /// 앱에 들어 있지만 대체 글꼴로는 마지막에 쓴다(Pretendard).
    LastResort,
    System,
}

/// 면의 이름과 굵기.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceInfo {
    pub family: String,
    pub style: String,
    pub weight: u16,
    pub italic: bool,
    pub origin: Origin,
}

enum Source {
    Static(&'static [u8]),
    File(PathBuf),
}

/// 읽은 글꼴 파일.
pub(crate) struct Loaded {
    pub bytes: Arc<Vec<u8>>,
    pub index: u32,
    pub shaper: harfrust::Font,
}

impl Loaded {
    pub fn font(&self) -> Option<FontRef<'_>> {
        FontRef::from_index(&self.bytes, self.index).ok()
    }
}

pub(crate) struct Face {
    pub info: FaceInfo,
    source: Source,
    index: u32,
    loaded: OnceLock<Option<Loaded>>,
}

impl Face {
    /// 글꼴 파일을 읽는다(처음 쓸 때 한 번). 읽을 수 없으면 `None`.
    pub fn loaded(&self) -> Option<&Loaded> {
        self.loaded
            .get_or_init(|| {
                let bytes = match &self.source {
                    Source::Static(b) => b.to_vec(),
                    Source::File(path) => fs::read(path).ok()?,
                };
                let bytes = Arc::new(bytes);
                let shaper = harfrust::Font::new(harfrust::font::Blob::from(bytes.to_vec()), self.index)?;
                FontRef::from_index(&bytes, self.index).ok()?;
                Some(Loaded {
                    bytes,
                    index: self.index,
                    shaper,
                })
            })
            .as_ref()
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded.get().is_some_and(Option::is_some)
    }

    /// 글자 `c`의 글리프가 있는지(0번이 아닌 글리프).
    pub fn has(&self, c: char) -> bool {
        self.loaded()
            .and_then(Loaded::font)
            .and_then(|f| f.charmap().map(c))
            .is_some_and(|g| g.to_u32() != 0)
    }
}

struct Db {
    faces: Vec<Arc<Face>>,
    scanned: bool,
}

fn db() -> &'static Mutex<Db> {
    static DB: OnceLock<Mutex<Db>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = Db {
            faces: Vec::new(),
            scanned: false,
        };
        for (bytes, origin) in [
            (INTER_REGULAR, Origin::Bundled),
            (INTER_MEDIUM, Origin::Bundled),
            (INTER_SEMIBOLD, Origin::Bundled),
            (INTER_BOLD, Origin::Bundled),
            (INTER_ITALIC, Origin::Bundled),
            (JETBRAINS_MONO, Origin::Bundled),
            (NOTO_SERIF, Origin::Bundled),
            (PRETENDARD_SEMIBOLD, Origin::LastResort),
        ] {
            for (index, names) in read_faces_bytes(bytes) {
                db.add(names, origin, || Source::Static(bytes), index);
            }
        }
        Mutex::new(db)
    })
}

impl Db {
    fn add(&mut self, names: Names, origin: Origin, source: impl FnOnce() -> Source, index: u32) {
        let duplicate = self.faces.iter().any(|f| {
            f.info.family.eq_ignore_ascii_case(&names.family) && f.info.style.eq_ignore_ascii_case(&names.style)
        });
        if duplicate {
            return;
        }
        self.faces.push(Arc::new(Face {
            info: FaceInfo {
                family: names.family,
                style: names.style,
                weight: names.weight,
                italic: names.italic,
                origin,
            },
            source: source(),
            index,
            loaded: OnceLock::new(),
        }));
    }

    fn scan(&mut self) {
        if self.scanned {
            return;
        }
        self.scanned = true;
        let mut paths = Vec::new();
        for root in system_folders() {
            walk(&root, 0, &mut paths);
        }
        paths.sort();
        for path in paths {
            for (index, names) in read_faces_file(&path) {
                let path = path.clone();
                self.add(names, Origin::System, || Source::File(path), index);
            }
        }
    }
}

pub(crate) fn face(id: FaceId) -> Arc<Face> {
    let db = db().lock().unwrap_or_else(|e| e.into_inner());
    db.faces.get(id).unwrap_or(&db.faces[0]).clone()
}

/// 면의 이름과 굵기.
pub fn face_info(id: FaceId) -> FaceInfo {
    face(id).info.clone()
}

/// 시스템 글꼴을 찾아 둔다(처음 한 번만 시간이 걸린다). 시작할 때 작업 스레드에서 불러 두면 글꼴 목록을
/// 처음 열 때 기다리지 않는다.
pub fn scan_system_fonts() {
    db().lock().unwrap_or_else(|e| e.into_inner()).scan();
}

/// 글꼴 목록: (글꼴 이름, 스타일들). 글꼴은 이름의 바이트 순서, 스타일은 바로 선 것부터 굵기 순, 그다음 기울인
/// 것(FilmCraft와 같다).
pub fn families() -> Vec<(String, Vec<String>)> {
    let mut db = db().lock().unwrap_or_else(|e| e.into_inner());
    db.scan();
    let mut map: std::collections::BTreeMap<String, Vec<(bool, u16, String)>> = Default::default();
    for f in &db.faces {
        let styles = map.entry(f.info.family.clone()).or_default();
        if !styles.iter().any(|s| s.2 == f.info.style) {
            styles.push((f.info.italic, f.info.weight, f.info.style.clone()));
        }
    }
    map.into_iter()
        .map(|(family, mut styles)| {
            styles.sort();
            (family, styles.into_iter().map(|s| s.2).collect())
        })
        .collect()
}

/// 글꼴 `family`의 스타일 목록에 굵게·기울임이 없으면 덧붙인 것(스타일 고르기 목록, FilmCraft와 같다).
pub fn style_choices(family: &str) -> Vec<String> {
    let mut styles = families()
        .into_iter()
        .find(|(f, _)| f.eq_ignore_ascii_case(family))
        .map(|(_, s)| s)
        .unwrap_or_default();
    for extra in ["Bold", "Italic", "Bold Italic"] {
        if !styles.iter().any(|s| s == extra) {
            styles.push(extra.to_string());
        }
    }
    styles
}

/// 고른 면.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub face: FaceId,
    pub synth_bold: bool,
    pub synth_italic: bool,
    /// 그 글꼴이 없어 Inter로 대신했다.
    pub missing: bool,
}

/// 스타일 이름에서 (굵기, 기울임).
fn style_wants(style: &str) -> (u16, bool) {
    let s: String = style
        .to_lowercase()
        .chars()
        .filter(|c| *c != ' ' && *c != '-')
        .collect();
    let italic = s.contains("italic") || s.contains("oblique");
    let weight = if s.contains("thin") || s.contains("hairline") {
        100
    } else if s.contains("extralight") || s.contains("ultralight") {
        200
    } else if s.contains("light") {
        300
    } else if s.contains("medium") {
        500
    } else if s.contains("semibold") || s.contains("demibold") {
        600
    } else if s.contains("extrabold") || s.contains("ultrabold") {
        800
    } else if s.contains("black") || s.contains("heavy") {
        900
    } else if s.contains("bold") {
        700
    } else {
        400
    };
    (weight, italic)
}

/// 글꼴과 스타일 이름으로 면을 고른다.
pub fn resolve(family: &str, style: &str) -> Resolved {
    let family = if family.is_empty() { DEFAULT_FAMILY } else { family };
    let style = if style.is_empty() { DEFAULT_STYLE } else { style };
    let mut db = db().lock().unwrap_or_else(|e| e.into_inner());
    let matching = |db: &Db, family: &str| -> Vec<FaceId> {
        (0..db.faces.len())
            .filter(|&i| db.faces[i].info.family.eq_ignore_ascii_case(family))
            .collect()
    };
    let mut ids = matching(&db, family);
    if ids.is_empty() && !db.scanned && !family.eq_ignore_ascii_case(DEFAULT_FAMILY) {
        db.scan();
        ids = matching(&db, family);
    }
    let mut missing = false;
    if ids.is_empty() {
        missing = !family.eq_ignore_ascii_case(DEFAULT_FAMILY);
        ids = matching(&db, DEFAULT_FAMILY);
    }
    if let Some(&id) = ids
        .iter()
        .find(|&&i| db.faces[i].info.style.eq_ignore_ascii_case(style))
    {
        return Resolved {
            face: id,
            synth_bold: false,
            synth_italic: false,
            missing,
        };
    }
    let (weight, italic) = style_wants(style);
    let face = ids
        .iter()
        .copied()
        .min_by_key(|&i| {
            let f = &db.faces[i].info;
            (
                u32::from(f.italic != italic) * 1000 + u32::from(f.weight.abs_diff(weight)),
                i,
            )
        })
        .unwrap_or(0);
    let chosen = &db.faces[face].info;
    Resolved {
        face,
        synth_bold: weight >= 600 && chosen.weight <= 500,
        synth_italic: italic && !chosen.italic,
        missing,
    }
}

/// 면 `primary`에 없는 글자 `c`를 그릴 면.
pub fn fallback_for(primary: FaceId, c: char) -> FaceId {
    if c.is_whitespace() || c.is_control() {
        return primary;
    }
    let first = face(primary);
    if first.has(c) {
        return primary;
    }
    let faces: Vec<Arc<Face>> = db().lock().unwrap_or_else(|e| e.into_inner()).faces.clone();
    let find = |test: &dyn Fn(&Face) -> bool| (0..faces.len()).find(|&i| test(&faces[i]));
    if let Some(i) = find(&|f| f.info.origin == Origin::Bundled && f.has(c)) {
        return i;
    }
    // 한글·한자·가나: 잘 알려진 시스템 글꼴에서 굵기가 가까운 것.
    let cjk = matches!(c as u32, 0x1100..=0x11FF | 0x2E80..=0x9FFF | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF);
    if cjk {
        if !db().lock().unwrap_or_else(|e| e.into_inner()).scanned {
            scan_system_fonts();
        }
        let faces: Vec<Arc<Face>> = db().lock().unwrap_or_else(|e| e.into_inner()).faces.clone();
        for family in CJK_FAMILIES {
            let best = (0..faces.len())
                .filter(|&i| faces[i].info.family.eq_ignore_ascii_case(family))
                .min_by_key(|&i| {
                    let f = &faces[i].info;
                    (
                        u32::from(f.italic != first.info.italic) * 1000
                            + u32::from(f.weight.abs_diff(first.info.weight)),
                        i,
                    )
                });
            if let Some(i) = best
                && faces[i].has(c)
            {
                return i;
            }
        }
        let faces = db().lock().unwrap_or_else(|e| e.into_inner()).faces.clone();
        return fallback_loaded(&faces, c).unwrap_or(primary);
    }
    fallback_loaded(&faces, c).unwrap_or(primary)
}

/// 이미 읽은 시스템 글꼴, 그다음 Pretendard.
fn fallback_loaded(faces: &[Arc<Face>], c: char) -> Option<FaceId> {
    (0..faces.len())
        .find(|&i| faces[i].info.origin == Origin::System && faces[i].is_loaded() && faces[i].has(c))
        .or_else(|| (0..faces.len()).find(|&i| faces[i].info.origin == Origin::LastResort && faces[i].has(c)))
}

// ------------------------------------------------------------------------------ 시스템 글꼴 찾기

fn system_folders() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut out = Vec::new();
    if cfg!(target_os = "macos") {
        out.push(PathBuf::from("/System/Library/Fonts"));
        out.push(PathBuf::from("/Library/Fonts"));
        if let Some(h) = &home {
            out.push(h.join("Library/Fonts"));
            out.push(h.join("Library/Application Support/Adobe/CoreSync/plugins/livetype"));
        }
    } else if cfg!(windows) {
        let windir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
        out.push(windir.join("Fonts"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            out.push(PathBuf::from(local).join("Microsoft\\Windows\\Fonts"));
        }
        if let Some(roaming) = std::env::var_os("APPDATA") {
            out.push(PathBuf::from(roaming).join("Adobe\\CoreSync\\plugins\\livetype"));
        }
    } else {
        out.push(PathBuf::from("/usr/share/fonts"));
        out.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(h) = &home {
            out.push(h.join(".local/share/fonts"));
            out.push(h.join(".fonts"));
        }
    }
    out
}

/// 폴더를 네 단계 깊이까지 돌며 글꼴 파일을 모은다(링크한 폴더는 따라가지 않는다).
fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if depth < 4 {
                walk(&path, depth + 1, out);
            }
            continue;
        }
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
        let font = match ext.as_deref() {
            Some("ttf" | "otf" | "ttc" | "otc") => true,
            None => {
                let mut head = [0u8; 4];
                fs::File::open(&path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && is_font_magic(&head)
            }
            _ => false,
        };
        if font {
            out.push(path);
        }
    }
}

fn is_font_magic(head: &[u8]) -> bool {
    matches!(head, [0, 1, 0, 0] | b"OTTO" | b"ttcf" | b"true")
}

/// 면 하나의 이름과 굵기.
#[derive(Clone, Debug)]
struct Names {
    family: String,
    style: String,
    weight: u16,
    italic: bool,
}

/// 파일의 일부를 읽는 곳(메모리의 글꼴이나 파일).
trait Bytes {
    fn read_at(&mut self, offset: u64, len: usize) -> Option<Vec<u8>>;
}

impl Bytes for &[u8] {
    fn read_at(&mut self, offset: u64, len: usize) -> Option<Vec<u8>> {
        let start = usize::try_from(offset).ok()?;
        self.get(start..start.checked_add(len)?).map(<[u8]>::to_vec)
    }
}

impl Bytes for fs::File {
    fn read_at(&mut self, offset: u64, len: usize) -> Option<Vec<u8>> {
        self.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0u8; len];
        self.read_exact(&mut buf).ok()?;
        Some(buf)
    }
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *b.get(i)?,
        *b.get(i + 1)?,
        *b.get(i + 2)?,
        *b.get(i + 3)?,
    ]))
}

fn read_faces_bytes(bytes: &'static [u8]) -> Vec<(u32, Names)> {
    let mut src: &[u8] = bytes;
    read_faces(&mut src)
}

fn read_faces_file(path: &Path) -> Vec<(u32, Names)> {
    match fs::File::open(path) {
        Ok(mut f) => read_faces(&mut f),
        Err(_) => Vec::new(),
    }
}

/// 글꼴 파일(하나나 모음)의 면들: 표 목록, `name`, `OS/2`만 읽는다.
fn read_faces(src: &mut impl Bytes) -> Vec<(u32, Names)> {
    let Some(head) = src.read_at(0, 12) else {
        return Vec::new();
    };
    if &head[..4] == b"ttcf" {
        let count = u32_at(&head, 8).unwrap_or(0).min(256);
        let Some(offsets) = src.read_at(12, count as usize * 4) else {
            return Vec::new();
        };
        return (0..count)
            .filter_map(|i| {
                let at = u32_at(&offsets, i as usize * 4)?;
                read_face(src, u64::from(at)).map(|n| (i, n))
            })
            .collect();
    }
    if !is_font_magic(&head[..4]) {
        return Vec::new();
    }
    read_face(src, 0).map(|n| vec![(0, n)]).unwrap_or_default()
}

fn read_face(src: &mut impl Bytes, at: u64) -> Option<Names> {
    let head = src.read_at(at, 12)?;
    let tables = u16_at(&head, 4)? as usize;
    let dir = src.read_at(at + 12, tables * 16)?;
    let mut name = None;
    let mut os2 = None;
    let mut outlines = false;
    for t in 0..tables {
        let rec = &dir[t * 16..t * 16 + 16];
        let tag = &rec[..4];
        let (offset, len) = (u64::from(u32_at(rec, 8)?), u32_at(rec, 12)? as usize);
        match tag {
            b"name" => name = Some((offset, len)),
            b"OS/2" => os2 = Some((offset, len)),
            b"glyf" | b"CFF " | b"CFF2" | b"VARC" => outlines = true,
            _ => {}
        }
    }
    if !outlines {
        return None;
    }
    let (offset, len) = name?;
    let name = src.read_at(offset, len.min(1 << 20))?;
    let family = name_string(&name, 16).or_else(|| name_string(&name, 1))?;
    let style = name_string(&name, 17)
        .or_else(|| name_string(&name, 2))
        .unwrap_or_else(|| DEFAULT_STYLE.to_string());
    let (mut weight, mut italic) = (400, false);
    if let Some((offset, len)) = os2
        && let Some(t) = src.read_at(offset, len.min(64))
    {
        weight = u16_at(&t, 4).unwrap_or(400);
        italic = u16_at(&t, 62).is_some_and(|s| s & 1 != 0);
    }
    let lower = style.to_lowercase();
    italic |= lower.contains("italic") || lower.contains("oblique");
    Some(Names {
        family,
        style,
        weight,
        italic,
    })
}

/// `name` 표에서 `id`번 이름: 윈도 영어(3/1·10, 0x409) > 다른 윈도 > 유니코드 > 맥 로마. 빈 이름은 없는 것으로.
fn name_string(table: &[u8], id: u16) -> Option<String> {
    let count = u16_at(table, 2)? as usize;
    let storage = u16_at(table, 4)? as usize;
    let mut best: Option<(u8, String)> = None;
    for r in 0..count {
        let at = 6 + r * 12;
        let (platform, encoding, language, name_id) = (
            u16_at(table, at)?,
            u16_at(table, at + 2)?,
            u16_at(table, at + 4)?,
            u16_at(table, at + 6)?,
        );
        if name_id != id {
            continue;
        }
        let (len, off) = (u16_at(table, at + 8)? as usize, u16_at(table, at + 10)? as usize);
        let Some(bytes) = table.get(storage + off..storage + off + len) else {
            continue;
        };
        let rank = match (platform, encoding, language) {
            (3, 1 | 10, 0x409) => 0,
            (3, _, _) => 1,
            (0, _, _) => 2,
            (1, 0, _) => 3,
            _ => continue,
        };
        if best.as_ref().is_some_and(|(b, _)| *b <= rank) {
            continue;
        }
        let text = if platform == 1 {
            bytes
                .iter()
                .map(|&b| if b < 128 { b as char } else { '?' })
                .collect::<String>()
        } else {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        };
        let text = text.trim().to_string();
        if !text.is_empty() {
            best = Some((rank, text));
        }
    }
    best.map(|(_, s)| s)
}

/// 면의 세로 치수(px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub x_height: f32,
    pub cap_height: f32,
    /// 밑줄의 위 끝(기준선 아래가 +)과 두께.
    pub underline_pos: f32,
    pub underline_thickness: f32,
    /// 취소선의 위 끝(기준선 위가 −)과 두께.
    pub strikethrough_pos: f32,
    pub strikethrough_thickness: f32,
    pub units_per_em: f32,
}

/// 면 `id`를 `px` 크기로 쓸 때의 치수.
/// 글리프의 세로 원점이 기준선 위로 얼마나 높은지(px). OpenType `VORG`가 있으면 그것, 아니면 잉크 위 끝과
/// `vmtx`의 위 여백. 없거나 터무니없으면 `None`.
pub(crate) fn vertical_origin(id: FaceId, gid: u32, px: f32) -> Option<f32> {
    use skrifa::MetadataProvider;
    use skrifa::raw::TableProvider;
    let f = face(id);
    let font = f.loaded()?.font()?;
    let glyph = skrifa::GlyphId::new(gid);
    let units = match font.vorg() {
        Ok(table) => f32::from(table.vertical_origin_y(glyph)),
        Err(_) => {
            let bounds = font
                .glyph_metrics(
                    skrifa::instance::Size::unscaled(),
                    skrifa::instance::LocationRef::default(),
                )
                .bounds(glyph)?;
            bounds.y_max + f32::from(font.vmtx().ok()?.side_bearing(glyph)?)
        }
    };
    let origin = units * px / metrics(id, px).units_per_em;
    (origin.is_finite() && origin.abs() < px * 4.0).then_some(origin)
}

pub fn metrics(id: FaceId, px: f32) -> Metrics {
    let fallback = Metrics {
        ascent: 0.8 * px,
        descent: 0.2 * px,
        line_gap: 0.0,
        x_height: 0.5 * px,
        cap_height: 0.7 * px,
        underline_pos: 0.1 * px,
        underline_thickness: 0.06 * px,
        strikethrough_pos: -0.28 * px,
        strikethrough_thickness: 0.06 * px,
        units_per_em: 1000.0,
    };
    let face = face(id);
    let Some(font) = face.loaded().and_then(Loaded::font) else {
        return fallback;
    };
    let m = skrifa::metrics::Metrics::new(
        &font,
        skrifa::instance::Size::new(px),
        skrifa::instance::LocationRef::default(),
    );
    let upem = if m.units_per_em == 0 {
        1000.0
    } else {
        f32::from(m.units_per_em)
    };
    let ascent = m.ascent;
    let x_height = m.x_height.unwrap_or(ascent * 0.5);
    let (underline_pos, underline_thickness) = match m.underline {
        Some(d) => (-d.offset, d.thickness.max(px * 0.03)),
        None => (px * 0.1, px * 0.06),
    };
    let strike_size = m.strikeout.map_or(px * 0.06, |d| d.thickness).max(px * 0.03);
    let strike_top = match m.strikeout {
        Some(d) if d.offset > 0.0 && d.offset.is_finite() => d.offset,
        _ => x_height * 0.5 + strike_size * 0.5,
    };
    // OS/2 표의 취소선 위치가 있으면 그것(위 끝).
    let strike_top = font
        .os2()
        .ok()
        .map(|t| f32::from(t.y_strikeout_position()) * px / upem)
        .filter(|v| *v > 0.0 && v.is_finite())
        .unwrap_or(strike_top);
    Metrics {
        ascent,
        descent: -m.descent,
        line_gap: m.leading,
        x_height,
        cap_height: m.cap_height.unwrap_or(ascent * 0.7),
        underline_pos,
        underline_thickness,
        strikethrough_pos: -strike_top,
        strikethrough_thickness: strike_size,
        units_per_em: upem,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_resolve_like_filmcraft() {
        let r = resolve("Inter", "bold");
        assert_eq!(face_info(r.face).style, "Bold");
        assert!(!r.synth_bold && !r.missing);
        let r = resolve("Noto Serif", "Bold Italic");
        assert_eq!(face_info(r.face).family, "Noto Serif");
        assert!(r.synth_bold && r.synth_italic);
        let r = resolve("Inter", "Bold Italic");
        assert_eq!(face_info(r.face).style, "Italic");
        assert!(r.synth_bold && !r.synth_italic);
        let r = resolve("No Such Font 123", "Regular");
        assert!(r.missing);
        assert_eq!(face_info(r.face).family, "Inter");
        // Inter 100px: 위 96.875, 아래 24.121.
        let m = metrics(resolve("Inter", "Regular").face, 100.0);
        assert!(
            (m.ascent - 96.875).abs() < 0.01 && (m.descent - 24.121).abs() < 0.01,
            "{m:?}"
        );
    }

    #[test]
    fn hangul_falls_back_to_a_font_that_has_it() {
        let inter = resolve("Inter", "Regular").face;
        let f = fallback_for(inter, '가');
        assert!(face(f).has('가'), "{:?}", face_info(f));
        assert_eq!(fallback_for(inter, 'A'), inter);
    }
}
