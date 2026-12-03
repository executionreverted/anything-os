//! os-sound: audition and check the cue bank.
//!
//!   os-sound render <dir> [rate]   write every cue as a 16-bit WAV and print its levels
//!   os-sound play <cue>            play one cue on the output (past the gate)
//!   os-sound list                  print the cue names
//!
//! `render` exits 1 if a cue misses its target by more than 0.5 LU / dB or peaks above −12 dBFS.
use os_sound::bank::{render, Target};
use os_sound::loudness::db;
use os_sound::{Cue, Settings, Sound, TARGETS};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

const PEAK_LIMIT_DB: f32 = -12.0;
const TOLERANCE: f32 = 0.5;

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["render", dir] => render_all(Path::new(dir), 48_000),
        ["render", dir, rate] => match rate.parse() {
            Ok(rate) => render_all(Path::new(dir), rate),
            Err(_) => usage(),
        },
        ["play", name] => play(name),
        ["list"] => {
            TARGETS.iter().for_each(|s| println!("{}", s.name));
            ExitCode::SUCCESS
        }
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("usage: os-sound render <dir> [rate] | play <cue> | list");
    ExitCode::from(2)
}

fn render_all(dir: &Path, sr: u32) -> ExitCode {
    if let Err(e) = std::fs::create_dir_all(dir) {
        eprintln!("os-sound: {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    let t = Instant::now();
    let cues: Vec<Vec<f32>> = TARGETS.iter().map(|s| render(s.cue, sr)).collect();
    let synth_ms = t.elapsed().as_secs_f32() * 1000.0;

    println!("{:<12} {:>6} {:>8} {:>8} {:>8} {:>8}", "cue", "ms", "measure", "target", "got", "peak");
    let mut ok = true;
    for (s, x) in TARGETS.iter().zip(&cues) {
        let got = s.target.measure(x, sr as f32);
        let peak = db(x.iter().fold(0.0, |m, v| m.max(v.abs())));
        let pass = (got - s.target.value()).abs() <= TOLERANCE && peak <= PEAK_LIMIT_DB;
        ok &= pass;
        let measure = match s.target {
            Target::LufsM(_) => "LUFS-M",
            Target::PeakRms(_) => "pk RMS",
        };
        let ms = x.len() as f32 / sr as f32 * 1000.0;
        let flag = if pass { "" } else { "  FAIL" };
        println!("{:<12} {ms:>6.0} {measure:>8} {:>8.1} {got:>8.2} {peak:>8.1}{flag}", s.name, s.target.value());
        if let Err(e) = write_wav(&dir.join(format!("{}.wav", s.name)), x, sr) {
            eprintln!("os-sound: {}: {e}", s.name);
            ok = false;
        }
    }
    println!("{} cues at {sr} Hz, synthesised in {synth_ms:.1} ms", TARGETS.len());
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn play(name: &str) -> ExitCode {
    let Some(cue) = Cue::from_name(name) else {
        eprintln!("os-sound: unknown cue {name:?} (see `os-sound list`)");
        return ExitCode::from(2);
    };
    let sound = Sound::start(Settings::load());
    sound.preview(cue);
    sound.wait_idle();
    ExitCode::SUCCESS
}

/// Mono 16-bit PCM WAV.
fn write_wav(path: &Path, x: &[f32], sr: u32) -> std::io::Result<()> {
    let data_len = x.len() as u32 * 2;
    let mut d = Vec::with_capacity(44 + data_len as usize);
    d.extend(b"RIFF");
    d.extend((36 + data_len).to_le_bytes());
    d.extend(b"WAVEfmt ");
    d.extend(16u32.to_le_bytes());
    d.extend(1u16.to_le_bytes()); // PCM
    d.extend(1u16.to_le_bytes()); // mono
    d.extend(sr.to_le_bytes());
    d.extend((sr * 2).to_le_bytes());
    d.extend(2u16.to_le_bytes());
    d.extend(16u16.to_le_bytes());
    d.extend(b"data");
    d.extend(data_len.to_le_bytes());
    for v in x {
        d.extend(((v.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    std::fs::write(path, d)
}
