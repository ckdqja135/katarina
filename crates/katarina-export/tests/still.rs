//! 프레임 내보내기: 한 프레임을 그림 한 장으로 실제로 써서 형식·비트 심도·프레임을 판독한다.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use katarina_core::{RenderPlan, SeqFrame};
use katarina_export::{ExportError, Still, StillFormat, export_still};
use katarina_media::{FfmpegTools, probe};
use katarina_testkit::{self as kit, ClipSpec};

/// 1초(30프레임) 320×180 영상 하나로 만든 시퀀스의 계획.
fn plan(dir: &Path, tools: &FfmpegTools) -> RenderPlan {
    let source = dir.join("원본.mp4");
    kit::make_clip(
        tools,
        &source,
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    kit::project_keeping(probe(tools, &source).unwrap(), &[(0, 30)])
        .render_plan()
        .unwrap()
}

/// 그림의 (코덱, 픽셀 형식, 가로, 세로).
fn stream(tools: &FfmpegTools, path: &Path) -> Vec<String> {
    let out = kit::run(
        Command::new(&tools.ffprobe)
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,pix_fmt,width,height",
                "-of",
                "default=nw=1:nk=1",
            ])
            .arg(path),
    );
    String::from_utf8(out).unwrap().lines().map(String::from).collect()
}

#[test]
fn each_format_writes_the_frame_at_full_size() {
    let (dir, tools) = (tempfile::tempdir().unwrap(), kit::tools());
    let plan = plan(dir.path(), &tools);
    let frame = |at: i64| plan.slice(SeqFrame(at), SeqFrame(at + 1));
    for (format, sixteen_bit, codec, pix_fmt) in [
        (StillFormat::Png, false, "png", "rgba"),
        (StillFormat::Png, true, "png", "rgba64be"),
        (StillFormat::Jpeg, false, "mjpeg", "yuvj444p"),
        (StillFormat::Tiff, false, "tiff", "rgb24"),
        (StillFormat::Tiff, true, "tiff", "rgba64le"),
        (StillFormat::Bmp, false, "bmp", "bgr24"),
    ] {
        let still = Still { format, sixteen_bit };
        let out = dir.path().join(format!("프레임 {sixteen_bit}.{}", format.extension()));
        assert_eq!(
            export_still(&tools, &frame(12), still, None, &out, false, &idle()),
            Ok(out.clone())
        );
        assert_eq!(stream(&tools, &out), [codec, "320", "180", pix_fmt], "{still:?}");
        // 고른 프레임이다(JPEG은 손실이 있어도 번호 띠는 읽힌다).
        assert_eq!(kit::decode_frame_numbers(&tools, &out), [12], "{still:?}");
    }
    // 임시 파일은 남지 않는다.
    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn an_existing_file_is_kept_unless_replace_is_chosen() {
    let (dir, tools) = (tempfile::tempdir().unwrap(), kit::tools());
    let plan = plan(dir.path(), &tools);
    let frame = |at: i64| plan.slice(SeqFrame(at), SeqFrame(at + 1));
    let out = dir.path().join("시퀀스 01.png");
    fs::write(&out, b"user file").unwrap();
    let still = Still::default();
    assert_eq!(
        export_still(&tools, &frame(5), still, None, &out, false, &idle()),
        Err(ExportError::DestinationExists(out.clone()))
    );
    assert_eq!(fs::read(&out).unwrap(), b"user file");
    // 바꾸기를 고르면 바꾼다.
    assert_eq!(
        export_still(&tools, &frame(5), still, None, &out, true, &idle()),
        Ok(out.clone())
    );
    assert_eq!(kit::decode_frame_numbers(&tools, &out), [5]);
    // 폴더가 없으면 아무것도 쓰지 않는다.
    let missing = dir.path().join("없는 폴더").join("x.png");
    assert_eq!(
        export_still(&tools, &frame(5), still, None, &missing, false, &idle()),
        Err(ExportError::FolderMissing(missing.clone()))
    );
    // 취소하면 아무것도 남기지 않는다(목적지도, 임시 파일도).
    let cancelled = dir.path().join("취소.png");
    let before: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        export_still(
            &tools,
            &frame(5),
            still,
            None,
            &cancelled,
            false,
            &AtomicBool::new(true)
        ),
        Err(ExportError::Cancelled)
    );
    let after: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(before, after);
}

fn idle() -> AtomicBool {
    AtomicBool::new(false)
}
