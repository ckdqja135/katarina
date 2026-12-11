//! 소스 모니터와 시작·끝 표시, 그리고 소스에서 시퀀스로 넣기(삽입·덮어쓰기).
//!
//! 규칙은 FilmCraft와 같다.
//!
//! - 프로젝트 패널의 항목이나 타임라인의 클립을 두 번 누르면 소스 모니터에 연다.
//! - 재생, 프레임 이동, 표시 명령은 소스 패널에 포커스가 있으면 소스에, 아니면 시퀀스에 쓴다.
//! - 원본의 표시는 원본마다 프로젝트에 남는다. 표시가 없는 쪽은 원본의 처음과 끝이다.
//! - 삽입·덮어쓰기는 소스의 표시 구간을, 시퀀스 시작 표시(없으면 재생 헤드)에 소스 패치한
//!   트랙으로 놓는다.
//! - 두 모니터 가운데 하나만 재생한다.

use std::sync::Arc;

use eframe::egui::{self, TextureHandle, TextureOptions};
use katarina_core::{
    AssetId, ClipId, EditCommand, FrameRate, Marks, MediaAsset, MediaKind, RenderPlan, SeqFrame, Tick,
};
use katarina_i18n::t;
use katarina_media::{Player, Snapshot, VideoFrame};

use super::{AssetDrag, KatarinaApp, MessageKind};
use crate::dock::Panel;
use crate::menu::Command;
use crate::monitor::{DisplayMode, MonitorKind};
use crate::timeline::Dropping;

/// 소스 모니터에 연 원본.
pub(super) struct SourceMonitor {
    pub asset: AssetId,
    pub player: Option<Player>,
    pub snapshot: Option<Snapshot>,
    pub texture: Option<TextureHandle>,
    shown: Option<Arc<VideoFrame>>,
    /// 원본을 세는 프레임 격자와 길이.
    pub rate: FrameRate,
    pub total: i64,
    /// 화면 크기(원본의 보이는 크기).
    pub picture: Option<(u32, u32)>,
    /// 읽고 있는 파일 항목(시퀀스면 `None`). 하위 클립 구간이나 푸티지 해석이 바뀌면 다시 읽는다.
    read: Option<MediaAsset>,
}

impl SourceMonitor {
    pub fn position(&self) -> i64 {
        self.snapshot.as_ref().map_or(0, |s| s.position.0)
    }

    pub fn playing(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| s.playing)
    }
}

/// 프레임을 `mode`(보기 ▸ 표시 모드)로 텍스처에 올린다. 같은 프레임을 같은 모드로 올렸으면 그대로 둔다.
pub(super) fn show_frame(
    ctx: &egui::Context,
    name: &str,
    frame: Option<&Arc<VideoFrame>>,
    mode: DisplayMode,
    texture: &mut Option<TextureHandle>,
    shown: &mut Option<Arc<VideoFrame>>,
) {
    let mode_id = egui::Id::unique(("display mode", name));
    let same_mode = ctx.data(|d| d.get_temp::<DisplayMode>(mode_id)) == Some(mode);
    match frame {
        None => {
            *texture = None;
            *shown = None;
        }
        Some(frame) if same_mode && shown.as_ref().is_some_and(|s| Arc::ptr_eq(s, frame)) => {}
        Some(frame) => {
            ctx.data_mut(|d| d.insert_temp(mode_id, mode));
            // 알파가 항상 255라 미리 곱한 값과 같다. 변환 없이 그대로 올린다.
            let size = [frame.width as usize, frame.height as usize];
            let image = match mode {
                DisplayMode::Composite | DisplayMode::Comparison => {
                    egui::ColorImage::from_rgba_premultiplied(size, &frame.rgba)
                }
                _ => egui::ColorImage::from_rgba_premultiplied(size, &mode.apply(&frame.rgba)),
            };
            match texture {
                Some(texture) => texture.set(image, TextureOptions::LINEAR),
                None => *texture = Some(ctx.load_texture(name, image, TextureOptions::LINEAR)),
            }
            *shown = Some(frame.clone());
        }
    }
}

impl KatarinaApp {
    /// 원본을 소스 모니터에 열고 `at`(원본 프레임 격자) 프레임을 보여 준다.
    pub(super) fn open_source(&mut self, asset: AssetId, at: i64) {
        let Some(found) = self
            .project
            .asset(asset)
            .cloned()
            .filter(|a| a.info.kind != MediaKind::Graphic)
        else {
            return;
        };
        let fallback = self
            .project
            .sequence()
            .map_or(FrameRate::new(30, 1).expect("valid"), |s| s.frame_rate());
        // 시퀀스는 그 시퀀스를 그린 것이 원본이다(빈 시퀀스는 보일 것이 없다).
        let plan = match found.info.kind {
            MediaKind::Sequence => match self.project.sequence_plan(asset) {
                Ok(plan) => plan,
                Err(_) => return,
            },
            _ => RenderPlan::source(&found, fallback),
        };
        let (rate, total) = (plan.output.frame_rate, plan.total_frames);
        let player = self.tools.as_ref().ok().map(|tools| {
            let ctx = self.ctx.clone();
            let player = Player::new(tools.clone(), self.services.audio.clone(), move || {
                ctx.request_repaint()
            });
            super::set_resolutions(&player, &self.source_view);
            player.set_proxies(self.prefs.proxies);
            player
        });
        if let Some(player) = &player {
            player.set_plan(Some(Arc::new(plan)), SeqFrame(at.clamp(0, total - 1)));
        }
        self.source = Some(SourceMonitor {
            asset,
            player,
            snapshot: None,
            texture: None,
            shown: None,
            rate,
            total,
            picture: found.info.video.as_ref().map(|v| (v.width, v.height)),
            read: (found.info.kind != MediaKind::Sequence).then_some(found),
        });
        self.source_view.reset_range();
        self.layout.show_panel(Panel::Source);
    }

    /// 소스 모니터에 연 시퀀스를 편집에 맞춰 다시 그린다. 그 시퀀스가 없어졌거나 비었으면 닫는다. 파일 항목은
    /// 하위 클립 구간이나 푸티지 해석이 바뀌었을 때 파일의 같은 자리에 서서 다시 읽는다.
    pub(super) fn sync_source_sequence(&mut self) {
        let Some(asset) = self.source.as_ref().map(|s| s.asset) else {
            return;
        };
        let Some(found) = self.project.asset(asset).cloned() else {
            self.source = None;
            return;
        };
        if found.info.kind != MediaKind::Sequence {
            let fallback = self
                .project
                .sequence()
                .map_or(FrameRate::new(30, 1).expect("valid"), |s| s.frame_rate());
            let source = self.source.as_mut().expect("checked above");
            let Some(read) = source.read.as_ref().filter(|read| **read != found) else {
                return;
            };
            let at = Tick(source.rate.frame_to_tick(source.position()).0 + read.source_offset().0);
            let plan = RenderPlan::source(&found, fallback);
            let (rate, total) = (plan.output.frame_rate, plan.total_frames);
            let frame = rate
                .tick_to_frame(Tick(at.0 - found.source_offset().0))
                .clamp(0, total - 1);
            if let Some(player) = &source.player {
                player.set_plan(Some(Arc::new(plan)), SeqFrame(frame));
            }
            (source.rate, source.total, source.read) = (rate, total, Some(found));
            return;
        }
        match self.project.sequence_plan(asset) {
            Ok(plan) => {
                let source = self.source.as_mut().expect("checked above");
                source.total = plan.total_frames;
                if let Some(player) = &source.player {
                    let at = player.poll().position;
                    player.set_plan(Some(Arc::new(plan)), at);
                }
            }
            Err(_) => self.source = None,
        }
    }

    /// 타임라인 클립을 소스 모니터에 연다. 재생 헤드가 클립 위에 있으면 그 프레임, 아니면 클립의
    /// 첫 프레임에 선다.
    pub(super) fn open_clip_in_source(&mut self, clip: ClipId) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let Some((_, clip)) = sequence.clip(clip) else { return };
        // 그래픽 클립은 읽을 원본 파일이 없다.
        if clip.graphic.is_some() {
            return;
        }
        let Some(asset) = self.project.asset(clip.asset) else {
            return;
        };
        let rate = sequence.frame_rate();
        let playhead = self.project.playhead();
        let source = if clip.contains(playhead) {
            clip.source_at(playhead, rate)
        } else {
            clip.source_in
        };
        let grid = asset.info.monitor_rate(rate);
        // 하위 클립의 소스 모니터는 그 시작부터 센다.
        let (id, at) = (asset.id, grid.tick_to_frame(Tick(source.0 - asset.source_offset().0)));
        self.open_source(id, at);
    }

    /// 다 된 소스 프레임을 받아 둔다.
    pub(super) fn pump_source(&mut self) {
        let Some(source) = self.source.as_mut() else { return };
        source.snapshot = source.player.as_ref().map(Player::poll);
        let frame = source.snapshot.as_ref().and_then(|s| s.frame.as_ref());
        let mode = self.source_view.display();
        show_frame(&self.ctx, "source", frame, mode, &mut source.texture, &mut source.shown);
        if source.playing() {
            self.ctx.request_repaint();
        }
    }

    /// 명령을 소스 모니터에 쓸지: 소스 패널에 포커스가 있고 연 원본이 있을 때.
    pub(super) fn source_focused(&self) -> bool {
        self.source.is_some() && self.layout.focused() == Some(Panel::Source)
    }

    /// 소스 모니터의 표시(소스 프레임 격자).
    pub(super) fn source_frame_marks(&self) -> Marks<i64> {
        let Some(source) = &self.source else {
            return Marks::default();
        };
        let marks = self.project.source_marks(source.asset);
        Marks {
            mark_in: marks.mark_in.map(|t| source.rate.tick_to_frame(t)),
            mark_out: marks.mark_out.map(|t| source.rate.tick_to_frame(t)),
        }
    }

    pub(super) fn set_source_marks(&mut self, marks: Marks<i64>) {
        let Some(source) = &self.source else { return };
        let rate = source.rate;
        let marks = Marks {
            mark_in: marks.mark_in.map(|f| rate.frame_to_tick(f)),
            mark_out: marks.mark_out.map(|f| rate.frame_to_tick(f)),
        };
        let asset = source.asset;
        if self.project.source_marks(asset) != marks {
            self.edit(EditCommand::SourceMarks { asset, marks });
        }
    }

    pub(super) fn set_sequence_marks(&mut self, marks: Marks<i64>) {
        let marks = Marks {
            mark_in: marks.mark_in.map(SeqFrame),
            mark_out: marks.mark_out.map(SeqFrame),
        };
        if self.project.sequence().is_some() && self.project.sequence_marks() != marks {
            self.edit(EditCommand::SequenceMarks(marks));
        }
    }

    fn sequence_frame_marks(&self) -> Marks<i64> {
        let marks = self.project.sequence_marks();
        Marks {
            mark_in: marks.mark_in.map(|f| f.0),
            mark_out: marks.mark_out.map(|f| f.0),
        }
    }

    /// 재생·이동·표시 명령을 `kind` 모니터에 쓴다. 처리했으면 `true`.
    pub(super) fn run_on(&mut self, kind: MonitorKind, command: Command) -> bool {
        match kind {
            MonitorKind::Source => self.run_on_source(command),
            MonitorKind::Program => self.run_on_program(command),
        }
    }

    fn run_on_source(&mut self, command: Command) -> bool {
        let Some(source) = &self.source else { return false };
        let (position, total, playing) = (source.position(), source.total, source.playing());
        let last = total - 1;
        let marks = self.source_frame_marks();
        match command {
            Command::PlayStop => {
                if playing {
                    self.pause_source();
                } else {
                    self.pause();
                    if let Some(player) = self.source.as_ref().and_then(|s| s.player.as_ref()) {
                        player.play();
                    }
                }
            }
            Command::ShuttleForward
            | Command::ShuttleReverse
            | Command::ShuttleStop
            | Command::SlowForward
            | Command::SlowReverse => self.shuttle(MonitorKind::Source, command),
            Command::StepBack => self.seek_source(position - 1),
            Command::StepForward => self.seek_source(position + 1),
            Command::StepBack5 => self.seek_source(position - self.step_many()),
            Command::StepForward5 => self.seek_source(position + self.step_many()),
            Command::GoToStart => self.seek_source(0),
            Command::GoToEnd => self.seek_source(last),
            Command::GoToIn => self.seek_source(marks.mark_in.unwrap_or(0)),
            Command::GoToOut => self.seek_source(marks.mark_out.unwrap_or(last)),
            Command::MarkIn => self.set_source_marks(Marks {
                mark_in: Some(position),
                ..marks
            }),
            Command::MarkOut => self.set_source_marks(Marks {
                mark_out: Some(position),
                ..marks
            }),
            Command::ClearIn => self.set_source_marks(Marks { mark_in: None, ..marks }),
            Command::ClearOut => self.set_source_marks(Marks {
                mark_out: None,
                ..marks
            }),
            Command::ClearInOut => self.set_source_marks(Marks::default()),
            Command::MarkSplit(side) => {
                let asset = self.source.as_ref().map(|s| s.asset);
                let rate = self.source.as_ref().map(|s| s.rate);
                if let (Some(asset), Some(rate)) = (asset, rate) {
                    let mut split = self.project.source_split(asset);
                    *side.of(&mut split) = Some(rate.frame_to_tick(position));
                    self.edit(EditCommand::SourceSplit { asset, split });
                }
            }
            Command::GoToSplit(side) => {
                let split = self
                    .source
                    .as_ref()
                    .map(|s| (self.project.source_split(s.asset), s.rate));
                if let Some((split, rate)) = split {
                    let split = katarina_core::SplitMarks {
                        video_in: split.video_in.map(|t| rate.tick_to_frame(t)),
                        video_out: split.video_out.map(|t| rate.tick_to_frame(t)),
                        audio_in: split.audio_in.map(|t| rate.tick_to_frame(t)),
                        audio_out: split.audio_out.map(|t| rate.tick_to_frame(t)),
                    };
                    if let Some(frame) = side.get(split, marks) {
                        self.seek_source(frame);
                    }
                }
            }
            Command::Insert => self.place_source(true),
            Command::Overwrite => self.place_source(false),
            Command::ExportFrame => self.open_frame_export(MonitorKind::Source),
            // 소스 모니터의 마커 추가 단추는 포커스와 상관없이 소스 마커를 더한다.
            Command::AddMarker => self.run_source_marker(command),
            _ => return false,
        }
        true
    }

    fn run_on_program(&mut self, command: Command) -> bool {
        let Some(sequence) = self.project.sequence() else {
            return false;
        };
        let (position, end) = (self.project.playhead().0, sequence.duration());
        let marks = self.sequence_frame_marks();
        match command {
            // 보이스오버를 녹음하는 중이면 재생을 멈추며 녹음을 끝낸다(시퀀스 끝 뒤에서 재생 없이 녹음할 때도).
            Command::PlayStop if self.voice_over_track().is_some() => self.toggle_voice_over(None),
            Command::PlayStop => {
                self.pause_source();
                if let Some(player) = &self.player {
                    if self.playing() { player.pause() } else { player.play() }
                }
            }
            Command::ShuttleForward
            | Command::ShuttleReverse
            | Command::ShuttleStop
            | Command::SlowForward
            | Command::SlowReverse => self.shuttle(MonitorKind::Program, command),
            Command::StepBack => self.seek(SeqFrame(position - 1)),
            Command::StepForward => self.seek(SeqFrame(position + 1)),
            Command::StepBack5 => self.seek(SeqFrame(position - self.step_many())),
            Command::StepForward5 => self.seek(SeqFrame(position + self.step_many())),
            Command::GoToStart => self.seek(SeqFrame(0)),
            Command::GoToEnd => self.seek(SeqFrame(end)),
            Command::GoToIn => self.seek(SeqFrame(marks.mark_in.unwrap_or(0))),
            Command::GoToOut => self.seek(SeqFrame(marks.mark_out.unwrap_or(end))),
            // 시작 표시가 끝 표시보다 뒤로 가면 끝 표시를 지운다(끝 표시도 마찬가지).
            Command::MarkIn => self.set_sequence_marks(Marks {
                mark_in: Some(position),
                mark_out: marks.mark_out.filter(|o| *o >= position),
            }),
            Command::MarkOut => self.set_sequence_marks(Marks {
                mark_in: marks.mark_in.filter(|i| *i <= position),
                mark_out: Some(position.min(end - 1).max(0)),
            }),
            Command::ClearIn => self.set_sequence_marks(Marks { mark_in: None, ..marks }),
            Command::ClearOut => self.set_sequence_marks(Marks {
                mark_out: None,
                ..marks
            }),
            Command::ClearInOut => self.set_sequence_marks(Marks::default()),
            Command::MarkSplit(side) => {
                let mut split = sequence.split_marks();
                *side.of(&mut split) = Some(SeqFrame(position));
                self.edit(EditCommand::SequenceSplit(split));
            }
            Command::GoToSplit(side) => {
                let marks = sequence.marks();
                if let Some(at) = side.get(sequence.split_marks(), marks) {
                    self.seek(at);
                }
            }
            Command::MarkClip => self.mark_clip(),
            Command::ExportFrame => self.open_frame_export(MonitorKind::Program),
            Command::AddMarker => self.edit(EditCommand::AddMarker { at: SeqFrame(position) }),
            Command::Lift | Command::Extract => {
                if marks.is_empty() {
                    self.say(MessageKind::Error, t!("시작 표시나 끝 표시를 먼저 찍으세요."));
                } else {
                    let (start, end) = sequence.marked_range();
                    self.edit(if command == Command::Lift {
                        EditCommand::Lift { start, end }
                    } else {
                        EditCommand::Extract { start, end }
                    });
                }
            }
            _ => return false,
        }
        true
    }

    /// J·K·L 셔틀: 같은 방향을 다시 누르면 2배씩 빨라진다(8배까지). 다른 모니터는 멈춘다.
    fn shuttle(&mut self, kind: MonitorKind, command: Command) {
        match kind {
            MonitorKind::Source => self.pause(),
            MonitorKind::Program => self.pause_source(),
        }
        let (player, snapshot) = match kind {
            MonitorKind::Source => {
                let Some(source) = self.source.as_ref() else { return };
                (source.player.as_ref(), source.snapshot.as_ref())
            }
            MonitorKind::Program => (self.player.as_ref(), self.snapshot.as_ref()),
        };
        let Some(player) = player else { return };
        let (playing, speed) = snapshot.map_or((false, 1.0), |s| (s.playing, s.speed));
        match command {
            Command::ShuttleStop => player.pause(),
            Command::ShuttleForward => player.play_at(if playing && speed > 0.0 {
                (speed * 2.0).min(8.0)
            } else {
                1.0
            }),
            Command::ShuttleReverse => player.play_at(if playing && speed < 0.0 {
                (speed * 2.0).max(-8.0)
            } else {
                -1.0
            }),
            Command::SlowForward => player.play_at(0.25),
            Command::SlowReverse => player.play_at(-0.25),
            _ => {}
        }
    }

    /// 재생 헤드 아래의 클립(대상 트랙에서 V1부터 위로, 다음 A1부터)을 시작·끝으로 표시한다.
    fn mark_clip(&mut self) {
        let Some(sequence) = self.project.sequence() else {
            return;
        };
        let at = self.project.playhead();
        let clip = sequence
            .tracks()
            .filter(|t| t.targeted)
            .find_map(|t| t.clip_at(at))
            .map(|c| (c.start.0, c.end().0 - 1));
        match clip {
            Some((start, last)) => self.set_sequence_marks(Marks {
                mark_in: Some(start),
                mark_out: Some(last),
            }),
            None => self.say(MessageKind::Error, t!("재생 헤드 아래에 클립이 없습니다.")),
        }
    }

    /// 여러 프레임 앞/뒤로 이동의 프레임 수(설정 ▸ 재생).
    pub(super) fn step_many(&self) -> i64 {
        i64::from(self.prefs.settings.playback.step_many_frames)
    }

    pub(super) fn seek_source(&mut self, to: i64) {
        let Some(source) = &self.source else { return };
        let to = to.clamp(0, source.total - 1);
        if let Some(player) = &source.player {
            if source.playing() {
                player.pause();
            }
            player.seek(SeqFrame(to));
        }
    }

    pub(super) fn pause_source(&mut self) {
        if let Some(source) = &self.source
            && source.playing()
            && let Some(player) = &source.player
        {
            player.pause();
        }
    }

    /// 소스의 표시 구간을 시퀀스 시작 표시(없으면 재생 헤드)에 넣거나 덮어쓴다.
    fn place_source(&mut self, insert: bool) {
        let Some(asset) = self.source.as_ref().map(|s| s.asset) else {
            return;
        };
        let (Some((start, frames)), Some(sequence)) = (self.source_span(asset), self.project.sequence()) else {
            return;
        };
        let at = sequence.marks().mark_in.unwrap_or(self.project.playhead());
        if let Some((video, audio)) = self.split_ranges(asset) {
            // 분할 표시(J·L 컷): 영상과 소리가 저마다의 구간을 쓰고, 시작 표시의 차이만큼 어긋나 놓인다
            // (FilmCraft `edit_at_source`).
            let (base, rate) = (video.0.min(audio.0), sequence.frame_rate());
            let offset = |t: Tick| SeqFrame(at.0 + rate.tick_to_frame(Tick(t.0 - base.0)));
            self.edit(EditCommand::PlaceSplit {
                asset,
                source_in: video.0,
                frames: video.1,
                at: offset(video.0),
                audio_in: audio.0,
                audio_frames: audio.1,
                audio_at: offset(audio.0),
                insert,
            });
            return;
        }
        self.edit(if insert {
            EditCommand::Insert {
                asset,
                source_in: start,
                frames,
                at,
            }
        } else {
            EditCommand::Overwrite {
                asset,
                source_in: start,
                frames,
                at,
            }
        });
    }

    /// 분할 표시가 있는 원본(영상과 소리가 모두 있는)의 영상 구간과 소리 구간: (시작, 시퀀스 프레임 수). 없는
    /// 쪽은 보통 표시의 구간을 따른다(FilmCraft `split_source_ranges`). 두 구간이 같으면 `None`.
    fn split_ranges(&self, asset: AssetId) -> Option<((Tick, i64), (Tick, i64))> {
        let split = self.project.source_split(asset);
        let found = self.project.asset(asset)?;
        let info = &found.info;
        if split.is_empty() || info.video.is_none() || info.audio.is_none() {
            return None;
        }
        let sequence = self.project.sequence()?;
        let rate = info.monitor_rate(sequence.frame_rate());
        let marks = self.project.source_marks(asset);
        let end = |o: Option<Tick>| {
            o.map_or(rate.frame_to_tick(found.placement_frames(rate).max(1)), |o| {
                rate.frame_to_tick(rate.tick_to_frame(o) + 1)
            })
        };
        // 표시는 소스 모니터의 시각(하위 클립이면 그 시작부터)이다. 놓을 구간은 파일 시각이다.
        let offset = found.source_offset();
        let range = |i: Option<Tick>, o: Option<Tick>| {
            let a = i.or(marks.mark_in).unwrap_or(Tick(0));
            let b = end(o.or(marks.mark_out));
            (
                Tick(a.0 + offset.0),
                sequence.frame_rate().tick_to_frame(Tick(b.0 - a.0)).max(1),
            )
        };
        let video = range(split.video_in, split.video_out);
        let audio = range(split.audio_in, split.audio_out);
        (video != audio).then_some((video, audio))
    }

    /// 원본을 시퀀스에 놓을 구간: 소스 표시(없으면 원본 전체)의 시작과 시퀀스 프레임 수.
    /// 프레임 격자는 소스 모니터와 같다.
    pub(super) fn source_span(&self, asset: AssetId) -> Option<(Tick, i64)> {
        let sequence = self.project.sequence()?;
        let found = self.project.asset(asset)?;
        let rate = found.info.monitor_rate(sequence.frame_rate());
        let total = found.placement_frames(rate).max(1);
        let marks = self.project.source_marks(asset);
        let start = marks.mark_in.unwrap_or(Tick(0));
        let end = marks.mark_out.map_or(rate.frame_to_tick(total), |o| {
            rate.frame_to_tick(rate.tick_to_frame(o) + 1)
        });
        // 표시는 소스 모니터의 시각(하위 클립이면 그 시작부터)이다. 놓을 구간은 파일 시각이다.
        Some((
            Tick(start.0 + found.source_offset().0),
            sequence.frame_rate().tick_to_frame(Tick(end.0 - start.0)).max(1),
        ))
    }

    /// 타임라인으로 끄는 원본이 놓일 구간과 놓을 것.
    pub(super) fn dropping(&self, drag: AssetDrag) -> Option<Dropping> {
        let (source_in, mut frames) = self.source_span(drag.asset)?;
        let info = &self.project.asset(drag.asset)?.info;
        let (mut video, mut audio) = (info.video.is_some(), info.audio.is_some());
        // 고른 것 가운데 하나를 끌면 모두를 이어 놓는다: 놓일 구간은 그 합이고, 어느 하나에라도 있는 것(영상·소리)을
        // 놓는다.
        for other in self.dragged_items(drag) {
            let (Some((_, length)), Some(asset)) = (self.source_span(other), self.project.asset(other)) else {
                continue;
            };
            if other != drag.asset {
                frames += length;
                video |= asset.info.video.is_some();
                audio |= asset.info.audio.is_some();
            }
        }
        Some(Dropping {
            asset: drag.asset,
            source_in,
            frames,
            video: drag.video && video,
            audio: drag.audio && audio,
            strict: drag.from_source,
        })
    }
}
