//! Recording sounds (cpal output): synthesized start/stop blips, no assets.
//! One output stream stays open for the app lifetime and drains a shared
//! queue; silence fills the gaps, so playback never blocks the UI thread.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// Hard cap on queued samples: a vanished or stalled output device stops
/// draining, and the queue must not grow without bound — the oldest
/// samples are dropped instead (≈0.5 s of stereo audio at 48 kHz).
const MAX_QUEUE: usize = 48_000;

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
    sr: u32,
    ch: u16,
    _stream: cpal::Stream,
}

impl Sfx {
    /// Open the default output device and start the drain stream. None when
    /// no device exists: the app then runs silent instead of failing.
    pub fn new(host: &cpal::Host) -> Option<Sfx> {
        let device = host.default_output_device()?;
        let cfg = device.default_output_config().ok()?.config();
        let queue: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
        let q = queue.clone();
        let stream = device
            .build_output_stream(
                cfg,
                move |data: &mut [f32], _| {
                    // Poison-tolerant: the queue is plain audio data, a
                    // panicked producer must not kill the stream.
                    let mut q = q.lock().unwrap_or_else(|e| e.into_inner());
                    for s in data.iter_mut() {
                        *s = q.pop_front().unwrap_or(0.0);
                    }
                },
                Box::new(|err| eprintln!("sfx stream error: {err}")),
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some(Sfx {
            queue,
            sr: cfg.sample_rate,
            ch: cfg.channels,
            _stream: stream,
        })
    }

    /// Rising two-note chime (C6 → E6): recording started.
    pub fn start(&self) {
        self.push(&pluck(self.sr, 1046.5, 0.10, 0.20));
        self.push(&vec![0.0; (self.sr / 40) as usize]);
        self.push(&pluck(self.sr, 1318.5, 0.16, 0.24));
    }

    /// Falling two-note chime (E6 → C6): recording stopped.
    pub fn stop(&self) {
        self.push(&pluck(self.sr, 1318.5, 0.10, 0.20));
        self.push(&vec![0.0; (self.sr / 40) as usize]);
        self.push(&pluck(self.sr, 1046.5, 0.18, 0.24));
    }

    /// Queue a mono tone, expanded to the device channel count.
    fn push(&self, mono: &[f32]) {
        // Poison-tolerant like the drain callback: the queue holds plain
        // audio data, so a panicked producer must not silence every later
        // blip with an unwrap panic of its own.
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        for &s in mono {
            for _ in 0..self.ch {
                q.push_back(s);
            }
        }
        while q.len() > MAX_QUEUE {
            q.pop_front();
        }
    }
}