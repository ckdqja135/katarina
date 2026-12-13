//! 프리셋 미리보기: 프리셋 패널에서 칸을 한 번 누르면 고른 영상 클립(없으면 기본 예시 영상)에 그 프리셋을 임시로
//! 건 모습을 프로그램 모니터에서 되풀이 재생한다. 적용하지는 않는다(적용은 두 번 누르거나 끌어 놓는다).
//!
//! ```text
//!  프로그램 모니터
//!  ┌───────────────────────────────┐
//!  │ 프리셋 미리보기: 흐림 인       │
//!  │   Esc나 다시 눌러 끝내기       │
//!  │      (클립 + 흐림 인, 되풀이)   │
//!  └───────────────────────────────┘
//! ```
//!
//! 프리셋이 움직이는 구간과 그 앞뒤 0.5초(적어도 2초)를 소리 없이 되풀이한다. 같은 칸을 다시 누르거나, Esc를
//! 누르거나, 프로그램 모니터를 만지거나, 재생하거나, 편집하거나 다른 클립을 고르거나, 프리셋 패널이 안 보이면
//! 끝나고 프로그램 모니터는 시퀀스로 돌아간다.

use std::sync::Arc;

use eframe::egui::{self, Color32, Rect, TextureHandle, pos2, vec2};
use katarina_core::{ClipId, EffectPreset, SeqFrame};
use katarina_i18n::{t, tf};
use katarina_media::{AudioBackend, Player, VideoFrame};

use super::preset_previews::{preset_key, selected_video_clip};
use super::{KatarinaApp, set_resolutions, source};
use crate::monitor::DisplayMode;
use crate::theme;

/// 움직이는 구간 앞뒤로 더 보이는 시간과 가장 짧은 되풀이 길이(초).
const PAD: f64 = 0.5;
const MIN_LENGTH: f64 = 2.0;

/// 재생 중인 프리셋 미리보기.
pub(super) struct PresetPlay {
    key: String,
    name: String,
    player: Player,
    /// 그림 크기(픽셀).
    size: (u32, u32),
    /// 시작할 때 고른 영상 클립과 프로젝트 번호: 바뀌면 끝낸다.
    target: Option<(ClipId, u64)>,
    texture: Option<TextureHandle>,
    shown: Option<Arc<VideoFrame>>,
}

impl KatarinaApp {
    /// 프리셋 칸을 한 번 눌렀다: 그 프리셋의 미리보기를 시작한다. 이미 그것을 보고 있으면 끝낸다.
    pub(super) fn toggle_preset_play(&mut self, preset: &EffectPreset) {
        let key = preset_key(preset);
        if self.preset_play.take().is_some_and(|p| p.key == key) {
            return;
        }
        let Ok(tools) = self.tools.clone() else { return };
        let Some(preview) = self.presets_panel.previews.preview_now(&self.project, &tools, preset) else {
            return;
        };
        let plan = &preview.plan;
        let fps = plan.output.frame_rate.as_f64();
        let total = plan.total_frames;
        let (pad, shortest) = ((fps * PAD).round() as i64, (fps * MIN_LENGTH).round() as i64);
        let (a, b) = (preview.span.0.0, preview.span.1.0);
        let (mut start, mut end) = ((a - pad).max(0), (b + pad + 1).min(total));
        if end - start < shortest {
            start = ((a + b) / 2 - shortest / 2).clamp(0, (total - shortest).max(0));
            end = (start + shortest).min(total);
        }
        let part = plan.slice(SeqFrame(start), SeqFrame(end));
        let size = (part.output.width, part.output.height);
        self.pause();
        let ctx = self.ctx.clone();
        let player = Player::new(tools, AudioBackend::Disabled, move || ctx.request_repaint());
        set_resolutions(&player, &self.program_view);
        player.set_proxies(self.prefs.proxies);
        player.set_plan(Some(Arc::new(part)), SeqFrame(0));
        player.play();
        self.preset_play = Some(PresetPlay {
            key,
            name: super::effects_panel::shown(preset, &preset.name).to_string(),
            player,
            size,
            target: selected_video_clip(&self.project).map(|c| (c, self.project.revision())),
            texture: None,
            shown: None,
        });
    }

    /// 프레임마다: 끝낼 때가 아니면 미리보기를 되풀이하고 그 장을 화면에 올린다.
    pub(super) fn pump_preset_play(&mut self) {
        let Some(play) = &self.preset_play else { return };
        let target = selected_video_clip(&self.project).map(|c| (c, self.project.revision()));
        let pass = self.ctx.cumulative_pass_nr();
        let done = self.playing()
            || target != play.target
            || pass > self.presets_panel.seen + 1
            || self.ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if done {
            self.preset_play = None;
            return;
        }
        let Some(play) = self.preset_play.as_mut() else { return };
        let snapshot = play.player.poll();
        if snapshot.error.is_some() {
            self.preset_play = None;
            return;
        }
        // 끝에 닿으면 처음부터 다시.
        if !snapshot.playing {
            play.player.play();
        }
        source::show_frame(
            &self.ctx,
            "preset preview",
            snapshot.frame.as_ref(),
            DisplayMode::Composite,
            &mut play.texture,
            &mut play.shown,
        );
        self.ctx.request_repaint();
    }

    /// 프리셋 미리보기의 화면과 그림 크기(보고 있지 않으면 `None`).
    pub(super) fn preset_play_picture(&self) -> Option<(Option<&TextureHandle>, (u32, u32))> {
        self.preset_play.as_ref().map(|p| (p.texture.as_ref(), p.size))
    }

    /// 미리보는 프리셋의 열쇠([`preset_key`]).
    pub(super) fn preset_play_key(&self) -> Option<&str> {
        self.preset_play.as_ref().map(|p| p.key.as_str())
    }

    /// 미리보는 프리셋의 이름(보고 있지 않으면 `None`).
    pub fn preset_preview_name(&self) -> Option<&str> {
        self.preset_play.as_ref().map(|p| p.name.as_str())
    }

    /// 미리보기가 화면에 올린 장(되풀이하는 구간의 프레임, 아직 없으면 `None`).
    pub fn preset_preview_frame(&self) -> Option<i64> {
        self.preset_play.as_ref()?.shown.as_ref().map(|f| f.seq_frame.0)
    }
}

/// 프로그램 모니터의 그림(`picture`) 왼쪽 위에 미리보는 프리셋을 알린다.
pub(super) fn label(ui: &egui::Ui, picture: Rect, name: &str) {
    let painter = ui.painter().with_clip_rect(picture);
    let title = tf!("프리셋 미리보기: {name}", name = name);
    let hint = t!("Esc나 다시 눌러 끝내기");
    let galleys = [
        painter.layout_no_wrap(title, theme::ui(12.0), Color32::WHITE),
        painter.layout_no_wrap(hint.to_string(), theme::ui(10.5), Color32::from_white_alpha(190)),
    ];
    let width = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
    let height: f32 = galleys.iter().map(|g| g.size().y).sum::<f32>() + 2.0;
    let back = Rect::from_min_size(picture.min + vec2(8.0, 8.0), vec2(width + 16.0, height + 10.0));
    painter.rect_filled(back, 4.0, Color32::from_black_alpha(170));
    let mut y = back.top() + 5.0;
    for galley in galleys {
        let h = galley.size().y + 2.0;
        painter.galley(pos2(back.left() + 8.0, y), galley, Color32::WHITE);
        y += h;
    }
}
