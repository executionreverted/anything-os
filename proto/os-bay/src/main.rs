//! os-bay: isolated, disposable workspaces for agent tasks (see lib.rs).
use os_bay::bay::{self, CreateOpts, LandHow};
use os_bay::{claude, launch, meta};
use std::io::{BufRead, IsTerminal, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const USAGE: &str = "usage:
  os-bay create <repo> [--name NAME] [--harness H] [--intent TEXT] [--json]
  os-bay run <name> [--no-sandbox] -- <command...>
  os-bay list [--json]
  os-bay status <name> [--json]
  os-bay path <name>
  os-bay diff <name>
  os-bay land <name> [--patch [FILE|-]]
  os-bay discard <name> [--yes]
  os-bay freeze <name> | os-bay thaw <name>
  os-bay prune [--days N]
  os-bay hook claude-create | claude-remove | claude-settings";

fn fail(e: impl std::fmt::Display) -> ! {
    eprintln!("os-bay: {e}");
    std::process::exit(1)
}

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2)
}

/// `--key value` from the arguments (removed from them).
fn take_opt(args: &mut Vec<String>, key: &str) -> Option<String> {
    let i = args.iter().position(|a| a == key)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

fn take_flag(args: &mut Vec<String>, key: &str) -> bool {
    match args.iter().position(|a| a == key) {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    }
}

fn open(name: &str) -> bay::Bay {
    bay::open(name).unwrap_or_else(|e| fail(e))
}

fn age(created: u64) -> String {
    let s = meta::now().saturating_sub(created);
    match s {
        0..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }
    let verb = args.remove(0);
    match verb.as_str() {
        "create" => {
            let json = take_flag(&mut args, "--json");
            let name = take_opt(&mut args, "--name");
            let harness = take_opt(&mut args, "--harness");
            let intent = take_opt(&mut args, "--intent");
            let [repo] = args.as_slice() else { usage() };
            let c = bay::create(CreateOpts { repo: PathBuf::from(repo), name, harness, intent }).unwrap_or_else(|e| fail(e));
            for w in &c.warnings {
                eprintln!("os-bay: {w}");
            }
            if json {
                println!("{}", os_bay::to_json(&open(&c.meta.name), None));
            } else {
                println!("bay {} ready ({}) on branch {}\n{}", c.meta.name, c.meta.backend.word(), c.meta.branch, c.tree.display());
            }
        }
        "run" => {
            let no_sandbox = take_flag(&mut args, "--no-sandbox");
            let Some(dd) = args.iter().position(|a| a == "--") else { usage() };
            let cmd: Vec<String> = args.split_off(dd + 1);
            args.pop();
            let ([name], false) = (args.as_slice(), cmd.is_empty()) else { usage() };
            let b = open(name);
            let l = launch::argv(&b, &cmd, !no_sandbox);
            for n in &l.notes {
                eprintln!("os-bay: {n}");
            }
            let mut b = b;
            if b.meta.harness.is_none() {
                b.meta.harness = cmd.first().and_then(|c| std::path::Path::new(c).file_name()).map(|s| s.to_string_lossy().into_owned());
                let _ = b.meta.write(&b.paths.meta);
            }
            let err = Command::new(&l.argv[0]).args(&l.argv[1..]).current_dir(&b.paths.tree).exec();
            fail(format!("{}: {err}", l.argv[0]));
        }
        "list" => {
            let json = take_flag(&mut args, "--json");
            let bays = bay::list();
            if json {
                println!("{}", serde_json::Value::Array(bays.iter().map(|b| os_bay::to_json(b, None)).collect()));
                return;
            }
            if bays.is_empty() {
                println!("no bays");
            }
            for b in bays {
                let live = os_bay::scope::live(&b.meta.name);
                let origin = std::path::Path::new(&b.meta.origin).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                println!("{:<24} {:<8} {:>4} {:<16} {}", b.meta.name, os_bay::state_word(&b.meta, live), age(b.meta.created), origin, b.meta.harness.as_deref().unwrap_or("-"));
            }
            if let Some(f) = os_bay::paths::free_bytes(&os_bay::paths::bays_dir()) {
                println!("free: {}", bay::human(f));
            }
        }
        "status" => {
            let json = take_flag(&mut args, "--json");
            let [name] = args.as_slice() else { usage() };
            let b = open(name);
            let s = bay::status(&b);
            if json {
                println!("{}", os_bay::to_json(&b, Some(&s)));
                return;
            }
            let m = &b.meta;
            println!("bay       {} ({})", m.name, os_bay::state_word(m, s.live));
            println!("tree      {}", b.paths.tree.display());
            println!("origin    {}  base {}", m.origin, &m.base[..m.base.len().min(10)]);
            println!("branch    {}  ({} commits ahead)", m.branch, s.ahead);
            println!("changes   {}", if s.shortstat.is_empty() { "none" } else { &s.shortstat });
            println!("processes {}{}", s.live.procs, if s.live.frozen { " (frozen)" } else { "" });
            println!("made by   {}, {} ago", m.backend.word(), age(m.created));
            if let Some(x) = s.exclusive {
                println!("own data  {}", bay::human(x));
            }
            if let Some(f) = s.free {
                println!("disk free {}", bay::human(f));
            }
            if let Some(l) = &m.landed {
                println!("landed    {} {} ({} ago)", l.how, l.target, age(l.at));
            }
            for w in &s.warnings {
                println!("warning   {w}");
            }
        }
        "path" => {
            let [name] = args.as_slice() else { usage() };
            println!("{}", open(name).paths.tree.display());
        }
        "diff" => {
            let [name] = args.as_slice() else { usage() };
            let patch = bay::diff(&open(name)).unwrap_or_else(|e| fail(e));
            if std::io::stdout().is_terminal() {
                let pager = std::env::var("PAGER").ok().filter(|p| !p.is_empty() && !p.contains(char::is_whitespace)).unwrap_or_else(|| "less".into());
                if let Ok(mut child) = Command::new(&pager).args(if pager == "less" { vec!["-R", "-F", "-X"] } else { vec![] }).stdin(Stdio::piped()).spawn() {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(if patch.is_empty() { b"no changes\n" } else { patch.as_bytes() });
                    }
                    let _ = child.wait();
                    return;
                }
            }
            print!("{patch}");
        }
        "land" => {
            let patch = args.iter().position(|a| a == "--patch");
            let how = match patch {
                Some(i) => {
                    args.remove(i);
                    let target = (i < args.len() && !args[i].starts_with("--")).then(|| args.remove(i));
                    Some(target)
                }
                None => None,
            };
            let [name] = args.as_slice() else { usage() };
            let mut b = open(name);
            let how = match how {
                None => LandHow::Branch,
                Some(Some(t)) if t == "-" => {
                    print!("{}", bay::diff(&b).unwrap_or_else(|e| fail(e)));
                    return;
                }
                Some(Some(t)) => LandHow::Patch(PathBuf::from(t)),
                Some(None) => LandHow::Patch(b.paths.dir.join("land.patch")),
            };
            println!("{}", bay::land(&mut b, how).unwrap_or_else(|e| fail(e)));
        }
        "discard" => {
            let yes = take_flag(&mut args, "--yes") || take_flag(&mut args, "-y");
            let [name] = args.as_slice() else { usage() };
            let b = open(name);
            if !yes {
                let s = bay::status(&b);
                eprintln!("Discard bay {name}? This stops its {} process(es) and deletes its working copy for good.", s.live.procs);
                if !s.shortstat.is_empty() {
                    eprintln!("It has changes: {}", s.shortstat);
                }
                if b.meta.landed.is_none() && !s.shortstat.is_empty() {
                    eprintln!("They were never landed (os-bay land {name}).");
                }
                eprint!("Type the bay's name to discard it: ");
                let _ = std::io::stderr().flush();
                let mut line = String::new();
                let _ = std::io::stdin().lock().read_line(&mut line);
                if line.trim() != name {
                    fail("not discarded");
                }
            }
            bay::discard(name).unwrap_or_else(|e| fail(e));
            println!("discarded bay {name}");
        }
        "freeze" | "thaw" => {
            let [name] = args.as_slice() else { usage() };
            open(name);
            os_bay::scope::freeze(name, verb == "freeze").unwrap_or_else(|e| fail(e));
            println!("{} bay {name}", if verb == "freeze" { "froze" } else { "thawed" });
        }
        "prune" => {
            let days = take_opt(&mut args, "--days").map(|d| d.parse().unwrap_or_else(|_| usage())).unwrap_or(bay::PRUNE_DAYS);
            let c = bay::prune_candidates(days);
            if c.is_empty() {
                println!("no idle bays older than {days} days");
            }
            for b in c {
                println!("{:<24} {:>4}  {}   os-bay discard {}", b.meta.name, age(b.meta.created), os_bay::state_word(&b.meta, Default::default()), b.meta.name);
            }
        }
        "hook" => {
            let [which] = args.as_slice() else { usage() };
            match which.as_str() {
                "claude-create" => match claude::worktree_create() {
                    // The last stdout line is the worktree path Claude Code reads.
                    Ok(path) => println!("{path}"),
                    Err(e) => fail(e),
                },
                "claude-remove" => match claude::worktree_remove() {
                    Ok(msg) => eprintln!("os-bay: {msg}"),
                    Err(e) => fail(e),
                },
                "claude-settings" => println!("{}", claude::settings_snippet()),
                _ => usage(),
            }
        }
        "-h" | "--help" | "help" => println!("{USAGE}"),
        _ => usage(),
    }
}
