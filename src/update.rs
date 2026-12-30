//! GitHub release updates: check the latest release via the REST API,
//! download the zip, unpack it with tar.exe, swap the exe in place and
//! relaunch. No extra crates: curl.exe and tar.exe ship with Windows 10+.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::mpsc;

/// CREATE_NO_WINDOW: the app is windows-subsystem (no console of its own);
/// without the flag every curl/tar/cmd child flashes a console window.
const NO_WINDOW: u32 = 0x0800_0000;

fn cmd(prog: &str) -> Command {
    let mut c = Command::new(prog);
    c.creation_flags(NO_WINDOW);
    c
}

const API: &str = "https://api.github.com/repos/DozdikD/EasyVoice2Text/releases/latest";

/// Channel sender installed by main(): check workers report newer-release
/// tags through it (an empty string means "up to date" for manual checks).
static UPDATE_TX: std::sync::Mutex<Option<mpsc::Sender<String>>> =
    std::sync::Mutex::new(None);

pub fn install_tx(tx: mpsc::Sender<String>) {
    *UPDATE_TX.lock().unwrap() = Some(tx);
}

/// One step of the update pipeline, reported to the status window.
#[derive(Clone)]
pub enum Stage {
    /// Downloading: bytes done and total (total 0 while still unknown).
    Download(usize, usize),
    /// Unpacking the zip.
    Unpack,
    /// Swapping the exe and refreshing the models.
    Install,
    /// Relaunching into the new build.
    Restart,
    /// The pipeline failed; the string is the human-readable reason.
    Failed(String),
}

static STATUS_TX: std::sync::Mutex<Option<mpsc::Sender<Stage>>> =
    std::sync::Mutex::new(None);

pub fn install_status_tx(tx: mpsc::Sender<Stage>) {
    *STATUS_TX.lock().unwrap() = Some(tx);
}

pub fn send_stage(s: Stage) {
    if let Some(tx) = STATUS_TX.lock().unwrap().clone() {
        let _ = tx.send(s);
    }
}

fn curl(args: &[&str]) -> Option<String> {
    let out = cmd("curl.exe").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// "vX.Y.Z" (the v is optional) into a comparable tuple; None on junk.
fn ver(s: &str) -> Option<(u32, u32, u32)> {
    let mut p = s.trim().trim_start_matches('v').split('.');
    let a = p.next()?.trim().parse().ok()?;
    let b = p.next()?.trim().parse().ok()?;
    let c = p.next()?.trim().parse().ok()?;
    Some((a, b, c))
}

/// Value of the first `"key": "..."` string in the (flat) release JSON.
/// The response shape is ours and stable; grepping beats a JSON crate.
fn json_str(body: &str, key: &str) -> Option<String> {
    let i = body.find(key)? + key.len();
    let rest = &body[i..];
    let q1 = rest.find('"')? + 1;
    let q2 = q1 + rest[q1..].find('"')?;
    Some(rest[q1..q2].to_string())
}

/// Value of the first `key` number in the (flat) release JSON.
fn json_num(body: &str, key: &str) -> Option<usize> {
    let i = body.find(key)? + key.len();
    let rest = body[i..].trim_start();
    let end = rest.find(|c: char| !c.is_ascii_digit())?;
    rest[..end].parse().ok()
}

/// Latest release tag when it is newer than the running version.
pub fn check() -> Option<String> {
    let body = curl(&["-sL", "--max-time", "15", API])?;
    let tag = json_str(&body, "\"tag_name\":")?;
    let cur = ver(env!("CARGO_PKG_VERSION"))?;
    let new = ver(&tag)?;
    (new > cur).then_some(tag)
}

/// Run a check on a worker thread. `manual` reports "up to date" too (an
/// empty tag), so the manual button always gets a log answer; the launch
/// check stays silent when everything is fresh.
pub fn spawn_check(manual: bool) {
    let tx = UPDATE_TX.lock().unwrap().clone();
    std::thread::spawn(move || {
        match check() {
            Some(tag) => {
                if let Some(tx) = tx {
                    let _ = tx.send(tag);
                }
            }
            None if manual => {
                if let Some(tx) = tx {
                    let _ = tx.send(String::new());
                }
            }
            None => {}
        }
    });
}

/// The release's zip asset: the first download link ending in .zip, plus
/// its size (the "size" field right after the url) for the progress bar.
fn zip_asset(body: &str) -> Option<(String, usize)> {
    let mut rest = body;
    let mut off = 0;
    while let Some(i) = rest.find("\"browser_download_url\"") {
        if let Some(u) = json_str(&rest[i..], "\"browser_download_url\":")
            && u.ends_with(".zip")
        {
            let size = json_num(&body[off + i..], "\"size\":").unwrap_or(0);
            return Some((u, size));
        }
        off += i + 21;
        rest = &rest[i + 21..];
    }
    None
}

/// Download the release zip, unpack it, swap the exe in place (the old one
/// is kept as *.old as a rollback copy) and refresh models. Relaunches the
/// new build through a delayed cmd start, so the single-instance mutex is
/// free by the time the child checks it. Blocks for the whole transfer —
/// the caller runs it on a worker thread.
pub fn apply(_tag: &str) -> Result<(), String> {
    // The asset list can briefly empty out while a release is being
    // re-uploaded; retry a few times before giving up.
    let (url, size) = {
        let mut found = None;
        for attempt in 0..4 {
            let body = curl(&["-sL", "--max-time", "15", API]).ok_or("github api")?;
            if let Some(a) = zip_asset(&body) {
                found = Some(a);
                break;
            }
            if attempt < 3 {
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        }
        found.ok_or("no zip asset")?
    };
    let dir = std::env::temp_dir().join("EasyVoice2Text-update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join("update.zip");
    // Download with progress: curl runs as a child while we poll the file
    // size against the asset total and report the stage to the UI.
    send_stage(Stage::Download(0, size));
    let mut child = cmd("curl.exe")
        .args(["-sL", "--max-time", "300", "-o"])
        .arg(&zip)
        .arg(&url)
        .spawn()
        .map_err(|e| e.to_string())?;
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(Some(_)) => return Err("download failed".into()),
            Ok(None) => {}
            Err(e) => return Err(e.to_string()),
        }
        let done = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0) as usize;
        send_stage(Stage::Download(done, size));
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    send_stage(Stage::Unpack);
    let ok = cmd("tar.exe")
        .args(["-xf"])
        .arg(&zip)
        .arg("-C")
        .arg(&dir)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        return Err("unpack failed".into());
    }
    send_stage(Stage::Install);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new_exe = dir.join("EasyVoice2Text.exe");
    if !new_exe.exists() {
        return Err("exe not in the archive".into());
    }
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| e.to_string())?;
    std::fs::copy(&new_exe, &exe).map_err(|e| e.to_string())?;
    // Models live next to the exe; refresh them from the archive too.
    let models = dir.join("models");
    if models.is_dir()
        && let Some(parent) = exe.parent()
    {
        let dst = parent.join("models");
        let _ = std::fs::create_dir_all(&dst);
        if let Ok(rd) = std::fs::read_dir(&models) {
            for e in rd.flatten() {
                let _ = std::fs::copy(e.path(), dst.join(e.file_name()));
            }
        }
    }
    let cmdline = format!(
        "ping -n 3 127.0.0.1 >NUL & start \"\" \"{}\"",
        exe.display()
    );
    send_stage(Stage::Restart);
    // raw_arg: cmd parses the whole line itself; Rust's usual quoting
    // would escape the inner quotes as \" and start would choke on them.
    let mut c = cmd("cmd");
    c.raw_arg("/C").raw_arg(&cmdline)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
