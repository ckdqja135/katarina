//! 앱 안에서 새 버전 설치.
//!
//! 새 버전 알림의 "업데이트"를 누르면 작업 스레드에서:
//!
//! 1. 바꿀 자리를 정한다. macOS는 실행 파일이 든 `.app` 번들, Windows는 실행 파일이 든 폴더다. 번들 밖에서
//!    실행했거나(개발 빌드), macOS가 격리해 연 앱(App Translocation)이거나, 그 자리에 쓸 수 없으면(디스크
//!    이미지에서 바로 연 앱, 관리자만 쓰는 폴더) 설치하지 않는다. 그때 알림은 받는 곳 링크를 보인다.
//! 2. GitHub의 최신 릴리스에서 이 운영체제의 파일([`ASSET`])과 그 SHA-256(GitHub가 올린 파일마다 적는 값)을
//!    찾는다. 값이 없거나 주소가 이 저장소의 릴리스가 아니면 설치하지 않는다.
//! 3. 임시 폴더에 받아 SHA-256을 확인한다.
//! 4. macOS: 디스크 이미지를 연결해(`hdiutil`) 앱을 번들 옆 숨은 자리에 복사하고(`ditto`) 서명을 확인한
//!    뒤(`codesign`), 원래 번들과 이름을 맞바꾸고 옛 번들을 지운다. Windows: zip을 실행 파일 옆 숨은 폴더에
//!    풀고(`tar`), 파일마다 옛 것의 이름을 바꿔 비켜 놓고 새 것을 옮긴다. 옮기지 못하면 모두 되돌린다. 비켜
//!    놓은 파일은 지우고, 지울 수 없는 것(실행 중인 exe)은 다음에 시작할 때 지운다([`remove_leftovers`]).
//! 5. 돌려준 [`Relaunch`]는 "다시 시작"에서 부른다: 이 프로세스가 끝나기를 기다렸다가 새 앱을 여는 작은
//!    도우미(macOS `sh`, Windows PowerShell)를 띄운다.
//!
//! 운영체제에 들어 있는 프로그램만 쓴다(받기는 `curl`, 확인은 직접 계산하는 SHA-256).

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use katarina_i18n::{t, tf};
use katarina_media::process::{Limits, RunError, command, run_limited};

use super::REPO_API;

/// 이 운영체제·CPU의 릴리스 파일(릴리스 작업 `.github/workflows/release.yml`이 올리는 이름).
const ASSET: Option<&str> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("Katarina-macos-arm64.dmg")
} else if cfg!(all(windows, target_arch = "x86_64")) {
    Some("Katarina-windows-x64.zip")
} else {
    None
};
/// 릴리스 파일 주소는 이 저장소의 릴리스여야 한다.
const DOWNLOAD_PREFIX: &str = "https://github.com/ckdqja135/katarina/releases/download/";
/// 받는 파일의 상한(지금 파일은 100MB 안팎).
const MAX_DOWNLOAD: u64 = 1 << 30;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// 디스크 이미지 연결, 복사, 풀기, 서명 확인 하나의 상한.
const TOOL_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Windows에서 비켜 놓은 옛 파일 이름에 붙이는 꼬리(다른 파일과 헷갈리지 않게).
const LEFTOVER: &str = ".katarina-old";
/// 받거나 풀어 둔 새 앱의 자리(바꿀 자리 옆).
const STAGED: &str = ".katarina-update";

/// 새 앱을 여는 일. "다시 시작"에서 창을 닫기 직전에 부른다.
pub type Relaunch = Box<dyn FnOnce() + Send>;

/// 최신 릴리스를 받아 지금 앱 자리에 설치한다. `progress`는 받은 비율(0–1)이다. 설치하지 못하면 알림에 보일
/// 까닭을 돌려준다(취소도 오류다).
pub fn install(progress: &dyn Fn(f32), cancel: &AtomicBool) -> Result<Relaunch, String> {
    let name = ASSET.ok_or_else(|| t!("이 운영체제에서는 앱 안에서 업데이트할 수 없습니다.").to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let target = target(&exe, cfg!(target_os = "macos"))?;
    let folder = target.parent().unwrap_or(&target);
    writable(if cfg!(target_os = "macos") { folder } else { &target })?;
    remove_leftovers();

    let body = super::get(
        &format!("{REPO_API}/releases/latest"),
        "application/vnd.github+json",
        cancel,
    )
    .ok_or_else(|| t!("최신 릴리스를 확인하지 못했습니다.").to_string())?;
    let asset = asset_from_response(&body, name)?;
    let work = std::env::temp_dir().join(format!("katarina-update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let result = (|| {
        let file = work.join(name);
        download(&asset, &file, progress, cancel)?;
        let digest = fs::File::open(&file).and_then(sha256).map_err(|e| e.to_string())?;
        if digest != asset.sha256 {
            return Err(t!("받은 파일이 릴리스와 달라(SHA-256) 설치하지 않았습니다.").to_string());
        }
        if cfg!(target_os = "macos") {
            install_bundle(&file, &target, &work, cancel)?;
            Ok(relaunch_bundle(target.clone()))
        } else {
            install_folder(&file, &target, cancel)?;
            Ok(relaunch_exe(
                target.join(exe.file_name().unwrap_or("katarina.exe".as_ref())),
            ))
        }
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

/// 바꿀 자리: macOS(`bundle`)는 실행 파일이 든 `.app` 번들, 아니면 실행 파일이 든 폴더.
fn target(exe: &Path, bundle: bool) -> Result<PathBuf, String> {
    let folder = exe
        .parent()
        .ok_or_else(|| t!("실행 파일의 자리를 알 수 없습니다.").to_string())?;
    if !bundle {
        return Ok(folder.to_path_buf());
    }
    if exe.components().any(|c| c.as_os_str() == "AppTranslocation") {
        return Err(t!(
            "macOS가 격리해 연 앱이라 업데이트할 수 없습니다. 앱을 응용 프로그램 폴더로 옮긴 뒤 다시 여세요."
        )
        .into());
    }
    let contents = folder
        .parent()
        .filter(|_| folder.file_name().is_some_and(|n| n == "MacOS"));
    let app = contents
        .filter(|c| c.file_name().is_some_and(|n| n == "Contents"))
        .and_then(Path::parent)
        .filter(|a| a.extension().is_some_and(|e| e == "app"));
    app.map(Path::to_path_buf)
        .ok_or_else(|| t!("앱 번들(.app)에서 실행할 때만 업데이트할 수 있습니다.").to_string())
}

/// `folder`에 파일을 만들고 지울 수 있는지.
fn writable(folder: &Path) -> Result<(), String> {
    let probe = folder.join(format!("{STAGED}-{}", std::process::id()));
    match fs::write(&probe, b"") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(_) => Err(tf!(
            "{folder}에 쓸 수 없어 앱 안에서 업데이트할 수 없습니다.",
            folder = folder.display()
        )),
    }
}

/// 지난 업데이트가 남긴 것(Windows에서 비켜 놓은 옛 파일, 끝내지 못한 설치)을 지운다. 시작할 때 부른다.
pub fn remove_leftovers() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Ok(target) = target(&exe, cfg!(target_os = "macos")) else {
        return;
    };
    let _ = fs::remove_dir_all(staged_path(&target));
    if cfg!(target_os = "macos") {
        let _ = fs::remove_dir_all(aside_path(&target));
    } else {
        remove_moved_aside(&target);
    }
}

/// 바꿀 자리 옆의 새 앱 자리(macOS는 `.katarina-update.app`, Windows는 폴더 안의 `.katarina-update`).
fn staged_path(target: &Path) -> PathBuf {
    if target.extension().is_some_and(|e| e == "app") {
        target.with_file_name(format!("{STAGED}.app"))
    } else {
        target.join(STAGED)
    }
}

/// macOS에서 바꾸는 동안 옛 번들을 비켜 놓는 자리.
fn aside_path(bundle: &Path) -> PathBuf {
    let name = bundle
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    bundle.with_file_name(format!(".{name}{LEFTOVER}"))
}

/// `folder`에서 비켜 놓은 옛 파일을 지운다(아직 실행 중이면 남는다). 비켜 놓는 것은 실행 중이던 exe뿐이라 폴더
/// 바로 아래만 본다.
fn remove_moved_aside(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.to_string_lossy().ends_with(LEFTOVER) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(path);
        }
    }
}

/// 릴리스의 파일 하나.
#[derive(Debug, PartialEq)]
struct Asset {
    url: String,
    size: u64,
    sha256: [u8; 32],
}

fn asset_from_response(body: &[u8], name: &str) -> Result<Asset, String> {
    let missing = || tf!("최신 릴리스에 {name} 파일이 없습니다.", name);
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|_| missing())?;
    let asset = value
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|assets| {
            assets
                .iter()
                .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(name))
        })
        .ok_or_else(missing)?;
    let url = asset
        .get("browser_download_url")
        .and_then(|u| u.as_str())
        .filter(|u| u.starts_with(DOWNLOAD_PREFIX))
        .ok_or_else(missing)?;
    let size = asset
        .get("size")
        .and_then(|s| s.as_u64())
        .filter(|s| (1..=MAX_DOWNLOAD).contains(s));
    let sha256 = asset
        .get("digest")
        .and_then(|d| d.as_str())
        .and_then(|d| d.strip_prefix("sha256:"))
        .and_then(hex32);
    match (size, sha256) {
        (Some(size), Some(sha256)) => Ok(Asset {
            url: url.to_string(),
            size,
            sha256,
        }),
        _ => Err(t!("릴리스 파일의 크기나 SHA-256을 알 수 없어 설치하지 않았습니다.").into()),
    }
}

/// 16진수 64자 → 32바이트.
fn hex32(text: &str) -> Option<[u8; 32]> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (o, pair) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
        *o = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// `curl`로 받는다. 받는 동안 파일 크기로 진행률을 알린다.
fn download(asset: &Asset, to: &Path, progress: &dyn Fn(f32), cancel: &AtomicBool) -> Result<(), String> {
    let mut curl = command(Path::new("curl"));
    curl.args(["--silent", "--show-error", "--fail", "--location", "--max-filesize"])
        .arg(MAX_DOWNLOAD.to_string())
        .arg("--output")
        .arg(to)
        .arg(&asset.url);
    let outcome = std::thread::scope(|scope| {
        let run = scope.spawn(|| {
            let limits = Limits {
                timeout: DOWNLOAD_TIMEOUT,
                max_stdout: 64 << 10,
                cancel,
            };
            run_limited(&mut curl, limits)
        });
        while !run.is_finished() {
            let got = fs::metadata(to).map_or(0, |m| m.len());
            progress((got as f64 / asset.size as f64).min(1.0) as f32);
            std::thread::sleep(Duration::from_millis(150));
        }
        run.join().unwrap_or(Err(RunError::Cancelled))
    });
    match outcome {
        Ok(out) if out.status.success() => {
            progress(1.0);
            Ok(())
        }
        Ok(out) => Err(tf!("새 버전을 받지 못했습니다: {e}", e = out.stderr)),
        Err(RunError::Cancelled) => Err(t!("업데이트를 취소했습니다.").into()),
        Err(e) => Err(tf!("새 버전을 받지 못했습니다: {e}", e = format!("{e:?}"))),
    }
}

/// 운영체제 도구를 실행한다.
fn tool(program: &Path, args: &[&std::ffi::OsStr], cancel: &AtomicBool) -> Result<(), String> {
    let mut run = command(program);
    run.args(args);
    let limits = Limits {
        timeout: TOOL_TIMEOUT,
        max_stdout: 1 << 20,
        cancel,
    };
    match run_limited(&mut run, limits) {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(format!("{}: {}", program.display(), out.stderr)),
        Err(RunError::Cancelled) => Err(t!("업데이트를 취소했습니다.").into()),
        Err(e) => Err(format!("{}: {e:?}", program.display())),
    }
}

/// macOS: 디스크 이미지의 `Katarina.app`을 `bundle` 자리에 설치한다.
fn install_bundle(dmg: &Path, bundle: &Path, work: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let mount = work.join("mount");
    fs::create_dir_all(&mount).map_err(|e| e.to_string())?;
    let os = |s: &'static str| std::ffi::OsStr::new(s);
    tool(
        Path::new("/usr/bin/hdiutil"),
        &[
            os("attach"),
            os("-nobrowse"),
            os("-readonly"),
            os("-noautoopen"),
            os("-mountpoint"),
            mount.as_os_str(),
            dmg.as_os_str(),
        ],
        cancel,
    )?;
    let staged = staged_path(bundle);
    let copied = (|| {
        let app = mount.join("Katarina.app");
        if !app.join("Contents/MacOS/katarina").is_file() {
            return Err(t!("받은 디스크 이미지에 Katarina.app이 없습니다.").to_string());
        }
        let _ = fs::remove_dir_all(&staged);
        tool(
            Path::new("/usr/bin/ditto"),
            &[app.as_os_str(), staged.as_os_str()],
            cancel,
        )?;
        tool(
            Path::new("/usr/bin/codesign"),
            &[os("--verify"), os("--strict"), staged.as_os_str()],
            cancel,
        )
    })();
    let never = AtomicBool::new(false);
    if tool(
        Path::new("/usr/bin/hdiutil"),
        &[os("detach"), mount.as_os_str()],
        &never,
    )
    .is_err()
    {
        let _ = tool(
            Path::new("/usr/bin/hdiutil"),
            &[os("detach"), os("-force"), mount.as_os_str()],
            &never,
        );
    }
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(&staged);
        return Err(e);
    }
    swap(&staged, bundle).map_err(|e| tf!("새 앱으로 바꾸지 못했습니다: {e}", e))
}

/// `new`를 `target` 자리로 옮긴다. 옛 것은 비켜 놓았다가 지운다. 옮기지 못하면 옛 것을 되돌려 놓는다.
fn swap(new: &Path, target: &Path) -> io::Result<()> {
    let old = aside_path(target);
    let _ = fs::remove_dir_all(&old);
    fs::rename(target, &old)?;
    if let Err(e) = fs::rename(new, target) {
        let _ = fs::rename(&old, target);
        return Err(e);
    }
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

/// Windows: zip의 `Katarina` 폴더를 `folder`에 덮어 설치한다.
fn install_folder(zip: &Path, folder: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let staged = staged_path(folder);
    let _ = fs::remove_dir_all(&staged);
    fs::create_dir_all(&staged).map_err(|e| e.to_string())?;
    // Windows 10 1803부터 들어 있는 bsdtar는 zip도 푼다(PATH의 다른 tar가 아니라 그것을 쓴다).
    let tar = std::env::var_os("SystemRoot").map_or_else(
        || PathBuf::from("tar.exe"),
        |root| PathBuf::from(root).join("System32").join("tar.exe"),
    );
    let os = std::ffi::OsStr::new;
    let result = tool(
        &tar,
        &[os("-xf"), zip.as_os_str(), os("-C"), staged.as_os_str()],
        cancel,
    )
    .and_then(|()| {
        let root = staged.join("Katarina");
        if !root.join("katarina.exe").is_file() {
            return Err(t!("받은 zip에 katarina.exe가 없습니다.").to_string());
        }
        replace_files(&root, folder).map_err(|e| tf!("새 앱으로 바꾸지 못했습니다: {e}", e))
    });
    let _ = fs::remove_dir_all(&staged);
    result
}

/// `from` 아래의 파일을 `to`의 같은 자리로 옮긴다. 옛 파일은 이름을 바꿔 비켜 놓았다가 다 옮긴 뒤 지운다(실행 중인
/// exe는 지울 수 없어 남는다). 하나라도 옮기지 못하면 모두 되돌려 놓는다.
fn replace_files(from: &Path, to: &Path) -> io::Result<()> {
    let mut moved = Vec::new();
    let result = move_files(from, to, &mut moved);
    if result.is_ok() {
        for (_, aside) in &moved {
            if let Some(aside) = aside {
                let _ = fs::remove_file(aside);
            }
        }
    } else {
        put_back(&moved);
    }
    result
}

/// [`move_files`]가 손댄 자리를 되돌린다.
fn put_back(moved: &[(PathBuf, Option<PathBuf>)]) {
    for (dest, aside) in moved.iter().rev() {
        let _ = fs::remove_file(dest);
        if let Some(aside) = aside
            && let Err(e) = fs::rename(aside, dest)
        {
            log::warn!("could not restore {}: {e}", dest.display());
        }
    }
}

/// [`replace_files`]의 옮기기. 손댄 자리마다 (새 파일 자리, 비켜 놓은 옛 파일)을 `moved`에 적는다.
fn move_files(from: &Path, to: &Path, moved: &mut Vec<(PathBuf, Option<PathBuf>)>) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (source, dest) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            fs::create_dir_all(&dest)?;
            move_files(&source, &dest, moved)?;
            continue;
        }
        let aside = if dest.exists() {
            let mut aside = dest.clone().into_os_string();
            aside.push(LEFTOVER);
            let aside = PathBuf::from(aside);
            let _ = fs::remove_file(&aside);
            fs::rename(&dest, &aside)?;
            Some(aside)
        } else {
            None
        };
        moved.push((dest.clone(), aside));
        fs::rename(&source, &dest)?;
    }
    Ok(())
}

/// macOS: 이 프로세스가 끝나면 `bundle`을 연다.
fn relaunch_bundle(bundle: PathBuf) -> Relaunch {
    Box::new(move || {
        let mut helper = command(Path::new("/bin/sh"));
        helper
            .args([
                "-c",
                r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open "$2""#,
                "sh",
            ])
            .arg(std::process::id().to_string())
            .arg(bundle);
        spawn_helper(helper);
    })
}

/// Windows: 이 프로세스가 끝나면 `exe`를 실행한다. 값은 명령 글자에 넣지 않고 환경 변수로 넘긴다.
fn relaunch_exe(exe: PathBuf) -> Relaunch {
    Box::new(move || {
        let powershell = std::env::var_os("SystemRoot").map_or_else(
            || PathBuf::from("powershell.exe"),
            |root| PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        );
        let mut helper = command(&powershell);
        helper
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Wait-Process -Id $env:KATARINA_WAIT_PID -ErrorAction SilentlyContinue; Start-Process -FilePath $env:KATARINA_RELAUNCH",
            ])
            .env("KATARINA_WAIT_PID", std::process::id().to_string())
            .env("KATARINA_RELAUNCH", exe);
        spawn_helper(helper);
    })
}

fn spawn_helper(mut helper: std::process::Command) {
    helper.stdout(Stdio::null()).stderr(Stdio::null());
    if let Err(e) = helper.spawn() {
        log::warn!("could not relaunch after the update: {e}");
    }
}

/// SHA-256(FIPS 180-4).
fn sha256(mut reader: impl Read) -> io::Result<[u8; 32]> {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
        0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
        0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let compress = |state: &mut [u32; 8], block: &[u8; 64]| {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for (k, w) in K.iter().zip(w) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(*k).wrapping_add(w);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    };
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut buf = vec![0u8; 64 << 10];
    let mut pending: Vec<u8> = Vec::with_capacity(128);
    let mut total: u64 = 0;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        total += n as u64;
        let mut data = &buf[..n];
        if !pending.is_empty() {
            let take = (64 - pending.len()).min(data.len());
            pending.extend_from_slice(&data[..take]);
            data = &data[take..];
            if let Ok(block) = <&[u8; 64]>::try_from(pending.as_slice()) {
                compress(&mut state, block);
                pending.clear();
            }
        }
        let (blocks, rest) = data.as_chunks::<64>();
        for block in blocks {
            compress(&mut state, block);
        }
        pending.extend_from_slice(rest);
    }
    pending.push(0x80);
    while pending.len() % 64 != 56 {
        pending.push(0);
    }
    pending.extend_from_slice(&(total * 8).to_be_bytes());
    for block in pending.as_chunks::<64>().0 {
        compress(&mut state, block);
    }
    let mut out = [0u8; 32];
    for (o, s) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *o = s.to_be_bytes();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: [u8; 32]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// 한 번에 몇 바이트씩만 돌려주는 읽기(블록 경계를 걸치는 경우).
    struct Trickle<'a>(&'a [u8], usize);

    impl Read for Trickle<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.1 = self.1 % 7 + 1;
            let n = self.1.min(self.0.len()).min(buf.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    #[test]
    fn sha256_matches_the_standard_vectors() {
        assert_eq!(
            hex(sha256(&b""[..]).unwrap()),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(sha256(&b"abc"[..]).unwrap()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let two_blocks = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(
            hex(sha256(Trickle(two_blocks, 0)).unwrap()),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        let million = vec![b'a'; 1_000_000];
        assert_eq!(
            hex(sha256(&million[..]).unwrap()),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        assert_eq!(sha256(Trickle(&million, 0)).unwrap(), sha256(&million[..]).unwrap());
    }

    #[test]
    fn the_release_file_needs_this_repository_a_size_and_a_digest() {
        let digest = "a".repeat(64);
        let body = format!(
            r#"{{"tag_name":"v0.3.0","assets":[
                {{"name":"other.zip","browser_download_url":"{DOWNLOAD_PREFIX}v0.3.0/other.zip","size":5,"digest":"sha256:{digest}"}},
                {{"name":"Katarina-macos-arm64.dmg","browser_download_url":"{DOWNLOAD_PREFIX}v0.3.0/Katarina-macos-arm64.dmg","size":1234,"digest":"sha256:{digest}"}}
            ]}}"#
        );
        let asset = asset_from_response(body.as_bytes(), "Katarina-macos-arm64.dmg").unwrap();
        assert_eq!(asset.size, 1234);
        assert_eq!(asset.sha256, [0xaa; 32]);
        assert!(asset.url.ends_with("/v0.3.0/Katarina-macos-arm64.dmg"));
        assert!(asset_from_response(body.as_bytes(), "Katarina-windows-x64.zip").is_err());
        for bad in [
            body.replace(DOWNLOAD_PREFIX, "https://example.com/"),
            body.replace(&format!("sha256:{digest}"), "sha512:00"),
            body.replace(r#""size":1234"#, r#""size":0"#),
            body.replace(&digest, "zz"),
        ] {
            assert!(
                asset_from_response(bad.as_bytes(), "Katarina-macos-arm64.dmg").is_err(),
                "{bad}"
            );
        }
        assert!(asset_from_response(b"<html>", "Katarina-macos-arm64.dmg").is_err());
    }

    #[test]
    fn only_an_app_bundle_or_the_exe_folder_is_replaced() {
        let mac = Path::new("/Applications/Katarina.app/Contents/MacOS/katarina");
        assert_eq!(target(mac, true).unwrap(), Path::new("/Applications/Katarina.app"));
        assert!(target(Path::new("/Users/me/katarina/target/debug/katarina"), true).is_err());
        let translocated =
            Path::new("/private/var/folders/x/AppTranslocation/ABC/d/Katarina.app/Contents/MacOS/katarina");
        assert!(target(translocated, true).is_err());
        let windows = Path::new("/Users/me/Katarina/katarina.exe");
        assert_eq!(target(windows, false).unwrap(), Path::new("/Users/me/Katarina"));
        assert_eq!(
            staged_path(Path::new("/Applications/Katarina.app")),
            Path::new("/Applications/.katarina-update.app")
        );
    }

    #[test]
    fn a_bundle_is_swapped_and_restored_when_the_new_one_cannot_move() {
        let dir = tempfile::tempdir().unwrap();
        let (bundle, new) = (dir.path().join("Katarina.app"), dir.path().join(".katarina-update.app"));
        fs::create_dir_all(bundle.join("Contents")).unwrap();
        fs::write(bundle.join("Contents/old"), b"1").unwrap();
        fs::create_dir_all(new.join("Contents")).unwrap();
        fs::write(new.join("Contents/new"), b"2").unwrap();
        swap(&new, &bundle).unwrap();
        assert!(bundle.join("Contents/new").is_file() && !bundle.join("Contents/old").exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "the old bundle is gone");
        // 새 것이 없으면 옛 것을 되돌려 놓는다.
        assert!(swap(&new, &bundle).is_err());
        assert!(bundle.join("Contents/new").is_file());
    }

    #[test]
    fn a_failed_replacement_puts_every_old_file_back() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("new"), dir.path().join("app"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&to).unwrap();
        for name in ["ffmpeg.exe", "katarina.exe"] {
            fs::write(from.join(name), b"new").unwrap();
            fs::write(to.join(name), b"old").unwrap();
        }
        fs::write(from.join("added.txt"), b"new").unwrap();
        // 폴더가 있어야 할 자리에 파일이 있어 옮기기가 실패한다. 읽는 차례와 상관없이 결과는 같아야 한다.
        fs::create_dir_all(from.join("licenses")).unwrap();
        fs::write(to.join("licenses"), b"old").unwrap();
        assert!(replace_files(&from, &to).is_err());
        for name in ["ffmpeg.exe", "katarina.exe", "licenses"] {
            assert_eq!(fs::read(to.join(name)).unwrap(), b"old", "{name}");
        }
        assert_eq!(
            fs::read_dir(&to).unwrap().count(),
            3,
            "nothing new or moved aside is left"
        );
    }

    #[test]
    fn moved_files_are_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("new"), dir.path().join("app"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(from.join("katarina.exe"), b"new").unwrap();
        fs::write(from.join("added.txt"), b"new").unwrap();
        fs::write(to.join("katarina.exe"), b"old").unwrap();
        let mut moved = Vec::new();
        move_files(&from, &to, &mut moved).unwrap();
        assert_eq!(fs::read(to.join("katarina.exe")).unwrap(), b"new");
        put_back(&moved);
        assert_eq!(fs::read(to.join("katarina.exe")).unwrap(), b"old");
        assert_eq!(
            fs::read_dir(&to).unwrap().count(),
            1,
            "nothing new or moved aside is left"
        );
    }

    #[test]
    fn files_are_replaced_and_ones_in_use_are_moved_aside_then_removed() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("new"), dir.path().join("app"));
        fs::create_dir_all(from.join("licenses")).unwrap();
        fs::create_dir_all(to.join("licenses")).unwrap();
        fs::write(from.join("katarina.exe"), b"new").unwrap();
        fs::write(from.join("licenses/a.txt"), b"new").unwrap();
        fs::write(to.join("katarina.exe"), b"old").unwrap();
        fs::write(to.join("licenses/a.txt"), b"old").unwrap();
        fs::write(to.join("project.katarina"), b"mine").unwrap();
        replace_files(&from, &to).unwrap();
        assert_eq!(fs::read(to.join("katarina.exe")).unwrap(), b"new");
        assert_eq!(fs::read(to.join("licenses/a.txt")).unwrap(), b"new");
        assert_eq!(fs::read(to.join("project.katarina")).unwrap(), b"mine");
        // 실행 중이라 비켜 놓은 파일은 다음에 시작할 때 지운다. 다른 파일은 건드리지 않는다.
        fs::write(to.join(format!("ffmpeg.exe{LEFTOVER}")), b"old").unwrap();
        fs::write(to.join("notes.old"), b"keep").unwrap();
        remove_moved_aside(&to);
        assert!(!to.join(format!("ffmpeg.exe{LEFTOVER}")).exists());
        assert!(to.join("notes.old").exists() && to.join("project.katarina").exists());
    }

    /// 실제 최신 릴리스의 디스크 이미지를 받아 임시 폴더의 옛 번들 자리에 설치한다(다시 열지는 않는다).
    /// 네트워크가 필요해 기본으로는 돌지 않는다. `cargo test -p katarina-app install -- --ignored`
    #[test]
    #[ignore = "network"]
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn the_latest_release_installs_over_an_old_bundle() {
        let cancel = AtomicBool::new(false);
        let body = super::super::get(
            &format!("{REPO_API}/releases/latest"),
            "application/vnd.github+json",
            &cancel,
        )
        .expect("the latest release");
        let asset = asset_from_response(&body, ASSET.unwrap()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (apps, work) = (dir.path().join("Applications"), dir.path().join("work"));
        let bundle = apps.join("Katarina.app");
        fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
        fs::write(bundle.join("Contents/MacOS/katarina"), b"old").unwrap();
        fs::create_dir_all(&work).unwrap();
        let dmg = work.join(ASSET.unwrap());
        let seen = std::sync::Mutex::new(Vec::new());
        download(&asset, &dmg, &|p| seen.lock().unwrap().push(p), &cancel).unwrap();
        assert_eq!(seen.lock().unwrap().last(), Some(&1.0));
        assert_eq!(fs::File::open(&dmg).and_then(sha256).unwrap(), asset.sha256);
        install_bundle(&dmg, &bundle, &work, &cancel).unwrap();
        assert!(fs::metadata(bundle.join("Contents/MacOS/katarina")).unwrap().len() > 1 << 20);
        assert!(bundle.join("Contents/MacOS/ffmpeg").is_file());
        assert!(
            fs::read_dir(&apps).unwrap().count() == 1,
            "no leftovers next to the bundle"
        );
        assert!(
            fs::read_dir(work.join("mount")).unwrap().next().is_none(),
            "the disk image is detached"
        );
    }
}
