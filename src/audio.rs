//! Microphone capture (cpal): device enumeration and the input stream.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::app::{app, log_line};

/// Names of all input devices (for the settings menu).
pub fn mic_list() -> Vec<String> {
    app()
        .host
        .input_devices()
        .map(|it| {
            it.filter_map(|d| d.description().ok())
                .map(|desc| desc.name().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// 1 s TTL cache of `mic_list`: the settings menu rebuilds the mic combo
/// every frame while open (switch animations, hover repaints), and the cpal
/// enumeration is the expensive part — worst on Bluetooth headsets. Device
/// changes are rare; a second of staleness is invisible. The scan runs
/// OUTSIDE the lock (same pattern as asr::packs): a second caller would
/// otherwise block on the whole enumeration, and a lost race just means
/// one redundant scan (last-wins, identical result).
pub fn mic_list_cached() -> Vec<String> {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<String>)>> =
        std::sync::Mutex::new(None);
    if let Some((t, v)) = CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        && t.elapsed() < std::time::Duration::from_secs(1)
    {
        return v.clone();
    }
    let v = mic_list();
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((std::time::Instant::now(), v.clone()));
    v
}

/// Set by the stream's error callback when the failure is worth a reopen:
/// the device disappeared (`DeviceNotAvailable` — the WASAPI run thread
/// breaks), the default device moved (`StreamInvalidated`), or the device is
/// briefly busy (`DeviceBusy` — a retry may succeed). Cosmetic errors
/// (Xrun, RealtimeDenied) leave the flag alone: the stream keeps running.
static STREAM_ERR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Epoch millis of the last error-driven reopen. A permanently dead device
/// re-fires the error callback every period and every reopen walks the whole
/// candidate list, so the retry is rate-limited to once a second.
static LAST_REOPEN_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// True once the degraded-start `mic_none` line has been logged: the retry
/// loop re-enters open_mic every second while no mic exists, and only the
/// first failure should reach the console (see the degraded branch below).
static MIC_NONE_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True when a rate-limited reopen may fire: at most once per second
/// (see LAST_REOPEN_MS). Consumes the slot. logic() uses this both for
/// the stream-error flag and for the no-stream (degraded-start) retry.
pub fn reopen_due() -> bool {
    let now = std::time::UNIX_EPOCH
        .elapsed()
        .map(|t| t.as_millis() as u64)
        .unwrap_or(0);
    let last = LAST_REOPEN_MS.load(std::sync::atomic::Ordering::Relaxed);
    if now.saturating_sub(last) < 1000 {
        return false;
    }
    LAST_REOPEN_MS.store(now, std::sync::atomic::Ordering::Relaxed);
    true
}

/// Consume the stream-error flag under the 1 s rate limit. The UI thread
/// polls this in logic() and calls [`open_mic`] when it returns true.
pub fn take_stream_err() -> bool {
    if !STREAM_ERR.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    if !reopen_due() {
        // Rate-limited: keep the flag set so the event still triggers a
        // reopen on a later frame — only a ONE-SHOT error
        // (StreamInvalidated on a default-device move) would otherwise
        // be lost and leave the stream dead until the user pokes the
        // menu.
        return false;
    }
    STREAM_ERR.store(false, std::sync::atomic::Ordering::Relaxed);
    true
}

/// Convert a captured chunk to 16 kHz mono (what tinyasr expects): average
/// the channels down, then linearly resample. The sub-sample tail that the
/// next output sample would need is kept in `tail` and prepended to the next
/// chunk, so chunk boundaries do not distort the signal.
fn to_16k_mono(data: &[f32], src: u32, ch: u16, tail: &mut (Vec<f32>, f64)) -> Vec<f32> {
    if src == 16_000 && ch == 1 {
        // 1:1 — no resampling: flush the carried tail together with the
        // chunk. The old guard required an EMPTY tail, so every chunk
        // after the first paid a resampler round-trip and one sample of
        // latency for nothing (the tail could never drain). The phase
        // stays 0 at ratio 1.0, so nothing is lost.
        let mut out = std::mem::take(&mut tail.0);
        out.extend_from_slice(data);
        return out;
    }
    // Downmix to mono.
    let mono: Vec<f32> = if ch <= 1 {
        data.to_vec()
    } else {
        // max(1): chunks(0) panics; a zero-channel device config would
        // otherwise take the whole downmix path with it.
        data.chunks(ch.max(1) as usize)
            .map(|f| f.iter().sum::<f32>() / f.len() as f32)
            .collect()
    };
    let mut buf = std::mem::take(&mut tail.0);
    buf.extend_from_slice(&mono);
    let ratio = src as f64 / 16_000.0;
    // ceil(): a source rate BELOW 16 kHz (e.g. an 8 kHz fallback config)
    // makes `ratio as usize` zero — integer division would then panic.
    let mut out: Vec<f32> = Vec::with_capacity((buf.len() as f64 / ratio).ceil() as usize + 1);
    // Resume at the previous chunk's fractional phase: resetting to 0
    // threw away up to one source sample of alignment per chunk boundary
    // (phase jitter at non-integer ratios, e.g. 44.1 kHz → 16 kHz).
    let mut pos = tail.1;
    while (pos as usize) + 1 < buf.len() {
        let i = pos as usize;
        let f = (pos - i as f64) as f32;
        out.push(buf[i] * (1.0 - f) + buf[i + 1] * f);
        pos += ratio;
    }
    // Keep both the unconsumed samples and the fractional remainder.
    tail.0 = buf[(pos as usize).min(buf.len())..].to_vec();
    tail.1 = pos - pos.floor();
    out
}

/// (Re)open the input stream on the configured device. Candidate order: the
/// device saved in settings, the system default, then everything else. Some
/// endpoints (e.g. a disconnected BT headset) still enumerate but fail to
/// initialize, so try each candidate in turn. Within a device: the preferred
/// 16 kHz mono config first, then the device default (some endpoints refuse a
/// fixed rate) — a foreign rate is resampled on the fly.
pub fn open_mic() {
    let t_all = std::time::Instant::now();
    let a = app();
    let u = crate::i18n::ui(&a.settings.lang);
    let want = a.settings.mic.clone();
    let all: Vec<cpal::Device> = a
        .host
        .input_devices()
        .map(|it| it.collect())
        .unwrap_or_default();
    eprintln!("enum devices: {:?}", t_all.elapsed());
    let t_def = std::time::Instant::now();
    let mut candidates: Vec<cpal::Device> = Vec::new();
    if let Some(w) = &want {
        for d in &all {
            if d.description().map(|x| x.name() == w.as_str()).unwrap_or(false)
                && !candidates.contains(d)
            {
                candidates.push(d.clone());
            }
        }
    }
    if let Some(d) = a
        .host
        .default_input_device()
        .filter(|d| !candidates.contains(d))
    {
        candidates.push(d);
    }
    for d in all {
        if !candidates.contains(&d) {
            candidates.push(d);
        }
    }
    eprintln!("candidates: {:?} (default {})", t_def.elapsed(), candidates.len());
    let mut last_err = String::new();
    // True once a failed play put the previous stream back: the degraded
    // branch below must NOT clear it then — the old stream may still be
    // alive and feeding audio (a DeviceBusy-era reopen), and dropping it
    // would cut the sound for the whole retry window plus log a spurious
    // mic_none.
    let mut restored = false;
    for device in candidates {
        let name = device
            .description()
            .map(|x| x.name().to_string())
            .unwrap_or_else(|_| "?".to_string());
        // Preferred config, then the device default as a fallback.
        let preferred = cpal::StreamConfig {
            channels: 1,
            sample_rate: 16_000,
            buffer_size: cpal::BufferSize::Default,
        };
        let fallback = device
            .default_input_config()
            .ok()
            .map(|c| c.config())
            .filter(|c| *c != preferred);
        eprintln!("default cfg: {:?} ({:?})", t_def.elapsed(), fallback.map(|c| c.sample_rate));
        let mut opened: Option<(cpal::Stream, u32)> = None;
        for cfg in [preferred].into_iter().chain(fallback) {
            let tx = a.audio_tx.clone();
            let rate = cfg.sample_rate;
            let ch = cfg.channels;
            let tail = std::cell::RefCell::new((Vec::new(), 0.0f64));
            let first = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let f2 = first.clone();
            let t0 = std::time::Instant::now();
            let r = device.build_input_stream(
                cfg,
                move |data: &[f32], _| {
                    if !f2.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        eprintln!("first chunk: {:?}", t0.elapsed());
                    }
                    let chunk = to_16k_mono(data, rate, ch, &mut tail.borrow_mut());
                    let _ = tx.send(chunk);
                },
                Box::new(|err: cpal::Error| {
                    eprintln!("audio stream error: {err}");
                    // Reopen-worthy failures only (see STREAM_ERR): a
                    // dead device or a moved default must recover without
                    // a restart; Xrun/RealtimeDenied are cosmetic.
                    let reopen = matches!(
                        err.kind(),
                        cpal::ErrorKind::DeviceNotAvailable
                            | cpal::ErrorKind::StreamInvalidated
                            | cpal::ErrorKind::DeviceBusy
                    );
                    if reopen {
                        STREAM_ERR.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }),
                None,
            );
            eprintln!("build {name} @{}Hz: {:?} {:?}", rate, t0.elapsed(), r.is_ok());
            match r {
                Ok(stream) => {
                    opened = Some((stream, rate));
                    break;
                }
                Err(e) => last_err = format!("{name}: {e}"),
            }
        }
        if let Some((stream, rate)) = opened {
            let t2 = std::time::Instant::now();
            // Drop the old stream BEFORE starting the new one: both
            // callbacks feed the same channel, and playing them for a
            // moment side by side doubled (merged) the audio tail
            // around a device switch. On a failed play the old stream
            // goes back.
            let prev = a.stream.take();
            match stream.play() {
                Ok(()) => {
                    eprintln!("play: {:?}", t2.elapsed());
                    let t3 = std::time::Instant::now();
                    a.stream = Some(stream);
                    drop(prev);
                    eprintln!(
                        "drop old: {:?} (total {:?})",
                        t3.elapsed(),
                        t_all.elapsed()
                    );
                    MIC_NONE_LOGGED.store(false, std::sync::atomic::Ordering::Relaxed);
                    log_line(&crate::i18n::fill(u.mic_open, &[&name, &rate]));
                    return;
                }
                Err(e) => {
                    a.stream = prev;
                    // Remember the old stream survived: the degraded
                    // branch must not clear it (see below).
                    restored = a.stream.is_some();
                    last_err = format!("{name}: play failed: {e}");
                }
            }
        }
    }
    // Degraded start: no usable mic — log and run silent instead of dying.
    // The 1 s no-stream retry (logic) re-enters this path forever while
    // the mic stays absent, so the line is logged on the ok→fail transition
    // only: otherwise the console history fills with identical mic_none
    // rows and the startup lines get evicted.
    // Clear the stale stream too: when EVERY candidate failed build or
    // play, the old one is dead (device gone) or bound to the device that
    // just failed — keeping it as Some would leave logic()'s no_stream
    // retry gate dark forever (a one-shot StreamInvalidated is already
    // spent) and the audio silent until the next event. None re-arms the
    // 1 s retry loop; the next pass re-walks the candidate list.
    // Exception: a play-fail put the old stream back (restored) — it may
    // still be alive and feeding audio (a DeviceBusy-era reopen), so
    // dropping it would cut the sound for the whole retry window.
    if !restored {
        a.stream = None;
    }
    // The log line runs on BOTH paths, on the ok→fail transition only:
    // with a restored stream the requested device still failed, and an
    // explicit menu pick would otherwise look applied (settings.mic and
    // the combo show the new name) while the audio keeps running on the
    // old device — nothing else surfaces that, the no-stream retry gate
    // being dark because a stream exists.
    if !MIC_NONE_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log_line(&crate::i18n::fill(u.mic_none, &[&last_err]));
    }
}