//! INSTALLED: the sections installed apps and the agent add in settings.d (ext.rs holds their state).
//! One plate per section, grouped (apps, media, devices, ...): its icon, title and where it came from,
//! then its rows drawn like every built-in row. A section in the user's folder that is not enabled
//! yet shows a review card instead: what each row reads, writes or runs, ENABLE and REMOVE. A file
//! that cannot be used shows its errors.
use super::Body;
use crate::ext::rid;
use crate::{i18n, ui, Settings};
use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, SharedString};
use os_setext::store::Loaded;
use os_setext::{describe, tilde, Kind, Origin, GROUPS};
use os_ui::icons::{icon, Icon};
use os_ui::style;

/// The os-ui icon of a Lucide name (a package when the set has no such icon).
pub fn ext_icon(name: &str) -> Icon {
    Icon::ALL.iter().copied().find(|i| i.name() == name).unwrap_or(Icon::Package)
}

fn tr() -> bool {
    i18n::lang() == i18n::Lang::Tr
}

impl Settings {
    pub(super) fn installed_section(&mut self, b: &mut Body, cx: &mut Context<Self>) {
        if self.ext.loaded.is_empty() {
            b.push(ui::module().child(ui::head(i18n::t("ext_none_title"))).child(ui::note(i18n::t("ext_empty"))));
        }
        let focus = self.ext.focus.take();
        for group in GROUPS {
            let members: Vec<Loaded> = self.ext.loaded.iter().filter(|l| l.ext.as_ref().map_or("other", |x| x.group.as_str()) == group).cloned().collect();
            if members.is_empty() {
                continue;
            }
            b.push(div().px(px(4.0)).pt(px(6.0)).child(ui::label(i18n::t(group_key(group))).text_color(style::faint())));
            for l in members {
                if focus.as_deref() == Some(l.id.as_str()) {
                    self.scroll.scroll_to_item(b.out.len());
                }
                let module = b.out.len();
                let plate = self.ext_plate(&l, module, cx);
                b.push(plate);
            }
        }
        let folders = i18n::t("ext_folders").replacen("{}", &self.ext.dirs.system.display().to_string(), 1).replacen("{}", &tilde(&self.ext.dirs.user, &self.ext.env.home), 1);
        b.push(div().px(px(4.0)).child(path_line(folders)));
    }

    fn ext_plate(&mut self, l: &Loaded, module: usize, cx: &mut Context<Self>) -> AnyElement {
        let (glyph, title) = match &l.ext {
            Ok(x) => (ext_icon(&x.icon), x.title.get(tr()).to_string()),
            Err(_) => (Icon::Alert, format!("{}.toml", l.id)),
        };
        let origin = l.origin();
        let tag = match origin {
            Origin::System => i18n::t("ext_system"),
            Origin::User => i18n::t("ext_user"),
            Origin::Agent => i18n::t("ext_agent"),
        };
        let remove = (!l.system).then(|| {
            let file = l.file.clone();
            self.armed_key(format!("ext-rm-{}", l.id), i18n::t("remove"), cx, move |this, cx| this.ext_remove(file.clone(), cx))
        });
        let head = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .px(px(14.0))
            .pt(px(8.0))
            .child(icon(glyph, 18.0, style::muted()))
            .child(div().flex_1().min_w_0().font_family(style::sans()).text_size(px(15.0)).text_color(style::text()).truncate().child(title))
            // Blue marks what the agent made.
            .child(ui::label(tag).text_color(if origin == Origin::Agent { style::agent_text() } else { style::faint() }))
            .children(remove);
        let mut plate = ui::module().p(px(8.0)).gap(px(2.0)).child(head);
        match &l.ext {
            Err(errs) => {
                plate = plate.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .child(ui::error(i18n::t("ext_invalid")))
                        .children(errs.iter().take(12).map(|e| ui::mono(e.clone()).text_color(style::muted())))
                        .child(path_line(tilde(&l.file, &self.ext.env.home))),
                );
            }
            Ok(x) if l.needs_review(&self.ext.settings) => {
                let id = l.id.clone();
                let enable = ui::key(SharedString::from(format!("ext-ok-{}", l.id)), i18n::t("ext_enable"), false)
                    .bg(style::accent())
                    .border_color(style::accent())
                    .text_color(style::accent_ink())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.ext_enable(id.clone(), cx);
                        cx.notify();
                    }));
                let note = if origin == Origin::Agent { "ext_review_agent" } else { "ext_review_user" };
                plate = plate.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        // Red: the section needs the user.
                        .child(div().flex().items_center().gap(px(8.0)).child(div().size(px(6.0)).rounded_full().bg(style::red())).child(ui::label(i18n::t("ext_review")).text_color(style::red())))
                        .child(ui::note(i18n::t(note)))
                        .child(div().flex().flex_col().children(x.rows.iter().map(|r| {
                            let what = describe(r);
                            div()
                                .flex()
                                .items_start()
                                .gap(px(16.0))
                                .py(px(7.0))
                                .border_t_1()
                                .border_color(style::edge())
                                .child(div().w(px(180.0)).flex_none().font_family(style::sans()).text_size(px(13.0)).text_color(style::text()).child(r.label.get(tr()).to_string()))
                                .child(div().flex_1().min_w_0().child(ui::mono(if what.is_empty() { i18n::t("ext_shows_only").to_string() } else { what }).text_color(style::muted())))
                        })))
                        .child(div().flex().items_center().gap(px(12.0)).child(enable).child(path_line(tilde(&l.file, &self.ext.env.home)))),
                );
            }
            Ok(x) => {
                for r in &x.rows {
                    // A line of text reads as a note, not as a setting.
                    if let Kind::Info(t) = &r.kind {
                        plate = plate.child(div().px(px(14.0)).py(px(6.0)).child(ui::note(t.get(tr()).to_string())));
                    } else if let Some(row) = self.setting_row(rid(&x.id, &r.key), module, false, cx) {
                        plate = plate.child(row);
                    }
                }
            }
        }
        plate.into_any_element()
    }

    /// The key's line on the home grid.
    pub(crate) fn installed_summary(&self) -> String {
        match (self.ext.loaded.len(), self.ext.waiting()) {
            (0, _) => i18n::t("ext_none").to_string(),
            (_, w) if w > 0 => i18n::tf("ext_to_review", w),
            (n, _) => i18n::tf("ext_count", n),
        }
    }
}

/// A path (or a line naming paths): mono, faint, never uppercased.
fn path_line(text: String) -> gpui::Div {
    ui::mono(text).text_size(px(11.0)).text_color(style::faint())
}

fn group_key(g: &str) -> &'static str {
    match g {
        "apps" => "grp_apps",
        "media" => "grp_media",
        "devices" => "grp_devices",
        "network" => "grp_network",
        "system" => "grp_system",
        _ => "grp_other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_and_strings() {
        for g in GROUPS {
            assert!(i18n::has(group_key(g)), "{g}");
        }
        for k in ["ext_none_title", "ext_empty", "ext_folders", "ext_system", "ext_user", "ext_agent", "ext_invalid", "ext_enable", "ext_review", "ext_review_agent", "ext_review_user", "ext_shows_only", "ext_none", "ext_to_review", "ext_count", "ext_review_first", "ext_press_again", "ext_not_set", "ext_done", "ext_edit", "sec_installed"] {
            assert!(i18n::has(k), "{k}");
        }
        assert_eq!(ext_icon("film"), Icon::Film);
        assert_eq!(ext_icon("no-such-icon"), Icon::Package);
    }
}
