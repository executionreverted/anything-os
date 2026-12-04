//! A tile's gist: the one value or line that matters most in its content, for the card a tile becomes
//! where there is no room for the whole of it (the shell's docked tile column). Read from the spec with
//! its data bound in: the first number (Metric, Display, Gauge, Ring, Delta), heading, now-playing title
//! or first item of a list (List, Checklist, Agenda, KeyValue), in document order; failing those, the
//! first text.
use crate::props;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Gist {
    /// What the value is ("CPU"), empty when the element has no label.
    pub label: String,
    pub value: String,
    pub unit: String,
    /// A number: the card draws it in mono numerals.
    pub numeric: bool,
}

/// The gist of a bound spec, if it has anything to show.
pub fn gist(spec: &Value) -> Option<Gist> {
    first(spec, &primary).or_else(|| first(spec, &prose))
}

fn first(el: &Value, pick: &dyn Fn(&Value) -> Option<Gist>) -> Option<Gist> {
    pick(el).filter(|g| !g.value.trim().is_empty()).or_else(|| props::children(el).iter().find_map(|c| first(c, pick)))
}

fn line(label: String, value: String) -> Gist {
    Gist { label, value, unit: String::new(), numeric: false }
}

fn primary(el: &Value) -> Option<Gist> {
    match props::ty(el) {
        "Metric" | "Display" | "Gauge" | "Ring" | "Delta" => Some(Gist {
            label: props::text(el, "label"),
            value: props::text(el, "value"),
            unit: props::text(el, "unit"),
            numeric: props::num(el, "value").is_some(),
        }),
        "Heading" => Some(line(String::new(), props::text(el, "text"))),
        "NowPlaying" => Some(line(props::text(el, "artist"), props::text(el, "title"))),
        "List" => props::items(el, "items").first().map(|it| line(String::new(), item_text(it))),
        // The first thing still to do.
        "Checklist" => {
            let items = props::items(el, "items");
            let open = items.iter().find(|it| !it["done"].as_bool().unwrap_or(false)).or(items.first());
            open.map(|it| line(String::new(), item_text(it)))
        }
        "Agenda" => props::items(el, "items").first().map(|it| line(props::display(&it["at"]), item_text(it))),
        "KeyValue" => props::items(el, "items").first().map(|it| line(props::display(&it["key"]), props::display(&it["value"]))),
        _ => None,
    }
}

fn prose(el: &Value) -> Option<Gist> {
    match props::ty(el) {
        "Text" | "Markdown" | "Quote" | "Callout" | "Badge" => Some(line(String::new(), props::text(el, "text"))),
        _ => None,
    }
}

/// An item as plain text: a string, or an object's `text` (or `title`).
fn item_text(it: &Value) -> String {
    match it {
        Value::Object(_) => props::display(if it["text"].is_null() { &it["title"] } else { &it["text"] }),
        other => props::display(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_first_number_heading_or_item_in_document_order() {
        let system = json!({ "type": "Grid", "children": [
            { "type": "Metric", "props": { "label": "CPU", "value": 12, "unit": "%" } },
            { "type": "Metric", "props": { "label": "Memory", "value": 40, "unit": "%" } } ] });
        assert_eq!(gist(&system), Some(Gist { label: "CPU".into(), value: "12".into(), unit: "%".into(), numeric: true }));
        // A pattern and a heading: the heading (a song title), not the decoration.
        let music = json!({ "type": "Stack", "children": [
            { "type": "Pattern", "props": { "kind": "rings" } },
            { "type": "Heading", "props": { "text": "Blue in Green" } },
            { "type": "Text", "props": { "text": "Miles Davis" } } ] });
        assert_eq!(gist(&music).unwrap().value, "Blue in Green");
        let todo = json!({ "type": "List", "props": { "items": ["Call the bank", "Groceries"] } });
        assert_eq!(gist(&todo).unwrap().value, "Call the bank");
        let checks = json!({ "type": "Checklist", "props": { "items": [{ "text": "Milk", "done": true }, "Bread"] } });
        assert_eq!(gist(&checks).unwrap().value, "Bread");
    }

    #[test]
    fn text_only_when_nothing_else_and_empty_values_are_skipped() {
        let note = json!({ "type": "Stack", "children": [
            { "type": "Text", "props": { "text": "Remember the keys" } },
            { "type": "Heading", "props": { "text": "" } },
            { "type": "List", "props": { "items": [] } } ] });
        assert_eq!(gist(&note).unwrap().value, "Remember the keys");
        let hn = json!({ "type": "Stack", "children": [
            { "type": "Text", "props": { "text": "Front page" } },
            { "type": "List", "props": { "items": [{ "title": "Show HN: a tiny OS" }] } } ] });
        assert_eq!(gist(&hn).unwrap().value, "Show HN: a tiny OS");
        assert_eq!(gist(&json!({ "type": "Pattern" })), None);
    }
}
