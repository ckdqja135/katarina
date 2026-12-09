//! 장마다 그려 번호 붙인 파일로 두는 그림들: 글자 효과의 시간, 라이트 릭, 움직이는 그래픽과 마스크, 카운트다운 리더.
//!
//! FFmpeg는 그 파일들을 `image2`로 차례로 읽는다. 내보내기와 한 장 읽기는 읽기 전에 다 그려 둔다. 미리 보기는 처음
//! 읽는 장들만 그리고([`collect`]) 명령이 낸 장을 받을 때마다 그 앞의 장들을 그린다([`Drawn::before`]): 긴 클립도
//! 기다리지 않고 재생되고, 지나간 장은 다른 임시 파일처럼 지워진다.

use std::cell::RefCell;
use std::io;
use std::sync::Arc;
use std::time::Instant;

/// FFmpeg가 받아 간 장보다 앞서 읽는 그림 수의 한도. 재 보면 필터가 읽는 그림(`movie`)은 23장, 입력으로 읽는 그림은
/// 31장까지 앞선다(입력·디코더·필터·인코더 사이의 대기열과 디코더의 프레임 스레드). 스레드가 더 많은 기계를 보아
/// 넉넉히 잡는다. 받는 쪽 파이프에 쌓이는 장은 [`lead`]가 더한다.
const LEAD: i64 = 96;
/// 받는 쪽 파이프가 담는 바이트의 한도(작은 그림은 여러 장이 쌓인다).
const PIPE_BYTES: usize = 1 << 20;
/// 모자랄 때 한 번에 더 그려 두는 장 수.
const BATCH: i64 = 16;

/// `frame_bytes`바이트짜리 장을 내는 명령에서 FFmpeg가 받아 간 장보다 앞서 읽는 그림 수의 한도.
pub(crate) fn lead(frame_bytes: usize) -> i64 {
    LEAD + (PIPE_BYTES / frame_bytes.max(1)) as i64 + 1
}

type Draw = Box<dyn Fn(i64) -> io::Result<()> + Send + Sync>;

/// 번호 붙인 그림들 하나.
struct Sequence {
    total: i64,
    /// 앞에서부터 이어서 그려 둔 장 수.
    done: i64,
    /// 그리는 일이 스스로 여러 스레드를 써서 한 장씩 그린다.
    one_at_a_time: bool,
    /// k번째 장(0부터)을 파일로 쓴다. 이미 있으면 쓰인 시각만 새로 한다([`crate::hdr::write_lut`]).
    draw: Draw,
}

impl Sequence {
    fn draw(&self, frames: &[i64]) -> io::Result<()> {
        run(&*self.draw, frames, self.one_at_a_time)
    }
}

/// 명령 하나가 읽는 그림들 가운데 처음 읽는 장들만 그려 둔 것([`collect`]).
pub struct Drawn {
    list: Vec<Sequence>,
    lead: i64,
    /// 명령이 내는 장 수.
    span: i64,
    /// 아직 읽지 않은 장들이 지워지지 않게 쓰인 시각을 마지막으로 새로 한 때.
    kept: Instant,
}

thread_local! {
    /// [`collect`] 안이면 (FFmpeg가 앞서 읽는 장 수, 모은 그림들).
    static COLLECTING: RefCell<Option<(i64, Vec<Sequence>)>> = const { RefCell::new(None) };
    /// [`until`] 안이면 그리기를 그만둘 때를 알리는 것.
    static STOP: RefCell<Option<Arc<dyn Fn() -> bool + Send + Sync>>> = const { RefCell::new(None) };
}

/// `build`가 그림들을 그리다가 `stop`이 참이 되면 남은 것을 그리지 않는다(내보내기 취소). 그러면 그 그림을 읽는
/// 효과는 빠지므로 `build`가 지은 명령은 쓰지 말아야 한다.
pub fn until<T>(stop: impl Fn() -> bool + Send + Sync + 'static, build: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<dyn Fn() -> bool + Send + Sync>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            STOP.set(self.0.take());
        }
    }
    let _restore = Restore(STOP.replace(Some(Arc::new(stop))));
    build()
}

/// `build`가 짓는 명령이 읽는 그림들([`sequence`])을 처음 읽는 장들만 그리고 모은다. 명령은 `span`장을 내고,
/// 받는 쪽은 장을 받기 전마다 [`Drawn::before`]를 부른다. `lead`는 [`lead`]다.
pub(crate) fn collect<T>(lead: i64, span: i64, build: impl FnOnce() -> T) -> (T, Drawn) {
    /// 짓다가 멈춰도(패닉) 이 스레드가 모으는 중으로 남지 않게 한다.
    struct Restore(Option<(i64, Vec<Sequence>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            COLLECTING.set(self.0.take());
        }
    }
    let restore = Restore(COLLECTING.replace(Some((lead, Vec::new()))));
    let built = build();
    let list = COLLECTING.take().map(|(_, list)| list).unwrap_or_default();
    drop(restore);
    let drawn = Drawn {
        list,
        lead,
        span,
        kept: Instant::now(),
    };
    (built, drawn)
}

/// 번호 붙인 그림 `total`장을 그린다: `draw(k)`가 k번째 장(0부터)을 파일로 쓴다(이미 있으면 쓰인 시각만 새로 한다).
/// [`collect`] 안이면 처음 읽는 장들만 그리고 나머지는 [`Drawn::before`]에 맡긴다. `one_at_a_time`은 그리는 일이
/// 스스로 여러 스레드를 쓸 때다(아니면 여러 장을 동시에 그린다).
pub(crate) fn sequence(
    total: i64,
    one_at_a_time: bool,
    draw: impl Fn(i64) -> io::Result<()> + Send + Sync + 'static,
) -> io::Result<()> {
    if total <= 0 {
        return Ok(());
    }
    let Some(lead) = COLLECTING.with_borrow(|c| c.as_ref().map(|(lead, _)| *lead)) else {
        return run(&draw, &(0..total).collect::<Vec<_>>(), one_at_a_time);
    };
    let head = total.min(lead);
    let mut first: Vec<i64> = (0..head).collect();
    first.extend(probed(total).into_iter().filter(|k| *k >= head));
    run(&draw, &first, one_at_a_time)?;
    COLLECTING.with_borrow_mut(|c| {
        if let Some((_, list)) = c {
            list.push(Sequence {
                total,
                done: head,
                one_at_a_time,
                draw: Box::new(draw),
            });
        }
    });
    Ok(())
}

/// FFmpeg의 `image2`가 번호 붙인 파일들의 끝을 찾으며 있는지 보는 번호들(첫 파일부터의 거리, `img2dec.c`의
/// `find_image_range`): 1, 2, 4…로 늘려 가다 없으면 마지막으로 있던 곳에서 다시 1, 2, 4…로 간다. 이 장들이 열 때
/// 있어야 `total`장을 끝까지 읽는다.
fn probed(total: i64) -> Vec<i64> {
    let (mut last, mut found) = (0, Vec::new());
    loop {
        let mut range = 0;
        loop {
            let next = if range == 0 { 1 } else { range * 2 };
            if last + next >= total {
                break;
            }
            found.push(last + next);
            range = next;
        }
        if range == 0 {
            return found;
        }
        last += range;
    }
}

/// `frames`의 장들을 그린다. 그리는 동안 오래된 임시 파일을 지우지 않는다.
fn run(draw: &(dyn Fn(i64) -> io::Result<()> + Send + Sync), frames: &[i64], one_at_a_time: bool) -> io::Result<()> {
    let _hold = crate::hdr::hold_files();
    let stop = STOP.with_borrow(Clone::clone);
    let draw = |k: i64| match &stop {
        Some(stop) if stop() => Err(io::Error::other("cancelled")),
        _ => draw(k),
    };
    if one_at_a_time {
        frames.iter().try_for_each(|&k| draw(k))
    } else {
        crate::analysis::par_map(frames, |&k| draw(k)).into_iter().collect()
    }
}

impl Drawn {
    /// 명령이 낸 장을 `n`장 받은 뒤, 다음 장을 받기 전에 부른다: FFmpeg가 그 장을 내려고 읽을 수 있는 그림을 다 그려
    /// 둔다. 실패하면 그 뒤의 그림이 없으니 명령을 멈춰야 한다.
    pub fn before(&mut self, n: i64) -> io::Result<()> {
        // 느리게 재생하면 그려 두고 아직 읽지 않은 장이 오래된 파일로 지워질 수 있다.
        let keep = self.kept.elapsed() > crate::hdr::GRADE_KEEP / 2;
        for s in &mut self.list {
            if keep {
                s.draw(&(n.min(s.done)..s.done).collect::<Vec<_>>())?;
            }
            // 그림이 명령보다 길면(앞뒤 장을 더 읽는 효과, 전환의 핸들) 명령의 첫 장이 그만큼 뒤의 그림까지 읽는다.
            let need = (n + (s.total - self.span).max(0) + self.lead).min(s.total);
            if need > s.done {
                let until = (need + BATCH).min(s.total);
                s.draw(&(s.done..until).collect::<Vec<_>>())?;
                s.done = until;
            }
        }
        if keep {
            self.kept = Instant::now();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex};

    /// `image2`가 끝을 찾는 방식 그대로: `exists`인 번호만 있을 때 찾는 마지막 번호.
    fn last_found(exists: impl Fn(i64) -> bool) -> i64 {
        let mut last = 0;
        loop {
            let mut range = 0;
            loop {
                let next = if range == 0 { 1 } else { range * 2 };
                if !exists(last + next) {
                    break;
                }
                range = next;
            }
            if range == 0 {
                return last;
            }
            last += range;
        }
    }

    #[test]
    fn the_probed_frames_let_ffmpeg_find_the_last_one() {
        for total in [1, 2, 3, 5, 64, 97, 600, 18_000, 107_892] {
            let have: BTreeSet<i64> = probed(total).into_iter().collect();
            assert_eq!(last_found(|k| k == 0 || have.contains(&k)), total - 1, "{total}");
            assert!(
                have.len() <= 150 && have.iter().all(|k| (1..total).contains(k)),
                "{total}"
            );
        }
    }

    /// 그린 장 번호를 적는 그림들.
    fn recorded() -> (
        Arc<Mutex<BTreeSet<i64>>>,
        impl Fn(i64) -> io::Result<()> + Send + Sync + 'static,
    ) {
        let seen = Arc::new(Mutex::new(BTreeSet::new()));
        let record = seen.clone();
        (seen, move |k| {
            record.lock().unwrap().insert(k);
            Ok(())
        })
    }

    #[test]
    fn everything_is_drawn_at_once_outside_a_preview() {
        let (seen, draw) = recorded();
        sequence(500, false, draw).unwrap();
        assert_eq!(seen.lock().unwrap().len(), 500);
    }

    #[test]
    fn a_preview_draws_only_ahead_of_the_frames_taken() {
        let (seen, draw) = recorded();
        let ((), mut drawn) = collect(100, 5000, || sequence(5000, false, draw).unwrap());
        let have = || seen.lock().unwrap().clone();
        // 처음 읽는 장들과 끝을 찾는 데 쓰는 장들.
        let first = have();
        assert!((0..100).all(|k| first.contains(&k)) && first.contains(&4096) && first.len() < 200);
        // n장을 받은 뒤에는 n + 100번까지는 있다(그 앞은 한 묶음씩 더 그린다).
        for n in [0, 1, 50, 51, 300] {
            drawn.before(n).unwrap();
            let now = have();
            assert!((0..n + 100).all(|k| now.contains(&k)), "{n}");
            assert!(!now.contains(&(n + 100 + BATCH)), "{n}");
        }
        drawn.before(4999).unwrap();
        assert_eq!(have().len(), 5000);
    }

    #[test]
    fn pictures_longer_than_the_command_are_drawn_further_ahead() {
        // 앞뒤로 30장을 더 읽는 효과: 명령의 첫 장이 그림의 30번 뒤까지 읽을 수 있다.
        let (seen, draw) = recorded();
        let ((), mut drawn) = collect(10, 100, || sequence(160, true, draw).unwrap());
        drawn.before(0).unwrap();
        assert!((0..70).all(|k| seen.lock().unwrap().contains(&k)));
        drawn.before(99).unwrap();
        assert_eq!(seen.lock().unwrap().len(), 160);
    }

    #[test]
    fn drawing_stops_when_asked() {
        let (seen, draw) = recorded();
        let count = seen.clone();
        let done = until(
            move || count.lock().unwrap().len() >= 10,
            || sequence(100_000, true, draw),
        );
        assert!(done.is_err());
        assert_eq!(seen.lock().unwrap().len(), 10);
        // 밖에서는 다시 끝까지 그린다.
        let (seen, draw) = recorded();
        sequence(50, false, draw).unwrap();
        assert_eq!(seen.lock().unwrap().len(), 50);
    }

    #[test]
    fn a_frame_that_cannot_be_drawn_is_reported() {
        let full = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let disk = full.clone();
        let draw = move |_| match disk.load(std::sync::atomic::Ordering::Acquire) {
            true => Err(io::Error::other("full")),
            false => Ok(()),
        };
        let ((), mut drawn) = collect(4, 100, || sequence(100, false, draw).unwrap());
        full.store(true, std::sync::atomic::Ordering::Release);
        assert!(drawn.before(0).is_ok());
        assert!(drawn.before(40).is_err());
    }
}
