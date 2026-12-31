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

/// True while `pid` names a running process: OpenProcess fails for an
/// unknown/dead one, and GetExitCodeProcess reports STILL_ACTIVE (259)
/// for a live process, its exit code otherwise. Used by the apply()
/// sweep to spare a concurrent instance's in-flight update tree.
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            // ACCESS_DENIED: the pid EXISTS but belongs to another user or
            // session (RDP vs console, two profiles) — treat it as alive so
            // the sweep spares the competitor's tree. Any other failure
            // (invalid parameter) means the pid is really gone.
            return GetLastError() == 5; // ERROR_ACCESS_DENIED
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == 259 // STILL_ACTIVE
    }
}

const API: &str = "https://api.github.com/repos/DozdikD/EasyVoice2Text/releases/latest";

/// Channel sender installed by main(): check workers report newer-release
/// tags through it; a failed check logs inside the worker instead.
static UPDATE_TX: std::sync::Mutex<Option<mpsc::Sender<String>>> =
    std::sync::Mutex::new(None);

pub fn install_tx(tx: mpsc::Sender<String>) {
    *UPDATE_TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
}

/// Startup recovery: apply() renames the running exe to `.old` and only
/// THEN copies the new one over it. A crash (or power loss) between the
/// two leaves ONLY the `.old` on disk — the launcher would never find an
/// exe and the app would not start at all. Put the body back before
/// anything else runs. Copy, not rename: the backup stays in place for
/// the next update's own rollback logic.
pub fn restore_old_exe() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if exe.exists() {
        return;
    }
    let old_name = format!(
        "{}.old",
        exe.file_name().and_then(|n| n.to_str()).unwrap_or("EasyVoice2Text")
    );
    let old = exe.with_file_name(old_name);
    if old.exists() {
        let _ = std::fs::copy(&old, &exe);
    }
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
    /// Relaunching into the new build; the string is the tag of the
    /// release actually installed (fetch_zip re-fetches releases/latest,
    /// so it may differ from the tag the check reported).
    Restart(String),
    /// The pipeline failed; the string is the human-readable reason.
    Failed(String),
}

static STATUS_TX: std::sync::Mutex<Option<mpsc::Sender<Stage>>> =
    std::sync::Mutex::new(None);

pub fn install_status_tx(tx: mpsc::Sender<Stage>) {
    *STATUS_TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
}

pub fn send_stage(s: Stage) {
    if let Some(tx) = STATUS_TX.lock().unwrap_or_else(|e| e.into_inner()).clone() {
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
    // Both cases: a tag written "V1.2.0" must not fail the whole check.
    // A pre-release suffix ("1.6.0-rc1") rides on the last component:
    // strip it BEFORE parsing, or "0-rc1" fails to parse and reads as 0 —
    // an rc of the current version would then look OLDER than the release.
    let s = s.trim().split(['-', '+']).next().unwrap_or("");
    let mut p = s.trim_start_matches(['v', 'V']).split('.');
    let a = p.next()?.trim().parse().ok()?;
    // A one-component tag ("v1") reads as 1.0: like the two-component
    // case below, failing the whole check on it would pin the app to
    // the latest release forever.
    let b = p
        .next()
        .and_then(|x| x.trim().parse().ok())
        .unwrap_or(0);
    // A two-component tag ("v1.6") reads as .0: failing the whole check
    // on it would pin the app to the latest release forever.
    let c = p
        .next()
        .and_then(|x| x.trim().parse().ok())
        .unwrap_or(0);
    Some((a, b, c))
}

/// Value of the first `"key": "..."` string in the release JSON. Correct
/// without string tracking because JSON escapes inner quotes: an asset
/// name like `EasyVoice2Text-\"size\":v1.2.zip` never contains the raw
/// `"size":` substring, so a plain scan can't be shadowed by earlier
/// strings.
fn json_str(body: &str, key: &str) -> Option<String> {
    let bytes = body.as_bytes();
    let kb = key.as_bytes();
    let mut i = 0;
    while i + kb.len() <= bytes.len() {
        if bytes[i] == b'"' && body[i..].starts_with(key) {
            // The key literal (quotes + colon) just matched: read the
            // string value that follows it.
            let mut j = i + kb.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'"' {
                let mut k = j + 1;
                // Collect BYTES, not chars: `ch as char` per byte would
                // split every multi-byte UTF-8 value (a Cyrillic tag, a
                // url with non-ASCII) into Latin-1 mojibake. Unescape at
                // the byte level, decode once at the end.
                let mut out: Vec<u8> = Vec::new();
                let mut e = false;
                while k < bytes.len() {
                    let ch = bytes[k];
                    if e {
                        // Full JSON escapes: the old pass-through ate the
                        // backslash and kept the letter, so a `\n` in a
                        // value became a literal "n". Unknown escapes
                        // (\" \\ /) yield the character itself.
                        match ch {
                            b'n' => out.push(b'\n'),
                            b't' => out.push(b'\t'),
                            b'r' => out.push(b'\r'),
                            b'u' if k + 5 <= bytes.len() => {
                                let hex = std::str::from_utf8(&bytes[k + 1..k + 5])
                                    .ok()
                                    .and_then(|s| u32::from_str_radix(s, 16).ok());
                                let mut cp = hex.and_then(char::from_u32);
                                // Glue a surrogate PAIR (\uD83C\uDF89 = one
                                // emoji): a lone surrogate fails from_u32 and
                                // the fallback below would emit "uD83C" as
                                // literal text — visible in a tag or url.
                                if cp.is_none()
                                    && hex.is_some_and(|v| (0xD800..0xDC00).contains(&v))
                                    && k + 11 <= bytes.len()
                                    && bytes[k + 5] == b'\\'
                                    && bytes[k + 6] == b'u'
                                    && let Ok(s2) =
                                        std::str::from_utf8(&bytes[k + 7..k + 11])
                                    && let Ok(v2) = u32::from_str_radix(s2, 16)
                                    && (0xDC00..0xE000).contains(&v2)
                                {
                                    let joined = 0x10000
                                        + ((hex.unwrap() - 0xD800) << 10)
                                        + (v2 - 0xDC00);
                                    cp = char::from_u32(joined);
                                    if cp.is_some() {
                                        // Skip the second escape's head; the
                                        // shared k += 4 below finishes it.
                                        k += 6;
                                    }
                                }
                                if let Some(cp) = cp {
                                    let mut buf = [0u8; 4];
                                    out.extend(cp.encode_utf8(&mut buf).bytes());
                                    k += 4;
                                } else {
                                    out.push(b'u');
                                }
                            }
                            other => out.push(other),
                        }
                        e = false;
                    } else if ch == b'\\' {
                        e = true;
                    } else if ch == b'"' {
                        return Some(String::from_utf8_lossy(&out).into_owned());
                    } else {
                        out.push(ch);
                    }
                    k += 1;
                }
            }
            // Malformed value: keep scanning for another occurrence.
        }
        i += 1;
    }
    None
}

/// Value of the first `key` number in the (flat) release JSON.
fn json_num(body: &str, key: &str) -> Option<usize> {
    let i = body.find(key)? + key.len();
    let rest = body[i..].trim_start();
    // A number running to the END of the body (no closing brace) still
    // parses: unwrap_or(len) instead of failing the whole lookup.
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Startup-check outcome: a newer release tag, an already up-to-date
/// running build, or a failed check (network / parse). The up-to-date and
/// the failed cases must stay distinct: conflating them made every build
/// equal to the latest release report «update check failed».
pub enum Check {
    New(String),
    UpToDate,
    Failed,
}

/// `applied`: the release tag already installed by a previous run. A
/// rebuilt asset carrying the SAME tag must not re-trigger the update
/// loop: the relaunched build still reports the old CARGO_PKG_VERSION,
/// so a pure version comparison would find "New" forever.
pub fn check(applied: &str) -> Check {
    let Some(body) = curl(&["-sL", "--max-time", "15", API]) else {
        return Check::Failed;
    };
    let Some(tag) = json_str(&body, "\"tag_name\":") else {
        return Check::Failed;
    };
    let (Some(cur), Some(new)) = (ver(env!("CARGO_PKG_VERSION")), ver(&tag))
    else {
        return Check::Failed;
    };
    // Case-insensitive tag compare: a re-uploaded release can flip the
    // tag's case (v1.6.0 -> V1.6.0); ver() accepts both, and a
    // byte-compare would re-offer the same version on every periodic
    // check (and rewrite applied_tag with the new case, keeping the
    // loop alive whenever the case flips again).
    if new > cur && !tag.eq_ignore_ascii_case(applied) {
        Check::New(tag)
    } else {
        Check::UpToDate
    }
}

/// Run a check on a worker thread. A newer tag goes to the UI (toast +
/// green badge); a failed check logs the error itself, so the worker never
/// stays silent — the up-to-date case logs its own line for the same reason.
pub fn spawn_check(lang: String, applied: String) {
    let tx = UPDATE_TX.lock().unwrap_or_else(|e| e.into_inner()).clone();
    std::thread::spawn(move || {
        match check(&applied) {
            Check::New(tag) => {
                if let Some(tx) = tx {
                    let _ = tx.send(tag);
                }
            }
            Check::UpToDate => {
                // The up-to-date case gets its own log line so the check
                // result is always visible in the console (like the newer
                // tag via update_log and the failure via upd_check_err).
                let u = crate::i18n::ui(&lang);
                crate::app::log_line(u.upd_uptodate);
            }
            Check::Failed => {
                // A network hiccup at launch must not look like «no
                // updates»: say so in the log instead of staying silent.
                let u = crate::i18n::ui(&lang);
                crate::app::log_line(u.upd_check_err);
            }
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
            // Case-insensitive: a release uploaded as `App.ZIP` must match too.
            && u.to_ascii_lowercase().ends_with(".zip")
        {
            // The asset's "size" field sits BEFORE its download url in the
            // GitHub JSON, so search backwards from the url position — but
            // only within THIS asset object: a rfind over the whole prefix
            // would pick up the PREVIOUS asset's size when this one lacks
            // its own field (the previous asset's url is the last thing
            // before this object begins).
            let from = body[..off + i]
                .rfind("\"browser_download_url\"")
                .map(|k| k + "\"browser_download_url\"".len())
                .unwrap_or(0);
            let size = body[from..off + i]
                .rfind("\"size\":")
                .and_then(|k| json_num(&body[from + k..], "\"size\":"))
                .unwrap_or(0);
            return Some((u, size));
        }
        // Skip the key literal whole (quotes included) and search again
        // from just past its start — no magic byte count to drift.
        off += i + 1;
        rest = &rest[i + 1..];
    }
    None
}

/// Fetch the release API, pick the zip asset and download it into `dir`,
/// retrying while the asset list is empty or the response is not a zip:
/// a release re-upload can 404 a URL we already fetched. Returns the
/// asset size (the progress-bar total) and the release tag of the
/// downloaded asset (the API body may have moved to a newer release
/// between the check and this fetch — the caller persists THIS tag).
/// `fallback`: the tag the user clicked on, used when the body carries
/// no tag_name — an empty applied tag would re-offer the same release
/// on every launch.
fn fetch_zip(dir: &std::path::Path, fallback: &str) -> Result<(usize, String), String> {
    use std::io::Read;
    let zip = dir.join("update.zip");
    let mut last = String::from("no zip asset");
    // More attempts than strictly needed: right after an asset re-upload the
    // releases/latest endpoint can serve a cached body with zero assets for
    // a few seconds.
    for _attempt in 0..8 {
        // Re-create the directory every attempt: the per-pid sweep only
        // reaps DEAD pids' folders, so a live pid's dir normally survives
        // — this is cheap insurance against anything else (a cleanup
        // between attempts, a half-deleted crash leftover) that could
        // leave the path missing and fail every retry.
        let _ = std::fs::create_dir_all(dir);
        // A network hiccup on the API call itself must not end the whole
        // fetch: retry like the other failure modes below.
        let Some(body) = curl(&["-sL", "--max-time", "15", API]) else {
            last = "github api".into();
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        };
        let Some((url, size)) = zip_asset(&body) else {
            last = "no zip asset".into();
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        };
        // Download with progress: curl runs as a child while we poll the
        // file size against the asset total and report the stage to the UI.
        // Seed the bar with any bytes a resumed (-C -) attempt already has.
        let mut done0 = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0) as usize;
        // A replaced (SMALLER) asset makes the resumed partial bigger than
        // the new total: curl -C - would ask for a range past the end
        // (416), and every retry would burn on the same stale file — the
        // fetch would end in Err with a valid old zip sitting on disk.
        // Drop it and restart from zero; the clamped seed keeps the bar
        // honest until the first poll tick.
        if size > 0 && done0 > size {
            let _ = std::fs::remove_file(&zip);
            done0 = 0;
        }
        send_stage(Stage::Download(
            if size > 0 { done0.min(size) } else { done0 },
            size,
        ));
        // A spawn hiccup retries like the other failure modes below
        // instead of ending the whole fetch with a hard error. `-C -`
        // resumes a partial file from an earlier attempt: the per-attempt
        // --max-time cap then bounds each try without restarting a slow
        // (but steady) download from zero.
        let mut child = match cmd("curl.exe")
            .args(["-sL", "--max-time", "300", "-C", "-", "-o"])
            .arg(&zip)
            .arg(&url)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                last = e.to_string();
                std::thread::sleep(std::time::Duration::from_secs(2));
                continue;
            }
        };
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) => {}
                Err(e) => return Err(e.to_string()),
            }
            let done = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0) as usize;
            // Clamped: a replaced (bigger) asset makes `done` outrun the
            // stale total — the label would read "103 %" and the ETA go
            // negative. With size==0 (the API asset carried no size) the
            // clamp would pin the bar at (0, 0) for the whole download:
            // send the raw done instead — the widget treats total 0 as
            // "unknown" and shows the indeterminate label (no bar, no
            // numbers). The fetch itself still accepts the file (the
            // tar check below validates it on its own terms).
            let shown = if size > 0 { done.min(size) } else { done };
            send_stage(Stage::Download(shown, size));
            std::thread::sleep(std::time::Duration::from_millis(150));
        };
        // A failed or truncated download must retry: a short file still
        // starts with the PK magic, so the magic check alone is not enough.
        let got = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0) as usize;
        if !status.success() {
            last = format!("download failed ({got}/{size} bytes)");
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        }
        if size > 0 && got != size {
            // The asset can be replaced between the API call and the
            // download: curl then writes a DIFFERENT-sized file and the
            // stale `size` marks a perfectly valid download as broken.
            // Any archive that lists cleanly is accepted on its own terms
            // (the stale size is wrong, not the bytes) — in BOTH directions:
            // a smaller replacement would otherwise burn all eight retries.
            if tar_lists(&zip) {
                let tag = json_str(&body, "\"tag_name\":")
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| fallback.to_string());
                return Ok((got, tag));
            }
            last = format!("download failed ({got}/{size} bytes)");
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        }
        // A 404 body ("Not Found") is not a zip: the asset was replaced
        // between the API call and the download — retry with a fresh URL.
        let mut f = match std::fs::File::open(&zip) {
            Ok(f) => f,
            Err(e) => {
                last = e.to_string();
                std::thread::sleep(std::time::Duration::from_secs(2));
                continue;
            }
        };
        let mut head = [0u8; 2];
        let magic = f.read(&mut head).unwrap_or(0) == 2 && head == *b"PK";
        if magic {
            // Unknown expected size (the API response carried no `size`):
            // the length check above is off — validate the archive itself
            // so a truncated download still retries here instead of
            // failing later at unpack with the retry budget already spent.
            if size == 0 && !tar_lists(&zip) {
                last = "download failed (unverifiable size)".into();
                std::thread::sleep(std::time::Duration::from_secs(2));
                continue;
            }
            let tag = json_str(&body, "\"tag_name\":")
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| fallback.to_string());
            return Ok((size, tag));
        }
        // Garbage on disk: a 404 body (no `-f`, so curl wrote "Not
        // Found" and exited 0) that the next `-C -` attempt resumed
        // over to full size, or any other non-PK prefix. Drop it so
        // the retry really fetches a fresh URL from zero — without
        // this every remaining attempt resumes the same garbage and
        // fails the magic check until the retry budget is spent.
        let _ = std::fs::remove_file(&zip);
        last = "download failed".into();
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    Err(last)
}

/// True when `tar -tf` lists the archive without errors (bsdtar reads the
/// zip central directory — cheap even for the 40 MB release zip).
fn tar_lists(zip: &std::path::Path) -> bool {
    cmd("tar.exe")
        .args(["-tf"])
        .arg(zip)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Download the release zip, unpack it, swap the exe in place (the old one
/// is kept as *.old as a rollback copy) and refresh models. Relaunches the
/// new build through a delayed cmd start, so the single-instance mutex is
/// free by the time the child checks it. Blocks for the whole transfer —
/// the caller runs it on a worker thread.
pub fn apply(tag: &str, lang: &str) -> Result<(), String> {
    // Sweep the previous updates' trees first: each run leaves a
    // per-pid directory (zip + unpacked exe + models, ~80 MB) behind,
    // and a NEW process never revisits the old pid's directory — without
    // this sweep every update leaks its tree into %TEMP% forever. Only
    // DEAD pids' trees are removed: a live competitor (two sessions
    // sharing %TEMP%, the single-instance mutex is per-session) may be
    // mid-write with no open handle at this very moment, and a blind
    // remove_dir_all would delete its zip/exe under it — the unpack has
    // no retry left to recover. Unparseable names are leftovers of an
    // older naming scheme and go.
    if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("EasyVoice2Text-update-") else {
                continue;
            };
            match rest.parse::<u32>() {
                Ok(pid) if pid_alive(pid) => {}
                _ => {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
    }
    // A per-process temp dir: two overlapping updates (or two app
    // profiles) must not remove_dir_all each other's in-flight files.
    let dir = std::env::temp_dir()
        .join(format!("EasyVoice2Text-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let fetched_tag = fetch_zip(&dir, tag)?.1;
    let zip = dir.join("update.zip");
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
    // Append ".old" to the file NAME: with_extension would also eat an
    // exotic extension (a path like `app.final.exe` → `app.final.old`).
    let old_name = format!(
        "{}.old",
        exe.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("EasyVoice2Text")
    );
    let old = exe.with_file_name(old_name);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::copy(&new_exe, &exe) {
        // Broken swap: put the old exe back so the app is not left without
        // a body (the rename above already freed the original path). If the
        // rollback fails too, report both errors.
        return Err(match std::fs::rename(&old, &exe) {
            Ok(()) => format!("copy failed: {e}"),
            Err(e2) => format!("copy failed: {e}; rollback failed: {e2}"),
        });
    }
    // Models live next to the exe; refresh them from the archive too.
    let models = dir.join("models");
    if models.is_dir()
        && let Some(parent) = exe.parent()
    {
        let dst = parent.join("models");
        let _ = std::fs::create_dir_all(&dst);
        if let Ok(rd) = std::fs::read_dir(&models) {
            // A locked file (antivirus, preview) would leave the old models
            // in place; count the misses so the log can say so.
            let mut missed = 0usize;
            for e in rd.flatten() {
                let p = e.path();
                // Directories are not files to copy (the models tree is
                // flat today): counting a copy failure on them would
                // report phantom "missed" files.
                if p.is_file() && std::fs::copy(&p, dst.join(e.file_name())).is_err() {
                    missed += 1;
                }
            }
            if missed > 0 {
                let u = crate::i18n::ui(lang);
                crate::app::log_line(&crate::i18n::fill(u.upd_models_miss, &[&missed]));
            }
        }
    }
    // The swap succeeded: drop the rollback copy, it is not needed anymore.
    // The running process still holds its image, so the direct delete can
    // fail with a sharing violation; the delayed cmd line retries after the
    // restart, when no holder is left.
    let _ = std::fs::remove_file(&old);
    // Quit landed mid-update: the user asked the app to close, and the
    // relaunch bat would resurrect it seconds after the exit. Skip the
    // bat — the swap itself stands, so the next manual launch gets the
    // new build. (The .old copy stays for the next apply() to retry.)
    if crate::app::quitting() {
        return Ok(());
    }
    // The bat carries NO paths of its own: exe and old arrive through the
    // environment (Command::env passes values as native UTF-16), so the bat
    // body is pure ASCII and its file encoding never matters — cmd.exe
    // reads batch files as single-byte ANSI and does NOT honour a UTF-16
    // BOM (FF FE glues onto the first command and no 0D 0A pair survives:
    // the whole bat becomes one broken line). Inside the bat the %VAR%
    // expansion inserts the value literally: spaces, %, &, !, ( ) in the
    // paths all survive. The bat lives in the per-process update dir,
    // removed at the next apply().
    let bat = dir.join("relaunch.bat");
    std::fs::write(
        &bat,
        b"@ping -n 3 127.0.0.1 >NUL & start \"\" \"%EV2T_EXE%\" & del /q \"%EV2T_OLD%\" 2>NUL & ping -n 3 127.0.0.1 >NUL & del /q \"%EV2T_OLD%\" 2>NUL\r\n",
    )
    .map_err(|e| e.to_string())?;
    // raw_arg: cmd parses the bat path itself; Rust's usual quoting would
    // escape the inner quotes as \" and cmd would choke on them. The path
    // stays RAW — on a `cmd /C` line doubled percents do NOT collapse back
    // to singles, so escaping % here would break the lookup itself.
    let mut c = cmd("cmd");
    c.env("EV2T_EXE", &exe)
        .env("EV2T_OLD", &old)
        .raw_arg("/C")
        .raw_arg(format!("\"{}\"", bat.display()))
        .spawn()
        .map_err(|e| e.to_string())?;
    // Announce the restart only AFTER the cmd actually spawned: a spawn
    // failure returns Err, and the UI must not arm the restart-exit.
    // The tag travels WITH the stage: it is the release that was
    // actually downloaded, which the UI may no longer know by then
    // (a newer release landing mid-download replaces `update`).
    send_stage(Stage::Restart(fetched_tag));
    Ok(())
}
