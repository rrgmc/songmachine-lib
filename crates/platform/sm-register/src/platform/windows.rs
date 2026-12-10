//! Windows: the classes and extensions under `HKEY_CURRENT_USER\Software\Classes`, as the crate
//! docs describe.

use super::*;

use windows_registry::{CURRENT_USER, Key};

pub fn register(_program: &Program, types: &[FileType], exe: &Path) -> Result<()> {
    let classes = CURRENT_USER
        .create("Software\\Classes")
        .context("opening HKCU\\Software\\Classes")?;
    for file_type in types {
        write(&classes, file_type, exe)?;
    }
    Ok(())
}

pub fn unregister(_program: &Program, types: &[FileType]) -> Result<()> {
    let classes = CURRENT_USER
        .create("Software\\Classes")
        .context("opening HKCU\\Software\\Classes")?;
    for file_type in types {
        remove(&classes, file_type);
    }
    Ok(())
}

/// The value, on an extension's key, that keeps the class it pointed at before.
fn previous(file_type: &FileType) -> String {
    format!("{}.Previous", file_type.prog_id)
}

/// Writes the class of `file_type` under `classes`, and points its extensions at it.
pub(super) fn write(classes: &Key, file_type: &FileType, exe: &Path) -> Result<()> {
    let id = file_type.prog_id;
    let class = classes
        .create(id)
        .with_context(|| format!("creating {id}"))?;
    class
        .set_string("", file_type.description)
        .context("naming the class")?;
    // The executable's own icon, which build.rs attaches, so nothing else has to be shipped.
    class
        .create("DefaultIcon")
        .and_then(|icon| icon.set_string("", format!("\"{}\",0", exe.display())))
        .context("setting the document icon")?;
    // Quoted, because a path with a space in it is the ordinary case.
    class
        .create("shell\\open\\command")
        .and_then(|command| command.set_string("", format!("\"{}\" \"%1\"", exe.display())))
        .context("setting the open command")?;

    for extension in file_type.extensions {
        let key = classes
            .create(format!(".{extension}"))
            .with_context(|| format!("creating .{extension}"))?;
        // What it pointed at before, given back by `remove`. Recorded once: a second
        // registration must not record this program as the one before it.
        if let Ok(before) = key.get_string("")
            && !before.is_empty()
            && before != id
        {
            key.set_string(previous(file_type), &before)
                .context("keeping the previous class")?;
        }
        key.set_string("", id)
            .with_context(|| format!("pointing .{extension} at {id}"))?;
        // Listed among the programs that can open it, so Open With offers it even after
        // somebody chooses another.
        key.create("OpenWithProgids")
            .and_then(|list| list.set_string(id, ""))
            .context("adding to OpenWithProgids")?;
    }
    Ok(())
}

/// Takes back what [`write`] wrote, giving each extension back the class it had before, and
/// removing any key left empty. Missing keys are not an error.
pub(super) fn remove(classes: &Key, file_type: &FileType) {
    let id = file_type.prog_id;
    for extension in file_type.extensions {
        let name = format!(".{extension}");
        let Ok(key) = writable(classes, &name) else {
            continue;
        };
        if let Ok(list) = writable(classes, &format!("{name}\\OpenWithProgids")) {
            let _ = list.remove_value(id);
            drop(list);
            if is_empty(classes, &format!("{name}\\OpenWithProgids")) {
                let _ = classes.remove_tree(format!("{name}\\OpenWithProgids"));
            }
        }
        if key.get_string("").is_ok_and(|current| current == id) {
            match key.get_string(previous(file_type)) {
                Ok(before) => {
                    let _ = key.set_string("", &before);
                }
                Err(_) => {
                    let _ = key.remove_value("");
                }
            }
        }
        let _ = key.remove_value(previous(file_type));
        drop(key);
        if is_empty(classes, &name) {
            let _ = classes.remove_tree(&name);
        }
    }
    let _ = classes.remove_tree(id);
}

/// The key `path` under `classes`, opened to change, when it is there: `open` alone reads.
fn writable(classes: &Key, path: &str) -> windows_registry::Result<Key> {
    classes.options().read().write().open(path)
}

/// Whether the key `path` under `classes` holds no value and no key.
fn is_empty(classes: &Key, path: &str) -> bool {
    let Ok(key) = classes.open(path) else {
        return false;
    };
    let no_values = key.values().is_ok_and(|mut v| v.next().is_none());
    let no_keys = key.keys().is_ok_and(|mut k| k.next().is_none());
    no_values && no_keys
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch key under HKCU standing in for `Software\Classes`, removed when dropped.
    struct Scratch(String);

    impl Scratch {
        fn new(name: &str) -> (Self, Key) {
            let path = format!("Software\\SmRegisterTest-{name}-{}", std::process::id());
            let _ = CURRENT_USER.remove_tree(&path);
            let key = CURRENT_USER.create(&path).unwrap();
            (Self(path), key)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(&self.0);
        }
    }

    const TYPE: FileType = FileType {
        extensions: &["smtesta", "smtestb"],
        prog_id: "SongMachine.Test.Package",
        description: "Test package",
    };

    #[test]
    fn writes_the_class_and_points_the_extensions_at_it() {
        let (_scratch, classes) = Scratch::new("write");
        let exe = Path::new(r"D:\tunes\SongMachine\songmachine.exe");
        write(&classes, &TYPE, exe).unwrap();
        let class = classes.open(TYPE.prog_id).unwrap();
        assert_eq!(class.get_string("").unwrap(), "Test package");
        let command = classes
            .open(format!("{}\\shell\\open\\command", TYPE.prog_id))
            .unwrap();
        assert_eq!(
            command.get_string("").unwrap(),
            r#""D:\tunes\SongMachine\songmachine.exe" "%1""#
        );
        for extension in TYPE.extensions {
            let key = classes.open(format!(".{extension}")).unwrap();
            assert_eq!(key.get_string("").unwrap(), TYPE.prog_id);
        }
        remove(&classes, &TYPE);
        assert!(classes.open(TYPE.prog_id).is_err());
        assert!(
            classes.open(".smtesta").is_err(),
            "an empty extension key is left"
        );
    }

    #[test]
    fn gives_an_extension_back_what_it_had_before() {
        let (_scratch, classes) = Scratch::new("previous");
        let first = classes.create(".smtesta").unwrap();
        first.set_string("", "Another.Viewer").unwrap();
        first
            .create("OpenWithProgids")
            .unwrap()
            .set_string("Other.Player", "")
            .unwrap();
        drop(first);

        let exe = Path::new(r"D:\tunes\sm\songmachine.exe");
        write(&classes, &TYPE, exe).unwrap();
        // Twice, as a reinstall does: the class before must stay the other program's.
        write(&classes, &TYPE, exe).unwrap();
        assert_eq!(
            classes.open(".smtesta").unwrap().get_string("").unwrap(),
            TYPE.prog_id
        );

        remove(&classes, &TYPE);
        let first = classes.open(".smtesta").unwrap();
        assert_eq!(first.get_string("").unwrap(), "Another.Viewer");
        assert!(
            first
                .get_string("SongMachine.Test.Package.Previous")
                .is_err()
        );
        let list = classes.open(".smtesta\\OpenWithProgids").unwrap();
        assert!(list.get_string("Other.Player").is_ok());
        assert!(list.get_string(TYPE.prog_id).is_err());
        // The second extension had nothing before, so nothing is left of it.
        assert!(classes.open(".smtestb").is_err());
    }

    #[test]
    fn leaves_an_extension_alone_that_another_program_took_since() {
        let (_scratch, classes) = Scratch::new("taken");
        write(&classes, &TYPE, Path::new(r"D:\tunes\sm\songmachine.exe")).unwrap();
        classes
            .create(".smtesta")
            .unwrap()
            .set_string("", "Another.Program")
            .unwrap();
        remove(&classes, &TYPE);
        assert_eq!(
            classes.open(".smtesta").unwrap().get_string("").unwrap(),
            "Another.Program"
        );
    }
}
