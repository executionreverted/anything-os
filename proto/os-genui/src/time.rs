//! Time components: Countdown, Agenda and Calendar. They read the local clock while a frame is
//! built; the host redraws when the minute turns (the same tick as `{{clock}}` bindings), so they
//! need no timer of their own.
//!   {"type":"Countdown","props":{"to":"2026-12-24T18:00","label":"launch","done":"live"}}
//!   {"type":"Agenda","props":{"items":[{"at":"09:30","end":"10:00","text":"Standup"}]}}
//!     (an item with "all_day": true takes its whole day: "All day" in the time column, on all day)
//!   {"type":"Calendar","props":{"month":"2026-12","marked":["2026-12-05",12]}}
use crate::bind::instant;
use crate::props;
use crate::render::Ren;
use crate::text::{countdown, months, relative, sentence, weekday_initials, weekdays, word, Lang, Word};
use crate::GenuiHost;
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use gpui::{div, prelude::*, px, AnyElement};
use os_ui::style;
use serde_json::{json, Value};

/// The local wall clock.
pub(crate) fn now() -> NaiveDateTime {
    chrono::Local::now().naive_local()
}

/// A Countdown as the Metric it draws: the time left as the hero (H:MM under a day, else days with a
/// D / GÜN unit) and the sentence under it (IN 2 H 05 MIN). Past the moment the hero is 0:00 and the
/// line is `done`, or how long ago it was.
pub(crate) fn countdown_metric(el: &Value, now: NaiveDateTime, lang: Lang) -> Value {
    let target = props::get(el, "to").and_then(instant);
    let secs = target.map(|t| (t - now).num_seconds());
    let (value, unit, line) = match secs {
        None => ("…".to_string(), String::new(), String::new()),
        Some(s) if s <= 0 => {
            let done = props::text(el, "done");
            let line = if done.is_empty() { relative(-s, lang) } else { sentence(&done, lang) };
            ("0:00".to_string(), String::new(), line)
        }
        Some(s) => {
            let mins = (s + 59) / 60;
            if mins >= 1440 {
                ((mins / 1440).to_string(), word(Word::Days, lang).to_string(), countdown(s, lang))
            } else {
                (format!("{}:{:02}", mins / 60, mins % 60), String::new(), countdown(s, lang))
            }
        }
    };
    // A live readout: it keeps the dot-matrix numerals.
    let mut p = json!({ "label": props::text(el, "label"), "value": value, "unit": unit, "delta": line, "readout": true });
    for k in ["tone", "demoted", "key"] {
        if let Some(v) = props::get(el, k) {
            p[k] = v.clone();
        }
    }
    json!({ "type": "Metric", "props": p })
}

/// Where an Agenda row stands against now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Phase {
    Past,
    Current,
    Later,
}

/// One Agenda row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub start: Option<NaiveDateTime>,
    pub time: String,
    pub text: String,
    pub phase: Phase,
    /// A day heading goes above this row (the agenda spans more than one day).
    pub day: Option<NaiveDate>,
    /// The current-time line runs above this row.
    pub now_line: bool,
    /// It takes its whole day (`all_day`): its time column says so.
    pub all_day: bool,
}

/// `at` / `end`: "HH:MM" (today), an ISO date-time, or unix seconds.
fn moment(v: &Value, today: NaiveDate) -> Option<NaiveDateTime> {
    if let Some(t) = v.as_str().and_then(|s| NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()) {
        return Some(today.and_time(t));
    }
    instant(v)
}

/// The rows of an Agenda at `now`, in the order given.
pub(crate) fn agenda_rows(el: &Value, now: NaiveDateTime) -> Vec<Row> {
    let today = now.date();
    let mut rows: Vec<Row> = props::items(el, "items")
        .iter()
        .map(|it| {
            let (start, end, text) = match it {
                Value::Object(_) => (moment(&it["at"], today), moment(&it["end"], today), props::display(&it["text"])),
                other => (None, None, props::display(other)),
            };
            let all_day = it["all_day"] == Value::Bool(true) && start.is_some();
            let phase = match (start, end) {
                // A whole day is on for all of it.
                (Some(s), _) if all_day => match s.date().cmp(&today) {
                    std::cmp::Ordering::Less => Phase::Past,
                    std::cmp::Ordering::Equal => Phase::Current,
                    std::cmp::Ordering::Greater => Phase::Later,
                },
                (Some(s), _) if s > now => Phase::Later,
                (Some(_), Some(e)) if e <= now => Phase::Past,
                (Some(_), _) => Phase::Current,
                (None, _) => Phase::Later,
            };
            let time = if all_day { String::new() } else { start.map(|s| s.format("%H:%M").to_string()).unwrap_or_default() };
            Row { start, time, text, phase, day: None, now_line: false, all_day }
        })
        .collect();
    // A started item without an end lasts until the next one starts.
    for i in 0..rows.len() {
        if rows[i].phase == Phase::Current && !rows[i].all_day && rows[i + 1..].iter().any(|r| !r.all_day && r.start.is_some_and(|s| s <= now)) {
            rows[i].phase = Phase::Past;
        }
    }
    let days: Vec<Option<NaiveDate>> = rows.iter().map(|r| r.start.map(|s| s.date())).collect();
    let mut distinct = days.iter().flatten().collect::<Vec<_>>();
    distinct.dedup();
    if distinct.len() > 1 {
        let mut last = None;
        for (r, d) in rows.iter_mut().zip(&days) {
            if d.is_some() && *d != last {
                r.day = *d;
                last = *d;
            }
        }
    }
    // The line sits above the first later item of today.
    if let Some(r) = rows.iter_mut().find(|r| r.phase == Phase::Later && r.start.is_some_and(|s| s.date() == today)) {
        r.now_line = true;
    }
    rows
}

/// Height of an Agenda row and of a day heading (each with the gap under it).
pub(crate) const AGENDA_ROW: f32 = 22.0;
pub(crate) const AGENDA_GAP: f32 = 8.0;
/// The agenda's time column: "All day" / "Tüm gün" in 11 px mono (7 characters) on one line.
const AGENDA_TIME_W: f32 = 48.0;

/// The month a Calendar shows: `month` ("2026-12" or a date in it), else the current month.
pub(crate) fn calendar_month(el: &Value, now: NaiveDateTime) -> (i32, u32) {
    let s = props::s(el, "month");
    let parsed = NaiveDate::parse_from_str(&format!("{}-01", s.get(..7).unwrap_or("")), "%Y-%m-%d").ok();
    let d = parsed.unwrap_or(now.date());
    (d.year(), d.month())
}

/// Monday-first offset of the 1st and the number of days in the month.
pub(crate) fn month_shape(year: i32, month: u32) -> (u32, u32) {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_default();
    let next = if month == 12 { NaiveDate::from_ymd_opt(year + 1, 1, 1) } else { NaiveDate::from_ymd_opt(year, month + 1, 1) };
    let days = next.map_or(31, |n| (n - first).num_days() as u32);
    (first.weekday().num_days_from_monday(), days)
}

pub(crate) fn calendar_weeks(year: i32, month: u32) -> u32 {
    let (offset, days) = month_shape(year, month);
    (offset + days).div_ceil(7)
}

/// The days of the shown month that `marked` names: "2026-12-05" dates or unix seconds (a reminder's
/// `at`; other months are ignored), or day numbers.
pub(crate) fn marked_days(el: &Value, year: i32, month: u32) -> Vec<u32> {
    let in_month = |d: NaiveDate| (d.year() == year && d.month() == month).then_some(d.day());
    props::items(el, "marked")
        .iter()
        .filter_map(|v| match v {
            Value::String(s) => match NaiveDate::parse_from_str(s.get(..10).unwrap_or(""), "%Y-%m-%d") {
                Ok(d) => in_month(d),
                Err(_) => s.trim().parse().ok(),
            },
            other => match props::as_num(other) {
                Some(n) if n > 1e6 => instant(other).and_then(|t| in_month(t.date())),
                n => n.map(|n| n as u32),
            },
        })
        .collect()
}

/// Rows that fit a box `room` px tall: when the day headings would push rows out of it, the headings go
/// and a row of another day shows its weekday where the time stands (a strip of what comes next).
pub(crate) fn fit_rows(mut rows: Vec<Row>, room: f32, now: NaiveDateTime, lang: Lang) -> Vec<Row> {
    let heads = rows.iter().filter(|r| r.day.is_some()).count() as f32;
    let n = rows.len() as f32;
    let need = n * AGENDA_ROW + heads * (AGENDA_ROW - AGENDA_GAP) + (n + heads - 1.0).max(0.0) * AGENDA_GAP;
    if heads == 0.0 || need <= room {
        return rows;
    }
    for r in &mut rows {
        r.day = None;
        if let Some(s) = r.start.filter(|s| s.date() != now.date()) {
            r.time = weekdays(lang)[s.weekday().num_days_from_monday() as usize].to_string();
        }
    }
    rows
}

/// The smallest Calendar cell inside a tile, and the largest anywhere.
pub(crate) const CAL_MIN_CELL: f32 = 9.0;
pub(crate) const CAL_MAX_CELL: f32 = 36.0;
/// The box height a Countdown needs for its sentence line (IN 2 H 05 MIN) under the time left.
pub const COUNTDOWN_LINE_MIN: f32 = 80.0;
/// A box too short for that line but at least this wide sets it beside the time left (a 2x1 strip).
pub const COUNTDOWN_ASIDE_MIN: f32 = 300.0;
const ASIDE_GAP: f32 = 16.0;

/// The moment a Countdown counts to: Thu 24 Dec 18:00, or Fri 1 Jan at midnight.
pub(crate) fn moment_words(t: NaiveDateTime, lang: Lang) -> String {
    let day = format!("{} {} {}", weekdays(lang)[t.weekday().num_days_from_monday() as usize], t.day(), months(lang)[t.month0() as usize]);
    if t.time() == NaiveTime::MIN {
        day
    } else {
        format!("{day} {}", t.format("%H:%M"))
    }
}

/// The share (0..1) of the wait from `from` to `to` gone at `now`; None when `from` is not before `to`.
pub(crate) fn wait_gone(from: NaiveDateTime, to: NaiveDateTime, now: NaiveDateTime) -> Option<f32> {
    let span = (to - from).num_seconds();
    (span > 0).then(|| ((now - from).num_seconds() as f64 / span as f64).clamp(0.0, 1.0) as f32)
}

/// The weekday-initials row with its gap.
pub(crate) const CAL_HEAD: f32 = 18.0;
/// Day numbers are drawn from this cell size up; smaller cells are dots.
const CAL_NUMBERS: f32 = 16.0;

impl<H: GenuiHost> Ren<'_, H> {
    pub(crate) fn countdown(&self, el: &Value, path: &str) -> AnyElement {
        let now = now();
        let mut m = countdown_metric(el, now, self.sc.lang);
        let (bw, bh) = self.host.body();
        // A one-row tile has room for the time left, not the sentence under it; a wide one sets the
        // sentence beside it with the moment and the share of the wait gone.
        if bh < COUNTDOWN_LINE_MIN {
            let line = m["props"]["delta"].as_str().unwrap_or("").to_string();
            m["props"]["delta"] = json!("");
            if self.sc.compact && bw >= COUNTDOWN_ASIDE_MIN {
                return self.countdown_aside(el, &m, &line, path, now);
            }
        }
        self.metric(&m, path)
    }

    /// The time left on the left half; on the right the moment it counts to (weekday, date and the
    /// time unless midnight), the sentence (In 18 d 04 h) and, with `from`, a bar of the wait gone.
    fn countdown_aside(&self, el: &Value, m: &Value, line: &str, path: &str, now: NaiveDateTime) -> AnyElement {
        let pal = *self.pal();
        let lang = self.sc.lang;
        let (bw, bh) = self.host.body();
        let target = props::get(el, "to").and_then(instant);
        let side_w = (bw * 0.5).floor();
        self.host.set_body((bw - side_w - ASIDE_GAP, bh));
        let figure = self.metric(m, path);
        self.host.set_body((bw, bh));
        let mut side = div().w(px(side_w)).flex_none().flex().flex_col().justify_center().gap(px(8.0));
        if let Some(t) = target {
            side = side.child(self.label(&moment_words(t, lang)));
        }
        if !line.is_empty() {
            side = side.child(div().truncate().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(pal.fg).child(line.to_string()));
        }
        if let Some(share) = target.and_then(|t| wait_gone(props::get(el, "from").and_then(instant)?, t, now)) {
            side = side.child(
                div()
                    .relative()
                    .h(px(4.0))
                    .w_full()
                    .rounded_full()
                    .bg(pal.off)
                    .child(div().absolute().left_0().top_0().h_full().w(gpui::relative(share)).rounded_full().bg(self.value_ink(el, props::red_tone(el)))),
            );
        }
        div().flex().items_center().gap(px(ASIDE_GAP)).child(div().flex_1().min_w_0().child(figure)).child(side).into_any_element()
    }

    /// A day (or few days) schedule: a time column, the items and a hairline at the current time.
    pub(crate) fn agenda(&self, el: &Value) -> AnyElement {
        let pal = *self.pal();
        let now = now();
        let lang = self.sc.lang;
        let rows = agenda_rows(el, now);
        let (_, bh) = self.host.body();
        // `empty`: the line a tile shows while nothing is coming up.
        let empty = props::text(el, "empty");
        if rows.is_empty() && self.sc.compact && !empty.is_empty() {
            return div().h(px(AGENDA_ROW)).flex().items_center().font_family(style::sans()).text_size(px(style::size::SMALL)).text_color(pal.muted).child(empty).into_any_element();
        }
        let rows = if self.sc.compact { fit_rows(rows, bh, now, lang) } else { rows };
        let mut col = div().flex().flex_col().gap(px(AGENDA_GAP));
        for r in rows {
            if let Some(d) = r.day {
                let head = if d == now.date() {
                    word(Word::Today, lang).to_string()
                } else {
                    format!("{} {} {}", weekdays(lang)[d.weekday().num_days_from_monday() as usize], d.day(), months(lang)[d.month0() as usize])
                };
                col = col.child(self.label(&head).h(px(AGENDA_ROW - AGENDA_GAP)).flex().items_end());
            }
            let (marker, ink, time_ink) = match r.phase {
                Phase::Past => (pal.off, pal.muted, pal.faint),
                Phase::Current => (pal.fg, pal.fg, pal.fg),
                Phase::Later => (pal.faint, pal.fg, pal.muted),
            };
            let mut row = div()
                .relative()
                .h(px(AGENDA_ROW))
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(div().w(px(AGENDA_TIME_W)).flex_none().whitespace_nowrap().font_family(style::mono()).text_size(px(11.0)).text_color(time_ink).child(if r.all_day && r.time.is_empty() {
                    word(Word::AllDay, lang).to_string()
                } else {
                    r.time
                }))
                .child(div().size(px(7.0)).flex_none().rounded_full().bg(marker))
                .child(div().flex_1().min_w_0().truncate().font_family(style::sans()).text_size(px(style::size::BODY)).text_color(ink).child(r.text));
            if r.now_line {
                // Drawn in the gap above the row, so it takes no room of its own.
                let y = -(AGENDA_GAP / 2.0) - 0.5;
                row = row
                    .child(div().absolute().left(px(AGENDA_TIME_W + 12.0)).right_0().top(px(y)).h(px(1.0)).bg(pal.fg))
                    .child(div().absolute().left(px(AGENDA_TIME_W + 9.5)).top(px(y - 2.5)).size(px(6.0)).rounded_full().bg(pal.fg));
            }
            col = col.child(row);
        }
        col.into_any_element()
    }

    /// A month grid: weekday initials, day numbers (dots in a small box), marked days filled, today ringed.
    /// With `edit` set, a press on a day opens the tile's edit sheet at `day:YYYY-MM-DD` (the calendar
    /// tile's reminders for that day).
    pub(crate) fn calendar(&self, el: &Value, cx: &mut gpui::Context<H>) -> AnyElement {
        let pal = *self.pal();
        let now = now();
        let (year, month) = calendar_month(el, now);
        let (offset, days) = month_shape(year, month);
        let weeks = calendar_weeks(year, month);
        let marked = marked_days(el, year, month);
        let today = (now.year() == year && now.month() == month).then(|| now.day());
        let label = props::text(el, "label");
        let label_h = if label.is_empty() { 0.0 } else { 22.0 };
        let (bw, bh) = self.host.body();
        let by_width = (bw / 7.0).min(CAL_MAX_CELL);
        let cell = if self.sc.compact { by_width.min((bh - label_h - CAL_HEAD) / weeks as f32) } else { by_width }.floor().max(CAL_MIN_CELL);
        // In a tile the days spread over the width they have (a short, wide box keeps its cells to its
        // height): no empty band beside the month.
        let slot_w = if self.sc.compact { (bw / 7.0).floor().max(cell) } else { cell };
        let numbers = cell >= CAL_NUMBERS;
        let lang = self.sc.lang;
        let pick = !props::s(el, "edit").is_empty();
        let artifact = self.sc.artifact.to_string();
        let mut col = div().flex().flex_col();
        if !label.is_empty() {
            col = col.child(self.label(&label).h(px(label_h)));
        }
        let head = div().flex().h(px(CAL_HEAD)).children(weekday_initials(lang).into_iter().map(|w| {
            div().w(px(slot_w)).flex().justify_center().font_family(style::mono()).text_size(px(style::size::LABEL)).text_color(pal.faint).child(w)
        }));
        col = col.child(head);
        for w in 0..weeks {
            let row = (0..7).map(|d| {
                let n = (w * 7 + d + 1) as i64 - offset as i64;
                let slot = div().w(px(slot_w)).h(px(cell)).flex().items_center().justify_center();
                if n < 1 || n > days as i64 {
                    return slot;
                }
                let n = n as u32;
                let slot = if pick {
                    let (artifact, day) = (artifact.clone(), format!("day:{year:04}-{month:02}-{n:02}"));
                    slot.cursor_pointer().rounded_full().hover(move |s| s.bg(pal.key_hover)).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this: &mut H, _e, _w, cx| {
                            // The day handles its own press: the tile under it does not open.
                            cx.stop_propagation();
                            this.on_local(artifact.clone(), crate::interact::Local::Edit(day.clone()), cx);
                        }),
                    )
                } else {
                    slot
                };
                let is_marked = marked.contains(&n);
                let is_today = today == Some(n);
                let mark = (cell - 3.0).max(4.0);
                if numbers {
                    let mut disc = div()
                        .size(px(mark))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(style::mono())
                        .text_size(px((cell * 0.42).clamp(9.0, 13.0)))
                        .text_color(if is_marked { pal.bg } else if is_today { pal.fg } else { pal.muted })
                        .child(n.to_string());
                    if is_marked {
                        disc = disc.bg(pal.fg);
                    }
                    if is_today && is_marked {
                        // Today with something on: the filled day inside a ring, apart from the other
                        // marked days.
                        let inner = disc.size(px(mark - 6.0)).text_size(px((cell * 0.38).clamp(8.0, 12.0)));
                        return slot.child(div().size(px(mark)).rounded_full().border_1().border_color(pal.fg).flex().items_center().justify_center().child(inner));
                    }
                    if is_today {
                        disc = disc.border_1().border_color(pal.fg);
                    }
                    slot.child(disc)
                } else {
                    let d = (cell * 0.45).max(3.0);
                    let dot = div().size(px(d)).rounded_full();
                    let dot = match (is_marked, is_today) {
                        (true, _) => dot.bg(pal.fg),
                        (false, true) => dot.border_1().border_color(pal.fg),
                        (false, false) => dot.bg(pal.off),
                    };
                    slot.child(dot)
                }
            });
            col = col.child(div().flex().children(row));
        }
        col.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    #[test]
    fn countdown_turns_into_a_metric() {
        let el = json!({ "type": "Countdown", "props": { "to": "2026-12-03T16:40", "label": "launch" } });
        let m = countdown_metric(&el, at("2026-12-03T14:35"), Lang::En);
        assert_eq!((m["props"]["value"].as_str(), m["props"]["delta"].as_str()), (Some("2:05"), Some("In 2 h 05 min")));
        assert_eq!(m["props"]["readout"], true, "a countdown is a live readout: dot-matrix numerals");
        let tr = countdown_metric(&el, at("2026-12-03T14:35"), Lang::Tr);
        assert_eq!(tr["props"]["delta"], "2 sa 05 dk sonra");
        let far = countdown_metric(&el, at("2026-11-30T12:00"), Lang::En);
        assert_eq!((far["props"]["value"].as_str(), far["props"]["unit"].as_str()), (Some("3"), Some("d")));
        let done = json!({ "type": "Countdown", "props": { "to": "2026-12-03T14:00", "done": "live" } });
        let past = countdown_metric(&done, at("2026-12-03T14:35"), Lang::Tr);
        assert_eq!((past["props"]["value"].as_str(), past["props"]["delta"].as_str()), (Some("0:00"), Some("Live")));
        let missing = countdown_metric(&json!({ "type": "Countdown", "props": { "to": "…" } }), at("2026-12-03T14:35"), Lang::En);
        assert_eq!(missing["props"]["value"], "…");
    }

    #[test]
    fn agenda_marks_the_current_item_and_the_now_line() {
        let el = json!({ "type": "Agenda", "props": { "items": [
            { "at": "09:00", "end": "09:30", "text": "Standup" },
            { "at": "14:00", "text": "Review" },
            { "at": "16:00", "end": "17:00", "text": "Call" }
        ] } });
        let rows = agenda_rows(&el, at("2026-12-03T14:35"));
        assert_eq!(rows.iter().map(|r| r.phase).collect::<Vec<_>>(), vec![Phase::Past, Phase::Current, Phase::Later]);
        assert_eq!(rows.iter().map(|r| r.now_line).collect::<Vec<_>>(), vec![false, false, true]);
        assert!(rows.iter().all(|r| r.day.is_none()));
        // After the last start, an item without an end is still on; no line.
        let late = agenda_rows(&el, at("2026-12-03T18:00"));
        assert_eq!(late[2].phase, Phase::Past);
        assert!(late.iter().all(|r| !r.now_line));
    }

    #[test]
    fn all_day_items_are_on_for_their_day() {
        let el = json!({ "type": "Agenda", "props": { "items": [
            { "at": "2026-12-03T00:00", "text": "Holiday", "all_day": true },
            { "at": "2026-12-03T09:00", "end": "2026-12-03T10:00", "text": "Standup" },
            { "at": "2026-12-04T00:00", "text": "Trip", "all_day": true }
        ] } });
        let rows = agenda_rows(&el, at("2026-12-03T14:00"));
        assert_eq!(rows.iter().map(|r| r.phase).collect::<Vec<_>>(), vec![Phase::Current, Phase::Past, Phase::Later]);
        assert_eq!(rows.iter().map(|r| (r.all_day, r.time.as_str())).collect::<Vec<_>>(), vec![(true, ""), (false, "09:00"), (true, "")]);
        assert_eq!(word(Word::AllDay, Lang::Tr), "Tüm gün");
        // A strip of what comes next names the other day's weekday instead.
        let fit = fit_rows(rows, AGENDA_ROW * 3.0, at("2026-12-03T14:00"), Lang::En);
        assert_eq!(fit[2].time, "Fri");
    }

    #[test]
    fn agenda_over_days_gets_headings() {
        let el = json!({ "type": "Agenda", "props": { "items": [
            { "at": "2026-12-03T10:00", "text": "a" }, { "at": "2026-12-03T12:00", "text": "b" }, { "at": "2026-12-04T09:00", "text": "c" }
        ] } });
        let rows = agenda_rows(&el, at("2026-12-03T11:00"));
        assert_eq!(rows.iter().map(|r| r.day.is_some()).collect::<Vec<_>>(), vec![true, false, true]);
        assert!(rows[1].now_line);
    }

    #[test]
    fn month_grid() {
        // December 2026 starts on a Tuesday and has 31 days: 5 week rows.
        assert_eq!(month_shape(2026, 12), (1, 31));
        assert_eq!(calendar_weeks(2026, 12), 5);
        // February 2027 starts on a Monday: exactly 4 rows.
        assert_eq!(calendar_weeks(2027, 2), 4);
        let el = json!({ "type": "Calendar", "props": { "month": "2026-12", "marked": ["2026-12-05", 12, "2027-01-02", "24"] } });
        assert_eq!(calendar_month(&el, at("2026-01-01T00:00")), (2026, 12));
        assert_eq!(marked_days(&el, 2026, 12), vec![5, 12, 24]);
        assert_eq!(calendar_month(&json!({ "type": "Calendar" }), at("2027-03-09T08:00")), (2027, 3));
    }
}
