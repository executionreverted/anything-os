//! The audio device: Pulse first (PipeWire's pulse server), then ALSA. When neither has an
//! output the engine falls back to the null sink, which only logs.
use crate::player::{Mixer, Voice};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, HostId, SampleFormat, SizedSample, Stream, StreamConfig, SupportedStreamConfig};
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

const HOSTS: [HostId; 2] = [HostId::PulseAudio, HostId::Alsa];
const PERIOD_FRAMES: u32 = 256;

pub struct Device {
    host: HostId,
    device: cpal::Device,
    config: SupportedStreamConfig,
}

/// A playing stream and the queue that feeds voices into its callback.
pub struct Output {
    stream: Stream,
    pub voices: Sender<Voice>,
}

impl Device {
    /// The first host, in order, with a usable default output.
    pub fn find() -> Option<Device> {
        let available = cpal::available_hosts();
        HOSTS.into_iter().filter(|id| available.contains(id)).find_map(|id| {
            let found = cpal::host_from_id(id).map_err(|e| e.to_string()).and_then(|host| {
                let device = host.default_output_device().ok_or("no default output")?;
                let config = device.default_output_config().map_err(|e| e.to_string())?;
                Ok(Device { host: id, device, config })
            });
            found.map_err(|e| log::debug!("sound: {id:?}: {e}")).ok()
        })
    }

    /// Retries `find` for up to `limit`: at login the sound server may still be starting.
    pub fn find_within(limit: Duration) -> Option<Device> {
        let start = Instant::now();
        loop {
            if let Some(d) = Device::find() {
                return Some(d);
            }
            if start.elapsed() >= limit {
                return None;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.config.sample_rate()
    }

    pub fn describe(&self) -> String {
        let name = self.device.description().map(|d| d.name().to_string()).unwrap_or_default();
        let c = &self.config;
        format!("{:?} \"{name}\" {} Hz, {} ch, {:?}", self.host, c.sample_rate(), c.channels(), c.sample_format())
    }

    /// Opens a playing stream. Asks for 256-frame periods and takes the device default if those
    /// are refused.
    pub fn open(&self) -> Result<Output, String> {
        let mut config: StreamConfig = self.config.into();
        config.buffer_size = BufferSize::Fixed(PERIOD_FRAMES);
        let output = self.build(config).or_else(|e| {
            log::debug!("sound: {PERIOD_FRAMES}-frame periods refused ({e}); using the default");
            config.buffer_size = BufferSize::Default;
            self.build(config)
        })?;
        output.stream.play().map_err(|e| e.to_string())?;
        Ok(output)
    }

    fn build(&self, config: StreamConfig) -> Result<Output, String> {
        match self.config.sample_format() {
            SampleFormat::F32 => self.build_typed::<f32>(config),
            SampleFormat::I16 => self.build_typed::<i16>(config),
            SampleFormat::I32 => self.build_typed::<i32>(config),
            other => Err(format!("unsupported sample format {other:?}")),
        }
    }

    fn build_typed<T>(&self, config: StreamConfig) -> Result<Output, String>
    where
        T: SizedSample + FromSample<f32>,
    {
        let (tx, rx) = channel::<Voice>();
        let channels = config.channels as usize;
        let mut mixer = Mixer::new(config.sample_rate);
        let mut stereo: Vec<f32> = Vec::with_capacity(2 * 4096);
        let stream = self
            .device
            .build_output_stream(
                config,
                move |data: &mut [T], _| {
                    while let Ok(v) = rx.try_recv() {
                        mixer.add(v);
                    }
                    stereo.resize(data.len() / channels * 2, 0.0);
                    mixer.render(&mut stereo);
                    write_frames(data, channels, &stereo);
                },
                |e| log::warn!("sound: stream: {e}"),
                None,
            )
            .map_err(|e| e.to_string())?;
        Ok(Output { stream, voices: tx })
    }
}

/// Spreads interleaved stereo onto the device layout: mono gets the sum at −6 dB, extra
/// channels stay silent.
fn write_frames<T: SizedSample + FromSample<f32>>(data: &mut [T], channels: usize, stereo: &[f32]) {
    for (frame, lr) in data.chunks_exact_mut(channels).zip(stereo.as_chunks::<2>().0) {
        if channels == 1 {
            frame[0] = T::from_sample(0.5 * (lr[0] + lr[1]));
            continue;
        }
        for (c, s) in frame.iter_mut().enumerate() {
            *s = T::from_sample(if c < 2 { lr[c] } else { 0.0 });
        }
    }
}
