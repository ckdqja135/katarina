//! 실제 FFmpeg로 채널 맵(클립이 고른 원본 채널, 모노로 분리)과 트랙 믹서(볼륨, 팬, 음소거, 믹스 볼륨, 트랙
//! 키프레임)를 표본 단위로 잰다. 값은 FilmCraft(`crates/render/src/audio.rs`, `mixer.rs`)의 식과 맞춘다.

use std::path::PathBuf;
use std::process::Command;

use katarina_core::{
    AudioChannels, AutomationMode, ChannelMap, ClipId, EditCommand, Lane, MediaInfo, PlaceTrack, Project, RenderPlan,
    SeqFrame, Strip, Tick, TrackChange, TrackChannels, TrackId,
};
use katarina_media::decode::audio_command;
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

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// `aevalsrc` 식(채널마다 `|`로 나눈 것)과 채널 배치로 만든 48kHz 소리 파일(32비트 실수 WAV).
    fn sound(&self, name: &str, exprs: &str, layout: &str, seconds: u32) -> MediaInfo {
        let path = self.path(name);
        kit::run(
            Command::new(&self.tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("aevalsrc='{exprs}':s=48000:d={seconds}:c={layout}"))
                .args(["-c:a", "pcm_f32le"])
                .arg(&path),
        );
        probe(&self.tools, &path).unwrap()
    }

    /// 계획의 소리를 `from`부터 끝까지 48kHz 스테레오로(왼쪽, 오른쪽).
    fn audio(&self, plan: &RenderPlan, from: SeqFrame) -> (Vec<f32>, Vec<f32>) {
        let raw = kit::f32_samples(&kit::run(&mut audio_command(&self.tools, plan, from, 48_000).unwrap()));
        let pairs = raw.as_chunks::<2>().0;
        (
            pairs.iter().map(|p| p[0]).collect(),
            pairs.iter().map(|p| p[1]).collect(),
        )
    }

    /// 계획의 소리를 처음부터, `seconds`초 자리의 (왼쪽, 오른쪽).
    fn at(&self, plan: &RenderPlan, seconds: f64) -> (f32, f32) {
        let (l, r) = self.audio(plan, SeqFrame(0));
        let i = (seconds * 48_000.0) as usize;
        (l[i], r[i])
    }
}

fn close(got: (f32, f32), want: (f32, f32)) -> bool {
    (got.0 - want.0).abs() < 1e-4 && (got.1 - want.1).abs() < 1e-4
}

/// A1의 첫 클립.
fn audio_clip(project: &Project) -> ClipId {
    project.sequence().unwrap().audio_tracks()[0].clips()[0].id
}

#[test]
fn clips_play_the_source_channels_they_picked() {
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.sound("quad.wav", "0.1|0.2|0.3|0.4", "4.0", 2));
    let clip = audio_clip(&project);
    let pick = |project: &mut Project, channels: &[u16]| {
        project
            .apply(EditCommand::SetClipChannels {
                clips: vec![clip],
                channels: channels.to_vec(),
            })
            .unwrap();
        fx.at(&project.render_plan().unwrap(), 1.0)
    };
    // 한 채널은 양쪽에 그대로.
    let got = pick(&mut project, &[2]);
    assert!(close(got, (0.3, 0.3)), "{got:?}");
    // 둘은 왼쪽·오른쪽.
    let got = pick(&mut project, &[3, 1]);
    assert!(close(got, (0.4, 0.2)), "{got:?}");
    // 없는 채널은 0번.
    let got = pick(&mut project, &[9]);
    assert!(close(got, (0.1, 0.1)), "{got:?}");

    // 여섯을 고르면 BS.775로 접는다(7.1 원본의 뒤 여섯: L R C LFE Ls Rs 자리).
    project.load_media(fx.sound("eight.wav", "0.9|0.9|0.1|0.2|0.3|0.5|0.05|0.07", "7.1", 2));
    let clip = audio_clip(&project);
    project
        .apply(EditCommand::SetClipChannels {
            clips: vec![clip],
            channels: vec![2, 3, 4, 5, 6, 7],
        })
        .unwrap();
    let got = fx.at(&project.render_plan().unwrap(), 1.0);
    let k = std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        close(got, (0.1 + k * 0.3 + k * 0.05, 0.2 + k * 0.3 + k * 0.07)),
        "{got:?}"
    );
}

#[test]
fn a_mono_map_places_left_and_right_on_their_own_tracks() {
    let fx = Fixture::new();
    let mut project = Project::new();
    project.load_media(fx.sound("first.wav", "0|0", "stereo", 2));
    project
        .apply(EditCommand::Import(fx.sound("pair.wav", "0.1|0.3", "stereo", 1)))
        .unwrap();
    let pair = project.assets().last().unwrap().id;
    project
        .apply(EditCommand::SetChannelMap {
            asset: pair,
            map: Some(ChannelMap::for_format(AudioChannels::Mono, 2)),
        })
        .unwrap();
    let seq = project.sequence().unwrap();
    let (a1, a2) = (seq.audio_tracks()[0].id, seq.audio_tracks()[1].id);
    project
        .apply(EditCommand::Place {
            asset: pair,
            source_in: Tick(0),
            frames: 10,
            at: SeqFrame(0),
            video: None,
            audio: Some(PlaceTrack::Track(a1)),
            insert: false,
        })
        .unwrap();
    // A1은 왼쪽(0.1)을 양쪽에, A2는 오른쪽(0.3)을 양쪽에: 더하면 0.4.
    let got = fx.at(&project.render_plan().unwrap(), 0.1);
    assert!(close(got, (0.4, 0.4)), "{got:?}");
    project
        .apply(EditCommand::Track {
            track: a2,
            change: TrackChange::Mute(true),
        })
        .unwrap();
    let got = fx.at(&project.render_plan().unwrap(), 0.1);
    assert!(close(got, (0.1, 0.1)), "{got:?}");

    // 모노로 분리한 오른쪽 항목도 오른쪽만 양쪽에.
    project
        .apply(EditCommand::BreakoutToMono { assets: vec![pair] })
        .unwrap();
    let right = project.assets().last().unwrap().id;
    let a3 = project.sequence().unwrap().audio_tracks()[2].id;
    project
        .apply(EditCommand::Place {
            asset: right,
            source_in: Tick(0),
            frames: 10,
            at: SeqFrame(0),
            video: None,
            audio: Some(PlaceTrack::Track(a3)),
            insert: false,
        })
        .unwrap();
    let got = fx.at(&project.render_plan().unwrap(), 0.1);
    assert!(close(got, (0.4, 0.4)), "{got:?}");
}

/// 0.5 직류 스테레오 소리 하나를 A1에 놓은 프로젝트.
fn dc_project(fx: &Fixture, seconds: u32) -> Project {
    let mut project = Project::new();
    project.load_media(fx.sound("dc.wav", "0.5|0.5", "stereo", seconds));
    project
}

fn a(project: &Project, n: usize) -> TrackId {
    project.sequence().unwrap().audio_tracks()[n].id
}

fn set(project: &mut Project, strip: Strip, lane: Lane, value: i32) {
    project
        .apply(EditCommand::SetStripValue {
            strip,
            lane,
            value,
            at: Tick(0),
        })
        .unwrap();
}

/// 표본 `s`(48kHz)의 시퀀스 시각.
fn sample(s: i64) -> Tick {
    Tick(s * (katarina_core::TICKS_PER_SECOND / 48_000) as i64)
}

fn key(project: &mut Project, strip: Strip, lane: Lane, at: i64, value: i32) {
    project
        .apply(EditCommand::AddTrackKeyframe {
            strip,
            lane,
            at: sample(at),
            value,
        })
        .unwrap();
}

#[test]
fn track_and_mix_faders_are_sample_exact() {
    // FilmCraft `fader_gain_is_sample_exact`.
    let fx = Fixture::new();
    let mut p = dc_project(&fx, 1);
    let a1 = Strip::Track(a(&p, 0));
    let level = |p: &Project| fx.at(&p.render_plan().unwrap(), 0.5);
    set(&mut p, a1, Lane::Volume, -60);
    let g = 0.5 * 10f32.powf(-6.0 / 20.0);
    assert!(close(level(&p), (g, g)), "{:?}", level(&p));
    // −∞(−96 dB)은 무음, +15 dB가 페이더 끝이다.
    set(&mut p, a1, Lane::Volume, -960);
    assert_eq!(level(&p), (0.0, 0.0));
    set(&mut p, a1, Lane::Volume, 150);
    let top = 0.5 * 10f32.powf(0.75);
    assert!(close(level(&p), (top, top)), "{:?}", level(&p));
    // 믹스 페이더는 그 위에 곱한다.
    set(&mut p, a1, Lane::Volume, -60);
    set(&mut p, Strip::Mix, Lane::Volume, -60);
    let g = 0.5 * 10f32.powf(-12.0 / 20.0);
    assert!(close(level(&p), (g, g)), "{:?}", level(&p));
    set(&mut p, Strip::Mix, Lane::Volume, -960);
    assert_eq!(level(&p), (0.0, 0.0));
}

#[test]
fn mono_tracks_pan_with_the_minus_3_db_law_and_stereo_tracks_balance() {
    // FilmCraft `pan_laws`.
    let fx = Fixture::new();
    let mut p = dc_project(&fx, 1);
    let id = a(&p, 0);
    let level = |p: &Project| fx.at(&p.render_plan().unwrap(), 0.5);
    let channels = |p: &mut Project, c| {
        p.apply(EditCommand::Track {
            track: id,
            change: TrackChange::Channels(c),
        })
        .unwrap();
    };
    channels(&mut p, TrackChannels::Mono);
    // 가운데는 양쪽 −3 dB(0.7071).
    let k = std::f32::consts::FRAC_1_SQRT_2;
    assert!(close(level(&p), (0.5 * k, 0.5 * k)), "{:?}", level(&p));
    set(&mut p, Strip::Track(id), Lane::Pan, 500);
    let angle = 1.5 * std::f32::consts::FRAC_PI_4;
    assert!(
        close(level(&p), (0.5 * angle.cos(), 0.5 * angle.sin())),
        "{:?}",
        level(&p)
    );
    set(&mut p, Strip::Track(id), Lane::Pan, -1000);
    let got = level(&p);
    assert!((got.0 - 0.5).abs() < 1e-6 && got.1.abs() < 1e-6, "{got:?}");
    // 스테레오 트랙은 밸런스: 가운데는 그대로, +50이면 왼쪽만 줄어든다.
    channels(&mut p, TrackChannels::Stereo);
    set(&mut p, Strip::Track(id), Lane::Pan, 0);
    assert!(close(level(&p), (0.5, 0.5)));
    set(&mut p, Strip::Track(id), Lane::Pan, 500);
    let bl = (angle.cos() * std::f32::consts::SQRT_2).min(1.0);
    assert!(close(level(&p), (0.5 * bl, 0.5)), "{:?}", level(&p));
    assert!(bl < 0.6);
    // 적응형은 스테레오와 같다.
    channels(&mut p, TrackChannels::Adaptive);
    assert!(close(level(&p), (0.5 * bl, 0.5)), "{:?}", level(&p));
}

#[test]
fn volume_keyframes_are_sample_accurate_and_off_ignores_them() {
    // FilmCraft `volume_automation_is_sample_accurate_and_block_invariant`.
    let fx = Fixture::new();
    let mut p = dc_project(&fx, 1);
    let a1 = Strip::Track(a(&p, 0));
    for (at, db) in [(0, 0), (1000, -200), (1500, -200), (1600, 0)] {
        key(&mut p, a1, Lane::Volume, at, db);
    }
    let (l, _) = fx.audio(&p.render_plan().unwrap(), SeqFrame(0));
    for k in [0i64, 1, 63, 64, 65, 127, 128, 500, 999, 1000, 1500, 1550, 1599, 1600] {
        let db = if k <= 1000 {
            -20.0 * k as f64 / 1000.0
        } else if k <= 1500 {
            -20.0
        } else if k <= 1600 {
            -20.0 + 20.0 * (k - 1500) as f64 / 100.0
        } else {
            0.0
        };
        let want = 0.5 * 10f64.powf(db / 20.0);
        assert!(
            (f64::from(l[k as usize]) - want).abs() < 1e-5,
            "sample {k}: {} vs {want}",
            l[k as usize]
        );
    }
    // 재생을 가운데에서 시작해도(미리보기) 같은 자리에서 같은 값이다.
    key(&mut p, a1, Lane::Volume, 10_000, -200);
    let (l, _) = fx.audio(&p.render_plan().unwrap(), SeqFrame(0));
    let rate = p.sequence().unwrap().frame_rate();
    let skip = rate.sample_at_frame(1, 48_000) as usize;
    let (late, _) = fx.audio(&p.render_plan().unwrap(), SeqFrame(1));
    for k in [skip, 4000, 8000, 12_000] {
        assert!((late[k - skip] - l[k]).abs() < 1e-5, "sample {k}");
    }
    assert!(l[8000] < 0.3);
    // 끔이면 키프레임을 읽지 않고 고정 값(0 dB)이다.
    p.apply(EditCommand::SetAutomation {
        strip: a1,
        mode: AutomationMode::Off,
    })
    .unwrap();
    let (l, _) = fx.audio(&p.render_plan().unwrap(), SeqFrame(0));
    assert!((l[1200] - 0.5).abs() < 1e-6);
}

#[test]
fn pan_and_mix_keyframes_move_the_sound() {
    // FilmCraft `effect_and_pan_automation_on_the_block_grid`(팬 부분).
    let fx = Fixture::new();
    let mut p = dc_project(&fx, 1);
    let a1 = Strip::Track(a(&p, 0));
    key(&mut p, a1, Lane::Pan, 0, -1000);
    key(&mut p, a1, Lane::Pan, 4800, 1000);
    let (l, r) = fx.audio(&p.render_plan().unwrap(), SeqFrame(0));
    // 처음에는 끝까지 왼쪽, 끝에서는 끝까지 오른쪽.
    assert!(r[0].abs() < 1e-6 && (l[0] - 0.5).abs() < 1e-6, "{} {}", l[0], r[0]);
    assert!(l[4799].abs() < 1e-3 && l[6000].abs() < 1e-6, "{} {}", l[4799], l[6000]);
    // 믹스 페이더의 키프레임(0 → −∞)도 표본마다.
    key(&mut p, Strip::Mix, Lane::Volume, 0, 0);
    key(&mut p, Strip::Mix, Lane::Volume, 2400, -960);
    let (_, r) = fx.audio(&p.render_plan().unwrap(), SeqFrame(0));
    assert!(r[6000] == 0.0 && r[2399] > 0.0, "{} {}", r[2399], r[6000]);
}

#[test]
fn clip_volume_and_track_keyframes_both_apply() {
    // FilmCraft `clip_volume_and_track_automation_both_apply`.
    let fx = Fixture::new();
    let mut p = dc_project(&fx, 1);
    let clip = audio_clip(&p);
    p.apply(EditCommand::SetEffects {
        clip,
        effects: katarina_core::Effects {
            volume: -60,
            ..Default::default()
        },
        edit: katarina_core::EffectEdit::Volume,
        at: SeqFrame(0),
    })
    .unwrap();
    let a1 = Strip::Track(a(&p, 0));
    key(&mut p, a1, Lane::Volume, 0, -60);
    key(&mut p, a1, Lane::Volume, 48_000, -60);
    let (l, _) = fx.audio(&p.render_plan().unwrap(), SeqFrame(0));
    let want = 0.5 * 10f32.powf(-12.0 / 20.0);
    assert!((l[100] - want).abs() < 1e-6, "{}", l[100]);
}

#[test]
fn solo_mute_and_mute_keyframes_follow_filmcraft() {
    // FilmCraft `solo_and_mute_logic`(서브믹스 없는 부분).
    let fx = Fixture::new();
    let mut p = Project::new();
    p.load_media(fx.sound("a.wav", "0.1|0.1", "stereo", 1));
    for (n, value) in [(1, "0.2|0.2"), (2, "0.4|0.4")] {
        p.apply(EditCommand::Import(fx.sound(&format!("{n}.wav"), value, "stereo", 1)))
            .unwrap();
        let asset = p.assets().last().unwrap().id;
        let track = a(&p, n);
        p.apply(EditCommand::Place {
            asset,
            source_in: Tick(0),
            frames: 20,
            at: SeqFrame(0),
            video: None,
            audio: Some(PlaceTrack::Track(track)),
            insert: false,
        })
        .unwrap();
    }
    let level = |p: &Project| fx.at(&p.render_plan().unwrap(), 2000.0 / 48_000.0).0;
    assert!((level(&p) - 0.7).abs() < 1e-6);
    let change = |p: &mut Project, n: usize, change: TrackChange| {
        let track = a(p, n);
        p.apply(EditCommand::Track { track, change }).unwrap();
    };
    change(&mut p, 0, TrackChange::Solo(true));
    assert!((level(&p) - 0.1).abs() < 1e-6, "solo A1");
    // 솔로여도 음소거하면 들리지 않는다.
    change(&mut p, 0, TrackChange::Mute(true));
    assert!(p.render_plan().unwrap().audio.is_empty(), "soloed but muted");
    change(&mut p, 0, TrackChange::Mute(false));
    change(&mut p, 0, TrackChange::Solo(false));
    // 음소거 키프레임(홀드): 표본 2005부터 A3이 꺼진다.
    let a3 = Strip::Track(a(&p, 2));
    key(&mut p, a3, Lane::Mute, 0, 0);
    key(&mut p, a3, Lane::Mute, 2005, 1);
    let (l, _) = fx.audio(&p.render_plan().unwrap(), SeqFrame(0));
    assert!(
        (l[2004] - 0.7).abs() < 1e-6 && (l[2005] - 0.3).abs() < 1e-6,
        "{} {}",
        l[2004],
        l[2005]
    );
    // 음소거 키프레임을 읽는 트랙은 고정 음소거(M)를 무시한다(FilmCraft와 같다).
    change(&mut p, 2, TrackChange::Mute(true));
    let (l, _) = fx.audio(&p.render_plan().unwrap(), SeqFrame(0));
    assert!((l[2004] - 0.7).abs() < 1e-6);
}

#[test]
fn a_range_export_keeps_track_keyframes_in_place() {
    let fx = Fixture::new();
    let mut p = dc_project(&fx, 2);
    let a1 = Strip::Track(a(&p, 0));
    key(&mut p, a1, Lane::Volume, 0, 0);
    key(&mut p, a1, Lane::Volume, 96_000, -400);
    let plan = p.render_plan().unwrap();
    let rate = plan.output.frame_rate;
    let (whole, _) = fx.audio(&plan, SeqFrame(0));
    let start = rate.tick_to_frame(Tick(katarina_core::TICKS_PER_SECOND as i64));
    let part = plan.slice(SeqFrame(start), SeqFrame(plan.total_frames));
    let (cut, _) = fx.audio(&part, SeqFrame(0));
    let skip = rate.sample_at_frame(start, 48_000) as usize;
    for k in [0usize, 100, 20_000] {
        assert!(
            (cut[k] - whole[k + skip]).abs() < 1e-5,
            "{k}: {} vs {}",
            cut[k],
            whole[k + skip]
        );
    }
}

#[test]
fn tracks_sent_to_a_submix_take_its_fader_pan_and_mute() {
    let fx = Fixture::new();
    let mut p = dc_project(&fx, 1);
    let a1 = a(&p, 0);
    let level = |p: &Project| fx.at(&p.render_plan().unwrap(), 0.5);
    for channels in [TrackChannels::Stereo, TrackChannels::Mono] {
        p.apply(EditCommand::AddSubmix { channels }).unwrap();
    }
    let seq = p.sequence().unwrap();
    let (s1, s2) = (seq.submix_tracks()[0].id, seq.submix_tracks()[1].id);
    // A1(−6 dB) → 서브믹스 1(−6 dB) → 믹스(−6 dB).
    p.apply(EditCommand::SetOutput {
        track: a1,
        output: Some(s1),
    })
    .unwrap();
    for strip in [Strip::Track(a1), Strip::Track(s1), Strip::Mix] {
        set(&mut p, strip, Lane::Volume, -60);
    }
    let g = 0.5 * 10f32.powf(-18.0 / 20.0);
    assert!(close(level(&p), (g, g)), "{:?}", level(&p));
    // 서브믹스 1 → 모노 서브믹스 2(가운데는 −3 dB, 오른쪽 끝이면 오른쪽만).
    p.apply(EditCommand::SetOutput {
        track: s1,
        output: Some(s2),
    })
    .unwrap();
    let k = std::f32::consts::FRAC_1_SQRT_2;
    assert!(close(level(&p), (g * k, g * k)), "{:?}", level(&p));
    set(&mut p, Strip::Track(s2), Lane::Pan, 1000);
    let got = level(&p);
    assert!(got.0.abs() < 1e-6 && (got.1 - g).abs() < 1e-4, "{got:?}");
    // 서브믹스 음소거 키프레임도 그리로 가는 소리를 끈다.
    key(&mut p, Strip::Track(s1), Lane::Mute, 0, 1);
    assert_eq!(level(&p), (0.0, 0.0));
}
