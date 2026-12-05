//! Programs: a file that runs (an ELF executable, an AppImage, a script with a shebang), told from its
//! first bytes and never from its name, so a downloaded `app` without an extension runs like `./app`
//! instead of going to xdg-open (which hands a type nothing claims to the browser).
//!
//! A program with the executable bit runs: a graphical one detached, a command-line one in os-term
//! (kept open after it exits). One without it is never run before the user confirms; the confirm
//! makes it executable (chmod +x where it is readable) and runs it.
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// An ELF executable (a shared library is not one).
    Elf,
    /// An AppImage (an ELF with the AppImage magic).
    AppImage,
    /// A text file starting with `#!`.
    Script,
}

/// Where a program runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// Its own windows: started detached.
    Window,
    /// A command-line program: in os-term, which stays open after it exits.
    Terminal,
}

/// The bytes read to tell a program (the ELF header and its program headers fit).
pub const HEAD: usize = 4096;

/// What the first bytes of a file say it is.
pub fn sniff(head: &[u8]) -> Option<Program> {
    if head.starts_with(b"#!") {
        return Some(Program::Script);
    }
    if !head.starts_with(b"\x7fELF") || head.len() < 52 {
        return None;
    }
    // AppImage: "AI" and the type (1 or 2) in the ELF identification padding.
    if &head[8..10] == b"AI" && matches!(head[10], 1 | 2) {
        return Some(Program::AppImage);
    }
    let wide = head[4] == 2;
    let little = head[5] != 2;
    let u16_at = |o: usize| head.get(o..o + 2).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_at = |o: usize| head.get(o..o + 4).map(|b| if little { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) });
    let u64_at = |o: usize| {
        head.get(o..o + 8).map(|b| {
            let a: [u8; 8] = b.try_into().unwrap();
            if little { u64::from_le_bytes(a) } else { u64::from_be_bytes(a) }
        })
    };
    match u16_at(16)? {
        // ET_EXEC: a fixed-address executable.
        2 => Some(Program::Elf),
        // ET_DYN: a position-independent executable has an interpreter (PT_INTERP); a library has not.
        3 => {
            let (phoff, phentsize, phnum) = if wide {
                (u64_at(0x20)? as usize, u16_at(0x36)? as usize, u16_at(0x38)? as usize)
            } else {
                (u32_at(0x1c)? as usize, u16_at(0x2a)? as usize, u16_at(0x2c)? as usize)
            };
            let interp = (0..phnum.min(64)).any(|i| u32_at(phoff + i * phentsize) == Some(3));
            interp.then_some(Program::Elf)
        }
        _ => None,
    }
}

/// The program at `path`, from its first bytes (None for anything else, or a folder).
pub fn inspect(path: &Path) -> Option<Program> {
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut head = Vec::with_capacity(HEAD);
    file.take(HEAD as u64).read_to_end(&mut head).ok()?;
    sniff(&head)
}

/// Libraries a graphical program links or loads (a Rust or Go program that opens Wayland itself
/// names it as a string too).
const GUI_LIBS: &[&[u8]] = &[
    b"libwayland-client.so",
    b"libX11.so",
    b"libxcb.so",
    b"libgtk-3.so",
    b"libgtk-4.so",
    b"libQt5Gui.so",
    b"libQt6Gui.so",
    b"libSDL2-2.0.so",
    b"libSDL3.so",
    b"libglfw.so",
];

/// Does this ELF's content name a windowing library?
pub fn names_gui_lib(bytes: &[u8]) -> bool {
    GUI_LIBS.iter().any(|lib| bytes.windows(lib.len()).any(|w| w == *lib))
}

/// Graphical or command line: an AppImage is graphical; an ELF is when it names a windowing library
/// (read in 1 MiB pieces, the first 64 MiB); a script runs in the terminal.
pub fn how(path: &Path, program: Program) -> How {
    match program {
        Program::AppImage => How::Window,
        Program::Script => How::Terminal,
        Program::Elf => {
            let Ok(mut file) = std::fs::File::open(path) else { return How::Terminal };
            const PIECE: usize = 1 << 20;
            const KEEP: usize = 32;
            let mut buf = vec![0u8; PIECE + KEEP];
            let mut kept = 0;
            for _ in 0..64 {
                let n = match file.read(&mut buf[kept..kept + PIECE]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let end = kept + n;
                if names_gui_lib(&buf[..end]) {
                    return How::Window;
                }
                // The tail stays, so a name split between two pieces is still found.
                let tail = end.saturating_sub(KEEP);
                buf.copy_within(tail..end, 0);
                kept = end - tail;
            }
            How::Terminal
        }
    }
}

/// Runs without asking (it has an executable bit), or asks first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Run,
    Confirm,
}

/// A file the user may run as it is has its owner's executable bit (what `./app` needs of a file the
/// user owns); without it the user confirms first, every time it lacks the bit.
pub fn gate(mode: u32) -> Gate {
    if mode & 0o100 != 0 { Gate::Run } else { Gate::Confirm }
}

/// `chmod +x` as the shell does it with the usual umask: execute where it can be read.
pub fn executable_mode(mode: u32) -> u32 {
    mode | ((mode & 0o444) >> 2)
}

pub fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)?.permissions().mode();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(executable_mode(mode) & 0o7777))
}

/// os-term's command that runs `$1` and keeps the window until Enter (`$2` and `$3` are the words of
/// the line it shows after: "Exited with code 0, Enter closes").
const HOLD: &str = r#""$1"; printf '\n%s %s, %s\n' "$2" "$?" "$3"; read -r _ || true"#;

/// The argv that starts `path` as `how` (the program's folder is the working folder).
pub fn argv(path: &Path, how: How, exited: &str, closes: &str) -> (String, Vec<std::ffi::OsString>) {
    let dir = path.parent().unwrap_or(Path::new("/"));
    match how {
        How::Window => (path.to_string_lossy().into_owned(), Vec::new()),
        How::Terminal => {
            let title = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
            let args: Vec<std::ffi::OsString> = vec![
                "--working-directory".into(),
                dir.into(),
                "--title".into(),
                title,
                "-e".into(),
                "/bin/sh".into(),
                "-c".into(),
                HOLD.into(),
                "sh".into(),
                path.into(),
                exited.into(),
                closes.into(),
            ];
            ("os-term".into(), args)
        }
    }
}

/// Starts `path` detached (setsid), in its own folder.
pub fn run(path: &Path, how: How) -> std::io::Result<()> {
    let (program, args) = argv(path, how, crate::i18n::t("exited_with"), crate::i18n::t("enter_closes"));
    log::info!("[run] {program} {args:?}");
    let dir = path.parent().unwrap_or(Path::new("/"));
    let mut child = Command::new("setsid").arg("-f").arg(&program).args(&args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    child.wait()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal ELF64 little-endian header with `phnum` program headers of the given types.
    fn elf(e_type: u16, phdrs: &[u32]) -> Vec<u8> {
        let mut v = vec![0u8; 64 + phdrs.len() * 56];
        v[..4].copy_from_slice(b"\x7fELF");
        v[4] = 2;
        v[5] = 1;
        v[6] = 1;
        v[16..18].copy_from_slice(&e_type.to_le_bytes());
        v[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
        v[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
        v[0x38..0x3a].copy_from_slice(&(phdrs.len() as u16).to_le_bytes());
        for (i, t) in phdrs.iter().enumerate() {
            v[64 + i * 56..64 + i * 56 + 4].copy_from_slice(&t.to_le_bytes());
        }
        v
    }

    #[test]
    fn programs_are_told_by_their_bytes() {
        // PT_PHDR (6), PT_INTERP (3), PT_LOAD (1): a PIE executable.
        assert_eq!(sniff(&elf(3, &[6, 3, 1])), Some(Program::Elf));
        assert_eq!(sniff(&elf(2, &[1])), Some(Program::Elf), "a fixed-address executable");
        assert_eq!(sniff(&elf(3, &[1, 2])), None, "a shared library has no interpreter");
        assert_eq!(sniff(&elf(1, &[])), None, "an object file");
        let mut appimage = elf(2, &[1]);
        appimage[8..11].copy_from_slice(b"AI\x02");
        assert_eq!(sniff(&appimage), Some(Program::AppImage));
        assert_eq!(sniff(b"#!/bin/sh\necho hi\n"), Some(Program::Script));
        assert_eq!(sniff(b"#!/usr/bin/env python3\n"), Some(Program::Script));
        for other in [&b"%PDF-1.7"[..], b"PK\x03\x04", b"\x7fEL", b"# a title\n", b""] {
            assert_eq!(sniff(other), None, "{other:?}");
        }
        // A 32-bit big-endian PIE (the offsets differ).
        let mut be = vec![0u8; 52 + 32];
        be[..4].copy_from_slice(b"\x7fELF");
        be[4] = 1;
        be[5] = 2;
        be[16..18].copy_from_slice(&3u16.to_be_bytes());
        be[0x1c..0x20].copy_from_slice(&52u32.to_be_bytes());
        be[0x2a..0x2c].copy_from_slice(&32u16.to_be_bytes());
        be[0x2c..0x2e].copy_from_slice(&1u16.to_be_bytes());
        be[52..56].copy_from_slice(&3u32.to_be_bytes());
        assert_eq!(sniff(&be), Some(Program::Elf));
    }

    #[test]
    fn files_on_disk_regardless_of_their_names() {
        let dir = std::env::temp_dir().join(format!("os-files-program-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app"), elf(3, &[3])).unwrap();
        std::fs::write(dir.join("notes.txt"), b"#!/bin/sh\n").unwrap();
        std::fs::write(dir.join("photo.png"), b"\x89PNG").unwrap();
        assert_eq!(inspect(&dir.join("app")), Some(Program::Elf), "no extension needed");
        assert_eq!(inspect(&dir.join("notes.txt")), Some(Program::Script), "the bytes, not the name");
        assert_eq!(inspect(&dir.join("photo.png")), None);
        assert_eq!(inspect(&dir), None, "a folder");
        // This test binary itself is a real ELF executable.
        let me = std::env::current_exe().unwrap();
        assert_eq!(inspect(&me), Some(Program::Elf));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn graphical_or_command_line() {
        let dir = std::env::temp_dir().join(format!("os-files-gui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut gui = elf(3, &[3]);
        gui.extend_from_slice(b"\0libc.so.6\0libwayland-client.so.0\0");
        std::fs::write(dir.join("gui"), &gui).unwrap();
        // The library's name split across the first 1 MiB piece and the next.
        let mut split = elf(3, &[3]);
        split.resize((1 << 20) - 5, 0);
        split.extend_from_slice(b"libX11.so.6\0");
        std::fs::write(dir.join("split"), &split).unwrap();
        let mut cli = elf(3, &[3]);
        cli.extend_from_slice(b"\0libc.so.6\0libssl.so.3\0");
        std::fs::write(dir.join("cli"), &cli).unwrap();
        assert_eq!(how(&dir.join("gui"), Program::Elf), How::Window);
        assert_eq!(how(&dir.join("split"), Program::Elf), How::Window);
        assert_eq!(how(&dir.join("cli"), Program::Elf), How::Terminal);
        assert_eq!(how(&dir.join("cli"), Program::AppImage), How::Window, "an AppImage is graphical");
        assert_eq!(how(&dir.join("cli"), Program::Script), How::Terminal);
        assert!(names_gui_lib(b"..libgtk-3.so.0.."));
        assert!(!names_gui_lib(b"libgtk-sharp"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_without_the_executable_bit_is_never_run_unasked() {
        assert_eq!(gate(0o100755), Gate::Run);
        assert_eq!(gate(0o100744), Gate::Run);
        assert_eq!(gate(0o100644), Gate::Confirm, "a fresh download");
        assert_eq!(gate(0o100611), Gate::Confirm, "others may run it, the owner may not");
        assert_eq!(executable_mode(0o644), 0o755);
        assert_eq!(executable_mode(0o600), 0o700);
        assert_eq!(executable_mode(0o640), 0o750);
        let dir = std::env::temp_dir().join(format!("os-files-chmod-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("tool");
        std::fs::write(&f, b"#!/bin/sh\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(gate(std::fs::metadata(&f).unwrap().permissions().mode()), Gate::Confirm);
        make_executable(&f).unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(gate(std::fs::metadata(&f).unwrap().permissions().mode()), Gate::Run);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_terminal_runs_the_path_as_an_argument() {
        let path = Path::new("/home/u/Downloads/my tool; rm -rf ~");
        let (prog, args) = argv(path, How::Terminal, "Exited with", "Enter closes");
        assert_eq!(prog, "os-term");
        let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(&args[..4], ["--working-directory", "/home/u/Downloads", "--title", "my tool; rm -rf ~"]);
        assert_eq!(&args[4..8], ["-e", "/bin/sh", "-c", HOLD]);
        assert_eq!(&args[8..], ["sh", "/home/u/Downloads/my tool; rm -rf ~", "Exited with", "Enter closes"], "the path is $1, never part of the script");
        let (prog, args) = argv(path, How::Window, "", "");
        assert_eq!((prog.as_str(), args.len()), ("/home/u/Downloads/my tool; rm -rf ~", 0));
    }
}
