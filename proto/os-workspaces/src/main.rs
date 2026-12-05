//! os-ws: intent workspaces (docs/workspaces.md, phase 1).
//!
//! One binary: `os-ws daemon [--supervise]` follows Hyprland's event socket (layer-1 launches after the
//! launch dwell, compose requests to the shell after the compose dwell, staleness, change detection);
//! every other subcommand is a short CLI call. See `os-ws help`.

#[path = "../../prefix.rs"]
mod prefix;
mod apply;
mod cli;
mod ctl;
mod daemon;
mod defs;
mod dsp;
mod hypr;
mod layout;
mod paths;
/// The plate ring (os-ui keeps the one list; this crate does not link gpui).
#[path = "../../os-ui/src/plates.rs"]
mod plates;
mod prompt;
mod state;
mod sync;
mod urlcheck;
mod userset;
mod util;

fn main() {
    // Every file os-ws creates is private to the user (dirs 0700, files 0600).
    unsafe {
        libc::umask(0o077);
    }
    paths::load_env_file();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let json = match args.iter().position(|a| a == "--json") {
        Some(p) => {
            args.remove(p);
            true
        }
        None => false,
    };
    let code = cli::run(&args, json);
    std::process::exit(code);
}
