//! Telling the operating system which program opens which files, per user (`--register` and
//! `--unregister`).
//!
//! **The current executable is what gets recorded**, wherever it is, so a portable folder unzipped
//! anywhere works as well as an installed copy; the Windows setup program runs the same command at
//! install time. A console twin (`*-console`) records the windowed program beside it instead, since
//! that is the one a double-click should reach.
//!
//! **Per user, never machine-wide**, so nothing asks for elevation:
//!
//! - **Windows**: `HKEY_CURRENT_USER\Software\Classes`. A class (the program's ProgID) says what the
//!   files are called, their icon (out of the executable's own resources) and how to open them, and
//!   each extension points at it. An extension that pointed at another program before keeps that
//!   program's name, and gets it back on `--unregister`.
//! - **Linux**: `$XDG_DATA_HOME` (`~/.local/share`): the program's desktop entry (its `MimeType=` line
//!   says what it opens), a shared-mime-info definition of any type the program invents, and its
//!   icons. The `.deb` installs the same files system-wide; this is for the tarball and portable
//!   copy.
//! - **macOS**: nothing to write. A bundle's `Info.plist` declares its document types and
//!   LaunchServices reads them when the `.app` is installed, so `--register` only asks it to read
//!   the bundle again, and `--unregister` says to move the bundle to the Trash.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// One icon-theme entry installed on Linux under `hicolor`.
#[derive(Debug, Clone, Copy)]
pub struct Icon {
    /// The icon's name in the `hicolor` theme (and basename of each `<name>.png`).
    pub name: &'static str,
    /// Rendered PNGs as `(pixels, bytes)` pairs (e.g. `(256, png_bytes)`).
    pub pngs: &'static [(u32, &'static [u8])],
}

/// A program that opens files.
#[derive(Debug, Clone, Copy)]
pub struct Program {
    /// The executable's name without extension, which is also its desktop entry's file name on
    /// Linux.
    pub id: &'static str,
    /// What its `.app` is called on macOS, for the messages there.
    pub bundle: &'static str,
    /// Its desktop entry, as the `.deb` installs it: `Exec=` lines naming `id`, which a per-user
    /// registration points at the executable's own path.
    pub desktop_entry: &'static str,
    /// The shared-mime-info definition of the file type it invents, if any, with its file name.
    pub mime_info: Option<(&'static str, &'static str)>,
    /// The icon sets to install into the `hicolor` theme on Linux.
    pub icons: &'static [Icon],
}

/// Files of one kind, as Windows' registry names them.
#[derive(Debug, Clone, Copy)]
pub struct FileType {
    /// The extensions, without the dot.
    pub extensions: &'static [&'static str],
    /// The class the extensions point at: `Vendor.Program.Kind`.
    pub prog_id: &'static str,
    /// What a file of the kind is called, in Explorer's Type column.
    pub description: &'static str,
}

/// What the console twin is called beside the windowed executable.
const CONSOLE_SUFFIX: &str = "-console";

/// The windowed executable beside `exe`, when `exe` is a console twin and it is there.
fn windowed_twin_of(exe: &Path) -> Option<PathBuf> {
    let windowed = exe.file_stem()?.to_str()?.strip_suffix(CONSOLE_SUFFIX)?;
    let mut sibling = exe.with_file_name(windowed);
    if let Some(extension) = exe.extension() {
        sibling.set_extension(extension);
    }
    sibling.is_file().then_some(sibling)
}

/// `path` made absolute and free of links, without Windows' `\\?\` prefix, which Explorer does not
/// understand in a command.
fn tidy(path: &Path) -> PathBuf {
    let Ok(canonical) = path.canonicalize() else {
        return path.to_path_buf();
    };
    match canonical.to_string_lossy().strip_prefix(r"\\?\") {
        Some(stripped) => PathBuf::from(stripped),
        None => canonical,
    }
}

/// The executable a registration names: this one, or the windowed program when this is its
/// console twin.
pub fn executable() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("finding this executable")?;
    let exe = windowed_twin_of(&exe).unwrap_or(exe);
    Ok(tidy(&exe))
}

/// Associates `types` with this executable for the current user, and returns the executable named.
pub fn register(program: &Program, types: &[FileType]) -> Result<PathBuf> {
    let exe = executable()?;
    platform::register(program, types, &exe)?;
    Ok(exe)
}

/// Takes the association of `types` back off. Unregistering twice is harmless.
pub fn unregister(program: &Program, types: &[FileType]) -> Result<()> {
    platform::unregister(program, types)
}

/// The desktop entry of `program`, pointing at `exe`: every `Exec=` line naming the program by its
/// id names the executable instead, and a `TryExec=` before the first hides the entry once the
/// executable has gone.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Tested everywhere, used on Linux.
fn desktop_entry_for(program: &Program, exe: &Path) -> String {
    let exe = exe.to_string_lossy();
    let named = format!("Exec={}", program.id);
    let mut out = String::with_capacity(program.desktop_entry.len() + 2 * exe.len());
    let mut tried = false;
    for line in program.desktop_entry.lines() {
        match line
            .strip_prefix(&named)
            .filter(|rest| rest.is_empty() || rest.starts_with(' '))
        {
            Some(arguments) => {
                if !tried {
                    out.push_str(&format!("TryExec={exe}\n"));
                    tried = true;
                }
                out.push_str(&format!("Exec={}{arguments}\n", quoted(&exe)));
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

/// `exe` as the desktop entry specification wants it in `Exec=`: quoted, with its four escapes,
/// when it holds a reserved character.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn quoted(exe: &str) -> String {
    const RESERVED: &[char] = &[
        ' ', '\t', '\n', '"', '\'', '\\', '>', '<', '~', '|', '&', ';', '$', '*', '?', '#', '(',
        ')', '`',
    ];
    if !exe.contains(RESERVED) {
        return exe.to_owned();
    }
    let escaped = exe
        .replace('\\', r"\\")
        .replace('"', r#"\""#)
        .replace('`', r"\`")
        .replace('$', r"\$");
    format!("\"{escaped}\"")
}

// Each platform's half is a file of its own, named for the platform.
#[cfg(windows)]
#[path = "platform/windows.rs"]
mod platform;

#[cfg(target_os = "linux")]
#[path = "platform/linux.rs"]
mod platform;

#[cfg(target_os = "macos")]
#[path = "platform/macos.rs"]
mod platform;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
#[path = "platform/other.rs"]
mod platform;

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: Program = Program {
        id: "songmachine",
        bundle: "SongMachine",
        desktop_entry: "[Desktop Entry]\nName=SongMachine\nExec=songmachine %f\n\
                        Icon=songmachine\n[Desktop Action browser]\nExec=songmachine\n\
                        Exec=songmachine-other\n",
        mime_info: None,
        icons: &[],
    };

    #[test]
    fn the_entry_points_at_the_executable() {
        let entry = desktop_entry_for(&PROGRAM, Path::new("/opt/sm/songmachine"));
        assert_eq!(
            entry,
            "[Desktop Entry]\nName=SongMachine\nTryExec=/opt/sm/songmachine\n\
             Exec=/opt/sm/songmachine %f\nIcon=songmachine\n[Desktop Action browser]\n\
             Exec=/opt/sm/songmachine\nExec=songmachine-other\n"
        );
    }

    #[test]
    fn a_path_with_a_space_is_quoted() {
        let entry = desktop_entry_for(&PROGRAM, Path::new("/opt/My Apps/songmachine"));
        assert!(
            entry.contains("Exec=\"/opt/My Apps/songmachine\" %f"),
            "{entry}"
        );
    }

    #[test]
    fn the_console_twin_hands_the_registration_to_the_windowed_program() {
        let folder = std::env::temp_dir().join(format!("sm-register-twin-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let extension = if cfg!(windows) { ".exe" } else { "" };
        let windowed = folder.join(format!("songmachine{extension}"));
        let console = folder.join(format!("songmachine-console{extension}"));
        std::fs::write(&console, b"stand-in").unwrap();
        assert_eq!(windowed_twin_of(&console), None);
        std::fs::write(&windowed, b"stand-in").unwrap();
        assert_eq!(windowed_twin_of(&console), Some(windowed.clone()));
        assert_eq!(windowed_twin_of(&windowed), None);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
