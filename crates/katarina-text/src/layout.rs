//! 문단 배치: 대체 글꼴, 양방향 글자(UAX #9), 글자 모양 잡기(harfrust: 커닝, 합자, 결합 문자), 줄바꿈
//! (UAX #14), 정렬, 행간, 자간, 기준선 이동, 대문자·작은 대문자, 밑줄, 취소선. FilmCraft(`crates/text/src/
//! layout.rs`)와 같은 규칙이고, 결과는 캐시한다.
//!
//! 좌표는 픽셀, y는 아래가 +다. **점 텍스트**(`width == None`)는 첫 기준선 위의 정렬점이 원점이다: 왼쪽·양쪽
//! 정렬은 줄의 왼쪽 끝, 가운데는 가운데, 오른쪽은 오른쪽 끝. **영역 텍스트**(`width == Some(w)`)는 상자의
//! 왼쪽 위가 원점이고 `w`에서 줄을 바꾼다. 첫 기준선은 상자 위에서 글꼴의 위 높이(ascent)만큼 아래다.
//!
//! **세로 텍스트**(`vertical`)는 언제나 점 텍스트다. 줄바꿈마다 한 단(column)이고 단은 오른쪽에서 왼쪽으로
//! 간다. 글자소 묶음 하나가 한 칸으로, 위에서 아래로 쌓이고 단 가운데에 놓인다(돌리지 않는다). 칸마다 한 줄이라
//! 커서와 누른 자리 찾기는 가로 텍스트와 같다.
//!
//! ```text
//!   점 텍스트(가운데)         영역 텍스트
//!   ───── Hello ─────        ┌────────────┐ ← 원점(0, 0)
//!         ^ 원점(0, 0)        │Hello world │
//!                            │wraps here  │
//!                            └────────────┘
//! ```

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};

use harfrust::{Direction, Feature, Tag};
use unicode_bidi::{BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

use crate::fonts::{self, FaceId};

/// 작은 대문자의 크기(언제나 만들어 쓴다).
pub const SMALL_CAPS_SCALE: f32 = 0.78;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Caps {
    #[default]
    Normal,
    All,
    Small,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// 글자 서식.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub family: String,
    pub style: String,
    /// 글자 크기(px).
    pub size: f32,
    /// 자간(1/1000 em, 글자 묶음마다 뒤에 더한다).
    pub tracking: f32,
    pub kerning: bool,
    pub ligatures: bool,
    /// 기준선 이동(px, 위가 +).
    pub baseline_shift: f32,
    pub faux_bold: bool,
    pub faux_italic: bool,
    pub caps: Caps,
    pub underline: bool,
    pub strikethrough: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: fonts::DEFAULT_FAMILY.into(),
            style: fonts::DEFAULT_STYLE.into(),
            size: 100.0,
            tracking: 0.0,
            kerning: true,
            ligatures: true,
            baseline_shift: 0.0,
            faux_bold: false,
            faux_italic: false,
            caps: Caps::Normal,
            underline: false,
            strikethrough: false,
        }
    }
}

/// 문단 서식.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParagraphStyle {
    pub align: Align,
    /// 글꼴의 줄 높이에 더하는 행간(px).
    pub leading: f32,
    /// 줄바꿈 너비(영역 텍스트). `None`이면 점 텍스트.
    pub width: Option<f32>,
    /// 상자 높이(영역 텍스트만): 아래로 넘친 줄은 빠진다(첫 줄은 남는다).
    pub height: Option<f32>,
    /// 기본 방향. `None`이면 처음 나오는 강한 방향 글자로.
    pub rtl: Option<bool>,
    /// 세로 텍스트(상자는 쓰지 않는다).
    pub vertical: bool,
}

fn hash_f32(h: &mut impl Hasher, v: f32) {
    v.to_bits().hash(h);
}

impl Hash for TextStyle {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.family.hash(h);
        self.style.hash(h);
        hash_f32(h, self.size);
        hash_f32(h, self.tracking);
        hash_f32(h, self.baseline_shift);
        (
            self.kerning,
            self.ligatures,
            self.faux_bold,
            self.faux_italic,
            self.caps,
            self.underline,
            self.strikethrough,
        )
            .hash(h);
    }
}

impl Hash for ParagraphStyle {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.align.hash(h);
        hash_f32(h, self.leading);
        self.width.map(f32::to_bits).hash(h);
        self.height.map(f32::to_bits).hash(h);
        self.rtl.hash(h);
        self.vertical.hash(h);
    }
}

/// 놓인 글리프. `(x, y)`는 기준선 위의 글리프 원점이다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub face: FaceId,
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    /// 글자 묶음의 원문 바이트 위치.
    pub cluster: usize,
    pub synth_bold: bool,
    pub synth_italic: bool,
    /// 스타일 번호(0이 기본, `i + 1`이 글자별 스타일 `runs[i]`).
    pub run: usize,
}

/// 한 줄.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// 원문에서의 바이트 범위(줄 끝의 빈칸 포함, 줄바꿈 문자 제외).
    pub range: Range<usize>,
    /// 내용의 왼쪽 끝과 너비(줄 끝 빈칸 제외, 양쪽 정렬한 줄은 상자 너비).
    pub x: f32,
    pub width: f32,
    pub baseline: f32,
    pub ascent: f32,
    pub descent: f32,
    /// 글자 경계마다 커서 자리: (바이트 위치, x). x 순서가 아니라 원문 순서다.
    pub carets: Vec<(usize, f32)>,
}

/// 배치 결과.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub glyphs: Vec<Glyph>,
    pub lines: Vec<Line>,
    /// 밑줄과 취소선 사각형 `[x0, y0, x1, y1]`.
    pub decorations: Vec<[f32; 4]>,
    /// 밑줄·취소선마다의 스타일 번호.
    pub decoration_runs: Vec<usize>,
    /// 논리적 경계 `[x0, y0, x1, y1]`(글꼴의 위·아래 높이와 너비, 잉크가 아니다).
    pub bounds: [f32; 4],
    /// 고른 글꼴이 없어 Inter로 대신했다.
    pub missing_font: bool,
    /// 상자 높이를 넘쳐 줄이 빠졌다.
    pub overflow: bool,
}

impl Layout {
    /// 바이트 위치 `pos`가 있는 줄.
    pub fn line_of(&self, pos: usize) -> usize {
        self.lines.iter().rposition(|l| l.range.start <= pos).unwrap_or(0)
    }

    /// 바이트 위치 `pos`의 커서: (x, 줄). 가장 가까운 자리.
    pub fn caret(&self, pos: usize) -> (f32, usize) {
        let line = self.line_of(pos);
        let l = &self.lines[line];
        let x = l
            .carets
            .iter()
            .min_by_key(|(p, _)| p.abs_diff(pos))
            .map_or(l.x, |(_, x)| *x);
        (x, line)
    }

    /// 점 `(x, y)`에 가장 가까운 바이트 위치.
    pub fn hit(&self, x: f32, y: f32) -> usize {
        let Some(line) = self.lines.iter().min_by(|a, b| {
            let d = |l: &Line| {
                let (top, bottom) = (l.baseline - l.ascent, l.baseline + l.descent);
                if y < top {
                    top - y
                } else if y > bottom {
                    y - bottom
                } else {
                    0.0
                }
            };
            d(a).total_cmp(&d(b))
        }) else {
            return 0;
        };
        line.carets
            .iter()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(line.range.start, |(p, _)| *p)
    }

    /// 바이트 범위 `range`의 선택 사각형들.
    pub fn selection(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        for l in &self.lines {
            if range.end < l.range.start || range.start > l.range.end || range.is_empty() {
                continue;
            }
            let xs: Vec<f32> = l
                .carets
                .iter()
                .filter(|(p, _)| *p >= range.start.max(l.range.start) && *p <= range.end.min(l.range.end))
                .map(|(_, x)| *x)
                .collect();
            let (Some(x0), Some(x1)) = (xs.iter().copied().reduce(f32::min), xs.iter().copied().reduce(f32::max))
            else {
                continue;
            };
            // 줄바꿈까지 고르면 조금 넓힌다.
            let extra = if range.end > l.range.end { 0.25 * l.ascent } else { 0.0 };
            out.push([x0, l.baseline - l.ascent, x1 + extra, l.baseline + l.descent]);
        }
        out
    }
}

/// 문단을 배치한다(캐시).
pub fn layout(text: &str, style: &TextStyle, para: &ParagraphStyle) -> Arc<Layout> {
    layout_rich(text, style, &[], para)
}

/// 글자별 스타일이 있는 문단을 배치한다(캐시). `runs`는 원문 바이트 범위마다의 스타일이고, 겹치면 나중 것이
/// 이긴다. 글리프의 `run`은 0이 기본 스타일, `i + 1`이 `runs[i]`다.
pub fn layout_rich(
    text: &str,
    style: &TextStyle,
    runs: &[(Range<usize>, TextStyle)],
    para: &ParagraphStyle,
) -> Arc<Layout> {
    type Cache = Mutex<(HashMap<u64, (Arc<Layout>, u64)>, u64)>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (text, style, para).hash(&mut hasher);
    for (r, s) in runs {
        (r.start, r.end, s).hash(&mut hasher);
    }
    let key = hasher.finish();
    let cache = CACHE.get_or_init(Default::default);
    {
        let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
        let stamp = c.1 + 1;
        c.1 = stamp;
        if let Some(entry) = c.0.get_mut(&key) {
            entry.1 = stamp;
            return entry.0.clone();
        }
    }
    let result = Arc::new(if para.vertical {
        compute_vertical(text, style, runs, para)
    } else {
        compute(text, style, runs, para)
    });
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    if c.0.len() >= 512 {
        let mut stamps: Vec<u64> = c.0.values().map(|e| e.1).collect();
        stamps.sort_unstable();
        let cut = stamps[stamps.len() / 4];
        c.0.retain(|_, e| e.1 > cut);
    }
    let stamp = c.1;
    c.0.insert(key, (result.clone(), stamp));
    result
}

/// 글자 하나를 대문자로(한 글자로 바뀔 때만).
fn upper_single(c: char) -> char {
    let mut up = c.to_uppercase();
    match (up.next(), up.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

/// 모양을 잡은 글리프(줄에 놓기 전).
#[derive(Clone, Copy, Debug)]
struct Shaped {
    face: FaceId,
    id: u32,
    /// 원문(문단 안) 바이트 위치.
    cluster: usize,
    advance: f32,
    dx: f32,
    dy: f32,
    size: f32,
    rtl: bool,
    /// 스타일 번호(0이 기본).
    style: usize,
}

/// 같은 면·방향·크기·스타일로 함께 모양을 잡는 글자들.
struct Item {
    range: Range<usize>,
    glyphs: Vec<Shaped>,
}

/// 스타일 하나를 고른 면과 치수.
struct Resolved {
    style: TextStyle,
    size: f32,
    primary: fonts::Resolved,
    metrics: fonts::Metrics,
    /// 자간(px).
    tracking: f32,
}

impl Resolved {
    fn of(style: &TextStyle) -> Resolved {
        let size = style.size.max(0.1);
        let primary = fonts::resolve(&style.family, &style.style);
        Resolved {
            style: style.clone(),
            size,
            primary,
            metrics: fonts::metrics(primary.face, size),
            tracking: style.tracking * size / 1000.0,
        }
    }
}

/// 세로 텍스트에서 세로 글리프(`vert`, `vrt2`)를 쓰는 글자: 한중일 글자와 문장 부호, 전각 글자. 한글 음절과
/// ASCII 문장 부호는 아니다(FilmCraft와 같다).
fn uses_vertical_form(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFE10..=0xFE1F | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// 글자들을 한 번에 모양 잡는다. `mapped`는 대문자로 바꾼 글, `back`은 그 바이트 위치 → 원문 위치. `vertical`이면
/// 첫 글자가 세로 글리프를 쓰는 글자일 때 세로 글리프를 고른다.
#[allow(clippy::too_many_arguments)]
fn shape(
    face: FaceId,
    mapped: &str,
    back: &[usize],
    size: f32,
    rtl: bool,
    style: &TextStyle,
    index: usize,
    vertical: bool,
) -> Vec<Shaped> {
    let f = fonts::face(face);
    let Some(loaded) = f.loaded() else {
        return Vec::new();
    };
    let upem = fonts::metrics(face, size).units_per_em;
    let k = size / upem;
    let shaper = harfrust::ShaperFont::new(&loaded.shaper);
    let mut buffer = harfrust::Buffer::new();
    buffer.push_str(mapped);
    buffer.set_direction(if rtl {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    buffer.guess_segment_properties();
    let mut features = Vec::new();
    if vertical && mapped.chars().next().is_some_and(uses_vertical_form) {
        features.push(Feature::new(Tag::new(b"vert"), 1, ..));
        features.push(Feature::new(Tag::new(b"vrt2"), 1, ..));
    }
    if !style.kerning {
        features.push(Feature::new(Tag::new(b"kern"), 0, ..));
    }
    if !style.ligatures {
        features.push(Feature::new(Tag::new(b"liga"), 0, ..));
        features.push(Feature::new(Tag::new(b"clig"), 0, ..));
    }
    if harfrust::shape(&shaper, &mut buffer, harfrust::ShapeOptions::new().features(&features)).is_err() {
        return Vec::new();
    }
    buffer
        .glyph_infos()
        .iter()
        .zip(buffer.glyph_positions())
        .map(|(info, pos)| Shaped {
            face,
            id: info.glyph_id,
            cluster: back
                .get(info.cluster as usize)
                .copied()
                .unwrap_or(back.last().copied().unwrap_or(0)),
            advance: pos.x_advance as f32 * k,
            dx: pos.x_offset as f32 * k,
            dy: pos.y_offset as f32 * k,
            size,
            rtl,
            style: index,
        })
        .collect()
}

/// 한 문단(줄바꿈 문자 없는 글)의 줄들. 위치는 문단 안 바이트다.
struct Paragraph {
    items: Vec<Item>,
    /// 글자 묶음마다의 너비(자간 포함): (시작 바이트, 너비), 원문 순서.
    clusters: Vec<(usize, f32)>,
}

fn compute(text: &str, style: &TextStyle, runs: &[(Range<usize>, TextStyle)], para: &ParagraphStyle) -> Layout {
    let rich = !runs.is_empty();
    let styles: Vec<Resolved> = std::iter::once(style)
        .chain(runs.iter().map(|(_, s)| s))
        .map(Resolved::of)
        .collect();
    let base_style = &styles[0];
    let (size, primary, base) = (base_style.size, base_style.primary, base_style.metrics);
    // 바이트 위치 → 스타일 번호(나중 범위가 이긴다).
    let style_of = |pos: usize| {
        runs.iter()
            .rposition(|(r, _)| r.start <= pos && pos < r.end)
            .map_or(0, |i| i + 1)
    };
    let line_h = (base.ascent + base.descent + base.line_gap).max(0.5 * size) + para.leading;
    let width = para.width;
    let mut out = Layout {
        missing_font: styles.iter().any(|s| s.primary.missing),
        ..Layout::default()
    };
    let mut baseline = 0.0;
    let mut previous_descent: Option<f32> = None;
    let mut offset = 0usize;
    'paragraphs: for raw in text.split('\n') {
        let start = offset;
        offset += raw.len() + 1;
        let piece = raw.strip_suffix('\r').unwrap_or(raw);
        let default_level = para.rtl.map(|r| if r { Level::rtl() } else { Level::ltr() });
        let bidi = BidiInfo::new(piece, default_level);
        let para_rtl = bidi.paragraphs.first().is_some_and(|p| p.level.is_rtl());
        let shaped = shape_paragraph(piece, &bidi, &styles, |i| style_of(start + i), para.vertical);
        // 줄 나누기(영역 텍스트만).
        let ranges = match width {
            Some(w) if !piece.is_empty() => break_lines(piece, &shaped, w),
            _ => std::iter::once(0..piece.len()).collect(),
        };
        let n = ranges.len();
        for (li, range) in ranges.into_iter().enumerate() {
            let last_of_paragraph = li + 1 == n;
            // 줄 끝 빈칸.
            let ce = trim_end(piece, range.clone());
            let content = width_of(&shaped, range.start..ce);
            let trailing = width_of(&shaped, ce..range.end);
            // 양쪽 정렬: 영역 텍스트의 문단 마지막이 아닌 줄, U+0020 사이에 남는 너비를 나눈다.
            let spaces = piece[range.start..ce].matches(' ').count();
            let space_extra = match (para.align, width) {
                (Align::Justify, Some(w)) if !last_of_paragraph && spaces > 0 => {
                    ((w - content) / spaces as f32).max(0.0)
                }
                _ => 0.0,
            };
            let justified = space_extra > 0.0
                || (para.align == Align::Justify && width.is_some() && !last_of_paragraph && spaces > 0);
            // 글리프 놓기(보이는 순서).
            let mut glyphs = Vec::new();
            let mut extents: Vec<(usize, f32, f32, bool, usize)> = Vec::new();
            let mut pen = 0.0f32;
            if !piece.is_empty() && range.start < range.end {
                let paragraph = &bidi.paragraphs[0];
                let (_, vruns) = bidi.visual_runs(paragraph, range.clone());
                for run in vruns {
                    let run_rtl = bidi.levels[run.start].is_rtl();
                    let mut items: Vec<&Item> = shaped
                        .items
                        .iter()
                        .filter(|it| it.range.start < run.end && run.start < it.range.end)
                        .collect();
                    if run_rtl {
                        items.reverse();
                    }
                    for item in items {
                        for g in item.glyphs.iter().filter(|g| run.contains(&g.cluster)) {
                            let st = &styles[g.style];
                            glyphs.push(Glyph {
                                face: g.face,
                                id: g.id,
                                x: pen + g.dx,
                                y: -g.dy - st.style.baseline_shift,
                                size: g.size,
                                cluster: start + g.cluster,
                                synth_bold: st.primary.synth_bold || st.style.faux_bold,
                                synth_italic: st.primary.synth_italic || st.style.faux_italic,
                                run: g.style,
                            });
                            let before = pen;
                            pen += g.advance;
                            if space_extra > 0.0 && g.cluster < ce && piece[g.cluster..].starts_with(' ') {
                                pen += space_extra;
                            }
                            extents.push((g.cluster, before, pen, g.rtl, g.style));
                        }
                    }
                }
            }
            // 줄의 위·아래: 기본 면, 다른 면(글자별 스타일이 있으면 다른 크기도)의 글리프만큼 키운다.
            let (mut ascent, mut descent) = (base.ascent, base.descent);
            for g in &glyphs {
                if g.face != primary.face || (rich && (g.size - size).abs() > 1e-3) {
                    let m = fonts::metrics(g.face, g.size);
                    ascent = ascent.max(m.ascent);
                    descent = descent.max(m.descent);
                }
            }
            match previous_descent {
                None => {
                    baseline = match (width, rich) {
                        (None, _) => 0.0,
                        (Some(_), false) => base.ascent,
                        (Some(_), true) => ascent,
                    };
                }
                Some(prev) => {
                    baseline += if rich {
                        line_h.max(prev + ascent + para.leading)
                    } else {
                        line_h
                    };
                    if let (Some(_), Some(h)) = (width, para.height)
                        && baseline + descent > h + 0.01
                    {
                        out.overflow = true;
                        break 'paragraphs;
                    }
                }
            }
            previous_descent = Some(descent);
            // 정렬.
            let trail = if last_of_paragraph { trailing } else { 0.0 };
            let left_trim = if para_rtl { trailing } else { 0.0 };
            let aw = content + trail;
            let hang = if matches!(para.align, Align::Center | Align::Right) {
                trail
            } else {
                0.0
            };
            let mut shift = match (para.align, width) {
                (Align::Left | Align::Justify, _) => 0.0,
                (Align::Center, None) => -aw / 2.0,
                (Align::Right, None) => -aw,
                (Align::Center, Some(w)) => (w - aw) / 2.0,
                (Align::Right, Some(w)) => w - aw,
            };
            if left_trim > 0.0 {
                shift -= left_trim - hang;
            }
            for g in &mut glyphs {
                g.x += shift;
                g.y += baseline;
            }
            let line_x = shift + left_trim;
            let line_w = if justified { width.unwrap_or(content) } else { content };
            // 커서 자리: 글자 묶음의 너비를 그 안의 글자 수로 나눈다.
            let plain: Vec<(usize, f32, f32, bool)> = extents.iter().map(|e| (e.0, e.1, e.2, e.3)).collect();
            let carets = carets(piece, range.clone(), &plain, shift, start, para_rtl);
            if !rich {
                if line_w > 0.0 {
                    let decorate = |pos: f32, thick: f32| {
                        let y0 = baseline - style.baseline_shift + pos;
                        [line_x, y0, line_x + line_w, y0 + thick]
                    };
                    if style.underline {
                        out.decorations
                            .push(decorate(base.underline_pos, base.underline_thickness));
                        out.decoration_runs.push(0);
                    }
                    if style.strikethrough {
                        out.decorations
                            .push(decorate(base.strikethrough_pos, base.strikethrough_thickness));
                        out.decoration_runs.push(0);
                    }
                }
            } else {
                // 글자 묶음마다, 그 스타일에 밑줄·취소선이 있으면 그 너비만큼(같은 스타일이 붙어 있으면 잇는다).
                let mut cells: Vec<(usize, f32, f32, usize)> = Vec::new();
                for &(c, x0, x1, _, st) in &extents {
                    if c >= ce {
                        continue;
                    }
                    match cells.iter_mut().find(|e| e.0 == c) {
                        Some(e) => {
                            e.1 = e.1.min(x0);
                            e.2 = e.2.max(x1);
                        }
                        None => cells.push((c, x0, x1, st)),
                    }
                }
                cells.sort_by(|a, b| a.1.total_cmp(&b.1));
                for under in [true, false] {
                    let mut segments: Vec<(f32, f32, usize)> = Vec::new();
                    for &(_, x0, x1, st) in &cells {
                        let s = &styles[st].style;
                        if !(if under { s.underline } else { s.strikethrough }) {
                            continue;
                        }
                        match segments.last_mut() {
                            Some(seg) if seg.2 == st && (x0 - seg.1).abs() < 0.01 => seg.1 = x1,
                            _ => segments.push((x0, x1, st)),
                        }
                    }
                    for (x0, x1, st) in segments {
                        let r = &styles[st];
                        let (pos, thick) = if under {
                            (r.metrics.underline_pos, r.metrics.underline_thickness)
                        } else {
                            (r.metrics.strikethrough_pos, r.metrics.strikethrough_thickness)
                        };
                        let y0 = baseline - r.style.baseline_shift + pos;
                        out.decorations.push([x0 + shift, y0, x1 + shift, y0 + thick]);
                        out.decoration_runs.push(st);
                    }
                }
            }
            out.glyphs.extend(glyphs);
            out.lines.push(Line {
                range: start + range.start..start + range.end,
                x: line_x,
                width: line_w,
                baseline,
                ascent,
                descent,
                carets,
            });
        }
    }
    // 경계.
    let first = &out.lines[0];
    let last = &out.lines[out.lines.len() - 1];
    let x0 = out.lines.iter().map(|l| l.x).fold(f32::INFINITY, f32::min);
    let x1 = out
        .lines
        .iter()
        .map(|l| l.x + l.width)
        .fold(f32::NEG_INFINITY, f32::max);
    let mut bounds = [x0, first.baseline - first.ascent, x1, last.baseline + last.descent];
    if let Some(w) = width {
        bounds[0] = 0.0;
        bounds[2] = bounds[2].max(w);
        if let Some(h) = para.height {
            bounds[1] = 0.0;
            bounds[3] = h.max(0.0);
        }
    }
    out.bounds = bounds;
    out
}

/// 세로 배치: 줄바꿈마다 한 단(오른쪽에서 왼쪽으로, 단 `c`의 가운데가 `x = −c · 단 너비`), 글자소 묶음마다 한
/// 칸(혼자 한 줄로 배치해 위에서 아래로 쌓고 단 가운데에 놓는다). 칸 간격은 글꼴의 위·아래 높이와 자간(줄 간격과
/// 행간은 빼고), 단 너비는 가로 텍스트의 줄 높이다. 정렬은 단 안의 위아래: 왼쪽·양쪽은 위, 가운데는 가운데,
/// 오른쪽은 아래. 밑줄은 칸 오른쪽에, 취소선은 칸 가운데에 세로로 긋는다.
fn compute_vertical(
    text: &str,
    style: &TextStyle,
    runs: &[(Range<usize>, TextStyle)],
    para: &ParagraphStyle,
) -> Layout {
    let styles: Vec<Resolved> = std::iter::once(style)
        .chain(runs.iter().map(|(_, s)| s))
        .map(Resolved::of)
        .collect();
    let base = &styles[0];
    let m = base.metrics;
    let row = (m.ascent + m.descent).max(0.5 * base.size) + base.tracking;
    let col_w = (m.ascent + m.descent + m.line_gap).max(0.5 * base.size) + para.leading;
    let flat = ParagraphStyle {
        vertical: true,
        ..ParagraphStyle::default()
    };
    // 칸은 밑줄·취소선 없이 배치하고 세로 줄은 여기서 긋는다.
    let plain = |s: &TextStyle| TextStyle {
        underline: false,
        strikethrough: false,
        ..s.clone()
    };
    let style_of = |pos: usize| {
        runs.iter()
            .rposition(|(r, _)| r.start <= pos && pos < r.end)
            .map_or(0, |i| i + 1)
    };
    let rich = !runs.is_empty();
    let mut out = Layout {
        missing_font: styles.iter().any(|s| s.primary.missing),
        ..Layout::default()
    };
    let mut offset = 0usize;
    let mut columns = 0usize;
    for (c, raw) in text.split('\n').enumerate() {
        columns = c + 1;
        let piece = raw.strip_suffix('\r').unwrap_or(raw);
        let mut cells: Vec<(usize, &str)> = piece.grapheme_indices(true).collect();
        if cells.is_empty() {
            cells.push((0, ""));
        }
        let h = row * cells.len() as f32;
        let y0 = match para.align {
            Align::Center => -h / 2.0,
            Align::Right => -h,
            Align::Left | Align::Justify => 0.0,
        };
        let cx = -(c as f32) * col_w;
        for (k, (at, cell)) in cells.into_iter().enumerate() {
            let start = offset + at;
            let end = start + cell.len();
            // 글자별 스타일은 번호가 같게 모두 넘기고 범위만 이 칸으로 자른다.
            let cell_runs: Vec<(Range<usize>, TextStyle)> = runs
                .iter()
                .map(|(r, s)| {
                    let a = r.start.clamp(start, end) - start;
                    let b = r.end.clamp(start, end) - start;
                    (a..b.max(a), plain(s))
                })
                .collect();
            let lay = compute(cell, &plain(style), &cell_runs, &flat);
            let Some(line) = lay.lines.first() else { continue };
            let baseline = y0 + row * k as f32;
            let dx = cx - line.width / 2.0 - line.x;
            for g in &lay.glyphs {
                let mut g = *g;
                g.x += dx;
                g.cluster += start;
                // 세로 글리프는 세로 원점에 매단다(가로 위 높이는 세로 문장 부호의 위 여백이 아니다).
                let origin = text
                    .get(g.cluster..)
                    .and_then(|s| s.chars().next())
                    .filter(|&ch| uses_vertical_form(ch))
                    .and_then(|_| fonts::vertical_origin(g.face, g.id, g.size));
                g.y += match origin {
                    Some(o) => baseline - line.ascent + o,
                    None => baseline,
                };
                out.glyphs.push(g);
            }
            if line.width > 0.0 {
                let st = style_of(start).min(styles.len() - 1);
                let r = &styles[st];
                let top = baseline - line.ascent;
                // 글자별 스타일이 있을 때만 기준선 이동이 줄을 옆으로 옮긴다(FilmCraft와 같다).
                let shift = if rich { r.style.baseline_shift } else { 0.0 };
                let left = line.x + dx - shift;
                if r.style.underline {
                    let x = left + line.width + r.metrics.underline_pos;
                    out.decorations
                        .push([x, top, x + r.metrics.underline_thickness, top + row]);
                    out.decoration_runs.push(st);
                }
                if r.style.strikethrough {
                    let t = r.metrics.strikethrough_thickness;
                    let x = left + (line.width - t) / 2.0;
                    out.decorations.push([x, top, x + t, top + row]);
                    out.decoration_runs.push(st);
                }
            }
            out.lines.push(Line {
                range: start..end,
                x: line.x + dx,
                width: line.width,
                baseline,
                ascent: line.ascent,
                descent: line.descent,
                carets: line.carets.iter().map(|&(b, x)| (b + start, x + dx)).collect(),
            });
        }
        offset += raw.len() + 1;
    }
    let top = out
        .lines
        .iter()
        .map(|l| l.baseline - l.ascent)
        .fold(f32::INFINITY, f32::min);
    let bottom = out
        .lines
        .iter()
        .map(|l| l.baseline + l.descent)
        .fold(f32::NEG_INFINITY, f32::max);
    out.bounds = [
        -(columns.max(1) as f32 - 0.5) * col_w,
        top,
        col_w / 2.0,
        bottom.max(top),
    ];
    out
}

/// 문단의 글자들을 모양 잡는다: 대문자, 대체 글꼴, 면·크기·방향·스타일이 같은 글자끼리 묶어 한 번에.
fn shape_paragraph(
    piece: &str,
    bidi: &BidiInfo,
    styles: &[Resolved],
    style_of: impl Fn(usize) -> usize,
    vertical: bool,
) -> Paragraph {
    // 글자마다 (원문 위치, 바꾼 글자, 면, 작은 대문자인지, 오른쪽→왼쪽인지, 스타일).
    let chars: Vec<(usize, char, FaceId, bool, bool, usize)> = piece
        .char_indices()
        .map(|(i, c)| {
            let st = style_of(i).min(styles.len() - 1);
            let style = &styles[st];
            let c = if c == '\t' { ' ' } else { c };
            let (mapped, small) = match style.style.caps {
                Caps::Normal => (c, false),
                Caps::All => (upper_single(c), false),
                Caps::Small if c.is_lowercase() => (upper_single(c), true),
                Caps::Small => (c, false),
            };
            let face = fonts::fallback_for(style.primary.face, mapped);
            (i, mapped, face, small, bidi.levels[i].is_rtl(), st)
        })
        .collect();
    let mut items = Vec::new();
    let mut k = 0;
    while k < chars.len() {
        let (_, _, face, small, rtl, st) = chars[k];
        let mut j = k + 1;
        while j < chars.len() && (chars[j].2, chars[j].3, chars[j].4, chars[j].5) == (face, small, rtl, st) {
            j += 1;
        }
        let start = chars[k].0;
        let end = chars.get(j).map_or(piece.len(), |c| c.0);
        let mut mapped = String::new();
        let mut back = Vec::new();
        for &(i, c, ..) in &chars[k..j] {
            for _ in 0..c.len_utf8() {
                back.push(i);
            }
            mapped.push(c);
        }
        let style = &styles[st];
        let item_size = if small {
            style.size * SMALL_CAPS_SCALE
        } else {
            style.size
        };
        let mut glyphs = shape(face, &mapped, &back, item_size, rtl, &style.style, st, vertical);
        // 자간: 글자 묶음마다 마지막 글리프 뒤에(그 스타일의 크기로).
        for i in 0..glyphs.len() {
            let last = glyphs.get(i + 1).is_none_or(|n| n.cluster != glyphs[i].cluster);
            if last {
                glyphs[i].advance += style.tracking;
            }
        }
        items.push(Item {
            range: start..end,
            glyphs,
        });
        k = j;
    }
    let mut clusters: Vec<(usize, f32)> = Vec::new();
    for g in items.iter().flat_map(|it| &it.glyphs) {
        match clusters.iter_mut().find(|c| c.0 == g.cluster) {
            Some(c) => c.1 += g.advance,
            None => clusters.push((g.cluster, g.advance)),
        }
    }
    clusters.sort_by_key(|c| c.0);
    Paragraph { items, clusters }
}

/// 원문 범위의 너비(글자 묶음 너비의 합).
fn width_of(p: &Paragraph, range: Range<usize>) -> f32 {
    p.clusters.iter().filter(|c| range.contains(&c.0)).map(|c| c.1).sum()
}

/// 범위 끝의 빈칸을 뺀 끝.
fn trim_end(piece: &str, range: Range<usize>) -> usize {
    range.start + piece[range].trim_end_matches(char::is_whitespace).len()
}

/// 탐욕적 줄바꿈: 줄 끝 빈칸을 빼고 너비 안에 드는 가장 먼 자리에서 바꾼다. 너비보다 긴 낱말은 자르지 않는다.
fn break_lines(piece: &str, p: &Paragraph, max: f32) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut accepted: Option<usize> = None;
    let breaks: Vec<usize> = unicode_linebreak::linebreaks(piece).map(|(i, _)| i).collect();
    let mut k = 0;
    while k < breaks.len() {
        let at = breaks[k];
        if at <= start {
            k += 1;
            continue;
        }
        let w = width_of(p, start..trim_end(piece, start..at));
        if w <= max || accepted.is_none() {
            accepted = Some(at);
            k += 1;
            continue;
        }
        let end = accepted.take().unwrap_or(at);
        lines.push(start..end);
        start = end;
    }
    if start < piece.len() || lines.is_empty() {
        lines.push(start..piece.len());
    }
    lines.retain(|r| !r.is_empty() || piece.is_empty());
    if lines.is_empty() {
        lines.push(0..piece.len());
    }
    lines
}

/// 줄의 커서 자리. `extents`는 글리프마다 (글자 묶음, 왼쪽, 오른쪽, 오른쪽→왼쪽).
fn carets(
    piece: &str,
    range: Range<usize>,
    extents: &[(usize, f32, f32, bool)],
    shift: f32,
    offset: usize,
    para_rtl: bool,
) -> Vec<(usize, f32)> {
    // 글자 묶음마다 (시작, 왼쪽, 오른쪽, 오른쪽→왼쪽).
    let mut clusters: Vec<(usize, f32, f32, bool)> = Vec::new();
    for &(c, x0, x1, rtl) in extents {
        match clusters.iter_mut().find(|e| e.0 == c) {
            Some(e) => {
                e.1 = e.1.min(x0);
                e.2 = e.2.max(x1);
            }
            None => clusters.push((c, x0, x1, rtl)),
        }
    }
    clusters.sort_by_key(|e| e.0);
    let mut out = Vec::new();
    for (k, &(c, x0, x1, rtl)) in clusters.iter().enumerate() {
        let end = clusters.get(k + 1).map_or(range.end, |n| n.0);
        let chars: Vec<usize> = piece[c..end].char_indices().map(|(i, _)| c + i).collect();
        let n = chars.len().max(1) as f32;
        for (i, &pos) in chars.iter().enumerate() {
            let f = i as f32 / n;
            let x = if rtl { x1 - (x1 - x0) * f } else { x0 + (x1 - x0) * f };
            out.push((offset + pos, x + shift));
        }
    }
    // 줄 끝: 마지막 글자 묶음의 오른쪽(오른쪽→왼쪽이면 왼쪽).
    let end_x = match clusters.last() {
        Some(&(_, x0, x1, rtl)) => {
            if rtl {
                x0
            } else {
                x1
            }
        }
        None => 0.0,
    };
    let _ = para_rtl;
    out.push((offset + range.end, end_x + shift));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(text: &str) -> Arc<Layout> {
        layout(text, &TextStyle::default(), &ParagraphStyle::default())
    }

    #[test]
    fn tracking_adds_after_every_character() {
        let plain = point("AVAVAV");
        let tracked = layout(
            "AVAVAV",
            &TextStyle {
                tracking: 100.0,
                ..TextStyle::default()
            },
            &ParagraphStyle::default(),
        );
        let w = |l: &Layout| l.bounds[2] - l.bounds[0];
        assert!(
            (w(&tracked) - w(&plain) - 60.0).abs() < 0.01,
            "{} {}",
            w(&plain),
            w(&tracked)
        );
    }

    #[test]
    fn point_text_aligns_on_its_origin_and_stacks_lines() {
        let centred = layout(
            "Hello\nWorld",
            &TextStyle::default(),
            &ParagraphStyle {
                align: Align::Center,
                ..ParagraphStyle::default()
            },
        );
        assert_eq!(centred.lines.len(), 2);
        let l = &centred.lines[0];
        assert!((l.x + l.width / 2.0).abs() < 0.01, "centred on 0");
        // Inter 100px: 줄 높이 120.996.
        assert!((centred.lines[1].baseline - 120.996).abs() < 0.01);
        assert!((centred.bounds[1] + 96.875).abs() < 0.01);
    }

    #[test]
    fn area_text_wraps_without_breaking_long_words() {
        let para = ParagraphStyle {
            width: Some(300.0),
            ..ParagraphStyle::default()
        };
        let l = layout("one two three four", &TextStyle::default(), &para);
        assert!(l.lines.len() >= 2, "{:?}", l.lines);
        assert!(l.lines.iter().all(|line| line.width <= 300.0 + 0.01));
        assert!(
            (l.lines[0].baseline - 96.875).abs() < 0.01,
            "first baseline one ascent down"
        );
        let long = layout("Supercalifragilistic", &TextStyle::default(), &para);
        assert_eq!(long.lines.len(), 1);
        assert!(long.lines[0].width > 300.0);
        // 상자 높이를 넘친 줄은 빠진다.
        let short = layout(
            "a\nb\nc",
            &TextStyle::default(),
            &ParagraphStyle {
                height: Some(150.0),
                ..para
            },
        );
        assert_eq!(short.lines.len(), 1);
        assert!(short.overflow);
    }

    #[test]
    fn hangul_and_carets_and_hits() {
        let l = point("가나 abc");
        assert!(l.glyphs.iter().all(|g| g.id != 0), "every glyph found");
        let (x0, _) = l.caret(0);
        let (x_end, _) = l.caret("가나 abc".len());
        assert!(x_end > x0 + 100.0);
        assert_eq!(l.hit(x_end + 50.0, -20.0), "가나 abc".len());
        assert_eq!(l.hit(-50.0, -20.0), 0);
    }

    #[test]
    fn vertical_text_stacks_cells_in_columns_right_to_left() {
        let style = TextStyle::default();
        let vertical = |text: &str, align: Align| {
            layout(
                text,
                &style,
                &ParagraphStyle {
                    vertical: true,
                    align,
                    width: Some(50.0),
                    ..ParagraphStyle::default()
                },
            )
        };
        let m = fonts::metrics(fonts::resolve("Inter", "Regular").face, 100.0);
        let row = m.ascent + m.descent;
        let col = m.ascent + m.descent + m.line_gap;
        let l = vertical("AB\n가", Align::Left);
        // 칸마다 한 줄, 상자는 쓰지 않는다.
        assert_eq!(l.lines.len(), 3);
        assert!(!l.overflow);
        let centre = |line: &Line| line.x + line.width / 2.0;
        assert!(centre(&l.lines[0]).abs() < 0.01 && centre(&l.lines[1]).abs() < 0.01);
        assert!((centre(&l.lines[2]) + col).abs() < 0.01, "second column on the left");
        assert_eq!((l.lines[0].baseline, l.lines[2].baseline), (0.0, 0.0));
        assert!((l.lines[1].baseline - row).abs() < 0.01);
        assert_eq!((l.lines[1].range.clone(), l.lines[2].range.clone()), (1..2, 3..6));
        assert!((l.bounds[0] + 1.5 * col).abs() < 0.01 && (l.bounds[2] - col / 2.0).abs() < 0.01);
        // 커서는 칸의 줄에서: 'B' 칸의 오른쪽 반을 누르면 B 뒤.
        let b = &l.lines[1];
        assert_eq!(l.hit(b.x + b.width * 0.8, b.baseline - 10.0), 2);
        assert_eq!(l.caret(1).1, 1);
        // 가운데·오른쪽 정렬은 단의 가운데·아래에.
        assert!((vertical("AB", Align::Center).lines[0].baseline + row).abs() < 0.01);
        assert!((vertical("AB", Align::Right).lines[0].baseline + 2.0 * row).abs() < 0.01);
        // 밑줄은 칸 오른쪽에 칸 높이만큼 세로로.
        let under = layout(
            "AB",
            &TextStyle {
                underline: true,
                ..TextStyle::default()
            },
            &ParagraphStyle {
                vertical: true,
                ..ParagraphStyle::default()
            },
        );
        assert_eq!(under.decorations.len(), 2);
        let d = under.decorations[0];
        assert!(d[0] > under.lines[0].x + under.lines[0].width - 1.0 && (d[3] - d[1] - row).abs() < 0.01);
    }

    #[test]
    fn caps_and_decorations() {
        let small = layout(
            "abc",
            &TextStyle {
                caps: Caps::Small,
                underline: true,
                ..TextStyle::default()
            },
            &ParagraphStyle::default(),
        );
        assert!(small.glyphs.iter().all(|g| (g.size - 78.0).abs() < 0.01));
        assert_eq!(small.decorations.len(), 1);
        let empty = point("");
        assert_eq!(empty.lines.len(), 1);
        assert!(empty.glyphs.is_empty());
    }
}
