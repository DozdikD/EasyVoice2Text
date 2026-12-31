//! Recording sounds (cpal output): synthesized start/stop blips, no assets.
//! A drain stream pulls from a shared queue; silence fills the gaps, so
//! playback never blocks the UI thread. The stream is REBUILDABLE: when the
//! output device dies (headset unplugged, driver glitch) the error callback
//! marks it dead and the next chime rebuilds it on a fresh default device —
//! the app never goes mute for good.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// Queue length cap in seconds of audio: a vanished or stalled output
/// device stops draining, and the queue must not grow without bound — the
/// oldest samples are dropped instead. The cap is TIME-based, not a fixed
/// sample count: at 96 kHz (or with two chimes back to back) a 48 000-sample
/// cap would slice the tail off a just-started chime.
const MAX_QUEUE_SECS: f32 = 1.0;

/// Fallback config while no device exists yet (a VM without audio): a real
/// device found later replaces it on the first rebuild.
const FALLBACK_SR: u32 = 48_000;
const FALLBACK_CH: u16 = 1;

/// Marimba-like pluck: fundamental plus weak harmonics under an exponential
/// decay, with a short attack so the note start does not click.
fn pluck(sr: u32, freq: f32, dur: f32, gain: f32) -> Vec<f32> {
    let n = (sr as f32 * dur) as usize;
    let w = 2.0 * std::f32::consts::PI * freq / sr as f32;
    let mut p1 = 0.0f32;
    let mut p2 = 0.0f32;
    let mut p3 = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / n as f32;
        p1 += w;
        p2 += 2.0 * w;
        p3 += 3.0 * w;
        // Fast attack, exponential decay: a soft "doink", not a beep.
        let env = (1.0 - (-t * 40.0).exp()) * (-t * 5.0).exp();
        let s = p1.sin() + 0.35 * p2.sin() + 0.12 * p3.sin();
        out.push(s * env * gain / 1.47);
    }
    out
}

pub struct Sfx {
    queue: Arc<Mutex<VecDeque<f32>>>,
    /// Set by the stream's error callback, cleared by a successful rebuild.
    /// While true every chime retries the build (cheap: only on chimes).
    dead: Arc<AtomicBool>,
    host: cpal::Host,
    /// The live drain stream; a dead one stays in place until the next
    /// rebuild replaces it (the error callback only sets `dead`).
    /// cpal streams are Send.
    stream: Mutex<Option<cpal::Stream>>,
    /// (sample rate, channels) of the last successful build — blips are
    /// synthesized against it; the fallback pair until a device appears.
    cfg: Mutex<(u32, u16)>,
}

impl Sfx {
    /// Build the sound engine. Never fails: with no device the app runs
    /// silent and every chime retries `default_output_device()`. Holds its
    /// own `default_host()` handle (a cheap Arc wrapper — same host the
    /// app uses for input).
    pub fn new() -> Sfx {
        let sfx = Sfx {
            queue: Arc::new(Mutex::new(VecDeque::new())),
            dead: Arc::new(AtomicBool::new(true)),
            host: cpal::default_host(),
            stream: Mutex::new(None),
            cfg: Mutex::new((FALLBACK_SR, FALLBACK_CH)),
        };
        // First build right away so a healthy device starts drained.
        sfx.rebuild();
        sfx
    }

    /// (Re)open the default output device and start a fresh drain stream.
    /// Clears `dead` on success. Candidate order: an F32 config (the WASAPI
    /// mix always offers one; the drain callback is typed &mut [f32] and a
    /// default-S16 device would silence the blips), then the device default.
    fn rebuild(&self) {
        let Some(device) = self.host.default_output_device() else {
            return;
        };
        let def = device.default_output_config().ok();
        let f32cfg = device
            .supported_output_configs()
            .ok()
            .and_then(|mut v| {
                v.find(|c| c.sample_format() == cpal::SampleFormat::F32)
                    .and_then(|range| {
                        let rate = def
                            .as_ref()
                            .map(|c| c.sample_rate())
                            .unwrap_or_else(|| range.max_sample_rate());
                        range
                            .try_with_sample_rate(rate)
                            .or_else(|| range.try_with_sample_rate(range.min_sample_rate()))
                    })
            })
            .map(|c| c.config());
        let mut candidates: Vec<cpal::StreamConfig> = Vec::new();
        if let Some(c) = f32cfg {
            candidates.push(c);
        }
        if let Some(c) = def.map(|c| c.config())
            && !candidates.contains(&c)
        {
            candidates.push(c);
        }
        let q = self.queue.clone();
        let mut built: Option<(cpal::Stream, cpal::StreamConfig)> = None;
        for cfg in candidates {
            let q = q.clone();
            // The error callback owns its clone (cpal callbacks are
            // 'static); the struct keeps the original.
            let dead_cb = self.dead.clone();
            let stream = device.build_output_stream(
                cfg,
                move |data: &mut [f32], _| {
                    // Poison-tolerant: the queue is plain audio data, a
                    // panicked producer must not kill the stream.
                    let mut q = q.lock().unwrap_or_else(|e| e.into_inner());
                    for s in data.iter_mut() {
                        *s = q.pop_front().unwrap_or(0.0);
                    }
                },
                Box::new(move |err| {
                    // eprintln goes nowhere under the windows subsystem,
                    // but the dead flag is what matters: it re-arms the
                    // lazy rebuild on the next chime.
                    eprintln!("sfx stream error: {err}");
                    dead_cb.store(true, Ordering::Relaxed);
                }),
                None,
            );
            match stream {
                Ok(s) => match s.play() {
                    Ok(()) => {
                        built = Some((s, cfg));
                        break;
                    }
                    Err(e) => eprintln!("sfx play failed: {e}"),
                },
                Err(e) => eprintln!("sfx build failed: {e}"),
            }
        }
        let Some((stream, cfg)) = built else {
            return;
        };
        *self.cfg.lock().unwrap_or_else(|e| e.into_inner()) = (cfg.sample_rate, cfg.channels);
        *self.stream.lock().unwrap_or_else(|e| e.into_inner()) = Some(stream);
        // Stale samples from the dead era must not ring late: drop them.
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.dead.store(false, Ordering::Relaxed);
    }

    /// Rising two-note chime (C6 → E6): recording started. The whole chime
    /// goes in as ONE push: three separate ones would let the drain consume
    /// the first note while the second is still being appended (FIFO keeps
    /// the order, but the queue cap could then trim across a half-written
    /// chime).
    pub fn start(&self) {
        // Rebuild BEFORE synthesizing: a device swap between the death and
        // this chime would otherwise bake the pluck at the STALE sample
        // rate and play it on a device with a different one (one chime
        // with a wrong pitch/duration). rebuild() clears the queue, so
        // the fresh blip pushed below survives.
        if self.dead.load(Ordering::Relaxed) {
            self.rebuild();
        }
        let (sr, _) = *self.cfg.lock().unwrap_or_else(|e| e.into_inner());
        let mut buf = pluck(sr, 1046.5, 0.10, 0.20);
        buf.extend(std::iter::repeat_n(0.0, (sr / 40) as usize));
        buf.extend(pluck(sr, 1318.5, 0.16, 0.24));
        self.push(&buf);
    }

    /// Falling two-note chime (E6 → C6): recording stopped.
    pub fn stop(&self) {
        // Same pre-rebuild as start(): synthesize against the LIVE config.
        if self.dead.load(Ordering::Relaxed) {
            self.rebuild();
        }
        let (sr, _) = *self.cfg.lock().unwrap_or_else(|e| e.into_inner());
        let mut buf = pluck(sr, 1318.5, 0.10, 0.20);
        buf.extend(std::iter::repeat_n(0.0, (sr / 40) as usize));
        buf.extend(pluck(sr, 1046.5, 0.18, 0.24));
        self.push(&buf);
    }

    /// Queue a mono tone, expanded to the device channel count.
    ///
    /// No dead-check/rebuild here: the only callers (start/stop) already
    /// rebuild against the live config before synthesizing — a second
    /// attempt here would re-enumerate the devices on every chime while
    /// the device stays absent (the pre-rebuild in start/stop is the
    /// single retry point per chime).
    fn push(&self, mono: &[f32]) {
        let (sr, ch) = *self.cfg.lock().unwrap_or_else(|e| e.into_inner());
        let ch = ch.max(1);
        // Poison-tolerant like the drain callback: the queue holds plain
        // audio data, so a panicked producer must not silence every later
        // blip with an unwrap panic of its own.
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        for &s in mono {
            for _ in 0..ch {
                q.push_back(s);
            }
        }
        let cap = (sr as f32 * ch as f32 * MAX_QUEUE_SECS) as usize;
        while q.len() > cap {
            q.pop_front();
        }
    }
}