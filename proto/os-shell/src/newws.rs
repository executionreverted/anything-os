//! A new workspace (the overview's `+` card, the shelf's "new workspace"): first its type, a compact
//! row of icon keys, then what that type needs.
//! - Agent builds it: a sentence ("Describe your workspace"); the agent asks what it cannot infer, then
//!   proposes the complete workspace with `workspace_create` (`agent_prompt`) and the user accepts it.
//! - Empty: a name ("Workspace name"); a plain definition is written on the lowest free number (no
//!   tiles composed: `compose = "manual"`), os-ws syncs it and the list goes there.
//! - From a template: offered only when there is one, a saved cartridge or an agent's pending proposal
//!   whose number is free (the shelf's, bar/cartridge.rs); Enter puts it in the bar.
//!
//! While the text field has the keyboard it pulses gently: a few dots shimmer along its edge on the
//! Full tier, a still soft glow on Lean, nothing with reduce motion (the owner's one exception to "no
//! glow", for this focus cue only).
use crate::bar::cartridge::ShelfCart;
use gpui::{canvas, fill, point, prelude::*, px, size, Bounds, Rgba};
use os_ui::look::Tier;

/// The types, in the order the keys show them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Agent,
    Empty,
    Template,
}

impl Kind {
    pub(crate) fn label_key(self) -> &'static str {
        match self {
            Kind::Agent => "nw_agent",
            Kind::Empty => "nw_empty",
            Kind::Template => "nw_template",
        }
    }

    /// The caption over the text field.
    pub(crate) fn caption_key(self) -> &'static str {
        match self {
            Kind::Agent => "nw_describe",
            _ => "nw_name",
        }
    }

    /// The key's dot glyph (bar/dotlogo.rs names, an empty frame for Empty).
    pub(crate) fn glyph(self) -> crate::bar::ui::Rows {
        match self {
            Kind::Agent => crate::bar::dotlogo::hand("bot").unwrap_or_default(),
            Kind::Empty => [0b1111111, 0b1000001, 0b1000001, 0b1000001, 0b1000001, 0b1000001, 0b1111111],
            Kind::Template => [0b1110111, 0b1010101, 0b1110111, 0, 0b1110111, 0b1010101, 0b1110111],
        }
    }
}

/// The types offered: From a template only when there is one.
pub(crate) fn kinds(has_templates: bool) -> Vec<Kind> {
    let mut v = vec![Kind::Agent, Kind::Empty];
    if has_templates {
        v.push(Kind::Template);
    }
    v
}

/// Where the flow is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    /// The type keys, `at` highlighted.
    Pick { at: usize },
    /// The text field of a type.
    Write { kind: Kind, text: String },
    /// The templates, `at` highlighted.
    Templates { at: usize },
}

/// What a key asks for besides moving within the flow.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Out {
    /// Stay in the flow at this step.
    Stay(Step),
    /// Leave the flow (back to the list).
    Leave,
    /// The agent builds a workspace from this sentence.
    Describe(String),
    /// An empty workspace with this name.
    Empty(String),
    /// Put this template in the bar.
    Template(usize),
    /// The key does nothing here.
    Ignored,
}

/// A name's longest (the definitions' label rule).
pub(crate) const NAME_MAX: usize = 32;

/// One key in the flow: `kinds` are the types offered, `templates` how many templates there are.
pub(crate) fn key(step: &Step, key: &str, typed: Option<&str>, kinds: &[Kind], templates: usize) -> Out {
    let wrap = |at: usize, by: isize, n: usize| (at as isize + by).rem_euclid(n.max(1) as isize) as usize;
    match step {
        Step::Pick { at } => {
            let n = kinds.len();
            let choose = |k: Kind| match k {
                Kind::Template => Out::Stay(Step::Templates { at: 0 }),
                k => Out::Stay(Step::Write { kind: k, text: String::new() }),
            };
            match key {
                "escape" => Out::Leave,
                "left" | "up" => Out::Stay(Step::Pick { at: wrap(*at, -1, n) }),
                "right" | "down" | "tab" => Out::Stay(Step::Pick { at: wrap(*at, 1, n) }),
                "enter" | "return" | "kp_enter" => kinds.get(*at).map_or(Out::Ignored, |k| choose(*k)),
                _ => match key.strip_prefix("kp_").unwrap_or(key).parse::<usize>() {
                    Ok(d) if (1..=n).contains(&d) => choose(kinds[d - 1]),
                    _ => Out::Ignored,
                },
            }
        }
        Step::Write { kind, text } => {
            let back = Out::Stay(Step::Pick { at: kinds.iter().position(|k| k == kind).unwrap_or(0) });
            match key {
                "escape" => back,
                "backspace" => {
                    let mut t = text.clone();
                    t.pop();
                    Out::Stay(Step::Write { kind: *kind, text: t })
                }
                "enter" | "return" | "kp_enter" => {
                    let t = text.trim().to_string();
                    match (kind, t.is_empty()) {
                        (_, true) => Out::Ignored,
                        (Kind::Agent, false) => Out::Describe(t),
                        (_, false) => Out::Empty(t),
                    }
                }
                _ => match typed {
                    Some(ch) if *kind != Kind::Empty || text.chars().count() < NAME_MAX => Out::Stay(Step::Write { kind: *kind, text: format!("{text}{ch}") }),
                    _ => Out::Ignored,
                },
            }
        }
        Step::Templates { at } => match key {
            "escape" => Out::Stay(Step::Pick { at: kinds.iter().position(|k| *k == Kind::Template).unwrap_or(0) }),
            "up" | "left" => Out::Stay(Step::Templates { at: wrap(*at, -1, templates) }),
            "down" | "right" | "tab" => Out::Stay(Step::Templates { at: wrap(*at, 1, templates) }),
            "enter" | "return" | "kp_enter" if *at < templates => Out::Template(*at),
            _ => Out::Ignored,
        },
    }
}

/// The templates a new workspace can start from: the shelf's saved cartridges and suggestions whose
/// number is free.
pub(crate) fn templates(shelf: crate::bar::cartridge::Shelf) -> Vec<ShelfCart> {
    shelf.saved.into_iter().chain(shelf.suggested).filter(|c| !c.slot_taken).collect()
}

/// A workspace name from what the user typed: lowercase ASCII words joined by '-' (Turkish letters
/// folded), at most 24 characters, starting with a letter; `taken` names get a number. None: nothing
/// usable.
pub(crate) fn slug(label: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    let folded: String = label
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'ç' => 'c',
            'ğ' => 'g',
            'ı' => 'i',
            'ö' => 'o',
            'ş' => 's',
            'ü' => 'u',
            'â' | 'á' | 'à' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'í' => 'i',
            'ô' | 'ó' => 'o',
            'û' | 'ú' => 'u',
            c => c,
        })
        .collect();
    let words: Vec<String> = folded.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
    if words.is_empty() {
        return None;
    }
    let mut s = words.join("-");
    if !s.starts_with(|c: char| c.is_ascii_lowercase()) {
        s = format!("ws-{s}");
    }
    s.truncate(24);
    let s = s.trim_end_matches('-').to_string();
    // "all" is reserved: it takes a number like a name in use.
    let free = |c: &str| os_wsfiles::name_ok(c) && !taken(c);
    if free(&s) {
        return Some(s);
    }
    os_wsfiles::copy_name(&s, |c| !free(c))
}

/// An empty workspace's definition: its name, number and label; tiles are not composed for it.
pub(crate) fn empty_definition(name: &str, index: i64, label: &str) -> String {
    let label: String = label.chars().filter(|c| !c.is_control()).take(NAME_MAX).collect();
    // A JSON string is a TOML basic string (the control characters are gone).
    let q = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    format!("name = {}\nindex = {index}\nlabel = {{ en = {} }}\ncompose = \"manual\"\n", q(name), q(&label))
}

/// "Agent builds it": the user's sentence and what the agent does with it. The agent builds the
/// workspace with the user: what it already knows first, a few questions with its guesses as defaults
/// (unless the sentence says it all), then one complete proposal (workspace_create) and the lasting
/// answers kept in memory.
pub(crate) fn agent_prompt(prefix: &str, text: &str) -> String {
    format!(
        "{prefix}: {text}\n\n[OS: the user wants a new workspace, described in the overview. Build it with them, not an empty one. \
         1) Look first: memory_search for their stack, projects, editor and preferences; timeline_search over the last days; \
         windows; git folders in ~, ~/code, ~/src, ~/projects. 2) Unless the sentence already names the projects, tools and how \
         you should behave, ask in ONE short message 3-4 questions, each with the default you inferred: main stack and \
         projects (which repo), tools used most (editor, terminal, browser tabs, docs), how you should work there (terse or \
         explaining, act or ask first, coding agent), special requests; offer_choices with \"Use these\" and \"Change \
         something\" for the reply, then stop until it comes. 3) With the answers call workspace_create once with everything: \
         name, label, icon, hue, brief, agent (how you behave there), tiles from the catalog that fit (gh-repo/gh-ci with their \
         repo, coding-agents, processes, notes, launch keys...), apps with columns, browser tabs. 4) memory_save the answers \
         that last. Then say in one sentence what you proposed; the user accepts it in the shell.]"
    )
}

// ---------------------------------------------------------------------------------------------------
// The focus cue

/// How the focused text field is marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cue {
    /// Dots shimmering along the edge (Full).
    Shimmer,
    /// A still soft glow (Lean).
    Glow,
    /// Nothing (reduce motion).
    None,
}

pub(crate) fn cue(tier: Tier, reduce_motion: bool) -> Cue {
    match (reduce_motion, tier) {
        (true, _) => Cue::None,
        (false, Tier::Full) => Cue::Shimmer,
        (false, Tier::Lean) => Cue::Glow,
    }
}

/// The shimmer's frame interval (it needs no more than this).
pub(crate) const SHIMMER_TICK: f32 = 1.0 / 30.0;
/// Its dots, and the seconds one takes round the edge.
const DOTS: usize = 12;
const LAP: f32 = 9.0;
/// The breath that makes the whole cue pulse, in seconds.
const BREATH: f32 = 2.4;

/// A point at share `p` (0..1) of the way round a `w`×`h` rect's edge, clockwise from the top left.
fn on_edge(p: f32, w: f32, h: f32) -> (f32, f32) {
    let total = 2.0 * (w + h);
    let mut d = p.rem_euclid(1.0) * total;
    if d < w {
        return (d, 0.0);
    }
    d -= w;
    if d < h {
        return (w, d);
    }
    d -= h;
    if d < w {
        return (w - d, h);
    }
    (0.0, h - (d - w))
}

/// The shimmer at `t` seconds on a `w`×`h` field: each dot's place on the edge and its alpha (0..1).
/// The dots drift round slowly, each twinkling on its own phase, all breathing together.
pub(crate) fn shimmer(t: f32, w: f32, h: f32) -> Vec<(f32, f32, f32)> {
    let breath = 0.55 + 0.45 * (std::f32::consts::TAU * t / BREATH).sin();
    (0..DOTS)
        .map(|i| {
            let (x, y) = on_edge(i as f32 / DOTS as f32 + t / LAP, w, h);
            let twinkle = (std::f32::consts::TAU * (t * 0.7 + i as f32 * 0.37)).sin().powi(2);
            (x, y, (0.15 + 0.6 * twinkle) * breath)
        })
        .collect()
}

/// The cue's layer over a field of `w`×`h`: the shimmer's dots (since `since`), or the still glow's
/// shadow. Drawn as an absolute child of the field.
pub(crate) fn cue_layer(c: Cue, since: std::time::Instant, w: f32, h: f32, ink: Rgba, radius: f32) -> Option<gpui::AnyElement> {
    match c {
        Cue::None => None,
        Cue::Glow => Some(
            gpui::div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(w))
                .h(px(h))
                .rounded(px(radius))
                .shadow(vec![gpui::BoxShadow { color: Rgba { a: 0.28, ..ink }.into(), offset: point(px(0.0), px(0.0)), blur_radius: px(14.0), spread_radius: px(1.0), inset: false }])
                .into_any_element(),
        ),
        Cue::Shimmer => {
            let t = since.elapsed().as_secs_f32();
            let dots = shimmer(t, w, h);
            Some(
                canvas(
                    |_, _, _| {},
                    move |b: Bounds<gpui::Pixels>, _, window, _| {
                        const D: f32 = 2.0;
                        for (x, y, a) in &dots {
                            let o = point(b.origin.x + px(x - D / 2.0), b.origin.y + px(y - D / 2.0));
                            window.paint_quad(fill(Bounds::new(o, size(px(D), px(D))), Rgba { a: *a, ..ink }).corner_radii(px(D / 2.0)));
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .w(px(w))
                .h(px(h))
                .into_any_element(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Kind; 3] = [Kind::Agent, Kind::Empty, Kind::Template];

    #[test]
    fn the_agent_interviews_before_it_proposes_a_complete_workspace() {
        let p = agent_prompt("New workspace", "development");
        assert!(p.starts_with("New workspace: development\n\n[OS: "), "{p}");
        // What it knows first, then one message of questions with defaults, then one full proposal.
        for want in ["memory_search", "timeline_search", "git folders", "ONE short message", "default you inferred", "offer_choices", "how you should work there", "workspace_create once", "agent (how you behave there)", "tiles from the catalog", "apps with columns", "memory_save"] {
            assert!(p.contains(want), "{want}");
        }
        assert!(p.contains("not an empty one"));
    }

    #[test]
    fn the_type_comes_first_and_template_only_when_there_is_one() {
        assert_eq!(kinds(false), [Kind::Agent, Kind::Empty]);
        assert_eq!(kinds(true), ALL);
        let pick = Step::Pick { at: 0 };
        // Enter on the first key: the agent's sentence; a digit picks a key directly.
        assert_eq!(key(&pick, "enter", None, &ALL, 1), Out::Stay(Step::Write { kind: Kind::Agent, text: String::new() }));
        assert_eq!(key(&pick, "2", None, &ALL, 1), Out::Stay(Step::Write { kind: Kind::Empty, text: String::new() }));
        assert_eq!(key(&pick, "3", None, &ALL, 1), Out::Stay(Step::Templates { at: 0 }));
        assert_eq!(key(&pick, "3", None, &kinds(false), 0), Out::Ignored, "no template key without templates");
        assert_eq!(key(&pick, "left", None, &ALL, 1), Out::Stay(Step::Pick { at: 2 }));
        assert_eq!(key(&pick, "escape", None, &ALL, 1), Out::Leave);
    }

    #[test]
    fn the_text_field_types_submits_and_goes_back_to_the_types() {
        let w = |kind, t: &str| Step::Write { kind, text: t.into() };
        assert_eq!(key(&w(Kind::Agent, "Taxe"), "s", Some("s"), &ALL, 0), Out::Stay(w(Kind::Agent, "Taxes")));
        assert_eq!(key(&w(Kind::Agent, " Taxes "), "enter", None, &ALL, 0), Out::Describe("Taxes".into()));
        assert_eq!(key(&w(Kind::Empty, "Taxes"), "enter", None, &ALL, 0), Out::Empty("Taxes".into()));
        assert_eq!(key(&w(Kind::Empty, "  "), "enter", None, &ALL, 0), Out::Ignored);
        assert_eq!(key(&w(Kind::Empty, "Taxes"), "escape", None, &ALL, 0), Out::Stay(Step::Pick { at: 1 }));
        let long = "x".repeat(NAME_MAX);
        assert_eq!(key(&w(Kind::Empty, &long), "y", Some("y"), &ALL, 0), Out::Ignored, "a name stops at the label's length");
        // Templates: move, Enter takes one, Esc goes back to its key.
        assert_eq!(key(&Step::Templates { at: 0 }, "up", None, &ALL, 3), Out::Stay(Step::Templates { at: 2 }));
        assert_eq!(key(&Step::Templates { at: 1 }, "enter", None, &ALL, 3), Out::Template(1));
        assert_eq!(key(&Step::Templates { at: 1 }, "escape", None, &ALL, 3), Out::Stay(Step::Pick { at: 2 }));
    }

    #[test]
    fn a_name_becomes_a_workspace_name() {
        let none = |_: &str| false;
        assert_eq!(slug("Taxes 2027", none).as_deref(), Some("taxes-2027"));
        assert_eq!(slug("Çalışma Ödevi", none).as_deref(), Some("calisma-odevi"));
        assert_eq!(slug("2027 plans", none).as_deref(), Some("ws-2027-plans"));
        assert_eq!(slug("all", none).as_deref(), Some("all-2"), "a reserved name gets a number");
        assert_eq!(slug("!!!", none), None);
        assert_eq!(slug("taxes", |n| n == "taxes").as_deref(), Some("taxes-2"));
        assert!(slug("a very long workspace name indeed", none).is_some_and(|s| s.len() <= 24 && !s.ends_with('-')));
    }

    #[test]
    fn an_empty_definition_names_its_number_and_composes_nothing() {
        let text = empty_definition("taxes", 4, "Taxes \"2027\"");
        assert_eq!(text, "name = \"taxes\"\nindex = 4\nlabel = { en = \"Taxes \\\"2027\\\"\" }\ncompose = \"manual\"\n");
        let form = os_wsfiles::parse_form(&text).expect("valid TOML");
        assert_eq!(form.label_en, "Taxes \"2027\"");
    }

    #[test]
    fn the_focus_cue_follows_the_tier_and_reduce_motion() {
        assert_eq!(cue(Tier::Full, false), Cue::Shimmer);
        assert_eq!(cue(Tier::Lean, false), Cue::Glow);
        assert_eq!(cue(Tier::Full, true), Cue::None);
        assert_eq!(cue(Tier::Lean, true), Cue::None);
    }

    #[test]
    fn the_shimmer_stays_on_the_edge_and_stays_faint() {
        for t in [0.0, 0.4, 1.3, 7.9] {
            for (x, y, a) in shimmer(t, 300.0, 36.0) {
                let on = x.abs() < 0.01 || (x - 300.0).abs() < 0.01 || y.abs() < 0.01 || (y - 36.0).abs() < 0.01;
                assert!(on, "({x}, {y}) is on the edge");
                assert!((0.0..=0.75).contains(&a), "alpha {a}");
            }
        }
        // It moves.
        assert_ne!(shimmer(0.0, 300.0, 36.0)[0], shimmer(1.0, 300.0, 36.0)[0]);
    }
}
