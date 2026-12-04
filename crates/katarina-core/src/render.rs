//! 재생과 내보내기가 읽는 렌더 계획.
//!
//! 여러 비디오 트랙을 위에서부터 보이는 클립 기준으로 펼쳐, 소스에서 연속인 구간
//! ([`Segment`])이 빈틈 없이 이어지는 목록으로 만든다. 소리는 그 구간과 같은 원본의
//! 소리를 쓴다(연결된 영상과 소리). 간격, 프레임 레이트가 다른 원본, 여러 오디오
//! 트랙을 섞는 것은 아직 다루지 않고 [`RenderError`]로 알린다.

use std::fmt;

use crate::model::{AssetId, AudioStreamInfo, MediaAsset};
use crate::time::{FrameRate, SeqFrame, SrcFrame};
use crate::timeline::{OutputSettings, Sequence};

/// 소스에서 연속으로 이어지는 구간. 나누기만 하고 지우지 않은 이웃 클립은
/// 한 구간으로 합쳐지므로, 구간 경계는 실제로 내용이 건너뛰는 지점이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub asset: AssetId,
    pub src_in: SrcFrame,
    pub src_out: SrcFrame,
    pub seq_start: SeqFrame,
}

/// 구간의 오디오 샘플 범위.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioSpan {
    /// 소스에서 읽기 시작할 샘플.
    pub src_start: i64,
    /// 출력에서 이 구간이 시작하는 샘플.
    pub out_start: i64,
    pub len: i64,
}

impl Segment {
    /// 구간 길이(프레임).
    pub fn frames(&self) -> i64 {
        self.src_out.0 - self.src_in.0
    }

    pub fn seq_end(&self) -> SeqFrame {
        SeqFrame(self.seq_start.0 + self.frames())
    }

    /// 이 구간의 오디오 범위.
    ///
    /// 출력 쪽 시작·끝은 **시퀀스** 프레임 경계를 샘플로 바꾼 값이고, 길이는
    /// 그 차이다. 따라서 구간 길이의 합은 항상 시퀀스 끝 경계의 샘플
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

/// 내보내기나 미리보기를 시작할 때 확정하는 시퀀스 스냅샷과 출력 설정.
/// 이후의 편집은 이미 만든 계획에 영향을 주지 않는다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderPlan {
    pub output: OutputSettings,
    pub total_frames: i64,
    /// 시퀀스 순서대로, 빈틈 없이 이어지는 구간.
    pub segments: Vec<Segment>,
    pub assets: Vec<MediaAsset>,
}

/// 렌더 계획을 만들 수 없는 이유.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderError {
    /// 시퀀스가 없거나 비어 있다.
    Empty,
    /// 이 위치부터 보이는 클립이 없다(간격).
    Gap(SeqFrame),
    /// 시퀀스와 프레임 레이트가 다른 원본.
    FrameRate(AssetId),
    /// 프로젝트에 없는 원본을 가리킨다.
    MissingAsset(AssetId),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for RenderError {}

impl RenderPlan {
    /// 시퀀스를 펼쳐 계획을 만든다.
    pub fn build(sequence: &Sequence, assets: &[MediaAsset]) -> Result<RenderPlan, RenderError> {
        let duration = sequence.duration();
        if duration <= 0 {
            return Err(RenderError::Empty);
        }
        let rate = sequence.frame_rate();
        let visible: Vec<_> = sequence.video_tracks().iter().filter(|t| t.enabled).collect();
        let mut edges: Vec<i64> = visible
            .iter()
            .flat_map(|t| t.clips().iter().flat_map(|c| [c.start.0, c.end().0]))
            .chain([0, duration])
            .collect();
        edges.sort_unstable();
        edges.dedup();

        let mut segments: Vec<Segment> = Vec::new();
        for pair in edges.windows(2) {
            let (from, to) = (SeqFrame(pair[0]), SeqFrame(pair[1]));
            // 위 트랙의 클립이 아래 트랙을 가린다.
            let clip = visible
                .iter()
                .rev()
                .find_map(|t| t.clip_at(from))
                .ok_or(RenderError::Gap(from))?;
            let asset = assets
                .iter()
                .find(|a| a.id == clip.asset)
                .ok_or(RenderError::MissingAsset(clip.asset))?;
            if asset.info.frame_rate != rate {
                return Err(RenderError::FrameRate(clip.asset));
            }
            let src_in = SrcFrame(rate.tick_to_frame(clip.source_at(from, rate)));
            let piece = Segment {
                asset: clip.asset,
                src_in,
                src_out: SrcFrame(src_in.0 + (to.0 - from.0)),
                seq_start: from,
            };
            match segments.last_mut() {
                Some(last) if last.asset == piece.asset && last.src_out == piece.src_in => last.src_out = piece.src_out,
                _ => segments.push(piece),
            }
        }
        Ok(RenderPlan {
            output: sequence.output(),
            total_frames: duration,
            segments,
            assets: assets.to_vec(),
        })
    }

    pub fn asset(&self, id: AssetId) -> Option<&MediaAsset> {
        self.assets.iter().find(|a| a.id == id)
    }

    /// 내보낼 오디오. 첫 구간의 원본에 오디오가 없으면 `None`.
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

    /// `at`부터 시퀀스 끝까지의 구간. `at`이 구간 중간이면 그 구간의 앞을 잘라낸다.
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
    use super::*;

    const ASSET: AssetId = AssetId(1);

    #[test]
    fn audio_spans_follow_frame_boundaries() {
        let ntsc = FrameRate::new(30000, 1001).unwrap();
        // 홀수 프레임 위치에서 자른 구간들이 이어진다.
        let mut seq_start = 0;
        let segments: Vec<Segment> = [(0, 1), (8, 21), (101, 333), (334, 700), (700, 900)]
            .into_iter()
            .map(|(a, b)| {
                let s = Segment {
                    asset: ASSET,
                    src_in: SrcFrame(a),
                    src_out: SrcFrame(b),
                    seq_start: SeqFrame(seq_start),
                };
                seq_start += b - a;
                s
            })
            .collect();
        let mut next = 0;
        for s in &segments {
            let span = s.audio_span(ntsc, 48_000);
            // 출력 오디오는 빈틈 없이 이어진다.
            assert_eq!(span.out_start, next);
            assert_eq!(span.src_start, ntsc.sample_at_frame(s.src_in.0, 48_000));
            next += span.len;
        }
        // 합은 시퀀스 끝 경계와 정확히 일치한다.
        assert_eq!(next, ntsc.sample_at_frame(seq_start, 48_000));
    }
}
