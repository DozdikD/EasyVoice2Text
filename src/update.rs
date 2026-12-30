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

/// Download the release zip, unpack it, swap the exe in place (the old one
/// is kept as *.old as a rollback copy) and refresh models. Relaunches the
/// new build through a delayed cmd start, so the single-instance mutex is
/// free by the time the child checks it. Blocks for the whole transfer —
/// the caller runs it on a worker thread.
pub fn apply(_tag: &str) -> Result<(), String> {
    let body = curl(&["-sL", "--max-time", "15", API]).ok_or("github api")?;
    // The release's zip asset: the first download link ending in .zip.
    let url = {
        let mut rest = body.as_str();
        let mut found = None;
        while let Some(i) = rest.find("\"browser_download_url\"") {
            if let Some(u) = json_str(&rest[i..], "\"browser_download_url\":")
                && u.ends_with(".zip")
            {
                found = Some(u);
                break;
            }
            rest = &rest[i + 21..];
        }
        found.ok_or("no zip asset")?
    };
    let dir = std::env::temp_dir().join("EasyVoice2Text-update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip = dir.join("update.zip");
    let ok = cmd("curl.exe")
        .args(["-sL", "--max-time", "300", "-o"])
        .arg(&zip)
        .arg(&url)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        return Err("download failed".into());
    }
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
    // raw_arg: cmd parses the whole line itself; Rust's usual quoting
    // would escape the inner quotes as \" and start would choke on them.
    let mut c = cmd("cmd");
    c.raw_arg("/C").raw_arg(&cmdline)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
