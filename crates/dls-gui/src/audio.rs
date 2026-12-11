//! Sound from the circuit's speakers, played on the default output device.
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
/// of the speakers, and the oldest is dropped.
#[cfg(not(target_arch = "wasm32"))]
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

/// No sound in the browser build yet.
#[cfg(target_arch = "wasm32")]
pub struct AudioOut;

#[cfg(target_arch = "wasm32")]
impl AudioOut {
    pub fn open() -> Result<AudioOut, String> {
        Err("sound is not available in the browser yet".into())
    }
    pub fn rate(&self) -> u32 {
        48_000
    }
    pub fn push(&self, _samples: &[f32]) {}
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
