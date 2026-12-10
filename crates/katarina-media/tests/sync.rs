//! 소리로 맞추기를 실제 파일로 확인한다.

use std::process::Command;
use std::sync::atomic::AtomicBool;

use katarina_core::{AssetId, MediaAsset, TICKS_PER_SECOND, Tick};
use katarina_media::probe;
use katarina_media::sync::audio_anchors;
use katarina_testkit as kit;

#[test]
fn recordings_of_the_same_sound_get_anchors_that_line_them_up() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    // 같은 잡음 소리 12초를 가는 처음부터 10초, 나는 2초 늦게 시작해 절반 세기로 녹음했다. 다는 관계없는 소리다.
    let record = |name: &str, filter: &str, seed: u32| {
        let path = dir.path().join(name);
        kit::run(
            Command::new(&tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
                .arg(format!("anoisesrc=d=12:c=pink:r=48000:a=0.3:s={seed}"))
                .args(["-af", filter, "-c:a", "pcm_s16le"])
                .arg(&path),
        );
        MediaAsset {
            id: AssetId(1),
            info: probe(&tools, &path).unwrap(),
            name: None,
            channel_map: None,
            timecode: None,
            tape_name: None,
            color_space: None,
            subclip: None,
            offline: false,
            proxy: None,
        }
    };
    let ga = record("가.wav", "atrim=0:10", 5);
    let na = record("나.wav", "atrim=2:12,asetpts=PTS-STARTPTS,volume=0.5", 5);
    let da = record("다.wav", "atrim=0:10", 77);
    let second = TICKS_PER_SECOND as i64;
    let whole = Tick(10 * second);
    let never = AtomicBool::new(false);
    let anchors = audio_anchors(&tools, &[(&ga, Tick(0), whole), (&na, Tick(0), whole)], &never)
        .unwrap()
        .unwrap();
    // 나의 0초는 가의 2초와 같은 순간이다: 기준점 −2초.
    assert_eq!(anchors[0], Tick(0));
    assert!((anchors[1].0 + 2 * second).abs() < second / 1000, "{anchors:?}");
    // 구간의 시작을 옮겨도 같은 기준점이다.
    let later = audio_anchors(
        &tools,
        &[(&ga, Tick(second), Tick(8 * second)), (&na, Tick(0), whole)],
        &never,
    )
    .unwrap()
    .unwrap();
    assert!((later[1].0 + 2 * second).abs() < second / 1000, "{later:?}");
    // 관계없는 소리는 맞추지 않는다. 취소하면 오류다.
    assert_eq!(
        audio_anchors(&tools, &[(&ga, Tick(0), whole), (&da, Tick(0), whole)], &never),
        Ok(None)
    );
    let cancel = AtomicBool::new(true);
    assert!(audio_anchors(&tools, &[(&ga, Tick(0), whole), (&na, Tick(0), whole)], &cancel).is_err());
}
