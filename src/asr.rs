//! tinyasr integration: model packs, word/text helpers, self-test.
//!
//! A pack is one `.tzf` file whose stem lists its language codes joined by
//! `-` (tinyasr naming: `en-ru-uk.tzf`). The menu's language list is derived
//! from the packs found in the models folder — nothing is hardcoded here.

use std::path::PathBuf;
use std::sync::Mutex;

use tinyasr::{Event, Models, Session, Word};

/// Default pack: always sorted first in the menu list.
const DEFAULT_PACK: &str = "en-ru-uk";

/// Cached scan of models/ (set on first use, dropped by `refresh_packs`).
static PACK_CACHE: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);
/// Cached language codes across all packs (same lifecycle).
static LANG_CACHE: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// Find models/ by walking up the parent directories from the executable
/// (works when launched from target/release or the project root), then fall
/// back to ./models relative to the current directory.
fn models_dir() -> PathBuf {
    let mut dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()));
    while let Some(d) = dir {
        let m = d.join("models");
        if has_tzf(&m) {
            return m;
        }
        dir = d.parent().map(|p| p.to_path_buf());
    }
    PathBuf::from("models")
}

/// True when the folder holds at least one model pack.
fn has_tzf(m: &std::path::Path) -> bool {
    std::fs::read_dir(m)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("tzf")))
        })
        .unwrap_or(false)
}

/// Forget the cached scans so the next access re-reads models/ (called when
/// the menu opens, so a pack dropped while the app runs shows up).
pub fn refresh_packs() {
    *PACK_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *LANG_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// All model packs in the models folder, cached after the first scan. The
/// bundled default (`en-ru-uk`) comes first, the rest is alphabetical; codes
/// within a pack follow the file stem order.
fn packs() -> Vec<PathBuf> {
    {
        let g = PACK_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = g.as_ref() {
            return v.clone();
        }
    }
    // Scan OUTSIDE the lock: models_dir() walks up the directory tree and
    // read_dir() touches the disk — holding the lock across both would
    // stall refresh_packs() (called on every menu open) behind the I/O.
    // A concurrent second scan just redoes the work; the cache write is
    // last-wins. A scan straddling a refresh_packs reset can briefly
    // cache the PRE-reset list — the next menu open's refresh_packs
    // clears it again, so the staleness self-heals.
    let dir = models_dir();
    let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("tzf")))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_cached_key(|p| {
        let k = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        (k != DEFAULT_PACK, k)
    });
    *PACK_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(v.clone());
    v
}

/// Language codes of one pack: its stem split on `-`.
pub fn pack_langs(p: &std::path::Path) -> Vec<String> {
    p.file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default()
        .split('-')
        .filter(|c| !c.is_empty())
        .map(str::to_string)
        .collect()
}

/// The pack carrying `code`, if any.
pub fn pack_for(code: &str) -> Option<PathBuf> {
    packs()
        .into_iter()
        .find(|p| pack_langs(p).iter().any(|c| c == code))
}

/// Every language code across all packs, deduplicated (the first pack's
/// languages come first), in menu order. Cached like `packs()`. The pack
/// scan is taken BEFORE the cache lock so no two cache mutexes are ever
/// held at the same time (refresh_packs drops them in the opposite order).
pub fn all_lang_codes() -> Vec<String> {
    let ps = packs();
    let mut g = LANG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let mut out: Vec<String> = Vec::new();
        for p in &ps {
            for c in pack_langs(p) {
                if !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        *g = Some(out);
    }
    g.clone().unwrap_or_default()
}

/// Load one pack with the shared VAD / punctuation models and threads.
pub fn load_pack(asr: &std::path::Path, threads: usize) -> Result<Models, &'static str> {
    let dir = models_dir();
    let vad = dir.join("silero_vad.onnx");
    let para = dir.join("tinypar.tpar");
    let mut models = Models::load_file(asr, &vad)?;
    if para.exists()
        && let Err(e) = models.set_para_file(Some(&para))
    {
        // A broken .tpar must not pass silently: punctuation just stops
        // working, and the log is the only place that can say so.
        crate::app::log_line(&format!("punctuation model: {e}"));
    }
    models.set_threads(threads);
    Ok(models)
}

/// Worker-thread count shared by the model loads and the startup log.
pub fn threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

/// Load the model for the user's language: the pack carrying it, or the
/// first pack when the language is unknown. Err carries the reason for the
/// startup dialog (no packs at all, or a broken models/ content).
pub fn load_models(lang: &str) -> Result<Models, String> {
    let ps = packs();
    let pick = ps
        .iter()
        .find(|p| pack_langs(p).iter().any(|c| c == lang))
        .or_else(|| ps.first())
        .cloned()
        .ok_or_else(|| "no model packs (*.tzf) in models/".to_string())?;
    let threads = threads();
    println!("Loading models from {} ...", models_dir().display());
    let models = load_pack(&pick, threads).map_err(|e| e.to_string())?;
    println!("Loaded {} . Languages: {:?} (threads: {threads})", pick.display(), models.langs());
    Ok(models)
}

/// Join words into text honoring the `join` flag (no space before the word).
pub fn words_to_text(ws: &[Word]) -> String {
    let mut out = String::new();
    for w in ws {
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out
}

/// Exercise the session pipeline (new -> push -> finish) with synthetic audio.
/// Not speech, but confirms the tinyasr integration runs and emits events.
pub fn selftest(models: &Models) {
    println!("Self-test: session + 2 s of synthetic 440 Hz audio ...");
    let code = models.langs().first().copied().unwrap_or("en");
    let mut s = Session::new(models, code, Default::default())
        .unwrap_or_else(|e| panic!("session: {e}"));
    let sr = 16_000usize;
    let n = 2 * sr;
    let audio: Vec<f32> = (0..n)
        .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / sr as f32).sin() * 0.3)
        .collect();
    let evs = s.push(&audio);
    println!("  push events: {}", evs.len());
    let evs = s.finish();
    println!("  finish events: {}", evs.len());
    for ev in &evs {
        match ev {
            Event::Commit(ws) => println!("  Commit: {:?}", words_to_text(ws)),
            Event::Replace(ws) => println!("  Replace: {:?}", words_to_text(ws)),
            Event::Partial { open, tail } => {
                println!(
                    "  Partial: open={:?} tail={:?}",
                    words_to_text(open),
                    words_to_text(tail)
                )
            }
            Event::Eou { at, p } => println!("  Eou: at={at} p={p}"),
        }
    }
    println!("Self-test OK.");
}