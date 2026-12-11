//! 보기 ▸ 표시 모드 ▸ 비교 보기와 비교 기준 설정(FilmCraft `crates/ui-egui/src/panels/monitor.rs`,
//! `crates/ui-egui/src/panels/monitor_view.rs`의 `compare_bar`·`compare.setReference`, MIT/Apache-2.0).
//!
//! ```text
//!  ┌──── 기준 프레임 ────┐┌──── 지금 프레임 ────┐
//!  │                    ││                    │
//!  └────────────────────┘└────────────────────┘
//!   기준  00:00:01:12                  [◀][▶][설정]
//! ```
//!
//! 기준 프레임은 재생하지 않는 따로 된 재생기가 프로그램 모니터와 같은 시퀀스(편집을 따라간다)에서 읽는다(멀티
//! 카메라 격자와 같다). 기준은 처음 비교 보기를 켤 때의 재생 헤드이고, 막대의 단추나 비교 기준 설정으로 옮긴다.

use std::sync::Arc;

use eframe::egui::TextureHandle;
use katarina_core::{RenderPlan, SeqFrame};
use katarina_media::{AudioBackend, Player, VideoFrame};

use super::{KatarinaApp, source};
use crate::monitor::{DisplayMode, Reference};

/// 기준 프레임을 읽는 재생기와 그 화면.
pub(super) struct Comparison {
    player: Player,
    frame: i64,
    texture: Option<TextureHandle>,
    shown: Option<Arc<VideoFrame>>,
}

impl Comparison {
    pub(super) fn player(&self) -> &Player {
        &self.player
    }
}

impl KatarinaApp {
    /// 프로그램 모니터가 비교 보기인지(멀티 카메라 보기가 아니고 시퀀스가 있을 때).
    fn comparing(&self) -> bool {
        self.program_view.display() == DisplayMode::Comparison
            && self.cameras.is_none()
            && self.project.sequence().is_some()
    }

    /// 보기 ▸ 표시 모드 ▸ 비교 보기: 어느 모니터를 보든 프로그램 모니터가 비교 보기가 된다(멀티 카메라 보기는
    /// 닫는다). 기준이 없으면 재생 헤드다.
    pub(super) fn show_comparison(&mut self) {
        if self.cameras.is_some() {
            self.toggle_camera_view();
        }
        self.program_view.set_display(DisplayMode::Comparison);
        if self.compare_ref.is_none() {
            self.compare_ref = Some(self.project.playhead().0);
        }
    }

    /// 비교 기준 설정(재생 헤드)과 기준 막대의 단추.
    pub(super) fn set_comparison_reference(&mut self, frame: i64) {
        self.compare_ref = Some(frame.max(0));
    }

    /// 편집 결과를 기준 프레임의 재생기에도 알린다.
    pub(super) fn sync_comparison(&self, plan: Option<Arc<RenderPlan>>) {
        if let Some(comparison) = &self.comparison {
            comparison.player.set_plan(plan, SeqFrame(comparison.frame));
        }
    }

    /// 프레임마다: 비교 보기면 기준 프레임을 읽어 화면에 올리고, 아니면 재생기를 닫는다.
    pub(super) fn pump_comparison(&mut self) {
        if !self.comparing() {
            self.comparison = None;
            return;
        }
        let last = (self.project.duration() - 1).max(0);
        let frame = self.compare_ref.unwrap_or(self.project.playhead().0).clamp(0, last);
        if self.comparison.is_none() {
            let Ok(tools) = self.tools.as_ref() else { return };
            let ctx = self.ctx.clone();
            // 재생하지 않고 프레임만 보인다: 오디오 장치를 열지 않는다.
            let player = Player::new(tools.clone(), AudioBackend::Disabled, move || ctx.request_repaint());
            player.set_proxies(self.prefs.proxies);
            player.set_plan(self.program_plan(), SeqFrame(frame));
            self.comparison = Some(Comparison {
                player,
                frame,
                texture: None,
                shown: None,
            });
        }
        let Some(comparison) = self.comparison.as_mut() else {
            return;
        };
        if comparison.frame != frame {
            comparison.player.seek(SeqFrame(frame));
            comparison.frame = frame;
        }
        let snapshot = comparison.player.poll();
        source::show_frame(
            &self.ctx,
            "comparison",
            snapshot.frame.as_ref(),
            DisplayMode::Composite,
            &mut comparison.texture,
            &mut comparison.shown,
        );
    }

    /// 비교 보기의 왼쪽에 보이는 기준 프레임(시퀀스 프레임, 아직 읽는 중이거나 비교 보기가 아니면 `None`).
    pub fn comparison_frame(&self) -> Option<i64> {
        let comparison = self.comparison.as_ref()?;
        comparison.texture.as_ref()?;
        comparison.shown.as_ref().map(|f| f.seq_frame.0)
    }

    /// 프로그램 모니터에 그릴 기준 프레임.
    pub(super) fn comparison_input(&self) -> Option<Reference<'_>> {
        let comparison = self.comparison.as_ref()?;
        Some(Reference {
            texture: comparison.texture.as_ref(),
            frame: comparison.frame,
        })
    }
}
