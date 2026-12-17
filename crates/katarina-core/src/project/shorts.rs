//! 쇼츠 ▸ 세로 쇼츠 만들기([`EditCommand::ShortsDraft`](super::EditCommand::ShortsDraft)).

use std::sync::Arc;

use katarina_i18n::tf;

use super::{DEFAULT_SAMPLE_RATE, Document, Effect};
use crate::captions::{CaptionAlign, CaptionAnchor, CaptionStyle, Cue};
use crate::edit::{EditError, SourceRange};
use crate::fx::FxKind;
use crate::model::AssetId;
use crate::time::{SeqFrame, TICKS_PER_SECOND, Tick};
use crate::timeline::{Ids, OutputSettings, Sequence};
use crate::transcript::{CaptionRules, SeqWord, Transcript, caption_blocks, sequence_words};

/// 세로 쇼츠 시퀀스의 프레임 크기(9:16).
pub const SHORTS_SIZE: (u32, u32) = (1080, 1920);

/// 원본 `asset`의 `[start, end)`(파일 처음부터의 틱)를 [`SHORTS_SIZE`] 새 시퀀스의 0에 놓고, 영상 클립에 자동
/// 리프레임(대상: 시퀀스)을 걸어 연다. 프레임 레이트와 샘플 레이트는 원본의 것이고, 이름은 "원본 이름 쇼츠 n"이다.
/// `captions`면 원본의 대본으로 자막 트랙도 만든다([`add_captions`]). 영상이 없는 항목이나 하위 클립은 받지
/// 않는다(`UnknownAsset`).
pub(super) fn draft(
    doc: &mut Document,
    asset: AssetId,
    (start, end): (Tick, Tick),
    captions: bool,
) -> Result<Effect, EditError> {
    let Document {
        assets,
        sequences,
        ids,
        transcripts,
        ..
    } = doc;
    let found = assets
        .iter()
        .find(|a| a.id == asset && a.info.video.is_some() && a.subclip.is_none())
        .ok_or(EditError::UnknownAsset(asset))?;
    let rate = found.info.frame_rate;
    let first = rate.tick_to_frame(start).max(0);
    let last = rate.tick_to_frame(end).min(found.placement_frames(rate));
    if last <= first {
        return Err(EditError::EmptyRange);
    }
    let output = OutputSettings {
        width: SHORTS_SIZE.0,
        height: SHORTS_SIZE.1,
        frame_rate: rate,
    };
    let sample_rate = found.info.audio.as_ref().map_or(DEFAULT_SAMPLE_RATE, |a| a.sample_rate);
    let base = found.name();
    let name = (1..)
        .map(|n| tf!("{name} 쇼츠 {n}", name = base.as_str(), n))
        .find(|name| sequences.iter().all(|s| s.name != *name))
        .expect("some number is free");

    let mut seq = Sequence::new(name, output, sample_rate, ids);
    let source = SourceRange {
        asset,
        info: &found.info,
        source_in: rate.frame_to_tick(first),
        frames: last - first,
        channels: found.channel_map.as_ref().map_or(&[], |m| m.clips.as_slice()),
    };
    let video = seq.video_tracks()[0].id;
    let audio = found.info.audio.is_some().then_some(seq.audio_tracks()[0].id);
    seq.place(&source, SeqFrame(0), (Some(video), audio), false, false, ids)?;
    let clip = seq.video_tracks()[0]
        .clips()
        .first()
        .map(|c| c.id)
        .ok_or(EditError::EmptyRange)?;
    seq.apply_fx(&[clip], FxKind::AutoReframe)?;
    if captions {
        let transcript =
            |id| super::transcript_owner(assets, transcripts, id).and_then(|o| transcripts.get(&o).cloned());
        add_captions(&mut seq, &transcript, last - first, ids)?;
    }
    seq.id = AssetId(ids.fresh());
    let effect = Effect {
        open: Some(seq.id),
        playhead: Some(SeqFrame(0)),
        select: Some(vec![clip]),
        ..Effect::default()
    };
    sequences.push(Arc::new(seq));
    Ok(effect)
}

/// 새 쇼츠 시퀀스(길이 `frames`)의 대본으로 세로 쇼츠 자막 트랙을 만든다. 낱말은 대본으로 자막 만들기와 같이
/// 시퀀스의 대본([`sequence_words`])에서 온다: 오디오 클립을 거쳐 시퀀스 시각으로 옮기고, 구간 가장자리에 걸친
/// 낱말은 가운데가 안에 있으면 잘라서 남기고 아니면 뺀다. 자막은 영상 끝을 넘지 않게 자른다(넘으면 시퀀스가 길어져
/// 끝에 검은 화면이 생긴다). 낱말이 없으면 아무것도 만들지 않는다.
fn add_captions(
    seq: &mut Sequence,
    transcript: &dyn Fn(AssetId) -> Option<Arc<Transcript>>,
    frames: i64,
    ids: &mut Ids,
) -> Result<(), EditError> {
    let words = sequence_words(seq, transcript);
    let cues: Vec<Cue> = caption_blocks(&words, &caption_rules(&words), seq.frame_rate())
        .into_iter()
        .map(|b| Cue {
            start: b.start.0,
            end: b.end.0.min(frames),
            text: b.text,
        })
        .filter(|c| c.end > c.start)
        .collect();
    if cues.is_empty() {
        return Ok(());
    }
    let track = seq.import_captions(&cues, ids)?;
    seq.set_caption_style(track, &caption_style())
}

/// 세로 쇼츠 자막의 규칙. 기본(한 줄 42자, 7초)은 가로 화면 것이라 1080px 너비에 [`caption_style`]의 큰 글자로는
/// 넘친다. 가운데 정렬한 줄을 너비의 70 %(756px) 안에 두면 오른쪽 15 %(앱 버튼 자리)가 빈다. 103px 글자에서 한글은
/// 대체 글꼴에 따라 한 글자가 1em까지 넓고(Windows의 맑은 고딕은 1em, macOS의 Apple SD 산돌고딕 Neo는 0.87em),
/// 라틴 글자는 Inter Bold로 빈칸을 넣어 50px 안팎이다.
///
/// - 한 줄: 한글·한자·가나가 많으면 7자(7 × 103 + 외곽선 18 = 739), 아니면 14자(14 × 50). 두 줄까지.
/// - 0.5초 쉬면 새 자막: 쇼츠는 말이 빨라 구절마다 바꾼다.
/// - 길어야 3초: 두 줄(한글 14자, 라틴 28자)은 보통 빠르기로 2초 안팎이면 말하고 읽는다.
/// - 짧아야 1초: 낱말 하나뿐인 자막도 읽을 수 있게(뒤의 조용한 곳으로만 늘린다).
fn caption_rules(words: &[SeqWord]) -> CaptionRules {
    let letters = words
        .iter()
        .flat_map(|w| w.text.chars())
        .filter(|c| c.is_alphanumeric());
    let (wide, all) = letters.fold((0, 0), |(w, a), c| (w + usize::from(is_wide(c)), a + 1));
    let second = TICKS_PER_SECOND as i64;
    CaptionRules {
        max_chars: if wide * 2 > all { 7 } else { 14 },
        lines: 2,
        min_duration: Tick(second),
        max_duration: Tick(3 * second),
        gap_frames: 0,
        break_pause: Tick(second / 2),
    }
}

/// 한 글자가 넓은 글자: 한글(자모, 호환 자모, 음절), 가나, 한자.
fn is_wide(c: char) -> bool {
    matches!(c,
        '\u{1100}'..='\u{11FF}'
        | '\u{3040}'..='\u{30FF}'
        | '\u{3130}'..='\u{318F}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{AC00}'..='\u{D7AF}')
}

/// 세로 쇼츠 자막의 스타일: 상자 없이 굵은 흰 글자에 검은 외곽선, 가운데 정렬, 아래 가장자리에 붙이되 여백을
/// 화면 높이의 25 %로 둔다.
///
/// - 크기 580은 1080줄 화면의 58px이라 1920줄 쇼츠에서는 103px(너비의 10 %쯤)다. 기본 540보다 조금 크다.
/// - 외곽선 50은 쇼츠에서 9px, 글자 크기의 9 %쯤이다.
/// - 아래 25 %(480px)는 쇼츠·릴스·틱톡이 제목, 채널, 설명을 얹는 자리라 비운다. 두 줄이면 자막은 높이의
///   61–75 %, 화면 아래쪽 가운데에 온다.
fn caption_style() -> CaptionStyle {
    CaptionStyle {
        font_style: "Bold".into(),
        size: 580,
        background: false,
        align: CaptionAlign::Center,
        anchor: CaptionAnchor::Bottom,
        margin: 250,
        outline: 50,
        outline_color: [0, 0, 0, 255],
        ..CaptionStyle::default()
    }
}
