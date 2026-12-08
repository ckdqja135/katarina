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
    Blend, ClipId, EditCommand, EffectEdit, Effects, MediaInfo, Project, Property, RenderPlan, SeqFrame,
};
use katarina_media::decode::video_command;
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
            if ["mask-", "blend-", "dissolve-"].iter().any(|p| text.starts_with(p)) {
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
