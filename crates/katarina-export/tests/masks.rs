//! 내보내기도 미리보기와 같은 그래프로 불투명도 마스크와 혼합 모드를 그린다(마스크 그림이 있는 LUT 폴더에서
//! FFmpeg를 실행한다).

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use katarina_core::mask::{MaskEdit, MaskOwner, MaskPath};
use katarina_core::{Blend, EditCommand, EffectEdit, Effects, SeqFrame};
use katarina_export::{Still, StillFormat, export_still};
use katarina_media::decode::video_command;
use katarina_media::probe;
use katarina_testkit::{self as kit, ClipSpec};

fn lut_names() -> HashSet<std::ffi::OsString> {
    std::fs::read_dir(std::env::temp_dir().join("katarina-luts"))
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default()
}

/// PNG 그림을 RGBA로 읽는다.
fn rgba(tools: &katarina_media::FfmpegTools, path: &Path) -> Vec<u8> {
    kit::run(
        Command::new(&tools.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(path)
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]),
    )
}

#[test]
fn exported_frames_are_cut_by_masks_like_the_preview() {
    let (dir, tools) = (tempfile::tempdir().unwrap(), kit::tools());
    let before = lut_names();
    let source = dir.path().join("원본.mp4");
    kit::make_clip(
        &tools,
        &source,
        &ClipSpec {
            frames: 30,
            ..ClipSpec::standard()
        },
    );
    let mut project = kit::project_keeping(probe(&tools, &source).unwrap(), &[(0, 30)]);
    let clip = project.sequence().unwrap().video_tracks()[0].clips()[0].id;
    project
        .apply(EditCommand::Mask {
            clip,
            owner: MaskOwner::Opacity,
            edit: MaskEdit::Create {
                path: MaskPath::ellipse((160.0, 90.0), (100.0, 60.0)),
            },
            at: SeqFrame(0),
        })
        .unwrap();
    project
        .apply(EditCommand::SetEffects {
            clip,
            effects: Effects {
                scale: 800,
                blend: Blend::Screen,
                ..Effects::default()
            },
            edit: EffectEdit::Opacity,
            at: SeqFrame(0),
        })
        .unwrap();
    let plan = project.render_plan().unwrap();
    let frame = plan.slice(SeqFrame(12), SeqFrame(13));
    let out = dir.path().join("프레임.png");
    let still = Still {
        format: StillFormat::Png,
        sixteen_bit: false,
    };
    let idle = std::sync::atomic::AtomicBool::new(false);
    assert_eq!(
        export_still(&tools, &frame, still, None, &out, false, &idle),
        Ok(out.clone())
    );
    let exported = rgba(&tools, &out);
    let segment = plan.frame_at(SeqFrame(12)).unwrap();
    let preview = kit::run(&mut video_command(&tools, &plan, &[segment], (320, 180)).unwrap());
    assert_eq!(exported.len(), preview.len());
    // 타원 밖(모서리)은 검정, 안은 원본이다. 내보낸 것과 미리보기가 같다.
    let px = |img: &[u8], x: usize, y: usize| img[(y * 320 + x) * 4 + 1];
    assert!(px(&exported, 3, 3) < 3 && px(&exported, 316, 176) < 3);
    let diff: f64 = exported
        .chunks(4)
        .zip(preview.chunks(4))
        .map(|(a, b)| f64::from(a[1].abs_diff(b[1])))
        .sum::<f64>()
        / (320.0 * 180.0);
    assert!(diff < 2.0, "export and preview differ by {diff} on average");
    // 이 시험이 LUT 폴더에 만든 마스크 그림을 지운다.
    for name in lut_names().difference(&before) {
        if name.to_string_lossy().starts_with("mask-") {
            let _ = std::fs::remove_file(std::env::temp_dir().join("katarina-luts").join(name));
        }
    }
}
