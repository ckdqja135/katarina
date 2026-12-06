//! 영상 위에 얹는 그림 흐름(번인할 자막).
//!
//! 그림마다 FFmpeg 입력을 하나씩 붙이면 자막이 수백 개일 때 명령줄이 너무 길어지고(Windows는 약 3만
//! 2천 자) 입력마다 스레드가 생긴다. 그래서 같은 크기의 PNG들을 보일 시간과 함께 concat 목록 하나로
//! 묶어, 입력 하나와 overlay 하나로 얹는다. 그림이 바뀌는 때는 프레임 사이(반 프레임 앞)에 두어,
//! 목록의 마이크로초 반올림이 어느 프레임에 어느 그림이 보이는지를 바꾸지 못하게 한다.
//!
//! concat 흐름의 시간 단위는 첫 그림의 것을 따르고, 그림은 기본이 25fps(0.04초 단위)라서 바뀌는 때가
//! 0.04초로 뭉개진다. 그래서 그림마다 `framerate 1000000`을 주어 마이크로초 단위로 만든다(이 옵션은
//! `-safe 0`일 때만 받는다. 목록은 이 모듈이 쓴 파일 이름만 담는다).

use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};

use katarina_core::FrameRate;

/// 영상 위에 얹는 그림 흐름: concat 목록과, 시퀀스 크기 화면에서 그림들의 왼쪽 위 자리.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlay {
    pub list: PathBuf,
    pub x: u32,
    pub y: u32,
}

/// 얹을 그림 하나: 보이는 프레임 `[start, end)`(내보내는 범위의 처음이 0)와 스트레이트 알파 RGBA.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub start: i64,
    pub end: i64,
    pub rgba: Vec<u8>,
}

/// `dir`에 그림들(모두 `width × height`, 시작 순, 겹치지 않음)과 concat 목록을 쓴다. 그림 사이와
/// 마지막 그림 뒤에는 투명한 그림이 보인다. 그림은 하나씩 받아 바로 파일로 쓴다(메모리에 모으지 않는다).
pub fn write_overlay(
    dir: &Path,
    rate: FrameRate,
    (x, y, width, height): (u32, u32, u32, u32),
    pictures: impl IntoIterator<Item = Picture>,
) -> io::Result<Overlay> {
    let gap = "gap.png";
    write_png(&dir.join(gap), width, height, &vec![0; (width * height * 4) as usize])?;
    // 프레임 경계 `b`보다 반 프레임 앞의 시각(마이크로초).
    let at = |b: i64| -> i64 {
        if b <= 0 {
            return 0;
        }
        let (num, den) = (i128::from(rate.num()), i128::from(rate.den()));
        ((2 * i128::from(b) - 1) * den * 1_000_000 / (2 * num)) as i64
    };
    let mut list = String::from("ffconcat version 1.0\n");
    let mut entry = |file: &str, from: i64, to: i64| {
        let us = at(to) - at(from);
        let _ = writeln!(
            list,
            "file {file}\noption framerate 1000000\nduration {}.{:06}",
            us / 1_000_000,
            us % 1_000_000
        );
    };
    let mut shown = 0;
    for (k, picture) in pictures.into_iter().filter(|p| p.end > p.start).enumerate() {
        let file = format!("{k}.png");
        write_png(&dir.join(&file), width, height, &picture.rgba)?;
        if picture.start > shown {
            entry(gap, shown, picture.start);
        }
        entry(&file, picture.start, picture.end);
        shown = picture.end;
    }
    // 마지막 그림이 끝나면 투명한 그림이 끝까지 남는다(overlay가 마지막 그림을 계속 쓰기 때문).
    let _ = writeln!(list, "file {gap}\noption framerate 1000000");
    let path = dir.join("overlay.ffconcat");
    std::fs::write(&path, list)?;
    Ok(Overlay { list: path, x, y })
}

fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> io::Result<()> {
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(rgba))
        .map_err(io::Error::other)
}
