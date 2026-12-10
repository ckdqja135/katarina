//! 실제 FFmpeg 렌더로 층 합성을 검증한다: 모션의 기준점·비율 너비, 불투명도의 마스크, 혼합 모드
//! (FilmCraft `crates/golden/tests/golden.rs`의 장면들을 Katarina 클립으로 옮긴 것).
//!
//! 기대값은 시험이 직접 계산한다: 출력 픽셀 가운데를 모션의 역변환으로 원본(클립) 픽셀로 되돌리고, 마스크
//! 경로를 편 다각형까지의 부호 거리로 덮임을 구한다(FilmCraft의 정의). 렌더는 마스크를 그림 픽셀에서 그리고
//! 돌리므로 가장자리에서 몇 단계 다를 수 있어 평균과 최대 오차로 견준다.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, MutexGuard};

use katarina_core::mask::{Mask, MaskChange, MaskEdit, MaskMode, MaskOwner, MaskParam, MaskPath, MaskVertex};
use katarina_core::{
    AssetId, Blend, ClipId, ColorSpace, EditCommand, EffectEdit, Effects, FxKind, MediaInfo, Project, Property,
    RenderPlan, SeqFrame, Synthetic,
};
use katarina_media::decode::{audio_command, video_command};
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;

/// 렌더가 LUT 폴더(임시 폴더의 `katarina-luts`)에 만든 마스크·혼합 모드 파일을 시험이 끝나면 지운다(시험 전부터
/// 있던 것은 둔다). 시험들이 같은 폴더를 쓰므로 하나씩 돌린다.
struct LutFiles {
    before: HashSet<OsString>,
    _turn: MutexGuard<'static, ()>,
}

static TURN: Mutex<()> = Mutex::new(());

fn lut_dir() -> PathBuf {
    std::env::temp_dir().join("katarina-luts")
}

fn lut_names() -> HashSet<OsString> {
    std::fs::read_dir(lut_dir())
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default()
}

impl LutFiles {
    fn new() -> Self {
        let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        Self {
            before: lut_names(),
            _turn: turn,
        }
    }
}

impl Drop for LutFiles {
    fn drop(&mut self) {
        for name in lut_names().difference(&self.before) {
            let text = name.to_string_lossy();
            if ["mask-", "blend-", "dissolve-", "graphic-bars", "graphic-leader"]
                .iter()
                .any(|p| text.starts_with(p))
                || text.contains("-to-sdr-")
            {
                let _ = std::fs::remove_file(lut_dir().join(name));
            }
        }
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    tools: FfmpegTools,
    _luts: LutFiles,
}

impl Fixture {
    fn new() -> Self {
        Self {
            _luts: LutFiles::new(),
            dir: tempfile::tempdir().unwrap(),
            tools: kit::tools(),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// 한 색(0xRRGGBB)으로 된 4초짜리 30fps 영상(무손실 4:4:4).
    fn solid(&self, name: &str, rgb: u32, size: (u32, u32)) -> MediaInfo {
        let path = self.path(name);
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("color=c=0x{rgb:06X}:s={}x{}:r=30:d=4", size.0, size.1))
                .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
                .arg(&path),
        );
        probe(&self.tools, &path).unwrap()
    }

    /// 계획의 `at` 한 장(출력 크기)의 RGBA.
    fn rgba_at(&self, plan: &RenderPlan, at: i64) -> Vec<[u8; 4]> {
        let segment = plan.frame_at(SeqFrame(at)).unwrap();
        let size = (plan.output.width, plan.output.height);
        let raw = kit::run(&mut video_command(&self.tools, plan, &[segment], size).unwrap());
        raw.as_chunks::<4>().0.to_vec()
    }

    /// 계획의 `[from, from + n)`을 이어서 디코딩한 장들(출력 크기, RGBA).
    fn frames(&self, plan: &RenderPlan, from: i64, n: usize) -> Vec<Vec<[u8; 4]>> {
        let size = (plan.output.width, plan.output.height);
        let tail = plan.tail_from(SeqFrame(from));
        let raw = kit::run(&mut video_command(&self.tools, plan, &tail[..1], size).unwrap());
        raw.as_chunks::<4>()
            .0
            .chunks((size.0 * size.1) as usize)
            .take(n)
            .map(<[[u8; 4]]>::to_vec)
            .collect()
    }
}

/// `bg`(320×180)를 V1에, `fg`를 V2의 0–120프레임에 놓은 프로젝트와 V2 클립. 시퀀스는 `bg`의 크기다.
fn two_layers(bg: MediaInfo, fg: MediaInfo) -> (Project, ClipId) {
    let mut project = Project::new();
    project.load_media(bg);
    project.apply(EditCommand::Import(fg)).unwrap();
    let asset = project.assets()[1].id;
    let v2 = project.sequence().unwrap().video_tracks()[1].id;
    project
        .apply(EditCommand::Place {
            asset,
            source_in: katarina_core::Tick(0),
            frames: 120,
            at: SeqFrame(0),
            video: Some(katarina_core::PlaceTrack::Track(v2)),
            audio: None,
            insert: false,
        })
        .unwrap();
    let clip = project.sequence().unwrap().video_tracks()[1].clips()[0].id;
    (project, clip)
}

fn set(project: &mut Project, clip: ClipId, effects: Effects) {
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects,
            edit: EffectEdit::Motion,
            at: SeqFrame(0),
        })
        .unwrap();
}

fn add_mask(project: &mut Project, clip: ClipId, path: MaskPath, feather: f64) -> u64 {
    let at = SeqFrame(0);
    let edit = |edit| EditCommand::Mask {
        clip,
        owner: MaskOwner::Opacity,
        edit,
        at,
    };
    project.apply(edit(MaskEdit::Create { path })).unwrap();
    let uid = masks(project, clip).last().unwrap().uid;
    project
        .apply(edit(MaskEdit::SetValue {
            mask: uid,
            param: MaskParam::Feather,
            value: (feather * 10.0).round() as i32,
        }))
        .unwrap();
    uid
}

fn change(project: &mut Project, clip: ClipId, edit: MaskEdit) {
    project
        .apply(EditCommand::Mask {
            clip,
            owner: MaskOwner::Opacity,
            edit,
            at: SeqFrame(0),
        })
        .unwrap();
}

fn masks(project: &Project, clip: ClipId) -> Vec<Mask> {
    project.sequence().unwrap().clip(clip).unwrap().1.masks.clone()
}

/// 모션의 역변환: 출력 픽셀 `p`(출력이 시퀀스 크기)가 보이는 원본 픽셀. `source`는 원본 크기다.
fn to_clip(e: &Effects, source: (u32, u32), output: (u32, u32), p: (f64, f64)) -> (f64, f64) {
    let fit = (f64::from(output.0) / f64::from(source.0)).min(f64::from(output.1) / f64::from(source.1));
    let (sx, sy) = e.scale_xy();
    let c = e.center(output.0, output.1);
    let a = e.anchor_px(source);
    let (sin, cos) = (f64::from(e.rotation) / 10.0).to_radians().sin_cos();
    let (dx, dy) = (p.0 - c.0, p.1 - c.1);
    (
        a.0 + (dx * cos + dy * sin) / (fit * sx),
        a.1 + (-dx * sin + dy * cos) / (fit * sy),
    )
}

/// 점에서 다각형(닫힌)까지의 부호 거리(안이 양수, 감김 수가 0이 아니면 안).
fn signed_distance(pts: &[(f64, f64)], p: (f64, f64)) -> f64 {
    let n = pts.len();
    let (mut wind, mut best) = (0, f64::INFINITY);
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        if (a.1 <= p.1) != (b.1 <= p.1) {
            let t = (p.1 - a.1) / (b.1 - a.1);
            if a.0 + (b.0 - a.0) * t < p.0 {
                wind += if b.1 > a.1 { 1 } else { -1 };
            }
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 {
            (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        best = best.min((p.0 - a.0 - dx * t).hypot(p.1 - a.1 - dy * t));
    }
    if wind != 0 { best } else { -best }
}

/// 활성 마스크와 그 경로를 편 다각형(원본 픽셀).
fn flat(masks: &[Mask]) -> Vec<(Mask, Vec<(f64, f64)>)> {
    masks
        .iter()
        .filter(|m| m.mode != MaskMode::None)
        .map(|m| (m.clone(), m.path.flatten(0.02)))
        .collect()
}

/// 원본 픽셀 `p`의 마스크 덮임(FilmCraft의 정의). `k`는 원본 픽셀 하나가 출력에서 차지하는 크기다(페더와 확장,
/// 그리고 거리를 출력 픽셀로 잰다).
fn coverage(masks: &[(Mask, Vec<(f64, f64)>)], p: (f64, f64), k: f64) -> f64 {
    let Some((first, _)) = masks.first() else { return 1.0 };
    let mut acc = f64::from(first.mode.start());
    for (m, pts) in masks {
        let feather = (f64::from(m.feather) / 10.0 * k) as f32;
        let expansion = f64::from(m.expansion) / 10.0 * k;
        let sd = signed_distance(pts, p) * k + expansion;
        let c = f64::from(katarina_media::mask::falloff(sd as f32, feather));
        let v = f64::from(m.opacity) / 1000.0 * if m.inverted { 1.0 - c } else { c };
        acc = f64::from(m.mode.combine(acc as f32, v as f32)).clamp(0.0, 1.0);
    }
    acc
}

/// 렌더한 초록 값과 기대한 값(`expect`, 없으면 견주지 않는다)의 (평균, 가장 큰) 차이와 그 자리.
fn compare(out: &[[u8; 4]], width: u32, expect: impl Fn(f64, f64) -> Option<f64>) -> (f64, f64, (u32, u32)) {
    let (mut sum, mut n, mut worst, mut at) = (0.0, 0, 0.0f64, (0, 0));
    for (i, px) in out.iter().enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        let Some(want) = expect(f64::from(x) + 0.5, f64::from(y) + 0.5) else {
            continue;
        };
        let e = (f64::from(px[1]) - want).abs();
        sum += e;
        n += 1;
        if e > worst {
            (worst, at) = (e, (x, y));
        }
    }
    (sum / f64::from(n.max(1)), worst, at)
}

/// 출력 픽셀 `p`가 원본 사각형(`source`) 안에 2픽셀(출력) 넘게 들어가 있는지, 밖에 2픽셀 넘게 있는지(가장자리
/// 근처는 견주지 않는다).
fn clearly(source: (u32, u32), k: f64, c: (f64, f64)) -> Option<bool> {
    let margin = 2.0 / k;
    let inside =
        c.0 > margin && c.1 > margin && c.0 < f64::from(source.0) - margin && c.1 < f64::from(source.1) - margin;
    let outside =
        c.0 < -margin || c.1 < -margin || c.0 > f64::from(source.0) + margin || c.1 > f64::from(source.1) + margin;
    match (inside, outside) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    }
}

const GREY: u32 = 0x323232;
const LIGHT: u32 = 0xC8C8C8;

#[test]
fn the_anchor_point_and_scale_width_place_and_turn_the_picture() {
    let fx = Fixture::new();
    let (mut project, clip) = two_layers(
        fx.solid("bg.mp4", GREY, (320, 180)),
        fx.solid("fg.mp4", LIGHT, (320, 180)),
    );
    let light = |v: u8| v > 180;
    let dark = |v: u8| v < 70;
    let g = |out: &[[u8; 4]], x: usize, y: usize| out[y * 320 + x][1];

    // 균일 비율을 끄고 비율 50%, 비율 너비 100%: 가로는 그대로, 세로만 반(y 45–135).
    let flat = Effects {
        uniform_scale: false,
        scale: 500,
        scale_width: 1000,
        ..Effects::default()
    };
    set(&mut project, clip, flat);
    let out = fx.rgba_at(&project.render_plan().unwrap(), 30);
    assert!(light(g(&out, 5, 90)) && light(g(&out, 315, 50)) && light(g(&out, 160, 130)));
    assert!(dark(g(&out, 160, 40)) && dark(g(&out, 160, 140)));
    // 균일 비율을 켜면 비율 너비는 남지만 쓰지 않는다(가로도 반).
    set(
        &mut project,
        clip,
        Effects {
            uniform_scale: true,
            ..flat
        },
    );
    let out = fx.rgba_at(&project.render_plan().unwrap(), 30);
    assert!(dark(g(&out, 5, 90)) && light(g(&out, 100, 90)) && dark(g(&out, 245, 90)));

    // 기준점을 원본의 왼쪽 위 모서리로 두면 그 모서리가 위치(화면 가운데)에 놓이고, 비율은 그 둘레로: x 160–320,
    // y 90–180.
    let corner = Effects {
        scale: 500,
        anchor: (-1600, -900),
        ..Effects::default()
    };
    set(&mut project, clip, corner);
    let plan = project.render_plan().unwrap();
    let out = fx.rgba_at(&plan, 30);
    assert!(
        light(g(&out, 165, 95)) && light(g(&out, 315, 175)),
        "{}",
        g(&out, 165, 95)
    );
    assert!(dark(g(&out, 155, 95)) && dark(g(&out, 165, 85)));
    // 그 모서리를 중심으로 시계 방향 90도: x 70–160, y 90–180.
    let turned = Effects {
        rotation: 900,
        ..corner
    };
    set(&mut project, clip, turned);
    let out = fx.rgba_at(&project.render_plan().unwrap(), 30);
    assert!(
        light(g(&out, 75, 175)) && light(g(&out, 155, 95)),
        "{}",
        g(&out, 75, 175)
    );
    assert!(dark(g(&out, 165, 130)) && dark(g(&out, 115, 85)) && dark(g(&out, 65, 130)));

    // 키프레임이 있는 층(모서리를 옮기는 길)도 같은 자리에 그린다: 기준점에 시계를 켠다.
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: Property::Anchor,
            at: SeqFrame(0),
        })
        .unwrap();
    let keyed = project.render_plan().unwrap();
    assert!(keyed.animations.iter().any(|a| !a.of(Property::Anchor).is_empty()));
    let moving = fx.rgba_at(&keyed, 30);
    let differ = out
        .iter()
        .zip(&moving)
        .filter(|(a, b)| a[1].abs_diff(b[1]) > 40)
        .count();
    assert!(
        differ < 320,
        "{differ} pixels differ between the still and keyframed paths"
    );
    assert!(light(g(&moving, 75, 175)) && dark(g(&moving, 165, 130)));

    // 키프레임으로 비율 너비가 바뀐다: 0프레임 100% → 60프레임 0%(균일 비율 꺼짐).
    let (mut project, clip) = two_layers(
        fx.solid("bg2.mp4", GREY, (320, 180)),
        fx.solid("fg2.mp4", LIGHT, (320, 180)),
    );
    let loose = Effects {
        uniform_scale: false,
        ..Effects::default()
    };
    set(&mut project, clip, loose);
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: Property::ScaleWidth,
            at: SeqFrame(0),
        })
        .unwrap();
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: Effects {
                scale_width: 0,
                ..loose
            },
            edit: EffectEdit::Motion,
            at: SeqFrame(60),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    for (at, want) in [(0, 320), (30, 160), (45, 80)] {
        let out = fx.rgba_at(&plan, at);
        let width = (0..320).filter(|&x| light(g(&out, x, 90))).count();
        assert!((width as i32 - want).abs() <= 3, "frame {at}: width {width}");
        // 높이는 그대로다.
        assert!(light(g(&out, 160, 3)) && light(g(&out, 160, 176)));
    }
}

#[test]
fn a_feathered_ellipse_cuts_out_a_rotated_70_percent_layer() {
    // FilmCraft `mask_opacity`: 클립 640×360을 320×180 시퀀스에 70%, −10°, (170, 95)로 놓고 타원(320, 180)·반지름
    // (250, 140)·페더 90으로 오려 낸다.
    let fx = Fixture::new();
    let (mut project, clip) = two_layers(
        fx.solid("bg.mp4", GREY, (320, 180)),
        fx.solid("fg.mp4", LIGHT, (640, 360)),
    );
    let effects = Effects {
        scale: 700,
        rotation: -100,
        position: Some((1700, 950)),
        ..Effects::default()
    };
    set(&mut project, clip, effects);
    add_mask(
        &mut project,
        clip,
        MaskPath::ellipse((320.0, 180.0), (250.0, 140.0)),
        90.0,
    );
    let plan = project.render_plan().unwrap();
    assert_eq!(plan.stacks[0].masks.len(), 1);
    let out = fx.rgba_at(&plan, 30);
    let list = flat(&masks(&project, clip));
    let k = 0.5 * 0.7;
    // 층의 자리는 `overlay`가 정수(4:2:0이면 짝수) 픽셀로 내리므로 2픽셀 안에서 가장 잘 맞는 자리와 견준다(이미
    // 있는 차이, 마스크는 그림과 함께 움직인다).
    let steps = [-2.0, -1.5, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5, 2.0];
    let expect = |sx: f64, sy: f64, every: u32| {
        let list = &list;
        move |x: f64, y: f64| {
            if (x as u32 % every, y as u32 % every) != (0, 0) {
                return None;
            }
            let c = to_clip(&effects, (640, 360), (320, 180), (x + sx, y + sy));
            let a = match clearly((640, 360), k, c)? {
                true => coverage(list, c, k),
                false => 0.0,
            };
            Some(50.0 + 150.0 * a)
        }
    };
    let (sx, sy) = steps
        .iter()
        .flat_map(|sx| steps.iter().map(move |sy| (*sx, *sy)))
        .min_by(|a, b| {
            let e = |(sx, sy): (f64, f64)| compare(&out, 320, expect(sx, sy, 4)).0;
            e(*a).total_cmp(&e(*b))
        })
        .unwrap();
    let (mean, worst, at) = compare(&out, 320, expect(sx, sy, 1));
    assert!(mean < 0.5 && worst < 6.0, "mean {mean}, worst {worst} at {at:?}");
    // 가운데는 층, 모서리는 아래 트랙이 보인다.
    assert!(out[90 * 320 + 170][1] > 195 && out[2 * 320 + 2][1] < 55);
}

#[test]
fn an_inverted_ellipse_at_80_percent_shows_the_track_below_inside() {
    // FilmCraft `mask_inverted`(모자이크 대신 불투명도): 반전한 타원(300, 180)·반지름(150, 110)·페더 8, 마스크
    // 불투명도 80%.
    let fx = Fixture::new();
    let (mut project, clip) = two_layers(
        fx.solid("bg.mp4", 0x000000, (640, 360)),
        fx.solid("fg.mp4", LIGHT, (640, 360)),
    );
    let uid = add_mask(
        &mut project,
        clip,
        MaskPath::ellipse((300.0, 180.0), (150.0, 110.0)),
        8.0,
    );
    change(
        &mut project,
        clip,
        MaskEdit::Change {
            mask: uid,
            change: MaskChange::Inverted(true),
        },
    );
    change(
        &mut project,
        clip,
        MaskEdit::SetValue {
            mask: uid,
            param: MaskParam::Opacity,
            value: 800,
        },
    );
    let plan = project.render_plan().unwrap();
    let out = fx.rgba_at(&plan, 30);
    let list = flat(&masks(&project, clip));
    let (mean, worst, at) = compare(&out, 640, |x, y| Some(200.0 * coverage(&list, (x, y), 1.0)));
    assert!(mean < 1.0 && worst < 6.0, "mean {mean}, worst {worst} at {at:?}");
    // 안은 아래(검정), 밖은 80%(160).
    assert!(out[180 * 640 + 300][1] < 4);
    assert!(out[10 * 640 + 10][1].abs_diff(160) <= 3, "{}", out[10 * 640 + 10][1]);
}

#[test]
fn a_polygon_with_expansion_minus_a_feathered_pen_mask() {
    // FilmCraft `mask_color`(흑백 대신 불투명도): 4점 다각형(확장 12)에서 부드러운 꼭짓점이 있는 펜 마스크(페더
    // 16)를 뺀다.
    let fx = Fixture::new();
    let (mut project, clip) = two_layers(
        fx.solid("bg.mp4", 0x000000, (640, 360)),
        fx.solid("fg.mp4", LIGHT, (640, 360)),
    );
    let quad = MaskPath::polygon(&[(60.0, 40.0), (560.0, 70.0), (600.0, 320.0), (90.0, 300.0)]);
    let a = add_mask(&mut project, clip, quad, 0.0);
    change(
        &mut project,
        clip,
        MaskEdit::SetValue {
            mask: a,
            param: MaskParam::Expansion,
            value: 120,
        },
    );
    let mut pen = MaskPath::polygon(&[(250.0, 110.0), (420.0, 160.0), (300.0, 270.0)]);
    pen.vertices[0] = MaskVertex::smooth((250.0, 110.0), (60.0, -30.0));
    pen.vertices[2] = MaskVertex::smooth((300.0, 270.0), (-80.0, -10.0));
    let b = add_mask(&mut project, clip, pen, 16.0);
    change(
        &mut project,
        clip,
        MaskEdit::Change {
            mask: b,
            change: MaskChange::Mode(MaskMode::Subtract),
        },
    );
    let plan = project.render_plan().unwrap();
    let out = fx.rgba_at(&plan, 30);
    let list = flat(&masks(&project, clip));
    let (mean, worst, at) = compare(&out, 640, |x, y| Some(200.0 * coverage(&list, (x, y), 1.0)));
    assert!(mean < 1.0 && worst < 6.0, "mean {mean}, worst {worst} at {at:?}");
    // 확장한 다각형의 가장자리 바로 밖(원래 변에서 8픽셀)은 덮이고, 펜 마스크 안은 뚫린다.
    assert!(out[47 * 640 + 300][1] > 190, "{}", out[47 * 640 + 300][1]);
    assert!(out[38 * 640 + 300][1] < 10, "{}", out[38 * 640 + 300][1]);
    assert!(out[180 * 640 + 330][1] < 10);
    assert!(out[300 * 640 + 300][1] > 190);
}

#[test]
fn keyframed_masks_follow_the_source_frames() {
    // 마스크 불투명도가 원본 0프레임 100% → 30프레임 0%. 클립을 원본 10프레임부터 놓으면 시퀀스 0프레임은 원본
    // 10프레임(66.7%)이다.
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.solid("bg.mp4", 0x000000, (64, 36)));
    project
        .apply(EditCommand::Import(fx.solid("fg.mp4", LIGHT, (64, 36))))
        .unwrap();
    let asset = project.assets()[1].id;
    let v2 = project.sequence().unwrap().video_tracks()[1].id;
    let rate = project.sequence().unwrap().frame_rate();
    project
        .apply(EditCommand::Place {
            asset,
            source_in: rate.frame_to_tick(10),
            frames: 40,
            at: SeqFrame(0),
            video: Some(katarina_core::PlaceTrack::Track(v2)),
            audio: None,
            insert: false,
        })
        .unwrap();
    let clip = project.sequence().unwrap().video_tracks()[1].clips()[0].id;
    let uid = add_mask(&mut project, clip, MaskPath::rect(-10.0, -10.0, 100.0, 100.0), 0.0);
    // 시계를 켜고(재생 헤드 0 = 원본 10프레임) 원본 0과 30프레임에 키프레임을 둔다.
    let seq_of = |source: i64| SeqFrame(source - 10);
    for (edit, at) in [
        (
            MaskEdit::ToggleAnimation {
                mask: uid,
                param: MaskParam::Opacity,
            },
            0,
        ),
        (
            MaskEdit::SetValue {
                mask: uid,
                param: MaskParam::Opacity,
                value: 0,
            },
            30,
        ),
    ] {
        project
            .apply(EditCommand::Mask {
                clip,
                owner: MaskOwner::Opacity,
                edit,
                at: seq_of(at),
            })
            .unwrap();
    }
    let m = &masks(&project, clip)[0];
    assert_eq!(m.opacity_keys.len(), 2);
    let plan = project.render_plan().unwrap();
    let frames = fx.frames(&plan, 0, 30);
    assert_eq!(frames.len(), 30);
    // 원본 10프레임(키프레임 사이 0) → 원본 30프레임 0%: 시퀀스 k프레임은 200·(1 − k/20).
    for k in [0usize, 5, 10, 19, 25] {
        let want = 200.0 * (1.0 - (k as f64 / 20.0)).max(0.0);
        let got = f64::from(frames[k][18 * 64 + 32][1]);
        assert!((got - want).abs() < 4.0, "frame {k}: {got} vs {want}");
    }
}

/// FilmCraft의 분리 혼합 모드 B(b, s)(0–1).
fn mode(blend: Blend, b: f64, s: f64) -> f64 {
    match blend {
        Blend::Multiply => b * s,
        Blend::Screen => b + s - b * s,
        Blend::Overlay => {
            if b <= 0.5 {
                2.0 * b * s
            } else {
                let t = 2.0 * b - 1.0;
                s + t - s * t
            }
        }
        Blend::Difference => (b - s).abs(),
        _ => s,
    }
}

#[test]
fn blend_modes_at_half_scale_mix_each_quadrant_like_filmcraft() {
    // FilmCraft `blend_modes`: 바탕 위 네 층(50%)을 곱하기·스크린·오버레이·차이로.
    let fx = Fixture::new();
    let (bg, fg) = ([200u8, 120, 60], [90u8, 180, 230]);
    let rgb = |c: [u8; 3]| (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2]);
    let mut project = Project::new();
    project.load_media(fx.solid("bg.mp4", rgb(bg), (320, 180)));
    project
        .apply(EditCommand::Import(fx.solid("fg.mp4", rgb(fg), (320, 180))))
        .unwrap();
    let asset = project.assets()[1].id;
    let have = project.sequence().unwrap().video_tracks().len();
    if have < 5 {
        project
            .apply(EditCommand::AddTracks {
                video: 5 - have,
                video_after: have,
                audio: 0,
                audio_after: 0,
                audio_channels: katarina_core::TrackChannels::Stereo,
            })
            .unwrap();
    }
    let quads = [
        (Blend::Multiply, (80, 45)),
        (Blend::Screen, (240, 45)),
        (Blend::Overlay, (80, 135)),
        (Blend::Difference, (240, 135)),
    ];
    for (i, (blend, (x, y))) in quads.iter().enumerate() {
        let track = project.sequence().unwrap().video_tracks()[i + 1].id;
        project
            .apply(EditCommand::Place {
                asset,
                source_in: katarina_core::Tick(0),
                frames: 60,
                at: SeqFrame(0),
                video: Some(katarina_core::PlaceTrack::Track(track)),
                audio: None,
                insert: false,
            })
            .unwrap();
        let clip = project.sequence().unwrap().video_tracks()[i + 1].clips()[0].id;
        project
            .apply(EditCommand::SetEffects {
                clip,
                effects: Effects {
                    scale: 500,
                    position: Some((x * 10, y * 10)),
                    blend: *blend,
                    ..Effects::default()
                },
                edit: EffectEdit::Opacity,
                at: SeqFrame(0),
            })
            .unwrap();
    }
    let plan = project.render_plan().unwrap();
    assert!(plan.stacks[0].covered && plan.stacks[0].layers.len() == 5);
    let out = fx.rgba_at(&plan, 10);
    for (blend, (x, y)) in quads {
        let px = out[(y as usize) * 320 + x as usize];
        let want = [0, 1, 2].map(|c| mode(blend, f64::from(bg[c]) / 255.0, f64::from(fg[c]) / 255.0) * 255.0);
        for c in 0..3 {
            assert!(
                (f64::from(px[c]) - want[c]).abs() <= 4.0,
                "{blend:?} channel {c}: {} vs {:.1}",
                px[c],
                want[c]
            );
        }
    }
}

#[test]
fn a_blend_mode_over_nothing_draws_like_normal() {
    // 곱하기 층(50%) 아래에 아무것도 없으면 층의 색 그대로(FilmCraft의 투명한 바탕), 둘레는 검정.
    let fx = Fixture::new();
    let fg = [90u8, 180, 230];
    let mut project = Project::new();
    project.load_media(fx.solid("fg.mp4", 0x5AB4E6, (320, 180)));
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: Effects {
                scale: 500,
                blend: Blend::Multiply,
                ..Effects::default()
            },
            edit: EffectEdit::Opacity,
            at: SeqFrame(0),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    assert!(!plan.stacks[0].covered);
    let out = fx.rgba_at(&plan, 10);
    let centre = out[90 * 320 + 160];
    assert!(
        centre[..3].iter().zip(fg).all(|(a, b)| a.abs_diff(b) <= 3),
        "{centre:?}"
    );
    assert!(out[5 * 320 + 5][..3].iter().all(|v| *v <= 2));
}

#[test]
fn scale_to_frame_size_off_shows_the_source_at_its_own_pixel_size() {
    // 320×180 시퀀스 위의 160×90 층: 켜져 있으면(기본) 화면을 채우고, 끄면 가운데 160×90만 덮는다. 키프레임이
    // 있는 비율(200%)도 원본 크기에 곱해 다시 화면을 채운다.
    let fx = Fixture::new();
    let (bg, fg) = ([20u8, 20, 20], [230u8, 120, 40]);
    let (mut project, clip) = two_layers(
        fx.solid("bg.mp4", 0x141414, (320, 180)),
        fx.solid("fg.mp4", 0xE67828, (160, 90)),
    );
    let near = |p: [u8; 4], c: [u8; 3]| p[..3].iter().zip(c).all(|(a, b)| a.abs_diff(b) <= 4);
    let corner_and_centre = |project: &Project| {
        let out = fx.rgba_at(&project.render_plan().unwrap(), 10);
        (out[20 * 320 + 20], out[90 * 320 + 160])
    };
    let (corner, centre) = corner_and_centre(&project);
    assert!(near(corner, fg) && near(centre, fg), "{corner:?} {centre:?}");
    project
        .apply(EditCommand::ScaleToFrame {
            clips: vec![clip],
            on: false,
        })
        .unwrap();
    let (corner, centre) = corner_and_centre(&project);
    assert!(near(corner, bg) && near(centre, fg), "{corner:?} {centre:?}");
    let out = fx.rgba_at(&project.render_plan().unwrap(), 10);
    // 원본 크기의 가장자리: 가로 [80, 240), 세로 [45, 135).
    assert!(near(out[90 * 320 + 82], fg) && near(out[90 * 320 + 77], bg));
    assert!(near(out[47 * 320 + 160], fg) && near(out[42 * 320 + 160], bg));
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: Property::Scale,
            at: SeqFrame(0),
        })
        .unwrap();
    set(
        &mut project,
        clip,
        Effects {
            scale: 2000,
            scale_to_frame: false,
            ..Effects::default()
        },
    );
    let (corner, centre) = corner_and_centre(&project);
    assert!(near(corner, fg) && near(centre, fg), "{corner:?} {centre:?}");
}

/// 합성 항목을 만들고 그 번호.
fn new_synthetic(project: &mut Project, kind: Synthetic) -> AssetId {
    project
        .apply(EditCommand::NewSynthetic {
            kind,
            name: String::new(),
            size: None,
            duration: None,
        })
        .unwrap();
    project.synthetic_items().last().unwrap().id
}

/// 보는 시퀀스의 비디오 트랙 `track`(0부터)의 `at`에 원본 `[0, frames)`를 놓고 그 클립.
fn put(project: &mut Project, asset: AssetId, track: usize, frames: i64, at: i64) -> ClipId {
    let id = project.sequence().unwrap().video_tracks()[track].id;
    project
        .apply(EditCommand::Place {
            asset,
            source_in: katarina_core::Tick(0),
            frames,
            at: SeqFrame(at),
            video: Some(katarina_core::PlaceTrack::Track(id)),
            audio: None,
            insert: false,
        })
        .unwrap();
    let track = &project.sequence().unwrap().video_tracks()[track];
    track.clip_at(SeqFrame(at)).unwrap().id
}

/// 클립에 효과 `kind`를 걸고 매개변수를 바꾼다.
fn apply_fx(project: &mut Project, clip: ClipId, kind: FxKind, changes: &[(usize, i32)]) {
    project
        .apply(EditCommand::ApplyFx {
            clips: vec![clip],
            kind,
        })
        .unwrap();
    let index = project.sequence().unwrap().clip(clip).unwrap().1.fx.len() - 1;
    let mut values = katarina_core::Fx::new(kind).values;
    for (i, v) in changes {
        values[*i] = *v;
    }
    if values != katarina_core::Fx::new(kind).values {
        project
            .apply(EditCommand::SetFx {
                clip,
                index,
                values,
                reset: false,
                at: SeqFrame(0),
            })
            .unwrap();
    }
}

fn near(px: [u8; 4], want: [u8; 3], tolerance: u8) -> bool {
    px[..3].iter().zip(want).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

#[test]
fn an_adjustment_layer_changes_everything_below_but_not_above() {
    // FilmCraft `adjustment_tests`: 빨강을 반전하면 청록, 25%면 원래 그림과 섞이고, 곱하기 100%면 검정.
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.solid("red.mp4", 0xFF0000, (320, 180)));
    let adjustment = new_synthetic(&mut project, Synthetic::Adjustment);
    let clip = put(&mut project, adjustment, 1, 60, 0);
    apply_fx(&mut project, clip, FxKind::Invert, &[]);
    let at = |p: &Project, x: usize, y: usize| fx.rgba_at(&p.render_plan().unwrap(), 10)[y * 320 + x];
    assert!(
        near(at(&project, 160, 90), [0, 255, 255], 6),
        "{:?}",
        at(&project, 160, 90)
    );

    let opacity = |project: &mut Project, opacity: i32, blend: Blend| {
        project
            .apply(EditCommand::SetEffects {
                clip,
                effects: Effects {
                    opacity,
                    blend,
                    ..Effects::default()
                },
                edit: EffectEdit::Opacity,
                at: SeqFrame(0),
            })
            .unwrap();
    };
    opacity(&mut project, 250, Blend::Normal);
    assert!(
        near(at(&project, 160, 90), [191, 64, 64], 6),
        "{:?}",
        at(&project, 160, 90)
    );
    opacity(&mut project, 1000, Blend::Multiply);
    assert!(near(at(&project, 160, 90), [0, 0, 0], 6), "{:?}", at(&project, 160, 90));
    opacity(&mut project, 1000, Blend::Normal);

    // 조정 레이어 위의 작은 파랑은 그대로다.
    let blue = new_synthetic(&mut project, Synthetic::ColorMatte { color: [0, 0, 255] });
    let top = put(&mut project, blue, 2, 60, 0);
    set(
        &mut project,
        top,
        Effects {
            scale: 250,
            ..Effects::default()
        },
    );
    assert!(
        near(at(&project, 160, 90), [0, 0, 255], 6),
        "{:?}",
        at(&project, 160, 90)
    );
    assert!(
        near(at(&project, 10, 10), [0, 255, 255], 6),
        "{:?}",
        at(&project, 10, 10)
    );

    // 왼쪽 절반 마스크: 오른쪽은 원래 빨강.
    add_mask(&mut project, clip, MaskPath::rect(0.0, 0.0, 160.0, 180.0), 0.0);
    assert!(
        near(at(&project, 40, 90), [0, 255, 255], 6),
        "{:?}",
        at(&project, 40, 90)
    );
    assert!(
        near(at(&project, 280, 90), [255, 0, 0], 6),
        "{:?}",
        at(&project, 280, 90)
    );
    // 미리 보기처럼 반 크기로 그려도 같다(효과와 마스크는 시퀀스 픽셀에 있다).
    let plan = project.render_plan().unwrap();
    let segment = plan.frame_at(SeqFrame(10)).unwrap();
    let raw = kit::run(&mut video_command(&fx.tools, &plan, &[segment], (160, 90)).unwrap());
    let half = raw.as_chunks::<4>().0;
    assert!(near(half[45 * 160 + 20], [0, 255, 255], 6), "{:?}", half[45 * 160 + 20]);
    assert!(near(half[45 * 160 + 140], [255, 0, 0], 6), "{:?}", half[45 * 160 + 140]);
}

#[test]
fn mattes_draw_their_colour_and_an_adjustment_over_nothing_stays_black() {
    let fx = Fixture::new();
    let mut project = Project::new();
    project
        .apply(EditCommand::NewSequence {
            name: "합성".into(),
            width: 320,
            height: 180,
            frame_rate: katarina_core::FrameRate::new(30, 1).unwrap(),
            sample_rate: 48_000,
        })
        .unwrap();
    let matte = new_synthetic(&mut project, Synthetic::ColorMatte { color: [200, 30, 10] });
    let clip = put(&mut project, matte, 0, 30, 0);
    let plan = project.render_plan().unwrap();
    assert!(near(fx.rgba_at(&plan, 5)[90 * 320 + 160], [200, 30, 10], 4));
    // 반으로 줄이면 둘레는 검정.
    set(
        &mut project,
        clip,
        Effects {
            scale: 500,
            ..Effects::default()
        },
    );
    let out = fx.rgba_at(&project.render_plan().unwrap(), 5);
    assert!(near(out[90 * 320 + 160], [200, 30, 10], 4) && near(out[5 * 320 + 5], [0, 0, 0], 2));
    // 반전하는 조정 레이어를 얹어도 빈 곳은 검정으로 남는다(FilmCraft의 투명한 바탕).
    let adjustment = new_synthetic(&mut project, Synthetic::Adjustment);
    let above = put(&mut project, adjustment, 1, 30, 0);
    apply_fx(&mut project, above, FxKind::Invert, &[]);
    let out = fx.rgba_at(&project.render_plan().unwrap(), 5);
    assert!(
        near(out[90 * 320 + 160], [55, 225, 245], 6),
        "{:?}",
        out[90 * 320 + 160]
    );
    assert!(near(out[5 * 320 + 5], [0, 0, 0], 2), "{:?}", out[5 * 320 + 5]);
    // 아래에 아무것도 없는 조정 레이어, 투명 비디오, 블랙 비디오는 검정.
    let empty = put(&mut project, adjustment, 1, 30, 60);
    apply_fx(&mut project, empty, FxKind::Invert, &[]);
    let clear = new_synthetic(&mut project, Synthetic::TransparentVideo);
    put(&mut project, clear, 0, 30, 100);
    let black = new_synthetic(&mut project, Synthetic::BlackVideo);
    put(&mut project, black, 0, 30, 140);
    let plan = project.render_plan().unwrap();
    for at in [70, 110, 150] {
        assert!(near(fx.rgba_at(&plan, at)[90 * 320 + 160], [0, 0, 0], 2), "{at}");
    }
    // 소스 모니터의 한 장도 그 색이다.
    let source = project.asset(matte).unwrap().clone();
    let raw = kit::run(&mut katarina_media::decode::source_frame_command(&fx.tools, &source, 7, (32, 18)).unwrap());
    assert!(near(raw.as_chunks::<4>().0[9 * 32 + 16], [200, 30, 10], 4));
}

#[test]
fn an_effect_that_follows_clip_time_runs_the_same_on_an_adjustment_layer() {
    // 스트로브(0.3초마다 0.1초)를 빨강 클립에 직접 건 것과 같은 자리의 조정 레이어에 건 것은 같은 장들이다. 클립
    // 가운데(20번째 장)부터 읽어도 클립 시간이 맞는다.
    let fx = Fixture::new();
    let strobe: &[(usize, i32)] = &[(0, 0xFF_FFFF), (1, 0), (2, 10), (3, 30)];
    let mut direct = Project::new();
    direct.load_media(fx.solid("red.mp4", 0xFF0000, (320, 180)));
    let mut adjusted = direct.clone();
    let clip = direct.sequence().unwrap().video_tracks()[0].clips()[0].id;
    apply_fx(&mut direct, clip, FxKind::StrobeLight, strobe);
    let adjustment = new_synthetic(&mut adjusted, Synthetic::Adjustment);
    let above = put(&mut adjusted, adjustment, 1, 60, 0);
    apply_fx(&mut adjusted, above, FxKind::StrobeLight, strobe);
    let centre = |p: &Project| -> Vec<[u8; 4]> {
        fx.frames(&p.render_plan().unwrap(), 20, 12)
            .iter()
            .map(|f| f[90 * 320 + 160])
            .collect()
    };
    let (want, got) = (centre(&direct), centre(&adjusted));
    assert!(want.iter().any(|p| near(*p, [255, 255, 255], 6)) && want.iter().any(|p| near(*p, [255, 0, 0], 6)));
    assert_eq!(got.len(), want.len());
    for (k, (a, b)) in want.iter().zip(&got).enumerate() {
        assert!(near(*b, [a[0], a[1], a[2]], 6), "frame {k}: {a:?} vs {b:?}");
    }
}

/// 빨강 매트를 V1에 깔고 반전하는 조정 레이어를 V2에 놓은 320×180 30fps 프로젝트와 그 조정 레이어 클립.
fn inverted_red(adjustment_at: i64, frames: i64) -> (Project, ClipId) {
    let mut project = Project::new();
    project
        .apply(EditCommand::NewSequence {
            name: "합성".into(),
            width: 320,
            height: 180,
            frame_rate: katarina_core::FrameRate::new(30, 1).unwrap(),
            sample_rate: 48_000,
        })
        .unwrap();
    let red = new_synthetic(&mut project, Synthetic::ColorMatte { color: [255, 0, 0] });
    put(&mut project, red, 0, 120, 0);
    let adjustment = new_synthetic(&mut project, Synthetic::Adjustment);
    let clip = put(&mut project, adjustment, 1, frames, adjustment_at);
    apply_fx(&mut project, clip, FxKind::Invert, &[]);
    (project, clip)
}

#[test]
fn motion_on_an_adjustment_layer_moves_the_changed_picture() {
    // FilmCraft: 50%로 줄이면 가운데만 반전되고 둘레는 원래 빨강이다(반 크기로 그려도 같다).
    let fx = Fixture::new();
    let (mut project, clip) = inverted_red(0, 60);
    set(
        &mut project,
        clip,
        Effects {
            scale: 500,
            ..Effects::default()
        },
    );
    let plan = project.render_plan().unwrap();
    let out = fx.rgba_at(&plan, 10);
    assert!(near(out[90 * 320 + 160], [0, 255, 255], 6), "{:?}", out[90 * 320 + 160]);
    assert!(near(out[10 * 320 + 10], [255, 0, 0], 6), "{:?}", out[10 * 320 + 10]);
    let segment = plan.frame_at(SeqFrame(10)).unwrap();
    let raw = kit::run(&mut video_command(&fx.tools, &plan, &[segment], (160, 90)).unwrap());
    let half = raw.as_chunks::<4>().0;
    assert!(near(half[45 * 160 + 80], [0, 255, 255], 6) && near(half[5 * 160 + 5], [255, 0, 0], 6));
    // 오른쪽으로 옮기면 왼쪽 위는 빨강, 오른쪽 아래는 청록.
    set(
        &mut project,
        clip,
        Effects {
            position: Some((2400, 1350)),
            ..Effects::default()
        },
    );
    let out = fx.rgba_at(&project.render_plan().unwrap(), 10);
    assert!(near(out[60 * 320 + 60], [255, 0, 0], 6), "{:?}", out[60 * 320 + 60]);
    assert!(
        near(out[150 * 320 + 280], [0, 255, 255], 6),
        "{:?}",
        out[150 * 320 + 280]
    );
    // 키프레임으로 움직여도 같다(비율 50%에서 52%로).
    let half = Effects {
        scale: 500,
        ..Effects::default()
    };
    set(&mut project, clip, half);
    project
        .apply(EditCommand::ToggleAnimation {
            clip,
            property: Property::Scale,
            at: SeqFrame(0),
        })
        .unwrap();
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: Effects { scale: 520, ..half },
            edit: EffectEdit::Motion,
            at: SeqFrame(59),
        })
        .unwrap();
    assert!(
        project
            .render_plan()
            .unwrap()
            .animations
            .iter()
            .any(|a| a.changes_picture())
    );
    let out = fx.rgba_at(&project.render_plan().unwrap(), 30);
    assert!(near(out[90 * 320 + 160], [0, 255, 255], 6), "{:?}", out[90 * 320 + 160]);
    assert!(near(out[10 * 320 + 10], [255, 0, 0], 6), "{:?}", out[10 * 320 + 10]);
}

#[test]
fn a_dissolve_fades_an_adjustment_layers_effects_in_out_and_across() {
    // FilmCraft: 조정 레이어 끝의 디졸브는 효과를 서서히 넣고 뺀다. 30프레임 디졸브의 가운데는 반반이다.
    let fx = Fixture::new();
    let (mut project, clip) = inverted_red(0, 90);
    project
        .apply(EditCommand::ApplyTransition {
            kind: katarina_core::TransitionKind::CrossDissolve,
            at: SeqFrame(0),
            clips: vec![clip],
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    let centre = |at: i64| fx.rgba_at(&plan, at)[90 * 320 + 160];
    assert!(near(centre(0), [255, 0, 0], 12), "{:?}", centre(0));
    assert!(near(centre(15), [128, 128, 128], 8), "{:?}", centre(15));
    assert!(near(centre(45), [0, 255, 255], 6), "{:?}", centre(45));
    assert!(near(centre(75), [128, 128, 128], 8), "{:?}", centre(75));

    // 파랑에서 조정 레이어로 가는 디졸브의 가운데는 파랑 반, 반전한 빨강(청록) 반.
    let (mut project, clip) = inverted_red(24, 48);
    let blue = new_synthetic(&mut project, Synthetic::ColorMatte { color: [0, 0, 255] });
    let first = put(&mut project, blue, 1, 24, 0);
    project
        .apply(EditCommand::PlaceTransition {
            kind: katarina_core::TransitionKind::CrossDissolve,
            clip: first,
            edge: katarina_core::Edge::Out,
            align: katarina_core::Align::Center,
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    let centre = |at: i64| fx.rgba_at(&plan, at)[90 * 320 + 160];
    assert!(near(centre(24), [0, 128, 255], 8), "{:?}", centre(24));
    assert!(near(centre(50), [0, 255, 255], 6), "{:?}", centre(50));
    // 전환 내내 파랑 성분은 그대로다(파랑도 청록도 파랑이 가득하다). 이어서 읽어도 장 수가 맞는다.
    let _ = clip;
    let frames = fx.frames(&plan, 10, 20);
    assert_eq!(frames.len(), 20);
    assert!(
        frames.iter().all(|f| f[90 * 320 + 160][2] >= 240),
        "the blue channel stays"
    );
}

/// 320×180 30fps 시퀀스에 `kind` 합성 항목을 V1·A1의 0프레임에 `frames`장 놓은 프로젝트.
fn generated(kind: Synthetic, frames: i64) -> Project {
    let mut project = Project::new();
    project
        .apply(EditCommand::NewSequence {
            name: "생성".into(),
            width: 320,
            height: 180,
            frame_rate: katarina_core::FrameRate::new(30, 1).unwrap(),
            sample_rate: 48_000,
        })
        .unwrap();
    let item = new_synthetic(&mut project, kind);
    let seq = project.sequence().unwrap();
    let (video, audio) = (seq.video_tracks()[0].id, seq.audio_tracks()[0].id);
    project
        .apply(EditCommand::Place {
            asset: item,
            source_in: katarina_core::Tick(0),
            frames,
            at: SeqFrame(0),
            video: Some(katarina_core::PlaceTrack::Track(video)),
            audio: Some(katarina_core::PlaceTrack::Track(audio)),
            insert: false,
        })
        .unwrap();
    project
}

/// 계획의 `from`부터 들리는 소리의 왼쪽 채널.
fn left(fx: &Fixture, plan: &RenderPlan, from: i64) -> Vec<f32> {
    let raw = kit::f32_samples(&kit::run(
        &mut audio_command(&fx.tools, plan, SeqFrame(from), 48_000).unwrap(),
    ));
    raw.chunks(2).map(|c| c[0]).collect()
}

fn rms(samples: &[f32]) -> f64 {
    (samples.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / samples.len().max(1) as f64).sqrt()
}

#[test]
fn bars_and_tone_draw_hd_bars_and_a_one_kilohertz_tone_at_minus_twenty() {
    let fx = Fixture::new();
    let project = generated(Synthetic::BarsAndTone, 60);
    assert_eq!(
        project.sequence().unwrap().audio_tracks()[0].clips().len(),
        1,
        "the tone is placed too"
    );
    let plan = project.render_plan().unwrap();
    // 320 너비: 옆 칸 40, 바 너비 34.3. 윗줄은 105까지, 맨 아래는 PLUGE.
    for at in [0, 45] {
        let out = fx.rgba_at(&plan, at);
        for (p, want) in [
            ((20, 50), [104, 104, 104]),
            ((60, 50), [191, 191, 191]),
            ((100, 50), [191, 191, 0]),
            ((260, 50), [0, 0, 191]),
            ((150, 170), [255, 255, 255]),
        ] {
            let px = out[p.1 * 320 + p.0];
            assert!(near(px, want, 6), "{at} {p:?} {px:?}");
        }
    }
    // 1 kHz −20 dBFS: 최고 0.1, 실효값 0.0707, 1초에 2000번 0을 지난다. 중간부터 들어도 같다.
    for from in [0, 30] {
        let tone = left(&fx, &plan, from);
        let second = &tone[..48_000];
        let peak = second.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.1).abs() < 0.002, "{peak}");
        assert!((rms(second) - 0.1 / 2f64.sqrt()).abs() < 0.002, "{}", rms(second));
        let crossings = second.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        assert!((1990..=2010).contains(&crossings), "{crossings}");
    }
}

#[test]
fn the_counting_leader_sweeps_counts_and_beeps_each_second() {
    let fx = Fixture::new();
    let project = generated(Synthetic::CountingLeader, 90);
    let plan = project.render_plan().unwrap();
    // 반 초마다 바늘이 반 바퀴: 오른쪽 위는 어둡고 왼쪽 위는 밝다. 1.5초(중간부터 읽기)도 같다.
    let at15 = fx.rgba_at(&plan, 15);
    let at45 = fx.rgba_at(&plan, 45);
    for out in [&at15, &at45] {
        assert!(
            near(out[40 * 320 + 190], [140, 140, 140], 6),
            "{:?}",
            out[40 * 320 + 190]
        );
        assert!(
            near(out[40 * 320 + 130], [198, 198, 198], 6),
            "{:?}",
            out[40 * 320 + 130]
        );
        assert!(near(out[5 * 320 + 5], [51, 51, 51], 6), "{:?}", out[5 * 320 + 5]);
    }
    let centre = |out: &[[u8; 4]]| -> Vec<[u8; 4]> {
        (60..120)
            .flat_map(|y| (140..180).map(move |x| out[y * 320 + x]))
            .collect()
    };
    assert_ne!(centre(&at15), centre(&at45), "8 then 7");
    // 이어서 읽어도 같다.
    let run = fx.frames(&plan, 40, 10);
    assert_eq!(run.len(), 10);
    assert!(near(run[5][40 * 320 + 190], [140, 140, 140], 6));
    // 매초 첫 프레임(1/30초 = 1600샘플) 동안만 삑.
    for from in [0, 30] {
        let sound = left(&fx, &plan, from);
        assert!(
            (rms(&sound[100..1500]) - 0.1 / 2f64.sqrt()).abs() < 0.003,
            "{}",
            rms(&sound[100..1500])
        );
        assert!(rms(&sound[1700..47_900]) < 0.001, "{}", rms(&sound[1700..47_900]));
        assert!(rms(&sound[48_100..49_500]) > 0.06);
    }
    // 위에 반전하는 조정 레이어를 얹으면(층으로 읽는다) 바늘 자리가 뒤집힌다.
    let mut project = project;
    let adjustment = new_synthetic(&mut project, Synthetic::Adjustment);
    let clip = put(&mut project, adjustment, 1, 90, 0);
    apply_fx(&mut project, clip, FxKind::Invert, &[]);
    let out = fx.rgba_at(&project.render_plan().unwrap(), 45);
    assert!(
        near(out[40 * 320 + 190], [115, 115, 115], 6),
        "{:?}",
        out[40 * 320 + 190]
    );
    assert!(near(out[40 * 320 + 130], [57, 57, 57], 6), "{:?}", out[40 * 320 + 130]);
}

/// V1 파랑, V2 `top`(0–120), V3 `matte`(0–120, 숨김)를 놓은 320×180 프로젝트와 V2 클립.
fn over_matte(fx: &Fixture, top: MediaInfo, matte: MediaInfo) -> (Project, ClipId) {
    let (mut project, clip) = two_layers(fx.solid("blue.mp4", 0x0000FF, (320, 180)), top);
    project.apply(EditCommand::Import(matte)).unwrap();
    let asset = project.assets().last().unwrap().id;
    put(&mut project, asset, 2, 120, 0);
    let v3 = project.sequence().unwrap().video_tracks()[2].id;
    project
        .apply(EditCommand::Track {
            track: v3,
            change: katarina_core::TrackChange::Enable(false),
        })
        .unwrap();
    (project, clip)
}

#[test]
fn a_track_matte_shows_the_layer_where_the_hidden_track_has_alpha_or_light() {
    // FilmCraft `track_matte`: 매트 알파는 매트 트랙의 투명도, 매트 루마는 곱한 선형 빛의 휘도를 인코딩한 값을 층의
    // 투명도에 곱한다. 매트는 가운데 160픽셀 폭의 흰 그림(양옆은 투명)이다.
    let fx = Fixture::new();
    let red = fx.solid("red.mp4", 0xFF0000, (320, 180));
    let white = fx.solid("white.mp4", 0xFFFFFF, (160, 180));
    let at = |plan: &RenderPlan, x: usize| fx.rgba_at(plan, 10)[90 * 320 + x];
    let (mut project, clip) = over_matte(&fx, red.clone(), white.clone());
    apply_fx(&mut project, clip, FxKind::TrackMatteKey, &[(0, 3)]);
    let plan = project.render_plan().unwrap();
    assert!(near(at(&plan, 160), [255, 0, 0], 4), "{:?}", at(&plan, 160));
    assert!(near(at(&plan, 20), [0, 0, 255], 4), "{:?}", at(&plan, 20));
    assert!(near(at(&plan, 300), [0, 0, 255], 4), "{:?}", at(&plan, 300));
    // 반전하면 반대다.
    let (mut project, clip) = over_matte(&fx, red.clone(), white);
    apply_fx(&mut project, clip, FxKind::TrackMatteKey, &[(0, 3), (2, 1)]);
    let plan = project.render_plan().unwrap();
    assert!(near(at(&plan, 160), [0, 0, 255], 4), "{:?}", at(&plan, 160));
    assert!(near(at(&plan, 20), [255, 0, 0], 4), "{:?}", at(&plan, 20));
    // 매트 루마: 회색 0x80은 선형 빛 0.216, 인코딩하면 0.502라 빨강이 반쯤 비친다.
    let grey = fx.solid("grey.mp4", 0x808080, (320, 180));
    let (mut project, clip) = over_matte(&fx, red, grey);
    apply_fx(&mut project, clip, FxKind::TrackMatteKey, &[(0, 3), (1, 1)]);
    let plan = project.render_plan().unwrap();
    assert!(near(at(&plan, 160), [128, 0, 127], 4), "{:?}", at(&plan, 160));
}

#[test]
fn a_gradient_wipe_reveals_by_the_light_of_another_track_or_its_own() {
    // FilmCraft `gradient_wipe`: 그레이디언트 g가 완료보다 낮은 곳이 사라진다. 회색 0x80의 g는 0.502다.
    let fx = Fixture::new();
    let red = fx.solid("red.mp4", 0xFF0000, (320, 180));
    let grey = fx.solid("grey.mp4", 0x808080, (320, 180));
    let centre = |plan: &RenderPlan| fx.rgba_at(plan, 10)[90 * 320 + 160];
    let wiped = |completion: i32, softness: i32, layer: i32, invert: i32| {
        let (mut project, clip) = over_matte(&fx, red.clone(), grey.clone());
        apply_fx(
            &mut project,
            clip,
            FxKind::GradientWipeLegacy,
            &[(0, completion), (1, softness), (2, layer), (4, invert)],
        );
        centre(&project.render_plan().unwrap())
    };
    assert!(near(wiped(400, 0, 3, 0), [255, 0, 0], 4));
    assert!(near(wiped(600, 0, 3, 0), [0, 0, 255], 4));
    // 반전하면 g는 0.498: 40%에서도 보이고, 부드러움 20%·완료 50%면 (0.502 − 0.6 + 0.2)/0.2 = 0.51만큼 보인다.
    assert!(near(wiped(400, 0, 3, 1), [255, 0, 0], 4));
    let soft = wiped(500, 200, 3, 0);
    assert!(near(soft, [130, 0, 125], 5), "{soft:?}");
    // 레이어가 없으면 층 자신(빨강: 휘도 0.2126, g = 0.498)을 읽는다.
    assert!(near(wiped(400, 0, 0, 0), [255, 0, 0], 4));
    assert!(near(wiped(600, 0, 0, 0), [0, 0, 255], 4));
}

#[test]
fn a_compound_blur_blurs_where_the_map_track_is_bright() {
    // FilmCraft `compound`: 맵이 흰 가운데는 최대 흐림(표준 편차 10픽셀)으로 흐리고, 투명한 양옆은 그대로다.
    let fx = Fixture::new();
    let stripes = fx.path("stripes.mov");
    kit::run(
        Command::new(&fx.tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=c=black:s=320x180:r=30:d=4,format=rgb24,geq=r='255*lt(mod(X,8),4)':g='255*lt(mod(X,8),4)':b='255*lt(mod(X,8),4)'")
            .args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"])
            .arg(&stripes),
    );
    let stripes = probe(&fx.tools, &stripes).unwrap();
    let white = fx.solid("white.mp4", 0xFFFFFF, (160, 180));
    let (mut project, clip) = over_matte(&fx, stripes, white);
    apply_fx(&mut project, clip, FxKind::CompoundBlur, &[(0, 3)]);
    let plan = project.render_plan().unwrap();
    let frame = fx.rgba_at(&plan, 10);
    let spread = |from: usize| {
        let row = &frame[90 * 320 + from..90 * 320 + from + 8];
        let (lo, hi) = row.iter().fold((255, 0), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
        hi - lo
    };
    // 가운데는 줄무늬가 거의 사라지고(평균 회색 근처), 양옆은 검정과 흰색 그대로다.
    assert!(spread(156) < 12, "centre {}", spread(156));
    assert!(
        near(frame[90 * 320 + 160], [128, 128, 128], 12),
        "{:?}",
        frame[90 * 320 + 160]
    );
    assert!(spread(8) > 240, "side {}", spread(8));
    // 맵이 없으면 층 자신의 밝기: 흰 줄은 최대로 흐려 회색이 되고, 검은 줄(맵 0)은 그대로 검다.
    let (mut project, clip) = over_matte(
        &fx,
        probe(&fx.tools, &fx.path("stripes.mov")).unwrap(),
        fx.solid("w.mp4", 0xFFFFFF, (160, 180)),
    );
    apply_fx(&mut project, clip, FxKind::CompoundBlur, &[]);
    let frame = fx.rgba_at(&project.render_plan().unwrap(), 10);
    let row = &frame[90 * 320 + 100..90 * 320 + 108];
    let (lo, hi) = row.iter().fold((255, 0), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
    assert!(lo < 10 && (90..=170).contains(&hi), "{lo} {hi}");
}

#[test]
fn a_track_matte_works_through_a_dissolve_and_on_continued_reads() {
    // 디졸브 중인 클립에도 매트가 걸린다: 가운데는 흰 매트 안이라 빨강이 서서히, 양옆은 내내 파랑이다.
    let fx = Fixture::new();
    let red = fx.solid("red.mp4", 0xFF0000, (320, 180));
    let white = fx.solid("white.mp4", 0xFFFFFF, (160, 180));
    let (mut project, clip) = over_matte(&fx, red, white);
    apply_fx(&mut project, clip, FxKind::TrackMatteKey, &[(0, 3)]);
    project
        .apply(EditCommand::ApplyTransition {
            kind: katarina_core::TransitionKind::CrossDissolve,
            at: SeqFrame(0),
            clips: vec![clip],
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    // 디졸브(0–30)를 이어서 읽는다.
    let frames = fx.frames(&plan, 0, 30);
    assert_eq!(frames.len(), 30);
    let middle = frames[15][90 * 320 + 160];
    assert!(near(middle, [128, 0, 127], 10), "{middle:?}");
    assert!(
        frames.iter().all(|f| near(f[90 * 320 + 20], [0, 0, 255], 4)),
        "the sides stay blue"
    );
    // 중간부터 읽어도 같은 자리다.
    let late = fx.frames(&plan, 20, 5);
    let [r, g, b, _] = frames[20][90 * 320 + 160];
    assert!(near(late[0][90 * 320 + 160], [r, g, b], 3));
    let after = fx.rgba_at(&plan, 35)[90 * 320 + 160];
    assert!(near(after, [255, 0, 0], 4), "{after:?}");
}

#[test]
fn interpret_footage_reads_grey_as_s_log3_and_undo_reads_the_file_again() {
    // 8비트 비디오 범위의 Y 105는 10비트 코드 약 420, S-Log3의 18% 회색이다. 파일대로(Rec. 709)면 RGB 104
    // 근처, S-Log3로 해석하면 18% 회색을 SDR로 그려 sRGB로 약 118이다. 회색은 회색으로 남는다.
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.solid("grey.mp4", 0x686868, (320, 180)));
    let asset = project.assets()[0].id;
    let centre = |project: &Project| fx.rgba_at(&project.render_plan().unwrap(), 10)[90 * 320 + 160];
    let grey = |p: [u8; 4]| p[0].abs_diff(p[1]) <= 3 && p[1].abs_diff(p[2]) <= 3;
    let file = centre(&project);
    assert!(grey(file) && file[1].abs_diff(104) <= 4, "{file:?}");
    project
        .apply(EditCommand::InterpretFootage {
            items: vec![asset],
            color_space: Some(ColorSpace::SLog3SGamut3Cine),
        })
        .unwrap();
    let log = centre(&project);
    assert!(grey(log) && log[1].abs_diff(118) <= 5, "{log:?}");
    project.undo().unwrap();
    assert_eq!(centre(&project), file);
}
