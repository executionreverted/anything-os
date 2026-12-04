//! Scheduled jobs in the shell (os-rules job.rs). The engine thread (rules.rs) hands over a rule's
//! agent prompt with its job settings; this file words the turn (the user's prompt, the context the
//! job attaches as fenced data, where the result goes), queues it as the job's model class
//! (`PromptKind::Rule(task)`, so Models by task picks its model), remembers which turn is the job's
//! and, when that turn ends, delivers the reply: the Island (the caption), a notification, a note file
//! (appended, inside the home folder), or the agent's own tile or collection writes the prompt asked
//! for. The reply becomes the rule's last result, which Settings > Automations shows.
//!
//! A rule's agent prompt without a job block runs as a job with the defaults (automation models, the
//! Island). The morning brief (os-rules `BRIEF_ID`) replaces the new-day review while it is on.
use crate::fallback::Task;
use crate::{i18n, PromptKind, Shell};
use os_rules::job::{self, Deliver, Job};
use os_rules::model::place_ok;
use os_rules::store;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// Job turns waiting in the queue at most (a skipped turn's entry falls out).
const WAITING_MAX: usize = 16;
/// Notifications attached to a job at most (newest first).
const NOTES_MAX: usize = 12;

/// A job's turn: which rule, where its result goes, and the prompt text that identifies it in the queue.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JobTurn {
    pub id: String,
    pub name: String,
    pub deliver: Deliver,
    text: String,
}

#[derive(Default)]
pub(crate) struct Jobs {
    waiting: VecDeque<JobTurn>,
    /// The job whose turn is running.
    current: Option<JobTurn>,
}

/// The model class a job runs as.
pub(crate) fn task_of(job: &Job) -> Task {
    match job.task.as_str() {
        "background" => Task::Background,
        "chat" => Task::Chat,
        _ => Task::Automation,
    }
}

/// What the agent is told about where its reply goes.
fn deliver_line(id: &str, d: &Deliver, lang: &str) -> String {
    match d {
        Deliver::Island => format!("Put anything longer on the desktop as tiles. Your final reply is shown in the Island: one or two short sentences in {lang}."),
        Deliver::Notify => format!("Your final reply becomes a notification: at most five short lines in {lang}, no greeting, no Markdown headings."),
        Deliver::Note(p) => format!(
            "Your final reply is saved to the note {p} by the OS: write the full result there in {lang}, in Markdown (headings and \
             lists are fine). Do not write the file yourself."
        ),
        Deliver::Tile => format!(
            "Show the result on the desktop in the tile with id {}: tile_patch or render_ui with that id, replacing what it showed \
             before (create it the first time). Then reply in one short sentence in {lang}.",
            job::tile_id(id)
        ),
        Deliver::Collection(c) => format!(
            "Add the result as one new item to the collection \"{c}\" (collection_upsert; collection_create first if it does not \
             exist). Then reply in one short sentence in {lang}."
        ),
        Deliver::Scroll => format!(
            "Your final reply is shown to the user as a scroll, a document they read at leisure: write the full result in {lang} \
             in Markdown (short headings, lists, checklists and tables are fine), no greeting. Do not call artifact_create yourself."
        ),
    }
}

/// The turn's text: the job's words, the event data (os-rules `fill_agent`) and the context block.
pub(crate) fn prompt_text(name: &str, prompt: &str, data: &str, context: &str, id: &str, deliver: &Deliver, lang: &str) -> String {
    let blocks: String = [data, context].iter().filter(|b| !b.is_empty()).map(|b| format!("{b}\n")).collect();
    format!(
        "[OS scheduled job \"{name}\"] A job the user scheduled runs now. Its instructions: {prompt}\n{blocks}Do it now. {}",
        deliver_line(id, deliver, lang)
    )
}

/// Appends a job's reply to its note, under a dated heading. The note must stay a plain file in the
/// home folder (no link out of it, no hidden or protected place), checked again where it resolves.
pub(crate) fn append_note(home: &Path, path: &Path, name: &str, when: &str, reply: &str) -> Result<(), String> {
    place_ok(path, home)?;
    let dir = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let real = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?.join(path.file_name().ok_or("no file name")?);
    let home_real = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    place_ok(&real, &home_real)?;
    if std::fs::symlink_metadata(&real).is_ok_and(|m| !m.is_file()) {
        return Err(format!("{} is not a plain file", real.display()));
    }
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&real).map_err(|e| format!("{}: {e}", real.display()))?;
    writeln!(f, "\n## {name}, {when}\n\n{}\n", reply.trim()).map_err(|e| e.to_string())
}

/// Whether the morning brief job is on (then the new-day review does not run as well).
pub(crate) fn brief_on() -> bool {
    store::get(&crate::home_dir(), job::BRIEF_ID).is_some_and(|r| r.enabled)
}

impl Shell {
    /// The engine thread handed over a job's prompt: word it and queue it as its model class.
    pub(crate) fn queue_job(&mut self, id: String, name: String, prompt: String, data: String, job: Job) {
        let context = job::context_block(&self.job_context(&job.with));
        let text = prompt_text(&name, &prompt, &data, &context, &id, &job.deliver, i18n::lang_name());
        let jobs = &mut self.jobs;
        jobs.waiting.push_back(JobTurn { id, name, deliver: job.deliver.clone(), text: text.clone() });
        while jobs.waiting.len() > WAITING_MAX {
            jobs.waiting.pop_front();
        }
        self.queue.push_back((PromptKind::Rule(task_of(&job)), text));
    }

    /// The context a job asked for, gathered now (each part says "none" when empty).
    fn job_context(&self, with: &[String]) -> Vec<(&'static str, Vec<String>)> {
        let now = chrono::Local::now();
        let today = now.date_naive();
        job::WITH
            .iter()
            .filter(|w| with.iter().any(|x| x == *w))
            .map(|w| {
                let lines = match *w {
                    "calendar" => {
                        let a = crate::bar::calendar::read(&crate::home_dir(), today, today);
                        let events = a.events.iter().filter(|e| e.day == today).map(|e| {
                            let at = e.time.map_or_else(|| "all day".to_string(), |t| t.format("%H:%M").to_string());
                            if e.place.is_empty() { format!("{at} {}", e.title) } else { format!("{at} {} ({})", e.title, e.place) }
                        });
                        let notes = a.notes.get(&today).into_iter().flatten().map(|n| format!("note: {n}"));
                        events.chain(notes).collect()
                    }
                    "reminders" => {
                        let end = today.succ_opt().and_then(|d| d.and_hms_opt(0, 0, 0)).and_then(|t| t.and_local_timezone(chrono::Local).earliest()).map_or(u64::MAX, |t| t.timestamp() as u64);
                        crate::reminders::upcoming()
                            .into_iter()
                            .filter(|r| r.at < end)
                            .map(|r| {
                                let at = chrono::DateTime::from_timestamp(r.at as i64, 0).map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
                                format!("{at} {}", r.text)
                            })
                            .collect()
                    }
                    "notifications" => self
                        .notices
                        .list
                        .iter()
                        .rev()
                        .filter(|n| n.held || !n.read)
                        .take(NOTES_MAX)
                        .map(|n| {
                            let body: String = n.body.chars().take(160).collect();
                            if body.is_empty() { format!("{}: {}", n.app, n.summary) } else { format!("{}: {}: {body}", n.app, n.summary) }
                        })
                        .collect(),
                    _ => crate::bar::shared()
                        .and_then(|hub| hub.read().weather.clone())
                        .map(|wx| vec![format!("{}: {:.0}°C, {:?}, read at {}", wx.place, wx.temp, crate::bar::weather::sky(wx.code), wx.at)])
                        .unwrap_or_default(),
                };
                (*w, lines)
            })
            .collect()
    }

    /// The name of the job whose turn runs now (the model-error modal says what failed).
    pub(crate) fn jobs_current_name(&self) -> Option<String> {
        self.jobs.current.as_ref().map(|t| t.name.clone())
    }

    /// A prompt goes out: a job's turn is remembered until it ends (a refused turn sent again to the
    /// next model keeps it).
    pub(crate) fn job_started(&mut self, kind: PromptKind, text: &str) {
        let jobs = &mut self.jobs;
        if !matches!(kind, PromptKind::Rule(_)) {
            jobs.current = None;
            return;
        }
        if jobs.current.as_ref().is_some_and(|c| c.text == text) {
            return;
        }
        jobs.current = jobs.waiting.iter().position(|t| t.text == text).and_then(|i| jobs.waiting.remove(i));
    }

    /// A turn ended with `reply`: a job's reply goes where the job says and becomes its last result.
    /// True when the job showed the result itself (the caption is not needed).
    pub(crate) fn job_finished(&mut self, reply: &str) -> bool {
        let Some(turn) = self.jobs.current.take() else { return false };
        let markdown = reply;
        let reply = reply.replace("**", "");
        // Every finished job is a DONE ticket in the Queue (queue.rs).
        let first = reply.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
        self.island.queue.push_done(turn.name.clone(), first, !reply.trim().is_empty());
        let home = crate::home_dir();
        if !reply.trim().is_empty() {
            let (h, id, r) = (home.clone(), turn.id.clone(), reply.clone());
            std::thread::spawn(move || store::set_result(&h, &id, &r));
        }
        match &turn.deliver {
            Deliver::Notify if !reply.trim().is_empty() => {
                let v = serde_json::json!({ "app": i18n::t("rules_app"), "title": turn.name, "text": reply.trim(), "level": "normal" });
                self.agent_notice(&v.to_string());
                true
            }
            Deliver::Note(p) if !reply.trim().is_empty() => {
                let path: PathBuf = os_rules::model::expand(p, &home);
                let when = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
                match append_note(&home, &path, &turn.name, &when, &reply) {
                    Ok(()) => self.show_caption(&turn.name.to_uppercase(), &i18n::tf("job_saved_note", p), false, 4.0),
                    Err(e) => {
                        log::warn!("[jobs] {}: note {}: {e}", turn.id, path.display());
                        self.file_quiet(i18n::tf("job_note_failed", e));
                    }
                }
                true
            }
            // A new version of the job's own scroll, opened at once (Settings > Automations picks where results go).
            Deliver::Scroll if !reply.trim().is_empty() => {
                let id = job::scroll_id(&turn.id);
                let when = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
                match os_docs::Store::open_default().put(&id, &turn.name, markdown.trim(), &when, os_docs::now_secs()) {
                    Ok(_) => {
                        self.reload_artifacts();
                        self.show_scroll(&id);
                    }
                    Err(e) => {
                        log::warn!("[jobs] {}: scroll: {e}", turn.id);
                        self.show_caption(&turn.name.to_uppercase(), reply.trim(), false, 8.0);
                    }
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_prompts_say_where_the_result_goes() {
        let t = prompt_text("Brief", "Brief me", "", "<job-context>\ncalendar: none\n</job-context>", "morning-brief", &Deliver::Notify, "English");
        assert!(t.starts_with("[OS scheduled job \"Brief\"]") && t.contains("Its instructions: Brief me\n<job-context>"), "{t}");
        assert!(t.contains("becomes a notification"), "{t}");
        assert!(prompt_text("x", "y", "", "", "news", &Deliver::Tile, "English").contains("tile with id job-news"));
        let scroll = prompt_text("Brief", "Brief me", "", "", "morning-brief", &Deliver::Scroll, "Turkish");
        assert!(scroll.contains("shown to the user as a scroll") && scroll.contains("in Turkish in Markdown"), "{scroll}");
        assert!(prompt_text("x", "y", "", "", "news", &Deliver::Collection("reads".into()), "English").contains("collection \"reads\""));
        assert!(prompt_text("x", "y", "", "", "news", &Deliver::Note("~/Notes/n.md".into()), "Turkish").contains("saved to the note ~/Notes/n.md"));
        assert_eq!(task_of(&Job { task: "background".into(), ..Job::default() }), Task::Background);
        assert_eq!(task_of(&Job::default()), Task::Automation);
    }

    #[test]
    fn notes_are_appended_inside_home_only() {
        let home = std::env::temp_dir().join(format!("os-jobs-note-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let note = home.join("Notes/brief.md");
        append_note(&home, &note, "Brief", "2026-12-04 08:30", "Two meetings.").unwrap();
        append_note(&home, &note, "Brief", "2026-12-07 08:30", "Quiet day.").unwrap();
        let text = std::fs::read_to_string(&note).unwrap();
        assert!(text.contains("## Brief, 2026-12-04 08:30\n\nTwo meetings.") && text.contains("Quiet day."), "{text}");
        assert!(append_note(&home, &home.join(".config/os/x.md"), "x", "", "y").is_err());
        assert!(append_note(&home, Path::new("/tmp/x.md"), "x", "", "y").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/tmp", home.join("Out")).unwrap();
            assert!(append_note(&home, &home.join("Out/x.md"), "x", "", "y").is_err(), "a link out of home");
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn every_string_is_translated() {
        for k in ["job_saved_note", "job_note_failed", "job_capped", "ob_brief_title"] {
            assert!(!i18n::t(k).is_empty() && i18n::t(k) != k, "{k}");
        }
    }
}
