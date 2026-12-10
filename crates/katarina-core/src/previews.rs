//! 렌더 파일(FilmCraft `crates/render/src/preview.rs`·`crates/engine/src/previews.rs`, MIT/Apache-2.0).
//!
//! 시퀀스의 영상 구간([`RenderPlan::segments`]: 보이는 클립과 전환이 그대로인 곳)마다 렌더 막대의 색과 렌더 파일의
//! 이름을 정한다.
//!
//! - **해시**: 그 구간의 그림을 정하는 모든 것(시퀀스 크기·프레임 레이트, 길이, 층마다 원본 위치·속도·효과와
//!   키프레임·마스크·전환, 원본 파일과 그 해석, 중첩 시퀀스와 그래픽의 내용)을 구간 시작에서 잰 값으로 적어 만든
//!   128비트 FNV-1a 해시다. 이름·프록시처럼 그림을 바꾸지 않는 것은 빼고, 클립 정보를 글자로 그리는 효과가 있으면
//!   시퀀스 위치도 넣는다. 그래서 리플 편집으로 옮겨 간 구간은 파일을 그대로 쓰고, 고친 구간만 새 이름이 되며,
//!   실행 취소하면 예전 이름(과 파일)이 돌아온다.
//! - **색**: 없음(원본을 그대로 읽는다: 효과·움직임·전환이 없고 크기와 프레임 레이트가 시퀀스와 같은 클립 하나),
//!   노랑(실시간으로 재생된다), 빨강(효과, 프레임 혼합·광학 흐름, 중첩 시퀀스: 렌더해야 실시간), 초록(렌더 파일이
//!   있다, 앱이 정한다).
//! - **파일**: 구간 전체는 `<해시>.mov`, 구간의 일부(시작~끝 안쪽만 렌더)는 `<해시>-<시작>-<길이>.mov`(구간
//!   시작부터 센 프레임)다.
//! - **재생**: [`RenderPlan::with_previews`]가 렌더된 프레임을 그 파일을 읽는 구간으로 바꾼다.
//!
//! ```text
//!  구간      [ 클립 A ][ A+효과 ][ 디졸브 ][ 클립 B ]
//!  막대                 빨강      노랑
//!  렌더 뒤              초록      노랑        ← 그 자리는 <해시>.mov를 읽는다
//! ```

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::effects::TimeInterpolation;
use crate::model::{AssetId, MediaAsset, MediaInfo, MediaKind, VideoStreamInfo};
use crate::render::{Layer, Mix, PICKED_SOURCE, RenderPlan, Segment, Stack, Timing};
use crate::time::{SeqFrame, SrcFrame};

/// 해시의 짜임이나 렌더 파일의 형식이 바뀌면 올린다(모든 렌더 파일이 쓰이지 않게 된다).
pub const HASH_VERSION: &str = "katarina-preview-v1";

/// 렌더 파일을 읽는 원본의 번호가 시작하는 곳(프로젝트·그래픽·원본 채널 고름의 번호와 겹치지 않는다).
pub const PREVIEW_SOURCE: u64 = 1 << 61;

/// 구간을 렌더 파일 없이 재생할 때.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// 원본을 그대로 읽는다(막대 없음).
    None,
    /// 실시간으로 재생된다(노랑).
    Realtime,
    /// 렌더해야 실시간으로 재생된다(빨강).
    Render,
}

/// 렌더 막대의 한 구간.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: SeqFrame,
    pub frames: i64,
    pub need: Need,
    /// 렌더 파일 이름의 해시(16진수 32자).
    pub hash: String,
}

impl Span {
    pub fn end(&self) -> SeqFrame {
        SeqFrame(self.start.0 + self.frames)
    }

    /// `[a, b)` 가운데 이 구간 안쪽을 구간 시작부터 센 프레임으로(겹치지 않으면 빈 범위).
    pub fn within(&self, a: SeqFrame, b: SeqFrame) -> (i64, i64) {
        let from = (a.0 - self.start.0).clamp(0, self.frames);
        let to = (b.0 - self.start.0).clamp(0, self.frames);
        (from, to.max(from))
    }
}

/// 렌더된 조각: 구간 시작부터 `off`프레임에서 `len`프레임(구간 전체면 [`WHOLE`]), 파일 `path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub off: i64,
    pub len: i64,
    pub path: PathBuf,
}

/// 구간 전체를 담은 렌더 파일의 길이.
pub const WHOLE: i64 = i64::MAX;

/// 구간(`frames`프레임)의 `off`부터 `len`프레임을 담는 렌더 파일 이름.
pub fn part_name(hash: &str, off: i64, len: i64, frames: i64) -> String {
    if off == 0 && len >= frames {
        format!("{hash}.mov")
    } else {
        format!("{hash}-{off}-{len}.mov")
    }
}

/// 렌더 파일 이름의 `(해시, 시작, 길이)`. 렌더 파일이 아니면 `None`.
pub fn parse_name(name: &str) -> Option<(&str, i64, i64)> {
    let stem = name.strip_suffix(".mov")?;
    if is_hash(stem) {
        return Some((stem, 0, WHOLE));
    }
    let mut it = stem.split('-');
    let (hash, off, len) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || !is_hash(hash) {
        return None;
    }
    let (off, len) = (off.parse::<u32>().ok()?, len.parse::<u32>().ok()?);
    (len > 0).then_some((hash, i64::from(off), i64::from(len)))
}

fn is_hash(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 조각들이 덮는 곳(구간 `frames`프레임 안, 정렬하고 합친 것).
pub fn coverage(parts: &[Part], frames: i64) -> Vec<(i64, i64)> {
    let mut spans: Vec<(i64, i64)> = parts
        .iter()
        .map(|p| (p.off.min(frames), p.off.saturating_add(p.len).min(frames)))
        .filter(|(a, b)| a < b)
        .collect();
    spans.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (a, b) in spans {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

/// `[a, b)` 가운데 `cov`(정렬하고 합친 것)가 덮지 않는 곳.
pub fn gaps(cov: &[(i64, i64)], a: i64, b: i64) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    let mut pos = a;
    for &(x, y) in cov {
        if y <= pos {
            continue;
        }
        if x >= b {
            break;
        }
        if x > pos {
            out.push((pos, x));
        }
        pos = pos.max(y);
    }
    if pos < b {
        out.push((pos, b));
    }
    out
}

/// 128비트 FNV-1a.
fn fnv128(text: &str) -> String {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013B;
    let hash = text
        .bytes()
        .fold(OFFSET, |h, b| (h ^ u128::from(b)).wrapping_mul(PRIME));
    format!("{hash:032x}")
}

/// 구간의 그림을 정하는 것을 글자로 적는다. 계획 안의 번호(층·키프레임·효과 목록)는 그 내용으로 바꿔 적는다:
/// 다른 곳을 고쳐 번호가 밀려도 같은 구간은 같은 글이 된다.
struct Describe<'a> {
    plan: &'a RenderPlan,
    out: String,
    /// 클립 정보를 글자로 그리는 효과가 있다(시퀀스 위치가 그림에 보인다).
    stamped: bool,
}

impl Describe<'_> {
    fn segment(&mut self, s: &Segment) {
        let bare = Segment {
            seq_start: SeqFrame(0),
            mix: None,
            stack: None,
            animation: None,
            fx: None,
            ..*s
        };
        let _ = write!(self.out, "{bare:?}");
        if let Some(asset) = s.asset {
            self.asset(asset);
        }
        if let Some(mix) = &s.mix {
            self.mix(mix);
        }
        self.animation(s.animation);
        self.look(s.fx);
        if let Some(k) = s.stack {
            self.stack(k);
        }
    }

    fn mix(&mut self, mix: &Mix) {
        let bare = Mix {
            incoming_animation: None,
            incoming_fx: None,
            ..*mix
        };
        let _ = write!(self.out, "|mix {bare:?}");
        self.asset(mix.asset);
        self.animation(mix.incoming_animation);
        self.look(mix.incoming_fx);
    }

    fn stack(&mut self, k: usize) {
        let plan = self.plan;
        let Some(stack) = plan.stacks.get(k) else {
            return;
        };
        let _ = write!(self.out, "|stack {}", stack.covered);
        for layer in &stack.layers {
            self.layer(layer, stack);
        }
        for &(track, inner) in &stack.tracks {
            let _ = write!(self.out, "|track {track}");
            if let Some(inner) = inner {
                self.stack(inner);
            }
        }
    }

    fn layer(&mut self, layer: &Layer, stack: &Stack) {
        let bare = Layer {
            mix: None,
            animation: None,
            fx: None,
            masks: None,
            incoming_masks: None,
            ..*layer
        };
        let _ = write!(self.out, "|layer {bare:?}");
        self.asset(layer.asset);
        if let Some(mix) = &layer.mix {
            self.mix(mix);
        }
        self.animation(layer.animation);
        self.look(layer.fx);
        for masks in [layer.masks, layer.incoming_masks] {
            let _ = write!(self.out, "|masks {:?}", masks.and_then(|i| stack.masks.get(i)));
        }
    }

    fn animation(&mut self, i: Option<usize>) {
        let _ = write!(self.out, "|keys {:?}", i.and_then(|i| self.plan.animations.get(i)));
    }

    fn look(&mut self, i: Option<usize>) {
        let Some(i) = i else {
            self.out.push_str("|fx -");
            return;
        };
        let plan = self.plan;
        let stamp = plan.stamps.get(i).cloned().flatten();
        self.stamped |= stamp.is_some();
        let _ = write!(
            self.out,
            "|fx {:?} {:?} {:?}",
            plan.looks.get(i),
            plan.clocks.get(i),
            stamp
        );
    }

    fn asset(&mut self, id: AssetId) {
        let plan = self.plan;
        let Some(asset) = plan.asset(id) else {
            let _ = write!(self.out, "|asset {id:?} -");
            return;
        };
        // 이름과 프록시는 그림을 바꾸지 않는다.
        let bare = MediaAsset {
            name: None,
            proxy: None,
            ..asset.clone()
        };
        let _ = write!(self.out, "|asset {bare:?} {:?} {:?}", plan.nest(id), plan.graphic(id));
    }
}

impl RenderPlan {
    /// 렌더 막대의 구간들(간격은 없다). 시퀀스 순서다.
    pub fn preview_spans(&self) -> Vec<Span> {
        self.segments
            .iter()
            .filter(|s| !s.is_gap())
            .map(|s| Span {
                start: s.seq_start,
                frames: s.frames(),
                need: self.need(s),
                hash: self.preview_hash(s),
            })
            .collect()
    }

    fn preview_hash(&self, s: &Segment) -> String {
        let mut d = Describe {
            plan: self,
            out: format!("{HASH_VERSION}|{:?}|{}|{}", self.output, self.transparent, s.frames()),
            stamped: false,
        };
        d.segment(s);
        if d.stamped {
            let _ = write!(d.out, "|at {}", s.seq_start.0);
        }
        fnv128(&d.out)
    }

    /// 렌더 파일 없이 재생할 때(막대 색).
    fn need(&self, s: &Segment) -> Need {
        let heavy_fx = |fx: Option<usize>| fx.is_some_and(|i| self.looks.get(i).is_some_and(|l| !l.is_empty()));
        let blended = |t: Option<Timing>| {
            t.is_some_and(|t| t.pace.hold.is_none() && t.interpolation != TimeInterpolation::FrameSampling)
        };
        let nested = |a: AssetId| self.asset(a).is_some_and(|a| a.info.kind == MediaKind::Sequence);
        let mix_heavy = |m: &Option<Mix>| {
            m.as_ref()
                .is_some_and(|m| heavy_fx(m.incoming_fx) || blended(m.incoming_timing) || nested(m.asset))
        };
        let layers: &[Layer] = s.stack.and_then(|k| self.stacks.get(k)).map_or(&[], |st| &st.layers);
        let heavy = heavy_fx(s.fx)
            || blended(s.timing)
            || s.asset.is_some_and(nested)
            || mix_heavy(&s.mix)
            || layers.iter().any(|l| {
                heavy_fx(l.fx) || blended(l.timing) || nested(l.asset) || mix_heavy(&l.mix) || l.masks.is_some()
            });
        if heavy {
            return Need::Render;
        }
        // 원본을 그대로 읽는 클립: 겹치거나 섞거나 움직이지 않고, 시간이 1:1이고, 시퀀스와 같은 크기·프레임 레이트의
        // 순차 주사 SDR 동영상이다.
        let native = s.stack.is_none()
            && s.mix.is_none()
            && s.fade.is_none()
            && s.animation.is_none()
            && s.timing.is_none()
            && s.asset.and_then(|a| self.asset(a)).is_some_and(|a| {
                a.info.kind == MediaKind::Movie
                    && a.info.synthetic.is_none()
                    && a.info.image_sequence.is_none()
                    && a.info.frame_rate == self.output.frame_rate
                    && a.interpreted().info.video.as_ref().is_some_and(|v| {
                        (v.width, v.height) == (self.output.width, self.output.height)
                            && v.hdr.is_none()
                            && !v.interlaced
                            && v.pixel_aspect.is_none()
                    })
            });
        if native { Need::None } else { Need::Realtime }
    }

    /// 렌더된 프레임을 그 렌더 파일을 읽는 구간으로 바꾼 계획(재생용). `spans`는 이 계획의
    /// [`Self::preview_spans`], `parts`는 해시의 렌더 파일들이다. 바뀌는 곳이 없으면 `None`.
    pub fn with_previews(&self, spans: &[Span], parts: &dyn Fn(&str) -> Vec<Part>) -> Option<RenderPlan> {
        let mut plan = self.clone();
        let mut segments = Vec::with_capacity(self.segments.len());
        let mut spans = spans.iter();
        let mut changed = false;
        for s in &self.segments {
            if s.is_gap() {
                segments.push(*s);
                continue;
            }
            let Some(span) = spans.next() else {
                segments.push(*s);
                continue;
            };
            let found = parts(&span.hash);
            if found.is_empty() {
                segments.push(*s);
                continue;
            }
            changed = true;
            // 앞에서부터: 렌더 파일이 덮는 곳은 그 파일을, 아닌 곳은 원래 구간을 읽는다.
            let mut pos = 0;
            let frames = s.frames();
            while pos < frames {
                let covering = found
                    .iter()
                    .filter(|p| p.off <= pos && pos < p.off.saturating_add(p.len))
                    .max_by_key(|p| p.off.saturating_add(p.len));
                match covering {
                    Some(part) => {
                        let end = part.off.saturating_add(part.len).min(frames);
                        let asset = plan.preview_asset(&part.path, part.len.min(frames));
                        segments.push(Segment {
                            asset: Some(asset),
                            src_in: SrcFrame(pos - part.off),
                            src_out: SrcFrame(end - part.off),
                            ..Segment::gap(SeqFrame(s.seq_start.0 + pos), end - pos)
                        });
                        pos = end;
                    }
                    None => {
                        let end = found
                            .iter()
                            .map(|p| p.off)
                            .filter(|&off| off > pos)
                            .min()
                            .unwrap_or(frames)
                            .min(frames);
                        segments.push(Segment {
                            src_in: SrcFrame(s.src_in.0 + pos),
                            src_out: SrcFrame(s.src_in.0 + end),
                            seq_start: SeqFrame(s.seq_start.0 + pos),
                            lead: s.lead + pos,
                            ..*s
                        });
                        pos = end;
                    }
                }
            }
        }
        if !changed {
            return None;
        }
        plan.segments = segments;
        Some(plan)
    }

    /// 렌더 파일을 읽는 원본(같은 파일은 하나): 시퀀스 크기·프레임 레이트의 Rec. 709 ProRes 422.
    fn preview_asset(&mut self, path: &std::path::Path, frames: i64) -> AssetId {
        let previews = || {
            self.assets
                .iter()
                .filter(|a| (PREVIEW_SOURCE..PICKED_SOURCE).contains(&a.id.0))
        };
        if let Some(a) = previews().find(|a| a.info.path == path) {
            return a.id;
        }
        let id = AssetId(PREVIEW_SOURCE + previews().count() as u64);
        self.assets.push(MediaAsset {
            id,
            info: MediaInfo {
                path: path.to_path_buf(),
                kind: MediaKind::Movie,
                frame_rate: self.output.frame_rate,
                frame_count: frames,
                video: Some(VideoStreamInfo {
                    index: 0,
                    codec: "prores".into(),
                    width: self.output.width,
                    height: self.output.height,
                    pix_fmt: "yuv422p10le".into(),
                    color_space: Some("bt709".into()),
                    hdr: None,
                    interlaced: false,
                    pixel_aspect: None,
                }),
                audio: None,
                notices: Vec::new(),
                timecode: None,
                synthetic: None,
                identity: None,
                image_sequence: None,
            },
            name: None,
            channel_map: None,
            timecode: None,
            tape_name: None,
            color_space: None,
            subclip: None,
            offline: false,
            proxy: None,
        });
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_coverage_merges() {
        let hash = "0123456789abcdef0123456789abcdef";
        assert_eq!(part_name(hash, 0, 50, 50), format!("{hash}.mov"));
        assert_eq!(parse_name(&format!("{hash}.mov")), Some((hash, 0, WHOLE)));
        assert_eq!(part_name(hash, 10, 20, 50), format!("{hash}-10-20.mov"));
        assert_eq!(parse_name(&format!("{hash}-10-20.mov")), Some((hash, 10, 20)));
        for bad in [
            "x.mov",
            "0123.mov",
            &format!("{hash}-1-0.mov"),
            &format!("{hash}-1-2-3.mov"),
            &format!("{hash}.mp4"),
        ] {
            assert_eq!(parse_name(bad), None, "{bad}");
        }
        let part = |off, len| Part {
            off,
            len,
            path: PathBuf::new(),
        };
        assert_eq!(
            coverage(&[part(20, 10), part(0, 10), part(5, 10)], 25),
            [(0, 15), (20, 25)]
        );
        assert_eq!(coverage(&[part(0, WHOLE)], 40), [(0, 40)]);
        assert_eq!(gaps(&[(0, 15), (20, 25)], 0, 30), [(15, 20), (25, 30)]);
        assert_eq!(gaps(&[(0, 15)], 3, 10), []);
    }
}
