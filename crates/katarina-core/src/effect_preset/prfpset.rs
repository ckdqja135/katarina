//! 프리미어 프로에서 내보낸 효과 사전 설정(`.prfpset`)을 읽는다.
//!
//! `.prfpset`은 `<PremiereData>` XML이다. 객체마다 `ObjectID`가 있고 다른 객체를 `ObjectRef`로 가리킨다. 빈
//! 나무(`Tree` → `RootBin` → `BinTreeItem`·`TreeItem`)의 잎이 `FilterPresetItem`이고, 그 안의 `FilterPreset`마다
//! 효과 하나(`FilterMatchName`)와 매개변수 값·키프레임을 담은 컴포넌트를 가리킨다.
//!
//! - **효과**: 모션, 불투명도와, Katarina에 있는 비디오 효과(일치 이름이나 표시 이름이 효과의 영어·한국어 이름과
//!   같은 것). 다른 회사 플러그인처럼 없는 효과는 빼고 알리며, 남는 효과가 없으면 그 사전 설정을 건너뛴다. 오디오
//!   효과는 아직 읽지 않는다.
//! - **매개변수**: 프리미어의 매개변수 번호로 짝을 찾는다. 변형은 번호가 화면 순서와 달라 따로 정하고, 나머지
//!   효과는 n번이 Katarina의 n번째 매개변수다(점은 X·Y 두 칸). 번호가 없으면 순서대로 놓는다. 모양(숫자·점·색·
//!   확인란)이 어긋난 매개변수는 버리고 알린다(번호가 없으면 그 뒤도 버린다).
//! - **값**: 점은 프레임에 대한 비율(0–1), 색은 채널마다 16비트인 ARGB 정수다. 키프레임 시각은 틱이고
//!   `AnchorInPoint`에서 잰다. 모션의 기준점은 1920×1080 원본으로 여긴다.
//! - Katarina가 시간에 따라 바꾸지 못하는 매개변수는 키프레임의 첫 값으로 고정하고 알린다.
//!
//! 파일은 믿지 않는 입력으로 다룬다: 깊이·개수를 제한하고, 못 읽는 것은 건너뛰고 알린다.

use std::collections::{HashMap, HashSet};

use katarina_i18n::{t, tf};

use super::{EffectPreset, KeyframeMode};
use crate::effects::{
    ANTI_FLICKER_RANGE, Keyframe, OPACITY_RANGE, POSITION_RANGE, Property, ROTATION_RANGE, SCALE_RANGE,
};
use crate::exchange::xml::{Element, parse};
use crate::fx::{Form, Fx, FxKind, Param};
use crate::keyframe::Interp;
use crate::time::{TICKS_PER_SECOND, Tick};

/// 빈이 이보다 깊으면 따라가지 않는다.
const MAX_DEPTH: usize = 64;
/// 한 파일에서 읽는 사전 설정의 수.
const MAX_PRESETS: usize = 10_000;
/// 매개변수 하나의 키프레임 수.
const MAX_KEYS: usize = 10_000;
/// 이름의 길이(글자).
const MAX_NAME: usize = 200;
/// 키프레임 시각의 한계(틱, 약 ±52일).
const MAX_TICKS: i64 = 1 << 60;

/// 읽은 결과.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Import {
    pub presets: Vec<EffectPreset>,
    /// Katarina에 없는 효과뿐이라 건너뛴 사전 설정.
    pub skipped: Vec<Skipped>,
    /// 가져왔지만 일부를 빼거나 바꾼 사전 설정마다 한 줄.
    pub warnings: Vec<String>,
}

/// 건너뛴 사전 설정과, 그 안에서 Katarina에 없는 효과들.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub name: String,
    pub effects: Vec<String>,
}

/// `.prfpset` 내용을 읽는다. 프리미어 사전 설정 파일이 아니거나 사전 설정이 하나도 없으면 거부한다.
pub fn read(text: &str) -> Result<Import, String> {
    let root = parse(text)?;
    if root.name != "PremiereData" {
        return Err(t!("프리미어 프로 사전 설정 파일(.prfpset)이 아닙니다.").into());
    }
    let mut objects: HashMap<&str, &Element> = HashMap::new();
    let mut stack = vec![&root];
    while let Some(e) = stack.pop() {
        if let Some(id) = e.attr("ObjectID") {
            objects.entry(id).or_insert(e);
        }
        stack.extend(e.children.iter());
    }
    let doc = Doc { objects };
    let entries = doc.entries(&root);
    let mut out = Import::default();
    let mut names: HashSet<String> = HashSet::new();
    for entry in entries.into_iter().take(MAX_PRESETS) {
        let Some(item) = doc.get(&entry.item) else { continue };
        let read = doc.preset(&entry.name, item);
        if read.preset.fx.is_empty() && read.preset.fixed == Default::default() {
            if !read.missing.is_empty() {
                out.skipped.push(Skipped {
                    name: entry.name,
                    effects: read.missing,
                });
            }
            continue;
        }
        let mut preset = read.preset;
        preset.folder = entry.folder;
        // 같은 폴더의 같은 이름은 " (2)"처럼 번호를 붙여 둘 다 남긴다.
        let base = preset.name.clone();
        let mut n = 2;
        while !names.insert(preset.path()) {
            preset.name = format!("{base} ({n})");
            n += 1;
        }
        let name = preset.path();
        if !read.missing.is_empty() {
            out.warnings.push(tf!(
                "{name}: Katarina에 없는 효과는 뺐습니다: {effects}",
                name,
                effects = read.missing.join(", ")
            ));
        }
        if !read.dropped.is_empty() {
            out.warnings.push(tf!(
                "{name}: 가져오지 못한 매개변수: {params}",
                name,
                params = read.dropped.join(", ")
            ));
        }
        if !read.frozen.is_empty() {
            out.warnings.push(tf!(
                "{name}: 아직 시간에 따라 바꿀 수 없어 첫 값으로 고정한 매개변수: {params}",
                name,
                params = read.frozen.join(", ")
            ));
        }
        out.presets.push(preset);
    }
    if out.presets.is_empty() && out.skipped.is_empty() {
        return Err(t!("사전 설정 파일에 사전 설정이 없습니다.").into());
    }
    Ok(out)
}

/// 빈 나무의 잎: 사전 설정의 폴더, 이름, `FilterPresetItem`의 번호.
struct Entry {
    folder: Vec<String>,
    name: String,
    item: String,
}

/// 사전 설정 하나를 읽은 것.
struct Read {
    preset: EffectPreset,
    /// Katarina에 없는 효과.
    missing: Vec<String>,
    /// 가져오지 못한 매개변수(효과 이름 / 매개변수 이름).
    dropped: Vec<String>,
    /// 키프레임을 첫 값으로 고정한 매개변수.
    frozen: Vec<String>,
}

/// 프리미어의 매개변수 하나.
struct RawParam {
    id: Option<i64>,
    index: i64,
    name: String,
    /// 움직이지 않을 때의 값.
    value: Option<String>,
    /// (시각, 값, 보간).
    keys: Vec<(i64, String, Interp)>,
}

impl RawParam {
    fn label(&self) -> String {
        match (self.name.trim(), self.id) {
            ("", Some(id)) => format!("#{id}"),
            ("", None) => format!("#{}", self.index),
            (name, _) => name.to_string(),
        }
    }
}

/// 읽은 효과의 갈래.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Motion,
    Opacity,
    Fx(FxKind),
}

struct Doc<'a> {
    objects: HashMap<&'a str, &'a Element>,
}

impl<'a> Doc<'a> {
    fn get(&self, id: &str) -> Option<&'a Element> {
        self.objects.get(id).copied()
    }

    /// 자식 `name`이 가리키는(`ObjectRef`) 객체.
    fn follow(&self, e: &Element, name: &str) -> Option<&'a Element> {
        self.get(e.child(name)?.attr("ObjectRef")?)
    }

    /// 사전 설정 잎들(빈 나무 순서). 나무가 없으면 `TreeItem`의 이름으로, 그것도 없으면 번호로 부른다.
    fn entries(&self, root: &'a Element) -> Vec<Entry> {
        let mut out = Vec::new();
        let tree = root
            .children
            .iter()
            .find(|e| e.name == "Tree" && e.attr("ObjectID").is_some());
        if let Some(bin) = tree.and_then(|tree| self.follow(tree, "RootBin")) {
            let mut seen = HashSet::new();
            self.walk(bin, &mut Vec::new(), &mut seen, 0, &mut out);
        }
        if out.is_empty() {
            let mut named: HashMap<&str, String> = HashMap::new();
            for item in root.children.iter().filter(|e| e.name == "TreeItem") {
                if let (Some(data), Some(name)) = (data_ref(item), item_name(item)) {
                    named.entry(data).or_insert(name);
                }
            }
            let mut ids: Vec<&str> = self
                .objects
                .iter()
                .filter(|(_, e)| e.name == "FilterPresetItem")
                .map(|(id, _)| *id)
                .collect();
            ids.sort_unstable();
            for id in ids {
                let name = named.get(id).cloned().unwrap_or_else(|| tf!("사전 설정 {id}", id));
                out.push(Entry {
                    folder: Vec::new(),
                    name: clean_name(&name),
                    item: id.to_string(),
                });
            }
        }
        out
    }

    fn walk(
        &self,
        node: &'a Element,
        path: &mut Vec<String>,
        seen: &mut HashSet<&'a str>,
        depth: usize,
        out: &mut Vec<Entry>,
    ) {
        let Some(id) = node.attr("ObjectID") else { return };
        if depth > MAX_DEPTH || !seen.insert(id) {
            return;
        }
        match node.name.as_str() {
            "BinTreeItem" => {
                let name = item_name(node).map(|n| clean_name(&n)).unwrap_or_default();
                // 바깥의 "Root"와 맨 위 "사전 설정" 빈은 프리미어가 만드는 틀이다.
                let frame =
                    name.is_empty() || name.eq_ignore_ascii_case("root") || (path.is_empty() && is_presets_bin(&name));
                if !frame {
                    path.push(name);
                }
                if let Some(items) = node.child("Items") {
                    for item in items.all("Item") {
                        if let Some(child) = item.attr("ObjectRef").and_then(|r| self.get(r)) {
                            self.walk(child, path, seen, depth + 1, out);
                        }
                    }
                }
                if !frame {
                    path.pop();
                }
            }
            "TreeItem" => {
                let Some(data) = data_ref(node) else { return };
                if self.get(data).is_none_or(|e| e.name != "FilterPresetItem") {
                    return;
                }
                out.push(Entry {
                    folder: path.clone(),
                    name: item_name(node)
                        .map(|n| clean_name(&n))
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| t!("이름 없는 사전 설정").into()),
                    item: data.to_string(),
                });
            }
            _ => {}
        }
    }

    /// `FilterPresetItem` 하나를 사전 설정으로.
    fn preset(&self, name: &str, item: &'a Element) -> Read {
        let mut read = Read {
            preset: EffectPreset::new(name),
            missing: Vec::new(),
            dropped: Vec::new(),
            frozen: Vec::new(),
        };
        let list = item.child("FilterPresets").unwrap_or(item);
        let filters: Vec<&Element> = list
            .all("FilterPreset")
            .filter_map(|e| match e.attr("ObjectRef") {
                Some(r) => self.get(r),
                None => Some(e),
            })
            .collect();
        // 시각의 기준과 유형, 설명은 첫 효과의 것이다.
        let first = filters.first().copied();
        let anchor_in = first.and_then(|f| f.integer("AnchorInPoint")).unwrap_or(0);
        let anchor_out = first.and_then(|f| f.integer("AnchorOutPoint"));
        read.preset.mode = match first.and_then(|f| f.integer("Type")) {
            Some(1) => KeyframeMode::AnchorIn,
            Some(2) => KeyframeMode::AnchorOut,
            _ => KeyframeMode::Scale,
        };
        read.preset.description = first
            .and_then(|f| f.text_of("Description"))
            .map(clean_name)
            .unwrap_or_default();
        let mut last_key = 0i64;
        for filter in filters {
            let match_name = filter.text_of("FilterMatchName").unwrap_or_default();
            let component = self.follow(filter, "Component");
            let display = component.and_then(|c| first_text(c, "DisplayName")).unwrap_or_default();
            let audio = component.is_some_and(|c| c.name.starts_with("Audio"));
            let shown = shown_name(match_name, &display);
            let (Some(target), Some(component)) = (resolve(match_name, &display, audio), component) else {
                if !shown.is_empty() {
                    read.missing.push(shown);
                }
                continue;
            };
            let params = self.params(component, anchor_in);
            last_key = params
                .iter()
                .flat_map(|p| p.keys.iter().map(|k| k.0))
                .fold(last_key, i64::max);
            let bypass = first_text(component, "Bypass").is_some_and(|b| is_true(&b));
            match target {
                Target::Motion => motion(&mut read, &params),
                Target::Opacity => opacity(&mut read, &params),
                Target::Fx(kind) => {
                    let mut fx = Fx::new(kind);
                    fx.enabled = !bypass;
                    effect(&mut read, &mut fx, &params);
                    read.preset.fx.push(fx);
                }
            }
        }
        let length = anchor_out
            .map(|out| out.saturating_sub(anchor_in))
            .filter(|d| *d > 0)
            .unwrap_or(last_key);
        read.preset.length = Tick(if length > 0 {
            length
        } else {
            5 * TICKS_PER_SECOND as i64
        });
        read
    }

    /// 컴포넌트의 매개변수들(키프레임 시각은 `anchor_in`에서 잰다).
    fn params(&self, component: &'a Element, anchor_in: i64) -> Vec<RawParam> {
        let Some(list) = first(component, "Params") else {
            return Vec::new();
        };
        list.all("Param")
            .filter_map(|p| {
                let index = p.attr("Index").and_then(|i| i.trim().parse().ok()).unwrap_or(0);
                let node = self.get(p.attr("ObjectRef")?)?;
                let start = node
                    .text_of("StartKeyframe")
                    .and_then(|s| s.split(',').nth(1))
                    .map(str::trim);
                let value = start
                    .filter(|s| !s.is_empty())
                    .or_else(|| node.text_of("CurrentValue").filter(|s| !s.is_empty()))
                    .map(str::to_string);
                let varying = node.flag("IsTimeVarying").unwrap_or(true);
                let keys = node
                    .text_of("Keyframes")
                    .filter(|_| varying)
                    .map(|text| raw_keys(text, anchor_in))
                    .unwrap_or_default();
                Some(RawParam {
                    id: node.integer("ParameterID"),
                    index,
                    name: node.text_of("Name").map(clean_name).unwrap_or_default(),
                    value,
                    keys,
                })
            })
            .collect()
    }
}

/// `Keyframes`(`시각,값,보간,…;…`).
fn raw_keys(text: &str, anchor_in: i64) -> Vec<(i64, String, Interp)> {
    let mut keys: Vec<(i64, String, Interp)> = text
        .split(';')
        .filter_map(|entry| {
            let mut parts = entry.split(',').map(str::trim);
            let at = parts.next()?.parse::<i64>().ok()?;
            let value = parts.next().filter(|v| !v.is_empty())?.to_string();
            let interp = match parts.next() {
                Some("1") => Interp::Hold,
                Some("4") => Interp::ContinuousBezier,
                Some("5") => Interp::Bezier,
                Some("7") => Interp::AutoBezier,
                _ => Interp::Linear,
            };
            let at =
                (i128::from(at) - i128::from(anchor_in)).clamp(-i128::from(MAX_TICKS), i128::from(MAX_TICKS)) as i64;
            Some((at, value, interp))
        })
        .take(MAX_KEYS)
        .collect();
    keys.sort_by_key(|k| k.0);
    keys.dedup_by_key(|k| k.0);
    keys
}

/// 프리미어 효과를 Katarina의 것으로.
fn resolve(match_name: &str, display: &str, audio: bool) -> Option<Target> {
    if audio {
        return None;
    }
    let lower = match_name.trim().to_ascii_lowercase();
    let lower = lower.strip_prefix("ae.").unwrap_or(&lower);
    match lower {
        "adbe motion" => return Some(Target::Motion),
        "adbe opacity" => return Some(Target::Opacity),
        "adbe geometry2" | "adbe geometry" => return Some(Target::Fx(FxKind::Transform)),
        "adbe aecrop" => return Some(Target::Fx(FxKind::Crop)),
        "adbe fast blur" => return Some(Target::Fx(FxKind::GaussianBlur)),
        "adbe motion blur" => return Some(Target::Fx(FxKind::DirectionalBlur)),
        _ => {}
    }
    // 다른 회사 플러그인은 이름이 같아도 다른 효과다(일치 이름이 ADBE가 아니다).
    let adobe = lower.starts_with("adbe ") || lower.is_empty();
    let video = || {
        FxKind::ALL
            .into_iter()
            .filter(|k| k.track() == crate::timeline::TrackKind::Video)
    };
    if adobe {
        let key = effect_key(lower.strip_prefix("adbe ").unwrap_or(lower));
        if let Some(kind) = video().find(|k| !key.is_empty() && effect_key(k.english()) == key) {
            return Some(Target::Fx(kind));
        }
        let display = compact(display);
        if !display.is_empty()
            && let Some(kind) =
                video().find(|k| compact(k.name()) == display || effect_key(k.english()) == effect_key(&display))
        {
            return Some(Target::Fx(kind));
        }
    }
    None
}

/// 효과 이름을 견주는 열쇠: 영문자·숫자만 소문자로, 끝의 숫자(판 번호)와 "and"는 뺀다.
fn effect_key(name: &str) -> String {
    let mut key = compact(name);
    while key.ends_with(|c: char| c.is_ascii_digit()) {
        key.pop();
    }
    key.replace("and", "")
}

/// 글자와 숫자만 소문자로.
fn compact(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 알림에 보이는 효과 이름.
fn shown_name(match_name: &str, display: &str) -> String {
    match (display.trim(), match_name.trim()) {
        ("", m) => m.to_string(),
        (d, "") => d.to_string(),
        (d, m) if compact(d) == compact(m) => d.to_string(),
        (d, m) => format!("{d} ({m})"),
    }
}

/// 프리미어 값 글자를 Katarina 키프레임 값으로.
type Convert<'a> = &'a dyn Fn(&str) -> Option<(i32, i32)>;

/// 모션: 1 위치, 2 비율, 3 비율 너비, 4 균일 비율, 5 회전, 6 기준점, 7 깜박임 방지 필터. 번호가 없으면 이름으로.
fn motion(read: &mut Read, params: &[RawParam]) {
    read.preset.fixed.motion = true;
    let (w, h) = (19_200.0, 10_800.0);
    for p in params {
        let slot = p.id.filter(|id| (1..=7).contains(id)).or_else(|| {
            let name = compact(&p.name);
            [
                ("position", "위치", 1),
                ("scale", "비율", 2),
                ("scalewidth", "비율너비", 3),
                ("uniformscale", "균일비율", 4),
                ("rotation", "회전", 5),
                ("anchorpoint", "기준점", 6),
                ("antiflickerfilter", "깜박임방지필터", 7),
            ]
            .into_iter()
            .find(|(en, ko, _)| name == *en || name == *ko)
            .map(|(.., id)| id)
        });
        let e = &mut read.preset.effects;
        let keys = &mut read.preset.keyframes;
        let scalar = |text: &str, times: f64, range: (i32, i32)| -> Option<(i32, i32)> {
            Some((((number(text)? * times).round() as i32).clamp(range.0, range.1), 0))
        };
        let clamp = |v: f64| (v.round() as i32).clamp(POSITION_RANGE.0, POSITION_RANGE.1);
        let (property, convert): (Property, Convert<'_>) = match slot {
            Some(1) => (Property::Position, &|s| {
                point(s).map(|(x, y)| (clamp(x * w), clamp(y * h)))
            }),
            Some(2) => (Property::Scale, &|s| scalar(s, 10.0, SCALE_RANGE)),
            Some(3) => (Property::ScaleWidth, &|s| scalar(s, 10.0, SCALE_RANGE)),
            Some(4) => {
                if let Some(v) = &p.value {
                    e.uniform_scale = is_true(v);
                }
                continue;
            }
            Some(5) => (Property::Rotation, &|s| scalar(s, 10.0, ROTATION_RANGE)),
            Some(6) => (Property::Anchor, &|s| {
                point(s).map(|(x, y)| (clamp((x - 0.5) * w), clamp((y - 0.5) * h)))
            }),
            Some(7) => (Property::AntiFlicker, &|s| scalar(s, 100.0, ANTI_FLICKER_RANGE)),
            _ => {
                read.dropped.push(format!("{} / {}", t!("모션"), p.label()));
                continue;
            }
        };
        if let Some(v) = p.value.as_deref().and_then(convert) {
            match property {
                Property::Position => e.position = Some(v),
                Property::Scale => e.scale = v.0,
                Property::ScaleWidth => e.scale_width = v.0,
                Property::Rotation => e.rotation = v.0,
                Property::Anchor => e.anchor = v,
                _ => e.anti_flicker = v.0,
            }
        }
        *keys.of_mut(property) = p
            .keys
            .iter()
            .filter_map(|(at, value, interp)| {
                let mut k = Keyframe::new(Tick(*at), convert(value)?);
                k.interp = *interp;
                Some(k)
            })
            .collect();
    }
}

/// 불투명도: 1 불투명도(%). 2 혼합 모드는 번호가 Katarina와 달라 읽지 않는다(보통으로 둔다).
fn opacity(read: &mut Read, params: &[RawParam]) {
    read.preset.fixed.opacity = true;
    let convert = |s: &str| {
        Some((
            ((number(s)? * 10.0).round() as i32).clamp(OPACITY_RANGE.0, OPACITY_RANGE.1),
            0,
        ))
    };
    for p in params {
        match p.id {
            Some(1) => {}
            Some(2) => continue,
            _ if p.id.is_none() && matches!(compact(&p.name).as_str(), "opacity" | "불투명도") => {}
            _ => {
                if p.value.is_some() || !p.keys.is_empty() {
                    read.dropped.push(format!("{} / {}", t!("불투명도"), p.label()));
                }
                continue;
            }
        }
        if let Some(v) = p.value.as_deref().and_then(convert) {
            read.preset.effects.opacity = v.0;
        }
        *read.preset.keyframes.of_mut(Property::Opacity) = p
            .keys
            .iter()
            .filter_map(|(at, value, interp)| {
                let mut k = Keyframe::new(Tick(*at), convert(value)?);
                k.interp = *interp;
                Some(k)
            })
            .collect();
    }
}

/// 변형(프리미어 번호 → Katarina 매개변수 자리): 1 기준점, 2 위치, 3 비율 높이, 4 비율 너비, 5 기울이기,
/// 6 기울이기 축, 7 회전, 8 불투명도, 9 컴포지션의 셔터 각도 사용(Katarina는 반대인 "효과 셔터 각도 사용"),
/// 10 셔터 각도, 11 균일 비율.
fn transform_slot(id: i64) -> Option<usize> {
    Some(match id {
        1 => 0,
        2 => 2,
        3 => 5,
        4 => 6,
        5 => 7,
        6 => 8,
        7 => 9,
        8 => 10,
        9 => 11,
        10 => 12,
        11 => 4,
        _ => return None,
    })
}

/// 적용한 효과의 매개변수들을 `fx`에 놓는다.
fn effect(read: &mut Read, fx: &mut Fx, params: &[RawParam]) {
    let kind = fx.kind;
    let slots = kind.params();
    let label = |p: &RawParam| format!("{} / {}", katarina_i18n::t_dyn(kind.name()), p.label());
    let mut used: Vec<&RawParam> = params
        .iter()
        .filter(|p| p.value.is_some() || !p.keys.is_empty())
        .collect();
    used.sort_by_key(|p| (p.id.unwrap_or(i64::MAX), p.index));
    // 프리미어 번호 n(1부터)은 n번째 매개변수다. 점은 Katarina에서 X·Y 두 칸이다.
    let mut logical: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < slots.len() {
        logical.push(i);
        i += if is_point_param(&slots[i]) && slots.get(i + 1).is_some_and(is_point_param) {
            2
        } else {
            1
        };
    }
    let mut next = 0usize;
    for (n, p) in used.iter().enumerate() {
        let by_number = kind == FxKind::Transform || p.id.is_some_and(|id| id >= 1);
        let slot = match p.id {
            _ if kind == FxKind::Transform => p.id.and_then(transform_slot),
            Some(id) if id >= 1 => usize::try_from(id - 1).ok().and_then(|n| logical.get(n).copied()),
            _ => Some(next),
        };
        let Some(slot) = slot else {
            read.dropped.push(label(p));
            continue;
        };
        let sample = p
            .value
            .as_deref()
            .or(p.keys.first().map(|k| k.1.as_str()))
            .unwrap_or_default();
        let is_point = sample.contains(':');
        let fits = match slots.get(slot) {
            Some(first) if is_point => is_point_param(first) && slots.get(slot + 1).is_some_and(is_point_param),
            Some(param) => {
                !is_point_param(param)
                    && matches!(
                        param.form,
                        Form::Number { .. } | Form::Check | Form::Color | Form::Choice(_)
                    )
            }
            None => false,
        };
        if !fits {
            // 번호 없이 순서로 놓을 때는 한 번 어긋나면 뒤도 믿을 수 없다.
            if by_number {
                read.dropped.push(label(p));
                continue;
            }
            read.dropped.extend(used[n..].iter().map(|p| label(p)));
            return;
        }
        let width = if is_point { 2 } else { 1 };
        next = slot + width;
        for part in 0..width {
            let i = slot + part;
            let param = &slots[i];
            let convert = |text: &str| -> Option<i32> {
                let value = if is_point {
                    let (x, y) = point(text)?;
                    // 점은 프레임에 대한 백분율(0.01 단위).
                    (if part == 0 { x } else { y }) * 10_000.0
                } else {
                    scalar_value(kind, p.id, param, text)?
                };
                Some(param.clamp(value.round() as i32))
            };
            if let Some(v) = p.value.as_deref().and_then(convert) {
                fx.values[i] = v;
            }
            let keys: Vec<Keyframe> = p
                .keys
                .iter()
                .filter_map(|(at, value, interp)| {
                    let mut k = Keyframe::new(Tick(*at), (convert(value)?, 0));
                    k.interp = *interp;
                    Some(k)
                })
                .collect();
            if keys.is_empty() {
                continue;
            }
            if kind.animates(i) {
                fx.values[i] = keys[0].value.0;
                fx.keys.insert(i, keys);
            } else {
                fx.values[i] = keys[0].value.0;
                if keys.iter().any(|k| k.value != keys[0].value) && part == 0 {
                    read.frozen.push(label(p));
                }
            }
        }
    }
}

/// 숫자·확인란·색·고르기 매개변수의 Katarina 값(정수로 맞추기 전).
fn scalar_value(kind: FxKind, id: Option<i64>, param: &Param, text: &str) -> Option<f64> {
    match param.form {
        Form::Number { decimals, .. } => {
            let mut v = number(text)?;
            // 그림자 효과의 불투명도는 0–255로 담는다.
            if kind == FxKind::DropShadow && id == Some(2) {
                v = v * 100.0 / 255.0;
            }
            Some(v * 10f64.powi(i32::from(decimals)))
        }
        Form::Check => {
            let on = is_true(text);
            // 변형의 9번은 "컴포지션의 셔터 각도 사용"이라 Katarina의 "효과 셔터 각도 사용"과 반대다.
            let on = if kind == FxKind::Transform && id == Some(9) {
                !on
            } else {
                on
            };
            Some(f64::from(u8::from(on)))
        }
        Form::Color => color(text).map(f64::from),
        Form::Choice(_) => number(text),
        _ => None,
    }
}

/// 프레임에 대한 비율인 점 매개변수(0.01 % 단위).
fn is_point_param(param: &Param) -> bool {
    matches!(
        param.form,
        Form::Number {
            min: -20_000,
            max: 30_000,
            decimals: 2,
            ..
        }
    )
}

/// `x:y`(또는 `x,y`).
fn point(text: &str) -> Option<(f64, f64)> {
    let (x, y) = text.split_once(':').or_else(|| text.split_once(','))?;
    Some((number(x)?, number(y)?))
}

fn number(text: &str) -> Option<f64> {
    text.trim()
        .trim_end_matches('.')
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn is_true(text: &str) -> bool {
    matches!(text.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
}

/// 채널마다 16비트인 ARGB 정수를 0xRRGGBB로.
fn color(text: &str) -> Option<i32> {
    let n = text.trim().parse::<u64>().ok()?;
    let channel = |shift: u32| {
        (((n >> shift) & 0xFFFF) as f64 / 65_280.0 * 255.0)
            .round()
            .clamp(0.0, 255.0) as i32
    };
    Some((channel(32) << 16) | (channel(16) << 8) | channel(0))
}

/// 맨 위 "사전 설정" 빈의 이름(프리미어의 언어마다).
fn is_presets_bin(name: &str) -> bool {
    matches!(
        name.trim().to_lowercase().as_str(),
        "presets"
            | "사전 설정"
            | "プリセット"
            | "预设"
            | "預設"
            | "vorgaben"
            | "préconfigurations"
            | "ajustes preestablecidos"
            | "predefiniti"
    )
}

fn item_name(node: &Element) -> Option<String> {
    node.child("TreeItemBase")
        .and_then(|b| b.text_of("Name"))
        .or_else(|| node.text_of("Name"))
        .map(str::to_string)
}

fn data_ref(node: &Element) -> Option<&str> {
    node.child("TreeItemBase")
        .and_then(|b| b.child("Data"))
        .or_else(|| node.child("Data"))
        .and_then(|d| d.attr("ObjectRef"))
}

/// 자손 가운데 처음 나오는 `name` 요소.
fn first<'e>(e: &'e Element, name: &str) -> Option<&'e Element> {
    let mut stack: Vec<&Element> = e.children.iter().rev().collect();
    while let Some(c) = stack.pop() {
        if c.name == name {
            return Some(c);
        }
        stack.extend(c.children.iter().rev());
    }
    None
}

fn first_text(e: &Element, name: &str) -> Option<String> {
    first(e, name)
        .map(|c| c.text.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// 제어 문자를 빼고 앞뒤 공백을 지우고 [`MAX_NAME`]자로 자른다.
fn clean_name(text: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    text.trim()
        .chars()
        .take(MAX_NAME)
        .collect::<String>()
        .trim_end()
        .to_string()
}
