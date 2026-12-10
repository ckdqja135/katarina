//! 클립의 장들을 분석하는 효과(워프 안정기, 자동 리프레임, 자동 정렬)를 실제 FFmpeg로 그려 본다. 분석은 그리기
//! 전에 `video_command`가 한다.

use std::path::Path;
use std::process::Command;

use katarina_core::{EditCommand, Fx, FxKind, MediaInfo, Project, RenderPlan, SeqFrame};
use katarina_media::decode::video_command;
use katarina_media::{FfmpegTools, probe};
use katarina_testkit as kit;

struct Fixture {
    dir: tempfile::TempDir,
    tools: FfmpegTools,
}

impl Fixture {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            tools: kit::tools(),
        }
    }

    /// `filter`(lavfi)로 만든 `name` 파일. 영상은 무손실 30fps, `.png`는 한 장.
    fn media(&self, name: &str, filter: &str) -> MediaInfo {
        let path = self.dir.path().join(name);
        let mut cmd = Command::new(&self.tools.ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", filter]);
        if Path::new(name).extension().is_some_and(|e| e == "png") {
            cmd.args(["-frames:v", "1"]);
        } else {
            cmd.args(["-c:v", "libx264", "-qp", "0", "-pix_fmt", "yuv444p"]);
        }
        kit::run(cmd.arg(&path));
        probe(&self.tools, &path).unwrap()
    }

    /// `info` 클립 하나에 효과 `kind`(`changes`만 바꾼 것)를 건 계획. `frame`이면 시퀀스 크기를 그것으로 바꾼다.
    fn plan(&self, info: &MediaInfo, kind: Option<(FxKind, &[(usize, i32)])>, frame: Option<(u32, u32)>) -> RenderPlan {
        let mut project = Project::new();
        project.load_media(info.clone());
        if let Some((width, height)) = frame {
            project
                .apply(EditCommand::SequenceSettings {
                    name: "시퀀스".into(),
                    width,
                    height,
                    sample_rate: 48_000,
                    scale_motion: false,
                    sdr: Default::default(),
                })
                .unwrap();
        }
        let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
        if let Some((kind, changes)) = kind {
            project
                .apply(EditCommand::ApplyFx {
                    clips: vec![clip],
                    kind,
                })
                .unwrap();
            let mut values = Fx::new(kind).values;
            for (i, v) in changes {
                values[*i] = *v;
            }
            if !changes.is_empty() {
                project
                    .apply(EditCommand::SetFx {
                        clip,
                        index: 0,
                        values,
                        reset: false,
                        at: SeqFrame(0),
                    })
                    .unwrap();
            }
        }
        project.render_plan().unwrap()
    }

    /// 계획의 `at` 한 장(`size` 크기의 RGBA).
    fn frame(&self, plan: &RenderPlan, at: i64, size: (u32, u32)) -> Vec<u8> {
        let segment = plan.frame_at(SeqFrame(at)).unwrap();
        kit::run(&mut video_command(&self.tools, plan, &[segment], size).unwrap())
    }
}

/// `(x, y)` 픽셀의 RGB.
fn px(raw: &[u8], w: u32, (x, y): (u32, u32)) -> [u8; 3] {
    let i = ((y * w + x) * 4) as usize;
    [raw[i], raw[i + 1], raw[i + 2]]
}

/// 두 그림의 `[x0, x1) × [y0, y1)` 안 빨강의 가장 큰 차이.
fn largest_difference(a: &[u8], b: &[u8], w: u32, (x0, x1, y0, y1): (u32, u32, u32, u32)) -> u8 {
    let mut most = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            most = most.max(px(a, w, (x, y))[0].abs_diff(px(b, w, (x, y))[0]));
        }
    }
    most
}

/// 매끈한 무늬를 장마다 가로로 0, 6, 0, 6…픽셀 옮겨 자른 160×90 1초.
const JITTER: &str = "color=c=black:s=200x130:r=30:d=1,format=rgb24,\
    geq=r='128+70*sin(X/4)*cos(Y/5)':g='128+60*sin((X+2*Y)/6)':b='128+50*cos((2*X-Y)/5)',\
    crop=160:90:'20+6*mod(n,2)':20";

#[test]
fn the_warp_stabilizer_holds_a_jittering_picture_still() {
    let fx = Fixture::new();
    let info = fx.media("jitter.mov", JITTER);
    let size = (160, 90);
    let inside = (12, 148, 8, 82);
    let plain = fx.plan(&info, None, None);
    assert!(largest_difference(&fx.frame(&plain, 0, size), &fx.frame(&plain, 1, size), 160, inside) > 60);
    // 모션 없음, 위치만, 안정화만: 모든 장이 평균 자리(3픽셀)로 간다. 0번 장은 왼쪽으로 옮겨 오른쪽 끝이 빈다.
    let still = [(0, 1), (2, 0), (4, 0)];
    let plan = fx.plan(&info, Some((FxKind::WarpStabilizer, &still)), None);
    let (a, b) = (fx.frame(&plan, 0, size), fx.frame(&plan, 1, size));
    let d = largest_difference(&a, &b, 160, inside);
    assert!(d <= 6, "{d}");
    assert_eq!(px(&a, 160, (158, 45)), [0, 0, 0]);
    assert_ne!(px(&b, 160, (158, 45)), [0, 0, 0]);
    // 가장자리 합성: 빈 곳을 가장자리를 늘린 그림으로 채운다.
    let plan = fx.plan(&info, Some((FxKind::WarpStabilizer, &[(0, 1), (2, 0), (4, 3)])), None);
    let edge = px(&fx.frame(&plan, 0, size), 160, (158, 45));
    assert_ne!(edge, [0, 0, 0]);
    // 자동 비율(기본 프레이밍): 3픽셀 옮김을 가리게 160/154쯤 키워 가장자리가 비지 않는다.
    let plan = fx.plan(&info, Some((FxKind::WarpStabilizer, &[(0, 1), (2, 0)])), None);
    let (a, b) = (fx.frame(&plan, 0, size), fx.frame(&plan, 1, size));
    assert_ne!(px(&a, 160, (159, 45)), [0, 0, 0]);
    assert_ne!(px(&b, 160, (0, 45)), [0, 0, 0]);
    assert!(largest_difference(&a, &b, 160, inside) <= 8);
}

/// 오른쪽(130, 45) 둘레만 무늬가 있는 회색 16:9 1초.
const SUBJECT: &str = "color=c=black:s=160x90:r=30:d=1,format=rgb24,\
    geq=r='if(lt(hypot(X-130,Y-45),15),128+100*sin(X*1.3)*cos(Y*1.1),90)':\
    g='if(lt(hypot(X-130,Y-45),15),128+100*cos(X*0.9)*sin(Y*1.7),90)':b=90";

#[test]
fn auto_reframe_fills_a_vertical_sequence_around_the_subject() {
    let fx = Fixture::new();
    let info = fx.media("subject.mov", SUBJECT);
    let size = (90, 160);
    // 효과가 없으면 16:9가 9:16 화면 가운데의 띠다.
    let plain = fx.plan(&info, None, Some(size));
    assert_eq!(px(&fx.frame(&plain, 10, size), 90, (45, 5)), [0, 0, 0]);
    let plan = fx.plan(&info, Some((FxKind::AutoReframe, &[])), Some(size));
    let raw = fx.frame(&plan, 10, size);
    // 화면을 다 채우고(위쪽도 회색이다), 가운데에 무늬가 온다.
    assert!(
        px(&raw, 90, (45, 5)).iter().all(|v| v.abs_diff(90) <= 3),
        "{:?}",
        px(&raw, 90, (45, 5))
    );
    let centre: Vec<[u8; 3]> = (60..100).map(|y| px(&raw, 90, (45, y))).collect();
    assert!(centre.iter().any(|p| p[0].abs_diff(90) > 40), "{centre:?}");
    // 같은 종횡비면 아무것도 하지 않는다(무게 중심이 가운데가 아니어도 화면이 그대로 꽉 차 있다).
    let same = fx.plan(&info, Some((FxKind::AutoReframe, &[])), None);
    let plain = fx.plan(&info, None, None);
    assert_eq!(fx.frame(&same, 10, (160, 90)), fx.frame(&plain, 10, (160, 90)));
}

#[test]
fn auto_align_moves_the_visible_box() {
    let fx = Fixture::new();
    // 투명도가 없는 원본: 그림 전체가 상자라 왼쪽 정렬은 여백만큼 옮긴다.
    let grey = fx.media("grey.mov", "color=c=gray:s=64x36:r=30:d=1");
    let plan = fx.plan(&grey, Some((FxKind::AutoAlign, &[(0, 1), (1, 0), (2, 100)])), None);
    let raw = fx.frame(&plan, 0, (64, 36));
    assert_eq!(px(&raw, 64, (9, 18)), [0, 0, 0]);
    assert_ne!(px(&raw, 64, (10, 18)), [0, 0, 0]);
    // 투명한 그림 위의 흰 사각형(10–20, 10–20)은 가운데(27–37, 13–23)로 간다.
    let square = fx.media(
        "square.png",
        "color=c=black@0:s=64x36,format=rgba,geq=r=255:g=255:b=255:a='255*between(X,10,19)*between(Y,10,19)'",
    );
    let plan = fx.plan(&square, Some((FxKind::AutoAlign, &[])), None);
    let raw = fx.frame(&plan, 0, (64, 36));
    assert_eq!(px(&raw, 64, (15, 15)), [0, 0, 0]);
    assert_eq!(px(&raw, 64, (27, 13)), [255, 255, 255]);
    assert_eq!(px(&raw, 64, (36, 22)), [255, 255, 255]);
    assert_eq!(px(&raw, 64, (37, 18)), [0, 0, 0]);
    // 위쪽 정렬, 가로는 그대로.
    let plan = fx.plan(&square, Some((FxKind::AutoAlign, &[(0, 0), (1, 1)])), None);
    let raw = fx.frame(&plan, 0, (64, 36));
    assert_eq!(px(&raw, 64, (10, 0)), [255, 255, 255]);
    assert_eq!(px(&raw, 64, (10, 10)), [0, 0, 0]);
}

#[test]
fn analysing_a_clip_reports_its_progress() {
    use std::sync::{Arc, Mutex};
    // 분석을 시작하고 끝낼 때마다 그때의 진행을 적는다(이 시험들 가운데 여기서만 정한다).
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    katarina_media::analysis::on_change(move || {
        record.lock().unwrap().push(katarina_media::analysis::progress());
    });
    let fx = Fixture::new();
    let info = fx.media("progress.mov", SUBJECT);
    let plan = fx.plan(&info, Some((FxKind::AutoReframe, &[(4, 1)])), None);
    fx.frame(&plan, 0, (160, 90));
    let seen = seen.lock().unwrap();
    // 시작할 때는 읽을 장 수(30장 이상, 다른 시험의 분석이 함께 돌 수 있다)가 보이고, 끝날 때 한 번 더 부른다.
    assert!(seen.len() >= 2, "{seen:?}");
    assert!(
        seen.iter().flatten().any(|(read, total)| *total >= 30 && read <= total),
        "{seen:?}"
    );
}
