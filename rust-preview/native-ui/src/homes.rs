//! The app used to be called Cockdex, and its data lived under that name.
//! The folders move to the new name once. The old name stays behind as a
//! hidden link: chats, hooks and the bridge plugin still point to it.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

// Only the app's own part: the bridge plugin keeps its records next to it and
// refuses a path with a link in it.
const OLD_HOME: &str = ".cockdex/rust-preview";
const HOME: &str = ".claudex/rust-preview";
const OLD_DATA: &str = "Cockdex";
const DATA: &str = "Claudex";

fn is_link(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        path.symlink_metadata()
            .is_ok_and(|meta| meta.file_attributes() & 0x400 != 0)
    }
    #[cfg(not(windows))]
    path.is_symlink()
}

/// `at` becomes another name for the folder `to`.
fn link(at: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?);
        // A junction needs no privilege, unlike a symbolic link.
        let made = std::process::Command::new(system.join(r"System32\cmd.exe"))
            .creation_flags(0x08000000)
            .raw_arg(format!(
                "/d /c mklink /J \"{0}\" \"{1}\" >nul && attrib +h \"{0}\" /l",
                at.display(),
                to.display()
            ))
            .status()?;
        if made.success() || is_link(at) {
            return Ok(());
        }
        Err(io::Error::other("junction was not created"))
    }
    #[cfg(not(windows))]
    std::os::unix::fs::symlink(to, at)
}

fn unlink(path: &Path) -> io::Result<()> {
    if cfg!(windows) {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

/// Afterwards `new` always reaches the data, whichever folder holds it.
fn adopt(old: &Path, new: &Path) -> io::Result<()> {
    if is_link(old) || !old.is_dir() {
        return Ok(());
    }
    if is_link(new) {
        // An earlier start could not move the folder: try again.
        unlink(new)?;
    } else if new.exists() {
        return Ok(());
    }
    if let Some(parent) = new.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::rename(old, new) {
        Ok(()) => link(old, new),
        // Another program has a file open in there. Same data, old place.
        Err(_) => link(new, old),
    }
}

fn move_in(root: Option<PathBuf>, old: &str, new: &str) {
    let Some(root) = root else { return };
    if let Err(error) = adopt(&root.join(old), &root.join(new)) {
        eprintln!("claudex: {new} not moved: {error}");
    }
}

/// The folder in the user's profile. Never redirected by a packaged launcher.
pub fn profile() {
    move_in(std::env::home_dir(), OLD_HOME, HOME);
}

/// The system's data folder. On Windows only once it is known to be the real
/// one; see `windows_storage`.
pub fn data() {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join("Library/Application Support")));
    move_in(root, OLD_DATA, DATA);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("claudex-homes-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("Cockdex/inner")).unwrap();
        fs::write(root.join("Cockdex/inner/a.txt"), "kept").unwrap();
        root
    }

    #[test]
    fn data_moves_once_and_the_old_path_still_works() {
        let root = root();
        let (old, new) = (root.join("Cockdex"), root.join("Claudex"));
        for _ in 0..2 {
            adopt(&old, &new).unwrap();
            assert!(!is_link(&new) && is_link(&old));
            for path in [&old, &new] {
                let text = fs::read_to_string(path.join("inner/a.txt")).unwrap();
                assert_eq!(text, "kept");
            }
        }
        unlink(&old).unwrap();
        assert!(new.join("inner/a.txt").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn existing_new_data_is_never_replaced() {
        let root = root();
        let new = root.join("Claudex");
        fs::create_dir(&new).unwrap();
        fs::write(new.join("b.txt"), "newer").unwrap();
        adopt(&root.join("Cockdex"), &new).unwrap();
        assert_eq!(fs::read_to_string(new.join("b.txt")).unwrap(), "newer");
        assert!(root.join("Cockdex/inner/a.txt").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_in_use_is_reached_by_its_new_name_then_moved_later() {
        let root = root();
        let (old, new) = (root.join("Cockdex"), root.join("Claudex"));
        let open = fs::File::open(old.join("inner/a.txt")).unwrap();
        adopt(&old, &new).unwrap();
        assert!(is_link(&new) && !is_link(&old));
        assert!(new.join("inner/a.txt").is_file());
        drop(open);
        adopt(&old, &new).unwrap();
        assert!(!is_link(&new) && is_link(&old));
        assert!(new.join("inner/a.txt").is_file());
        unlink(&old).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
