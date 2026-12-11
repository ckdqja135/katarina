//! 외부 프로세스 실행과 수명 관리.
//!
//! FFmpeg는 항상 구조화된 인자로 직접 실행한다(셸 문자열 없음). 종료시키는
//! 대상은 이 모듈이 직접 시작해 핸들을 가진 프로세스뿐이다.

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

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

/// [`run_limited`]가 지키는 상한.
pub struct Limits<'a> {
    /// 이 시간 안에 끝나지 않으면 종료시킨다.
    pub timeout: Duration,
    /// 표준 출력이 이 크기를 넘으면 종료시킨다.
    pub max_stdout: usize,
    /// 켜지면 종료시킨다.
    pub cancel: &'a AtomicBool,
}

/// 끝까지 실행된 명령의 결과.
#[derive(Debug)]
pub struct Captured {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    /// 표준 오류의 마지막 부분.
    pub stderr: String,
}

#[derive(Debug)]
pub enum RunError {
    /// 프로세스를 시작하지 못했다.
    Spawn(io::Error),
    TimedOut,
    Cancelled,
    OutputTooLarge,
}

/// 명령을 실행하고 표준 출력을 모은다. 시간·출력 크기 상한을 넘거나 취소되면
/// 프로세스를 종료시키고 회수한 뒤 돌아온다. 어떤 경우에도 프로세스가 남지 않는다.
pub fn run_limited(command: &mut Command, limits: Limits<'_>) -> Result<Captured, RunError> {
    run(command, None, limits)
}

/// [`run_limited`]과 같고, `input`을 표준 입력으로 준다(다 쓰면 닫는다). 명령줄 인자는 다른 사용자도 볼 수
/// 있으므로 비밀(API 키 등)은 이렇게 넘긴다. 입력은 따로 스레드에서 써서, 자식이 출력을 내느라 입력을 읽지
/// 않아도 파이프가 서로 막히지 않는다.
pub fn run_limited_input(command: &mut Command, input: Vec<u8>, limits: Limits<'_>) -> Result<Captured, RunError> {
    run(command, Some(input), limits)
}

fn run(command: &mut Command, input: Option<Vec<u8>>, limits: Limits<'_>) -> Result<Captured, RunError> {
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(RunError::Spawn)?;
    // 자식이 일찍 끝나거나 종료되면 쓰기가 실패한다(깨진 파이프). 그때는 그냥 멈춘다.
    let writer = input.map(|input| {
        let mut stdin = child.stdin.take().expect("stdin is piped");
        thread::spawn(move || {
            let _ = stdin.write_all(&input);
        })
    });
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let stderr = drain_stderr(child.stderr.take().expect("stderr is piped"));

    let overflowed = Arc::new(AtomicBool::new(false));
    let (reader_overflowed, max_stdout) = (overflowed.clone(), limits.max_stdout);
    let reader = thread::spawn(move || {
        let mut collected = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) if collected.len() + n > max_stdout => {
                    // 더 읽지 않는다. 자식은 곧 종료된다.
                    reader_overflowed.store(true, Ordering::Release);
                    break;
                }
                Ok(n) => collected.extend_from_slice(&chunk[..n]),
            }
        }
        collected
    });

    let started = Instant::now();
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(e) => break Err(RunError::Spawn(e)),
        }
        if limits.cancel.load(Ordering::Acquire) {
            break Err(RunError::Cancelled);
        }
        if overflowed.load(Ordering::Acquire) {
            break Err(RunError::OutputTooLarge);
        }
        if started.elapsed() >= limits.timeout {
            break Err(RunError::TimedOut);
        }
        thread::sleep(Duration::from_millis(5));
    };
    if outcome.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    let stdout = reader.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    // 출력이 상한을 넘은 직후 프로세스가 스스로 끝났더라도 잘린 출력을 정상 결과로 쓰지 않는다.
    if overflowed.load(Ordering::Acquire) {
        return Err(RunError::OutputTooLarge);
    }
    outcome.map(|status| Captured { status, stdout, stderr })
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

    fn limits(cancel: &AtomicBool, timeout: Duration, max_stdout: usize) -> Limits<'_> {
        Limits {
            timeout,
            max_stdout,
            cancel,
        }
    }

    #[cfg(unix)]
    #[test]
    fn output_and_status_are_captured() {
        let cancel = AtomicBool::new(false);
        let mut echo = command(Path::new("sh"));
        echo.args(["-c", "printf hello; printf oops >&2; exit 3"]);
        let captured = run_limited(&mut echo, limits(&cancel, Duration::from_secs(10), 1024)).unwrap();
        assert_eq!(captured.stdout, b"hello");
        assert_eq!(captured.stderr, "oops");
        assert_eq!(captured.status.code(), Some(3));
    }

    #[test]
    fn a_process_that_never_finishes_is_stopped_at_the_timeout() {
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let result = run_limited(&mut sleeper(), limits(&cancel, Duration::from_millis(200), 1024));
        assert!(matches!(result, Err(RunError::TimedOut)), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn cancelling_stops_the_process_promptly() {
        let cancel = Arc::new(AtomicBool::new(false));
        let canceller = {
            let cancel = cancel.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                cancel.store(true, Ordering::Release);
            })
        };
        let started = Instant::now();
        let result = run_limited(&mut sleeper(), limits(&cancel, Duration::from_secs(30), 1024));
        canceller.join().unwrap();
        assert!(matches!(result, Err(RunError::Cancelled)), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn endless_output_is_cut_off_at_the_size_limit() {
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let result = run_limited(
            &mut command(Path::new("yes")),
            limits(&cancel, Duration::from_secs(30), 64 * 1024),
        );
        assert!(matches!(result, Err(RunError::OutputTooLarge)), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn input_reaches_the_process_and_large_input_does_not_deadlock() {
        let cancel = AtomicBool::new(false);
        let mut cat = command(Path::new("cat"));
        let captured = run_limited_input(
            &mut cat,
            b"--url x".to_vec(),
            limits(&cancel, Duration::from_secs(10), 1024),
        )
        .unwrap();
        assert_eq!(captured.stdout, b"--url x");
        // 파이프 버퍼보다 훨씬 큰 입력을 다 읽기 전에 출력부터 내는 명령도 끝까지 간다.
        let big = vec![b'a'; 4 << 20];
        let mut cat = command(Path::new("cat"));
        let captured =
            run_limited_input(&mut cat, big.clone(), limits(&cancel, Duration::from_secs(30), 8 << 20)).unwrap();
        assert_eq!(captured.stdout.len(), big.len());
        // 입력을 읽지 않고 끝나는 명령에서도 돌아온다.
        let mut quit = command(Path::new("sh"));
        quit.args(["-c", "exit 0"]);
        let captured = run_limited_input(&mut quit, big, limits(&cancel, Duration::from_secs(30), 1024)).unwrap();
        assert!(captured.status.success());
    }

    #[test]
    fn a_process_waiting_for_more_input_is_still_stopped_at_the_timeout() {
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let result = run_limited_input(
            &mut sleeper(),
            vec![b'a'; 4 << 20],
            limits(&cancel, Duration::from_millis(200), 1024),
        );
        assert!(matches!(result, Err(RunError::TimedOut)), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_missing_program_is_a_spawn_error() {
        let cancel = AtomicBool::new(false);
        let result = run_limited(
            &mut command(Path::new("/nonexistent/program")),
            limits(&cancel, Duration::from_secs(1), 1024),
        );
        assert!(matches!(result, Err(RunError::Spawn(e)) if e.kind() == io::ErrorKind::NotFound));
    }
}
