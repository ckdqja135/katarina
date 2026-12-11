//! 파일 ▸ 가져오기…로 고른 타임라인 문서(Final Cut Pro XML, FCPXML, OpenTimelineIO, AAF, OMF)를 새 시퀀스로
//! (FilmCraft `crates/interchange`, `ui-egui/src/app/files.rs`, `crates/engine/src/interchange.rs`).
//!
//! 작업 스레드에서 문서를 읽고 문서가 가리키는 파일을 하나씩 검사한다(영상 가져오기와 같은 취소·상태 줄). 이미
//! 프로젝트에 있는 파일은 그 항목을 쓰고, 디스크에 없는 파일은 문서의 정보로 들인 뒤 미디어 연결 창을 연다.
//!
//! ```text
//!  편집.xml ──읽기──▶ 타임라인 ──파일마다 검사──▶ ImportTimeline ──▶ 새 시퀀스(열림)
//!                        │                                    └─ 없는 파일 → 미디어 연결…
//!                        └─ 읽지 못한 것·바꾼 것 → 경고
//! ```
//!
//! AAF·OMF 안에 든 소리는 문서 옆의 새 폴더 "<문서 이름> 오디오"에 WAV 파일로 꺼내 그 파일을 가리킨다. 취소하거나
//! 실패하면 꺼낸 파일과 폴더를 지운다.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use katarina_core::exchange::{Format, Timeline, aaf, comp, omf};
use katarina_core::{EditCommand, MediaInfo};
use katarina_i18n::tf;
use katarina_media::{FfmpegTools, ProbeError, probe_cancellable};

use super::{KatarinaApp, MessageKind};

/// 읽는 문서의 크기 한계.
const MAX_BYTES: u64 = 64 << 20;
/// AAF·OMF는 소리를 담을 수 있어 더 크다(OMF의 한계 2GB).
const MAX_BINARY_BYTES: u64 = 2 << 30;

/// 소리를 담을 수 있는 이진 문서.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Binary {
    Aaf,
    Omf,
}

impl Binary {
    pub(super) const ALL: [Binary; 2] = [Binary::Aaf, Binary::Omf];

    /// 확장자로 고른 형식.
    pub(super) fn of(path: &Path) -> Option<Binary> {
        let ext = path.extension()?.to_str()?;
        Binary::ALL
            .into_iter()
            .find(|b| b.extension().eq_ignore_ascii_case(ext))
    }

    pub(super) fn extension(self) -> &'static str {
        match self {
            Binary::Aaf => "aaf",
            Binary::Omf => "omf",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Binary::Aaf => "AAF",
            Binary::Omf => "OMF",
        }
    }
}

/// 다 읽은 문서.
pub(super) struct TimelineFile {
    name: String,
    timeline: Timeline,
    /// `timeline.media[i]`의 정보.
    media: Vec<MediaInfo>,
    warnings: Vec<String>,
}

/// 작업 스레드에서: 문서를 읽고 파일들을 검사한다. 취소하면 `None`. `known`은 이미 프로젝트에 있는 파일이라
/// 검사하지 않는다.
pub(super) fn read_timeline(
    tools: &FfmpegTools,
    path: &Path,
    format: Format,
    known: &[PathBuf],
    cancel: &AtomicBool,
) -> Option<Result<TimelineFile, String>> {
    let bytes = match read_capped(path, MAX_BYTES, format.name(), "64MB") {
        Ok(bytes) => bytes,
        Err(error) => return Some(Err(error)),
    };
    let text = String::from_utf8_lossy(&bytes);
    let base = path.parent().unwrap_or(Path::new(""));
    let (timeline, warnings) = match format.read(&text, base) {
        Ok(read) => read,
        Err(error) => {
            return Some(Err(tf!(
                "{kind} 파일을 읽지 못했습니다: {error}",
                kind = format.name(),
                error
            )));
        }
    };
    probe_media(tools, path, timeline, warnings, known, cancel)
}

/// `limit` 바이트까지 읽는다.
fn read_capped(path: &Path, limit: u64, kind: &str, shown: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| tf!("파일을 읽을 수 없습니다: {error}", error = e))?;
    if bytes.len() as u64 > limit {
        return Err(tf!("{kind} 파일이 너무 큽니다({shown}까지).", kind, shown));
    }
    Ok(bytes)
}

/// 작업 스레드에서: AAF·OMF를 읽고, 안에 든 소리를 꺼내 쓰고, 파일들을 검사한다. 취소하면 `None`(꺼낸 파일은
/// 지운다).
pub(super) fn read_document(
    tools: &FfmpegTools,
    path: &Path,
    kind: Binary,
    known: &[PathBuf],
    cancel: &AtomicBool,
) -> Option<Result<TimelineFile, String>> {
    let bytes = match read_capped(path, MAX_BINARY_BYTES, kind.name(), "2GB") {
        Ok(bytes) => bytes,
        Err(error) => return Some(Err(error)),
    };
    let base = path.parent().unwrap_or(Path::new(""));
    let mut warnings = Vec::new();
    let doc = match kind {
        Binary::Aaf => aaf::read(&bytes, base, &mut warnings),
        Binary::Omf => omf::read(&bytes, base, &mut warnings),
    };
    drop(bytes);
    let doc = match doc {
        Ok(doc) => doc,
        Err(error) => {
            return Some(Err(tf!(
                "{kind} 파일을 읽지 못했습니다: {error}",
                kind = kind.name(),
                error
            )));
        }
    };
    // 꺼낸 소리는 문서 옆의 새 폴더에.
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let folder = (1..)
        .map(|n| match n {
            1 => base.join(tf!("{stem} 오디오", stem)),
            n => base.join(tf!("{stem} 오디오 {n}", stem, n)),
        })
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .expect("some name is free");
    let Some((timeline, extracted)) = comp::timeline(&doc, &folder, &mut warnings) else {
        return Some(Err(tf!("{kind} 파일에 시퀀스가 없습니다.", kind = kind.name())));
    };
    drop(doc);
    let mut written: Vec<PathBuf> = Vec::new();
    let remove = |written: &[PathBuf]| {
        for file in written {
            let _ = std::fs::remove_file(file);
        }
        let _ = std::fs::remove_dir(&folder);
    };
    if !extracted.is_empty() {
        if let Err(e) = std::fs::create_dir(&folder) {
            return Some(Err(format!("{}: {e}", folder.display())));
        }
        for e in &extracted {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                remove(&written);
                return None;
            }
            if let Err(error) = super::file_export::write_new(&e.path, &e.bytes) {
                remove(&written);
                return Some(Err(error));
            }
            written.push(e.path.clone());
        }
    }
    let read = probe_media(tools, path, timeline, warnings, known, cancel);
    if !matches!(read, Some(Ok(_))) {
        remove(&written);
    }
    read
}

/// 문서가 가리키는 파일들을 검사한다. 취소하면 `None`.
fn probe_media(
    tools: &FfmpegTools,
    path: &Path,
    timeline: Timeline,
    mut warnings: Vec<String>,
    known: &[PathBuf],
    cancel: &AtomicBool,
) -> Option<Result<TimelineFile, String>> {
    let (mut media, mut unreadable) = (Vec::with_capacity(timeline.media.len()), 0);
    for m in &timeline.media {
        if known.contains(&m.path) || !m.path.is_file() {
            media.push(m.placeholder_info());
            continue;
        }
        match probe_cancellable(tools, &m.path, cancel) {
            Ok(info) => media.push(info),
            Err(ProbeError::Cancelled) => return None,
            Err(_) => {
                unreadable += 1;
                media.push(m.placeholder_info());
            }
        }
    }
    if unreadable > 0 {
        warnings.push(tf!(
            "검사하지 못한 파일 {unreadable}개는 문서의 정보로 가져왔습니다.",
            unreadable
        ));
    }
    Some(Ok(TimelineFile {
        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        timeline,
        media,
        warnings,
    }))
}

impl KatarinaApp {
    /// 다 읽은 문서를 새 시퀀스로 들이고 알린다. 파일이 없는 항목이 생기면 미디어 연결 창을 연다.
    pub(super) fn finish_timeline_import(&mut self, file: TimelineFile) {
        let TimelineFile {
            name,
            timeline,
            media,
            mut warnings,
        } = file;
        let clips: usize = timeline
            .video
            .iter()
            .chain(&timeline.audio)
            .map(|l| l.clips.len())
            .sum();
        let command = EditCommand::ImportTimeline {
            timeline: Box::new(timeline),
            media,
        };
        if !self.applied(command, false) {
            self.say(MessageKind::Error, tf!("{name}을(를) 가져오지 못했습니다.", name));
            return;
        }
        let placed = self
            .project
            .sequence()
            .map_or(0, |s| s.tracks().map(|t| t.clips().len()).sum::<usize>());
        if placed < clips {
            warnings.push(tf!(
                "파일에 그림이나 소리가 없어 클립 {n}개는 넣지 않았습니다.",
                n = clips - placed
            ));
        }
        self.choose(self.project.sequences().last().map(|s| s.id()));
        self.timeline.fit();
        let mut text = tf!("‘{name}’을(를) 새 시퀀스로 가져왔습니다.", name);
        if !warnings.is_empty() {
            text.push_str(&tf!(
                " · 경고 {n}개: {list}",
                n = warnings.len(),
                list = warnings.join(" ")
            ));
        }
        self.say(
            if warnings.is_empty() {
                MessageKind::Success
            } else {
                MessageKind::Info
            },
            text,
        );
        self.open_link_media(true);
    }
}
