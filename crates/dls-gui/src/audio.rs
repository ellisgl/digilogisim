//! Sound from the circuit's speakers, played on the default output device
//! (Web Audio in the browser).
//!
//! Each frame the editor renders the speakers' samples for the simulated
//! time that passed and queues them here; the device's callback takes them
//! from the queue, or plays silence when it runs dry (a simulation slower
//! than real time has gaps, but the right pitch).

#[cfg(not(target_arch = "wasm32"))]
use std::collections::VecDeque;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};

/// The most sound queued, in seconds; more means the simulation ran ahead
/// of the speakers, and some is dropped.
const MAX_QUEUED: f32 = 0.2;

#[cfg(not(target_arch = "wasm32"))]
pub struct AudioOut {
    _stream: cpal::Stream,
    queue: Arc<Mutex<VecDeque<f32>>>,
    rate: u32,
}

#[cfg(not(target_arch = "wasm32"))]
impl AudioOut {
    /// Opens the default output device.
    pub fn open() -> Result<AudioOut, String> {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let device = cpal::default_host().default_output_device().ok_or("no sound output device")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let config = supported.config();
        let channels = config.channels as usize;
        let queue: Arc<Mutex<VecDeque<f32>>> = Arc::default();
        let source = Arc::clone(&queue);
        let error = |e: cpal::Error| eprintln!("sound output: {e}");
        macro_rules! stream {
            ($t:ty, $convert:expr) => {
                device.build_output_stream::<$t, _, _>(
                    config.clone(),
                    move |out: &mut [$t], _| {
                        let mut q = source.lock().unwrap_or_else(|e| e.into_inner());
                        for frame in out.chunks_mut(channels) {
                            let s: f32 = q.pop_front().unwrap_or(0.0);
                            frame.fill($convert(s));
                        }
                    },
                    error,
                    None,
                )
            };
        }
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => stream!(f32, |s: f32| s),
            cpal::SampleFormat::I16 => stream!(i16, |s: f32| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16),
            cpal::SampleFormat::U16 => {
                stream!(u16, |s: f32| ((s.clamp(-1.0, 1.0) + 1.0) * 0.5 * u16::MAX as f32) as u16)
            }
            other => return Err(format!("unsupported sample format {other:?}")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(AudioOut { _stream: stream, queue, rate: config.sample_rate })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Queues mono samples.
    pub fn push(&self, samples: &[f32]) {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.extend(samples);
        let max = (self.rate as f32 * MAX_QUEUED) as usize;
        if q.len() > max {
            let extra = q.len() - max;
            q.drain(..extra);
        }
    }
}

/// In the browser, each frame's samples play as a Web Audio buffer,
/// scheduled to start as the one before ends.
#[cfg(target_arch = "wasm32")]
pub struct AudioOut {
    context: web_sys::AudioContext,
    /// When the sound queued so far ends, on the context's clock (seconds).
    end: std::cell::Cell<f64>,
}

/// How far ahead of the context's clock sound starts after a gap, in
/// seconds: time for the next frame to queue more before this runs out.
#[cfg(target_arch = "wasm32")]
const LATENCY: f64 = 0.05;

#[cfg(target_arch = "wasm32")]
impl AudioOut {
    /// Makes an audio context. A page may only start sound once the user
    /// has done something; the editor opens this when Run is pressed.
    pub fn open() -> Result<AudioOut, String> {
        let context = web_sys::AudioContext::new().map_err(|e| format!("{e:?}"))?;
        let _ = context.resume();
        Ok(AudioOut { context, end: std::cell::Cell::new(0.0) })
    }

    pub fn rate(&self) -> u32 {
        self.context.sample_rate() as u32
    }

    /// Queues mono samples. Sound past [`MAX_QUEUED`] ahead (the simulation
    /// ran ahead of the speakers) is dropped.
    pub fn push(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let now = self.context.current_time();
        let start = self.end.get().max(now + LATENCY);
        if start - now > MAX_QUEUED as f64 {
            return;
        }
        let rate = self.context.sample_rate();
        let Ok(buffer) = self.context.create_buffer(1, samples.len() as u32, rate) else { return };
        let Ok(source) = self.context.create_buffer_source() else { return };
        source.set_buffer(Some(&buffer));
        let queued = buffer.copy_to_channel(samples, 0).is_ok()
            && source.connect_with_audio_node(&self.context.destination()).is_ok()
            && source.start_with_when(start).is_ok();
        if queued {
            self.end.set(start + samples.len() as f64 / rate as f64);
        }
    }
}

/// Adds `b` into `a`, sample by sample.
pub fn mix(a: &mut Vec<f32>, b: &[f32]) {
    if a.len() < b.len() {
        a.resize(b.len(), 0.0);
    }
    for (x, y) in a.iter_mut().zip(b) {
        *x += y;
    }
}
