//! Resolve a user-configured command before assigning its project working directory.
use portable_pty::CommandBuilder;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub fn prepare(
    line: &str,
    cwd: &Path,
    project: Option<&Path>,
) -> Result<(CommandBuilder, PathBuf), String> {
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err(format!("Working folder unavailable: {}", cwd.display()));
    }
    let cwd = cwd
        .canonicalize()
        .map_err(|e| format!("{}: {e}", cwd.display()))?;
    let mut excluded = vec![cwd.clone()];
    if let Some(project) = project {
        excluded.push(
            project
                .canonicalize()
                .map_err(|e| format!("{}: {e}", project.display()))?,
        );
    }
    // A PATH entry elsewhere in the same checkout is still project-controlled,
    // including when Feather was launched from a repository subdirectory.
    let launch_dir = std::env::current_dir()
        .and_then(|p| p.canonicalize())
        .map_err(|e| format!("Cannot resolve the launch directory: {e}"))?;
    let git_roots: Vec<_> = excluded
        .iter()
        .chain([&launch_dir])
        .filter_map(|dir| dir.ancestors().find(|p| p.join(".git").exists()))
        .map(Path::to_owned)
        .collect();
    excluded.extend(git_roots);
    let profile = crate::paths::data_dir().ok_or("Cannot locate the Feather profile.")?;
    if std::env::var_os(crate::paths::DATA_DIR_VAR)
        .is_some_and(|v| !v.is_empty() && !Path::new(&v).is_absolute())
    {
        return Err("Choose an absolute user profile path for a startup terminal.".into());
    }
    let profile = profile.canonicalize().map_err(|e| e.to_string())?;
    if !outside(&profile, &excluded) {
        return Err(
            "Startup settings must come from a profile outside the project and working folder."
                .into(),
        );
    }
    #[cfg(windows)]
    if !matches!(profile.components().next(), Some(std::path::Component::Prefix(p))
        if matches!(p.kind(), std::path::Prefix::VerbatimDisk(_) | std::path::Prefix::Disk(_)))
    {
        return Err("Startup settings must come from a local Feather profile.".into());
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let command = resolve(line, &path, &excluded, Some(&launch_dir))?;
    if !ordinary_privileges() {
        return Err("Start Feather as your regular user to run the startup terminal.".into());
    }
    Ok((command, crate::cli::strip_verbatim(cwd)))
}

#[cfg(unix)]
fn ordinary_privileges() -> bool {
    // SAFETY: these process credential queries have no pointer arguments.
    unsafe {
        libc::geteuid() != 0
            && libc::geteuid() == libc::getuid()
            && libc::getegid() == libc::getgid()
    }
}

#[cfg(windows)]
fn ordinary_privileges() -> bool {
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TokenElevation};
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = 0;
    // GetCurrentProcessToken() is the predefined pseudo-handle -4. It
    // requires no CloseHandle and permits querying the process token.
    // SAFETY: the output buffer and length match the TOKEN_ELEVATION class.
    let ok = unsafe {
        GetTokenInformation(
            (-4_isize) as _,
            TokenElevation,
            (&raw mut elevation).cast(),
            std::mem::size_of_val(&elevation) as u32,
            &mut size,
        )
    };
    ok != 0 && elevation.TokenIsElevated == 0
}

// Compare directory identities so case variants, junctions and drive aliases
// cannot turn a project directory into a trusted PATH entry.
fn outside(path: &Path, roots: &[PathBuf]) -> bool {
    path.ancestors().all(|parent| {
        roots
            .iter()
            .all(|root| same_file::is_same_file(root, parent).is_ok_and(|same| !same))
    })
}

fn resolve(
    line: &str,
    path: &OsStr,
    excluded: &[PathBuf],
    launch_dir: Option<&Path>,
) -> Result<CommandBuilder, String> {
    if line.contains('\0') || !line.matches('"').count().is_multiple_of(2) {
        return Err("Check the startup command for an unclosed quote or null character.".into());
    }
    let args = crate::terminal::split_command(line);
    let (program, args) = args
        .split_first()
        .filter(|(p, _)| !p.is_empty())
        .ok_or("Enter a startup command in Settings.")?;
    let name = Path::new(program);
    if !name.is_absolute() && name.file_name() != Some(name.as_os_str()) {
        return Err("Use a program name or an absolute executable path.".into());
    }
    // Both the initial lookup and any PATH lookup by a Unix script's
    // /usr/bin/env interpreter must exclude project-controlled directories.
    let dirs: Vec<_> = std::env::split_paths(path)
        .filter(|p| p.is_absolute() && p.is_dir() && outside(p, excluded))
        .filter(|p| {
            launch_dir
                .is_none_or(|launch| same_file::is_same_file(launch, p).is_ok_and(|same| !same))
        })
        .filter_map(|p| p.canonicalize().ok())
        .filter(|p| outside(p, excluded))
        .collect();
    let executable = if name.is_absolute() {
        executable(name.to_owned())
    } else {
        dirs.iter()
            .find_map(|dir| executable(dir.join(name)).filter(|exe| outside(exe, excluded)))
    }
    .ok_or_else(|| {
        format!(
            "Cannot find startup executable '{program}'. {}",
            if cfg!(windows) {
                "Choose an installed .exe."
            } else {
                "Check its path and executable permissions."
            }
        )
    })?;

    let mut cmd = CommandBuilder::new(crate::cli::strip_verbatim(executable));
    cmd.args(args);
    #[cfg(windows)]
    cmd.env("NoDefaultCurrentDirectoryInExePath", "1");
    let safe_path = std::env::join_paths(dirs.into_iter().map(crate::cli::strip_verbatim))
        .map_err(|e| e.to_string())?;
    // An empty PATH component is the working directory on Unix.
    if safe_path.is_empty() {
        cmd.env(
            "PATH",
            if cfg!(windows) {
                r"C:\NUL"
            } else {
                "/dev/null"
            },
        );
    } else {
        cmd.env("PATH", safe_path);
    }
    Ok(cmd)
}

fn executable(path: PathBuf) -> Option<PathBuf> {
    #[cfg(windows)]
    let path = match path.extension() {
        None => path.with_extension("exe"),
        Some(ext) if ext.eq_ignore_ascii_case("exe") => path,
        _ => return None,
    };
    let path = path.canonicalize().ok()?;
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    #[cfg(windows)]
    if !path.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn bare_names_exclude_project_paths_and_keep_arguments() {
        let dir = crate::safe_fs::tests::temp_dir("startup-path");
        let project = dir.join("project & 100%");
        let local = project.join("bin");
        let trusted = dir.join("user tools");
        fs::create_dir_all(&local).unwrap();
        fs::create_dir_all(&trusted).unwrap();
        let name = if cfg!(windows) {
            "marker.exe"
        } else {
            "marker"
        };
        for parent in [&local, &trusted] {
            // Lookup only. These files never run.
            fs::write(parent.join(name), []).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(parent.join(name), fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        let blocked = &[project.canonicalize().unwrap()];
        let path = std::env::join_paths([Path::new("."), &local, &trusted]).unwrap();
        let cmd = resolve(
            r#"marker "two words" "" a&b "C:\a path\""#,
            &path,
            blocked,
            None,
        )
        .unwrap();
        assert_eq!(
            Path::new(&cmd.get_argv()[0]).canonicalize().unwrap(),
            trusted.join(name).canonicalize().unwrap()
        );
        assert_eq!(
            &cmd.get_argv()[1..],
            ["two words", "", "a&b", r"C:\a path\"].map(std::ffi::OsString::from)
        );
        assert_eq!(
            std::env::split_paths(cmd.get_env("PATH").unwrap()).count(),
            1
        );
        for invalid in [
            "",
            "missing",
            "./marker",
            "bin/marker",
            "marker \"unfinished",
            "marker \0",
        ] {
            assert!(resolve(invalid, &path, blocked, None).is_err());
        }
        #[cfg(windows)]
        for name in ["marker.cmd", "marker.bat", "marker.ps1"] {
            fs::write(trusted.join(name), []).unwrap();
            assert!(resolve(name, &path, blocked, None).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_command_and_folder_surface_in_the_window() {
        let profile = crate::safe_fs::tests::temp_dir("startup-errors");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "startup_terminal::tests::inspect_window_errors",
                "--ignored",
            ])
            .env(crate::paths::DATA_DIR_VAR, &profile)
            .status()
            .unwrap();
        fs::remove_dir_all(profile).unwrap();
        assert!(status.success());
    }

    #[test]
    #[ignore = "run by missing_command_and_folder_surface_in_the_window with its own profile"]
    fn inspect_window_errors() {
        let profile = PathBuf::from(std::env::var_os(crate::paths::DATA_DIR_VAR).unwrap());
        let project = crate::safe_fs::tests::temp_dir("startup-project");
        let mut settings = crate::settings::Settings {
            startup_terminal_enabled: true,
            startup_terminal_command: "missing-feather-startup-tool".into(),
            auto_update: false,
            auto_fetch: false,
            ..Default::default()
        };
        for message in [
            "Cannot find startup executable",
            "Working folder unavailable",
        ] {
            fs::write(
                profile.join("settings.json"),
                serde_json::to_vec(&settings).unwrap(),
            )
            .unwrap();
            let app = crate::app::App::new(
                &eframe::CreationContext::_new_kittest(eframe::egui::Context::default()),
                crate::app::Startup {
                    user_launch: true,
                    target: Some(crate::cli::Target::Folder(project.clone())),
                    error: None,
                    new_window: false,
                    owns_window_state: false,
                },
            );
            let text = app
                .toast
                .as_ref()
                .expect("visible launch error")
                .text
                .as_str();
            assert!(text.contains(message), "{text}");
            let terminals = &app.repo.as_ref().unwrap().terminals;
            assert!(!terminals.open && terminals.tabs.is_empty());
            assert_eq!(
                app.settings.terminal_dock,
                crate::settings::TerminalDock::Bottom
            );
            settings.startup_terminal_folder = Some(project.join("missing"));
        }
        fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn interactive_command_receives_a_line_in_the_pty() {
        use std::time::{Duration, Instant};
        let line = if cfg!(windows) {
            r#"powershell.exe -NoLogo -NoProfile -Command "('REPLY-' + [Console]::ReadLine())""#
        } else {
            r#"/bin/sh -c "read line; echo REPLY-$line""#
        };
        let cwd = crate::safe_fs::tests::temp_dir("startup-interactive");
        let cmd = resolve(line, &std::env::var_os("PATH").unwrap(), &[], None).unwrap();
        let mut term =
            crate::terminal::Terminal::spawn_command(&cwd, cmd, &eframe::egui::Context::default())
                .unwrap();
        let start = Instant::now();
        term.send(b"hello\r");
        while !term.exited || !term.screen().contents().contains("REPLY-hello") {
            term.pump();
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "{}",
                term.screen().contents()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(term);
        fs::remove_dir(cwd).unwrap();
    }

    #[test]
    fn disappearing_folder_must_fail_to_spawn() {
        let dir = crate::safe_fs::tests::temp_dir("startup-cwd");
        let source = if cfg!(windows) { "whoami" } else { "/bin/echo" };
        let cmd = resolve(source, &std::env::var_os("PATH").unwrap(), &[], None).unwrap();
        fs::remove_dir(&dir).unwrap();
        assert!(
            crate::terminal::Terminal::spawn_command(&dir, cmd, &eframe::egui::Context::default())
                .is_err()
        );
    }
}
