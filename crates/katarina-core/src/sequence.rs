//! 시퀀스와 편집 규칙.
//!
//! 1A의 시퀀스는 빈 구간이 없는 클립 목록이다. 클립의 타임라인 시작 위치는
//! 저장하지 않고 앞 클립 길이의 합으로 구한다.

use std::fmt;

use crate::model::{AssetId, Clip, ClipId};
use crate::time::{FrameRate, SeqFrame, SrcFrame};

/// 시퀀스의 출력 설정.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputSettings {
    pub width: u32,
    pub height: u32,
    pub frame_rate: FrameRate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sequence {
    clips: Vec<Clip>,
    output: OutputSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// 그 위치에 클립이 없다(시퀀스 끝 포함).
    NoClipAt(SeqFrame),
    /// 클립의 시작·끝 경계라서 나눌 수 없다.
    AtClipBoundary(SeqFrame),
    ClipNotFound(ClipId),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoClipAt(at) => write!(f, "no clip at sequence frame {}", at.0),
            Self::AtClipBoundary(at) => write!(f, "sequence frame {} is a clip boundary", at.0),
            Self::ClipNotFound(id) => write!(f, "clip {} not found", id.0),
        }
    }
}

impl std::error::Error for EditError {}

/// 리플 삭제로 사라진 타임라인 구간 `[start, start + len)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removed {
    pub start: SeqFrame,
    pub len: i64,
}

/// 소스에서 연속으로 이어지는 구간. 분할만 하고 지우지 않은 이웃 클립은
/// 한 세그먼트로 합쳐지므로, 세그먼트 경계는 실제로 내용이 건너뛰는 지점이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub asset: AssetId,
    pub src_in: SrcFrame,
    pub src_out: SrcFrame,
    pub seq_start: SeqFrame,
}

/// 세그먼트의 오디오 샘플 범위.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioSpan {
    /// 소스에서 읽기 시작할 샘플.
    pub src_start: i64,
    /// 출력에서 이 세그먼트가 시작하는 샘플.
    pub out_start: i64,
    pub len: i64,
}

impl Segment {
    /// 세그먼트 길이(프레임).
    pub fn frames(&self) -> i64 {
        self.src_out.0 - self.src_in.0
    }

    pub fn seq_end(&self) -> SeqFrame {
        SeqFrame(self.seq_start.0 + self.frames())
    }

    /// 이 세그먼트의 오디오 범위.
    ///
    /// 출력 쪽 시작·끝은 **시퀀스** 프레임 경계를 샘플로 바꾼 값이고, 길이는
    /// 그 차이다. 따라서 세그먼트 길이의 합은 항상 시퀀스 끝 경계의 샘플
    /// 위치와 같고, 컷이 많아져도 영상과 오디오가 벌어지지 않는다. 소스 쪽
    /// 시작은 소스 프레임 경계를 따로 반올림하므로 컷 하나에서 소스 오디오가
    /// 최대 1샘플 겹치거나 빠질 수 있다(누적되지 않음).
    pub fn audio_span(&self, frame_rate: FrameRate, sample_rate: u32) -> AudioSpan {
        let out_start = frame_rate.sample_at_frame(self.seq_start.0, sample_rate);
        let out_end = frame_rate.sample_at_frame(self.seq_end().0, sample_rate);
        AudioSpan {
            src_start: frame_rate.sample_at_frame(self.src_in.0, sample_rate),
            out_start,
            len: out_end - out_start,
        }
    }
}

impl Sequence {
    pub fn new(output: OutputSettings) -> Self {
        Self {
            clips: Vec::new(),
            output,
        }
    }

    pub fn output(&self) -> OutputSettings {
        self.output
    }

    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }

    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    /// 시퀀스 길이(프레임).
    pub fn duration(&self) -> i64 {
        self.clips.iter().map(Clip::frames).sum()
    }

    /// 각 클립과 그 타임라인 시작 위치.
    pub fn spans(&self) -> impl Iterator<Item = (SeqFrame, &Clip)> {
        self.clips.iter().scan(0, |start, clip| {
            let at = SeqFrame(*start);
            *start += clip.frames();
            Some((at, clip))
        })
    }

    /// `at`을 포함하는 클립과 그 시작 위치. 시퀀스 끝(`at == duration`)에는 클립이 없다.
    pub fn clip_at(&self, at: SeqFrame) -> Option<(SeqFrame, &Clip)> {
        if at.0 < 0 {
            return None;
        }
        self.spans().find(|(start, clip)| at.0 < start.0 + clip.frames())
    }

    pub fn clip_start(&self, id: ClipId) -> Option<SeqFrame> {
        self.spans().find(|(_, clip)| clip.id == id).map(|(start, _)| start)
    }

    /// 시퀀스 위치를 소스 위치로 바꾼다. 미리보기와 내보내기가 공유하는 시간 매핑이다.
    pub fn to_source(&self, at: SeqFrame) -> Option<(AssetId, SrcFrame)> {
        self.clip_at(at)
            .map(|(start, clip)| (clip.asset, SrcFrame(clip.source_in.0 + (at.0 - start.0))))
    }

    /// `at`에서 분할할 수 있는지 검사한다. 클립 내부여야 하고 경계면 안 된다.
    pub fn check_split(&self, at: SeqFrame) -> Result<(), EditError> {
        let (start, _) = self.clip_at(at).ok_or(EditError::NoClipAt(at))?;
        if start == at {
            return Err(EditError::AtClipBoundary(at));
        }
        Ok(())
    }

    /// `at`을 포함하는 클립을 `at`에서 둘로 나눈다. 왼쪽이 기존 ID를 유지하고
    /// 오른쪽이 `right_id`를 받는다. 내용과 순서, 길이는 바뀌지 않는다.
    pub fn split_at(&mut self, at: SeqFrame, right_id: ClipId) -> Result<(), EditError> {
        self.check_split(at)?;
        let (start, clip) = self.clip_at(at).expect("checked above");
        let index = self
            .clips
            .iter()
            .position(|c| c.id == clip.id)
            .expect("clip is in the list");
        let cut = SrcFrame(clip.source_in.0 + (at.0 - start.0));
        let right = Clip {
            id: right_id,
            asset: clip.asset,
            source_in: cut,
            source_out: clip.source_out,
        };
        self.clips[index].source_out = cut;
        self.clips.insert(index + 1, right);
        Ok(())
    }

    /// 클립을 지우고 뒤 클립을 앞으로 당긴다.
    pub fn ripple_delete(&mut self, id: ClipId) -> Result<Removed, EditError> {
        let start = self.clip_start(id).ok_or(EditError::ClipNotFound(id))?;
        let index = self.clips.iter().position(|c| c.id == id).expect("clip is in the list");
        let clip = self.clips.remove(index);
        Ok(Removed {
            start,
            len: clip.frames(),
        })
    }

    /// 시퀀스 끝에 클립을 붙인다. 길이가 0 이하인 클립은 받지 않는다.
    pub fn push(&mut self, clip: Clip) {
        assert!(clip.frames() > 0, "clip must not be empty");
        self.clips.push(clip);
    }

    /// 소스에서 연속인 이웃 클립을 합친 세그먼트 목록.
    pub fn segments(&self) -> Vec<Segment> {
        let mut out: Vec<Segment> = Vec::new();
        for (start, clip) in self.spans() {
            match out.last_mut() {
                Some(last) if last.asset == clip.asset && last.src_out == clip.source_in => {
                    last.src_out = clip.source_out;
                }
                _ => out.push(Segment {
                    asset: clip.asset,
                    src_in: clip.source_in,
                    src_out: clip.source_out,
                    seq_start: start,
                }),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSET: AssetId = AssetId(1);

    fn fps30() -> FrameRate {
        FrameRate::new(30, 1).unwrap()
    }

    /// 소스 0~12초(360프레임) 전체가 클립 하나로 놓인 시퀀스.
    fn twelve_seconds() -> Sequence {
        let mut seq = Sequence::new(OutputSettings {
            width: 320,
            height: 180,
            frame_rate: fps30(),
        });
        seq.push(Clip {
            id: ClipId(1),
            asset: ASSET,
            source_in: SrcFrame(0),
            source_out: SrcFrame(360),
        });
        seq
    }

    fn source_frames(seq: &Sequence) -> Vec<i64> {
        (0..seq.duration())
            .map(|f| seq.to_source(SeqFrame(f)).unwrap().1.0)
            .collect()
    }

    #[test]
    fn split_keeps_content_order_and_length() {
        let mut seq = twelve_seconds();
        let before = source_frames(&seq);
        seq.split_at(SeqFrame(120), ClipId(2)).unwrap();
        seq.split_at(SeqFrame(240), ClipId(3)).unwrap();
        assert_eq!(seq.clips().len(), 3);
        assert_eq!(seq.duration(), 360);
        assert_eq!(source_frames(&seq), before);
        // 왼쪽이 원래 ID를 유지한다.
        assert_eq!(seq.clips().iter().map(|c| c.id.0).collect::<Vec<_>>(), [1, 2, 3]);
        // 분할만으로는 내용이 건너뛰지 않으므로 세그먼트는 여전히 하나다.
        assert_eq!(seq.segments().len(), 1);
    }

    #[test]
    fn split_is_rejected_at_boundaries() {
        let mut seq = twelve_seconds();
        assert_eq!(
            seq.split_at(SeqFrame(0), ClipId(9)),
            Err(EditError::AtClipBoundary(SeqFrame(0)))
        );
        assert_eq!(
            seq.split_at(SeqFrame(360), ClipId(9)),
            Err(EditError::NoClipAt(SeqFrame(360)))
        );
        assert_eq!(
            seq.split_at(SeqFrame(-1), ClipId(9)),
            Err(EditError::NoClipAt(SeqFrame(-1)))
        );
        assert_eq!(
            seq.split_at(SeqFrame(1000), ClipId(9)),
            Err(EditError::NoClipAt(SeqFrame(1000)))
        );
        seq.split_at(SeqFrame(120), ClipId(2)).unwrap();
        // 같은 자리에서 다시 나누면 길이 0인 클립이 생기므로 거부한다.
        assert_eq!(
            seq.split_at(SeqFrame(120), ClipId(9)),
            Err(EditError::AtClipBoundary(SeqFrame(120)))
        );
        assert_eq!(seq.clips().len(), 2);
        assert!(seq.clips().iter().all(|c| c.frames() > 0));
    }

    #[test]
    fn splitting_everywhere_never_creates_empty_clips() {
        let mut seq = twelve_seconds();
        let before = source_frames(&seq);
        for (n, at) in (1..360).rev().enumerate() {
            seq.split_at(SeqFrame(at), ClipId(100 + n as u64)).unwrap();
        }
        assert_eq!(seq.clips().len(), 360);
        assert!(seq.clips().iter().all(|c| c.frames() == 1));
        assert_eq!(source_frames(&seq), before);
        assert_eq!(seq.segments().len(), 1);
    }

    #[test]
    fn ripple_delete_closes_the_gap() {
        // 명세의 예: 4초와 8초에서 나누고 가운데를 지운다.
        let mut seq = twelve_seconds();
        seq.split_at(SeqFrame(120), ClipId(2)).unwrap();
        seq.split_at(SeqFrame(240), ClipId(3)).unwrap();
        let removed = seq.ripple_delete(ClipId(2)).unwrap();
        assert_eq!(
            removed,
            Removed {
                start: SeqFrame(120),
                len: 120
            }
        );
        assert_eq!(seq.duration(), 240);
        assert_eq!(seq.to_source(SeqFrame(0)), Some((ASSET, SrcFrame(0))));
        assert_eq!(seq.to_source(SeqFrame(119)), Some((ASSET, SrcFrame(119))));
        assert_eq!(seq.to_source(SeqFrame(120)), Some((ASSET, SrcFrame(240))));
        assert_eq!(seq.to_source(SeqFrame(239)), Some((ASSET, SrcFrame(359))));
        assert_eq!(seq.to_source(SeqFrame(240)), None);
        assert_eq!(seq.clip_start(ClipId(3)), Some(SeqFrame(120)));
        assert_eq!(
            seq.segments(),
            [
                Segment {
                    asset: ASSET,
                    src_in: SrcFrame(0),
                    src_out: SrcFrame(120),
                    seq_start: SeqFrame(0)
                },
                Segment {
                    asset: ASSET,
                    src_in: SrcFrame(240),
                    src_out: SrcFrame(360),
                    seq_start: SeqFrame(120)
                },
            ]
        );
    }

    #[test]
    fn ripple_delete_of_unknown_clip_changes_nothing() {
        let mut seq = twelve_seconds();
        let before = seq.clone();
        assert_eq!(seq.ripple_delete(ClipId(42)), Err(EditError::ClipNotFound(ClipId(42))));
        assert_eq!(seq, before);
    }

    #[test]
    fn deleting_the_last_clip_leaves_an_empty_sequence() {
        let mut seq = twelve_seconds();
        seq.ripple_delete(ClipId(1)).unwrap();
        assert!(seq.is_empty());
        assert_eq!(seq.duration(), 0);
        assert!(seq.segments().is_empty());
        assert_eq!(seq.clip_at(SeqFrame(0)), None);
    }

    #[test]
    fn audio_spans_follow_frame_boundaries() {
        let ntsc = FrameRate::new(30000, 1001).unwrap();
        let mut seq = Sequence::new(OutputSettings {
            width: 320,
            height: 180,
            frame_rate: ntsc,
        });
        seq.push(Clip {
            id: ClipId(1),
            asset: ASSET,
            source_in: SrcFrame(0),
            source_out: SrcFrame(900),
        });
        // 홀수 프레임 위치에서 여러 번 잘라 가운데들을 지운다.
        for (n, at) in [1, 8, 21, 101, 333, 334, 700].into_iter().enumerate() {
            seq.split_at(SeqFrame(at), ClipId(10 + n as u64)).unwrap();
        }
        for id in [10, 12, 15] {
            seq.ripple_delete(ClipId(id)).unwrap();
        }
        let segments = seq.segments();
        assert!(segments.len() > 1);
        let mut next = 0;
        for s in &segments {
            let span = s.audio_span(ntsc, 48_000);
            // 출력 오디오는 빈틈 없이 이어진다.
            assert_eq!(span.out_start, next);
            assert_eq!(span.src_start, ntsc.sample_at_frame(s.src_in.0, 48_000));
            next += span.len;
        }
        // 합은 시퀀스 끝 경계와 정확히 일치한다.
        assert_eq!(next, ntsc.sample_at_frame(seq.duration(), 48_000));
    }
}
