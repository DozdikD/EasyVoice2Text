//! tinyasr integration: model loading, word/text helpers, self-test.

use std::path::PathBuf;

use tinyasr::{Event, Models, Session, Word};

pub const LANG: &str = "ru";

/// Decode languages offered in the menu: (model code, display name). The
/// bundled model also carries "uk", but it is not offered on purpose.
pub const DECODE_LANGS: [(&str, &str); 2] = [("en", "English"), ("ru", "Русский")];

/// Find models/ by walking up the parent directories from the executable
/// (works when launched from target/release or the project root), then fall
/// back to ./models relative to the current directory.
fn models_dir() -> PathBuf {
    const MARKER: &str = "en-ru-uk.tzf";
    let mut dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()));
    while let Some(d) = dir {
        let m = d.join("models");
        if m.join(MARKER).exists() {
            return m;
        }
        dir = d.parent().map(|p| p.to_path_buf());
    }
    PathBuf::from("models")
}

/// Load the ASR + VAD models (and the punctuation model when present).
pub fn load_models() -> Models {
    let dir = models_dir();
    let asr = dir.join("en-ru-uk.tzf");
    let vad = dir.join("silero_vad.onnx");
    let para = dir.join("tinypar.tpar");

    println!("Loading models from {} ...", dir.display());
    let mut models = Models::load_file(&asr, &vad)
        .unwrap_or_else(|e| panic!("failed to load models: {e}"));
    if para.exists() {
        models.set_para_file(Some(&para)).ok();
    }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    models.set_threads(threads);
    println!("Loaded. Languages: {:?} (threads: {threads})", models.langs());
    models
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
    let mut s = Session::new(models, LANG, Default::default())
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