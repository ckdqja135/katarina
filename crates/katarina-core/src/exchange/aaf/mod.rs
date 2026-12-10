//! AAF(Advanced Authoring Format) 읽기·쓰기, AAF Edit Protocol을 따른다(FilmCraft `crates/interchange/src/aaf.rs`,
//! craft-libs `craft-aaf`의 `aaf.rs`). AMWA의 공개 명세(AAF Object Specification v1.1, Low-Level Container
//! Specification v1.0.1, Edit Protocol v1.0)로 짜였고, 그릇은 복합 파일([`super::cfb`])이다.
//!
//! 쓴 파일은 맨 위 구성 몹 하나와 미디어마다 마스터 몹, 에센스마다 파일 원본 몹을 담는다(짜임은 [`write`]).
//! 읽기는 같은 짜임과 흔한 변형을 [`super::comp::Document`]로 읽는다. 담지 못하는 것은 건너뛰고 경고로 알린다.
//!
//! 사사로운 꼬리표 셋은 어느 레지스터에도 없다: 전환 이름, 프레임 크기, 오디오 샘플 레이트. 쓰기는 Katarina의
//! 이름으로 쓰고, 읽기는 FilmCraft가 쓴 같은 꼬리표도 읽는다.

mod ids;
mod read;
mod store;
mod write;

use std::path::Path;

use super::cfb;
use super::comp::Document;

/// 전환 이름(구성 모델의 `effect`)을 담는 꼬리표.
const EFFECT_TAG: &str = "Katarina Effect";
/// 구성의 프레임 크기(`1920x1080`).
const FRAME_SIZE_TAG: &str = "Katarina Frame Size";
/// 구성의 오디오 샘플 레이트.
const SAMPLE_RATE_TAG: &str = "Katarina Audio Sample Rate";

/// 문서의 첫 구성과 그 미디어를 AAF 파일로. `small_sectors`면 512바이트 섹터(복합 파일 버전 3).
pub fn write(doc: &Document, small_sectors: bool, warnings: &mut Vec<String>) -> Result<Vec<u8>, String> {
    let identity = write::Identity {
        company: "Katarina",
        product: "Katarina",
        version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
        product_id: *b"KATARINA-AAF-EXP",
    };
    let version = if small_sectors {
        cfb::Version::V3
    } else {
        cfb::Version::V4
    };
    write::write(doc, version, &identity, warnings)
}

/// AAF 파일을 읽는다. 상대 경로의 미디어는 `base`에서 찾는다.
pub fn read(bytes: &[u8], base: &Path, warnings: &mut Vec<String>) -> Result<Document, String> {
    read::read(bytes, base, warnings)
}

/// `bytes`가 AAF 파일로 보이는지(뿌리가 AAF 뿌리 클래스이거나 `Header-2` 저장소가 있는 복합 파일).
pub fn sniff(bytes: &[u8]) -> bool {
    cfb::sniff(bytes)
        && cfb::CompoundFile::open(bytes).is_ok_and(|cf| cf.root().clsid == ids::ROOT || cf.find("Header-2").is_some())
}
