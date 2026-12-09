//! Linux: the desktop entry, MIME definition and icons under `$XDG_DATA_HOME`, as the crate docs
//! describe.

use super::*;

pub fn register(program: &Program, _types: &[FileType], exe: &Path) -> Result<()> {
    write(&data_home()?, program, exe)
}

pub fn unregister(program: &Program, _types: &[FileType]) -> Result<()> {
    remove(&data_home()?, program);
    Ok(())
}

/// `$XDG_DATA_HOME`, else `~/.local/share`: the per-user half of the XDG data directories.
fn data_home() -> Result<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("neither XDG_DATA_HOME nor HOME is set, so there is nowhere to register")
}

/// The desktop entry, the MIME definition and the icons, under `share`; then the caches.
pub(super) fn write(share: &Path, program: &Program, exe: &Path) -> Result<()> {
    if let Some((name, xml)) = program.mime_info {
        let dir = share.join("mime/packages");
        std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
        std::fs::write(dir.join(name), xml).context("writing the MIME definition")?;
    }
    let apps = share.join("applications");
    std::fs::create_dir_all(&apps).with_context(|| format!("making {}", apps.display()))?;
    std::fs::write(
        apps.join(format!("{}.desktop", program.id)),
        desktop_entry_for(program, exe),
    )
    .context("writing the desktop entry")?;
    let icons = share.join("icons/hicolor");
    for icon in program.icons {
        for &(size, bytes) in icon.pngs {
            let dir = icons.join(format!("{size}x{size}/apps"));
            std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
            let path = dir.join(format!("{}.png", icon.name));
            std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
        }
    }
    refresh_caches(share);
    Ok(())
}

/// Removes what [`write`] wrote, leaving the shared directories alone.
pub(super) fn remove(share: &Path, program: &Program) {
    if let Some((name, _)) = program.mime_info {
        let _ = std::fs::remove_file(share.join("mime/packages").join(name));
    }
    let _ = std::fs::remove_file(share.join(format!("applications/{}.desktop", program.id)));
    let icons = share.join("icons/hicolor");
    for icon in program.icons {
        for &(size, _) in icon.pngs {
            let _ =
                std::fs::remove_file(icons.join(format!("{size}x{size}/apps/{}.png", icon.name)));
        }
    }
    refresh_caches(share);
}

/// Asks the three caches to notice. Advisory: without them the entry works after the next
/// login, and a minimal system may have none of the commands.
fn refresh_caches(share: &Path) {
    let commands: [(&str, &[&str], PathBuf); 3] = [
        ("update-mime-database", &[], share.join("mime")),
        ("update-desktop-database", &[], share.join("applications")),
        (
            "gtk-update-icon-cache",
            &["-qtf"],
            share.join("icons/hicolor"),
        ),
    ];
    for (command, flags, argument) in commands {
        if !argument.is_dir() {
            continue;
        }
        // Quiet: update-mime-database lectures about XDG_DATA_DIRS on a terminal that only
        // asked to register.
        match std::process::Command::new(command)
            .args(flags)
            .arg(&argument)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            Ok(status) if status.success() => {}
            Ok(status) => tracing::debug!("{command} exited with {status}"),
            Err(error) => tracing::debug!("{command} is not installed: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_removes_the_entry_the_definition_and_the_icons() {
        let share = std::env::temp_dir().join(format!("sm-register-share-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&share);
        let program = Program {
            id: "sm-test",
            bundle: "SM Test",
            desktop_entry: "[Desktop Entry]\nExec=sm-test %f\n",
            mime_info: Some(("sm-test.xml", "<mime-info/>")),
            icons: &[
                Icon {
                    name: "sm-test",
                    pngs: &[(64, b"png64"), (256, b"png256")],
                },
                Icon {
                    name: "sm-test-alt",
                    pngs: &[(32, b"png32")],
                },
            ],
        };
        write(&share, &program, Path::new("/opt/sm/sm-test")).unwrap();
        let entry = std::fs::read_to_string(share.join("applications/sm-test.desktop")).unwrap();
        assert!(entry.contains("Exec=/opt/sm/sm-test %f"), "{entry}");
        assert!(share.join("mime/packages/sm-test.xml").is_file());
        assert!(share.join("icons/hicolor/64x64/apps/sm-test.png").is_file());
        assert!(
            share
                .join("icons/hicolor/256x256/apps/sm-test.png")
                .is_file()
        );
        assert!(
            share
                .join("icons/hicolor/32x32/apps/sm-test-alt.png")
                .is_file()
        );
        remove(&share, &program);
        assert!(!share.join("applications/sm-test.desktop").exists());
        assert!(!share.join("mime/packages/sm-test.xml").exists());
        assert!(!share.join("icons/hicolor/64x64/apps/sm-test.png").exists());
        assert!(
            !share
                .join("icons/hicolor/256x256/apps/sm-test.png")
                .exists()
        );
        assert!(
            !share
                .join("icons/hicolor/32x32/apps/sm-test-alt.png")
                .exists()
        );
        let _ = std::fs::remove_dir_all(&share);
    }
}
