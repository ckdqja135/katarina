//! 외부 프로세스 실행과 수명 관리.
//!
//! FFmpeg는 항상 구조화된 인자로 직접 실행한다(셸 문자열 없음). 종료시키는
//! 대상은 이 모듈이 직접 시작해 핸들을 가진 프로세스뿐이다.

use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

/// stderr에서 보관할 마지막 바이트 수. 오류 원인을 알기엔 충분하고 로그를 채우지는 않는다.
const STDERR_TAIL: usize = 4096;

/// 셸을 거치지 않는 명령을 만든다. 표준 입력은 닫고, Windows에서는 콘솔 창을 띄우지 않는다.
pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// 자식의 stderr를 별도 스레드에서 끝까지 읽고 마지막 부분만 돌려준다.
/// 읽어 주지 않으면 파이프가 차서 자식이 멈출 수 있다.
pub fn drain_stderr(mut stderr: ChildStderr) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut tail: Vec<u8> = Vec::new();
        let mut buf = [0u8; 1024];
        while let Ok(n) = stderr.read(&mut buf) {
            if n == 0 {
                break;
            }
            tail.extend_from_slice(&buf[..n]);
            if tail.len() > 2 * STDERR_TAIL {
                tail.drain(..tail.len() - STDERR_TAIL);
            }
        }
        if tail.len() > STDERR_TAIL {
            tail.drain(..tail.len() - STDERR_TAIL);
        }
        String::from_utf8_lossy(&tail).trim().to_string()
    })
}

/// 다른 스레드에서 종료시킬 수 있는 자식 프로세스 자리.
///
/// 작업 스레드가 자식의 출력을 읽는 동안, 제어 스레드는 [`ProcessSlot::kill`]로
/// 종료 신호만 보내고 기다리지 않는다. 회수([`ProcessSlot::reap`])는 작업
/// 스레드가 한다.
#[derive(Clone, Default)]
pub struct ProcessSlot(Arc<Mutex<Option<Child>>>);

impl ProcessSlot {
    pub fn put(&self, child: Child) {
        let previous = self.0.lock().unwrap().replace(child);
        debug_assert!(previous.is_none(), "slot already holds a process");
    }

    /// 실행 중이면 종료 신호를 보낸다. 기다리지 않는다.
    pub fn kill(&self) {
        if let Some(child) = self.0.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }

    /// 프로세스가 끝나기를 기다려 회수한다.
    pub fn reap(&self) -> Option<ExitStatus> {
        // 기다리는 동안에도 kill()이 들어올 수 있도록 잠금을 짧게만 잡는다.
        loop {
            {
                let mut slot = self.0.lock().unwrap();
                match slot.as_mut().map(Child::try_wait) {
                    None => return None,
                    Some(Ok(None)) => {}
                    Some(Ok(Some(status))) => {
                        *slot = None;
                        return Some(status);
                    }
                    Some(Err(_)) => {
                        *slot = None;
                        return None;
                    }
                }
            }
            thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn sleeper() -> Command {
        #[cfg(unix)]
        {
            let mut c = command(Path::new("sleep"));
            c.arg("30");
            c
        }
        #[cfg(windows)]
        {
            let mut c = command(Path::new("ping"));
            c.args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null());
            c
        }
    }

    #[test]
    fn kill_then_reap_does_not_wait_for_natural_exit() {
        let slot = ProcessSlot::default();
        slot.put(sleeper().spawn().unwrap());
        let started = Instant::now();
        slot.kill();
        let status = slot.reap().expect("process was in the slot");
        assert!(!status.success());
        assert!(started.elapsed() < Duration::from_secs(5));
        // 비어 있는 자리는 조용히 넘어간다.
        slot.kill();
        assert!(slot.reap().is_none());
    }
}
