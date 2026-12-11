//! 시퀀스 ▸ 시퀀스 단순화…(FilmCraft `crates/engine/src/sequence_extras.rs`, MIT/Apache-2.0, Premiere 26과 같다):
//! 보는 시퀀스의 사본 "<이름>(단순화)"를 만들어 정리한다. 원래 시퀀스는 그대로다. 비활성 클립, 빈 트랙, 간격(어느
//! 트랙에도 아무것도 없는 구간), 비디오·오디오 효과(모션·불투명도·볼륨 같은 기본 효과와 기본 사운드 효과는 남는다),
//! 텍스트(그래픽 클립과 자막 트랙)를 지우고, 영상 클립을 들어갈 수 있는 가장 낮은 트랙으로 내리고, 영상이나
//! 소리만 남길 수 있다.

use katarina_i18n::tf;
use serde::{Deserialize, Serialize};

use crate::Ids;
use crate::edit::EditError;
use crate::model::{ClipId, LinkId, TrackId};
use crate::time::SeqFrame;
use crate::timeline::{Clip, Sequence, TrackKind};

/// 무엇을 남길지.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Keep {
    #[default]
    Both,
    Video,
    Audio,
}

/// 시퀀스 단순화 창의 선택. 기본값은 FilmCraft와 같다(비활성 클립과 빈 트랙만 지운다).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Simplify {
    /// 새 시퀀스 이름. 비면 "<이름>(단순화)".
    pub name: String,
    pub remove_disabled: bool,
    pub remove_empty_tracks: bool,
    pub close_gaps: bool,
    pub remove_video_effects: bool,
    pub remove_audio_effects: bool,
    pub remove_text: bool,
    pub move_clips_down: bool,
    pub keep: Keep,
}

impl Default for Simplify {
    fn default() -> Self {
        Self {
            name: String::new(),
            remove_disabled: true,
            remove_empty_tracks: true,
            close_gaps: false,
            remove_video_effects: false,
            remove_audio_effects: false,
            remove_text: false,
            move_clips_down: false,
            keep: Keep::Both,
        }
    }
}

/// 단순화한 사본(모든 번호를 새로 받는다). `is_graphic`은 클립이 그래픽(텍스트)인지. 멀티 카메라 소스 시퀀스를
/// 단순화한 사본은 보통 시퀀스다(지운 트랙을 카메라가 가리키지 않게).
pub(crate) fn simplified(
    parent: &Sequence,
    o: &Simplify,
    is_graphic: impl Fn(&Clip) -> bool,
    ids: &mut Ids,
) -> Result<Sequence, EditError> {
    let mut q = parent.renumbered(ids);
    q.name = match o.name.trim() {
        "" => tf!("{name}(단순화)", name = parent.name),
        name => name.to_string(),
    };
    q.multicam = None;
    // 영상만·소리만: 다른 쪽의 클립을 지우고(빈 트랙 하나는 남는다) 연결을 푼다.
    let dropped_kind = match o.keep {
        Keep::Both => None,
        Keep::Video => Some(TrackKind::Audio),
        Keep::Audio => Some(TrackKind::Video),
    };
    if let Some(kind) = dropped_kind {
        let tracks = q.tracks_of_mut(kind);
        tracks.truncate(1);
        tracks[0].clips.clear();
        tracks[0].transitions.clear();
    }
    let drop: Vec<(TrackId, ClipId)> = q
        .tracks()
        .flat_map(|t| t.clips().iter().map(move |c| (t.id, c)))
        .filter(|(_, c)| (o.remove_disabled && c.disabled) || (o.remove_text && is_graphic(c)))
        .map(|(t, c)| (t, c.id))
        .collect();
    for (track, id) in drop {
        q.track_mut(track).expect("listed").remove(id);
    }
    unlink_lonely(&mut q);
    if o.remove_text {
        q.captions.clear();
    }
    for (kind, on) in [
        (TrackKind::Video, o.remove_video_effects),
        (TrackKind::Audio, o.remove_audio_effects),
    ] {
        if on {
            for clip in q.tracks_of_mut(kind).iter_mut().flat_map(|t| t.clips.iter_mut()) {
                clip.fx.retain(|f| f.essential);
            }
        }
    }
    if o.move_clips_down {
        move_clips_down(&mut q);
    }
    if o.close_gaps {
        // 잠긴 트랙 뒤에 클립이 있으면 닫지 않는다(그 트랙만 남고 나머지가 움직이므로).
        if let Ok(removed) = q.close_gaps(SeqFrame(0), SeqFrame(i64::MAX / 2)) {
            for r in removed {
                crate::marker::ripple_markers(&mut q.markers, r.start.0 + r.len, -r.len);
            }
        }
    }
    if o.remove_empty_tracks {
        let empty: Vec<TrackId> = q.tracks().filter(|t| t.clips().is_empty()).map(|t| t.id).collect();
        match q.delete_tracks(&empty) {
            Ok(_) | Err(EditError::NoTracks) => {}
            Err(e) => return Err(e),
        }
    }
    q.settle_transitions();
    Ok(q)
}

/// 짝이 지워진 연결을 푼다.
fn unlink_lonely(q: &mut Sequence) {
    let links: Vec<LinkId> = q.clips().filter_map(|c| c.link).collect();
    for track in q.tracks_mut() {
        for clip in &mut track.clips {
            if clip.link.is_some_and(|l| links.iter().filter(|x| **x == l).count() < 2) {
                clip.link = None;
            }
        }
    }
}

/// 영상 클립을 들어갈 수 있는 가장 낮은 잠기지 않은 트랙으로 내린다(V2부터 위로). 전환이 걸린 클립은 그대로다.
fn move_clips_down(q: &mut Sequence) {
    for from in 1..q.video.len() {
        let ids: Vec<ClipId> = q.video[from].clips().iter().map(|c| c.id).collect();
        for id in ids {
            let source = &q.video[from];
            if source
                .transitions
                .iter()
                .any(|t| t.from == Some(id) || t.to == Some(id))
            {
                continue;
            }
            let clip = source.clips().iter().find(|c| c.id == id).expect("listed");
            let (start, end) = (clip.start, clip.end());
            let free =
                |t: &crate::timeline::Track| !t.locked && t.clips().iter().all(|c| c.end() <= start || c.start >= end);
            let Some(to) = (0..from).find(|&d| free(&q.video[d])) else {
                continue;
            };
            let clip = q.video[from].remove(id).expect("listed");
            let dest = &mut q.video[to];
            dest.clips.push(clip);
            dest.clips.sort_by_key(|c| c.start);
        }
    }
}
