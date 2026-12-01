//! Where Feather keeps its per-user files.
//!
//! Normally that's the system's place for app data (see [`data_dir`]). Set
//! `FEATHER_DATA_DIR` to a folder and everything per-user goes there
//! instead, so a test or a screenshot run never touches the real profile:
//! the settings, eframe's saved window state, the themes folder and the
//! registry the windows use to find each other.
//!
//! On Windows the system's place comes from the Roaming AppData known
//! folder, not the `APPDATA` variable, so changing that variable moves
//! nothing; this one does.

use std::ffi::OsString;
use std::path::PathBuf;

/// The variable that moves every per-user file into one folder.
pub const DATA_DIR_VAR: &str = "FEATHER_DATA_DIR";

/// The folder for settings, saved window state and themes: the one in
/// `FEATHER_DATA_DIR` if that is set, otherwise the system's (for example
/// `%APPDATA%\feather\data` on Windows).
pub fn data_dir() -> Option<PathBuf> {
    data_dir_from(chosen(), || eframe::storage_dir("feather"))
}

/// The folder for the running windows' registry, used to hand a file to a
/// window that's already open. With `FEATHER_DATA_DIR` set it's inside that
/// folder, so a separate Feather never finds the user's windows.
pub fn instances_dir(system: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
    match chosen() {
        Some(dir) => Some(dir.join("instances")),
        None => system(),
    }
}

/// The folder in `FEATHER_DATA_DIR`, if it's set to something.
fn chosen() -> Option<PathBuf> {
    folder(std::env::var_os(DATA_DIR_VAR))
}

fn data_dir_from(
    chosen: Option<PathBuf>,
    system: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    chosen.or_else(system)
}

/// The value of the variable as a folder: empty means unset, and a relative
/// path is taken from the folder Feather started in, so it doesn't move
/// when the working folder later changes.
fn folder(value: Option<OsString>) -> Option<PathBuf> {
    let value = PathBuf::from(value.filter(|v| !v.is_empty())?);
    Some(std::path::absolute(&value).unwrap_or(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_variable_picks_the_folder() {
        assert_eq!(folder(None), None);
        assert_eq!(folder(Some(OsString::new())), None);
        let dir = std::env::temp_dir().join("feather-data");
        assert_eq!(folder(Some(dir.clone().into_os_string())), Some(dir));
        let relative = folder(Some("relative/data".into())).unwrap();
        assert!(relative.is_absolute(), "{}", relative.display());
        assert!(relative.ends_with("relative/data"));

        let system = || Some(PathBuf::from("system"));
        assert_eq!(data_dir_from(None, system), Some(PathBuf::from("system")));
        assert_eq!(
            data_dir_from(Some(PathBuf::from("chosen")), system),
            Some(PathBuf::from("chosen"))
        );
    }

    /// Runs only inside [`everything_per_user_goes_in_the_chosen_folder`],
    /// in a separate process that has the variable set.
    #[test]
    #[ignore = "run by everything_per_user_goes_in_the_chosen_folder"]
    fn in_the_chosen_folder() {
        let dir = PathBuf::from(std::env::var_os(DATA_DIR_VAR).expect("the variable is set"));
        assert_eq!(data_dir().as_deref(), Some(dir.as_path()));
        assert!(crate::theme_files::themes_dir().unwrap().starts_with(&dir));
        assert!(
            crate::store::spare_window_state()
                .unwrap()
                .starts_with(&dir)
        );
        assert!(crate::instance::registry_dir().unwrap().starts_with(&dir));
        assert!(crate::store::claim_window_state());

        let (mut store, mut settings) = crate::store::Store::open_default();
        settings.showcase = true;
        store.flush(&mut settings);
    }

    #[test]
    fn everything_per_user_goes_in_the_chosen_folder() {
        let dir = crate::safe_fs::tests::temp_dir("data-dir");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "paths::tests::in_the_chosen_folder",
                "--exact",
                "--ignored",
                "--test-threads=1",
            ])
            .env(DATA_DIR_VAR, &dir)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let saved = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        assert!(saved.contains("\"showcase\": true"), "{saved}");
        assert!(dir.join("app.ron.lock").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Nothing reaches for the system's folders except through here.
    #[test]
    fn only_this_module_finds_the_system_folders() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut stack = vec![src];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.file_name() == Some("paths.rs".as_ref()) {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                assert!(
                    !text.contains(concat!("storage", "_dir(")),
                    "{} finds the data folder itself; use paths::data_dir",
                    path.display()
                );
            }
        }
    }
}
