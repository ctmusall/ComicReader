//! Ambient sound for the reading spot, synthesized live (no audio files): surf for the beach,
//! wind and birdsong for the meadow, wind through trees, rustling leaves and birds for the woods.

use super::ambient::Ambience;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// Playing output stream; dropping it stops the sound.
pub struct Player {
    _stream: cpal::Stream,
    scene: Arc<AtomicU8>,
}

fn code(a: Ambience) -> u8 {
    a as u8
}

impl Player {
    pub fn start(scene: Ambience) -> Result<Player, String> {
        let device = cpal::default_host().default_output_device().ok_or("no audio output device")?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        let shared = Arc::new(AtomicU8::new(code(scene)));
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&device, config.into(), shared.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&device, config.into(), shared.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&device, config.into(), shared.clone()),
            f => Err(format!("unsupported sample format {f}")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Player { _stream: stream, scene: shared })
    }

    pub fn set_scene(&self, scene: Ambience) {
        self.scene.store(code(scene), Ordering::Relaxed);
    }
}

fn build<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: cpal::StreamConfig, scene: Arc<AtomicU8>) -> Result<cpal::Stream, String> {
    let channels = config.channels as usize;
    let mut synth = Synth::new(config.sample_rate as f32);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let scene = scene.load(Ordering::Relaxed);
                for frame in data.chunks_mut(channels) {
                    let (l, r) = synth.next(scene);
                    for (c, out) in frame.iter_mut().enumerate() {
                        *out = T::from_sample(if c % 2 == 0 { l } else { r });
                    }
                }
            },
            |e| eprintln!("ambient sound: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

/// One-pole low-pass filter.
#[derive(Default)]
struct Lp(f32);

impl Lp {
    fn run(&mut self, x: f32, cutoff: f32, sr: f32) -> f32 {
        let a = 1.0 - (-TAU * cutoff / sr).exp();
        self.0 += a * (x - self.0);
        self.0
    }
}

/// A bird song in progress: a few quick chirps.
struct Song {
    start: f32,
    notes: u32,
    note_len: f32,
    gap: f32,
    pitch: f32,
    sweep: f32,
    pan: f32,
}

pub(crate) struct Synth {
    sr: f32,
    t: f32,
    rng: u32,
    lp: [Lp; 4],
    wave_start: f32,
    wave_len: f32,
    next_song: f32,
    song: Option<Song>,
    phase: f32,
}

impl Synth {
    pub(crate) fn new(sr: f32) -> Synth {
        Synth { sr, t: 0.0, rng: 0x1234_5678, lp: Default::default(), wave_start: 0.0, wave_len: 8.0, next_song: 2.0, song: None, phase: 0.0 }
    }

    fn rnd(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32
    }

    fn noise(&mut self) -> f32 {
        self.rnd() * 2.0 - 1.0
    }

    /// Next stereo sample for `scene` (an `Ambience` code).
    pub(crate) fn next(&mut self, scene: u8) -> (f32, f32) {
        self.t += 1.0 / self.sr;
        let (t, sr) = (self.t, self.sr);
        let fade_in = (t / 2.0).min(1.0);
        let n = self.noise();
        let (bed, birds_every) = match scene {
            s if s == Ambience::Beach as u8 => {
                // Waves: a swell, the crash (bright), then a long wash; a new wave every 6-11 s.
                if t - self.wave_start > self.wave_len {
                    self.wave_start = t;
                    self.wave_len = 6.0 + 5.0 * self.rnd();
                }
                let x = (t - self.wave_start) / self.wave_len;
                let env = if x < 0.3 { (x / 0.3).powi(2) } else { (-(x - 0.3) * 4.0).exp() };
                let surf = self.lp[0].run(n, 250.0 + 2200.0 * env, sr);
                let distant = self.lp[1].run(n, 180.0, sr);
                (surf * (0.15 + 0.6 * env) + distant * 0.5, None)
            }
            s if s == Ambience::Meadow as u8 || s == Ambience::Woods as u8 => {
                let woods = s == Ambience::Woods as u8;
                // Wind follows the same gusts that sway the leaves on screen.
                let gust = (super::ambient::wind(t) / 1.6 * 0.5 + 0.5).clamp(0.0, 1.0);
                let low = self.lp[0].run(n, 200.0 + 500.0 * gust, sr);
                let wind = self.lp[1].run(low, 400.0 + 600.0 * gust, sr) * (0.6 + 1.6 * gust);
                // Leaves rustling: the bright part of the noise, in gusts and fast flutters.
                let flutter = 0.5 + 0.5 * (t * 13.0).sin() * (t * 7.3).sin();
                let rustle = (n - self.lp[2].run(n, 1500.0, sr)) * gust * gust * flutter * if woods { 0.10 } else { 0.04 };
                (wind * if woods { 0.8 } else { 0.55 } + rustle, Some(if woods { (1.5, 5.0) } else { (3.0, 8.0) }))
            }
            _ => (0.0, None),
        };
        let (mut l, mut r) = (bed, bed);
        if let Some((min, spread)) = birds_every {
            let (bl, br) = self.bird(min, spread);
            l += bl;
            r += br;
        }
        (l * 0.4 * fade_in, r * 0.4 * fade_in)
    }

    /// Birdsong: every `min`..`min + spread` seconds a few quick chirps, each a short pitch sweep.
    fn bird(&mut self, min: f32, spread: f32) -> (f32, f32) {
        let t = self.t;
        if self.song.is_none() && t >= self.next_song {
            self.song = Some(Song {
                start: t,
                notes: 2 + (self.rnd() * 5.0) as u32,
                note_len: 0.05 + 0.1 * self.rnd(),
                gap: 0.04 + 0.08 * self.rnd(),
                pitch: 2200.0 + 2600.0 * self.rnd(),
                sweep: (self.rnd() - 0.4) * 2500.0,
                pan: self.rnd(),
            });
            self.next_song = t + min + spread * self.rnd();
        }
        let Some(s) = &self.song else { return (0.0, 0.0) };
        let (pitch, sweep, pan) = (s.pitch, s.sweep, s.pan);
        let period = s.note_len + s.gap;
        let since = t - s.start;
        if since > period * s.notes as f32 {
            self.song = None;
            return (0.0, 0.0);
        }
        let x = (since % period) / s.note_len;
        if x > 1.0 {
            return (0.0, 0.0);
        }
        let freq = pitch + sweep * x;
        self.phase = (self.phase + freq / self.sr) % 1.0;
        let v = (self.phase * TAU).sin() * (x * std::f32::consts::PI).sin().powi(2) * 0.12;
        (v * (1.0 - pan), v * pan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every scene makes sound within range, birds sing in the meadow, and Off is silent.
    #[test]
    fn scenes_sound_and_stay_in_range() {
        for scene in [Ambience::Beach, Ambience::Meadow, Ambience::Woods, Ambience::Off] {
            let mut s = Synth::new(8000.0);
            let samples: Vec<(f32, f32)> = (0..8000 * 20).map(|_| s.next(scene as u8)).collect();
            let peak = samples.iter().map(|&(l, r)| l.abs().max(r.abs())).fold(0.0, f32::max);
            assert!(peak <= 1.0, "{scene:?} clips: {peak}");
            if scene == Ambience::Off {
                assert_eq!(peak, 0.0);
            } else {
                assert!(peak > 0.05, "{scene:?} is audible: {peak}");
            }
        }
        let mut s = Synth::new(8000.0);
        (0..8000 * 20).for_each(|_| {
            s.next(Ambience::Meadow as u8);
        });
        assert!(s.next_song > 2.0, "a bird sang");
    }
}
