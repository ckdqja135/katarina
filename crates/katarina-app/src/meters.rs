//! 오디오 미터: 재생 중 장치로 나가는 소리의 좌우 레벨(dB, 최고점 표시)과 음량(BS.1770).
//!
//! 모양과 움직임은 FilmCraft(`crates/ui-egui/src/panels/meters.rs`, `widgets.rs`의 `meter_bar`,
//! `panels/mixer.rs`의 `poll_meters`)와 같다.
//!
//! - 막대는 −60~0dB이고 −12dB까지 초록(아래에서 위로 밝아짐), −3dB까지 노랑, 그 위는 빨강이다.
//! - 막대는 새 레벨로 짧게(시간 상수 [`ATTACK`]) 따라 오르고, 초당 20dB 내려온다. 최고점 표시는 바로 오르고 초당
//!   6dB 내려온다. 멈추면 빨리 내린다. FilmCraft는 막대도 바로 오르지만, 화면마다 튀어 보여 부드럽게 했다.
//! - 오른쪽에 0~−57dB 눈금, 막대 아래에 "S"와 "dB", 패널이 충분히 길면 맨 아래에 M·S·I·TP 수치.
//! - 미터를 클릭하면 막대 모양이 차례로 바뀐다(매끄러운 막대, LED 칸, 가는 막대, 둥근 막대, FilmCraft에는 없다).
//! - 오른쪽 클릭 메뉴(막대 모양 말고는 Premiere와 같은 항목, FilmCraft에는 없다): 막대 모양, 최저점 표시, 색
//!   그라디언트, 최고점 움직임·고정, 표시 초기화, 보이는 범위(120~24dB). 고른 것은 설정 파일에 남는다
//!   ([`MeterPrefs`]).

use eframe::egui::{Align2, Color32, FontId, Id, Painter, Rect, Role, Sense, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2};
use katarina_i18n::{t, tf};
use katarina_media::Player;
use katarina_media::loudness::Loudness;

use crate::prefs::{BarStyle, MeterPrefs};
use crate::theme;

/// 막대의 바닥(dB): 가장 넓은 범위(120dB)의 맨 아래여서, 어느 범위에서든 소리가 없으면 비어 보인다.
const FLOOR: f32 = -120.0;
/// 막대가 더 큰 소리로 오르는 시간 상수(초): 이만큼 지나면 차이의 63 %를 따라간다.
const ATTACK: f32 = 0.03;
/// LED 칸의 꺼진 칸과 둥근 막대의 빈 자리 색.
const LED_OFF: Color32 = Color32::from_gray(34);
/// 최저점 표시가 막대를 따라 오르는 빠르기(초당 dB). 최고점 표시가 내려오는 빠르기와 같다.
const VALLEY_RISE: f32 = 6.0;
const SCALE_FONT: f32 = 8.5;
const READOUT_FONT: f32 = 9.5;

/// 미터의 상태.
pub struct AudioMeters {
    /// 채널마다 (레벨, 최고점) dB.
    levels: [[f32; 2]; 2],
    /// 채널마다 최저점(재생 중 소리가 들어온 뒤에만).
    valleys: [Option<f32>; 2],
    loudness: Option<(Loudness, u32)>,
    scratch: Vec<f32>,
    was_playing: bool,
    prefs: MeterPrefs,
}

impl Default for AudioMeters {
    fn default() -> Self {
        Self::new(MeterPrefs::default())
    }
}

impl AudioMeters {
    pub fn new(prefs: MeterPrefs) -> Self {
        Self {
            levels: [[FLOOR; 2]; 2],
            valleys: [None; 2],
            loudness: None,
            scratch: Vec::new(),
            was_playing: false,
            prefs,
        }
    }

    /// 재생 중 나간 소리를 반영하고 시간에 따라 내린다. 계속 다시 그려야 하면 `true`.
    pub fn update(&mut self, players: &[&Player], playing: bool, dt: f32) -> bool {
        // 재생을 새로 시작하면 음량을 처음부터 재고, 머물던 최고점 표시도 지운다.
        if playing && !self.was_playing {
            self.loudness = None;
            if self.prefs.static_peaks {
                for m in &mut self.levels {
                    m[1] = m[0];
                }
            }
        }
        if !playing {
            self.valleys = [None; 2];
        }
        self.was_playing = playing;
        let level_fall = if playing { 20.0 } else { 360.0 };
        let peak_fall = match (self.prefs.static_peaks, playing) {
            (true, _) => 0.0,
            (false, true) => 6.0,
            (false, false) => 360.0,
        };
        let dt = dt.min(0.1);
        for (m, valley) in self.levels.iter_mut().zip(&mut self.valleys) {
            m[0] = (m[0] - level_fall * dt).max(FLOOR);
            m[1] = (m[1] - peak_fall * dt).max(FLOOR);
            if let Some(v) = valley {
                *v = (*v + VALLEY_RISE * dt).min(m[0]);
            }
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
                // 최저점은 소리가 들어온 막대에서 시작해, 막대가 더 내려가면 따라 내려간다.
                let valley = &mut self.valleys[ch];
                *valley = Some(valley.map_or(m[0], |v| v.min(m[0])));
            }
            if self.loudness.as_ref().is_none_or(|(_, r)| *r != rate) {
                self.loudness = Some((Loudness::new(rate), rate));
            }
            if let Some((meter, _)) = self.loudness.as_mut() {
                meter.push(&self.scratch);
            }
        }
        let moving_peaks = !self.prefs.static_peaks && self.levels.iter().any(|m| m[1] > FLOOR);
        playing || moving_peaks || self.levels.iter().any(|m| m[0] > FLOOR)
    }

    /// 최고점·최저점 표시를 지금 막대 자리로 되돌린다.
    fn reset_indicators(&mut self) {
        for m in &mut self.levels {
            m[1] = m[0];
        }
        self.valleys = [None; 2];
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

    /// 패널을 그린다. 클릭이나 오른쪽 클릭 메뉴로 표시를 바꾸면 새 설정을 돌려준다(설정 파일에 남길 것).
    pub fn show(&mut self, ui: &mut Ui) -> Option<MeterPrefs> {
        let rect = ui.max_rect();
        let changed = self.interact(ui, rect);
        let painter = ui.painter().clone();
        let size = |text: &str, font: FontId| painter.layout_no_wrap(text.to_string(), font, theme::text()).size();
        let parts = parts(rect, self.prefs.range_db, &size);
        if let Some((readout, units)) = parts.readout {
            self.readout(&painter, readout, units);
        }
        painter.rect_filled(
            Rect::from_min_max(
                pos2(rect.left() + 4.0, rect.top() + 4.0),
                pos2(rect.right() - 4.0, parts.area.bottom() + 4.0),
            ),
            0.0,
            theme::meter_bg(),
        );
        let (w, pitch) = bar_pitch(parts.area);
        for (ch, m) in self.levels.iter().enumerate() {
            let bar = Rect::from_min_size(
                pos2(parts.area.left() + ch as f32 * pitch, parts.area.top()),
                vec2(w, parts.area.height()),
            );
            let valley = self.valleys[ch].filter(|_| self.prefs.valleys);
            meter_bar(&painter, bar, &self.prefs, m[0], m[1], valley);
        }
        for (db, r) in &parts.scale {
            painter.text(
                r.right_center(),
                Align2::RIGHT_CENTER,
                db.to_string(),
                theme::ui(SCALE_FONT),
                theme::text_dim(),
            );
        }
        if let Some(r) = parts.unit {
            painter.text(
                r.right_center(),
                Align2::RIGHT_CENTER,
                "dB",
                theme::ui(SCALE_FONT),
                theme::text_dim(),
            );
        }
        for r in &parts.names {
            painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                "S",
                theme::ui(10.0),
                theme::text_dim(),
            );
        }
        changed.then_some(self.prefs)
    }

    /// 클릭하면 다음 막대 모양, 오른쪽 클릭하면 메뉴. 표시를 바꿨으면 `true`.
    fn interact(&mut self, ui: &mut Ui, rect: Rect) -> bool {
        let response = ui.interact(rect, Id::unique("audio meters"), Sense::click());
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, t!("오디오 미터")));
        let mut changed = response.clicked();
        if changed {
            self.prefs.style = self.prefs.style.next();
        }
        response.context_menu(|ui| {
            let prefs = &mut self.prefs;
            for style in BarStyle::ALL {
                changed |= ui.radio_value(&mut prefs.style, style, style.name()).changed();
            }
            ui.separator();
            changed |= ui.checkbox(&mut prefs.valleys, t!("최저점 표시")).changed();
            changed |= ui.checkbox(&mut prefs.gradient, t!("색 그라디언트 표시")).changed();
            ui.separator();
            changed |= ui
                .radio_value(&mut prefs.static_peaks, false, t!("최고점 움직임"))
                .changed();
            changed |= ui
                .radio_value(&mut prefs.static_peaks, true, t!("최고점 고정"))
                .changed();
            let reset = ui.button(t!("표시 초기화")).clicked();
            ui.separator();
            for range in MeterPrefs::RANGES {
                changed |= ui
                    .radio_value(&mut prefs.range_db, range, tf!("{range} dB 범위", range))
                    .changed();
            }
            if reset {
                self.reset_indicators();
            }
            if changed || reset {
                ui.close();
            }
        });
        changed
    }

    /// 맨 아래 수치 칸: M·S·I LUFS와 TP dBTP.
    fn readout(&self, painter: &Painter, rect: Rect, units: bool) {
        painter.rect_filled(rect, 2.0, theme::meter_readout_bg());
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
                theme::text_dim(),
            );
            let over = label == "TP" && value > -1.0;
            let color = if over {
                Color32::from_rgb(0xe0, 0x50, 0x40)
            } else if label == "I" {
                theme::timecode_color()
            } else {
                theme::text()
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

/// 눈금 간격 후보(dB). 범위마다 눈금이 20개를 넘지 않고 둘보다 적지 않은 것만 쓴다.
const SCALE_STEPS: [i32; 7] = [1, 2, 3, 6, 12, 24, 48];

fn parts(rect: Rect, range_db: u32, size: &dyn Fn(&str, FontId) -> Vec2) -> Parts {
    let range = range_db as i32;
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
    let widest = size(&format!("-{}", range - 1), theme::ui(SCALE_FONT));
    let column = (widest.x + 10.0).max(26.0);
    let step = SCALE_STEPS
        .into_iter()
        .filter(|s| s * 20 >= range && s * 2 <= range)
        .find(|s| h * *s as f32 / range as f32 >= widest.y)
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
            (0..=(range - 1) / s)
                .map(|k| {
                    let y = area.top() + h * (k * s) as f32 / range as f32;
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

/// 막대 하나와 최고점(과 최저점)의 가로선. 맨 아래는 −`range_db`dB이고, 색은 −12dB까지 초록(`gradient`면
/// 아래에서 위로 밝아짐), −3dB까지 노랑, 그 위는 빨강이다. 모양은 `style`을 따른다: 매끄러운 막대·가는 막대는
/// 40칸을 틈 없이, LED 칸은 틈을 두고 칸 단위로(꺼진 칸은 어둡게), 둥근 막대는 지금 높이의 색 하나로 찬다.
fn meter_bar(painter: &Painter, rect: Rect, prefs: &MeterPrefs, db: f32, peak_db: f32, valley: Option<f32>) {
    let range = prefs.range_db as f32;
    let norm = |d: f32| ((d + range) / range).clamp(0.0, 1.0);
    let green_top = norm(-12.0).max(f32::EPSILON);
    // 막대 높이의 비율 `f`(아래 0, 위 1) 자리의 색.
    let color_at = |f: f32| {
        let here = -range + f * range;
        if here > -3.0 {
            Color32::from_rgb(0xe3, 0x48, 0x50)
        } else if here > -12.0 {
            Color32::from_rgb(0xf0, 0xf0, 0x4f)
        } else {
            let k = if prefs.gradient { (f / green_top).min(1.0) } else { 1.0 };
            let lerp = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * k) as u8;
            Color32::from_rgb(lerp(0x57, 0x70), lerp(0x9f, 0xdc), lerp(0x51, 0x5d))
        }
    };
    let level = norm(db);
    let h = rect.height() * level;
    let cells = 40;
    let cell = |i: usize| (i as f32 / cells as f32, (i + 1) as f32 / cells as f32);
    match prefs.style {
        BarStyle::Smooth | BarStyle::Thin => {
            let bar = if prefs.style == BarStyle::Thin {
                Rect::from_center_size(rect.center(), vec2((rect.width() / 2.0).max(1.0), rect.height()))
            } else {
                rect
            };
            for i in 0..cells {
                let (f0, f1) = cell(i);
                if h <= 0.0 || f0 * rect.height() > h {
                    break;
                }
                let y1 = rect.bottom() - f0 * rect.height();
                let y0 = rect.bottom() - (f1 * rect.height()).min(h);
                painter.rect_filled(
                    Rect::from_min_max(pos2(bar.left(), y0), pos2(bar.right(), y1)),
                    0.0,
                    color_at(f1),
                );
            }
        }
        BarStyle::Led => {
            let gap = (rect.height() / cells as f32 * 0.3).clamp(1.0, 2.0);
            for i in 0..cells {
                let (f0, f1) = cell(i);
                let lit = h > 0.0 && (f0 + f1) / 2.0 <= level;
                let color = if lit { color_at(f1) } else { LED_OFF };
                let y1 = rect.bottom() - f0 * rect.height();
                let y0 = (rect.bottom() - f1 * rect.height() + gap).min(y1);
                painter.rect_filled(
                    Rect::from_min_max(pos2(rect.left(), y0), pos2(rect.right(), y1)),
                    1.0,
                    color,
                );
            }
        }
        BarStyle::Rounded => {
            let radius = rect.width() / 2.0;
            painter.rect_filled(rect, radius, LED_OFF);
            if h > 0.0 {
                let fill = Rect::from_min_max(pos2(rect.left(), rect.bottom() - h), rect.max);
                painter.rect_filled(fill, radius.min(h / 2.0), color_at(level));
            }
        }
    }
    let y = (rect.bottom() - rect.height() * norm(peak_db)).min(rect.bottom() - 1.0);
    let color = if peak_db > -0.5 {
        theme::DANGER
    } else {
        Color32::from_rgb(0xf0, 0xf0, 0x4f)
    };
    painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0, color));
    if let Some(valley) = valley.filter(|v| *v > -range) {
        let y = rect.bottom() - rect.height() * norm(valley);
        painter.line_segment(
            [pos2(rect.left(), y), pos2(rect.right(), y)],
            Stroke::new(1.0, Color32::from_gray(170)),
        );
    }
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

    /// 재생 중(플레이어 없이) `seconds`초 동안 화면마다 미터를 내린다.
    fn run(meters: &mut AudioMeters, seconds: f32) {
        for _ in 0..(seconds * 60.0) as usize {
            meters.update(&[], true, 1.0 / 60.0);
        }
    }

    #[test]
    fn static_peaks_stay_until_reset_or_the_next_play() {
        let mut meters = AudioMeters::new(MeterPrefs {
            static_peaks: true,
            ..MeterPrefs::default()
        });
        meters.update(&[], true, 0.0);
        meters.levels = [[-6.0, -3.0]; 2];
        run(&mut meters, 2.0);
        // 막대는 내려가도 최고점 표시는 그 자리다.
        assert!(
            meters.levels.iter().all(|m| m[0] < -30.0 && m[1] == -3.0),
            "{:?}",
            meters.levels
        );
        meters.reset_indicators();
        assert!(meters.levels.iter().all(|m| m[1] == m[0]), "{:?}", meters.levels);
        // 멈췄다 다시 재생하면 최고점을 새로 잡는다.
        meters.levels = [[-6.0, -3.0]; 2];
        meters.update(&[], false, 0.0);
        meters.update(&[], true, 0.0);
        assert!(meters.levels.iter().all(|m| m[1] == -6.0), "{:?}", meters.levels);
        // 움직이는 최고점(기본값)은 초당 6dB씩 내려온다.
        let mut meters = AudioMeters::default();
        meters.update(&[], true, 0.0);
        meters.levels = [[-6.0, -3.0]; 2];
        run(&mut meters, 1.0);
        assert!(
            meters.levels.iter().all(|m| (m[1] + 9.0).abs() < 0.2),
            "{:?}",
            meters.levels
        );
    }

    #[test]
    fn valleys_follow_the_bar_down_and_creep_back_up() {
        let mut meters = AudioMeters::new(MeterPrefs {
            valleys: true,
            ..MeterPrefs::default()
        });
        meters.update(&[], true, 0.0);
        meters.levels = [[-10.0, -10.0]; 2];
        meters.valleys = [Some(-10.0); 2];
        // 막대가 내려가면 최저점도 따라 내려간다.
        run(&mut meters, 0.5);
        let low = meters.levels[0][0];
        assert_eq!(meters.valleys[0], Some(low));
        // 소리가 다시 커져 막대가 오른 채면 최저점은 초당 6dB씩만 오른다.
        for _ in 0..30 {
            meters.levels = [[-10.0, -10.0]; 2];
            meters.update(&[], true, 1.0 / 60.0);
        }
        let valley = meters.valleys[0].unwrap();
        assert!((valley - (low + 3.0)).abs() < 0.2, "{valley} vs {low}");
        // 멈추면 지운다.
        meters.update(&[], false, 0.0);
        assert_eq!(meters.valleys, [None; 2]);
    }

    #[test]
    fn clicking_cycles_through_every_bar_style() {
        let mut style = BarStyle::default();
        let seen: Vec<BarStyle> = (0..4)
            .map(|_| {
                style = style.next();
                style
            })
            .collect();
        assert_eq!(
            seen,
            [BarStyle::Led, BarStyle::Thin, BarStyle::Rounded, BarStyle::Smooth]
        );
    }

    #[test]
    fn silence_draws_no_bar_in_any_range() {
        let mut meters = AudioMeters::default();
        meters.update(&[], false, 0.1);
        for range in MeterPrefs::RANGES {
            assert!((meters.levels[0][0] + range as f32) <= 0.0, "{range}");
        }
    }

    #[test]
    fn the_scale_spans_the_chosen_range() {
        let size = |text: &str, _: FontId| vec2(text.len() as f32 * 6.0, 12.0);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(116.0, 600.0));
        for range in MeterPrefs::RANGES {
            let parts = parts(rect, range, &size);
            let dbs: Vec<i32> = parts.scale.iter().map(|(db, _)| *db).collect();
            assert_eq!(dbs.first(), Some(&0), "{range}: {dbs:?}");
            let last = *dbs.last().unwrap();
            assert!(
                last > -(range as i32) && dbs.len() >= 3 && dbs.len() <= 21,
                "{range}: {dbs:?}"
            );
            // 0dB는 맨 위, 마지막 눈금은 그 dB만큼 아래.
            let y = |n: usize| parts.scale[n].1.center().y;
            let h = parts.area.height();
            let expected = parts.area.top() + h * -last as f32 / range as f32;
            assert!((y(dbs.len() - 1) - expected).abs() < 0.5, "{range}");
            assert!((y(0) - parts.area.top()).abs() < 0.5, "{range}");
        }
    }
}
