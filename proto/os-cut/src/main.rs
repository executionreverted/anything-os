//! os-cut: the OS video editor, the simple case done well. One main track of clips and an audio
//! track under it, over ffmpeg: open clips (a file, a drop from os-files, "Open with"), trim, split,
//! reorder and delete them, set a speed, crop to an aspect, turn, fade, put texts over the picture,
//! mute or replace the sound, and export (Share, High quality, GIF, Audio only), losslessly when the
//! cut allows it. The agent can propose a cut as an edit list (editlist.rs; os-mcp `video_edit` opens
//! one here with `--edits`).
//!
//! Everything heavy runs off the UI thread in ffmpeg / ffprobe subprocesses with argv vectors
//! (probe.rs, media.rs, export.rs): the probe, keyframes, the filmstrip thumbnails, the waveform,
//! preview frames (keyframe seeks while scrubbing, the exact frame when the playhead rests),
//! playback (raw BGRA frames paced by the clock; the sound played by ffmpeg to PulseAudio, started
//! with the picture: close, not sample-locked) and the export (graph.rs builds its argv).
//!
//! Keys: Space play/pause, J K L shuttle, ← → a frame (Shift: a second), Home/End, I / O marks,
//! X clear marks, S split, Delete delete (the clip, or the marked range), Alt+← → move the clip,
//! Ctrl+Z / Ctrl+Shift+Z undo/redo, N snapping, + − 0 zoom, E export (in its sheet: 1-4 pick, Enter
//! exports), A ask the agent, Ctrl+O open, F11 fullscreen, ? the key map, Esc closes a sheet. The tool
//! rail (tools.rs): V select (its edges trim the clip alone), B blade, R ripple trim (what follows,
//! texts and marks too, moves with the edit), C frame, T text (and a new text each press),
//! P rate stretch, F fades. A selected text (texts.rs): arrows nudge it, Enter edits it, Ctrl+D
//! copies it, Delete removes it, Esc lets it go.
#[path = "../../os-files/src/fsops.rs"]
#[allow(dead_code)]
mod fsops;

mod bridge;
#[allow(dead_code)]
mod editlist;
mod export;
mod graph;
mod i18n;
mod media;
mod model;
mod probe;
mod texts;
#[cfg(test)]
mod shot;
mod timeline;
mod tools;
mod view;

use gpui::{prelude::*, px, App, Bounds, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Pixels, RenderImage, TitlebarOptions, Window, WindowBounds, WindowOptions};
use graph::{Encoder, Preset};
use i18n::t;
use model::{Aspect, Doc, Sound, Timeline};
use os_ui::input::{TextInput, TextInputEvent};
use os_ui::motion::{Animated, Clock, Presence, Preset as Motion, Spring};
use probe::Probe;
use tools::Tool;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Preview frames are decoded to fit this box (the stage scales them).
const PREVIEW_MAX: (u32, u32) = (960, 960);
/// Filmstrip thumbnails are this tall (two device pixels per point on a HiDPI track).
const THUMB_H: u32 = 96;
/// Snapping reach, in pixels on the timeline.
const SNAP_PX: f32 = 8.0;
const ZOOM_MAX: f32 = 64.0;

/// One opened file and what was learned about it.
pub struct Source {
    pub probe: Probe,
    pub keys: Vec<f64>,
    pub thumb_times: Vec<f64>,
    pub thumbs: Vec<Option<Arc<RenderImage>>>,
    pub thumb_dims: (u32, u32),
    /// None until read; empty when there is no sound.
    pub wave: Option<Vec<u8>>,
}

impl Source {
    fn new(probe: Probe) -> Self {
        let (times, _) = media::thumb_times(probe.duration);
        let dims = media::fit_dims(probe.display(), 0, (THUMB_H * 4, THUMB_H));
        let n = times.len();
        Self { probe, keys: Vec::new(), thumb_times: times, thumbs: vec![None; n], thumb_dims: dims, wave: None }
    }

    /// The loaded thumbnail nearest source time `t`.
    pub fn thumb_at(&self, t: f64) -> Option<Arc<RenderImage>> {
        let mut best: Option<(f64, &Arc<RenderImage>)> = None;
        for (tt, th) in self.thumb_times.iter().zip(&self.thumbs) {
            if let Some(th) = th {
                let d = (tt - t).abs();
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, th));
                }
            }
        }
        best.map(|(_, th)| th.clone())
    }
}

/// The picture on the stage.
pub struct Shown {
    pub image: Arc<RenderImage>,
    pub dims: (u32, u32),
    /// A decoded frame (dropped from the GPU when replaced), not a cached thumbnail.
    pub owned: bool,
}

pub struct Playing {
    stream: media::Stream,
    sound: Option<media::Sound>,
    /// Timeline time at `started`.
    from: f64,
    /// Set by the first frame, so the clock waits for ffmpeg to start.
    started: Option<Instant>,
    rate: f64,
    pending: Option<(f64, media::Frame)>,
}

/// Reverse shuttle (J): the playhead runs back through keyframe frames.
pub struct Rewind {
    rate: f64,
    clock: Clock,
}

pub struct Exporting {
    pub preset: Preset,
    pub copy: bool,
    pub progress: Spring,
    pub cancel: Arc<AtomicBool>,
    pub out: PathBuf,
    pub fallback: bool,
}

pub struct Status {
    pub text: String,
    pub bad: bool,
    pub token: u64,
    /// A saved export: the status offers to show it.
    pub file: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    Scrub,
    TrimIn { idx: usize, x0: f32, orig: f64 },
    TrimOut { idx: usize, x0: f32, orig: f64 },
    /// The ripple tool: clip `idx`'s in point (`trim_in`) or out point from `orig` (source seconds);
    /// the later texts and the marks (as they were, `marks`) move with the change.
    Ripple { idx: usize, trim_in: bool, x0: f32, orig: f64, marks: (Option<f64>, Option<f64>) },
    Move { id: u64, x0: f32, x: f32, moved: bool },
    /// Rate stretch (the speed tool): the clip's right edge, its source length fixed.
    Stretch { idx: usize, x0: f32, len0: f64 },
    /// The fade tool: the fade in (true) or out being dragged.
    Fade { fade_in: bool },
    /// A text's clip on the title lane: its body moves it in time, its edges trim its start or end.
    TextTime { id: u64, edge: TextEdge, x0: f32, start0: f64, end0: f64 },
    /// A text dragged on the viewer: from where the press was (window px), its anchor then and its
    /// box then (shares of the picture: left, top, width, height).
    ViewMove { id: u64, p0: (f32, f32), pos0: (f64, f64), box0: [f64; 4], moved: bool },
    /// A text's corner handle: its size follows the pointer's distance from the box's middle.
    ViewScale { id: u64, centre: (f32, f32), d0: f32, size0: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextEdge {
    Start,
    End,
    Body,
}

/// A video in ~/Videos the empty editor offers to open.
#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub path: PathBuf,
    pub bytes: u64,
    /// Seconds since the Unix epoch it was last changed.
    pub modified: u64,
}

/// The newest videos in `dir` (by change time), at most `n`.
pub fn recent_in(dir: &Path, n: usize) -> Vec<Recent> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<Recent> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| mime_guess::from_path(e.path()).first().is_some_and(|m| m.type_() == "video"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
            Some(Recent { path: e.path(), bytes: meta.len(), modified })
        })
        .collect();
    v.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
    v.truncate(n);
    v
}

/// A clip's place on the timeline, sprung so edits glide (in timeline seconds).
#[derive(Clone, Copy)]
pub struct Place2 {
    pub start: Spring,
    pub len: Spring,
}

pub struct Cut {
    pub focus: FocusHandle,
    pub sources: Vec<Source>,
    pub doc: Doc,
    pub playhead: f64,
    pub marks: (Option<f64>, Option<f64>),
    pub selected: Option<u64>,
    pub snapping: bool,
    pub snap_hit: Option<f64>,
    pub zoom: f32,
    pub view_start: f64,
    pub shown: Option<Shown>,
    frame_busy: bool,
    frame_want: Option<(usize, f64, bool)>,
    pub playing: Option<Playing>,
    pub rewind: Option<Rewind>,
    pub exporting: Option<Exporting>,
    pub encoder: Encoder,
    pub sheet: bool,
    pub sheet_p: Presence,
    pub drag: Option<Drag>,
    pub status: Option<Status>,
    status_token: u64,
    pub stale: Vec<Arc<RenderImage>>,
    pub ask: Entity<TextInput>,
    pub asking: bool,
    /// The shared file picker, while one is open over the window (clips to add, a sound).
    pub picker: Option<Entity<os_picker::Picker>>,
    /// The inspector's field for the selected text's words.
    pub title_input: Entity<TextInput>,
    /// The field on the viewer while a text is edited in place.
    pub inline: Entity<TextInput>,
    /// The text selected (on the viewer or its clip on the title lane).
    pub text_sel: Option<u64>,
    /// The text being edited in place on the viewer.
    pub editing: Option<u64>,
    /// A text just added whose words are not typed yet: a press with the text tool moves it there
    /// instead of adding another.
    pub fresh: Option<u64>,
    /// The picture (inside the crop) on the viewer, in window px, as last painted.
    pub picture: Rc<Cell<Bounds<Pixels>>>,
    /// Each text's words on the viewer, in window px, as last painted.
    pub text_boxes: Rc<std::cell::RefCell<HashMap<u64, Bounds<Pixels>>>>,
    /// The guide lines a dragged text snapped to (shares of the picture).
    pub guides: (Option<f64>, Option<f64>),
    /// The note of an edit list the agent opened here.
    pub agent_note: Option<String>,
    pub places: HashMap<u64, Place2>,
    /// The replacement sound's waveform.
    pub sound_wave: Option<(PathBuf, Vec<u8>)>,
    pub layout_clock: Clock,
    /// Crop mask on the stage (0..1 of the picture: x, y, w, h), sprung between aspects.
    pub crop: [Spring; 4],
    pub crop_clock: Clock,
    pub timeline_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// The tracks' width this frame.
    pub track_w: f32,
    pub loading: usize,
    pub no_sound_said: bool,
    window_title: String,
    /// The tool on the rail.
    pub tool: Tool,
    /// The pointer over the tracks (track x), for the blade's line.
    pub hover_x: Option<f32>,
    /// The preset picked in the export sheet, and the file the last export wrote (the sheet's done state).
    pub sheet_preset: Preset,
    pub saved: Option<PathBuf>,
    /// The key map (`?`).
    pub keymap: bool,
    pub keymap_p: Presence,
    /// Videos the empty editor offers.
    pub recent: Vec<Recent>,
}

fn now_ratio(v: f32) -> Spring {
    Spring::ratio(Motion::Morph, v)
}

impl Cut {
    pub fn new(paths: Vec<PathBuf>, edits: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ask = cx.new(|cx| TextInput::new(cx, t("ph_ask")));
        cx.subscribe_in(&ask, window, |this, _e, ev: &TextInputEvent, window, cx| this.on_ask(ev, window, cx)).detach();
        let title_input = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("ph_title"));
            i.set_single_line(cx);
            i
        });
        cx.subscribe_in(&title_input, window, |this, input, ev: &TextInputEvent, window, cx| match ev {
            TextInputEvent::Submit(_) | TextInputEvent::Cancel => {
                this.end_field(cx);
                window.focus(&this.focus, cx);
            }
            TextInputEvent::Changed => {
                let text = input.read(cx).text().to_string();
                if let Some(id) = this.text_sel {
                    this.type_words(id, text, cx);
                }
            }
            _ => {}
        })
        .detach();
        let inline = cx.new(|cx| {
            let mut i = TextInput::new(cx, t("ph_title"));
            i.set_single_line(cx);
            i
        });
        cx.subscribe_in(&inline, window, |this, input, ev: &TextInputEvent, window, cx| match ev {
            TextInputEvent::Submit(_) | TextInputEvent::Cancel => this.commit_inline(window, cx),
            TextInputEvent::Changed => {
                let text = input.read(cx).text().to_string();
                if let Some(id) = this.editing {
                    if this.tl().text(id).is_some_and(|o| o.text != text) {
                        this.fresh = None;
                    }
                    this.type_words(id, text, cx);
                }
            }
            _ => {}
        })
        .detach();
        // A click elsewhere ends the typing (the field lets go of the keyboard).
        let weak = cx.entity().downgrade();
        title_input.update(cx, |i, _| {
            let weak = weak.clone();
            i.on_blur(move |_, _w, cx| {
                let _ = weak.update(cx, |v, cx| v.end_field(cx));
            })
        });
        inline.update(cx, |i, _| {
            i.on_blur(move |_, w, cx| {
                let _ = weak.update(cx, |v, cx| v.commit_inline(w, cx));
            })
        });
        let mut v = Self {
            focus: cx.focus_handle(),
            sources: Vec::new(),
            doc: Doc::default(),
            playhead: 0.0,
            marks: (None, None),
            selected: None,
            snapping: true,
            snap_hit: None,
            zoom: 1.0,
            view_start: 0.0,
            shown: None,
            frame_busy: false,
            frame_want: None,
            playing: None,
            rewind: None,
            exporting: None,
            encoder: Encoder::X264,
            sheet: false,
            sheet_p: Presence::new(Motion::Pop),
            drag: None,
            status: None,
            status_token: 0,
            stale: Vec::new(),
            ask,
            asking: false,
            picker: None,
            title_input,
            inline,
            text_sel: None,
            editing: None,
            fresh: None,
            picture: Rc::new(Cell::new(Bounds::default())),
            text_boxes: Rc::new(std::cell::RefCell::new(HashMap::new())),
            guides: (None, None),
            agent_note: None,
            places: HashMap::new(),
            sound_wave: None,
            layout_clock: Clock::new(),
            crop: [now_ratio(0.0), now_ratio(0.0), now_ratio(1.0), now_ratio(1.0)],
            crop_clock: Clock::new(),
            timeline_bounds: Rc::new(Cell::new(Bounds::default())),
            track_w: 900.0,
            loading: 0,
            no_sound_said: false,
            window_title: String::new(),
            tool: Tool::Select,
            hover_x: None,
            sheet_preset: Preset::Share,
            saved: None,
            keymap: false,
            keymap_p: Presence::new(Motion::Pop),
            recent: if paths.is_empty() && edits.is_none() && !cfg!(test) { recent_in(&Self::videos_dir(), 5) } else { Vec::new() },
        };
        cx.spawn(async move |this, cx| {
            let enc = cx.background_executor().spawn(async { export::detect_encoder() }).await;
            let _ = this.update(cx, |v, _| v.encoder = enc);
        })
        .detach();
        match edits {
            Some(file) => v.open_edits(file, cx),
            None => v.add_paths(paths, cx),
        }
        v
    }

    // ------------------------------------------------------------------ sources

    /// Probes the files and appends each as a clip.
    pub fn add_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            if path.is_dir() {
                continue;
            }
            self.loading += 1;
            cx.spawn(async move |this, cx| {
                let p = path.clone();
                let r = cx.background_executor().spawn(async move { probe::run(&p) }).await;
                let _ = this.update(cx, |v, cx| {
                    v.loading -= 1;
                    match r {
                        Ok(probe) if probe.video.is_some() => {
                            let i = v.add_source(probe, cx);
                            let dur = v.sources[i].probe.duration;
                            v.doc.edit(|tl| {
                                tl.add(i, 0.0, dur, 1.0);
                                true
                            });
                            v.sync_places(true);
                            v.seek(v.playhead, false, cx);
                        }
                        Ok(_) => v.set_status(format!("{}: {}", t("not_video"), path.display()), true, cx),
                        Err(e) => v.set_status(format!("{}: {e}", t("cant_open")), true, cx),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Opens an edit list (`--edits`): probes its sources, then builds its timeline.
    fn open_edits(&mut self, file: PathBuf, cx: &mut Context<Self>) {
        self.loading += 1;
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
                    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
                    let shape = editlist::parse(&v, None)?;
                    let probes: Vec<Probe> = shape.sources.iter().map(|s| probe::run(Path::new(s))).collect::<Result<_, _>>()?;
                    let durations: Vec<f64> = probes.iter().map(|p| p.duration).collect();
                    let list = editlist::parse(&v, Some(&durations))?;
                    if let editlist::AudioSpec::Replace(p) = &list.audio {
                        probe::checked(Path::new(p))?;
                    }
                    Ok::<_, String>((list, probes))
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.loading -= 1;
                match r {
                    Ok((list, probes)) => {
                        let base = v.sources.len();
                        for p in probes {
                            v.add_source(p, cx);
                        }
                        let mut tl = bridge::timeline_of(&list, &v.sources[base..].iter().map(|s| s.probe.clone()).collect::<Vec<_>>());
                        for c in &mut tl.clips {
                            c.source += base;
                        }
                        v.doc = Doc::new(tl);
                        v.agent_note = Some(if list.note.is_empty() { t("agent_edits").to_string() } else { list.note.clone() });
                        v.sync_places(true);
                        v.sync_crop(true);
                        if let editlist::AudioSpec::Replace(p) = &list.audio {
                            v.load_sound_wave(PathBuf::from(p), cx);
                        }
                        v.seek(0.0, false, cx);
                    }
                    Err(e) => v.set_status(format!("{}: {e}", t("edits_bad")), true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Adds a probed source and starts reading its keyframes, thumbnails and waveform.
    fn add_source(&mut self, probe: Probe, cx: &mut Context<Self>) -> usize {
        let i = self.sources.len();
        let path = probe.path.clone();
        let has_sound = probe.audio.is_some();
        let src = Source::new(probe);
        let (times, dims) = (src.thumb_times.clone(), src.thumb_dims);
        self.sources.push(src);
        let p = path.clone();
        cx.spawn(async move |this, cx| {
            let keys = cx.background_executor().spawn(async move { probe::keyframes(&p) }).await;
            let _ = this.update(cx, |v, _| v.sources[i].keys = keys);
        })
        .detach();
        let p = path.clone();
        cx.spawn(async move |this, cx| {
            let wave = if has_sound { cx.background_executor().spawn(async move { media::waveform(&p) }).await } else { Vec::new() };
            let _ = this.update(cx, |v, cx| {
                v.sources[i].wave = Some(wave);
                cx.notify();
            });
        })
        .detach();
        // Thumbnails one by one (keyframe seeks), so the filmstrip prints in as they come.
        cx.spawn(async move |this, cx| {
            for (k, at) in times.into_iter().enumerate() {
                let argv = media::frame_argv(&path, at, dims, 0, false);
                let f = cx.background_executor().spawn(async move { media::read_frame(&argv, dims) }).await;
                let alive = this.update(cx, |v, cx| {
                    if let Some(f) = f {
                        v.sources[i].thumbs[k] = Some(to_image(f));
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        i
    }

    /// Where the picker remembers its last folders (the clips', the sound's).
    fn picker_memory() -> PathBuf {
        std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp")).join(".local/state/os-cut/picker.json")
    }

    /// Opens the shared picker over the window; `done` gets the paths when some are picked.
    fn pick(&mut self, opts: os_picker::Options, window: &mut Window, cx: &mut Context<Self>, done: impl Fn(&mut Self, Vec<PathBuf>, &mut Context<Self>) + 'static) {
        self.picker = Some(os_picker::open(opts, window, cx, move |this: &mut Self, picked, window, cx| {
            this.picker = None;
            if let Some(paths) = picked {
                done(this, paths, cx);
            }
            window.focus(&this.focus, cx);
            cx.notify();
        }));
        cx.notify();
    }

    /// Ctrl+O, Open video, Add clips: video files, several at once.
    pub fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opts = os_picker::Options::open_many().title(t("add")).action(t("add")).filter(os_picker::Filter::videos()).remember(Self::picker_memory(), "video");
        self.pick(opts, window, cx, |v, paths, cx| v.add_paths(paths, cx));
    }

    pub fn prompt_sound(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opts = os_picker::Options::open().filter(os_picker::Filter::audio()).remember(Self::picker_memory(), "sound");
        self.pick(opts, window, cx, |v, paths, cx| v.replace_sound(paths, cx));
    }

    fn replace_sound(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Some(p) = paths.into_iter().next() else {
                return;
            };
            let r = cx.background_executor().spawn(async move { probe::run(&p).and_then(|pr| if pr.audio.is_some() { Ok(pr) } else { Err("no sound in this file".into()) }) }).await;
            let _ = this.update(cx, |v, cx| match r {
                Ok(pr) => {
                    let path = pr.path.clone();
                    v.load_sound_wave(path.clone(), cx);
                    v.edit(
                        |tl| {
                            tl.fx.sound = Sound::Replace(path);
                            true
                        },
                        cx,
                    );
                }
                Err(e) => v.set_status(format!("{}: {e}", t("cant_open")), true, cx),
            });
        })
        .detach();
    }

    /// Reads the waveform of a replacement sound (drawn under the cut).
    fn load_sound_wave(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.sound_wave.as_ref().is_some_and(|(p, _)| *p == path) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let wave = cx.background_executor().spawn(async move { media::waveform(&p) }).await;
            let _ = this.update(cx, |v, cx| {
                v.sound_wave = Some((path, wave));
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------------ edits

    pub fn tl(&self) -> &Timeline {
        &self.doc.tl
    }

    /// One undoable edit, then the timeline springs and the preview follow.
    pub fn edit(&mut self, f: impl FnOnce(&mut Timeline) -> bool, cx: &mut Context<Self>) -> bool {
        let changed = self.doc.edit(f);
        if changed {
            self.after_change(cx);
        }
        changed
    }

    fn after_change(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        self.sync_places(false);
        self.sync_crop(false);
        self.playhead = self.playhead.clamp(0.0, self.tl().duration());
        if let Some(id) = self.selected {
            if self.tl().find(id).is_none() {
                self.selected = None;
            }
        }
        self.forget_gone_texts();
        self.seek(self.playhead, false, cx);
        cx.notify();
    }

    /// Lets go of texts that are no longer on the cut (an undo, a delete).
    fn forget_gone_texts(&mut self) {
        let kept = |id: Option<u64>, tl: &Timeline| id.filter(|id| tl.text(*id).is_some());
        self.text_sel = kept(self.text_sel, &self.doc.tl);
        self.editing = kept(self.editing, &self.doc.tl);
        self.fresh = kept(self.fresh, &self.doc.tl);
    }

    /// The springs follow the timeline (`snap`: no glide, as for a direct drag).
    pub fn sync_places(&mut self, snap: bool) {
        let tl = &self.doc.tl;
        let starts = tl.starts();
        let reduce = os_ui::motion::mode().reduce;
        let mut next = HashMap::new();
        for (c, s) in tl.clips.iter().zip(starts) {
            let mut p = self.places.get(&c.id).copied().unwrap_or(Place2 { start: Spring::new(Motion::Layout, s as f32, 0.0005), len: Spring::new(Motion::Layout, c.len() as f32, 0.0005) });
            if snap || reduce {
                p.start.snap(s as f32);
                p.len.snap(c.len() as f32);
            } else {
                p.start.to(s as f32);
                p.len.to(c.len() as f32);
            }
            next.insert(c.id, p);
        }
        self.places = next;
    }

    pub fn sync_crop(&mut self, snap: bool) {
        let target = self.crop_target();
        let reduce = os_ui::motion::mode().reduce;
        for (s, v) in self.crop.iter_mut().zip(target) {
            if snap || reduce {
                s.snap(v);
            } else {
                s.to(v);
            }
        }
    }

    /// The crop as shares of the turned picture.
    fn crop_target(&self) -> [f32; 4] {
        let dims = self.shown.as_ref().map(|s| s.dims).or_else(|| self.current_source().map(|s| media::fit_dims(s.probe.display(), self.tl().fx.rotate, PREVIEW_MAX)));
        let Some((w, h)) = dims.filter(|(w, h)| *w > 0 && *h > 0) else {
            return [0.0, 0.0, 1.0, 1.0];
        };
        let (cw, ch, x, y) = graph::crop_rect(w, h, self.tl().fx.aspect);
        [x as f32 / w as f32, y as f32 / h as f32, cw as f32 / w as f32, ch as f32 / h as f32]
    }

    /// The clip edits act on: the selected one, else the one under the playhead.
    pub fn target_clip(&self) -> Option<usize> {
        self.selected.and_then(|id| self.tl().find(id)).or_else(|| self.tl().locate(self.playhead).map(|(i, _)| i))
    }

    pub fn current_source(&self) -> Option<&Source> {
        self.tl().source_at(self.playhead).and_then(|(s, _)| self.sources.get(s))
    }

    pub fn split(&mut self, cx: &mut Context<Self>) {
        let at = self.playhead;
        if !self.edit(|tl| tl.split(at), cx) {
            self.set_status(t("split_here"), false, cx);
        }
    }

    /// Deletes the selected text, else the marked range when both marks are set, else the target clip.
    pub fn delete(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.text_sel {
            self.delete_text(id, cx);
            return;
        }
        if let (Some(a), Some(b)) = self.marks {
            if self.edit(|tl| tl.delete_range(a, b), cx) {
                self.marks = (None, None);
                self.playhead = a.min(b).min(self.tl().duration());
                self.seek(self.playhead, false, cx);
            }
            return;
        }
        if let Some(i) = self.target_clip() {
            self.edit(|tl| tl.delete(i), cx);
            self.selected = None;
        }
    }

    pub fn move_selected(&mut self, d: i64, cx: &mut Context<Self>) {
        let Some(i) = self.target_clip() else { return };
        let to = (i as i64 + d).max(0) as usize;
        let id = self.tl().clips[i].id;
        if self.edit(|tl| tl.move_clip(i, to), cx) {
            self.selected = Some(id);
            // The playhead stays on the clip it was on.
            if let Some(j) = self.tl().find(id) {
                self.playhead = self.tl().starts()[j];
                self.seek(self.playhead, false, cx);
            }
        }
    }

    pub fn set_speed(&mut self, s: f64, cx: &mut Context<Self>) {
        if let Some(i) = self.target_clip() {
            self.edit(|tl| tl.set_speed(i, s), cx);
        }
    }

    pub fn set_aspect(&mut self, a: Aspect, cx: &mut Context<Self>) {
        self.edit(
            |tl| {
                tl.fx.aspect = a;
                true
            },
            cx,
        );
    }

    pub fn rotate(&mut self, cx: &mut Context<Self>) {
        self.edit(
            |tl| {
                tl.fx.rotate = (tl.fx.rotate + 90) % 360;
                true
            },
            cx,
        );
    }

    pub fn set_fade(&mut self, which_in: bool, secs: f64, cx: &mut Context<Self>) {
        self.edit(
            |tl| {
                let (fi, fo) = if which_in { (secs, tl.fx.fade_out) } else { (tl.fx.fade_in, secs) };
                tl.set_fades(fi, fo)
            },
            cx,
        );
    }

    pub fn set_sound(&mut self, s: Sound, cx: &mut Context<Self>) {
        self.edit(
            |tl| {
                tl.fx.sound = s;
                true
            },
            cx,
        );
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc.undo() {
            self.after_change(cx);
            self.refresh_title_input(window, cx);
        }
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc.redo() {
            self.after_change(cx);
            self.refresh_title_input(window, cx);
        }
    }

    pub fn mark(&mut self, out: bool, cx: &mut Context<Self>) {
        if out {
            self.marks.1 = Some(self.playhead);
        } else {
            self.marks.0 = Some(self.playhead);
        }
        cx.notify();
    }

    pub fn clear_marks(&mut self, cx: &mut Context<Self>) {
        if self.marks != (None, None) {
            self.marks = (None, None);
            self.set_status(t("marks_cleared"), false, cx);
        }
    }

    pub fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.tool = tool;
        self.hover_x = None;
        cx.notify();
    }

    pub fn toggle_snapping(&mut self, cx: &mut Context<Self>) {
        self.snapping = !self.snapping;
        cx.notify();
    }

    // ------------------------------------------------------------------ the playhead and the picture

    /// Snapping targets: the cuts, the marks, the texts' ends and (for a drag) the playhead.
    pub fn snap_targets(&self, with_playhead: bool) -> Vec<f64> {
        self.snap_targets_but(with_playhead, None)
    }

    /// The same without one text's own ends (the one being dragged).
    pub fn snap_targets_but(&self, with_playhead: bool, text: Option<u64>) -> Vec<f64> {
        let mut v = self.tl().edges();
        v.extend(self.marks.0);
        v.extend(self.marks.1);
        if with_playhead {
            v.push(self.playhead);
        }
        for o in self.tl().fx.texts.iter().filter(|o| Some(o.id) != text) {
            v.push(o.start);
            v.push(o.end());
        }
        v
    }

    pub fn frame_secs(&self) -> f64 {
        self.current_source().map_or(1.0 / 30.0, |s| s.probe.frame())
    }

    /// Moves the playhead and shows its picture: the nearest thumbnail at once, then the frame
    /// (the keyframe while `scrubbing`, else the exact one).
    pub fn seek(&mut self, t: f64, scrubbing: bool, cx: &mut Context<Self>) {
        let dur = self.tl().duration();
        self.playhead = t.clamp(0.0, dur.max(0.0));
        self.keep_in_view();
        let Some((s, src_t)) = self.tl().source_at(self.playhead) else {
            if let Some(old) = self.shown.take() {
                if old.owned {
                    self.stale.push(old.image);
                }
            }
            cx.notify();
            return;
        };
        if self.tl().fx.rotate == 0 && self.playing.is_none() {
            if let Some(th) = self.sources.get(s).and_then(|src| src.thumb_at(src_t)) {
                let dims = self.sources[s].thumb_dims;
                // Only when nothing exact is up yet or while scrubbing: never replace a good frame with a blur.
                if scrubbing || self.shown.is_none() {
                    self.show(Shown { image: th, dims, owned: false });
                }
            }
        }
        self.frame_want = Some((s, src_t, !scrubbing));
        if !self.frame_busy {
            self.pump_frame(cx);
        }
        cx.notify();
    }

    fn show(&mut self, s: Shown) {
        if let Some(old) = self.shown.replace(s) {
            if old.owned {
                self.stale.push(old.image);
            }
        }
    }

    fn pump_frame(&mut self, cx: &mut Context<Self>) {
        let Some((s, t, exact)) = self.frame_want.take() else {
            return;
        };
        let Some(src) = self.sources.get(s) else {
            return;
        };
        let rotate = self.tl().fx.rotate;
        let dims = media::fit_dims(src.probe.display(), rotate, PREVIEW_MAX);
        let argv = media::frame_argv(&src.probe.path, t, dims, rotate, exact);
        self.frame_busy = true;
        cx.spawn(async move |this, cx| {
            let f = cx.background_executor().spawn(async move { media::read_frame(&argv, dims) }).await;
            let _ = this.update(cx, |v, cx| {
                v.frame_busy = false;
                if let Some(f) = f {
                    if v.playing.is_none() {
                        let dims = (f.w, f.h);
                        v.show(Shown { image: to_image(f), dims, owned: true });
                        v.sync_crop(v.crop[2].get() == 0.0);
                    }
                }
                v.pump_frame(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn step_frames(&mut self, n: f64, cx: &mut Context<Self>) {
        self.stop(cx);
        let t = self.playhead + n * self.frame_secs();
        self.seek(t, false, cx);
    }

    pub fn keep_in_view(&mut self) {
        let w = self.track_w.max(1.0) as f64;
        let pps = self.pps(w as f32) as f64;
        let span = w / pps;
        let dur = self.tl().duration();
        if self.playhead < self.view_start {
            self.view_start = self.playhead;
        } else if self.playhead > self.view_start + span * 0.92 {
            self.view_start = self.playhead - span * 0.5;
        }
        self.view_start = self.view_start.clamp(0.0, (dur - span).max(0.0));
    }

    /// Pixels per second on a track `w` wide.
    pub fn pps(&self, w: f32) -> f32 {
        let dur = self.tl().duration().max(1.0) as f32;
        w / dur * self.zoom
    }

    pub fn set_zoom(&mut self, z: f32, cx: &mut Context<Self>) {
        self.zoom = z.clamp(1.0, ZOOM_MAX);
        if self.zoom == 1.0 {
            self.view_start = 0.0;
        }
        self.keep_in_view();
        cx.notify();
    }

    // ------------------------------------------------------------------ playback

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.playing.is_some() || self.rewind.is_some() {
            self.stop(cx);
        } else {
            self.play(1.0, cx);
        }
    }

    /// J K L: L plays forward and doubles to 4×, J the same backwards, K stops.
    pub fn shuttle(&mut self, dir: i32, cx: &mut Context<Self>) {
        match dir {
            0 => self.stop(cx),
            d if d > 0 => {
                let rate = self.playing.as_ref().map_or(1.0, |p| (p.rate * 2.0).min(4.0));
                self.stop(cx);
                self.play(rate, cx);
            }
            _ => {
                let rate = self.rewind.as_ref().map_or(1.0, |r| (r.rate * 2.0).min(4.0));
                self.stop(cx);
                self.rewind = Some(Rewind { rate, clock: Clock::new() });
                cx.notify();
            }
        }
    }

    pub fn play(&mut self, rate: f64, cx: &mut Context<Self>) {
        let dur = self.tl().duration();
        if dur <= 0.0 {
            return;
        }
        if self.playhead >= dur - 0.01 {
            self.playhead = 0.0;
        }
        let tl = self.tl().clone();
        let starts = tl.starts();
        let Some((first, off)) = tl.locate(self.playhead) else {
            return;
        };
        let rotate = tl.fx.rotate;
        let mut segs = Vec::new();
        let mut sound = Vec::new();
        for (i, c) in tl.clips.iter().enumerate().skip(first) {
            let Some(src) = self.sources.get(c.source) else {
                continue;
            };
            let o = if i == first { off } else { 0.0 };
            let src_in = c.source_at(o);
            let src_len = c.src_out - src_in;
            let dims = media::fit_dims(src.probe.display(), rotate, PREVIEW_MAX);
            segs.push(media::Segment::of(&src.probe, src_in, src_len, c.speed, starts[i] + o, dims));
            if matches!(tl.fx.sound, Sound::Keep) {
                sound.push(if src.probe.audio.is_some() { media::Audible::Play { path: src.probe.path.clone(), src_in, src_len, speed: c.speed } } else { media::Audible::Silence(src_len / c.speed) });
            }
        }
        if let Sound::Replace(p) = &tl.fx.sound {
            sound.push(media::Audible::Play { path: p.clone(), src_in: self.playhead, src_len: dur - self.playhead, speed: 1.0 });
        }
        let sound = (rate == 1.0 && !sound.is_empty()).then(|| media::sound(sound));
        self.playing = Some(Playing { stream: media::play(segs, rotate), sound, from: self.playhead, started: None, rate, pending: None });
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let was = self.playing.take().is_some() | self.rewind.take().is_some();
        if was {
            // The exact frame where it stopped.
            self.seek(self.playhead, false, cx);
        }
    }

    /// Advances playback by the clock; called each frame while playing. Returns whether to go on.
    pub fn tick_play(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(r) = self.rewind.as_mut() {
            let dt = r.clock.tick() as f64;
            let t = self.playhead - dt * r.rate;
            if t <= 0.0 {
                self.rewind = None;
                self.seek(0.0, false, cx);
                return false;
            }
            self.seek(t, true, cx);
            return true;
        }
        let dur = self.tl().duration();
        let Some(p) = self.playing.as_mut() else {
            return false;
        };
        let now = Instant::now();
        let mut latest = None;
        let mut ended = false;
        loop {
            let next = match p.pending.take() {
                Some(x) => Some(x),
                None => match p.stream.rx.try_recv() {
                    Ok(x) => Some(x),
                    Err(std::sync::mpsc::TryRecvError::Empty) => None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        ended = true;
                        None
                    }
                },
            };
            let Some((t, f)) = next else { break };
            if p.started.is_none() {
                p.started = Some(now);
                p.from = t;
            }
            let clock = p.from + p.started.map_or(0.0, |s| now.duration_since(s).as_secs_f64()) * p.rate;
            if t <= clock + 0.004 {
                latest = Some((t, f));
            } else {
                p.pending = Some((t, f));
                break;
            }
        }
        let clock = p.started.map(|s| p.from + now.duration_since(s).as_secs_f64() * p.rate);
        let sound_failed = p.sound.as_ref().is_some_and(|s| s.failed.load(Ordering::Relaxed));
        if let Some(c) = clock {
            self.playhead = c.min(dur);
        }
        if let Some((_, f)) = latest {
            let dims = (f.w, f.h);
            self.show(Shown { image: to_image(f), dims, owned: true });
        }
        if sound_failed && !self.no_sound_said {
            self.no_sound_said = true;
            self.set_status(t("no_audio_preview"), false, cx);
        }
        self.keep_in_view();
        let done = self.playhead >= dur - 1e-3 || (ended && self.playing.as_ref().is_some_and(|p| p.pending.is_none()));
        if done {
            self.playing = None;
            self.playhead = self.playhead.min(dur);
            self.seek(self.playhead, false, cx);
            return false;
        }
        true
    }

    // ------------------------------------------------------------------ export

    /// Opens or closes the export sheet. It stays while an export runs (its progress is there).
    pub fn toggle_sheet(&mut self, cx: &mut Context<Self>) {
        if self.sheet && self.exporting.is_some() {
            return;
        }
        if !self.sheet && self.tl().clips.is_empty() {
            return;
        }
        self.sheet = !self.sheet;
        if self.sheet && self.exporting.is_none() {
            self.saved = None;
        }
        cx.notify();
    }

    pub fn close_sheet(&mut self, cx: &mut Context<Self>) {
        if self.exporting.is_none() {
            self.sheet = false;
            cx.notify();
        }
    }

    pub fn toggle_keymap(&mut self, cx: &mut Context<Self>) {
        self.keymap = !self.keymap;
        cx.notify();
    }

    /// What the export sheet would write for `preset`: (dims, fps, sound) of the cut.
    pub fn export_shape(&self) -> ((u32, u32), f64, bool) {
        let first = self.tl().clips.first().and_then(|c| self.sources.get(c.source));
        let dims = first.map(|s| s.probe.display()).unwrap_or((1920, 1080));
        let (cw, ch, _, _) = graph::crop_rect(dims.0.max(2), dims.1.max(2), self.tl().fx.aspect);
        let dims = if self.tl().fx.rotate % 180 == 90 { (ch, cw) } else { (cw, ch) };
        let fps = first.map_or(30.0, |s| s.probe.fps());
        let sound = match &self.tl().fx.sound {
            Sound::Keep => self.tl().clips.iter().any(|c| self.sources.get(c.source).is_some_and(|s| s.probe.audio.is_some())),
            Sound::Mute => false,
            Sound::Replace(_) => true,
        };
        (dims, fps, sound)
    }

    pub fn copy_ok(&self, preset: Preset) -> Result<(), &'static str> {
        let probes: Vec<Probe> = self.sources.iter().map(|s| s.probe.clone()).collect();
        let keys: Vec<Vec<f64>> = self.sources.iter().map(|s| s.keys.clone()).collect();
        graph::copy_check(self.tl(), &probes, &keys, preset)
    }

    pub fn videos_dir() -> PathBuf {
        fsops::home().join("Videos")
    }

    /// Where an export of this kind would be written.
    pub fn out_for(&self, preset: Preset) -> Option<PathBuf> {
        let first = self.tl().clips.first().and_then(|c| self.sources.get(c.source))?;
        let ext = if self.copy_ok(preset).is_ok() { graph::copy_ext(&first.probe) } else { preset.ext() };
        Some(graph::out_path(&first.probe.path, ext, &Self::videos_dir()))
    }

    pub fn start_export(&mut self, preset: Preset, cx: &mut Context<Self>) {
        if self.exporting.is_some() {
            return;
        }
        let probes: Vec<Probe> = self.sources.iter().map(|s| s.probe.clone()).collect();
        if let Some(why) = graph::refuse(self.tl(), &probes, preset) {
            self.set_status(t(why), true, cx);
            return;
        }
        let copy = self.copy_ok(preset).is_ok();
        let Some(out) = self.out_for(preset) else {
            return;
        };
        if let Some(dir) = out.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        self.stop(cx);
        self.saved = None;
        let cancel = Arc::new(AtomicBool::new(false));
        let job = export::Job { tl: self.tl().clone(), sources: probes, preset, encoder: self.encoder, copy, font: os_ui::style::sans().to_string(), out: out.clone() };
        let (tx, rx) = std::sync::mpsc::channel();
        let c = cancel.clone();
        std::thread::spawn(move || export::run(job, c, tx));
        self.exporting = Some(Exporting { preset, copy, progress: Spring::ratio(Motion::Data, 0.0), cancel, out, fallback: false });
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let mut fin = None;
            let mut last = None;
            let mut fallback = false;
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    export::Event::Progress(p) => last = Some(p),
                    export::Event::Fallback => fallback = true,
                    other => fin = Some(other),
                }
            }
            let go_on = this
                .update(cx, |v, cx| {
                    if let Some(e) = v.exporting.as_mut() {
                        if let Some(p) = last {
                            e.progress.to(p);
                        }
                        if fallback {
                            e.fallback = true;
                            e.progress.snap(0.0);
                        }
                    }
                    if fallback {
                        v.set_status(t("fallback"), false, cx);
                    }
                    let done = match fin.take() {
                        Some(export::Event::Done(path)) => {
                            v.exporting = None;
                            v.saved = Some(path.clone());
                            v.set_status_file(format!("{} {}", t("exported"), path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), path, cx);
                            true
                        }
                        Some(export::Event::Failed(e)) => {
                            v.exporting = None;
                            v.set_status(format!("{}: {e}", t("export_failed")), true, cx);
                            true
                        }
                        Some(export::Event::Cancelled) => {
                            v.exporting = None;
                            v.set_status(t("cancelled"), false, cx);
                            true
                        }
                        _ => false,
                    };
                    cx.notify();
                    !done
                })
                .unwrap_or(false);
            if !go_on {
                break;
            }
        })
        .detach();
        cx.notify();
    }

    pub fn cancel_export(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = &self.exporting {
            e.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    // ------------------------------------------------------------------ the agent

    pub fn begin_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tl().clips.is_empty() {
            return;
        }
        self.asking = true;
        self.ask.update(cx, |i, cx| i.clear(window, cx));
        window.focus(&self.ask.focus_handle(cx), cx);
        cx.notify();
    }

    /// The message for the agent: what the clips are, the cut as an edit list, and how to answer.
    pub fn agent_message(&self, question: &str) -> String {
        let probes: Vec<Probe> = self.sources.iter().map(|s| s.probe.clone()).collect();
        let list = bridge::edit_list_of(self.tl(), &probes);
        let clips: Vec<String> = probes.iter().enumerate().map(|(i, p)| format!("source {i} \"{}\": {}", p.path.display(), p.summary())).collect();
        format!(
            "In the video editor (os-cut) I am cutting {}. The cut now, as an os-cut edit list: {}. The playhead is at {:.2}s of {:.2}s. {question} \
             Suggest edits, and to apply them call the os tool video_edit with path \"{}\" and edits: a complete edit list (sources, clips with in/out in source seconds and speed 0.5 to 2, aspect source|16:9|9:16|1:1, rotate, fade, texts (each text, start, duration, x, y, size, color, weight, align, plate, fade), audio, note); it opens in os-cut for me to review and export.",
            clips.join("; "),
            list.to_json(),
            self.playhead,
            self.tl().duration(),
            probes.first().map(|p| p.path.display().to_string()).unwrap_or_default()
        )
    }

    fn on_ask(&mut self, ev: &TextInputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev {
            TextInputEvent::Submit(text) => {
                self.asking = false;
                window.focus(&self.focus, cx);
                let q = text.trim();
                let q = if q.is_empty() { "How would you tighten this cut?" } else { q };
                match fsops::write_inbox(&self.agent_message(q)) {
                    Ok(()) => self.set_status(t("sent_agent"), false, cx),
                    Err(e) => self.set_status(e.to_string(), true, cx),
                }
            }
            TextInputEvent::Cancel => {
                self.asking = false;
                window.focus(&self.focus, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ status

    pub fn set_status(&mut self, text: impl Into<String>, bad: bool, cx: &mut Context<Self>) {
        self.post_status(text.into(), bad, None, cx);
    }

    fn set_status_file(&mut self, text: String, file: PathBuf, cx: &mut Context<Self>) {
        self.post_status(text, false, Some(file), cx);
    }

    fn post_status(&mut self, text: String, bad: bool, file: Option<PathBuf>, cx: &mut Context<Self>) {
        self.status_token += 1;
        let token = self.status_token;
        let ms = if file.is_some() {
            9000
        } else if bad {
            5000
        } else {
            2600
        };
        self.status = Some(Status { text, bad, token, file });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let _ = this.update(cx, |v, cx| {
                if v.status.as_ref().is_some_and(|s| s.token == token) {
                    v.status = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    // ------------------------------------------------------------------ keys

    pub fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking || self.picker.is_some() {
            return;
        }
        if self.title_input.focus_handle(cx).is_focused(window) || self.inline.focus_handle(cx).is_focused(window) {
            return;
        }
        let ks = &ev.keystroke;
        let (ctrl, shift, alt) = (ks.modifiers.control, ks.modifiers.shift, ks.modifiers.alt);
        // The key map: `?` (Shift + /) opens and closes it; any other key closes it first.
        if ks.key == "?" || (ks.key == "/" && shift) {
            self.toggle_keymap(cx);
            cx.stop_propagation();
            return;
        }
        if self.keymap {
            self.keymap = false;
            cx.notify();
            if ks.key == "escape" {
                cx.stop_propagation();
                return;
            }
        }
        // The export sheet takes its own keys: 1 to 4 pick, Enter exports, Esc closes.
        if self.sheet {
            match ks.key.as_str() {
                "1" | "2" | "3" | "4" if self.exporting.is_none() && self.saved.is_none() => {
                    self.sheet_preset = Preset::ALL[ks.key.parse::<usize>().unwrap_or(1) - 1];
                    cx.notify();
                }
                "enter" if self.saved.is_some() => self.close_sheet(cx),
                "enter" if self.exporting.is_none() => self.start_export(self.sheet_preset, cx),
                "escape" if self.exporting.is_some() => self.cancel_export(cx),
                "escape" | "e" => self.close_sheet(cx),
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        if !ctrl && !alt {
            if let Some(tool) = Tool::from_key(&ks.key) {
                if !self.tl().clips.is_empty() {
                    // T: the text tool, and a new text every time.
                    if tool == Tool::Title {
                        self.text_tool(window, cx);
                    } else {
                        self.set_tool(tool, cx);
                    }
                }
                cx.stop_propagation();
                return;
            }
        }
        // A selected text takes the arrows (a nudge), Enter (edit it), Ctrl+D (a copy), Delete and Esc.
        if let Some(id) = self.text_sel.filter(|_| !alt) {
            let handled = match ks.key.as_str() {
                "left" | "right" | "up" | "down" => {
                    self.nudge_text(id, ks.key.as_str(), shift, cx);
                    true
                }
                "enter" => {
                    self.begin_inline(id, window, cx);
                    true
                }
                "d" if ctrl => {
                    self.duplicate_text(id, cx);
                    true
                }
                "escape" => {
                    self.select_text(None, cx);
                    true
                }
                _ => false,
            };
            if handled {
                cx.stop_propagation();
                return;
            }
        }
        match ks.key.as_str() {
            "space" => self.toggle_play(cx),
            "k" => self.shuttle(0, cx),
            "l" => self.shuttle(1, cx),
            "j" => self.shuttle(-1, cx),
            "left" if alt => self.move_selected(-1, cx),
            "right" if alt => self.move_selected(1, cx),
            "left" => self.step_frames(if shift { -1.0 / self.frame_secs() } else { -1.0 }, cx),
            "right" => self.step_frames(if shift { 1.0 / self.frame_secs() } else { 1.0 }, cx),
            "home" => {
                self.stop(cx);
                self.seek(0.0, false, cx);
            }
            "end" => {
                self.stop(cx);
                let d = self.tl().duration();
                self.seek(d, false, cx);
            }
            "i" => self.mark(false, cx),
            "o" if ctrl => self.prompt_open(window, cx),
            "o" => self.mark(true, cx),
            "x" => self.clear_marks(cx),
            "s" if !ctrl => self.split(cx),
            "b" if ctrl => self.split(cx),
            "delete" | "backspace" => self.delete(cx),
            "z" if ctrl && shift => self.redo(window, cx),
            "z" if ctrl => self.undo(window, cx),
            "y" if ctrl => self.redo(window, cx),
            "n" => self.toggle_snapping(cx),
            "+" | "=" | "kp_add" => self.set_zoom(self.zoom * 1.5, cx),
            "-" | "kp_subtract" => self.set_zoom(self.zoom / 1.5, cx),
            "0" => self.set_zoom(1.0, cx),
            "e" => self.toggle_sheet(cx),
            "a" => self.begin_ask(window, cx),
            "f11" => window.toggle_fullscreen(),
            "escape" if self.exporting.is_some() => self.cancel_export(cx),
            "escape" if self.tool != Tool::Select => self.set_tool(Tool::Select, cx),
            "escape" if window.is_fullscreen() => window.toggle_fullscreen(),
            "escape" => {
                self.selected = None;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// A decoded frame as an image gpui can draw.
pub fn to_image(f: media::Frame) -> Arc<RenderImage> {
    let buf = image::RgbaImage::from_raw(f.w, f.h, f.bgra).unwrap_or_else(|| image::RgbaImage::new(2, 2));
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
}

/// The command line: files to open, `--edits <file>` (an edit list), `--class <app id>`.
fn parse_args(args: &[String]) -> (Vec<PathBuf>, Option<PathBuf>, String) {
    let mut paths = Vec::new();
    let mut edits = None;
    let mut class = "os-cut".to_string();
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--edits" => edits = it.next().map(PathBuf::from),
            "--class" => {
                if let Some(c) = it.next() {
                    class = c.clone();
                }
            }
            _ if a.starts_with("--") => {}
            _ => paths.push(a.strip_prefix("file://").map(fsops::uri_decode).unwrap_or_else(|| PathBuf::from(a))),
        }
    }
    (paths, edits, class)
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "usage: os-cut [--class NAME] [--edits EDITS.json] [VIDEO...]\n  The video editor. Opens the videos as clips one after another, or the cut an edit list describes.\n  --class sets the Wayland app id (default os-cut)."
        );
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let args: Vec<String> = std::env::args().collect();
    let (paths, edits, app_id) = parse_args(&args);
    gpui_platform::application().run(move |cx: &mut App| {
        os_ui::look::watch(cx);
        os_ui::input::bind_keys(cx);
        let bounds = Bounds::centered(None, gpui::size(px(1320.0), px(900.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some(i18n::t("title").into()), ..Default::default() }),
            app_id: Some(app_id.clone()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let (paths, edits) = (paths.clone(), edits.clone());
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| Cut::new(paths.clone(), edits.clone(), window, cx));
            window.focus(&view.read(cx).focus.clone(), cx);
            view
        })
        .expect("could not open the editor window");
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let a: Vec<String> = ["os-cut", "--class", "x", "/v/a.mp4", "file:///v/b%20c.mp4", "--edits", "/tmp/e.json"].map(String::from).to_vec();
        let (paths, edits, class) = parse_args(&a);
        assert_eq!(paths, vec![PathBuf::from("/v/a.mp4"), PathBuf::from("/v/b c.mp4")]);
        assert_eq!(edits, Some(PathBuf::from("/tmp/e.json")));
        assert_eq!(class, "x");
    }

    #[test]
    fn recent_videos_newest_first_and_only_videos() {
        let dir = std::env::temp_dir().join(format!("os-cut-recent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, age) in [("old.mp4", 300u64), ("new.mkv", 10), ("mid.webm", 100), ("notes.txt", 0)] {
            let p = dir.join(name);
            std::fs::write(&p, b"x").unwrap();
            let when = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(when).unwrap();
        }
        let names: Vec<String> = recent_in(&dir, 2).iter().map(|r| r.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["new.mkv", "mid.webm"]);
        assert_eq!(recent_in(&dir, 9).len(), 3);
        assert!(recent_in(&dir.join("missing"), 3).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
