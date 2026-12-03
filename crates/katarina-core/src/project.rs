//! 프로젝트 상태와 실행 가능한 편집 명령.
//!
//! 재생 헤드와 선택도 여기서 관리한다. 편집으로 타임라인이 바뀔 때 재생
//! 헤드와 선택을 어떻게 옮길지는 편집 규칙이므로 UI가 따로 구현하지 않는다.

use crate::model::{AssetId, AudioStreamInfo, Clip, ClipId, MediaAsset, MediaInfo};
use crate::sequence::{EditError, OutputSettings, Segment, Sequence};
use crate::time::{SeqFrame, SrcFrame};

/// 타임라인 내용을 바꾸는 명령.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditCommand {
    /// `at`을 포함하는 클립을 그 자리에서 둘로 나눈다.
    Split { at: SeqFrame },
    /// 클립을 지우고 뒤 클립을 앞으로 당긴다.
    RippleDelete { clip: ClipId },
}

#[derive(Clone, Debug, Default)]
pub struct Project {
    assets: Vec<MediaAsset>,
    sequence: Option<Sequence>,
    /// 현재 시퀀스 위치. 소스 시간이 아니다. 유효 범위는 `[0, 시퀀스 길이]`.
    playhead: SeqFrame,
    selection: Option<ClipId>,
    next_id: u64,
}

/// 내보내기나 미리보기를 시작할 때 확정하는 시퀀스 스냅샷과 출력 설정.
/// 이후의 편집은 이미 만든 계획에 영향을 주지 않는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderPlan {
    pub output: OutputSettings,
    pub total_frames: i64,
    /// 시퀀스 순서대로, 빈틈 없이 이어지는 세그먼트.
    pub segments: Vec<Segment>,
    pub assets: Vec<MediaAsset>,
}

impl Project {
    pub fn new() -> Self {
        Self::default()
    }

    /// 검사에 통과한 영상을 유일한 소스로 놓고, 전체 길이의 클립 하나로 된
    /// 시퀀스를 만든다. 1A는 소스가 하나이므로 이전 내용을 대체한다.
    pub fn load_media(&mut self, info: MediaInfo) {
        let asset = AssetId(self.fresh_id());
        let clip = ClipId(self.fresh_id());
        let mut sequence = Sequence::new(OutputSettings {
            width: info.video.width,
            height: info.video.height,
            frame_rate: info.frame_rate,
        });
        sequence.push(Clip {
            id: clip,
            asset,
            source_in: SrcFrame(0),
            source_out: SrcFrame(info.frame_count),
        });
        self.assets = vec![MediaAsset { id: asset, info }];
        self.sequence = Some(sequence);
        self.playhead = SeqFrame(0);
        self.selection = None;
    }

    pub fn assets(&self) -> &[MediaAsset] {
        &self.assets
    }

    pub fn sequence(&self) -> Option<&Sequence> {
        self.sequence.as_ref()
    }

    /// 시퀀스 길이(프레임). 시퀀스가 없으면 0.
    pub fn duration(&self) -> i64 {
        self.sequence.as_ref().map_or(0, Sequence::duration)
    }

    pub fn playhead(&self) -> SeqFrame {
        self.playhead
    }

    /// 재생 헤드를 옮긴다. 범위를 벗어난 값은 `[0, 시퀀스 길이]`로 맞춘다.
    pub fn set_playhead(&mut self, at: SeqFrame) {
        self.playhead = SeqFrame(at.0.clamp(0, self.duration()));
    }

    pub fn selection(&self) -> Option<ClipId> {
        self.selection
    }

    /// 클립을 선택한다. 시퀀스에 없는 클립은 선택되지 않는다.
    pub fn select(&mut self, clip: Option<ClipId>) {
        self.selection = clip.filter(|id| self.sequence.as_ref().is_some_and(|s| s.clip_start(*id).is_some()));
    }

    pub fn can_split(&self) -> bool {
        self.sequence
            .as_ref()
            .is_some_and(|s| s.check_split(self.playhead).is_ok())
    }

    pub fn can_delete(&self) -> bool {
        self.selection.is_some()
    }

    pub fn can_export(&self) -> bool {
        self.duration() > 0
    }

    /// 편집 명령을 실행한다. 실패하면 프로젝트는 바뀌지 않는다.
    pub fn apply(&mut self, command: EditCommand) -> Result<(), EditError> {
        match command {
            EditCommand::Split { at } => {
                let sequence = self.sequence.as_mut().ok_or(EditError::NoClipAt(at))?;
                sequence.check_split(at)?;
                self.next_id += 1;
                sequence.split_at(at, ClipId(self.next_id))
            }
            EditCommand::RippleDelete { clip } => {
                let sequence = self.sequence.as_mut().ok_or(EditError::ClipNotFound(clip))?;
                let removed = sequence.ripple_delete(clip)?;
                self.playhead = playhead_after_removal(self.playhead, removed.start, removed.len);
                if self.selection == Some(clip) {
                    self.selection = None;
                }
                Ok(())
            }
        }
    }

    /// 현재 시퀀스의 스냅샷. 내보낼 내용이 없으면 `None`.
    pub fn render_plan(&self) -> Option<RenderPlan> {
        let sequence = self.sequence.as_ref().filter(|s| !s.is_empty())?;
        Some(RenderPlan {
            output: sequence.output(),
            total_frames: sequence.duration(),
            segments: sequence.segments(),
            assets: self.assets.clone(),
        })
    }

    fn fresh_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

/// `[start, start + len)`이 리플 삭제된 뒤의 재생 헤드 위치.
/// 지워진 구간 안에 있었으면 이음매로, 그 뒤에 있었으면 같은 내용을 따라 앞으로 옮긴다.
pub fn playhead_after_removal(playhead: SeqFrame, start: SeqFrame, len: i64) -> SeqFrame {
    if playhead.0 < start.0 {
        playhead
    } else if playhead.0 < start.0 + len {
        start
    } else {
        SeqFrame(playhead.0 - len)
    }
}

impl RenderPlan {
    pub fn asset(&self, id: AssetId) -> Option<&MediaAsset> {
        self.assets.iter().find(|a| a.id == id)
    }

    /// 내보낼 오디오. 세그먼트가 가리키는 소스에 오디오가 없으면 `None`.
    /// (1A는 소스가 하나라 첫 세그먼트의 자산이 곧 전체다.)
    pub fn audio(&self) -> Option<&AudioStreamInfo> {
        let first = self.segments.first()?;
        self.asset(first.asset)?.info.audio.as_ref()
    }

    /// 시퀀스 위치를 소스 위치로 바꾼다.
    pub fn to_source(&self, at: SeqFrame) -> Option<(AssetId, SrcFrame)> {
        self.segments
            .iter()
            .find(|s| s.seq_start <= at && at < s.seq_end())
            .map(|s| (s.asset, SrcFrame(s.src_in.0 + (at.0 - s.seq_start.0))))
    }

    /// `at`부터 시퀀스 끝까지의 세그먼트. `at`이 세그먼트 중간이면 그 세그먼트의 앞을 잘라낸다.
    pub fn tail_from(&self, at: SeqFrame) -> Vec<Segment> {
        self.segments
            .iter()
            .filter(|s| s.seq_end() > at)
            .map(|s| {
                let skip = (at.0 - s.seq_start.0).max(0);
                Segment {
                    asset: s.asset,
                    src_in: SrcFrame(s.src_in.0 + skip),
                    src_out: s.src_out,
                    seq_start: SeqFrame(s.seq_start.0 + skip),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::model::VideoStreamInfo;
    use crate::time::FrameRate;

    fn info(frames: i64, audio: bool) -> MediaInfo {
        MediaInfo {
            path: PathBuf::from("/videos/테스트 영상.mp4"),
            frame_rate: FrameRate::new(30, 1).unwrap(),
            frame_count: frames,
            video: VideoStreamInfo {
                index: 0,
                codec: "h264".into(),
                width: 1280,
                height: 720,
                pix_fmt: "yuv420p".into(),
                color_space: None,
            },
            audio: audio.then(|| AudioStreamInfo {
                index: 1,
                codec: "aac".into(),
                sample_rate: 48_000,
                channels: 2,
            }),
            notices: Vec::new(),
        }
    }

    fn loaded() -> Project {
        let mut p = Project::new();
        p.load_media(info(360, true));
        p
    }

    fn clip_ids(p: &Project) -> Vec<ClipId> {
        p.sequence().unwrap().clips().iter().map(|c| c.id).collect()
    }

    /// 4초와 8초에서 나눈 프로젝트.
    fn split_twice() -> Project {
        let mut p = loaded();
        p.apply(EditCommand::Split { at: SeqFrame(120) }).unwrap();
        p.apply(EditCommand::Split { at: SeqFrame(240) }).unwrap();
        p
    }

    #[test]
    fn empty_project_allows_nothing() {
        let mut p = Project::new();
        assert_eq!(p.duration(), 0);
        assert!(!p.can_split() && !p.can_delete() && !p.can_export());
        assert!(p.render_plan().is_none());
        assert!(p.apply(EditCommand::Split { at: SeqFrame(0) }).is_err());
        p.set_playhead(SeqFrame(50));
        assert_eq!(p.playhead(), SeqFrame(0));
    }

    #[test]
    fn import_places_one_full_length_clip() {
        let p = loaded();
        let seq = p.sequence().unwrap();
        assert_eq!(seq.clips().len(), 1);
        assert_eq!(
            (seq.clips()[0].source_in, seq.clips()[0].source_out),
            (SrcFrame(0), SrcFrame(360))
        );
        assert_eq!(seq.output().width, 1280);
        assert_eq!(p.playhead(), SeqFrame(0));
        assert!(p.can_export());
    }

    #[test]
    fn playhead_is_clamped_to_the_sequence() {
        let mut p = loaded();
        p.set_playhead(SeqFrame(-5));
        assert_eq!(p.playhead(), SeqFrame(0));
        p.set_playhead(SeqFrame(9999));
        assert_eq!(p.playhead(), SeqFrame(360));
    }

    #[test]
    fn split_follows_the_playhead_rules() {
        let mut p = loaded();
        assert!(!p.can_split(), "start of clip");
        p.set_playhead(SeqFrame(360));
        assert!(!p.can_split(), "end of sequence");
        p.set_playhead(SeqFrame(120));
        assert!(p.can_split());
        p.apply(EditCommand::Split { at: p.playhead() }).unwrap();
        assert_eq!(p.playhead(), SeqFrame(120));
        assert!(!p.can_split(), "now a clip boundary");
        assert_eq!(p.duration(), 360);
        let ids = clip_ids(&p);
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
    }

    #[test]
    fn spec_example_drops_the_middle() {
        let mut p = split_twice();
        let ids = clip_ids(&p);
        p.select(Some(ids[1]));
        assert!(p.can_delete());
        p.apply(EditCommand::RippleDelete { clip: ids[1] }).unwrap();
        assert_eq!(p.selection(), None);
        assert_eq!(p.duration(), 240);
        assert_eq!(clip_ids(&p), [ids[0], ids[2]]);

        let plan = p.render_plan().unwrap();
        assert_eq!(plan.total_frames, 240);
        assert_eq!(plan.segments.len(), 2);
        assert_eq!(
            (plan.segments[0].src_in, plan.segments[0].src_out),
            (SrcFrame(0), SrcFrame(120))
        );
        assert_eq!(
            (plan.segments[1].src_in, plan.segments[1].src_out),
            (SrcFrame(240), SrcFrame(360))
        );
        assert_eq!(plan.segments[1].seq_start, SeqFrame(120));
        // 계획의 매핑은 시퀀스의 매핑과 같다.
        let seq = p.sequence().unwrap();
        for f in 0..=240 {
            assert_eq!(plan.to_source(SeqFrame(f)), seq.to_source(SeqFrame(f)), "frame {f}");
        }
    }

    #[test]
    fn playhead_moves_with_ripple_delete() {
        for (before, after) in [
            (60, 60),
            (120, 120),
            (200, 120),
            (239, 120),
            (240, 120),
            (300, 180),
            (360, 240),
        ] {
            let mut p = split_twice();
            let middle = clip_ids(&p)[1];
            p.set_playhead(SeqFrame(before));
            p.apply(EditCommand::RippleDelete { clip: middle }).unwrap();
            assert_eq!(p.playhead(), SeqFrame(after), "playhead {before}");
        }
    }

    #[test]
    fn deleting_everything_disables_export() {
        let mut p = loaded();
        let only = clip_ids(&p)[0];
        p.set_playhead(SeqFrame(200));
        p.select(Some(only));
        p.apply(EditCommand::RippleDelete { clip: only }).unwrap();
        assert!(p.sequence().unwrap().is_empty());
        assert_eq!(p.playhead(), SeqFrame(0));
        assert!(!p.can_export() && !p.can_split() && !p.can_delete());
        assert!(p.render_plan().is_none());
    }

    #[test]
    fn failed_commands_leave_the_project_untouched() {
        let mut p = split_twice();
        p.set_playhead(SeqFrame(77));
        let before = (p.sequence().cloned(), p.playhead(), p.selection());
        assert!(p.apply(EditCommand::Split { at: SeqFrame(120) }).is_err());
        assert!(p.apply(EditCommand::RippleDelete { clip: ClipId(999) }).is_err());
        assert_eq!((p.sequence().cloned(), p.playhead(), p.selection()), before);
        // 실패한 뒤에도 새 클립의 ID는 고유하다.
        p.apply(EditCommand::Split { at: SeqFrame(60) }).unwrap();
        let mut ids = clip_ids(&p);
        ids.sort_by_key(|id| id.0);
        ids.dedup();
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn selection_ignores_unknown_clips() {
        let mut p = loaded();
        p.select(Some(ClipId(999)));
        assert_eq!(p.selection(), None);
        let only = clip_ids(&p)[0];
        p.select(Some(only));
        assert_eq!(p.selection(), Some(only));
        // 다른 클립을 지워도 선택은 유지된다.
        p.apply(EditCommand::Split { at: SeqFrame(100) }).unwrap();
        let right = clip_ids(&p)[1];
        p.apply(EditCommand::RippleDelete { clip: right }).unwrap();
        assert_eq!(p.selection(), Some(only));
    }

    #[test]
    fn plan_is_a_snapshot() {
        let mut p = split_twice();
        let plan = p.render_plan().unwrap();
        let middle = clip_ids(&p)[1];
        p.apply(EditCommand::RippleDelete { clip: middle }).unwrap();
        assert_eq!(plan.total_frames, 360);
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.audio().map(|a| a.sample_rate), Some(48_000));
    }

    #[test]
    fn plan_without_audio() {
        let mut p = Project::new();
        p.load_media(info(90, false));
        assert!(p.render_plan().unwrap().audio().is_none());
    }

    #[test]
    fn tail_starts_exactly_at_the_requested_frame() {
        let mut p = split_twice();
        let middle = clip_ids(&p)[1];
        p.apply(EditCommand::RippleDelete { clip: middle }).unwrap();
        let plan = p.render_plan().unwrap();

        assert_eq!(plan.tail_from(SeqFrame(0)), plan.segments);

        let tail = plan.tail_from(SeqFrame(100));
        assert_eq!(tail.len(), 2);
        assert_eq!(
            (tail[0].seq_start, tail[0].src_in, tail[0].src_out),
            (SeqFrame(100), SrcFrame(100), SrcFrame(120))
        );
        assert_eq!(tail[1], plan.segments[1]);

        let tail = plan.tail_from(SeqFrame(120));
        assert_eq!(tail, [plan.segments[1]]);

        let tail = plan.tail_from(SeqFrame(130));
        assert_eq!((tail[0].seq_start, tail[0].src_in), (SeqFrame(130), SrcFrame(250)));

        assert!(plan.tail_from(SeqFrame(240)).is_empty());
    }

    #[test]
    fn reimport_replaces_the_previous_sequence() {
        let mut p = split_twice();
        let old_ids = clip_ids(&p);
        p.set_playhead(SeqFrame(200));
        p.select(Some(old_ids[1]));
        p.load_media(info(90, false));
        assert_eq!(p.duration(), 90);
        assert_eq!(p.assets().len(), 1);
        assert_eq!(p.playhead(), SeqFrame(0));
        assert_eq!(p.selection(), None);
        assert!(!old_ids.contains(&clip_ids(&p)[0]));
    }
}
