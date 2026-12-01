//! Reading files that someone else put in a folder (a theme's) without
//! being led outside it or made to wait.
//!
//! Every step from the folder to the file must be a real folder, and the
//! file a regular file: a symbolic link or a Windows junction anywhere on the
//! way is refused, so a theme can't point Feather at files elsewhere. The
//! file is opened without following a link and, on Unix, without blocking,
//! so a FIFO in its place is refused instead of stalling whoever reads it.
//! Size limits are applied to what is actually read, not only to what the
//! file claimed to be.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path};

#[derive(Debug)]
pub enum OpenError {
    Missing,
    /// A symbolic link or junction, at `0` (the step that is one).
    Link(String),
    /// Something other than a folder on the way, or other than a regular
    /// file at the end (a folder, a FIFO, a device).
    NotAFile,
    /// A path that isn't plain names inside the folder.
    Outside,
    Io(io::Error),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(f, "isn't in the theme's folder"),
            Self::Link(step) => write!(
                f,
                "goes through a link (\"{step}\"); themes can only use files that are really in \
                 their folder"
            ),
            Self::NotAFile => write!(f, "isn't a regular file"),
            Self::Outside => write!(f, "isn't inside the theme's folder"),
            Self::Io(e) => write!(f, "can't be read: {e}"),
        }
    }
}

fn classify(path: &Path, shown: &str, last: bool) -> Result<(), OpenError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(OpenError::Missing),
        Err(e) => return Err(OpenError::Io(e)),
    };
    let kind = meta.file_type();
    // On Windows a junction counts as a link here too.
    if kind.is_symlink() {
        return Err(OpenError::Link(shown.to_owned()));
    }
    if (last && !kind.is_file()) || (!last && !kind.is_dir()) {
        return Err(OpenError::NotAFile);
    }
    Ok(())
}

/// Opens `relative` inside `dir` for reading. Returns the file and its size.
pub fn open_inside(dir: &Path, relative: &Path) -> Result<(File, u64), OpenError> {
    let parts: Vec<&std::ffi::OsStr> = relative
        .components()
        .map(|c| match c {
            Component::Normal(name) => Ok(name),
            _ => Err(OpenError::Outside),
        })
        .collect::<Result<_, _>>()?;
    if parts.is_empty() {
        return Err(OpenError::Outside);
    }
    let mut path = dir.to_owned();
    let mut shown = String::new();
    for (i, part) in parts.iter().enumerate() {
        path.push(part);
        if !shown.is_empty() {
            shown.push('/');
        }
        shown.push_str(&part.to_string_lossy());
        classify(&path, &shown, i + 1 == parts.len())?;
    }
    // Checked again on the open file itself, in case it changed meanwhile.
    let file = open_no_follow(&path).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => OpenError::Missing,
        _ if is_link_error(&e) => OpenError::Link(shown.clone()),
        _ => OpenError::Io(e),
    })?;
    let meta = file.metadata().map_err(OpenError::Io)?;
    if meta.file_type().is_symlink() {
        return Err(OpenError::Link(shown));
    }
    if !meta.is_file() {
        return Err(OpenError::NotAFile);
    }
    Ok((file, meta.len()))
}

#[cfg(unix)]
fn open_no_follow(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        // A FIFO opens at once instead of waiting for a writer, and is then
        // refused for not being a regular file.
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

#[cfg(windows)]
fn open_no_follow(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_FLAG_OPEN_REPARSE_POINT: open a link itself, so it can be seen
    // for what it is, rather than what it points to.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(any(unix, windows)))]
fn open_no_follow(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).open(path)
}

fn is_link_error(e: &io::Error) -> bool {
    // O_NOFOLLOW on a link fails with ELOOP (Linux, macOS) or EMLINK (BSDs).
    #[cfg(unix)]
    {
        matches!(e.raw_os_error(), Some(libc::ELOOP) | Some(libc::EMLINK))
    }
    #[cfg(not(unix))]
    {
        let _ = e;
        false
    }
}

/// Reads at most `limit` bytes; more than that is an error, however big the
/// file said it was.
pub fn read_bounded(reader: impl Read, limit: u64) -> Result<Vec<u8>, ReadError> {
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(ReadError::Io)?;
    if bytes.len() as u64 > limit {
        return Err(ReadError::TooBig);
    }
    Ok(bytes)
}

#[derive(Debug)]
pub enum ReadError {
    TooBig,
    Io(io::Error),
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::PathBuf;

    pub fn temp_dir(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "feather-safe-{name}-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Makes `link` point at the folder `target`: a symbolic link on Unix,
    /// a junction on Windows (which needs no special rights). False if this
    /// system won't make one.
    pub fn link_folder(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, link);
            false
        }
    }

    /// Makes `link` point at the file `target`. False if this system won't
    /// (Windows only allows it with developer mode or as administrator).
    pub fn link_file(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link).is_ok()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, link);
            false
        }
    }

    #[test]
    fn plain_files_inside_open() {
        let dir = temp_dir("plain");
        fs::create_dir_all(dir.join("pictures")).unwrap();
        fs::write(dir.join("pictures").join("a.png"), b"12345").unwrap();
        let (file, len) = open_inside(&dir, Path::new("pictures/a.png")).unwrap();
        assert_eq!(len, 5);
        assert_eq!(read_bounded(file, 5).unwrap(), b"12345");
        assert!(matches!(
            open_inside(&dir, Path::new("nope.png")),
            Err(OpenError::Missing)
        ));
        assert!(matches!(
            open_inside(&dir, Path::new("pictures")),
            Err(OpenError::NotAFile)
        ));
        for outside in ["../a.png", "/etc/passwd", "", "pictures/../a.png"] {
            assert!(
                matches!(
                    open_inside(&dir, Path::new(outside)),
                    Err(OpenError::Outside)
                ),
                "{outside}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn limits_apply_to_what_is_read() {
        assert!(matches!(
            read_bounded(&b"123456"[..], 5),
            Err(ReadError::TooBig)
        ));
        assert_eq!(read_bounded(&b"12345"[..], 5).unwrap(), b"12345");
        // A reader that never ends stops at the limit.
        assert!(matches!(
            read_bounded(io::repeat(7), 1024),
            Err(ReadError::TooBig)
        ));
    }

    #[test]
    fn links_are_refused_wherever_they_are() {
        let outside = temp_dir("outside");
        fs::write(outside.join("secret.png"), b"secret").unwrap();
        let dir = temp_dir("links");

        // A linked folder on the way to the file.
        if link_folder(&outside, &dir.join("pictures")) {
            let error = open_inside(&dir, Path::new("pictures/secret.png")).unwrap_err();
            assert!(
                matches!(&error, OpenError::Link(step) if step == "pictures"),
                "{error:?}"
            );
        }
        // A linked file.
        if link_file(&outside.join("secret.png"), &dir.join("bg.png")) {
            let error = open_inside(&dir, Path::new("bg.png")).unwrap_err();
            assert!(matches!(error, OpenError::Link(_)), "{error:?}");
        }
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    /// A FIFO where a file should be is refused at once, not waited on.
    #[cfg(unix)]
    #[test]
    fn a_fifo_never_blocks() {
        let dir = temp_dir("fifo");
        let fifo = dir.join("theme.toml");
        let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let inside = dir.clone();
        std::thread::spawn(move || {
            let _ = tx.send(open_inside(&inside, Path::new("theme.toml")).map(|_| ()));
        });
        let result = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("opening a FIFO blocked");
        assert!(matches!(result, Err(OpenError::NotAFile)), "{result:?}");
        let _ = fs::remove_dir_all(&dir);
    }
}
