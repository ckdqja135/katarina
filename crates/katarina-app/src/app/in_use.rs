//! Windows에서는 다른 프로세스가 연 파일을 지우거나 옮길 수 없다(os error 32). 프로그램 모니터의 정지 화면이나 클립
//! 썸네일을 읽는 FFmpeg(한 장만 읽고 끝난다), 막 쓴 파일을 훑는 백신이 잠깐 쥐고 있는 일이 흔해서, 그 오류일 때만
//! 잠시 기다렸다 다시 한다. 다른 오류와 다른 운영 체제에서는 한 번만 한다.

use std::io;
use std::time::{Duration, Instant};

/// 파일을 쥔 쪽이 놓기를 기다리는 가장 긴 시간.
const WAIT: Duration = Duration::from_secs(2);

/// `op`을 하되, 다른 프로세스가 파일을 쓰고 있다는 오류면 [`WAIT`] 동안 다시 한다.
pub(super) fn retry<T>(mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let started = Instant::now();
    loop {
        match op() {
            Err(e) if is_in_use(&e) && started.elapsed() < WAIT => std::thread::sleep(Duration::from_millis(50)),
            result => return result,
        }
    }
}

/// 다른 프로세스가 파일을 열고 있어 실패했는지(Windows의 ERROR_SHARING_VIOLATION).
pub(super) fn is_in_use(e: &io::Error) -> bool {
    cfg!(windows) && e.raw_os_error() == Some(32)
}
