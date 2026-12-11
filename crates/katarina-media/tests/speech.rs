//! 받아쓰기에 보낼 소리 조각: 조용한 곳에서 자르고, 조각마다 원본에서 시작하는 시각을 안다. 화자 구분 때는
//! 다음 조각이 앞 조각을 자른 곳보다 앞에서 시작한다.

use std::process::Command;
use std::sync::atomic::AtomicBool;

use katarina_media::speech::SAMPLE_RATE;
use katarina_testkit as kit;

#[test]
fn speech_is_cut_into_flac_chunks_at_quiet_places_with_their_offsets() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    // 5초 스테레오 신호음, 2.0–2.6초만 조용하다. 영상 파일처럼 두 번째 스트림에 소리를 둔다.
    let source = dir.path().join("말.mkv");
    kit::run(
        Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("color=c=black:s=64x64:r=10:d=5")
            .args(["-f", "lavfi", "-i"])
            .arg(
                "aevalsrc=exprs='if(between(t,2,2.6),0,0.5*sin(2*PI*440*t))|\
                 if(between(t,2,2.6),0,0.5*sin(2*PI*660*t))':s=48000:d=5",
            )
            .args(["-c:v", "ffv1", "-c:a", "pcm_s16le"])
            .arg(&source),
    );
    let out = dir.path().join("조각");
    std::fs::create_dir(&out).unwrap();
    let cancel = AtomicBool::new(false);
    let chunks = tools.speech_chunks(&source, 1, &out, 3, 0, &cancel).unwrap();
    assert_eq!(chunks.len(), 2, "{chunks:?}");
    assert_eq!(chunks[0].offset, 0.0);
    assert!((2.0..2.6).contains(&chunks[1].offset), "{chunks:?}");
    assert_eq!(chunks[1].offset, chunks[0].samples as f64 / f64::from(SAMPLE_RATE));
    assert!(chunks.iter().all(|c| c.overlap == 0.0), "{chunks:?}");
    let total: u64 = chunks.iter().map(|c| c.samples).sum();
    assert_eq!(total, 5 * u64::from(SAMPLE_RATE));
    for c in &chunks {
        assert_eq!(c.path.parent(), Some(out.as_path()));
        assert_eq!(c.path.extension().and_then(|e| e.to_str()), Some("flac"));
        // 조각을 풀면 그 샘플 수만큼의 16 kHz 모노다.
        let pcm = kit::run(
            Command::new(&tools.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-i"])
                .arg(&c.path)
                .args(["-f", "s16le", "-ac", "1", "-ar", "16000", "-"]),
        );
        assert_eq!(pcm.len() as u64, c.samples * 2);
    }
    // 풀어 둔 소리는 남기지 않는다.
    let left = std::fs::read_dir(&out).unwrap().count();
    assert_eq!(left, 2);

    // 취소하면 멈춘다.
    let cancelled = AtomicBool::new(true);
    let again = dir.path().join("취소");
    std::fs::create_dir(&again).unwrap();
    assert_eq!(
        tools.speech_chunks(&source, 1, &again, 3, 0, &cancelled),
        Err("cancelled".to_string())
    );
}

#[test]
fn with_an_overlap_each_chunk_starts_before_the_last_cut() {
    let dir = tempfile::tempdir().unwrap();
    let tools = kit::tools();
    // 8초 신호음, 2.0–2.6초와 5.0–5.6초만 조용하다.
    let source = dir.path().join("대화.wav");
    kit::run(
        Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("aevalsrc=exprs='if(between(t,2,2.6)+between(t,5,5.6),0,0.5*sin(2*PI*440*t))':s=16000:d=8")
            .args(["-c:a", "pcm_s16le"])
            .arg(&source),
    );
    let out = dir.path().join("조각");
    std::fs::create_dir(&out).unwrap();
    let cancel = AtomicBool::new(false);
    // 4초 조각, 1초 겹침(자를 곳을 찾는 2초를 뺀 길이의 반).
    let chunks = tools.speech_chunks(&source, 0, &out, 4, 1, &cancel).unwrap();
    assert_eq!(chunks.len(), 3, "{chunks:?}");
    let rate = f64::from(SAMPLE_RATE);
    assert_eq!(chunks.iter().map(|c| c.overlap).collect::<Vec<_>>(), [0.0, 1.0, 1.0]);
    for (k, quiet) in [(1, 2.0..2.6), (2, 5.0..5.6)] {
        let (before, chunk) = (&chunks[k - 1], &chunks[k]);
        // 새로 듣는 곳은 앞 조각이 끝난 곳(조용한 곳)이다.
        let cut = chunk.offset + chunk.overlap;
        let end = before.offset + before.samples as f64 / rate;
        assert!((cut - end).abs() < 1e-9, "{chunks:?}");
        assert!(quiet.contains(&cut), "{chunks:?}");
    }
    let last = &chunks[2];
    assert_eq!(
        (last.offset * rate).round() as u64 + last.samples,
        8 * u64::from(SAMPLE_RATE)
    );
    // 겹침이 너무 길면 조각이 나아갈 만큼으로 줄인다.
    let again = dir.path().join("긴 겹침");
    std::fs::create_dir(&again).unwrap();
    let clamped = tools.speech_chunks(&source, 0, &again, 4, 30, &cancel).unwrap();
    assert!(clamped.iter().all(|c| c.overlap <= 1.0), "{clamped:?}");
}
