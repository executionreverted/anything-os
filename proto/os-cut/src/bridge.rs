//! Between the edit list (the agent's JSON) and the timeline.
use crate::editlist::{AudioSpec, ClipSpec, EditList, TextSpec};
use crate::model::{Align, Aspect, Ink, Overlay, Sound, Timeline, Weight};
use crate::probe::Probe;
use std::path::PathBuf;

/// The timeline an edit list describes, over its sources (probed, in the list's order).
pub fn timeline_of(e: &EditList, sources: &[Probe]) -> Timeline {
    let mut tl = Timeline::new();
    for c in &e.clips {
        let Some(p) = sources.get(c.source) else {
            continue;
        };
        let src_in = c.src_in.clamp(0.0, p.duration);
        let src_out = c.src_out.unwrap_or(p.duration).clamp(src_in, p.duration);
        if src_out - src_in > 0.01 {
            tl.add(c.source, src_in, src_out, c.speed);
        }
    }
    tl.fx.aspect = Aspect::parse(&e.aspect).unwrap_or_default();
    tl.fx.rotate = e.rotate;
    tl.set_fades(e.fade_in, e.fade_out);
    for t in &e.texts {
        tl.add_text(overlay_of(t));
    }
    tl.fx.sound = match &e.audio {
        AudioSpec::Keep => Sound::Keep,
        AudioSpec::Mute => Sound::Mute,
        AudioSpec::Replace(p) => Sound::Replace(PathBuf::from(p)),
    };
    tl
}

fn overlay_of(t: &TextSpec) -> Overlay {
    Overlay {
        size: t.size,
        ink: Ink::parse(&t.color).unwrap_or_default(),
        weight: Weight::parse(&t.weight).unwrap_or_default(),
        align: Align::parse(&t.align).unwrap_or_default(),
        plate: t.plate,
        fade_in: t.fade_in,
        fade_out: t.fade_out,
        ..Overlay::new(t.text.clone(), t.start, t.duration, t.x, t.y)
    }
}

fn spec_of(o: &Overlay) -> TextSpec {
    TextSpec {
        text: o.text.clone(),
        start: o.start,
        duration: o.duration,
        x: o.x,
        y: o.y,
        size: o.size,
        color: o.ink.key().into(),
        weight: o.weight.key().into(),
        align: o.align.key().into(),
        plate: o.plate,
        fade_in: o.fade_in,
        fade_out: o.fade_out,
    }
}

/// The edit list of a timeline (what "ask the agent" sends along). Texts without words are left out.
pub fn edit_list_of(tl: &Timeline, sources: &[Probe]) -> EditList {
    EditList {
        sources: sources.iter().map(|p| p.path.display().to_string()).collect(),
        clips: tl.clips.iter().map(|c| ClipSpec { source: c.source, src_in: c.src_in, src_out: Some(c.src_out), speed: c.speed }).collect(),
        aspect: tl.fx.aspect.key().to_string(),
        rotate: tl.fx.rotate,
        fade_in: tl.fx.fade_in,
        fade_out: tl.fx.fade_out,
        texts: tl.fx.texts.iter().filter(|o| !o.text.trim().is_empty()).map(spec_of).collect(),
        audio: match &tl.fx.sound {
            Sound::Keep => AudioSpec::Keep,
            Sound::Mute => AudioSpec::Mute,
            Sound::Replace(p) => AudioSpec::Replace(p.display().to_string()),
        },
        note: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editlist;
    use crate::probe::tests::fixture;
    use serde_json::json;

    #[test]
    fn an_edit_list_becomes_a_timeline_and_back() {
        let sources = vec![fixture("a"), fixture("b")];
        let v = json!({
            "sources": ["/home/u/Videos/a.mp4", "/home/u/Videos/b.mp4"],
            "clips": [{ "source": 1, "in": 1, "out": 3, "speed": 2 }, { "source": 0, "in": 2 }],
            "aspect": "1:1",
            "fade": { "in": 1 },
            "texts": [{ "text": "Hi", "y": 0.1, "color": "red", "weight": "bold", "align": "left", "plate": true }, { "text": "There", "start": 2 }],
            "audio": "mute"
        });
        let e = editlist::parse(&v, Some(&[6.0, 4.0])).unwrap();
        let tl = timeline_of(&e, &sources);
        assert_eq!(tl.clips.len(), 2);
        assert_eq!((tl.clips[0].source, tl.clips[0].src_in, tl.clips[0].src_out, tl.clips[0].speed), (1, 1.0, 3.0, 2.0));
        assert_eq!((tl.clips[1].src_in, tl.clips[1].src_out), (2.0, 6.0));
        assert_eq!(tl.duration(), 5.0);
        assert_eq!(tl.fx.aspect, Aspect::Square);
        assert_eq!(tl.fx.fade_in, 1.0);
        assert_eq!(tl.fx.texts.len(), 2);
        let hi = &tl.fx.texts[0];
        assert_eq!((hi.y, hi.ink, hi.weight, hi.align, hi.plate), (0.1, Ink::Red, Weight::Bold, Align::Left, true));
        assert_eq!(tl.fx.sound, Sound::Mute);
        let back = edit_list_of(&tl, &sources);
        let again = timeline_of(&editlist::parse(&back.to_json(), Some(&[6.0, 4.0])).unwrap(), &sources);
        assert_eq!(again.clips.iter().map(|c| (c.source, c.src_in, c.src_out, c.speed)).collect::<Vec<_>>(), tl.clips.iter().map(|c| (c.source, c.src_in, c.src_out, c.speed)).collect::<Vec<_>>());
        // Ids are the timeline's own; everything else comes back.
        let strip = |tl: &Timeline| tl.fx.texts.iter().map(|o| Overlay { id: 0, ..o.clone() }).collect::<Vec<_>>();
        assert_eq!(strip(&again), strip(&tl));
        assert_eq!((again.fx.aspect, again.fx.fade_in, &again.fx.sound), (tl.fx.aspect, tl.fx.fade_in, &tl.fx.sound));
    }

    #[test]
    fn an_old_title_opens_as_one_text() {
        let sources = vec![fixture("a")];
        let v = json!({ "sources": ["/home/u/Videos/a.mp4"], "title": { "text": "Summer", "start": 1, "duration": 2, "place": "bottom" } });
        let tl = timeline_of(&editlist::parse(&v, Some(&[6.0])).unwrap(), &sources);
        assert_eq!(tl.fx.texts.len(), 1);
        let o = &tl.fx.texts[0];
        assert_eq!((o.text.as_str(), o.start, o.duration, o.x, o.y, o.align), ("Summer", 1.0, 2.0, 0.5, 0.85, Align::Center));
    }
}
