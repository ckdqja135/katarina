//! AAF·OMF에 넣는 PCM 소리의 WAVE·AIFF 껍데기(FilmCraft `crates/interchange/src/wav.rs`와 craft-audio의
//! `essence_pcm`과 같은 일). PCM은 리틀 엔디언 부호 있는 정수(8비트는 부호 없는)이고 채널이 번갈아 놓인다.

/// WAVE 머리(44바이트): `data` 덩어리의 크기는 `data_bytes`.
pub fn wav_header(data_bytes: u32, channels: u16, sample_rate: u32, bits: u16) -> Vec<u8> {
    let block = u32::from(channels.max(1)) * u32::from(bits.div_ceil(8));
    let mut v = Vec::with_capacity(44);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&data_bytes.saturating_add(36).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&channels.max(1).to_le_bytes());
    v.extend_from_slice(&sample_rate.to_le_bytes());
    v.extend_from_slice(&(block.saturating_mul(sample_rate)).to_le_bytes());
    v.extend_from_slice(&(block.min(u32::from(u16::MAX)) as u16).to_le_bytes());
    v.extend_from_slice(&bits.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_bytes.to_le_bytes());
    v
}

/// PCM을 담은 WAVE 파일.
pub fn wav_file(pcm: &[u8], channels: u16, sample_rate: u32, bits: u16) -> Vec<u8> {
    let mut v = wav_header(
        u32::try_from(pcm.len()).unwrap_or(u32::MAX),
        channels,
        sample_rate,
        bits,
    );
    v.extend_from_slice(pcm);
    if pcm.len() % 2 == 1 {
        v.push(0);
    }
    v
}

/// 80비트 확장 실수(AIFF의 샘플 레이트).
fn extended(rate: u32) -> [u8; 10] {
    let mut out = [0u8; 10];
    if rate == 0 {
        return out;
    }
    let shift = rate.leading_zeros();
    let exponent = 16383 + 31 - shift as u16;
    let mantissa = u64::from(rate) << (32 + shift);
    out[..2].copy_from_slice(&exponent.to_be_bytes());
    out[2..].copy_from_slice(&mantissa.to_be_bytes());
    out
}

fn from_extended(b: &[u8]) -> Option<u32> {
    let exponent = i32::from(u16::from_be_bytes([*b.first()?, *b.get(1)?]) & 0x7FFF);
    let mantissa = u64::from_be_bytes(b.get(2..10)?.try_into().ok()?);
    let shift = 16383 + 63 - exponent;
    if !(0..64).contains(&shift) {
        return None;
    }
    u32::try_from(mantissa >> shift).ok()
}

/// AIFF 머리(`FORM`·`COMM`·`SSND` 머리까지): 소리 `frames`개.
pub fn aiff_header(frames: u32, channels: u16, sample_rate: u32, bits: u16) -> Vec<u8> {
    let data = frames
        .saturating_mul(u32::from(channels.max(1)))
        .saturating_mul(u32::from(bits.div_ceil(8)));
    let mut v = Vec::with_capacity(54);
    v.extend_from_slice(b"FORM");
    v.extend_from_slice(&data.saturating_add(46).to_be_bytes());
    v.extend_from_slice(b"AIFFCOMM");
    v.extend_from_slice(&18u32.to_be_bytes());
    v.extend_from_slice(&channels.max(1).to_be_bytes());
    v.extend_from_slice(&frames.to_be_bytes());
    v.extend_from_slice(&bits.to_be_bytes());
    v.extend_from_slice(&extended(sample_rate));
    v.extend_from_slice(b"SSND");
    v.extend_from_slice(&data.saturating_add(8).to_be_bytes());
    v.extend_from_slice(&[0; 8]);
    v
}

/// PCM(리틀 엔디언)을 담은 AIFF 파일(빅 엔디언 표본).
pub fn aiff_file(pcm: &[u8], channels: u16, sample_rate: u32, bits: u16) -> Vec<u8> {
    let width = usize::from(bits.div_ceil(8)).max(1);
    let frames = pcm.len() / width / usize::from(channels.max(1));
    let mut v = aiff_header(u32::try_from(frames).unwrap_or(u32::MAX), channels, sample_rate, bits);
    for sample in pcm.chunks_exact(width) {
        if width == 1 {
            // AIFF의 8비트는 부호가 있다.
            v.push(sample[0] ^ 0x80);
        } else {
            v.extend(sample.iter().rev());
        }
    }
    if v.len() % 2 == 1 {
        v.push(0);
    }
    v
}

/// 덩어리들: (이름, 내용). 잘린 덩어리는 있는 만큼.
fn chunks(body: &[u8], big_endian: bool) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= body.len() {
        let id = [body[at], body[at + 1], body[at + 2], body[at + 3]];
        let size = [body[at + 4], body[at + 5], body[at + 6], body[at + 7]];
        let size = if big_endian {
            u32::from_be_bytes(size)
        } else {
            u32::from_le_bytes(size)
        } as usize;
        let start = at + 8;
        let end = start.saturating_add(size).min(body.len());
        out.push((id, &body[start..end]));
        at = start.saturating_add(size).saturating_add(size & 1);
    }
    out
}

/// WAVE 파일의 (PCM, 채널, 샘플 레이트, 비트). 정수 PCM만, 잘린 `data`는 있는 만큼(머리만 있는 요약도 읽힌다).
pub fn parse_wav(b: &[u8]) -> Option<(Vec<u8>, u16, u32, u16)> {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let mut format = None;
    let mut data: &[u8] = &[];
    for (id, body) in chunks(&b[12..], false) {
        match &id {
            b"fmt " if body.len() >= 16 => {
                let tag = u16::from_le_bytes([body[0], body[1]]);
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let bits = u16::from_le_bytes([body[14], body[15]]);
                // 1: PCM, 0xFFFE: 확장(PCM으로 본다).
                if matches!(tag, 1 | 0xFFFE) {
                    format = Some((channels, rate, bits));
                }
            }
            b"data" => data = body,
            _ => {}
        }
    }
    let (channels, rate, bits) = format?;
    if channels == 0 || rate == 0 || !matches!(bits, 8 | 16 | 24 | 32) {
        return None;
    }
    Some((data.to_vec(), channels, rate, bits))
}

/// AIFF(·AIFC `NONE`) 파일의 (PCM 리틀 엔디언, 채널, 샘플 레이트, 비트).
pub fn parse_aiff(b: &[u8]) -> Option<(Vec<u8>, u16, u32, u16)> {
    if b.len() < 12 || &b[..4] != b"FORM" || !matches!(&b[8..12], b"AIFF" | b"AIFC") {
        return None;
    }
    let compressed = &b[8..12] == b"AIFC";
    let mut format = None;
    let mut data: &[u8] = &[];
    for (id, body) in chunks(&b[12..], true) {
        match &id {
            b"COMM" if body.len() >= 18 => {
                if compressed && body.get(18..22).is_some_and(|c| c != b"NONE") {
                    return None;
                }
                let channels = u16::from_be_bytes([body[0], body[1]]);
                let bits = u16::from_be_bytes([body[6], body[7]]);
                format = Some((channels, from_extended(&body[8..18])?, bits));
            }
            b"SSND" if body.len() >= 8 => {
                let offset = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
                data = body.get(8 + offset..).unwrap_or(&[]);
            }
            _ => {}
        }
    }
    let (channels, rate, bits) = format?;
    if channels == 0 || rate == 0 || !matches!(bits, 8 | 16 | 24 | 32) {
        return None;
    }
    let width = usize::from(bits / 8);
    let mut pcm = Vec::with_capacity(data.len());
    for sample in data.chunks_exact(width) {
        if width == 1 {
            pcm.push(sample[0] ^ 0x80);
        } else {
            pcm.extend(sample.iter().rev());
        }
    }
    Some((pcm, channels, rate, bits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_and_aiff_round_trip() {
        let pcm: Vec<u8> = (0..48u8).collect();
        for (rate, bits) in [(48_000, 16), (44_100, 24), (96_000, 16), (8_000, 8)] {
            let wav = wav_file(&pcm, 2, rate, bits);
            assert_eq!(parse_wav(&wav), Some((pcm.clone(), 2, rate, bits)));
            let aiff = aiff_file(&pcm, 2, rate, bits);
            assert_eq!(parse_aiff(&aiff), Some((pcm.clone(), 2, rate, bits)));
        }
        // 머리만 있는 요약도 형식은 읽힌다.
        assert_eq!(
            parse_wav(&wav_header(4000, 1, 48_000, 24)),
            Some((Vec::new(), 1, 48_000, 24))
        );
        assert_eq!(parse_aiff(&aiff_header(1000, 6, 44_100, 16)).map(|p| p.1), Some(6));
        assert_eq!(parse_wav(b"RIFF\0\0\0\0WAVE"), None);
        assert_eq!(parse_aiff(b"junk"), None);
    }
}
