//! 오디오 미터: 재생 중 장치로 나가는 소리의 좌우 레벨(dB, 최고점 표시)과 음량(BS.1770).
//!
//! 모양과 움직임은 FilmCraft(`crates/ui-egui/src/panels/meters.rs`, `widgets.rs`의 `meter_bar`,
//! `panels/mixer.rs`의 `poll_meters`)와 같다.
//!
//! - 막대는 −60~0dB이고 −12dB까지 초록(아래에서 위로 밝아짐), −3dB까지 노랑, 그 위는 빨강이다.
//! - 막대는 새 레벨로 짧게(시간 상수 [`ATTACK`]) 따라 오르고, 초당 20dB 내려온다. 최고점 표시는 바로 오르고 초당
//!   6dB 내려온다. 멈추면 빨리 내린다. FilmCraft는 막대도 바로 오르지만, 화면마다 튀어 보여 부드럽게 했다.
//! - 오른쪽에 0~−57dB 눈금, 막대 아래에 "S"와 "dB", 패널이 충분히 길면 맨 아래에 M·S·I·TP 수치.

use eframe::egui::{Align2, Color32, FontId, Painter, Rect, Stroke, Ui, Vec2, pos2, vec2};
use katarina_media::Player;
use katarina_media::loudness::Loudness;

use crate::theme;

const FLOOR: f32 = -90.0;
/// 막대가 더 큰 소리로 오르는 시간 상수(초): 이만큼 지나면 차이의 63 %를 따라간다.
const ATTACK: f32 = 0.03;
const SCALE_FONT: f32 = 8.5;
const READOUT_FONT: f32 = 9.5;

/// 미터의 상태.
pub struct AudioMeters {
    /// 채널마다 (레벨, 최고점) dB.
    levels: [[f32; 2]; 2],
    loudness: Option<(Loudness, u32)>,
    scratch: Vec<f32>,
    was_playing: bool,
}

impl Default for AudioMeters {
    fn default() -> Self {
        Self {
            levels: [[FLOOR; 2]; 2],
            loudness: None,
            scratch: Vec::new(),
            was_playing: false,
        }
    }
}

impl AudioMeters {
    /// 재생 중 나간 소리를 반영하고 시간에 따라 내린다. 계속 다시 그려야 하면 `true`.
    pub fn update(&mut self, players: &[&Player], playing: bool, dt: f32) -> bool {
        // 재생을 새로 시작하면 음량을 처음부터 잰다.
        if playing && !self.was_playing {
            self.loudness = None;
        }
        self.was_playing = playing;
        let (level_fall, peak_fall) = if playing { (20.0, 6.0) } else { (360.0, 360.0) };
        let dt = dt.min(0.1);
        for m in &mut self.levels {
            m[0] = (m[0] - level_fall * dt).max(FLOOR);
            m[1] = (m[1] - peak_fall * dt).max(FLOOR);
        }
        self.scratch.clear();
        let mut rate = None;
        for player in players {
            rate = player.drain_meter(&mut self.scratch).or(rate);
        }
        if let Some(rate) = rate.filter(|_| !self.scratch.is_empty()) {
            for (ch, m) in self.levels.iter_mut().enumerate() {
                let peak = self
                    .scratch
                    .iter()
                    .skip(ch)
                    .step_by(2)
                    .fold(0f32, |p, x| p.max(x.abs()));
                let db = 20.0 * peak.max(1e-6).log10();
                m[0] = rise(m[0], db, dt);
                m[1] = m[1].max(db);
            }
            if self.loudness.as_ref().is_none_or(|(_, r)| *r != rate) {
                self.loudness = Some((Loudness::new(rate), rate));
            }
            if let Some((meter, _)) = self.loudness.as_mut() {
                meter.push(&self.scratch);
            }
        }
        playing || self.levels.iter().flatten().any(|db| *db > FLOOR)
    }

    /// 채널마다 (레벨, 최고점) dB.
    pub fn levels(&self) -> [[f32; 2]; 2] {
        self.levels
    }

    /// (순간, 단기, 통합, 트루 피크). 잰 것이 없으면 모두 −∞.
    pub fn loudness(&self) -> [f64; 4] {
        self.loudness.as_ref().map_or([f64::NEG_INFINITY; 4], |(m, _)| {
            [m.momentary(), m.short_term(), m.integrated(), m.true_peak_dbtp()]
        })
    }

    pub fn show(&self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter().clone();
        let size = |text: &str, font: FontId| painter.layout_no_wrap(text.to_string(), font, theme::TEXT).size();
        let parts = parts(rect, &size);
        if let Some((readout, units)) = parts.readout {
            self.readout(&painter, readout, units);
        }
        painter.rect_filled(
            Rect::from_min_max(
                pos2(rect.left() + 4.0, rect.top() + 4.0),
                pos2(rect.right() - 4.0, parts.area.bottom() + 4.0),
            ),
            0.0,
            theme::METER_BG,
        );
        let (w, pitch) = bar_pitch(parts.area);
        for (ch, m) in self.levels.iter().enumerate() {
            let bar = Rect::from_min_size(
                pos2(parts.area.left() + ch as f32 * pitch, parts.area.top()),
                vec2(w, parts.area.height()),
            );
            meter_bar(&painter, bar, m[0], m[1]);
        }
        for (db, r) in &parts.scale {
            painter.text(
                r.right_center(),
                Align2::RIGHT_CENTER,
                db.to_string(),
                theme::ui(SCALE_FONT),
                theme::TEXT_DIM,
            );
        }
        if let Some(r) = parts.unit {
            painter.text(
                r.right_center(),
                Align2::RIGHT_CENTER,
                "dB",
                theme::ui(SCALE_FONT),
                theme::TEXT_DIM,
            );
        }
        for r in &parts.names {
            painter.text(r.center(), Align2::CENTER_CENTER, "S", theme::ui(10.0), theme::TEXT_DIM);
        }
    }

    /// 맨 아래 수치 칸: M·S·I LUFS와 TP dBTP.
    fn readout(&self, painter: &Painter, rect: Rect, units: bool) {
        painter.rect_filled(rect, 2.0, theme::METER_READOUT_BG);
        let [m, s, i, tp] = self.loudness();
        let text = |v: f64| {
            if v.is_finite() && v > -70.0 {
                format!("{v:.1}")
            } else {
                "—".to_string()
            }
        };
        let rows = [("M", m), ("S", s), ("I", i), ("TP", tp)];
        for (k, (label, value)) in rows.into_iter().enumerate() {
            let y = rect.top() + 8.0 + k as f32 * 14.0;
            painter.text(
                pos2(rect.left() + 6.0, y),
                Align2::LEFT_CENTER,
                label,
                theme::ui(READOUT_FONT),
                theme::TEXT_DIM,
            );
            let over = label == "TP" && value > -1.0;
            let color = if over {
                Color32::from_rgb(0xe0, 0x50, 0x40)
            } else if label == "I" {
                theme::TIMECODE
            } else {
                theme::TEXT
            };
            let unit = match (units, label == "TP") {
                (false, _) => "",
                (true, true) => " dBTP",
                (true, false) => " LUFS",
            };
            painter.text(
                pos2(rect.right() - 6.0, y),
                Align2::RIGHT_CENTER,
                format!("{}{unit}", text(value)),
                theme::mono(READOUT_FONT),
                color,
            );
        }
    }
}

/// 막대 레벨 `level`이 `dt`초 동안 더 큰 레벨 `db`를 따라 오른 값(작으면 그대로).
fn rise(level: f32, db: f32, dt: f32) -> f32 {
    if db <= level {
        return level;
    }
    level + (db - level) * (1.0 - (-dt / ATTACK).exp())
}

/// 패널 안의 자리: 막대, 눈금 숫자, "dB", 막대 아래 이름, 수치 칸(단위를 붙이는지).
/// 좁아지면 수치의 단위, 수치, 눈금 순서로 빠지고, 낮아지면 눈금이 성겨지다 빠진다.
struct Parts {
    area: Rect,
    scale: Vec<(i32, Rect)>,
    unit: Option<Rect>,
    names: Vec<Rect>,
    readout: Option<(Rect, bool)>,
}

fn parts(rect: Rect, size: &dyn Fn(&str, FontId) -> Vec2) -> Parts {
    let readout = (rect.height() > 260.0)
        .then(|| {
            let room = rect.width() - 20.0;
            let label = size("TP", theme::ui(READOUT_FONT)).x;
            let fits = |value: &str| label + 6.0 + size(value, theme::mono(READOUT_FONT)).x <= room;
            if fits("-88.8 dBTP") {
                Some(true)
            } else {
                fits("-88.8").then_some(false)
            }
        })
        .flatten();
    let readout_h = if readout.is_some() { 64.0 } else { 0.0 };
    let feet = rect.height() >= 90.0;
    let top = rect.top() + 8.0;
    let bottom = (rect.bottom() - readout_h - if feet { 30.0 } else { 8.0 }).max(top);
    let h = bottom - top;
    let widest = size("-57", theme::ui(SCALE_FONT));
    let column = (widest.x + 10.0).max(26.0);
    let step = [3, 6, 12, 24]
        .into_iter()
        .find(|s| h * *s as f32 / 60.0 >= widest.y)
        .filter(|_| rect.width() - 8.0 - column >= 2.0 * 6.0 + 4.0);
    let right = if step.is_some() {
        rect.right() - column
    } else {
        rect.right() - 8.0
    };
    let area = Rect::from_min_max(pos2(rect.left() + 8.0, top), pos2(right.max(rect.left() + 8.0), bottom));
    let place =
        |text: &str, font: FontId, at: eframe::egui::Pos2, align: Align2| align.anchor_size(at, size(text, font));
    let scale: Vec<(i32, Rect)> = step
        .map(|s| {
            (0..=57 / s)
                .map(|k| {
                    let y = area.top() + h * (k * s) as f32 / 60.0;
                    let db = -(k * s);
                    (
                        db,
                        place(
                            &db.to_string(),
                            theme::ui(SCALE_FONT),
                            pos2(rect.right() - 6.0, y),
                            Align2::RIGHT_CENTER,
                        ),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let (w, pitch) = bar_pitch(area);
    let names: Vec<Rect> = (0..2)
        .map(|c| {
            place(
                "S",
                theme::ui(10.0),
                pos2(area.left() + c as f32 * pitch + w / 2.0, area.bottom() + 16.0),
                Align2::CENTER_CENTER,
            )
        })
        .collect();
    let names = if feet && names.iter().all(|r| r.width() < pitch) {
        names
    } else {
        Vec::new()
    };
    let unit = (feet && step.is_some())
        .then(|| {
            place(
                "dB",
                theme::ui(SCALE_FONT),
                pos2(rect.right() - 6.0, area.bottom() + 10.0),
                Align2::RIGHT_CENTER,
            )
        })
        .filter(|u| {
            !names
                .iter()
                .chain(scale.iter().map(|(_, r)| r))
                .any(|r| r.intersects(*u))
        });
    let readout = readout.map(|units| {
        (
            Rect::from_min_max(
                pos2(rect.left() + 4.0, rect.bottom() - readout_h),
                pos2(rect.right() - 4.0, rect.bottom() - 4.0),
            ),
            units,
        )
    });
    Parts {
        area,
        scale,
        unit,
        names,
        readout,
    }
}

/// 막대 폭과 막대 사이 거리(두 막대, 넓으면 4점 간격).
fn bar_pitch(area: Rect) -> (f32, f32) {
    let gap = if area.width() >= 2.0 * 6.0 + 4.0 { 4.0 } else { 1.0 };
    let w = ((area.width() - gap) / 2.0).max(1.0);
    (w, w + gap)
}

/// 막대 하나: 40칸으로 나눠 높이에 따라 색을 바꾸고, 최고점에 가로선을 긋는다.
fn meter_bar(painter: &Painter, rect: Rect, db: f32, peak_db: f32) {
    let norm = |d: f32| ((d + 60.0) / 60.0).clamp(0.0, 1.0);
    let h = rect.height() * norm(db);
    if h > 0.0 {
        let n = 40;
        for i in 0..n {
            let (f0, f1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            if f0 * rect.height() > h {
                break;
            }
            let y1 = rect.bottom() - f0 * rect.height();
            let y0 = rect.bottom() - (f1 * rect.height()).min(h);
            let here = -60.0 + f1 * 60.0;
            let color = if here > -3.0 {
                Color32::from_rgb(0xe3, 0x48, 0x50)
            } else if here > -12.0 {
                Color32::from_rgb(0xf0, 0xf0, 0x4f)
            } else {
                let k = f1 / 0.8;
                let lerp = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * k) as u8;
                Color32::from_rgb(lerp(0x57, 0x70), lerp(0x9f, 0xdc), lerp(0x51, 0x5d))
            };
            painter.rect_filled(
                Rect::from_min_max(pos2(rect.left(), y0), pos2(rect.right(), y1)),
                0.0,
                color,
            );
        }
    }
    let y = (rect.bottom() - rect.height() * norm(peak_db)).min(rect.bottom() - 1.0);
    let color = if peak_db > -0.5 {
        theme::DANGER
    } else {
        Color32::from_rgb(0xf0, 0xf0, 0x4f)
    };
    painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0, color));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_rise_over_a_few_frames_without_overshooting() {
        let frame = 1.0 / 60.0;
        // 한 화면에는 일부만 오른다.
        let first = rise(-60.0, -10.0, frame);
        assert!(first > -60.0 && first < -30.0, "{first}");
        // 0.1초(6화면) 안에 거의 다 오르고 넘치지 않는다.
        let mut level = -60.0;
        for _ in 0..6 {
            level = rise(level, -10.0, frame);
        }
        assert!(level > -12.0 && level <= -10.0, "{level}");
        // 더 작은 소리는 막대를 내리지 않는다(내리는 것은 초당 20dB).
        assert_eq!(rise(-10.0, -20.0, frame), -10.0);
    }
}
