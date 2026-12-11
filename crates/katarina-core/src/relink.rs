//! 오프라인 미디어와 다시 연결(파일 ▸ 미디어 연결…, 오프라인으로 만들기…). FilmCraft
//! `crates/engine/src/relink.rs`(MIT/Apache-2.0)를 따른다.
//!
//! - **정체.** 가져올 때 파일 크기와 빠른 내용 지문(크기, 처음 1 MiB, 마지막 1 MiB의 해시, [`MediaIdentity`])을
//!   적어 둔다. 지문이 다른 후보는 거절한다(이름이 같은 다른 테이크가 몰래 바뀌지 않게).
//! - **맞추기.** [`check`]가 후보를 원래 파일과 견준다: 파일 이름, 확장자, 지문("클립 ID"), 길이, 미디어 시작
//!   (타임코드), 스트림 정보.
//! - **나머지 자동 재연결.** 한 파일을 찾으면 옛 경로의 앞부분 → 새 경로의 앞부분 바꿈([`derive_remap`])을 다른
//!   없는 파일에 적용해 본다.
//! - **검색.** [`index_folder`]가 폴더 아래의 파일을 이름으로 모은다.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use katarina_i18n::{t, tf};
use serde::{Deserialize, Serialize};

use crate::model::{MediaInfo, MediaKind};
use crate::time::Tick;

/// 파일의 앞과 뒤에서 해시하는 바이트 수.
pub const FINGERPRINT_SPAN: usize = 1 << 20;

/// 파일의 크기와 내용 지문.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MediaIdentity {
    pub size: u64,
    pub fingerprint: u64,
}

/// `size`, `head`, `tail`의 64비트 해시(8바이트 단어마다 곱하고 섞는다, FilmCraft와 같은 식).
pub fn fingerprint(size: u64, head: &[u8], tail: &[u8]) -> u64 {
    let mut h: u64 = 0x243f_6a88_85a3_08d3 ^ size.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut mix = |w: u64| {
        h = (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^= h >> 29;
    };
    for part in [head, tail] {
        let (chunks, rest) = part.as_chunks::<8>();
        for c in chunks {
            mix(u64::from_le_bytes(*c));
        }
        let mut last = [0u8; 8];
        last[..rest.len()].copy_from_slice(rest);
        mix(u64::from_le_bytes(last) ^ ((rest.len() as u64) << 56));
        mix(part.len() as u64);
    }
    h
}

/// 파일의 정체. 많아야 2 MiB를 읽는다.
pub fn identity_of(path: &Path) -> io::Result<MediaIdentity> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let span = FINGERPRINT_SPAN as u64;
    let mut read = |from: u64| -> io::Result<Vec<u8>> {
        file.seek(SeekFrom::Start(from))?;
        let mut buf = Vec::with_capacity(FINGERPRINT_SPAN);
        (&mut file).take(span).read_to_end(&mut buf)?;
        Ok(buf)
    };
    let head = read(0)?;
    let tail = if size > 2 * span {
        read(size - span)?
    } else {
        read(head.len() as u64)?
    };
    Ok(MediaIdentity {
        size,
        fingerprint: fingerprint(size, &head, &tail),
    })
}

/// 미디어 연결 ▸ 일치시킬 파일 속성과 다시 연결하는 법.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchOptions {
    pub file_name: bool,
    pub extension: bool,
    /// 가져올 때 적은 내용 지문("클립 ID"). 적은 것이 없는 항목은 건너뛴다.
    pub clip_id: bool,
    pub duration: bool,
    /// 미디어 시작 타임코드.
    pub media_start: bool,
    /// 프레임 크기, 프레임 레이트, 오디오 채널 수.
    pub metadata: bool,
    /// 한 파일을 찾으면 그 폴더 바꿈을 다른 없는 파일에도 적용한다.
    pub relink_others: bool,
}

impl Default for MatchOptions {
    fn default() -> Self {
        Self {
            file_name: true,
            extension: true,
            clip_id: true,
            duration: true,
            media_start: false,
            metadata: true,
            relink_others: true,
        }
    }
}

/// 후보 파일 하나를 원래 파일과 견준 결과.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub path: PathBuf,
    /// 켜 둔 검사를 모두 통과했다.
    pub ok: bool,
    /// 가져올 때 적은 지문과 같은지(적은 것이 없거나 읽지 못했으면 `None`).
    pub same_file: Option<bool>,
    pub problems: Vec<String>,
    /// 순위: 같은 파일, 이름, 확장자, 통과 순.
    pub score: u32,
    /// 읽은 새 파일의 정보(지문 포함). 싼 검사에서 이미 떨어지면 읽지 않는다.
    pub info: Option<MediaInfo>,
}

/// 경로의 파일 이름(폴더 제외). `\`도 나눈다(다른 운영체제에서 저장한 경로).
pub fn file_name(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.rsplit(['/', '\\']).next().unwrap_or(&s).to_string()
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i + 1..]),
        _ => (name, ""),
    }
}

/// `path`를 원래 파일(`old`)의 새 파일로 검사한다. `used`는 시퀀스가 쓰는 원본 구간의 끝(그보다 짧은 파일은
/// 언제나 거절한다). 파일을 읽어야 하는 검사(길이, 타임코드, 스트림 정보)는 싼 검사가 통과했을 때만 `probe`로 연다.
pub fn check(
    old: &MediaInfo,
    used: Option<Tick>,
    path: &Path,
    options: &MatchOptions,
    probe: impl FnOnce(&Path) -> Result<MediaInfo, String>,
) -> Candidate {
    let mut c = Candidate {
        path: path.to_path_buf(),
        ok: false,
        same_file: None,
        problems: Vec::new(),
        score: 0,
        info: None,
    };
    let (old_name, new_name) = (file_name(&old.path), file_name(path));
    let ((on, oe), (nn, ne)) = (split_ext(&old_name), split_ext(&new_name));
    let name_ok = on.eq_ignore_ascii_case(nn);
    let ext_ok = oe.eq_ignore_ascii_case(ne);
    if options.file_name && !name_ok {
        c.problems.push(tf!("파일 이름이 다릅니다({nn}, 원래 {on})", nn, on));
    }
    if options.extension && !ext_ok {
        c.problems.push(tf!("확장자가 다릅니다(.{ne}, 원래 .{oe})", ne, oe));
    }
    let identity = match identity_of(path) {
        Ok(id) => id,
        Err(e) => {
            c.problems
                .push(tf!("{path}을(를) 읽을 수 없습니다: {e}", path = path.display(), e));
            c.score = u32::from(name_ok) * 4 + u32::from(ext_ok) * 2;
            return c;
        }
    };
    if let Some(want) = old.identity {
        let same = want == identity;
        c.same_file = Some(same);
        if options.clip_id && !same {
            c.problems.push(if want.size != identity.size {
                tf!(
                    "같은 파일이 아닙니다: {new}바이트, 원래 {old}바이트",
                    new = identity.size,
                    old = want.size
                )
            } else {
                t!("같은 파일이 아닙니다: 내용 지문이 다릅니다").to_string()
            });
        }
    }
    if c.problems.is_empty() {
        match probe(path) {
            Ok(mut info) => {
                info.identity = Some(identity);
                compare(old, &info, used, options, &mut c.problems);
                c.info = Some(info);
            }
            Err(e) => c
                .problems
                .push(tf!("{path}을(를) 열 수 없습니다: {e}", path = path.display(), e)),
        }
    }
    c.ok = c.problems.is_empty();
    c.score =
        u32::from(c.same_file == Some(true)) * 8 + u32::from(name_ok) * 4 + u32::from(ext_ok) * 2 + u32::from(c.ok);
    c
}

/// 읽은 새 파일의 정보를 원래 것과 견준다.
fn compare(old: &MediaInfo, new: &MediaInfo, used: Option<Tick>, options: &MatchOptions, problems: &mut Vec<String>) {
    // 사진과 동영상은 길이를 다루는 법이 달라 바꿔 넣을 수 없다.
    if old.kind != new.kind {
        problems.push(t!("종류가 다릅니다(동영상·소리 파일·사진)").to_string());
        return;
    }
    let timed = matches!(old.kind, MediaKind::Movie | MediaKind::AudioOnly);
    if timed && options.duration && old.frame_count > 0 {
        let one = old.frame_rate.frame_to_tick(1).0;
        let (a, b) = (new.duration(), old.duration());
        if (a.0 - b.0).abs() > one {
            problems.push(tf!(
                "길이가 다릅니다({new}초, 원래 {old}초)",
                new = format!("{:.3}", a.0 as f64 / crate::TICKS_PER_SECOND as f64),
                old = format!("{:.3}", b.0 as f64 / crate::TICKS_PER_SECOND as f64)
            ));
        }
    }
    if options.media_start && new.timecode != old.timecode {
        let show = |t: &Option<String>| t.clone().unwrap_or_else(|| t!("없음").to_string());
        problems.push(tf!(
            "미디어 시작이 다릅니다({new}, 원래 {old})",
            new = show(&new.timecode),
            old = show(&old.timecode)
        ));
    }
    if options.metadata {
        if let (Some(a), Some(b)) = (&new.video, &old.video)
            && ((a.width, a.height) != (b.width, b.height) || (timed && new.frame_rate != old.frame_rate))
        {
            problems.push(tf!(
                "영상이 다릅니다({new}, 원래 {old})",
                new = format!("{}×{} {:.3}fps", a.width, a.height, new.frame_rate.as_f64()),
                old = format!("{}×{} {:.3}fps", b.width, b.height, old.frame_rate.as_f64())
            ));
        }
        if new.video.is_some() != old.video.is_some() {
            problems.push(t!("영상 스트림이 있고 없음이 다릅니다").to_string());
        }
        if let (Some(a), Some(b)) = (&new.audio, &old.audio)
            && a.channels != b.channels
        {
            problems.push(tf!(
                "오디오 채널 수가 다릅니다({new}, 원래 {old})",
                new = a.channels,
                old = b.channels
            ));
        }
    }
    // 시퀀스가 쓰는 구간이 새 파일 밖으로 나가면 클립이 깨진다(Katarina는 켜고 끌 수 없다).
    if timed && used.is_some_and(|end| end > new.duration()) {
        problems.push(t!("시퀀스에서 쓰는 구간보다 짧습니다").to_string());
    }
}

/// 파일이 `old`에서 `new`로 옮겨졌을 때의 폴더 바꿈: 뒤에서부터 같은 경로 조각을 떼고 남은 (옛 앞부분, 새
/// 앞부분). 나누는 글자는 `/`로 맞춰 견주므로 Windows 경로도 macOS 경로로 바꿀 수 있다.
pub fn derive_remap(old: &Path, new: &Path) -> Option<(String, String)> {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let (o, n) = (norm(old), norm(new));
    let oc: Vec<&str> = o.split('/').collect();
    let nc: Vec<&str> = n.split('/').collect();
    let mut k = 0;
    while k < oc.len().min(nc.len()) && oc[oc.len() - 1 - k] == nc[nc.len() - 1 - k] {
        k += 1;
    }
    if k == 0 {
        return None;
    }
    let op = oc[..oc.len() - k].join("/");
    let np = nc[..nc.len() - k].join("/");
    (op != np).then_some((op, np))
}

/// 경로에 폴더 바꿈을 적용한다(옛 앞부분으로 시작하지 않으면 `None`).
pub fn apply_remap(path: &Path, from: &str, to: &str) -> Option<PathBuf> {
    let p = path.to_string_lossy().replace('\\', "/");
    let from = from.replace('\\', "/");
    let to = to.replace('\\', "/");
    let rest = p.strip_prefix(from.trim_end_matches('/'))?;
    if !(rest.is_empty() || rest.starts_with('/')) {
        return None;
    }
    Some(PathBuf::from(format!("{}{rest}", to.trim_end_matches('/'))))
}

/// 없는 파일 `missing`을 다른 파일이 `old`에서 `new`로 옮겨진 것을 보고 찾아볼 자리들: 폴더 바꿈을 적용한 경로,
/// 그다음 새 파일의 폴더에 같은 이름. 있는 파일만 남긴다(`exists`).
pub fn guesses(missing: &Path, old: &Path, new: &Path, exists: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut tries = Vec::new();
    if let Some((from, to)) = derive_remap(old, new)
        && let Some(p) = apply_remap(missing, &from, &to)
    {
        tries.push(p);
    }
    if let Some(dir) = new.parent() {
        let p = dir.join(file_name(missing));
        if !tries.contains(&p) {
            tries.push(p);
        }
    }
    tries.retain(|p| exists(p));
    tries
}

/// `root` 아래의 파일을 (소문자) 이름별로 모은다(숨은 파일 제외, 너비 우선, 많아야 `limit`개).
pub fn index_folder(root: &Path, limit: usize) -> BTreeMap<String, Vec<PathBuf>> {
    let mut out: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let mut queue = VecDeque::from([root.to_path_buf()]);
    let mut n = 0;
    while let Some(dir) = queue.pop_front() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            let is_file = if kind.is_symlink() {
                std::fs::metadata(&p).is_ok_and(|m| m.is_file())
            } else {
                kind.is_file()
            };
            if kind.is_dir() {
                queue.push_back(p);
            } else if is_file {
                out.entry(name.to_lowercase()).or_default().push(p);
                n += 1;
                if n >= limit {
                    return out;
                }
            }
        }
    }
    out
}

/// 폴더 색인에서 없는 파일 `missing`의 후보 경로: `exact`면 이름이 같은 것만, 아니면 확장자를 뺀 이름이 같거나 그
/// 이름을 품은 것.
pub fn search(index: &BTreeMap<String, Vec<PathBuf>>, missing: &Path, exact: bool) -> Vec<PathBuf> {
    let name = file_name(missing).to_lowercase();
    let stem = split_ext(&name).0.to_string();
    index
        .iter()
        .filter(|(n, _)| {
            if exact {
                **n == name
            } else {
                split_ext(n).0 == stem || n.contains(&stem)
            }
        })
        .flat_map(|(_, paths)| paths.iter().cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaps_follow_the_moved_folder_across_separators() {
        let (from, to) = derive_remap(Path::new("/old/shoot/day1/a.mp4"), Path::new("/new/day1/a.mp4")).unwrap();
        assert_eq!((from.as_str(), to.as_str()), ("/old/shoot", "/new"));
        assert_eq!(
            apply_remap(Path::new("/old/shoot/day2/b.mp4"), &from, &to),
            Some(PathBuf::from("/new/day2/b.mp4"))
        );
        // 앞부분이 이름 중간에서 끊기면 바꾸지 않는다.
        assert_eq!(apply_remap(Path::new("/old/shooting/b.mp4"), &from, &to), None);
        let (from, to) = derive_remap(Path::new(r"D:\clips\a.mp4"), Path::new("/Volumes/D/clips/a.mp4")).unwrap();
        assert_eq!((from.as_str(), to.as_str()), ("D:", "/Volumes/D"));
        assert_eq!(derive_remap(Path::new("/a/x.mp4"), Path::new("/a/x.mp4")), None);
    }

    #[test]
    fn the_fingerprint_reads_both_ends_and_the_size() {
        let a = fingerprint(10, b"0123456789", b"");
        assert_ne!(a, fingerprint(11, b"0123456789", b""));
        assert_ne!(a, fingerprint(10, b"0123456780", b""));
        assert_ne!(fingerprint(3, b"ab", b"c"), fingerprint(3, b"abc", b""));
    }
}
