//! 파일 ▸ 프로젝트 관리자(FilmCraft `crates/engine/src/project_manager.rs`): 고른 시퀀스들로 따로 쓸 수 있는 프로젝트 사본을
//! 만든다.
//!
//! - **파일 수집 후 새 위치로 복사**: 새 프로젝트가 쓰는 원본 파일(원하면 그 프록시도)을 한 폴더에 복사하고, 프로젝트는
//!   복사본을 가리킨다.
//! - **통합 및 트랜스코딩**: 영상·소리 파일은 시퀀스가 쓰는 구간(앞뒤 핸들 포함)만 새 파일로 쓰고, 그 파일을 쓰는 클립·하위
//!   클립·소스 표시·소스 마커·타임코드의 원본 시각을 그 구간의 시작만큼 당긴다(편집은 그대로 보인다).
//!
//! 둘 다 쓰지 않는 항목(고른 시퀀스들이 중첩·멀티 카메라·병합 클립으로 따라가며 쓰지 않는 시퀀스와 원본)을 뺄 수 있다.
//! 시간 다시 매기기나 프레임 고정이 있는 클립이 쓰는 파일과 시퀀스가 쓰지 않는 파일은 통합하지 않고 통째로 복사한다.
//! 이미지 시퀀스와 합성 항목은 파일을 옮기지 않는다.
//!
//! ```text
//!  원본 파일  |────────[■■■■■ 쓰는 구간 ■■■■■]──────────|
//!  새 파일            [핸들|■■■■■■■■■■■■■■■|핸들]
//!                     ↑ 클립의 원본 시각은 여기부터 다시 센다
//! ```

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Document, Project, ProjectFile};
use crate::model::{AssetId, MediaInfo, MediaKind};
use crate::sync::{parse_timecode, timecode_time};
use crate::time::{FrameRate, Tick};

/// 프로젝트 관리자가 옮길 원본 파일 하나.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedFile {
    pub path: PathBuf,
    /// 이 파일을 쓰는 항목 하나의 정보(통합할 때 형식을 정한다).
    pub info: MediaInfo,
    /// 통합할 원본 구간 `[시작, 끝)`(파일의 원본 시각, 파일의 프레임 경계). `None`이면 파일을 그대로 복사한다.
    pub range: Option<(Tick, Tick)>,
    /// 이 파일을 쓰는 항목에 붙은 프록시.
    pub proxy: Option<PathBuf>,
}

/// 프로젝트 관리자의 계획: 옮길 파일과 새 프로젝트에서 빠지는 항목.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManagerPlan {
    /// 고른 시퀀스들.
    pub sequences: Vec<AssetId>,
    /// 옮길 원본 파일(새 프로젝트에 남는 순서).
    pub files: Vec<ManagedFile>,
    /// 새 프로젝트에서 빠지는 시퀀스와 원본(사용하지 않는 클립 제외).
    pub excluded: Vec<AssetId>,
}

/// 옮긴 파일 하나의 결과.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    /// 새 파일.
    pub path: PathBuf,
    /// 통합했으면 새 파일의 정보와 원래 파일에서 그 파일이 시작하는 원본 시각.
    pub consolidated: Option<(MediaInfo, Tick)>,
    /// 함께 복사한 프록시.
    pub proxy: Option<PathBuf>,
}

impl Project {
    /// 프로젝트 관리자의 계획. `handles`가 있으면 통합(앞뒤 핸들 프레임 수, 파일의 프레임 레이트), 없으면 수집이다.
    pub fn manager_plan(&self, sequences: &[AssetId], exclude_unused: bool, handles: Option<i64>) -> ManagerPlan {
        let doc = &self.doc;
        let used = used_items(doc, sequences);
        let excluded: Vec<AssetId> = if exclude_unused {
            doc.sequences
                .iter()
                .map(|s| s.id)
                .chain(doc.assets.iter().map(|a| a.id))
                .filter(|id| !used.contains(id))
                .collect()
        } else {
            Vec::new()
        };
        let kept = |id: &AssetId| !excluded.contains(id);
        // 원본 파일마다 시퀀스가 쓰는 원본 구간(통째로 써야 하면 `None`).
        let mut ranges: BTreeMap<PathBuf, Option<(Tick, Tick)>> = BTreeMap::new();
        if handles.is_some() {
            let path_of: HashMap<AssetId, &PathBuf> = doc.assets.iter().map(|a| (a.id, &a.info.path)).collect();
            for seq in doc.sequences.iter().filter(|s| kept(&s.id)) {
                let rate = seq.frame_rate();
                for clip in seq.clips() {
                    let Some(path) = path_of.get(&clip.asset) else { continue };
                    let range = (clip.remap.is_none() && clip.pace.hold.is_none())
                        .then(|| (clip.source_in, clip.source_out(rate)));
                    widen(&mut ranges, path, range);
                    // 리믹스는 분석한 구간 안의 조각들을 읽는다.
                    if let Some(remix) = &clip.remix {
                        widen(&mut ranges, path, Some(remix.source_range(rate)));
                    }
                }
            }
            // 남는 하위 클립의 구간도 새 파일 안에 있어야 한다.
            for asset in doc.assets.iter().filter(|a| kept(&a.id)) {
                if let Some(sub) = asset.subclip {
                    widen(&mut ranges, &asset.info.path, Some((sub.start, sub.end)));
                }
            }
        }
        let mut files: Vec<ManagedFile> = Vec::new();
        for asset in doc.assets.iter().filter(|a| kept(&a.id)) {
            let info = &asset.info;
            if info.synthetic.is_some() || info.image_sequence.is_some() || info.path.as_os_str().is_empty() {
                continue;
            }
            if let Some(file) = files.iter_mut().find(|f| f.path == info.path) {
                file.proxy = file.proxy.take().or_else(|| asset.proxy.clone());
                continue;
            }
            let range = match handles {
                Some(handles) if matches!(info.kind, MediaKind::Movie | MediaKind::AudioOnly) => {
                    ranges.get(&info.path).copied().flatten().map(|(lo, hi)| {
                        let rate = info.frame_rate;
                        let first = (rate.tick_to_frame(lo) - handles).max(0);
                        let last = (rate.tick_to_frame(Tick(hi.0 - 1)) + 1 + handles).min(info.frame_count.max(1));
                        (rate.frame_to_tick(first), rate.frame_to_tick(last.max(first + 1)))
                    })
                }
                _ => None,
            };
            files.push(ManagedFile {
                path: info.path.clone(),
                info: info.clone(),
                range,
                proxy: asset.proxy.clone(),
            });
        }
        ManagerPlan {
            sequences: sequences.to_vec(),
            files,
            excluded,
        }
    }

    /// 프로젝트 관리자가 쓸 새 프로젝트: `plan`의 항목을 빼고, `moved`(원래 경로 → 결과)의 파일을 가리킨다. 통합한
    /// 파일은 그 파일을 쓰는 원본 시각들을 당긴다. 옮기지 않은 파일은 원래 자리를 가리킨다.
    pub fn managed_copy(&self, plan: &ManagerPlan, moved: &HashMap<PathBuf, Moved>) -> Project {
        let mut doc: Document = self.doc.clone();
        if !plan.excluded.is_empty() {
            let excluded = &plan.excluded;
            doc.sequences.retain(|s| !excluded.contains(&s.id));
            doc.assets.retain(|a| !excluded.contains(&a.id));
            for id in excluded {
                doc.source_marks.remove(id);
                doc.source_splits.remove(id);
                doc.source_markers.remove(id);
                doc.placed.remove(id);
                doc.labels.remove(id);
            }
        }
        let mut shifts: Vec<(AssetId, Tick)> = Vec::new();
        for asset in &mut doc.assets {
            let Some(m) = moved.get(&asset.info.path) else { continue };
            asset.offline = false;
            match &m.consolidated {
                Some((info, start)) => {
                    let timecode = asset
                        .start_timecode()
                        .and_then(|tc| shifted_timecode(tc, asset.info.frame_rate, *start));
                    asset.info = MediaInfo {
                        path: m.path.clone(),
                        ..info.clone()
                    };
                    if let Some(tc) = timecode {
                        asset.timecode = Some(tc);
                    }
                    asset.proxy = None;
                    if start.0 != 0 {
                        shifts.push((asset.id, *start));
                    }
                }
                None => {
                    asset.info.path = m.path.clone();
                    asset.proxy = m.proxy.clone();
                }
            }
        }
        for (asset, by) in shifts {
            shift_media_time(&mut doc, asset, by);
        }
        let open: Vec<AssetId> = self
            .open
            .iter()
            .copied()
            .filter(|id| doc.sequences.iter().any(|s| s.id == *id))
            .collect();
        let active = self.active.filter(|id| open.contains(id));
        let file = ProjectFile {
            format: super::FILE_FORMAT.to_string(),
            version: super::FILE_VERSION,
            document: doc,
            playhead: Default::default(),
            open,
            active,
        };
        let json = serde_json::to_string(&file).expect("a project always serializes");
        Project::from_json(&json).expect("a managed copy reads back")
    }
}

/// 파일 `path`의 쓰는 구간을 `range`만큼 넓힌다(`None`이면 통째로).
fn widen(ranges: &mut BTreeMap<PathBuf, Option<(Tick, Tick)>>, path: &Path, range: Option<(Tick, Tick)>) {
    let entry = ranges.entry(path.to_path_buf()).or_insert(range);
    *entry = match (*entry, range) {
        (Some((a, b)), Some((c, d))) => Some((Tick(a.0.min(c.0)), Tick(b.0.max(d.0)))),
        _ => None,
    };
}

/// 고른 시퀀스들과 그 시퀀스들이 쓰는 것(중첩·멀티 카메라·병합 클립의 시퀀스를 따라간다).
fn used_items(doc: &Document, sequences: &[AssetId]) -> BTreeSet<AssetId> {
    let mut used = BTreeSet::new();
    let mut todo: Vec<AssetId> = sequences.to_vec();
    while let Some(id) = todo.pop() {
        if !used.insert(id) {
            continue;
        }
        let Some(seq) = doc.sequence(id) else { continue };
        for clip in seq.clips() {
            if doc.sequence(clip.asset).is_some() {
                todo.push(clip.asset);
            } else {
                used.insert(clip.asset);
            }
        }
    }
    used
}

/// 통합한 파일이 원래 파일의 `by`부터 시작할 때, 항목 `asset`의 원본 시각을 그만큼 당긴다: 그 항목의 클립(모든
/// 시퀀스, 리믹스 포함), 하위 클립 구간, 하위 클립이 아니면 소스 표시·분할 표시·소스 마커(하위 클립의 것은 그 시작부터 센다).
fn shift_media_time(doc: &mut Document, asset: AssetId, by: Tick) {
    let back = |t: Tick| Tick((t.0 - by.0).max(0));
    for seq in &mut doc.sequences {
        if !seq.clips().any(|c| c.asset == asset) {
            continue;
        }
        let seq = Arc::make_mut(seq);
        for track in seq.video.iter_mut().chain(seq.audio.iter_mut()) {
            for clip in track.clips.iter_mut().filter(|c| c.asset == asset) {
                clip.source_in = back(clip.source_in);
                clip.pace.hold = clip.pace.hold.map(back);
                if let Some(remap) = clip.remap.as_mut() {
                    for key in &mut remap.keys {
                        key.at = back(key.at);
                    }
                }
                if let Some(remix) = clip.remix.as_mut() {
                    remix.anchor = back(remix.anchor);
                    for piece in &mut remix.pieces {
                        piece.src = back(piece.src);
                    }
                }
            }
        }
    }
    let Some(item) = doc.assets.iter_mut().find(|a| a.id == asset) else {
        return;
    };
    if let Some(sub) = item.subclip.as_mut() {
        sub.start = back(sub.start);
        sub.end = back(sub.end);
        return;
    }
    if let Some(marks) = doc.source_marks.get_mut(&asset) {
        marks.mark_in = marks.mark_in.map(back);
        marks.mark_out = marks.mark_out.map(back);
    }
    if let Some(splits) = doc.source_splits.get_mut(&asset) {
        for t in [
            &mut splits.video_in,
            &mut splits.video_out,
            &mut splits.audio_in,
            &mut splits.audio_out,
        ] {
            *t = t.map(back);
        }
    }
    for marker in doc.source_markers.get_mut(&asset).into_iter().flatten() {
        marker.at = back(marker.at);
    }
}

/// 시작 타임코드 `tc`에서 `by`만큼 뒤의 타임코드(같은 표기, 드롭 프레임이면 드롭 프레임).
fn shifted_timecode(tc: &str, rate: FrameRate, by: Tick) -> Option<String> {
    let (.., drop) = parse_timecode(tc)?;
    let start = timecode_time(tc, rate, false)?;
    let mut frame = rate.tick_to_frame(Tick(start.0 + by.0));
    let fps = rate.as_f64().round().max(1.0) as i64;
    if drop && fps % 30 == 0 {
        // 프레임 수 → 드롭 프레임 번호: 10분마다가 아닌 매분 처음 `skip`개 번호를 건너뛴다.
        let skip = 2 * fps / 30;
        let per_ten = fps * 600 - skip * 9;
        let per_minute = fps * 60 - skip;
        let (tens, rest) = (frame / per_ten, frame % per_ten);
        frame += skip * 9 * tens
            + if rest >= skip {
                skip * ((rest - skip) / per_minute)
            } else {
                0
            };
    }
    let (h, m, s, f) = (
        frame / fps / 3600 % 24,
        frame / fps / 60 % 60,
        frame / fps % 60,
        frame % fps,
    );
    Some(format!("{h:02}:{m:02}:{s:02}{}{f:02}", if drop { ';' } else { ':' }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecodes_move_forward_and_keep_drop_frame() {
        let rate = FrameRate::new(25, 1).unwrap();
        assert_eq!(
            shifted_timecode("01:00:00:00", rate, rate.frame_to_tick(30)).as_deref(),
            Some("01:00:01:05")
        );
        let ntsc = FrameRate::new(30_000, 1001).unwrap();
        // 00:00:59;29 다음은 00:01:00;02다.
        assert_eq!(
            shifted_timecode("00:00:59;29", ntsc, ntsc.frame_to_tick(1)).as_deref(),
            Some("00:01:00;02")
        );
        // 10분째는 건너뛰지 않는다.
        assert_eq!(
            shifted_timecode("00:09:59;29", ntsc, ntsc.frame_to_tick(1)).as_deref(),
            Some("00:10:00;00")
        );
    }
}
