//! From the timeline to ffmpeg's argv: the export presets, the filtergraph, the encoders, the
//! lossless stream copy and drawtext's escaping.
//!
//! The filtergraph is built from typed values only (numbers we format, keys from closed enums);
//! the user's text (each text over the picture, and the font's name) goes through `drawtext_text`,
//! which escapes it for both of ffmpeg's levels (the option value, then the graph). Paths never enter the graph: each clip is
//! an input of its own (`-ss in -t len -i file:<path>`), so its range is a fast, exact input seek.
use crate::model::{Align, Aspect, Clip, Overlay, Sound, Timeline, Weight};
use crate::probe::{ff_path, Probe};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// H.264 MP4 at most 1080p: small, plays everywhere.
    Share,
    /// H.264 MP4 at the source's size, high quality.
    High,
    /// An animated GIF (palettegen), 480 px wide at 15 fps, no sound.
    Gif,
    /// The sound alone, AAC in .m4a.
    Audio,
}

impl Preset {
    pub const ALL: [Preset; 4] = [Preset::Share, Preset::High, Preset::Gif, Preset::Audio];

    pub fn key(self) -> &'static str {
        match self {
            Preset::Share => "share",
            Preset::High => "high",
            Preset::Gif => "gif",
            Preset::Audio => "audio",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Preset::Share | Preset::High => "mp4",
            Preset::Gif => "gif",
            Preset::Audio => "m4a",
        }
    }

    pub fn video(self) -> bool {
        self != Preset::Audio
    }

    pub fn sound(self) -> bool {
        self != Preset::Gif
    }
}

/// The H.264 encoder: the GPU's when there is one (vaapi, nvenc), else x264.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    X264,
    Nvenc,
    Vaapi,
}

impl Encoder {
    pub fn name(self) -> &'static str {
        match self {
            Encoder::X264 => "x264",
            Encoder::Nvenc => "nvenc",
            Encoder::Vaapi => "vaapi",
        }
    }
}

/// The render node vaapi encodes on.
pub const VAAPI_DEVICE: &str = "/dev/dri/renderD128";
const RATE: u32 = 48000;

/// A number for the graph: always three decimals, so the strings are stable.
fn f3(x: f64) -> String {
    format!("{:.3}", if x.abs() < 0.0005 { 0.0 } else { x })
}

fn even(x: f64) -> u32 {
    ((x / 2.0).round() as u32).max(1) * 2
}

/// Escapes `text` for one level of ffmpeg's syntax: a backslash before each of `special`.
fn escape(text: &str, special: &[char]) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if special.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// drawtext's `text=` value, escaped for the option parser (`\ ' :`) and then for the filtergraph
/// parser (`\ ' [ ] , ;`), as ffmpeg's "Quoting and escaping" describes. Control characters are
/// dropped (the title is one line) and the ends trimmed (ffmpeg would trim them anyway). With
/// `expansion=none` drawtext reads `%` literally.
pub fn drawtext_text(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    let level1 = escape(clean.trim(), &['\\', '\'', ':']);
    escape(&level1, &['\\', '\'', '[', ']', ',', ';'])
}

/// The picture size after the cut's quarter turns.
fn turned((w, h): (u32, u32), rotate: u32) -> (u32, u32) {
    if rotate % 180 == 90 {
        (h, w)
    } else {
        (w, h)
    }
}

/// The centred crop of a `w`×`h` picture to an aspect: (width, height, x, y), even sizes.
pub fn crop_rect(w: u32, h: u32, aspect: Aspect) -> (u32, u32, u32, u32) {
    let Some((aw, ah)) = aspect.ratio() else {
        return (w, h, 0, 0);
    };
    let (wf, hf) = (w as f64, h as f64);
    let target = aw as f64 / ah as f64;
    let (cw, ch) = if wf / hf > target { (even(hf * target).min(w), even(hf).min(h)) } else { (even(wf).min(w), even(wf / target).min(h)) };
    (cw, ch, (w - cw) / 2, (h - ch) / 2)
}

/// The output picture size: the first clip's picture, turned and cropped, within the preset's cap
/// (Share: the short side at most 1080; GIF: 480 wide), even.
pub fn out_size(tl: &Timeline, sources: &[Probe], preset: Preset) -> (u32, u32) {
    let base = tl.clips.first().and_then(|c| sources.get(c.source)).map(Probe::display).filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((1280, 720));
    let (w, h) = turned(base, tl.fx.rotate);
    let (cw, ch, _, _) = crop_rect(w, h, tl.fx.aspect);
    let (cw, ch) = (cw as f64, ch as f64);
    let k = match preset {
        Preset::Share => (1080.0 / cw.min(ch)).min(1.0),
        Preset::Gif => (480.0 / cw).min(1.0),
        _ => 1.0,
    };
    (even(cw * k), even(ch * k))
}

/// The output frame rate as ffmpeg reads it ("30/1", "30000/1001"); GIFs are 15.
fn out_fps(tl: &Timeline, sources: &[Probe], preset: Preset) -> String {
    if preset == Preset::Gif {
        return "15".into();
    }
    tl.clips
        .first()
        .and_then(|c| sources.get(c.source))
        .and_then(|p| p.video.as_ref())
        .filter(|v| v.fps_num > 0 && v.fps_den > 0 && v.fps() <= 240.0)
        .map(|v| format!("{}/{}", v.fps_num, v.fps_den))
        .unwrap_or_else(|| "30/1".into())
}

fn rotate_filter(rotate: u32) -> Option<&'static str> {
    match rotate {
        90 => Some("transpose=1"),
        180 => Some("hflip,vflip"),
        270 => Some("transpose=2"),
        _ => None,
    }
}

/// The font drawtext asks fontconfig for: the UI's family at the text's weight. drawtext takes
/// `font` as a family name only (a pattern there is a family nobody has, and fontconfig falls back
/// to its default sans at its regular weight); the pattern goes in `fontfile`, which drawtext first
/// tries as a path, then hands to fontconfig with `font` as its family. So
/// `font=Inter:fontfile=:weight=bold`, each escaped like the text. A static bold face or a variable
/// font's Bold instance both match.
fn font_pattern(family: &str, weight: Weight) -> String {
    format!("font={}:fontfile={}", drawtext_text(family), drawtext_text(&format!(":weight={}", weight.key())))
}

/// A text's opacity over time as drawtext's `alpha` expression, the arithmetic of
/// `Overlay::alpha_at`: the smaller of 1 and its fades' ramps. None without fades.
fn alpha_expr(o: &Overlay) -> Option<String> {
    let mut terms = Vec::new();
    if o.fade_in > 0.0 {
        terms.push(format!("(t-{})/{}", f3(o.start), f3(o.fade_in)));
    }
    if o.fade_out > 0.0 {
        terms.push(format!("({}-t)/{}", f3(o.end()), f3(o.fade_out)));
    }
    if terms.is_empty() {
        return None;
    }
    Some(terms.into_iter().fold("1".to_string(), |acc, t| format!("min({acc}\\,{t})")))
}

/// drawtext's y for a text whose middle is at `y`, measured like the viewer's line box: the viewer
/// centres the font's ascent + descent on the anchor (its line box is centred there and the glyphs
/// sit in the middle of it), so the baseline is at `y + (ascent - descent) / 2`. With
/// `y_align=font` drawtext's y is the top of the font's ascent (baseline at `y + font_a`); `font_d`
/// is the font's descent (taken as its size, whatever its sign). Never the drawn glyphs' own height
/// (`text_h`), which moves with the words ("ace" vs "Ag").
fn text_y(y: f64) -> String {
    format!("y_align=font:y={}-(font_a+abs(font_d))/2", f3(y))
}

/// One text's drawtext on a `w`×`h` frame: where `Overlay::place` puts it (the viewer draws it from
/// the same numbers), shown between its start and end. None when it has no words or starts after
/// the cut.
pub fn text_filter(o: &Overlay, (w, h): (u32, u32), family: &str, total: f64) -> Option<String> {
    let text = drawtext_text(&o.text);
    if text.is_empty() || o.start >= total {
        return None;
    }
    let p = o.place(w as f64, h as f64);
    let fontsize = p.font.round().max(4.0) as u32;
    let x = match o.align {
        Align::Left => f3(p.x),
        Align::Center => format!("{}-text_w/2", f3(p.x)),
        Align::Right => format!("{}-text_w", f3(p.x)),
    };
    let mut f = format!(
        "drawtext={}:text={text}:expansion=none:fontsize={fontsize}:fontcolor=0x{:06x}:x={x}:{}",
        font_pattern(family, o.weight),
        o.ink.rgb(),
        text_y(p.y)
    );
    if o.plate {
        let (c, a) = o.ink.plate();
        f += &format!(":box=1:boxcolor=0x{c:06x}@{a}:boxborderw={}", p.pad.round().max(1.0) as u32);
    }
    f += &format!(":enable=between(t\\,{}\\,{})", f3(o.start.max(0.0)), f3(o.end().min(total)));
    if let Some(a) = alpha_expr(o) {
        f += &format!(":alpha={a}");
    }
    Some(f)
}

/// What a sound chain needs to know about a clip's source.
fn has_audio(sources: &[Probe], c: &Clip) -> bool {
    sources.get(c.source).is_some_and(|p| p.audio.is_some())
}

/// The filtergraph (`-filter_complex`) of a re-encoded export. Inputs: clip k is input k; a
/// replacement sound is input `clips.len()`. Outputs `[vout]` and/or `[aout]`.
pub fn filtergraph(tl: &Timeline, sources: &[Probe], preset: Preset, enc: Encoder, font: &str) -> String {
    let n = tl.clips.len();
    let total = tl.duration();
    let (w, h) = out_size(tl, sources, preset);
    let fps = out_fps(tl, sources, preset);
    let video = preset.video();
    let sound = preset.sound() && !matches!(tl.fx.sound, Sound::Mute);
    let clip_sound = sound && matches!(tl.fx.sound, Sound::Keep);
    let mut parts: Vec<String> = Vec::new();
    for (k, c) in tl.clips.iter().enumerate() {
        let len = f3(c.len());
        if video {
            let mut chain = vec![if c.speed == 1.0 { "setpts=PTS-STARTPTS".to_string() } else { format!("setpts=(PTS-STARTPTS)/{}", f3(c.speed)) }];
            chain.extend(rotate_filter(tl.fx.rotate).map(str::to_string));
            if tl.fx.aspect != Aspect::Source {
                let base = sources.get(c.source).map(Probe::display).unwrap_or((w, h));
                let (cw, ch, x, y) = crop_rect(turned(base, tl.fx.rotate).0, turned(base, tl.fx.rotate).1, tl.fx.aspect);
                chain.push(format!("crop={cw}:{ch}:{x}:{y}"));
            }
            chain.push(format!("scale={w}:{h}:force_original_aspect_ratio=decrease"));
            chain.push(format!("pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"));
            chain.push("setsar=1".into());
            chain.push(format!("fps={fps}"));
            if preset != Preset::Gif {
                chain.push("format=yuv420p".into());
            }
            parts.push(format!("[{k}:v:0]{}[v{k}]", chain.join(",")));
        }
        if clip_sound {
            if has_audio(sources, c) {
                let mut chain = vec!["asetpts=PTS-STARTPTS".to_string()];
                if c.speed != 1.0 {
                    chain.push(format!("atempo={}", f3(c.speed)));
                }
                chain.push(format!("aformat=sample_rates={RATE}:channel_layouts=stereo"));
                chain.push("apad".into());
                chain.push(format!("atrim=duration={len}"));
                parts.push(format!("[{k}:a:0]{}[a{k}]", chain.join(",")));
            } else {
                parts.push(format!("anullsrc=r={RATE}:cl=stereo,atrim=duration={len}[a{k}]"));
            }
        }
    }
    // Join the clips.
    let mut ins = String::new();
    for k in 0..n {
        if video {
            ins += &format!("[v{k}]");
        }
        if clip_sound {
            ins += &format!("[a{k}]");
        }
    }
    let outs = match (video, clip_sound) {
        (true, true) => "[vc][ac]",
        (true, false) => "[vc]",
        (false, true) => "[ac]",
        (false, false) => "",
    };
    if !outs.is_empty() {
        parts.push(format!("{ins}concat=n={n}:v={}:a={}{outs}", video as u8, clip_sound as u8));
    }
    if video {
        // The texts in the order they were added (a later one over an earlier one), then the cut's
        // fades over the whole picture, words included.
        let mut post: Vec<String> = tl.fx.texts.iter().filter_map(|o| text_filter(o, (w, h), font, total)).collect();
        if tl.fx.fade_in > 0.0 {
            post.push(format!("fade=t=in:st=0.000:d={}", f3(tl.fx.fade_in)));
        }
        if tl.fx.fade_out > 0.0 {
            post.push(format!("fade=t=out:st={}:d={}", f3((total - tl.fx.fade_out).max(0.0)), f3(tl.fx.fade_out)));
        }
        if preset == Preset::Gif {
            let head = if post.is_empty() { String::new() } else { format!("{},", post.join(",")) };
            parts.push(format!("[vc]{head}split[g0][g1]"));
            parts.push("[g0]palettegen=stats_mode=diff[pal]".into());
            parts.push("[g1][pal]paletteuse=dither=bayer:bayer_scale=5[vout]".into());
        } else {
            if enc == Encoder::Vaapi {
                post.push("format=nv12".into());
                post.push("hwupload".into());
            }
            if post.is_empty() {
                post.push("null".into());
            }
            parts.push(format!("[vc]{}[vout]", post.join(",")));
        }
    }
    if sound {
        let mut post = Vec::new();
        let head = match &tl.fx.sound {
            Sound::Replace(_) => {
                post.push("asetpts=PTS-STARTPTS".to_string());
                post.push(format!("aformat=sample_rates={RATE}:channel_layouts=stereo"));
                post.push("apad".into());
                post.push(format!("atrim=duration={}", f3(total)));
                format!("[{n}:a:0]")
            }
            _ => "[ac]".to_string(),
        };
        if tl.fx.fade_in > 0.0 {
            post.push(format!("afade=t=in:st=0.000:d={}", f3(tl.fx.fade_in)));
        }
        if tl.fx.fade_out > 0.0 {
            post.push(format!("afade=t=out:st={}:d={}", f3((total - tl.fx.fade_out).max(0.0)), f3(tl.fx.fade_out)));
        }
        if post.is_empty() {
            post.push("anull".into());
        }
        parts.push(format!("{head}{}[aout]", post.join(",")));
    }
    parts.join(";")
}

/// The flags every run starts with: quiet, never asks, never overwrites, progress on stdout.
fn head() -> Vec<String> {
    ["-hide_banner", "-nostdin", "-n", "-loglevel", "error", "-progress", "pipe:1", "-nostats", "-stats_period", "0.25"].map(String::from).to_vec()
}

/// Why an export can't be made from this timeline (else None).
pub fn refuse(tl: &Timeline, sources: &[Probe], preset: Preset) -> Option<&'static str> {
    if tl.clips.is_empty() {
        return Some("nothing_to_export");
    }
    if preset.video() && tl.clips.iter().any(|c| sources.get(c.source).is_none_or(|p| p.video.is_none())) {
        return Some("needs_video");
    }
    if preset == Preset::Audio {
        let any_sound = match &tl.fx.sound {
            Sound::Mute => false,
            Sound::Replace(_) => true,
            Sound::Keep => tl.clips.iter().any(|c| has_audio(sources, c)),
        };
        if !any_sound {
            return Some("no_sound");
        }
    }
    None
}

/// The argv (after `ffmpeg`) of a re-encoded export to `out`.
pub fn encode_argv(tl: &Timeline, sources: &[Probe], preset: Preset, enc: Encoder, font: &str, out: &Path) -> Vec<String> {
    let enc = if preset.video() && preset != Preset::Gif { enc } else { Encoder::X264 };
    let mut a = head();
    if enc == Encoder::Vaapi {
        a.extend(["-vaapi_device".to_string(), VAAPI_DEVICE.to_string()]);
    }
    for c in &tl.clips {
        let src = sources.get(c.source).map(|p| p.path.clone()).unwrap_or_default();
        a.extend(["-ss".into(), f3(c.src_in), "-t".into(), f3(c.src_out - c.src_in), "-i".into(), ff_path(&src)]);
    }
    let sound = preset.sound() && !matches!(tl.fx.sound, Sound::Mute);
    if let (true, Sound::Replace(p)) = (sound, &tl.fx.sound) {
        a.extend(["-i".into(), ff_path(p)]);
    }
    a.extend(["-filter_complex".into(), filtergraph(tl, sources, preset, enc, font)]);
    if preset.video() {
        a.extend(["-map".into(), "[vout]".into()]);
    }
    if sound {
        a.extend(["-map".into(), "[aout]".into()]);
    }
    let high = preset == Preset::High;
    match preset {
        Preset::Share | Preset::High => {
            match enc {
                Encoder::X264 => a.extend(["-c:v", "libx264", "-preset", if high { "slow" } else { "veryfast" }, "-crf", if high { "17" } else { "23" }].map(String::from)),
                Encoder::Nvenc => a.extend(["-c:v", "h264_nvenc", "-preset", if high { "p6" } else { "p4" }, "-rc", "vbr", "-cq", if high { "18" } else { "23" }, "-b:v", "0"].map(String::from)),
                Encoder::Vaapi => a.extend(["-c:v", "h264_vaapi", "-qp", if high { "18" } else { "23" }].map(String::from)),
            }
            if sound {
                a.extend(["-c:a", "aac", "-b:a", if high { "256k" } else { "160k" }].map(String::from));
            }
            a.extend(["-movflags", "+faststart"].map(String::from));
        }
        Preset::Gif => a.extend(["-loop", "0"].map(String::from)),
        Preset::Audio => a.extend(["-vn", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"].map(String::from)),
    }
    a.push(ff_path(out));
    a
}

/// Why a stream copy is not possible, or Ok: only cuts, every clip starting on a keyframe, at
/// normal speed, from sources with the same streams. `keys` holds each source's keyframe times.
pub fn copy_check(tl: &Timeline, sources: &[Probe], keys: &[Vec<f64>], preset: Preset) -> Result<(), &'static str> {
    if !matches!(preset, Preset::Share | Preset::High) {
        return Err("copy_preset");
    }
    if tl.clips.is_empty() {
        return Err("nothing_to_export");
    }
    if !tl.fx.is_plain() {
        return Err("copy_effects");
    }
    if tl.clips.iter().any(|c| c.speed != 1.0) {
        return Err("copy_speed");
    }
    let first = sources.get(tl.clips[0].source).ok_or("copy_mixed")?;
    let shape = |p: &Probe| (p.video.as_ref().map(|v| (v.codec.clone(), v.width, v.height, v.fps_num, v.fps_den, v.rotation)), p.audio.as_ref().map(|a| (a.codec.clone(), a.sample_rate, a.channels)));
    if first.video.is_none() {
        return Err("needs_video");
    }
    for c in &tl.clips {
        let p = sources.get(c.source).ok_or("copy_mixed")?;
        if shape(p) != shape(first) {
            return Err("copy_mixed");
        }
        if c.src_in > 0.001 {
            let k = keys.get(c.source).map(Vec::as_slice).unwrap_or(&[]);
            let tol = p.frame() / 2.0;
            if !k.iter().any(|t| (t - c.src_in).abs() <= tol) {
                return Err("copy_keyframe");
            }
        }
    }
    Ok(())
}

/// The container a stream copy keeps the source's streams in.
pub fn copy_ext(p: &Probe) -> &'static str {
    let v_ok = p.video.as_ref().is_some_and(|v| matches!(v.codec.as_str(), "h264" | "hevc" | "av1" | "mpeg4"));
    let a_ok = p.audio.as_ref().is_none_or(|a| matches!(a.codec.as_str(), "aac" | "mp3" | "ac3" | "eac3" | "opus" | "alac"));
    if v_ok && a_ok {
        "mp4"
    } else {
        "mkv"
    }
}

/// A path for the concat demuxer's `file '...'` line: quoted, with `'` written as `'\''`.
fn concat_quote(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', "'\\''"))
}

/// The concat demuxer's list for a multi-clip copy.
pub fn concat_list(tl: &Timeline, sources: &[Probe]) -> String {
    let mut s = String::from("ffconcat version 1.0\n");
    for c in &tl.clips {
        let p = sources.get(c.source).map(|p| p.path.clone()).unwrap_or_default();
        s += &format!("file {}\ninpoint {}\noutpoint {}\n", concat_quote(&p), f3(c.src_in), f3(c.src_out));
    }
    s
}

/// The argv of a stream copy. One clip: an input seek and a length. Several: the concat demuxer
/// reading `list` (written by the caller from `concat_list`).
pub fn copy_argv(tl: &Timeline, sources: &[Probe], list: Option<&Path>, out: &Path) -> Vec<String> {
    let mut a = head();
    let mute = matches!(tl.fx.sound, Sound::Mute);
    match (tl.clips.as_slice(), list) {
        ([c], _) => {
            let src = sources.get(c.source).map(|p| p.path.clone()).unwrap_or_default();
            a.extend(["-ss".into(), f3(c.src_in), "-i".into(), ff_path(&src), "-t".into(), f3(c.len())]);
        }
        (_, Some(list)) => a.extend(["-f", "concat", "-safe", "0", "-i"].map(String::from).into_iter().chain([ff_path(list)])),
        _ => {}
    }
    a.extend(["-map", "0:v:0"].map(String::from));
    if !mute {
        a.extend(["-map", "0:a:0?"].map(String::from));
    }
    a.extend(["-c", "copy", "-avoid_negative_ts", "make_zero"].map(String::from));
    if mute {
        a.push("-an".into());
    }
    if out.extension().is_some_and(|e| e == "mp4") {
        a.extend(["-movflags", "+faststart"].map(String::from));
    }
    a.push(ff_path(out));
    a
}

/// Where an export goes: next to the first clip's source when that folder is writable, else in
/// ~/Videos; `<stem>-cut.<ext>`, numbered when taken.
pub fn out_path(source: &Path, ext: &str, videos: &Path) -> PathBuf {
    let stem = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
    let dir = source.parent().filter(|d| writable(d)).map(Path::to_path_buf).unwrap_or_else(|| videos.to_path_buf());
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{stem}-cut.{ext}") } else { format!("{stem}-cut-{n}.{ext}") };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: a valid NUL-terminated path; access has no other preconditions.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Fx;
    use crate::probe::tests::fixture;

    fn sources() -> Vec<Probe> {
        vec![fixture("a"), fixture("b")]
    }

    fn two_clips() -> Timeline {
        let mut t = Timeline::new();
        t.add(0, 1.0, 4.0, 1.0);
        t.add(1, 0.5, 2.5, 2.0);
        t
    }

    fn out() -> PathBuf {
        PathBuf::from("/home/u/Videos/a-cut.mp4")
    }

    #[test]
    fn drawtext_escapes_both_levels() {
        assert_eq!(drawtext_text("Hello"), "Hello");
        // The ffmpeg manual's own example: ' and : at level one, then , and the new \ at level two.
        assert_eq!(drawtext_text("this is a 'string': may contain one, or more, special characters"), r"this is a \\\'string\\\'\\: may contain one\, or more\, special characters");
        assert_eq!(drawtext_text(r"a\b"), r"a\\\\b");
        assert_eq!(drawtext_text("[x];y"), r"\[x\]\;y");
        assert_eq!(drawtext_text("100% 5:00"), r"100% 5\\:00");
        assert_eq!(drawtext_text("  two\nlines\t "), "twolines");
        assert_eq!(drawtext_text("Ünïcode ✓"), "Ünïcode ✓");
    }

    /// One `av_get_token` pass as ffmpeg reads a value: up to an unescaped terminator outside quotes,
    /// `\x` is x, `'...'` is literal. Returns the token and what is left from the terminator on.
    fn get_token<'a>(s: &'a str, terms: &[char]) -> (String, &'a str) {
        let mut out = String::new();
        let mut it = s.char_indices().peekable();
        let mut quoted = false;
        while let Some((i, c)) = it.next() {
            if quoted {
                if c == '\'' {
                    quoted = false;
                } else {
                    out.push(c);
                }
            } else if c == '\\' {
                if let Some((_, n)) = it.next() {
                    out.push(n);
                }
            } else if c == '\'' {
                quoted = true;
            } else if terms.contains(&c) {
                return (out, &s[i..]);
            } else {
                out.push(c);
            }
        }
        (out, "")
    }

    #[test]
    fn nasty_texts_come_back_whole_through_both_parsers() {
        let nasty = [
            "It's 5:00",
            r"C:\Users\me\a'b",
            "100% done %{pts} %{localtime}",
            "[x],y;z",
            r#"say "hi", then 'bye'"#,
            r"\\server\share:\'",
            "a:b:c::d",
            "''''",
            r"ends with a backslash \",
            "=key=value=",
            "Ünïcode ✓ 日本語 🎬",
            "tab\there",
        ];
        for s in nasty {
            let esc = drawtext_text(s);
            // The graph's parser: the whole value is one filter argument (no , ; [ ] left bare)...
            let (level1, rest) = get_token(&esc, &['[', ']', ',', ';']);
            assert_eq!(rest, "", "{s:?}: the graph would cut the value at {rest:?}");
            // ...then the option parser: one value (no bare :), which is the text.
            let (text, rest) = get_token(&level1, &[':']);
            assert_eq!(rest, "", "{s:?}: the option parser would cut it at {rest:?}");
            let want: String = s.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string();
            assert_eq!(text, want, "{s:?} came back as {text:?}");
        }
    }

    fn texts3() -> Timeline {
        let mut t = Timeline::new();
        t.add(0, 0.0, 6.0, 1.0);
        // Three texts that overlap in time, each with its own look.
        t.add_text(Overlay::new("Day one: it's 5:00", 0.5, 3.0, 0.5, 0.85));
        let mut b = Overlay::new("[ok], 100%; done", 1.0, 2.0, 0.05, 0.1);
        (b.align, b.size, b.ink, b.weight, b.plate, b.fade_in) = (Align::Left, 0.05, crate::model::Ink::Yellow, Weight::Bold, true, 0.0);
        t.add_text(b);
        let mut c = Overlay::new(r"C:\path", 2.0, 4.0, 0.95, 0.5);
        (c.align, c.ink, c.weight, c.fade_in, c.fade_out) = (Align::Right, crate::model::Ink::Black, Weight::Regular, 0.5, 0.0);
        t.add_text(c);
        t
    }

    #[test]
    fn three_overlapping_texts_golden() {
        let t = texts3();
        let g = filtergraph(&t, &sources(), Preset::High, Encoder::X264, "Inter");
        let tail = &g[g.find("[vc]drawtext").unwrap() + 4..g.find("[vout]").unwrap() + 6];
        assert_eq!(
            tail,
            "drawtext=font=Inter:fontfile=\\\\:weight=medium:text=Day one\\\\: it\\\\\\'s 5\\\\:00:expansion=none:fontsize=54:fontcolor=0xffffff:x=640.000-text_w/2:y_align=font:y=612.000-(font_a+abs(font_d))/2\
             :enable=between(t\\,0.500\\,3.500):alpha=min(min(1\\,(t-0.500)/0.300)\\,(3.500-t)/0.300),\
             drawtext=font=Inter:fontfile=\\\\:weight=bold:text=\\[ok\\]\\, 100%\\; done:expansion=none:fontsize=36:fontcolor=0xffd23f:x=64.000:y_align=font:y=72.000-(font_a+abs(font_d))/2\
             :box=1:boxcolor=0x000000@0.55:boxborderw=11:enable=between(t\\,1.000\\,3.000):alpha=min(1\\,(3.000-t)/0.300),\
             drawtext=font=Inter:fontfile=\\\\:weight=regular:text=C\\\\:\\\\\\\\path:expansion=none:fontsize=54:fontcolor=0x111111:x=1216.000-text_w:y_align=font:y=360.000-(font_a+abs(font_d))/2\
             :enable=between(t\\,2.000\\,6.000):alpha=min(1\\,(t-2.000)/0.500)[vout]"
        );
        // A text with no words, or after the cut, draws nothing.
        let mut t2 = texts3();
        t2.fx.texts[0].text = "   ".into();
        t2.fx.texts[1].start = 7.0;
        let g2 = filtergraph(&t2, &sources(), Preset::High, Encoder::X264, "Inter");
        assert_eq!(g2.matches("drawtext=").count(), 1);
        // Texts are effects: no stream copy.
        assert_eq!(copy_check(&t, &sources(), &[vec![0.0]], Preset::Share), Err("copy_effects"));
    }

    #[test]
    fn the_viewer_places_texts_where_the_export_does() {
        // The viewer draws the cropped picture at some size; the export writes it at another. Both
        // come from `Overlay::place`, so one is the other scaled.
        let t = texts3();
        let s = sources();
        for (aspect, preset) in [(Aspect::Source, Preset::High), (Aspect::Square, Preset::Share), (Aspect::Tall, Preset::Gif)] {
            let mut t = t.clone();
            t.fx.aspect = aspect;
            let (w, h) = out_size(&t, &s, preset);
            // The viewer: the crop of the shown frame, fitted into a 900×500 stage.
            let (cw, ch, _, _) = crop_rect(1280, 720, aspect);
            let k = (900.0 / cw as f64).min(500.0 / ch as f64);
            let (vw, vh) = (cw as f64 * k, ch as f64 * k);
            for o in &t.fx.texts {
                let view = o.place(vw, vh);
                let file = o.place(w as f64, h as f64);
                let scale = w as f64 / vw;
                // Even sizes may round the frame by a pixel: within that.
                let near = |a: f64, b: f64| (a * scale - b).abs() <= 1.0 + b * 0.004;
                assert!(near(view.x, file.x) && near(view.y, file.y) && near(view.font, file.font) && near(view.pad, file.pad), "{aspect:?} {preset:?} {view:?} vs {file:?}");
                assert_eq!(view.ax, file.ax);
                // And the export says exactly those numbers.
                let f = text_filter(o, (w, h), "Inter", t.duration()).unwrap();
                assert!(f.contains(&format!(":x={}", f3(file.x))) && f.contains(&format!(":y_align=font:y={}-(font_a+abs(font_d))/2", f3(file.y))), "{f}");
                assert!(f.contains(&format!(":fontsize={}:", file.font.round() as u32)), "{f}");
            }
        }
    }

    /// Where each puts the baseline for a font with ascent `a` and descent `d` (shares of the em, the
    /// descent as a size) at the anchor `y` with font size `font`.
    fn baselines(y: f64, font: f64, a: f64, d: f64) -> (f64, f64) {
        // The viewer: a line box TEXT_LINE × font tall centred on y; the glyphs' ascent + descent in
        // the middle of it (how gpui lays out a line), so the baseline is the ascent below that.
        let lh = font * crate::view::TEXT_LINE as f64;
        let top = y - lh / 2.0;
        let viewer = top + (lh - (a + d) * font) / 2.0 + a * font;
        // The export: `y_align=font` puts the top of the font's ascent at drawtext's y; descent may
        // come signed either way.
        let expr = text_y(y);
        let at = expr.trim_start_matches("y_align=font:y=").split('-').next().unwrap().parse::<f64>().unwrap();
        assert!(expr.ends_with("-(font_a+abs(font_d))/2"), "{expr}");
        for font_d in [-d * font, d * font] {
            let export = at - (a * font + f64::abs(font_d)) / 2.0 + a * font;
            assert!((export - viewer).abs() < 1e-9, "{export} vs {viewer}");
        }
        (viewer, at - (a * font + d * font) / 2.0 + a * font)
    }

    #[test]
    fn the_weight_reaches_fontconfig() {
        // The family alone in `font`; the weight as a fontconfig pattern in `fontfile` (its colon
        // escaped for both levels, like a text's).
        assert_eq!(font_pattern("Geist", Weight::Bold), r"font=Geist:fontfile=\\:weight=bold");
        assert_eq!(font_pattern("Geist Mono", Weight::Regular), r"font=Geist Mono:fontfile=\\:weight=regular");
        assert_eq!(font_pattern("Inter", Weight::Medium), r"font=Inter:fontfile=\\:weight=medium");
        // A family with a colon cannot add a pattern of its own.
        assert_eq!(font_pattern("A:weight=thin", Weight::Bold), r"font=A\\:weight=thin:fontfile=\\:weight=bold");
        // What fontconfig reads after both levels of unescaping: a pattern with only the weight.
        let f = text_filter(&Overlay::new("x", 0.0, 1.0, 0.5, 0.5), (1280, 720), "Geist", 2.0).unwrap();
        assert!(f.starts_with(r"drawtext=font=Geist:fontfile=\\:weight=medium:text=x:"), "{f}");
    }

    #[test]
    fn preview_and_export_share_the_baseline() {
        // The UI fonts' metrics (ascent, descent per em) and a tall and a squat one: the baseline is
        // the same in both for every font, at every size, whatever the words.
        for (a, d) in [(0.96875, 0.2421875), (1.005, 0.295), (0.8, 0.2), (1.1, 0.4)] {
            for (y, font) in [(612.0, 54.0), (72.0, 36.0), (12.5, 9.0)] {
                let (v, e) = baselines(y, font, a, d);
                assert!((v - (y + (a - d) * font / 2.0)).abs() < 1e-9 && (v - e).abs() < 1e-9);
            }
        }
        // The old centring on the drawn glyphs' height moved with the words: gone.
        let f = text_filter(&Overlay::new("Ag", 0.0, 1.0, 0.5, 0.5), (1280, 720), "Inter", 2.0).unwrap();
        assert!(!f.contains("text_h") && f.contains(":y_align=font:y=360.000-(font_a+abs(font_d))/2:"), "{f}");
    }

    #[test]
    fn crop_is_centred_and_even() {
        assert_eq!(crop_rect(1280, 720, Aspect::Tall), (406, 720, 437, 0));
        assert_eq!(crop_rect(1280, 720, Aspect::Square), (720, 720, 280, 0));
        assert_eq!(crop_rect(720, 1280, Aspect::Wide), (720, 406, 0, 437));
        assert_eq!(crop_rect(1280, 720, Aspect::Wide), (1280, 720, 0, 0));
        assert_eq!(crop_rect(1280, 720, Aspect::Source), (1280, 720, 0, 0));
    }

    #[test]
    fn sizes_follow_the_preset() {
        let mut t = two_clips();
        let s = sources();
        assert_eq!(out_size(&t, &s, Preset::High), (1280, 720));
        assert_eq!(out_size(&t, &s, Preset::Share), (1280, 720));
        assert_eq!(out_size(&t, &s, Preset::Gif), (480, 270));
        t.fx.rotate = 90;
        assert_eq!(out_size(&t, &s, Preset::High), (720, 1280));
        t.fx.aspect = Aspect::Square;
        assert_eq!(out_size(&t, &s, Preset::Gif), (480, 480));
    }

    #[test]
    fn share_golden() {
        let t = two_clips();
        let a = encode_argv(&t, &sources(), Preset::Share, Encoder::X264, "Inter", &out());
        assert_eq!(
            a.join(" "),
            "-hide_banner -nostdin -n -loglevel error -progress pipe:1 -nostats -stats_period 0.25 \
             -ss 1.000 -t 3.000 -i file:/home/u/Videos/a.mp4 -ss 0.500 -t 2.000 -i file:/home/u/Videos/b.mp4 \
             -filter_complex \
             [0:v:0]setpts=PTS-STARTPTS,scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30/1,format=yuv420p[v0];\
             [0:a:0]asetpts=PTS-STARTPTS,aformat=sample_rates=48000:channel_layouts=stereo,apad,atrim=duration=3.000[a0];\
             [1:v:0]setpts=(PTS-STARTPTS)/2.000,scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30/1,format=yuv420p[v1];\
             anullsrc=r=48000:cl=stereo,atrim=duration=1.000[a1];\
             [v0][a0][v1][a1]concat=n=2:v=1:a=1[vc][ac];\
             [vc]null[vout];\
             [ac]anull[aout] \
             -map [vout] -map [aout] -c:v libx264 -preset veryfast -crf 23 -c:a aac -b:a 160k -movflags +faststart file:/home/u/Videos/a-cut.mp4"
        );
    }

    #[test]
    fn high_with_every_effect_golden() {
        let mut t = Timeline::new();
        t.add(0, 0.0, 6.0, 1.0);
        t.fx = Fx { aspect: Aspect::Tall, rotate: 180, fade_in: 0.5, fade_out: 1.0, texts: Vec::new(), sound: Sound::Keep };
        t.add_text(Overlay::new("It's 5:00", 1.0, 3.0, 0.5, 0.85));
        let g = filtergraph(&t, &sources(), Preset::High, Encoder::X264, "Inter");
        assert_eq!(
            g,
            "[0:v:0]setpts=PTS-STARTPTS,hflip,vflip,crop=406:720:437:0,scale=406:720:force_original_aspect_ratio=decrease,pad=406:720:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=30/1,format=yuv420p[v0];\
             [0:a:0]asetpts=PTS-STARTPTS,aformat=sample_rates=48000:channel_layouts=stereo,apad,atrim=duration=6.000[a0];\
             [v0][a0]concat=n=1:v=1:a=1[vc][ac];\
             [vc]drawtext=font=Inter:fontfile=\\\\:weight=medium:text=It\\\\\\'s 5\\\\:00:expansion=none:fontsize=30:fontcolor=0xffffff:x=203.000-text_w/2:y_align=font:y=612.000-(font_a+abs(font_d))/2\
             :enable=between(t\\,1.000\\,4.000):alpha=min(min(1\\,(t-1.000)/0.300)\\,(4.000-t)/0.300),\
             fade=t=in:st=0.000:d=0.500,fade=t=out:st=5.000:d=1.000[vout];\
             [ac]afade=t=in:st=0.000:d=0.500,afade=t=out:st=5.000:d=1.000[aout]"
        );
        let a = encode_argv(&t, &sources(), Preset::High, Encoder::X264, "Inter", &out());
        assert!(a.join(" ").ends_with("-map [vout] -map [aout] -c:v libx264 -preset slow -crf 17 -c:a aac -b:a 256k -movflags +faststart file:/home/u/Videos/a-cut.mp4"));
    }

    #[test]
    fn hardware_encoders_golden() {
        let t = two_clips();
        let nv = encode_argv(&t, &sources(), Preset::Share, Encoder::Nvenc, "Inter", &out()).join(" ");
        assert!(nv.contains("-c:v h264_nvenc -preset p4 -rc vbr -cq 23 -b:v 0 -c:a aac"), "{nv}");
        let va = encode_argv(&t, &sources(), Preset::High, Encoder::Vaapi, "Inter", &out());
        assert_eq!(&va[10..12], &["-vaapi_device".to_string(), VAAPI_DEVICE.to_string()]);
        let va = va.join(" ");
        assert!(va.contains("[vc]format=nv12,hwupload[vout]"), "{va}");
        assert!(va.contains("-c:v h264_vaapi -qp 18 -c:a aac -b:a 256k"), "{va}");
    }

    #[test]
    fn gif_golden() {
        let mut t = two_clips();
        t.fx.fade_in = 1.0;
        let a = encode_argv(&t, &sources(), Preset::Gif, Encoder::Nvenc, "Inter", &PathBuf::from("/v/a-cut.gif")).join(" ");
        assert_eq!(
            a,
            "-hide_banner -nostdin -n -loglevel error -progress pipe:1 -nostats -stats_period 0.25 \
             -ss 1.000 -t 3.000 -i file:/home/u/Videos/a.mp4 -ss 0.500 -t 2.000 -i file:/home/u/Videos/b.mp4 \
             -filter_complex \
             [0:v:0]setpts=PTS-STARTPTS,scale=480:270:force_original_aspect_ratio=decrease,pad=480:270:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=15[v0];\
             [1:v:0]setpts=(PTS-STARTPTS)/2.000,scale=480:270:force_original_aspect_ratio=decrease,pad=480:270:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=15[v1];\
             [v0][v1]concat=n=2:v=1:a=0[vc];\
             [vc]fade=t=in:st=0.000:d=1.000,split[g0][g1];\
             [g0]palettegen=stats_mode=diff[pal];\
             [g1][pal]paletteuse=dither=bayer:bayer_scale=5[vout] \
             -map [vout] -loop 0 file:/v/a-cut.gif"
        );
    }

    #[test]
    fn audio_only_golden() {
        let mut t = two_clips();
        t.clips[1].speed = 1.0;
        t.fx.sound = Sound::Replace(PathBuf::from("/m/song.mp3"));
        t.fx.fade_out = 0.5;
        let a = encode_argv(&t, &sources(), Preset::Audio, Encoder::Vaapi, "Inter", &PathBuf::from("/v/a-cut.m4a")).join(" ");
        assert_eq!(
            a,
            "-hide_banner -nostdin -n -loglevel error -progress pipe:1 -nostats -stats_period 0.25 \
             -ss 1.000 -t 3.000 -i file:/home/u/Videos/a.mp4 -ss 0.500 -t 2.000 -i file:/home/u/Videos/b.mp4 -i file:/m/song.mp3 \
             -filter_complex \
             [2:a:0]asetpts=PTS-STARTPTS,aformat=sample_rates=48000:channel_layouts=stereo,apad,atrim=duration=5.000,afade=t=out:st=4.500:d=0.500[aout] \
             -map [aout] -vn -c:a aac -b:a 192k -movflags +faststart file:/v/a-cut.m4a"
        );
    }

    #[test]
    fn muted_share_has_no_sound() {
        let mut t = two_clips();
        t.fx.sound = Sound::Mute;
        let a = encode_argv(&t, &sources(), Preset::Share, Encoder::X264, "Inter", &out()).join(" ");
        assert!(a.contains("[v0][v1]concat=n=2:v=1:a=0[vc];[vc]null[vout] -map [vout] -c:v libx264"), "{a}");
        assert!(!a.contains("aout") && !a.contains("-c:a"));
    }

    #[test]
    fn refusals() {
        let s = sources();
        assert_eq!(refuse(&Timeline::new(), &s, Preset::Share), Some("nothing_to_export"));
        let mut t = Timeline::new();
        t.add(1, 0.0, 4.0, 1.0);
        assert_eq!(refuse(&t, &s, Preset::Audio), Some("no_sound"));
        t.fx.sound = Sound::Replace("/m/x.mp3".into());
        assert_eq!(refuse(&t, &s, Preset::Audio), None);
        assert_eq!(refuse(&two_clips(), &s, Preset::Gif), None);
    }

    #[test]
    fn stream_copy_eligibility() {
        let s = sources();
        let keys = vec![vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0], vec![0.0, 2.0]];
        let mut t = Timeline::new();
        t.add(0, 1.0, 2.5, 1.0);
        t.add(0, 3.0, 6.0, 1.0);
        assert_eq!(copy_check(&t, &s, &keys, Preset::Share), Ok(()));
        assert_eq!(copy_check(&t, &s, &keys, Preset::Gif), Err("copy_preset"));
        // A cut inside a GOP needs a re-encode; half a frame off is still the keyframe.
        let mut off = t.clone();
        off.clips[1].src_in = 3.5;
        assert_eq!(copy_check(&off, &s, &keys, Preset::Share), Err("copy_keyframe"));
        off.clips[1].src_in = 3.01;
        assert_eq!(copy_check(&off, &s, &keys, Preset::High), Ok(()));
        // Unknown keyframes: only clips from the start qualify.
        assert_eq!(copy_check(&t, &s, &[], Preset::Share), Err("copy_keyframe"));
        let mut fx = t.clone();
        fx.fx.fade_in = 1.0;
        assert_eq!(copy_check(&fx, &s, &keys, Preset::Share), Err("copy_effects"));
        let mut mute = t.clone();
        mute.fx.sound = Sound::Mute;
        assert_eq!(copy_check(&mute, &s, &keys, Preset::Share), Ok(()));
        let mut sp = t.clone();
        sp.clips[0].speed = 2.0;
        assert_eq!(copy_check(&sp, &s, &keys, Preset::Share), Err("copy_speed"));
        let mut mixed = t.clone();
        mixed.add(1, 0.0, 2.0, 1.0);
        assert_eq!(copy_check(&mixed, &s, &keys, Preset::Share), Err("copy_mixed"));
        assert_eq!(copy_ext(&s[0]), "mp4");
    }

    #[test]
    fn copy_argv_golden() {
        let s = sources();
        let mut t = Timeline::new();
        t.add(0, 2.0, 5.0, 1.0);
        assert_eq!(
            copy_argv(&t, &s, None, &out()).join(" "),
            "-hide_banner -nostdin -n -loglevel error -progress pipe:1 -nostats -stats_period 0.25 -ss 2.000 -i file:/home/u/Videos/a.mp4 -t 3.000 \
             -map 0:v:0 -map 0:a:0? -c copy -avoid_negative_ts make_zero -movflags +faststart file:/home/u/Videos/a-cut.mp4"
        );
        t.add(0, 0.0, 1.0, 1.0);
        t.fx.sound = Sound::Mute;
        assert_eq!(
            copy_argv(&t, &s, Some(Path::new("/tmp/l.ffconcat")), &PathBuf::from("/v/x.mkv")).join(" "),
            "-hide_banner -nostdin -n -loglevel error -progress pipe:1 -nostats -stats_period 0.25 -f concat -safe 0 -i file:/tmp/l.ffconcat \
             -map 0:v:0 -c copy -avoid_negative_ts make_zero -an file:/v/x.mkv"
        );
    }

    #[test]
    fn concat_list_quotes_paths() {
        let mut s = sources();
        s[0].path = PathBuf::from("/v/it's.mp4");
        let mut t = Timeline::new();
        t.add(0, 1.0, 2.0, 1.0);
        t.add(1, 0.0, 4.0, 1.0);
        assert_eq!(concat_list(&t, &s), "ffconcat version 1.0\nfile '/v/it'\\''s.mp4'\ninpoint 1.000\noutpoint 2.000\nfile '/home/u/Videos/b.mp4'\ninpoint 0.000\noutpoint 4.000\n");
    }

    #[test]
    fn out_paths_are_numbered_and_fall_back_to_videos() {
        let dir = std::env::temp_dir().join("os-cut-out-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("beach.mov");
        assert_eq!(out_path(&src, "mp4", Path::new("/v")), dir.join("beach-cut.mp4"));
        std::fs::write(dir.join("beach-cut.mp4"), b"").unwrap();
        assert_eq!(out_path(&src, "mp4", Path::new("/v")), dir.join("beach-cut-2.mp4"));
        assert_eq!(out_path(Path::new("/proc/nope/x.mp4"), "gif", Path::new("/v")), PathBuf::from("/v/x-cut.gif"));
    }
}

/// Writes the argv of every preset for the test clips (`OS_CUT_DUMP=<dir>`, `OS_CUT_CLIPS=<dir>`),
/// to run them through a real ffmpeg by hand: `cargo test dump_argv -- --ignored`.
#[cfg(test)]
mod dump {
    use super::*;
    use crate::probe::tests::fixture;

    #[test]
    #[ignore]
    fn dump_argv() {
        let Some(dir) = std::env::var_os("OS_CUT_DUMP").map(PathBuf::from) else {
            return;
        };
        let clips = std::env::var("OS_CUT_CLIPS").unwrap_or_default();
        let mut s = vec![fixture("a"), fixture("b")];
        s[0].path = PathBuf::from(format!("{clips}/a.mp4"));
        s[1].path = PathBuf::from(format!("{clips}/b.mp4"));
        let mut t = Timeline::new();
        t.add(0, 1.0, 4.0, 1.0);
        t.add(1, 0.5, 2.5, 2.0);
        let o = |n: &str| PathBuf::from(format!("{clips}/out-{n}"));
        let mut lines = vec![
            encode_argv(&t, &s, Preset::Share, Encoder::X264, "Inter", &o("share.mp4")),
            encode_argv(&t, &s, Preset::Share, Encoder::Nvenc, "Inter", &o("nvenc.mp4")),
            encode_argv(&t, &s, Preset::Gif, Encoder::X264, "Inter", &o("anim.gif")),
        ];
        let mut fx = t.clone();
        fx.fx.aspect = Aspect::Tall;
        fx.fx.rotate = 90;
        fx.fx.fade_in = 0.5;
        fx.fx.fade_out = 1.0;
        fx.add_text(Overlay::new("It's 5:00, [ok]; 100% \\ done", 0.5, 2.0, 0.5, 0.85));
        let mut b = Overlay::new("C:\\path 'quoted' %{pts}", 1.0, 2.0, 0.05, 0.1);
        (b.align, b.plate, b.weight) = (Align::Left, true, Weight::Bold);
        fx.add_text(b);
        lines.push(encode_argv(&fx, &s, Preset::High, Encoder::X264, "Inter", &o("high.mp4")));
        let mut au = t.clone();
        au.fx.sound = Sound::Replace(s[0].path.clone());
        lines.push(encode_argv(&au, &s, Preset::Audio, Encoder::X264, "Inter", &o("sound.m4a")));
        let mut cp = Timeline::new();
        cp.add(0, 2.0, 4.5, 1.0);
        lines.push(copy_argv(&cp, &s, None, &o("copy1.mp4")));
        cp.add(0, 0.0, 1.0, 1.0);
        let list = PathBuf::from(format!("{clips}/list.ffconcat"));
        std::fs::write(dir.join("clips/list.ffconcat"), concat_list(&cp, &s)).unwrap();
        lines.push(copy_argv(&cp, &s, Some(&list), &o("copy2.mp4")));
        let text: Vec<String> = lines.iter().map(|a| serde_json::to_string(a).unwrap()).collect();
        std::fs::write(dir.join("argv.jsonl"), text.join("\n") + "\n").unwrap();
    }
}
