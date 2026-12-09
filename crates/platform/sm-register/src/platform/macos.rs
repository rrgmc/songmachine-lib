//! macOS: nothing to write, since the bundle declares its document types; `--register` asks
//! LaunchServices to read the bundle again.

use super::*;
use anyhow::bail;

pub fn register(program: &Program, _types: &[FileType], exe: &Path) -> Result<()> {
    let Some(bundle) = bundle_of(exe) else {
        bail!(
            "this is not inside a .app bundle, and on macOS the file types are declared by the \
             bundle rather than by a command. Use {}.app, the one the installer put in \
             /Applications.",
            program.bundle
        );
    };
    let lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks\
                      /LaunchServices.framework/Support/lsregister";
    let status = std::process::Command::new(lsregister)
        .arg("-f")
        .arg(&bundle)
        .status()
        .context("running lsregister")?;
    if !status.success() {
        bail!("lsregister exited with {status}");
    }
    Ok(())
}

pub fn unregister(program: &Program, _types: &[FileType]) -> Result<()> {
    bail!(
        "on macOS the file types belong to the bundle. Move {}.app to the Trash to remove them.",
        program.bundle
    )
}

/// The `.app` an executable at `Foo.app/Contents/MacOS/foo` sits in.
fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension().is_some_and(|ext| ext == "app"))
    .then(|| bundle.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_bundle_an_executable_is_in() {
        assert_eq!(bundle_of(Path::new("/usr/local/bin/songmachine")), None);
        assert_eq!(
            bundle_of(Path::new(
                "/Applications/SongMachine.app/Contents/MacOS/songmachine"
            )),
            Some(PathBuf::from("/Applications/SongMachine.app"))
        );
    }
}
