//! A WAV file as whisper's input: f32 samples, mono, 16 kHz. Reads 16-bit PCM and 32-bit float
//! (plain or WAVE_FORMAT_EXTENSIBLE), any channel count (averaged) and any rate (linear resampling).
//! A data chunk whose size was never filled in (a recorder stopped hard) runs to the end of the file.

pub const RATE: u32 = 16_000;

#[derive(Debug, PartialEq, Eq)]
pub enum WavError {
    NotWav,
    NoFormat,
    NoData,
    /// Format tag and bits per sample of something other than 16-bit PCM or 32-bit float.
    Unsupported(u16, u16),
}

impl std::fmt::Display for WavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WavError::NotWav => write!(f, "not a RIFF/WAVE file"),
            WavError::NoFormat => write!(f, "no fmt chunk"),
            WavError::NoData => write!(f, "no data chunk"),
            WavError::Unsupported(tag, bits) => write!(f, "unsupported sample format (tag {tag}, {bits} bits)"),
        }
    }
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

struct Format {
    tag: u16,
    channels: u16,
    rate: u32,
    bits: u16,
}

pub fn decode(bytes: &[u8]) -> Result<Vec<f32>, WavError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(WavError::NotWav);
    }
    let mut fmt = None;
    let mut i = 12;
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let size = u32_at(bytes, i + 4) as usize;
        let body = i + 8;
        if id == b"fmt " && size >= 16 && body + 16 <= bytes.len() {
            let mut tag = u16_at(bytes, body);
            // WAVE_FORMAT_EXTENSIBLE: the real tag starts the sub-format GUID.
            if tag == 0xFFFE && size >= 26 && body + 26 <= bytes.len() {
                tag = u16_at(bytes, body + 24);
            }
            fmt = Some(Format { tag, channels: u16_at(bytes, body + 2).max(1), rate: u32_at(bytes, body + 4), bits: u16_at(bytes, body + 14) });
        } else if id == b"data" {
            let f = fmt.ok_or(WavError::NoFormat)?;
            let end = if size == 0 || size == u32::MAX as usize || body + size > bytes.len() { bytes.len() } else { body + size };
            return samples(&f, &bytes[body..end]);
        }
        // Chunks are padded to an even size.
        i = body.saturating_add(size).saturating_add(size & 1);
    }
    Err(if fmt.is_some() { WavError::NoData } else { WavError::NoFormat })
}

fn samples(f: &Format, data: &[u8]) -> Result<Vec<f32>, WavError> {
    let mono: Vec<f32> = match (f.tag, f.bits) {
        (1, 16) => mix(data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0), f.channels),
        (3, 32) => mix(data.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])), f.channels),
        (tag, bits) => return Err(WavError::Unsupported(tag, bits)),
    };
    Ok(resample(&mono, f.rate, RATE))
}

/// Interleaved frames to one channel (the mean); a trailing partial frame is dropped.
fn mix(it: impl Iterator<Item = f32>, channels: u16) -> Vec<f32> {
    let n = channels as usize;
    if n == 1 {
        return it.collect();
    }
    let all: Vec<f32> = it.collect();
    all.chunks_exact(n).map(|frame| frame.iter().sum::<f32>() / n as f32).collect()
}

/// Linear interpolation from `from` Hz to `to` Hz.
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || from == 0 || x.is_empty() {
        return x.to_vec();
    }
    let out_len = (x.len() as u64 * to as u64 / from as u64) as usize;
    let step = from as f64 / to as f64;
    (0..out_len)
        .map(|k| {
            let pos = k as f64 * step;
            let i = pos as usize;
            let frac = (pos - i as f64) as f32;
            let a = x[i.min(x.len() - 1)];
            let b = x[(i + 1).min(x.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A canonical WAV: fmt (tag, channels, rate, bits) and data with `data_size` written as given.
    fn wav(tag: u16, channels: u16, rate: u32, bits: u16, data: &[u8], data_size: Option<u32>) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVE");
        b.extend_from_slice(b"fmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&tag.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * channels as u32 * bits as u32 / 8).to_le_bytes());
        b.extend_from_slice(&(channels * bits / 8).to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        // An odd-sized chunk before the data: skipped, with its pad byte.
        b.extend_from_slice(b"LIST");
        b.extend_from_slice(&3u32.to_le_bytes());
        b.extend_from_slice(&[1, 2, 3, 0]);
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_size.unwrap_or(data.len() as u32).to_le_bytes());
        b.extend_from_slice(data);
        b
    }

    fn pcm(v: &[i16]) -> Vec<u8> {
        v.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    #[test]
    fn pcm16_mono_16k_reads_as_is() {
        let s = decode(&wav(1, 1, 16_000, 16, &pcm(&[0, 16384, -32768]), None)).unwrap();
        assert_eq!(s, vec![0.0, 0.5, -1.0]);
    }

    #[test]
    fn stereo_is_averaged_and_float_is_read() {
        let s = decode(&wav(1, 2, 16_000, 16, &pcm(&[16384, 0, -16384, -16384]), None)).unwrap();
        assert_eq!(s, vec![0.25, -0.5]);
        let f: Vec<u8> = [0.5f32, -0.25].iter().flat_map(|x| x.to_le_bytes()).collect();
        assert_eq!(decode(&wav(3, 1, 16_000, 32, &f, None)).unwrap(), vec![0.5, -0.25]);
    }

    #[test]
    fn an_unfinished_header_reads_to_the_end() {
        let data = pcm(&[1000; 10]);
        assert_eq!(decode(&wav(1, 1, 16_000, 16, &data, Some(u32::MAX))).unwrap().len(), 10);
        assert_eq!(decode(&wav(1, 1, 16_000, 16, &data, Some(0))).unwrap().len(), 10);
        assert_eq!(decode(&wav(1, 1, 16_000, 16, &data, Some(9999))).unwrap().len(), 10);
    }

    #[test]
    fn other_rates_are_resampled() {
        let s = decode(&wav(1, 1, 48_000, 16, &pcm(&[0; 4800]), None)).unwrap();
        assert_eq!(s.len(), 1600);
        assert_eq!(resample(&[0.0, 1.0], 8_000, 16_000), vec![0.0, 0.5, 1.0, 1.0]);
    }

    #[test]
    fn bad_input_is_refused() {
        assert_eq!(decode(b"hello"), Err(WavError::NotWav));
        assert_eq!(decode(&wav(1, 1, 16_000, 24, &[0; 6], None)), Err(WavError::Unsupported(1, 24)));
        let mut no_data = wav(1, 1, 16_000, 16, &[], None);
        no_data.truncate(no_data.len() - 8);
        assert_eq!(decode(&no_data), Err(WavError::NoData));
    }
}
