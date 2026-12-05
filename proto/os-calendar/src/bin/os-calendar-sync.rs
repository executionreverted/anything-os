//! os-calendar-sync: syncs the connected calendar accounts (os_calendar::sync), as the user timer
//! os-calendar-sync.timer runs it every 10 minutes and the shell, Settings and the agent's tools ask for
//! it after a change.
//!
//!   os-calendar-sync                    one sync of every account; the outcome goes to
//!                                       ~/.local/state/os/calendar-sync.json, the details to its .log
//!   os-calendar-sync password <account> prints the account's password for vdirsyncer's password.fetch
//!                                       (to vdirsyncer's pipe only; nothing is logged)
use os_calendar::{secret, sync, Paths};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let p = Paths::new(&os_calendar::home());
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] | ["sync"] => match sync::run(&p, &sync::vdirsyncer_bin()) {
            Ok(st) => {
                let failed: Vec<&String> = st.accounts.iter().filter(|(_, a)| a.error.is_some()).map(|(id, _)| id).collect();
                if !failed.is_empty() {
                    eprintln!("os-calendar-sync: failed for {}", failed.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("os-calendar-sync: {e}");
                std::process::exit(1);
            }
        },
        ["password", account] => match secret::fetch(&p, account) {
            Ok(pw) => println!("{pw}"),
            Err(e) => {
                eprintln!("os-calendar-sync: {e}");
                std::process::exit(1);
            }
        },
        _ => {
            eprintln!("usage: os-calendar-sync [sync | password <account>]");
            std::process::exit(2);
        }
    }
}
