// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 TJ Downes

//! Start at login (spec 076): a LaunchAgent on macOS, the `Run` registry key of the user on Windows, an XDG autostart entry on Linux.
//! Everything is per user and written only when the Settings switch changes.
//! shortcut: the entry names the program where it was when the switch was set; after moving the app, switch it off and on.

use std::path::{Path, PathBuf};

/// Add or remove the entry. `Err` is a sentence for the status line.
pub fn set(on: bool) -> Result<(), String> {
    let program = if on { Some(program()?) } else { None };
    apply(program.as_deref())
}

/// What to start: the AppImage file (the running program is inside its temporary mount), else this executable.
fn program() -> Result<String, String> {
    let path = crate::update_install::appimage().map_or_else(std::env::current_exe, Ok).map_err(|e| format!("cannot tell where the app is: {e}"))?;
    checked(path)
}

fn checked(path: PathBuf) -> Result<String, String> {
    if cfg!(target_os = "macos") && (path.starts_with("/Volumes") || path.components().any(|c| c.as_os_str() == "AppTranslocation")) {
        return Err("move matterless to the Applications folder first".into());
    }
    // the path is written into a file a system service reads: no line breaks or other control characters
    path.to_str().filter(|p| !p.chars().any(char::is_control)).map(str::to_string).ok_or_else(|| "the app's path cannot be written to a startup entry".into())
}

#[cfg_attr(windows, allow(dead_code))] // used by the macOS branch of `apply`; tested everywhere
fn launch_agent(program: &str) -> String {
    let program = program.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>io.github.tjdownes.matterless</string>\n<key>ProgramArguments</key><array><string>{program}</string></array>\n<key>RunAtLoad</key><true/>\n<key>LimitLoadToSessionType</key><string>Aqua</string>\n</dict></plist>\n"
    )
}

#[cfg_attr(windows, allow(dead_code))]
/// The `Exec` value is quoted as the Desktop Entry specification says: inside quotes `"`, `` ` ``, `$` and `\` are escaped with a
/// backslash, every backslash is then doubled for the string value, and `%` is doubled so it is no field code.
fn desktop_entry(program: &str) -> String {
    let mut exec = String::new();
    for c in program.chars() {
        match c {
            '\\' => exec.push_str(r"\\\\"),
            '"' | '`' | '$' => exec.extend(['\\', '\\', c]),
            '%' => exec.push_str("%%"),
            c => exec.push(c),
        }
    }
    format!("[Desktop Entry]\nType=Application\nName=matterless\nExec=\"{exec}\"\nIcon=matterless\nTerminal=false\n")
}

#[cfg(not(windows))]
fn entry_file() -> Result<PathBuf, String> {
    let (dir, name) = if cfg!(target_os = "macos") {
        (crate::userdirs::home().map(|h| h.join("Library/LaunchAgents")), "io.github.tjdownes.matterless.plist")
    } else {
        (crate::userdirs::config().map(|c| c.join("autostart")), "matterless.desktop")
    };
    dir.map(|d| d.join(name)).ok_or_else(|| "there is no home folder".into())
}

#[cfg(not(windows))]
fn apply(program: Option<&str>) -> Result<(), String> {
    let text = program.map(if cfg!(target_os = "macos") { launch_agent } else { desktop_entry });
    write(&entry_file()?, text.as_deref()).map_err(|e| format!("could not change the startup entry: {e}"))
}

/// Write the file (whole or not at all), or remove it.
#[cfg(not(windows))]
fn write(file: &Path, text: Option<&str>) -> std::io::Result<()> {
    let Some(text) = text else {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)
}

/// `reg.exe` from the system folder: the registry without `unsafe` or another library.
#[cfg(windows)]
fn apply(program: Option<&str>) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    if cfg!(test) {
        return Ok(()); // the registry has no scratch copy
    }
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let root = std::env::var_os("SystemRoot").ok_or("there is no SystemRoot")?;
    let reg = |args: &[&str]| {
        let exe = Path::new(&root).join(r"System32\reg.exe");
        let status = std::process::Command::new(exe).args(args).creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */).output();
        status.map(|o| o.status.success()).map_err(|e| format!("could not change the startup entry: {e}"))
    };
    let done = match program {
        Some(p) => reg(&["add", KEY, "/v", "matterless", "/t", "REG_SZ", "/d", &format!("\"{p}\""), "/f"])?,
        // deleting what is not there fails too: that is fine
        None => reg(&["delete", KEY, "/v", "matterless", "/f"])? || !reg(&["query", KEY, "/v", "matterless"])?,
    };
    if done { Ok(()) } else { Err("Windows refused to change the startup entry".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_escaped_for_their_file() {
        assert!(launch_agent("/A & <B>/matterless").contains("<string>/A &amp; &lt;B&gt;/matterless</string>"));
        assert!(desktop_entry("/opt/my apps/m").contains("\nExec=\"/opt/my apps/m\"\n"));
        assert!(desktop_entry(r#"/a$b`c"d\e%f"#).contains(r#"Exec="/a\\$b\\`c\\"d\\\\e%%f""#));
    }

    #[test]
    fn odd_paths_are_refused() {
        assert!(checked("/tmp/a\nExec=evil".into()).is_err());
        assert_eq!(checked("/opt/matterless".into()), Ok("/opt/matterless".into()));
        if cfg!(target_os = "macos") {
            assert!(checked("/Volumes/matterless/matterless.app/Contents/MacOS/matterless".into()).is_err());
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn the_entry_is_written_and_removed() {
        let dir = std::env::temp_dir().join(format!("matterless-autostart-{}", std::process::id()));
        let file = dir.join("autostart/matterless.desktop");
        write(&file, Some("x")).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "x");
        write(&file, None).unwrap();
        write(&file, None).unwrap(); // already gone
        assert!(!file.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
