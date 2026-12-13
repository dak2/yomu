use std::{
    ffi::OsString,
    fs, io,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

pub fn path(name: &str) -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home().map(|dir| dir.join(".config")))?
    };
    let (current, legacy) = if cfg!(target_os = "macos") {
        ("Yomu", "Leaf")
    } else {
        ("yomu", "leaf")
    };
    let path = base.join(current).join(name);
    inherit(&path, &base.join(legacy).join(name));
    Some(path)
}

fn inherit(path: &Path, old: &Path) {
    if !path.exists() {
        if let Ok(data) = fs::read(old) {
            if let Err(err) = save(path, data) {
                eprintln!("Could not import preference: {err}");
            }
        }
    }
}

pub fn save(path: &Path, data: impl AsRef<[u8]>) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let temp = tempfile::NamedTempFile::new_in(dir)?;
    fs::write(temp.path(), data)?;
    temp.persist(path)?;
    Ok(())
}

pub fn restore(path: &Path) -> Option<PathBuf> {
    let root = PathBuf::from(OsString::from_vec(fs::read(path).ok()?));
    (root.is_absolute() && root.read_dir().is_ok()).then_some(root)
}

pub fn remember(path: &Path, root: &Path) -> io::Result<()> {
    let bytes = root.as_os_str().as_bytes();
    if fs::read(path).is_ok_and(|prev| prev == bytes) {
        return Ok(());
    }
    save(path, bytes)
}

#[test]
fn missing_or_deleted_projects_are_skipped() {
    let temp = tempfile::tempdir().unwrap();
    let pref = temp.path().join("config/last-folder");
    assert_eq!(restore(&pref), None);
    let project = tempfile::tempdir_in(temp.path()).unwrap();
    remember(&pref, project.path()).unwrap();
    assert_eq!(restore(&pref).as_deref(), Some(project.path()));
    project.close().unwrap();
    assert_eq!(restore(&pref), None);
}

#[test]
fn existing_preferences_are_imported_once_without_modifying_the_original() {
    let temp = tempfile::tempdir().unwrap();
    for name in ["last-folder", "theme", "help-language"] {
        let old = temp.path().join("Leaf").join(name);
        let path = temp.path().join("Yomu").join(name);
        save(&old, b"previous").unwrap();
        inherit(&path, &old);
        assert_eq!(fs::read(&path).unwrap(), b"previous");
        save(&path, b"new").unwrap();
        inherit(&path, &old);
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read(&old).unwrap(), b"previous");
    }
}
