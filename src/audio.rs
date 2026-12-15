//! The sound of a call: everyone's voices mixed into the speakers, and the microphone. Inside,
//! sound is mono at 48 kHz (what Opus and the call use); devices get their own rate and channels.
use rodio::cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rodio::cpal::{self, ErrorKind, FromSample, Sample, SampleFormat, SizedSample};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const RATE: u32 = 48_000;
/// 20 ms, one packet of a call's voice.
pub const FRAME: usize = 960;
/// Sound collected before a voice starts playing, so packets that come unevenly don't crackle.
const START: usize = FRAME * 3;
/// More than this waiting means we're lagging behind: the oldest goes.
const MOST: usize = FRAME * 15;

/// The voices of a call, each waiting to be played.
#[derive(Default)]
pub struct Mixer {
    voices: HashMap<String, Voice>,
}

#[derive(Default)]
struct Voice {
    waiting: VecDeque<f32>,
    playing: bool,
}

impl Mixer {
    pub fn push(&mut self, who: &str, sound: &[f32]) {
        let v = self.voices.entry(who.to_string()).or_default();
        v.waiting.extend(sound);
        if v.waiting.len() > MOST {
            v.waiting.drain(..v.waiting.len() - START);
        }
        v.playing |= v.waiting.len() >= START;
    }

    /// The next stretch of everyone together.
    pub fn mix(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        for v in self.voices.values_mut().filter(|v| v.playing) {
            for s in out.iter_mut() {
                let Some(x) = v.waiting.pop_front() else {
                    // ran dry: collect some again before going on
                    v.playing = false;
                    break;
                };
                *s += x;
            }
        }
        out.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
    }
}

/// Changes the sample rate by drawing straight lines between samples.
// shortcut: no low-pass filter, use a proper resampler (rubato) if a device below 48 kHz sounds harsh
pub struct Resampler {
    step: f64,
    at: f64,
    last: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        Resampler { step: f64::from(from) / f64::from(to), at: 0.0, last: 0.0 }
    }

    pub fn run(&mut self, sound: &[f32], out: &mut VecDeque<f32>) {
        if self.step == 1.0 {
            out.extend(sound);
            return;
        }
        for &x in sound {
            while self.at < 1.0 {
                out.push_back(self.last + (x - self.last) * self.at as f32);
                self.at += self.step;
            }
            self.at -= 1.0;
            self.last = x;
        }
    }
}

/// Loudness in decibels below the loudest possible (0 to -127), as calls report it.
pub fn level(sound: &[f32]) -> i8 {
    let power = sound.iter().map(|s| s * s).sum::<f32>() / sound.len().max(1) as f32;
    (10.0 * power.max(1e-13).log10()).clamp(-127.0, 0.0) as i8
}

/// An open speaker or microphone; dropping it closes the device.
pub struct Device {
    _stream: Option<cpal::Stream>,
    gone: Arc<AtomicBool>,
}

impl Device {
    /// Unplugged, or the system took it away: open the default one again.
    pub fn gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }

    fn new() -> Device {
        Device { _stream: None, gone: Arc::new(AtomicBool::new(false)) }
    }
}

fn explain(what: &str, e: cpal::Error) -> String {
    match e.kind() {
        ErrorKind::PermissionDenied => format!("The system doesn't let Chattercraft use the {what}. Allow it in the system's privacy settings."),
        ErrorKind::DeviceBusy => format!("Another program is using the {what}."),
        _ => format!("Couldn't open the {what}: {e}"),
    }
}

/// The device's usual settings, at 48 kHz when it can.
fn at_call_rate(usual: cpal::SupportedStreamConfig, mut ranges: impl Iterator<Item = cpal::SupportedStreamConfigRange>) -> cpal::SupportedStreamConfig {
    ranges
        .find_map(|r| (r.channels() == usual.channels() && r.sample_format() == usual.sample_format()).then(|| r.try_with_sample_rate(RATE)).flatten())
        .unwrap_or(usual)
}

fn on_error(gone: &Arc<AtomicBool>) -> impl FnMut(cpal::Error) + Send + 'static {
    let gone = gone.clone();
    move |e| {
        if matches!(e.kind(), ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated | ErrorKind::HostUnavailable) {
            gone.store(true, Ordering::Relaxed);
        }
    }
}

/// Play the mixer on the default speakers.
pub fn open_speakers(mixer: Arc<Mutex<Mixer>>) -> Result<Device, String> {
    let mut d = Device::new();
    // tests listen to the mixer itself
    if cfg!(test) {
        return Ok(d);
    }
    let dev = cpal::default_host().default_output_device().ok_or("No speakers or headphones found.")?;
    let usual = dev.default_output_config().map_err(|e| explain("speakers", e))?;
    let cfg = match dev.supported_output_configs() {
        Ok(r) => at_call_rate(usual, r),
        Err(_) => usual,
    };
    fn build<T: SizedSample + FromSample<f32>>(dev: &cpal::Device, cfg: cpal::StreamConfig, mixer: Arc<Mutex<Mixer>>, gone: &Arc<AtomicBool>) -> Result<cpal::Stream, cpal::Error> {
        let channels = usize::from(cfg.channels);
        let mut fit = Resampler::new(RATE, cfg.sample_rate);
        let mut ready = VecDeque::new();
        dev.build_output_stream(
            cfg,
            move |out: &mut [T], _: &_| {
                let mut part = [0.0f32; 240];
                while ready.len() < out.len() / channels {
                    mixer.lock().unwrap().mix(&mut part);
                    fit.run(&part, &mut ready);
                }
                for frame in out.chunks_mut(channels) {
                    frame.fill(T::from_sample(ready.pop_front().unwrap_or_default()));
                }
            },
            on_error(gone),
            None,
        )
    }
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => build::<f32>(&dev, cfg.config(), mixer, &d.gone),
        SampleFormat::I16 => build::<i16>(&dev, cfg.config(), mixer, &d.gone),
        SampleFormat::I32 => build::<i32>(&dev, cfg.config(), mixer, &d.gone),
        f => return Err(format!("The speakers want a sound format this app doesn't know ({f}).")),
    }
    .map_err(|e| explain("speakers", e))?;
    stream.play().map_err(|e| explain("speakers", e))?;
    d._stream = Some(stream);
    Ok(d)
}

/// Collect the default microphone's sound into `heard`.
pub fn open_microphone(heard: Arc<Mutex<VecDeque<f32>>>) -> Result<Device, String> {
    let mut d = Device::new();
    // tests speak into `heard` themselves
    if cfg!(test) {
        return Ok(d);
    }
    let dev = cpal::default_host().default_input_device().ok_or("No microphone found.")?;
    let usual = dev.default_input_config().map_err(|e| explain("microphone", e))?;
    let cfg = match dev.supported_input_configs() {
        Ok(r) => at_call_rate(usual, r),
        Err(_) => usual,
    };
    fn build<T: SizedSample>(dev: &cpal::Device, cfg: cpal::StreamConfig, heard: Arc<Mutex<VecDeque<f32>>>, gone: &Arc<AtomicBool>) -> Result<cpal::Stream, cpal::Error>
    where
        f32: FromSample<T>,
    {
        let channels = usize::from(cfg.channels);
        let mut fit = Resampler::new(cfg.sample_rate, RATE);
        let mut mono = vec![];
        dev.build_input_stream(
            cfg,
            move |sound: &[T], _: &_| {
                mono.clear();
                mono.extend(sound.chunks(channels).map(|f| f.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32));
                let mut heard = heard.lock().unwrap();
                fit.run(&mono, &mut heard);
                let extra = heard.len().saturating_sub(MOST);
                heard.drain(..extra);
            },
            on_error(gone),
            None,
        )
    }
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => build::<f32>(&dev, cfg.config(), heard, &d.gone),
        SampleFormat::I16 => build::<i16>(&dev, cfg.config(), heard, &d.gone),
        SampleFormat::I32 => build::<i32>(&dev, cfg.config(), heard, &d.gone),
        f => return Err(format!("The microphone has a sound format this app doesn't know ({f}).")),
    }
    .map_err(|e| explain("microphone", e))?;
    stream.play().map_err(|e| explain("microphone", e))?;
    d._stream = Some(stream);
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_are_mixed_once_enough_has_come() {
        let mut m = Mixer::default();
        let mut out = [0.0; FRAME];
        m.push("bob", &[0.25; FRAME]);
        m.mix(&mut out);
        assert_eq!(out[0], 0.0, "too little yet");
        m.push("bob", &[0.25; FRAME * 2]);
        m.push("carol", &[0.5; FRAME * 3]);
        m.mix(&mut out);
        assert!(out.iter().all(|s| *s == 0.75));
        m.push("bob", &[0.9; FRAME * 3]);
        m.push("carol", &[0.9; FRAME * 3]);
        for _ in 0..3 {
            m.mix(&mut out);
        }
        assert_eq!(out[0], 1.0, "never louder than full");
        for _ in 0..5 {
            m.mix(&mut out);
        }
        assert_eq!(out[0], 0.0, "silence when nothing comes");
        m.push("bob", &vec![0.1; MOST * 4]);
        assert!(m.voices["bob"].waiting.len() <= MOST, "doesn't fall ever further behind");
    }

    /// A 440 Hz tone is still 440 Hz, and as long, after going to another rate and back.
    #[test]
    fn resampling_keeps_pitch_and_length() {
        let tone: Vec<f32> = (0..RATE).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin()).collect();
        let (mut there, mut back) = (VecDeque::new(), VecDeque::new());
        Resampler::new(RATE, 44_100).run(&tone, &mut there);
        assert!(there.len().abs_diff(44_100) <= 2, "{}", there.len());
        Resampler::new(44_100, RATE).run(there.make_contiguous(), &mut back);
        assert!(back.len().abs_diff(RATE as usize) <= 3, "{}", back.len());
        let v = back.make_contiguous();
        let turns = v.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!(turns.abs_diff(440) <= 1, "{turns}");
        assert!((i32::from(level(v)) + 3).abs() <= 1, "a full sine is 3 dB below the top: {}", level(v));
    }
}
