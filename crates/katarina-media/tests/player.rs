//! 미리보기 플레이어를 화면 없이 검증한다.
//!
//! 오디오는 실제 장치 대신 가상 장치를 쓴다. 가상 장치는 실제 장치와 같은
//! 콜백 코드를 10ms마다 부르고, 장치로 넘어갔을 샘플을 세션별로 기록한다.
//! 실제 스피커에서 소리가 나는지는 여기서 확인하지 않는다.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use katarina_core::{EditCommand, Project, RenderPlan, SeqFrame};
use katarina_media::{AudioBackend, AudioStatus, FfmpegTools, Player, SimulatedAudio, Snapshot, probe};
use katarina_testkit::{self as kit, ClipSpec};

const TIMEOUT: Duration = Duration::from_secs(20);

struct Rig {
    _dir: tempfile::TempDir,
    player: Player,
    plan: Arc<RenderPlan>,
    /// 가상 장치가 가져간 샘플(세션별, 스테레오 인터리브, 48kHz).
    captured: Arc<Mutex<Vec<Vec<f32>>>>,
}

enum Audio {
    Simulated,
    Disabled,
}

fn rig(spec: &ClipSpec, keep: &[(i64, i64)], audio: Audio) -> Rig {
    rig_with(spec, audio, |info| kit::project_keeping(info, keep))
}

/// 합성 영상 하나로 `edit`이 만든 프로젝트를 미리 본다.
fn rig_with(spec: &ClipSpec, audio: Audio, edit: impl FnOnce(katarina_core::MediaInfo) -> Project) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    let path = dir.path().join("미리보기 테스트.mp4");
    kit::make_clip(&tools, &path, spec);
    let info = probe(&tools, &path).unwrap();
    let plan = Arc::new(edit(info).render_plan().unwrap());
    let captured = Arc::new(Mutex::new(Vec::new()));
    let backend = match audio {
        Audio::Simulated => AudioBackend::Simulated(SimulatedAudio {
            sample_rate: 48_000,
            captured: captured.clone(),
        }),
        Audio::Disabled => AudioBackend::Disabled,
    };
    let player = Player::new(tools, backend, || {});
    player.set_plan(Some(plan.clone()), SeqFrame(0));
    Rig {
        _dir: dir,
        player,
        plan,
        captured,
    }
}

impl Rig {
    /// 조건이 맞을 때까지 UI처럼 2ms마다 상태를 읽는다.
    fn wait(&self, what: &str, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let started = Instant::now();
        loop {
            let snapshot = self.player.poll();
            if done(&snapshot) {
                return snapshot;
            }
            assert!(
                started.elapsed() < TIMEOUT,
                "timed out waiting for {what}: {snapshot:?}"
            );
            sleep(Duration::from_millis(2));
        }
    }

    fn wait_for_frame(&self, seq: i64) -> Snapshot {
        self.wait(&format!("frame {seq}"), |s| shown(s) == Some(seq))
    }

    /// 화면의 프레임이 그 시퀀스 위치에 맞는 소스 프레임인지 확인한다.
    fn assert_shows_source_of(&self, snapshot: &Snapshot) {
        let frame = snapshot.frame.as_ref().expect("a frame is shown");
        let (_, source) = self
            .plan
            .to_source(frame.seq_frame)
            .expect("frame is inside the sequence");
        let number = kit::frame_number(&frame.rgba, frame.width, frame.height, 4);
        assert_eq!(
            i64::from(number),
            source.0,
            "sequence frame {} shows the wrong source frame",
            frame.seq_frame.0
        );
    }

    fn captured_mono(&self) -> Vec<Vec<f32>> {
        self.captured.lock().unwrap().iter().map(|s| kit::to_mono(s)).collect()
    }
}

fn shown(snapshot: &Snapshot) -> Option<i64> {
    snapshot.frame.as_ref().map(|f| f.seq_frame.0)
}

/// 12초 영상에서 4~8초를 지운 시퀀스(명세의 예).
const MIDDLE_REMOVED: [(i64, i64); 2] = [(0, 120), (240, 360)];

#[test]
fn scrubbing_shows_the_frame_under_the_playhead() {
    let rig = rig(&ClipSpec::standard(), &MIDDLE_REMOVED, Audio::Simulated);
    for at in [0, 60, 119, 120, 121, 239, 1, 200] {
        rig.player.seek(SeqFrame(at));
        let snapshot = rig.wait_for_frame(at);
        assert_eq!(snapshot.position, SeqFrame(at));
        assert!(!snapshot.playing);
        rig.assert_shows_source_of(&snapshot);
    }
    // 시퀀스 끝에서는 마지막 프레임을 보여 준다.
    rig.player.seek(SeqFrame(240));
    let snapshot = rig.wait_for_frame(239);
    assert_eq!(snapshot.position, SeqFrame(240));
    // 범위를 벗어난 요청은 끝으로 맞춘다.
    rig.player.seek(SeqFrame(9999));
    assert_eq!(rig.player.poll().position, SeqFrame(240));
    rig.player.seek(SeqFrame(-5));
    assert_eq!(rig.wait_for_frame(0).position, SeqFrame(0));
}

#[test]
fn the_paused_resolution_redraws_the_still_at_its_size() {
    let rig = rig(&ClipSpec::standard(), &MIDDLE_REMOVED, Audio::Disabled);
    rig.player.seek(SeqFrame(30));
    let full = rig.wait_for_frame(30).frame.unwrap().width;
    // 일시 정지 해상도 1/2: 지금 멈춘 장을 절반 크기로 다시 그린다(같은 장도).
    rig.player.set_paused_resolution(2);
    let half = rig.wait("half-size still", |s| s.frame.as_ref().is_some_and(|f| f.width < full));
    let frame = half.frame.unwrap();
    assert_eq!((frame.seq_frame, frame.width), (SeqFrame(30), (full / 2) & !1));
}

#[test]
fn rapid_scrubbing_never_shows_an_older_request_after_a_newer_one() {
    let rig = rig(&ClipSpec::standard(), &MIDDLE_REMOVED, Audio::Simulated);
    rig.wait_for_frame(0);

    // 요청마다 다른 위치를 쓴다. 화면의 프레임으로 몇 번째 요청의 결과인지 알 수 있다.
    let requests: Vec<i64> = (1..=80).map(|i| (i * 37) % 240).collect();
    let order: HashMap<i64, usize> = requests.iter().enumerate().map(|(i, at)| (*at, i)).collect();
    let mut displayed: Vec<i64> = Vec::new();
    fn record(displayed: &mut Vec<i64>, snapshot: &Snapshot) {
        if let Some(seq) = shown(snapshot).filter(|seq| displayed.last() != Some(seq)) {
            displayed.push(seq);
        }
    }

    // 드래그처럼 4ms 간격으로 요청을 쏟아 낸다. 중간 요청을 건너뛰는지는
    // 디코딩 속도에 따라 달라지므로 여기서 세지 않는다(아래 burst 테스트가 확인한다).
    for at in &requests {
        rig.player.seek(SeqFrame(*at));
        record(&mut displayed, &rig.player.poll());
        sleep(Duration::from_millis(4));
    }
    let last = *requests.last().unwrap();
    let started = Instant::now();
    while displayed.last() != Some(&last) {
        record(&mut displayed, &rig.player.poll());
        assert!(
            started.elapsed() < TIMEOUT,
            "the last request was never shown: {displayed:?}"
        );
        sleep(Duration::from_millis(2));
    }
    // 마지막 요청이 표시된 뒤 늦게 도착한 프레임이 덮어쓰지 않는다.
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_millis(400) {
        record(&mut displayed, &rig.player.poll());
        sleep(Duration::from_millis(2));
    }

    let shown_requests: Vec<usize> = displayed
        .iter()
        .skip_while(|seq| **seq == 0)
        .map(|seq| order[seq])
        .collect();
    assert!(
        shown_requests.windows(2).all(|w| w[0] < w[1]),
        "frames appeared out of request order: {shown_requests:?}"
    );
    assert_eq!(displayed.last(), Some(&last));
    // 드래그하는 동안 화면은 계속 갱신됐다.
    assert!(
        shown_requests.len() >= 3,
        "no feedback while scrubbing: {shown_requests:?}"
    );
    rig.assert_shows_source_of(&rig.player.poll());
}

#[test]
fn a_burst_of_seeks_decodes_only_the_latest() {
    let rig = rig(&ClipSpec::standard(), &MIDDLE_REMOVED, Audio::Simulated);
    rig.wait_for_frame(0);

    // 디코딩 한 번(프로세스 하나를 띄운다)보다 훨씬 짧은 시간 안에 요청을 모두 보낸다.
    // 디코딩은 한 번에 하나만 돌고, 끝나면 그때의 최신 요청으로 넘어가므로 새로 표시되는
    // 프레임은 진행 중이던 것과 마지막 것, 많아야 둘이다. 요청을 차례로 처리하면 40개가 다 보인다.
    let requests: Vec<i64> = (1..=40).map(|i| (i * 53) % 240).collect();
    let order: HashMap<i64, usize> = requests.iter().enumerate().map(|(i, at)| (*at, i)).collect();
    for at in &requests {
        rig.player.seek(SeqFrame(*at));
    }
    let last = *requests.last().unwrap();
    let mut displayed: Vec<i64> = Vec::new();
    let started = Instant::now();
    while displayed.last() != Some(&last) {
        if let Some(seq) = shown(&rig.player.poll()).filter(|seq| *seq != 0 && displayed.last() != Some(seq)) {
            displayed.push(seq);
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "the last request was never shown: {displayed:?}"
        );
        sleep(Duration::from_millis(2));
    }
    let shown_requests: Vec<usize> = displayed.iter().map(|seq| order[seq]).collect();
    assert!(
        shown_requests.windows(2).all(|w| w[0] < w[1]),
        "frames appeared out of request order: {shown_requests:?}"
    );
    // 많아야 둘이지만, 요청을 보내는 도중 테스트 스레드가 잠시 밀려도 견디게 여유를 둔다.
    assert!(
        shown_requests.len() < requests.len() / 4,
        "requests were not coalesced: {shown_requests:?}"
    );
    rig.assert_shows_source_of(&rig.player.poll());
}

#[test]
fn playback_follows_the_edited_sequence_with_audio_in_step() {
    let rig = rig(&ClipSpec::standard(), &MIDDLE_REMOVED, Audio::Simulated);
    rig.player.seek(SeqFrame(100));
    rig.wait_for_frame(100);

    // 컷(시퀀스 120 = 소스 119 다음에 240)을 지나 150까지 재생하며 화면을 기록한다.
    rig.player.play();
    let mut frames: Vec<i64> = Vec::new();
    let mut samples = 0;
    let mut in_step = 0;
    let started = Instant::now();
    loop {
        let snapshot = rig.player.poll();
        assert!(snapshot.error.is_none(), "{:?}", snapshot.error);
        let seq = shown(&snapshot).unwrap();
        // 화면은 시계보다 앞서 가지 않는다.
        assert!(
            seq <= snapshot.position.0,
            "frame {seq} shown at position {}",
            snapshot.position.0
        );
        if snapshot.playing && snapshot.position.0 > 100 {
            samples += 1;
            in_step += usize::from(snapshot.position.0 - seq <= 2);
        }
        if frames.last() != Some(&seq) {
            rig.assert_shows_source_of(&snapshot);
            frames.push(seq);
        }
        if snapshot.position.0 >= 150 {
            break;
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "playback stalled at {}",
            snapshot.position.0
        );
        sleep(Duration::from_millis(2));
    }
    let elapsed = started.elapsed();
    rig.player.pause();
    let paused = rig.wait("pause", |s| !s.playing);

    // 영상: 순서대로, 컷 양쪽 모두, 대부분의 프레임이 표시됐다.
    assert!(
        frames.windows(2).all(|w| w[0] < w[1]),
        "frames went backwards: {frames:?}"
    );
    assert!(
        frames.iter().any(|f| (112..120).contains(f)) && frames.iter().any(|f| (120..128).contains(f)),
        "{frames:?}"
    );
    assert!(frames.len() >= 35, "too many dropped frames: {} of 50", frames.len());
    assert!(
        in_step * 10 >= samples * 9,
        "video lagged the clock: {in_step} of {samples} samples within 2 frames"
    );
    // 50프레임(1.67초)을 실제 시간에 맞춰 재생했다.
    assert!((1.4..3.0).contains(&elapsed.as_secs_f64()), "took {elapsed:?}");

    // 오디오: 시퀀스 100에서 시작했으므로 신호음은
    // 시퀀스 105(소스 105, 7번), 120(소스 240, 16번), 135(소스 255, 17번)에서 들려야 한다.
    sleep(Duration::from_millis(60));
    let sessions = rig.captured_mono();
    assert_eq!(sessions.len(), 1, "one playback session");
    let bursts = kit::find_bursts(&sessions[0], 48_000);
    let heard: Vec<(i64, i64)> = bursts.iter().map(|b| (b.index(), b.onset as i64)).collect();
    for (i, (index, seq)) in [(7, 105), (16, 120), (17, 135)].into_iter().enumerate() {
        let expected = (seq - 100) * 1600;
        assert_eq!(heard[i].0, index, "burst order: {heard:?}");
        assert!(
            (heard[i].1 - expected).abs() <= 8,
            "burst {index} at {} instead of {expected}",
            heard[i].1
        );
    }
    // 지운 구간(소스 120~239, 8~15번)의 소리는 한 번도 나가지 않았다.
    assert!(heard.iter().all(|(index, _)| !(8..=15).contains(index)), "{heard:?}");

    // 시계는 장치가 가져간 샘플 수와 같은 위치를 가리킨다.
    let consumed_frames = sessions[0].len() as i64 / 1600;
    assert!(
        (paused.position.0 - (100 + consumed_frames)).abs() <= 1,
        "position {} vs audio {}",
        paused.position.0,
        100 + consumed_frames
    );

    // 정지한 뒤에는 더 나가지 않는다.
    let before = rig.captured.lock().unwrap()[0].len();
    sleep(Duration::from_millis(150));
    assert_eq!(
        rig.captured.lock().unwrap()[0].len(),
        before,
        "audio kept flowing after pause"
    );
    // 정지 위치의 프레임이 정확히 표시된다.
    let still = rig.wait_for_frame(paused.position.0);
    rig.assert_shows_source_of(&still);
}

#[test]
fn seeking_during_playback_restarts_audio_at_the_new_position() {
    let rig = rig(&ClipSpec::standard(), &MIDDLE_REMOVED, Audio::Simulated);
    rig.wait_for_frame(0);
    rig.player.play();
    rig.wait("playback to reach frame 20", |s| s.position.0 >= 20);

    // 재생 중 탐색: 시퀀스 200(소스 320)부터 이어 재생한다.
    rig.player.seek(SeqFrame(200));
    let after_seek = rig.player.poll();
    assert!(after_seek.playing);
    assert_eq!(after_seek.position, SeqFrame(200));
    let mut frames_after_seek = Vec::new();
    let started = Instant::now();
    loop {
        let snapshot = rig.player.poll();
        // 큐에 남아 있던 이전 위치의 프레임이 뒤늦게 표시되지 않는다.
        if let Some(seq) = shown(&snapshot).filter(|seq| *seq >= 200) {
            if frames_after_seek.last() != Some(&seq) {
                rig.assert_shows_source_of(&snapshot);
                frames_after_seek.push(seq);
            }
        } else {
            assert!(
                frames_after_seek.is_empty(),
                "an old frame replaced a new one: {:?}",
                shown(&snapshot)
            );
        }
        if snapshot.position.0 >= 216 {
            break;
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "playback stalled at {}",
            snapshot.position.0
        );
        sleep(Duration::from_millis(2));
    }
    rig.player.pause();
    sleep(Duration::from_millis(60));

    let sessions = rig.captured_mono();
    assert_eq!(sessions.len(), 2, "the seek started a new audio session");
    // 첫 세션: 시퀀스 0~20여 프레임. 0번과 1번 신호음만 있다.
    let first: Vec<i64> = kit::find_bursts(&sessions[0], 48_000)
        .iter()
        .map(|b| b.index())
        .collect();
    assert!(!first.is_empty() && first.iter().all(|i| *i <= 2), "{first:?}");
    // 둘째 세션: 이전 위치의 소리 없이, 시퀀스 210(소스 330, 22번)이 첫 신호음이다.
    let second = kit::find_bursts(&sessions[1], 48_000);
    assert_eq!(second[0].index(), 22, "{second:?}");
    assert!((second[0].onset as i64 - 10 * 1600).abs() <= 8, "{:?}", second[0]);
    assert!(
        sessions[1][..10 * 1600 - 64].iter().all(|s| s.abs() < 0.05),
        "stale audio before the first burst"
    );
}

#[test]
fn video_without_audio_plays_on_the_wall_clock_and_stops_at_the_end() {
    let spec = ClipSpec {
        frames: 45,
        ..ClipSpec::standard()
    }
    .without_audio();
    let rig = rig(&spec, &[(0, 45)], Audio::Simulated);
    assert_eq!(rig.wait_for_frame(0).audio, AudioStatus::NoAudioTrack);

    let started = Instant::now();
    rig.player.play();
    let ended = rig.wait("playback to end", |s| !s.playing);
    let elapsed = started.elapsed().as_secs_f64();
    assert_eq!(ended.position, SeqFrame(45));
    // 45프레임은 1.5초다.
    assert!((1.4..2.5).contains(&elapsed), "took {elapsed}s");
    rig.assert_shows_source_of(&rig.wait_for_frame(44));
    assert!(
        rig.captured.lock().unwrap().is_empty(),
        "no audio session for a silent source"
    );

    // 끝에서 다시 재생하면 처음부터 시작한다.
    rig.player.play();
    let restarted = rig.wait("restart", |s| s.playing && shown(s).is_some_and(|f| f < 20));
    assert!(restarted.position.0 < 30);
    rig.player.pause();
}

#[test]
fn audio_clip_plays_through_the_last_frame() {
    let spec = ClipSpec {
        frames: 45,
        ..ClipSpec::standard()
    };
    let rig = rig(&spec, &[(0, 45)], Audio::Simulated);
    rig.player.seek(SeqFrame(20));
    rig.wait_for_frame(20);
    rig.player.play();
    let ended = rig.wait("playback to end", |s| !s.playing);
    assert_eq!(ended.position, SeqFrame(45));
    rig.assert_shows_source_of(&rig.wait_for_frame(44));
    // 남은 25프레임의 오디오가 빠짐없이 장치로 나갔다.
    sleep(Duration::from_millis(60));
    assert_eq!(rig.captured.lock().unwrap()[0].len(), 25 * 1600 * 2);
}

#[test]
fn a_missing_audio_device_is_reported_and_playback_continues_silently() {
    let spec = ClipSpec {
        frames: 60,
        ..ClipSpec::standard()
    };
    let rig = rig(&spec, &[(0, 60)], Audio::Disabled);
    let snapshot = rig.wait_for_frame(0);
    assert!(matches!(snapshot.audio, AudioStatus::Muted(_)), "{:?}", snapshot.audio);
    rig.player.play();
    let moving = rig.wait("silent playback", |s| s.position.0 >= 15);
    assert!(moving.playing);
    rig.assert_shows_source_of(&moving);
}

#[test]
fn replacing_the_plan_pauses_and_shows_the_new_edit() {
    let rig = rig(&ClipSpec::standard(), &[(0, 360)], Audio::Simulated);
    rig.wait_for_frame(0);
    rig.player.play();
    rig.wait("playback", |s| s.position.0 >= 10);

    // 편집 결과로 계획을 바꾼다: 같은 시퀀스 위치 150이 이제 소스 270을 가리킨다.
    let info = rig.plan.assets[0].info.clone();
    let edited = Arc::new(kit::project_keeping(info, &MIDDLE_REMOVED).render_plan().unwrap());
    rig.player.set_plan(Some(edited.clone()), SeqFrame(150));
    let snapshot = rig.wait("the edited frame", |s| {
        !s.playing && shown(s) == Some(150) && s.position == SeqFrame(150)
    });
    let frame = snapshot.frame.unwrap();
    assert_eq!(kit::frame_number(&frame.rgba, frame.width, frame.height, 4), 270);

    // 계획을 비우면 화면도 비운다.
    rig.player.set_plan(None, SeqFrame(40));
    let empty = rig.player.poll();
    assert!(empty.frame.is_none());
    assert_eq!(empty.position, SeqFrame(0));
    rig.player.play();
    assert!(!rig.player.poll().playing);
}

#[test]
fn a_mixer_edit_keeps_playing_from_where_it_is() {
    let rig = rig(&ClipSpec::standard(), &[(0, 360)], Audio::Simulated);
    rig.wait_for_frame(0);
    rig.player.play();
    let before = rig.wait("playback", |s| s.position.0 >= 10).position;

    // 오디오 트랙 믹서의 페이더(−6 dB)를 놓았다: 멈추지 않고 지금 자리에서 새 소리로 이어 간다.
    let info = rig.plan.assets[0].info.clone();
    let mut project = kit::project_keeping(info, &[(0, 360)]);
    let a1 = project.sequence().unwrap().audio_tracks()[0].id;
    project
        .apply(EditCommand::SetStripValue {
            strip: katarina_core::Strip::Track(a1),
            lane: katarina_core::Lane::Volume,
            value: -60,
            at: katarina_core::Tick(0),
        })
        .unwrap();
    rig.player
        .replace_plan(Some(Arc::new(project.render_plan().unwrap())), SeqFrame(0));
    let after = rig.player.poll();
    assert!(after.playing, "the edit does not stop playback");
    assert!(after.position >= before, "{:?} < {before:?}", after.position);
    let moving = rig.wait("playback after the edit", |s| s.position.0 >= before.0 + 45);
    assert!(moving.playing);
    rig.player.pause();
    sleep(Duration::from_millis(60));

    let sessions = rig.captured_mono();
    assert_eq!(sessions.len(), 2, "the new mix starts a new audio session");
    let peak = |s: &[f32]| s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let ratio = peak(&sessions[1]) / peak(&sessions[0]);
    assert!((ratio - 10f32.powf(-6.0 / 20.0)).abs() < 0.05, "{ratio}");
    // 새 소리는 멈춘 자리부터 이어진다(처음으로 돌아가지 않는다).
    let first = kit::find_bursts(&sessions[1], 48_000);
    assert!(first.is_empty() || first[0].index() >= before.0 / 15, "{first:?}");
}

#[test]
fn decode_failures_are_reported_instead_of_hanging() {
    // 가져온 뒤 원본이 사라진 경우.
    let rig = rig(
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
        &[(0, 30)],
        Audio::Simulated,
    );
    rig.wait_for_frame(0);
    std::fs::remove_file(&rig.plan.assets[0].info.path).unwrap();
    rig.player.seek(SeqFrame(10));
    let failed = rig.wait("a decode error", |s| s.error.is_some());
    assert_eq!(shown(&failed), Some(0), "the last good frame stays on screen");
    rig.player.play();
    let stopped = rig.wait("playback to give up", |s| !s.playing && s.error.is_some());
    assert_eq!(stopped.position, SeqFrame(10));

    // FFmpeg 자체가 없는 경우.
    let missing = FfmpegTools {
        ffmpeg: PathBuf::from("/nonexistent/ffmpeg"),
        ffprobe: PathBuf::from("/nonexistent/ffprobe"),
    };
    let player = Player::new(missing, AudioBackend::Disabled, || {});
    player.set_plan(Some(rig.plan.clone()), SeqFrame(0));
    let started = Instant::now();
    loop {
        if player
            .poll()
            .error
            .is_some_and(|e| e.contains("could not start ffmpeg"))
        {
            break;
        }
        assert!(started.elapsed() < TIMEOUT);
        sleep(Duration::from_millis(2));
    }
}

#[test]
fn gaps_show_black_and_play_silence() {
    // 3초 영상에서 [30, 60)을 비운다(지우기). 뒤 클립은 그대로 60에 있다.
    let spec = ClipSpec {
        frames: 90,
        ..ClipSpec::standard()
    };
    let rig = rig_with(&spec, Audio::Simulated, |info| {
        let mut project = Project::new();
        project.load_media(info);
        for at in [30, 60] {
            project.apply(EditCommand::AddEdit { at: SeqFrame(at) }).unwrap();
        }
        let middle = project.sequence().unwrap().video_tracks()[0].clips()[1].id;
        project.apply(EditCommand::Clear { clips: vec![middle] }).unwrap();
        project
    });
    assert_eq!(rig.plan.total_frames, 90);
    let black = |snapshot: &Snapshot| {
        let frame = snapshot.frame.as_ref().expect("a frame is shown");
        frame.rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0])
    };

    // 간격에서 멈추면 검은 화면이다.
    rig.player.seek(SeqFrame(45));
    assert!(black(&rig.wait_for_frame(45)));

    // 간격을 지나 재생한다.
    rig.player.seek(SeqFrame(20));
    rig.wait_for_frame(20);
    rig.player.play();
    let mut frames = Vec::new();
    let started = Instant::now();
    loop {
        let snapshot = rig.player.poll();
        assert!(snapshot.error.is_none(), "{:?}", snapshot.error);
        let seq = shown(&snapshot).unwrap();
        if frames.last() != Some(&seq) {
            if (30..60).contains(&seq) {
                assert!(black(&snapshot), "frame {seq} in the gap is not black");
            } else {
                rig.assert_shows_source_of(&snapshot);
            }
            frames.push(seq);
        }
        if snapshot.position.0 >= 75 {
            break;
        }
        assert!(
            started.elapsed() < TIMEOUT,
            "playback stalled at {}",
            snapshot.position.0
        );
        sleep(Duration::from_millis(2));
    }
    rig.player.pause();
    rig.wait("pause", |s| !s.playing);
    assert!(frames.iter().any(|f| (30..60).contains(f)), "{frames:?}");
    assert!(frames.iter().any(|f| *f >= 60), "{frames:?}");

    // 소리: 20에서 시작했으므로 간격(30~60) 동안은 무음이고, 60(소스 60, 4번)에서 신호음이 난다.
    sleep(Duration::from_millis(60));
    let sessions = rig.captured_mono();
    assert_eq!(sessions.len(), 1);
    let heard = &sessions[0];
    assert!(heard.len() >= 50 * 1600, "only {} samples", heard.len());
    assert!(
        heard[10 * 1600..40 * 1600].iter().all(|s| *s == 0.0),
        "the gap is not silent"
    );
    let bursts = kit::find_bursts(heard, 48_000);
    assert_eq!(bursts[0].index(), 4, "{bursts:?}");
    assert!((bursts[0].onset as i64 - 40 * 1600).abs() <= 8, "{bursts:?}");
}

#[test]
fn shuttle_plays_faster_slower_and_backwards_without_sound() {
    let spec = ClipSpec {
        frames: 150,
        ..ClipSpec::standard()
    };
    let rig = rig(&spec, &[(0, 150)], Audio::Simulated);
    rig.wait_for_frame(0);

    // 4배: 150프레임(5초)이 1.25초쯤에 끝나고, 보여 준 프레임은 그 자리의 원본이다.
    let started = Instant::now();
    rig.player.play_at(4.0);
    let mut seen = Vec::new();
    let ended = loop {
        let snapshot = rig.player.poll();
        if let Some(frame) = &snapshot.frame
            && seen.last() != Some(&frame.seq_frame.0)
        {
            rig.assert_shows_source_of(&snapshot);
            seen.push(frame.seq_frame.0);
        }
        if !snapshot.playing && started.elapsed() > Duration::from_millis(100) {
            break snapshot;
        }
        assert!(started.elapsed() < TIMEOUT, "4x did not end");
        sleep(Duration::from_millis(2));
    };
    let elapsed = started.elapsed().as_secs_f64();
    assert_eq!(ended.position, SeqFrame(150));
    assert!((1.1..2.2).contains(&elapsed), "4x took {elapsed}s");
    assert!(seen.len() >= 3 && seen.windows(2).all(|w| w[0] < w[1]), "{seen:?}");
    assert!(rig.captured.lock().unwrap().is_empty(), "no sound away from 1x");

    // 거꾸로: 100에서 1배로 거꾸로 가면 위치가 줄어들고 처음에서 멈춘다.
    rig.player.seek(SeqFrame(30));
    rig.wait_for_frame(30);
    let started = Instant::now();
    rig.player.play_at(-1.0);
    let back = rig.wait("going back", |s| s.playing && s.position.0 < 20);
    assert!(back.speed < 0.0);
    let ended = rig.wait("reaching the start", |s| !s.playing);
    let elapsed = started.elapsed().as_secs_f64();
    assert_eq!(ended.position, SeqFrame(0));
    assert!((0.8..2.0).contains(&elapsed), "30 frames back took {elapsed}s");
    rig.assert_shows_source_of(&rig.wait_for_frame(0));
    // 처음에서 거꾸로는 하지 않는다.
    rig.player.play_at(-1.0);
    assert!(!rig.player.poll().playing);

    // 0.25배: 6프레임(0.2초 분량)에 0.8초쯤 걸린다.
    let started = Instant::now();
    rig.player.play_at(0.25);
    rig.wait("slow motion", |s| s.position.0 >= 6);
    let elapsed = started.elapsed().as_secs_f64();
    assert!((0.7..1.6).contains(&elapsed), "6 frames at 0.25x took {elapsed}s");
    rig.player.pause();
    assert!(rig.captured.lock().unwrap().is_empty(), "no sound in slow motion");

    // 1배는 소리가 난다.
    rig.player.play();
    rig.wait("sound at 1x", |_| !rig.captured.lock().unwrap().is_empty());
    rig.player.pause();
}

#[test]
fn proxies_replace_the_picture_at_full_size_but_not_the_sound() {
    // 프록시는 원본의 ½ 크기 빨간 화면(소리 없음)이다.
    let proxies = tempfile::tempdir().unwrap();
    let proxy = proxies.path().join("미리보기 테스트_Proxy.mov");
    kit::run(
        std::process::Command::new(&kit::tools().ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", "color=c=red:s=160x90:r=30:d=12"])
            .args(["-c:v", "prores_ks", "-profile:v", "0"])
            .arg(&proxy),
    );
    let rig = rig_with(&ClipSpec::standard(), Audio::Simulated, |info| {
        let mut project = kit::project_keeping(info, &[(0, 360)]);
        let asset = project.assets()[0].id;
        project
            .apply(EditCommand::AttachProxies {
                pairs: vec![(asset, proxy.clone())],
            })
            .unwrap();
        project
    });
    let red = |s: &Snapshot| {
        s.frame.as_ref().is_some_and(|f| {
            let middle = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
            let px = &f.rgba[middle..middle + 3];
            px[0] > 200 && px[1] < 60 && px[2] < 60
        })
    };
    rig.player.seek(SeqFrame(30));
    rig.assert_shows_source_of(&rig.wait_for_frame(30));
    let size = |s: &Snapshot| s.frame.as_ref().map(|f| (f.width, f.height));
    let full = size(&rig.player.poll());

    // 켜면 멈춘 장을 프록시에서 다시 그린다: 원본 크기다.
    rig.player.set_proxies(true);
    let proxied = rig.wait("the proxy picture", red);
    assert_eq!(size(&proxied), full);
    // 재생해도 그림은 프록시, 소리는 원본(신호음)이다.
    rig.player.play();
    rig.wait("playback past frame 60", |s| shown(s).is_some_and(|f| f >= 60));
    assert!(red(&rig.player.poll()));
    rig.player.pause();
    sleep(Duration::from_millis(60));
    let sessions = rig.captured_mono();
    assert!(
        !kit::find_bursts(&sessions[0], 48_000).is_empty(),
        "the sound comes from the original"
    );

    // 끄면 원본으로 돌아간다.
    rig.player.set_proxies(false);
    let back = rig.wait("the original picture", |s| s.frame.is_some() && !red(s));
    rig.assert_shows_source_of(&back);
}
