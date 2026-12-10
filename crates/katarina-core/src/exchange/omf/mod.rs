//! 오디오 후반 작업용 OMF Interchange 2.0 쓰기와 같은 짜임 읽기(FilmCraft `crates/interchange/src/omf.rs`,
//! craft-libs `craft-aaf`의 `omf.rs`). 아비드의 공개 *OMF Interchange Specification Version 2.0*과 애플의
//! *Bento Specification* 1.0d5로 짜였다.
//!
//! 파일은 구성 몹(`CMOB`) 하나를 담는다: 타임코드 슬롯과 오디오 트랙마다(모노로 나누면 채널마다) 소리 슬롯 하나.
//! 슬롯은 빈칸(`FILL`)·원본 클립(`SCLP`)·전환(`TRAN`, `SimpleMonoAudioDissolve` 효과)의 시퀀스(`SEQU`)다. 클립
//! 볼륨은 `MonoAudioGain` 효과(`EFFE`): 슬롯 −1이 클립, 슬롯 1이 진폭(`CVAL` 고정값이나 `VVAL` 키프레임).
//! 미디어마다 마스터 몹(`MMOB`)과 파일 원본 몹(`SMOB`, `WAVD`·`AIFD` 서술자: 문서 안의 소리는 `WAVE` 미디어
//! 데이터, 따로 둔 파일은 위치)이 있다. 소리 슬롯의 편집 단위는 샘플 레이트라 편집이 샘플 단위로 맞다.
//!
//! 소리만 쓴다: 비디오 트랙과 마커는 빠진다. 사사로운 속성 둘(클립 이름, 전환 이름)은 명세에 없고, Katarina의
//! 이름으로 쓰고 FilmCraft가 쓴 이름도 읽는다.

mod bento;
mod read;
mod write;

use std::path::Path;

use super::comp::Document;

/// 클립 이름(사사로운 속성).
const CLIP_NAME: &str = "Katarina:SCLP:ClipName";
/// 전환 이름(구성 모델의 `effect`, 사사로운 속성).
const EFFECT_ID: &str = "Katarina:EFFE:EffectID";

/// 문서의 첫 구성의 소리를 OMF 2.0 파일로.
pub fn write(doc: &Document, warnings: &mut Vec<String>) -> Result<Vec<u8>, String> {
    write::write(doc, "Katarina", env!("CARGO_PKG_VERSION"), warnings)
}

/// OMF 2.0 파일을 읽는다. 상대 경로의 미디어는 `base`에서 찾는다.
pub fn read(bytes: &[u8], base: &Path, warnings: &mut Vec<String>) -> Result<Document, String> {
    read::read(bytes, base, warnings)
}

/// `bytes`가 Bento 레이블로 끝나는지(OMF 파일은 그렇다).
pub fn sniff(bytes: &[u8]) -> bool {
    bento::sniff(bytes)
}
