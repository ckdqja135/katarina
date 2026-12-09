//! 글자 효과: 단순 텍스트, 메타데이터 및 타임코드 번인, 클립 이름, 타임코드(FilmCraft
//! `crates/render/src/vfx/text.rs`의 `simple_text`·`burnin_text`·`metadata_burnin`·`draw_text`, `graphics.rs`의
//! `burn_text`, `effects.rs`의 `timecode`·`clip_name`).
//!
//! 글자와 그 뒤 상자를 글자 엔진([`katarina_text`])으로 미리 곱한 선형 빛의 그림에 그려 LUT 폴더에 두고, 그림 위에
//! 선형 빛으로 얹는다(층 + 그림 × (1 − 층의 투명도), FilmCraft `paint_mask`와 같다). 그림은 글자와 상자가 닿는
//! 곳만큼만 그리고 원래 크기로 늘린다(`pad`). 프레임마다 글자가 바뀌는 것(타임코드, 프레임 수)은 읽는 장마다
//! 그림을 그려 번호로 읽는다(라이트 릭과 같다).

use katarina_core::{FrameRate, Fx, FxKind, Stamp};
use katarina_text::draw::{self, Canvas, Content, LayerSpec};
use katarina_text::fonts;
use katarina_text::layout::{Align, ParagraphStyle, TextStyle};
use katarina_text::raster::Affine;

use super::geometry::values;
use super::glow::{TOP, grid_pts, linear, numbered, straight};
use super::{Clock, hash_of, label, rgb};

/// 그린 그림의 판(그리는 식을 바꾸면 올린다).
const VERSION: u32 = 1;
/// 단순 텍스트의 글꼴.
const FONTS: [&str; 2] = ["Inter", "JetBrains Mono"];

/// 글자를 놓는 방식(FilmCraft `TextLook`).
struct Look {
    family: &'static str,
    /// 첫 줄 대문자 높이의 가운데가 놓이는 자리(그림 픽셀).
    pos: (f32, f32),
    px: f32,
    align: Align,
    /// sRGB 곧은 색(0–1).
    color: [f32; 4],
    /// 뒤에 까는 검은 상자의 불투명도.
    backing: f32,
    /// 상자를 글자 폭 × (대문자 위부터 디센더의 0.6까지)로 둔다(FilmCraft `burn_text`). 아니면 배치의 경계다
    /// (`draw_text`).
    burn: bool,
}

/// 글자 효과 하나의 필터. 그릴 것이 없으면 `None`. 클립의 정보를 그리는 효과는 클립 시계가 없으면 그리지 않는다.
pub(super) fn video(fx: &Fx, size: (u32, u32), clock: Option<&Clock>) -> Option<String> {
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    let look = look(fx, size)?;
    let per_frame = match fx.kind {
        FxKind::Timecode => true,
        FxKind::MetadataBurnIn => matches!(fx.value(0), 0 | 1 | 4),
        _ => false,
    };
    let texts: Vec<String> = match (fx.kind, clock) {
        (FxKind::SimpleText, _) => vec![fx.text(0).to_string()],
        (_, Some(clock)) => {
            let stamp = clock.stamp.as_deref()?;
            // k번째 장이 보이는 클립 시간(클립 시작부터의 시퀀스 프레임).
            let at = |k: i64| {
                if clock.reverse {
                    clock.first - k
                } else {
                    clock.first + k
                }
            };
            let count = if per_frame { clock.frames } else { 1 };
            (0..count).map(|k| words(fx, stamp, clock.rate, at(k))).collect()
        }
        _ => return None,
    };
    let area = area(&texts, &look, size)?;
    let key = hash_of((VERSION, fx.kind, values(fx), size, &texts));
    let pad = format!("pad={}:{}:{}:{}:color=black@0", size.0, size.1, area[0], area[1]);
    let (source, sync) = match clock.filter(|_| per_frame) {
        Some(clock) => {
            let prefix = format!("{}text-{key:016x}-", crate::hdr::FX_PREFIX);
            let source = format!("{},{},{pad},{}", numbered(&prefix, 0, clock), linear(), grid_pts(clock));
            let draw = move |k: i64| {
                crate::hdr::write_lut(&format!("{prefix}{k:06}.qoi"), || {
                    paint(&texts[k as usize], &look, area)
                })
            };
            if let Err(e) = crate::drawn::sequence(clock.frames, false, draw) {
                log::warn!("could not draw the text: {e}");
                return None;
            }
            (source, ":ts_sync_mode=nearest")
        }
        None => {
            let name = format!("{}text-{key:016x}.qoi", crate::hdr::FX_PREFIX);
            if let Err(e) = crate::hdr::write_lut(&name, || paint(&texts[0], &look, area)) {
                log::warn!("could not draw the text: {e}");
                return None;
            }
            (format!("movie=filename={name},{},{pad}", linear()), "")
        }
    };
    let p = label();
    Some(format!(
        "{}[{p}b];{source},split=2[{p}t1][{p}t2];[{p}t2]colorchannelmixer=rr=0:gg=0:bb=0:ra=1:ga=1:ba=1[{p}a];\
         [{p}b][{p}a]blend=all_expr='A*max(1-B/{TOP},0)'{sync}[{p}m];[{p}m][{p}t1]blend=all_mode=addition{sync},{}",
        linear(),
        straight()
    ))
}

/// 효과의 글자 모양과 자리(FilmCraft `simple_text`, `metadata_burnin`, `timecode`·`clip_name`).
fn look(fx: &Fx, size: (u32, u32)) -> Option<Look> {
    let (w, h) = (size.0 as f32, size.1 as f32);
    // `i`, `i + 1`번째 매개변수(원본의 % X, Y)가 가리키는 자리.
    let at = |i: usize| (fx.real(i) as f32 / 100.0 * w, fx.real(i + 1) as f32 / 100.0 * h);
    let align = |a: i32| match a {
        0 => Align::Left,
        2 => Align::Right,
        _ => Align::Center,
    };
    let color = |c: i32| {
        let [r, g, b] = rgb(c).map(|v| (v / 255.0) as f32);
        [r, g, b, 1.0]
    };
    Some(match fx.kind {
        FxKind::SimpleText => Look {
            family: FONTS[fx.value(4).clamp(0, 1) as usize],
            pos: at(1),
            px: (fx.real(3) as f32).max(2.0),
            align: align(fx.value(5)),
            color: color(fx.value(6)),
            backing: fx.real(7) as f32 / 100.0,
            burn: false,
        },
        FxKind::MetadataBurnIn => {
            let px = (fx.real(5) as f32 / 100.0 * h).max(6.0);
            let m = px * 1.2;
            let (pos, a) = match fx.value(4) {
                0 => ((w / 2.0, h - m), 1),
                1 => ((m, h - m), 0),
                2 => ((w - m, h - m), 2),
                3 => ((w / 2.0, m), 1),
                4 => ((m, m), 0),
                5 => ((w - m, m), 2),
                _ => (at(2), 1),
            };
            Look {
                family: FONTS[usize::from(matches!(fx.value(0), 0 | 1 | 4))],
                pos,
                px,
                align: align(a),
                color: color(fx.value(6)),
                backing: fx.real(7) as f32 / 100.0,
                burn: false,
            }
        }
        FxKind::ClipName | FxKind::Timecode => {
            let timecode = fx.kind == FxKind::Timecode;
            Look {
                family: FONTS[usize::from(timecode)],
                pos: at(0),
                px: (fx.real(2) as f32 / 100.0 * h * 0.5).max(6.0),
                align: Align::Center,
                color: [1.0; 4],
                backing: if timecode {
                    (fx.real(3) as f32 / 100.0).clamp(0.0, 1.0) * 0.8
                } else {
                    0.8
                },
                burn: true,
            }
        }
        _ => return None,
    })
}

/// 클립 시간 `t`(클립 시작부터의 시퀀스 프레임)에 보이는 글자(FilmCraft `burnin_text`, 타임코드, 클립 이름).
fn words(fx: &Fx, stamp: &Stamp, rate: FrameRate, t: i64) -> String {
    let clip = &stamp.clip;
    let frame = clip.start.0 + t;
    match fx.kind {
        FxKind::Timecode => return timecode(frame, rate),
        FxKind::ClipName => return stamp.clip_name.clone(),
        _ => {}
    }
    // 시간 형식은 두 타임코드 소스에만 쓴다. 미디어 시간은 타임코드면 시퀀스 프레임 레이트로, 아니면 원본의
    // 프레임 레이트로 센다(FilmCraft `media_timecode`·`media_time`).
    let display = fx.value(1).clamp(0, 3);
    let time = |frame: i64| match display {
        1 => feet(frame, 16),
        2 => feet(frame, 40),
        _ => frame.max(0).to_string(),
    };
    let body = match fx.value(0) {
        0 if display == 0 => timecode(frame, rate),
        0 => time(frame),
        1 => {
            let source = clip.source_at(katarina_core::SeqFrame(frame), rate);
            if display == 0 {
                timecode(rate.tick_to_frame(source), rate)
            } else {
                time(stamp.source_rate.tick_to_frame(source))
            }
        }
        2 => stamp.clip_name.clone(),
        3 => stamp.file_name.clone(),
        4 => t.to_string(),
        _ => stamp.sequence_name.clone(),
    };
    let prefix = fx.text(8);
    if prefix.is_empty() {
        body
    } else {
        format!("{prefix} {body}")
    }
}

/// 타임코드 `시:분:초:프레임`. 29.97·59.94fps는 드롭 프레임(마지막 구분자가 `;`)이다(편집기의 타임코드 표시와
/// 같다).
fn timecode(frame: i64, rate: FrameRate) -> String {
    let nominal = (rate.as_f64().round() as i64).max(1);
    let drop = match (rate.num(), rate.den()) {
        (30_000, 1001) => 2,
        (60_000, 1001) => 4,
        _ => 0,
    };
    let mut f = frame.max(0);
    if drop > 0 {
        // 10분마다를 뺀 매분 처음 `drop`개의 번호를 건너뛴다.
        let (per_10_minutes, per_minute) = (nominal * 600 - drop * 9, nominal * 60 - drop);
        let (tens, rest) = (f / per_10_minutes, f % per_10_minutes);
        f += drop * 9 * tens;
        if rest >= drop {
            f += drop * ((rest - drop) / per_minute);
        }
    }
    let separator = if drop > 0 { ';' } else { ':' };
    format!(
        "{:02}:{:02}:{:02}{separator}{:02}",
        f / (nominal * 3600),
        f / (nominal * 60) % 60,
        f / nominal % 60,
        f % nominal
    )
}

/// 피트 + 프레임(`per_foot`장이 1피트: 35mm는 16, 16mm는 40).
fn feet(frame: i64, per_foot: i64) -> String {
    let f = frame.max(0);
    format!("{}+{:02}", f / per_foot, f % per_foot)
}

/// 글자 내용.
fn content(text: &str, look: &Look) -> Content {
    Content::Text {
        text: text.to_string(),
        style: TextStyle {
            family: look.family.into(),
            style: "Regular".into(),
            size: look.px,
            ..Default::default()
        },
        para: ParagraphStyle {
            align: look.align,
            ..Default::default()
        },
        runs: Vec::new(),
    }
}

/// 배치의 기준점(가로는 정렬하는 자리, 세로는 첫 기준선)과 글꼴의 대문자 높이·디센더.
fn anchor(look: &Look) -> ((f32, f32), f32, f32) {
    let m = fonts::metrics(fonts::resolve(look.family, "Regular").face, look.px);
    ((look.pos.0, look.pos.1 + m.cap_height / 2.0), m.cap_height, m.descent)
}

/// 상자의 `[x0, y0, x1, y1]`(그림 픽셀). `b`는 배치의 경계다.
fn backing_box(look: &Look, b: [f32; 4]) -> [f32; 4] {
    let ((bx, by), cap, descent) = anchor(look);
    let pad = look.px * 0.25;
    if look.burn {
        [
            bx + b[0] - pad,
            by - cap - pad,
            bx + b[2] + pad,
            by + descent * 0.6 + pad,
        ]
    } else {
        [bx + b[0] - pad, by + b[1] - pad, bx + b[2] + pad, by + b[3] + pad]
    }
}

/// 글자들(`texts`)이 닿을 수 있는 곳을 모두 담고 그림 안으로 자른 `[x0, y0, x1, y1]`. 그림 밖뿐이면 `None`.
fn area(texts: &[String], look: &Look, size: (u32, u32)) -> Option<[i32; 4]> {
    let ((bx, by), ..) = anchor(look);
    let by = by.round();
    // 글리프가 배치 경계 밖으로 나가는 만큼(글자 엔진이 그리는 곳과 같다).
    let over = 0.35 * look.px + 2.0;
    let mut reach = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    let mut grow = |r: [f32; 4]| {
        reach = [
            reach[0].min(r[0]),
            reach[1].min(r[1]),
            reach[2].max(r[2]),
            reach[3].max(r[3]),
        ];
    };
    for text in texts.iter().filter(|t| !t.is_empty()) {
        let b = draw::bounds(&content(text, look));
        grow([bx + b[0] - over, by + b[1] - over, bx + b[2] + over, by + b[3] + over]);
        if look.backing > 0.0 {
            grow(backing_box(look, b));
        }
    }
    let x0 = reach[0].floor().max(0.0);
    let y0 = reach[1].floor().max(0.0);
    let x1 = reach[2].ceil().min(size.0 as f32);
    let y1 = reach[3].ceil().min(size.1 as f32);
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1, y1].map(|v| v as i32))
}

/// 글자 `text`와 상자를 `area`만 한 그림(QOI, sRGB 곧은 투명도)에 그린다(FilmCraft `draw_text`·`burn_text`).
fn paint(text: &str, look: &Look, area: [i32; 4]) -> Vec<u8> {
    let (w, h) = ((area[2] - area[0]) as u32, (area[3] - area[1]) as u32);
    let mut canvas = Canvas::new(w as usize, h as usize);
    if !text.is_empty() {
        let content = content(text, look);
        let b = draw::bounds(&content);
        let ((bx, by), ..) = anchor(look);
        let at = |x: f32, y: f32| Affine::translate(x - area[0] as f32, y - area[1] as f32);
        if look.backing > 0.0 {
            let r = backing_box(look, b);
            draw::draw(
                &mut canvas,
                &LayerSpec {
                    content: Content::Rectangle {
                        size: (r[2] - r[0], r[3] - r[1]),
                        radius: 0.0,
                    },
                    look: draw::Look {
                        fill: Some([0.0, 0.0, 0.0, 1.0]),
                        ..Default::default()
                    },
                    transform: at((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0),
                    opacity: look.backing.min(1.0),
                },
            );
        }
        draw::draw(
            &mut canvas,
            &LayerSpec {
                content,
                look: draw::Look {
                    fill: Some(look.color),
                    ..Default::default()
                },
                transform: at(bx, by.round()),
                opacity: 1.0,
            },
        );
    }
    crate::graphic::qoi(w, h, &canvas.rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecodes_count_frames_and_drop_numbers_at_29_97() {
        let ntsc = FrameRate::new(30_000, 1001).unwrap();
        assert_eq!(timecode(0, ntsc), "00:00:00;00");
        // 1분째의 처음 두 번호(00, 01)는 건너뛴다.
        assert_eq!(timecode(1800, ntsc), "00:01:00;02");
        // 10분째는 건너뛰지 않는다.
        assert_eq!(timecode(17_982, ntsc), "00:10:00;00");
        let film = FrameRate::new(24, 1).unwrap();
        assert_eq!(timecode(24 * 3600 + 25, film), "01:00:01:01");
    }

    #[test]
    fn feet_and_frames_count_film_feet() {
        // FilmCraft의 시험과 같다(20fps 2초 = 40장).
        assert_eq!(feet(40, 16), "2+08");
        assert_eq!(feet(40, 40), "1+00");
        assert_eq!(feet(0, 16), "0+00");
    }
}
