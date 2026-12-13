//! 내보내기 사전 설정 모음: 내장 사전 설정과 사용자 사전 설정, 즐겨찾기.
//!
//! 사용자 사전 설정과 즐겨찾기는 설정 파일 옆의 `export-presets.json`에 둔다. 가져오기·내보내기 파일도 같은
//! 형식이다: `{"format": "katarina.export-presets", "version": 1, "presets": [...], "favorites": [...]}`.
//! 규칙은 FilmCraft(`crates/engine/src/export_tools.rs`)와 같다.
//!
//! - 이름은 대소문자와 문장 부호를 따지지 않고 견준다. 같은 이름의 사용자 사전 설정은 내장을 가린다.
//! - 저장: 이름이 있어야 하고 내장 이름은 안 된다. 같은 이름의 사용자 사전 설정은 바뀐다. 분류는 "사용자",
//!   설명은 "<형식> (사용자 정의)"다. 위치와 범위는 담지 않는다.
//! - 지우기: 사용자 사전 설정만. 즐겨찾기에서도 뺀다.
//! - 가져오기: 더 새 버전과 이름 없는 사전 설정은 받지 않는다. 내장 이름이면 "<이름> (가져옴)"이 된다. 같은
//!   이름은 바꾼다.

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};

use katarina_core::FrameRate;
use katarina_export::{
    AudioCodec, BitrateMode, DnxhrProfile, ExportSettings, ExrCompression, Format, Metadata, Mux, PixelAspect,
    ProResProfile, Profile, SampleSize, Scaling, find_preset, preset_key, presets,
};
use katarina_i18n::{t, tf, tn};
use serde::{Deserialize, Serialize};

/// 파일 형식의 이름.
pub const FILE_FORMAT: &str = "katarina.export-presets";
/// 설정 폴더 안의 사용자 사전 설정 파일 이름.
pub const FILE_NAME: &str = "export-presets.json";
/// 사용자 사전 설정의 분류.
pub const USER_CATEGORY: &str = tn!("사용자");

/// 목록에 보이는 사전 설정(내장이나 사용자).
#[derive(Clone, Debug, PartialEq)]
pub struct ExportPreset {
    pub name: String,
    pub category: String,
    pub description: String,
    pub settings: ExportSettings,
    /// 내장(지울 수 없고 파일에 남기지 않는다).
    pub builtin: bool,
}

/// 내장과 사용자 사전 설정, 즐겨찾기, 남기는 파일.
#[derive(Debug, Default)]
pub struct PresetLibrary {
    user: Vec<ExportPreset>,
    /// 즐겨찾는 사전 설정 이름(내장이나 사용자).
    favorites: Vec<String>,
    file: Option<PathBuf>,
    /// 원래 파일을 읽지 못했고 사본도 남기지 못했다: 그 파일을 덮어쓰지 않는다.
    keep_file: bool,
}

impl PresetLibrary {
    /// `file`에서 읽는다. 없거나 읽을 수 없으면 비어 있고, 읽을 수 없는 파일은 덮어쓰기 전에 사본(`.bak`)을
    /// 남긴다([`crate::prefs::read_user_file`]). `None`이면 파일에 남기지 않는다(테스트).
    pub fn load(file: Option<PathBuf>) -> Self {
        let mut library = Self {
            file,
            ..Self::default()
        };
        if let Some(path) = &library.file {
            let (read, writable) = crate::prefs::read_user_file(path, parse_file);
            if let Some(read) = read {
                library.user = read.presets;
                library.favorites = read.favorites;
            }
            library.keep_file = !writable;
        }
        library
    }

    /// 임시 파일에 쓴 뒤 바꿔치기한다.
    fn persist(&self) -> Result<(), String> {
        let Some(path) = &self.file else { return Ok(()) };
        if self.keep_file {
            return Err(tf!(
                "사전 설정 파일을 읽지 못해 덮어쓰지 않았습니다: {path}",
                path = path.display()
            ));
        }
        let write = || -> std::io::Result<()> {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            let temp = path.with_extension("json.tmp");
            fs::write(&temp, file_bytes(&self.user, &self.favorites))?;
            fs::rename(&temp, path)
        };
        write().map_err(|e| tf!("사전 설정 파일을 쓰지 못했습니다: {e}", e))
    }

    /// 내장과 사용자 사전 설정(목록 순서, 사용자 사전 설정은 끝에). 같은 이름의 사용자 사전 설정이 내장을 가린다.
    pub fn all(&self) -> Vec<ExportPreset> {
        let mut all: Vec<ExportPreset> = presets()
            .into_iter()
            .filter(|b| !self.user.iter().any(|u| preset_key(&u.name) == preset_key(b.name)))
            .map(|b| ExportPreset {
                name: b.name.to_string(),
                category: b.category.to_string(),
                description: b.description.to_string(),
                settings: b.settings,
                builtin: true,
            })
            .collect();
        all.extend(self.user.iter().cloned());
        all
    }

    /// 이름으로 찾는다(사용자 사전 설정이 먼저).
    pub fn find(&self, name: &str) -> Option<ExportPreset> {
        let key = preset_key(name);
        self.all().into_iter().find(|p| preset_key(&p.name) == key)
    }

    pub fn is_favorite(&self, name: &str) -> bool {
        let key = preset_key(name);
        self.favorites.iter().any(|f| preset_key(f) == key)
    }

    /// 지금 설정을 `name`으로 저장하고 그 이름을 돌려준다.
    pub fn save(&mut self, name: &str, settings: &ExportSettings) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(t!("사전 설정 이름을 입력하세요.").into());
        }
        if find_preset(name).is_some() {
            return Err(tf!("‘{name}’은(는) 내장 사전 설정입니다. 다른 이름을 고르세요.", name));
        }
        let preset = ExportPreset {
            name: name.to_string(),
            category: USER_CATEGORY.into(),
            description: tf!("{format} (사용자 정의)", format = settings.format.label()),
            settings: stored_settings(settings),
            builtin: false,
        };
        let key = preset_key(name);
        match self.user.iter().position(|p| preset_key(&p.name) == key) {
            Some(i) => self.user[i] = preset,
            None => self.user.push(preset),
        }
        self.persist()?;
        Ok(name.to_string())
    }

    /// 사용자 사전 설정을 지운다(즐겨찾기에서도 뺀다).
    pub fn delete(&mut self, name: &str) -> Result<(), String> {
        let key = preset_key(name);
        let before = self.user.len();
        self.user.retain(|p| preset_key(&p.name) != key);
        if self.user.len() == before {
            return Err(if find_preset(name).is_some() {
                tf!("‘{name}’은(는) 내장 사전 설정이라 지울 수 없습니다.", name)
            } else {
                tf!("‘{name}’ 사용자 사전 설정이 없습니다.", name)
            });
        }
        self.favorites.retain(|f| preset_key(f) != key);
        self.persist()
    }

    /// 즐겨찾기를 켜거나 끈다. 켜졌으면 `true`.
    pub fn toggle_favorite(&mut self, name: &str) -> Result<bool, String> {
        let preset = self
            .find(name)
            .ok_or_else(|| tf!("‘{name}’ 사전 설정이 없습니다.", name))?;
        let on = !self.is_favorite(&preset.name);
        let key = preset_key(&preset.name);
        self.favorites.retain(|f| preset_key(f) != key);
        if on {
            self.favorites.push(preset.name);
        }
        self.persist()?;
        Ok(on)
    }

    /// 파일의 사전 설정을 더하고(같은 이름은 바꾼다) 더한 이름들을 돌려준다.
    pub fn import(&mut self, path: &Path) -> Result<Vec<String>, String> {
        let bytes = fs::read(path).map_err(|e| tf!("파일을 읽을 수 없습니다: {e}", e))?;
        let read = parse_file(&bytes)?;
        let mut names = Vec::new();
        for mut preset in read.presets {
            if find_preset(&preset.name).is_some() {
                preset.name = tf!("{name} (가져옴)", name = preset.name);
            }
            let key = preset_key(&preset.name);
            names.push(preset.name.clone());
            match self.user.iter().position(|p| preset_key(&p.name) == key) {
                Some(i) => self.user[i] = preset,
                None => self.user.push(preset),
            }
        }
        self.persist()?;
        Ok(names)
    }

    /// 이름들의 사전 설정(즐겨찾기 표시와 함께)을 파일로 쓰고 그 수를 돌려준다.
    pub fn export(&self, path: &Path, names: &[String]) -> Result<usize, String> {
        let list: Vec<ExportPreset> = names
            .iter()
            .map(|n| {
                self.find(n)
                    .ok_or_else(|| tf!("‘{name}’ 사전 설정이 없습니다.", name = n))
            })
            .collect::<Result<_, _>>()?;
        let favorites: Vec<String> = self
            .favorites
            .iter()
            .filter(|f| list.iter().any(|p| preset_key(&p.name) == preset_key(f)))
            .cloned()
            .collect();
        fs::write(path, file_bytes(&list, &favorites)).map_err(|e| tf!("파일을 쓸 수 없습니다: {e}", e))?;
        Ok(list.len())
    }
}

/// 사전 설정에 담는 설정: 숨은 x264 속도, ADTS, 번인 자막처럼 내보낼 때 정하는 것은 기본값으로 둔다.
fn stored_settings(settings: &ExportSettings) -> ExportSettings {
    Stored::from(settings).settings()
}

fn file_bytes(presets: &[ExportPreset], favorites: &[String]) -> Vec<u8> {
    let file = PresetFile {
        format: FILE_FORMAT.into(),
        version: 1,
        presets: presets
            .iter()
            .map(|p| StoredPreset {
                name: p.name.clone(),
                category: p.category.clone(),
                description: p.description.clone(),
                settings: Stored::from(&p.settings),
            })
            .collect(),
        favorites: favorites.to_vec(),
    };
    serde_json::to_vec_pretty(&file).expect("presets serialize")
}

/// 읽은 사용자 사전 설정과 즐겨찾기.
struct Read {
    presets: Vec<ExportPreset>,
    favorites: Vec<String>,
}

fn parse_file(bytes: &[u8]) -> Result<Read, String> {
    let file: PresetFile =
        serde_json::from_slice(bytes).map_err(|e| tf!("내보내기 사전 설정 파일이 아닙니다: {e}", e))?;
    if file.format != FILE_FORMAT {
        return Err(tf!(
            "내보내기 사전 설정 파일이 아닙니다(형식 ‘{format}’).",
            format = file.format
        ));
    }
    if file.version > 1 {
        return Err(tf!(
            "이 Katarina보다 새 버전(버전 {version})의 사전 설정 파일입니다.",
            version = file.version
        ));
    }
    if file.presets.iter().any(|p| p.name.trim().is_empty()) {
        return Err(t!("이름 없는 사전 설정이 있습니다.").into());
    }
    Ok(Read {
        presets: file
            .presets
            .into_iter()
            .map(|p| ExportPreset {
                name: p.name.trim().to_string(),
                category: if p.category.is_empty() {
                    USER_CATEGORY.into()
                } else {
                    p.category
                },
                description: p.description,
                settings: p.settings.settings(),
                builtin: false,
            })
            .collect(),
        favorites: file.favorites,
    })
}

#[derive(Serialize, Deserialize)]
struct PresetFile {
    format: String,
    version: u32,
    #[serde(default)]
    presets: Vec<StoredPreset>,
    #[serde(default)]
    favorites: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct StoredPreset {
    name: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    settings: Stored,
}

/// 파일에 쓰는 설정. 목록 값은 이름으로 쓰고, 없거나 모르는 값은 기본값이 된다.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    format: String,
    frame_size: Option<(u32, u32)>,
    frame_rate: Option<(u32, u32)>,
    scaling: String,
    pixel_aspect: String,
    alpha: bool,
    profile: String,
    all_intra: bool,
    level: Option<String>,
    bitrate: String,
    target_mbps: Option<f64>,
    adaptive_bits: f64,
    max_mbps: Option<f64>,
    crf: u8,
    keyframe_distance: Option<u32>,
    hardware: bool,
    mux: String,
    prores: String,
    dnxhr: String,
    quality: u8,
    exr_compression: String,
    export_audio: bool,
    audio_codec: String,
    sample_rate: Option<u32>,
    channels: u32,
    audio_bitrate_kbps: u32,
    sample_size: String,
    flac_level: u8,
    title: String,
    creator: String,
    copyright: String,
    description: String,
    comment: String,
}

const SCALINGS: [Scaling; 3] = [Scaling::Fit, Scaling::Fill, Scaling::Stretch];
const PROFILES: [Profile; 4] = [Profile::Baseline, Profile::Main, Profile::High, Profile::High10];
const BITRATES: [BitrateMode; 4] = [BitrateMode::Cbr, BitrateMode::Vbr1, BitrateMode::Vbr2, BitrateMode::Crf];
const MUXES: [Mux; 2] = [Mux::Mp4, Mux::QuickTime];

fn name<T: Debug>(value: T) -> String {
    format!("{value:?}")
}

/// `all` 가운데 이름이 `text`인 값, 없으면 `fallback`.
fn parse<T: Debug + Copy>(all: &[T], text: &str, fallback: T) -> T {
    all.iter().copied().find(|v| name(v) == text).unwrap_or(fallback)
}

impl Default for Stored {
    fn default() -> Self {
        Self::from(&ExportSettings::default())
    }
}

impl From<&ExportSettings> for Stored {
    fn from(s: &ExportSettings) -> Self {
        let m = &s.metadata;
        Self {
            format: name(s.format),
            frame_size: s.frame_size,
            frame_rate: s.frame_rate.map(|r| (r.num(), r.den())),
            scaling: name(s.scaling),
            pixel_aspect: name(s.pixel_aspect),
            alpha: s.alpha,
            profile: name(s.profile),
            all_intra: s.all_intra,
            level: s.level.clone(),
            bitrate: name(s.bitrate),
            target_mbps: s.target_mbps,
            adaptive_bits: s.adaptive_bits,
            max_mbps: s.max_mbps,
            crf: s.crf,
            keyframe_distance: s.keyframe_distance,
            hardware: s.hardware,
            mux: name(s.mux),
            prores: name(s.prores),
            dnxhr: name(s.dnxhr),
            quality: s.quality,
            exr_compression: name(s.exr_compression),
            export_audio: s.export_audio,
            audio_codec: name(s.audio_codec),
            sample_rate: s.sample_rate,
            channels: s.channels,
            audio_bitrate_kbps: s.audio_bitrate_kbps,
            sample_size: name(s.sample_size),
            flac_level: s.flac_level,
            title: m.title.clone(),
            creator: m.creator.clone(),
            copyright: m.copyright.clone(),
            description: m.description.clone(),
            comment: m.comment.clone(),
        }
    }
}

impl Stored {
    fn settings(&self) -> ExportSettings {
        let d = ExportSettings::default();
        ExportSettings {
            format: parse(&Format::ALL, &self.format, d.format),
            frame_size: self.frame_size.map(|(w, h)| (w.clamp(2, 8192), h.clamp(2, 8192))),
            frame_rate: self.frame_rate.and_then(|(n, d)| FrameRate::new(n, d)),
            scaling: parse(&SCALINGS, &self.scaling, d.scaling),
            pixel_aspect: parse(&PixelAspect::ALL, &self.pixel_aspect, d.pixel_aspect),
            alpha: self.alpha,
            profile: parse(&PROFILES, &self.profile, d.profile),
            all_intra: self.all_intra,
            level: self.level.clone(),
            bitrate: parse(&BITRATES, &self.bitrate, d.bitrate),
            target_mbps: self.target_mbps,
            adaptive_bits: if self.adaptive_bits > 0.0 {
                self.adaptive_bits
            } else {
                d.adaptive_bits
            },
            max_mbps: self.max_mbps,
            crf: self.crf.min(51),
            keyframe_distance: self.keyframe_distance,
            hardware: self.hardware,
            mux: parse(&MUXES, &self.mux, d.mux),
            prores: parse(&ProResProfile::ALL, &self.prores, d.prores),
            dnxhr: parse(&DnxhrProfile::ALL, &self.dnxhr, d.dnxhr),
            quality: self.quality.clamp(1, 100),
            exr_compression: parse(&ExrCompression::ALL, &self.exr_compression, d.exr_compression),
            export_audio: self.export_audio,
            audio_codec: parse(&AudioCodec::ALL, &self.audio_codec, d.audio_codec),
            sample_rate: self.sample_rate,
            channels: self.channels,
            audio_bitrate_kbps: self.audio_bitrate_kbps,
            sample_size: parse(&SampleSize::ALL, &self.sample_size, d.sample_size),
            flac_level: self.flac_level.min(8),
            metadata: Metadata {
                title: self.title.clone(),
                creator: self.creator.clone(),
                copyright: self.copyright.clone(),
                description: self.description.clone(),
                comment: self.comment.clone(),
            },
            ..d
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom() -> ExportSettings {
        ExportSettings {
            frame_size: Some((1280, 720)),
            frame_rate: FrameRate::new(24_000, 1001),
            scaling: Scaling::Stretch,
            pixel_aspect: PixelAspect::D1Pal,
            profile: Profile::Main,
            level: Some("4.1".into()),
            bitrate: BitrateMode::Cbr,
            target_mbps: Some(8.5),
            keyframe_distance: Some(30),
            hardware: true,
            mux: Mux::QuickTime,
            audio_codec: AudioCodec::Pcm,
            sample_size: SampleSize::Int24,
            sample_rate: None,
            channels: 6,
            metadata: Metadata {
                title: "제목".into(),
                ..Metadata::default()
            },
            ..ExportSettings::default()
        }
    }

    #[test]
    fn settings_survive_the_file() {
        for settings in [custom(), ExportSettings::for_format(Format::OpenExr)]
            .into_iter()
            .chain(presets().into_iter().map(|p| p.settings))
        {
            assert_eq!(stored_settings(&settings), settings);
        }
        // 모르는 값은 기본값이 된다.
        let stored: Stored = serde_json::from_str(r#"{"format":"Hevc","crf":99}"#).unwrap();
        let settings = stored.settings();
        assert_eq!((settings.format, settings.crf), (Format::H264, 51));
    }

    #[test]
    fn user_presets_follow_filmcraft_rules() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("설정").join(FILE_NAME);
        let mut library = PresetLibrary::load(Some(file.clone()));
        let builtin = "Apple ProRes 422 HQ";
        assert!(library.save("  ", &custom()).is_err());
        assert!(
            library.save("apple prores 422-hq", &custom()).is_err(),
            "a built-in name"
        );
        assert_eq!(library.save(" 내 설정 ", &custom()), Ok("내 설정".into()));
        let mine = library.find("내 설정").unwrap();
        assert_eq!(
            (mine.category.as_str(), mine.description.as_str(), mine.builtin),
            (USER_CATEGORY, "H.264 (사용자 정의)", false)
        );
        assert_eq!(library.all().last().unwrap().name, "내 설정");
        // 같은 이름은 바꾼다.
        library
            .save("내 설정", &ExportSettings::for_format(Format::Wav))
            .unwrap();
        assert_eq!(library.all().iter().filter(|p| !p.builtin).count(), 1);
        assert_eq!(library.find("내 설정").unwrap().settings.format, Format::Wav);
        // 즐겨찾기는 내장과 사용자 모두.
        assert_eq!(library.toggle_favorite(builtin), Ok(true));
        assert_eq!(library.toggle_favorite("내 설정"), Ok(true));
        assert!(library.is_favorite("APPLE PRORES 422 HQ"));
        // 다시 읽어도 같다.
        let reloaded = PresetLibrary::load(Some(file.clone()));
        assert_eq!(reloaded.all(), library.all());
        assert!(reloaded.is_favorite("내 설정") && reloaded.is_favorite(builtin));
        // 내장은 지울 수 없다. 지우면 즐겨찾기에서도 빠진다.
        assert!(library.delete(builtin).unwrap_err().contains("지울 수 없습니다"));
        library.delete("내 설정").unwrap();
        assert!(!library.is_favorite("내 설정") && library.find("내 설정").is_none());
        assert!(library.is_favorite(builtin));
    }

    #[test]
    fn presets_are_exported_and_imported() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = PresetLibrary::load(None);
        library.save("세로 영상", &custom()).unwrap();
        library.toggle_favorite("세로 영상").unwrap();
        let path = dir.path().join("세로 영상.json");
        let names = vec!["세로 영상".to_string(), "Avid DNxHR HQ".to_string()];
        assert_eq!(library.export(&path, &names), Ok(2));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"format\": \"katarina.export-presets\""), "{text}");

        // 다른 곳에서 가져온다: 내장 이름은 "(가져옴)"이 붙는다.
        let mut other = PresetLibrary::load(None);
        assert_eq!(
            other.import(&path),
            Ok(vec!["세로 영상".to_string(), "Avid DNxHR HQ (가져옴)".to_string()])
        );
        assert_eq!(other.find("세로 영상").unwrap().settings, custom());
        assert_eq!(
            other.find("Avid DNxHR HQ (가져옴)").unwrap().settings.format,
            Format::DnxHr
        );
        // 다시 가져오면 바뀔 뿐 늘지 않는다.
        other.import(&path).unwrap();
        assert_eq!(other.all().iter().filter(|p| !p.builtin).count(), 2);

        // 받지 않는 파일.
        let bad = dir.path().join("bad.json");
        for (text, why) in [
            ("not json", "사전 설정 파일이 아닙니다"),
            (r#"{"format":"other","version":1}"#, "형식"),
            (r#"{"format":"katarina.export-presets","version":2}"#, "새 버전"),
            (
                r#"{"format":"katarina.export-presets","version":1,"presets":[{"name":" "}]}"#,
                "이름 없는",
            ),
        ] {
            fs::write(&bad, text).unwrap();
            let error = other.import(&bad).unwrap_err();
            assert!(error.contains(why), "{text}: {error}");
        }
    }

    #[test]
    fn an_unreadable_preset_file_is_kept_before_it_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(FILE_NAME);
        fs::write(&file, b"{ broken").unwrap();
        let mut library = PresetLibrary::load(Some(file.clone()));
        library.save("새 설정", &custom()).unwrap();
        let kept = dir.path().join(format!("{FILE_NAME}.bak"));
        assert_eq!(fs::read(&kept).unwrap(), b"{ broken");
        assert!(PresetLibrary::load(Some(file.clone())).find("새 설정").is_some());

        // 사본을 남길 자리가 없으면(다른 내용의 사본 10개) 원래 파일을 덮어쓰지 않는다.
        fs::write(&file, b"{ broken again").unwrap();
        fs::write(&kept, b"other").unwrap();
        for n in 1..10 {
            fs::write(dir.path().join(format!("{FILE_NAME}.{n}.bak")), b"other").unwrap();
        }
        let mut library = PresetLibrary::load(Some(file.clone()));
        assert!(
            library
                .save("또 다른 설정", &custom())
                .unwrap_err()
                .contains("덮어쓰지 않았습니다")
        );
        assert_eq!(fs::read(&file).unwrap(), b"{ broken again");
    }
}
