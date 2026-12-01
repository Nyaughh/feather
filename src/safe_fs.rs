//! Reading files that someone else put in a folder (a theme's) without
//! being led outside it or made to wait.
//!
//! Files are opened relative to a trusted root (Feather's themes folder),
//! one step at a time. Every step after the root must be a real folder and
//! the last a regular file: a symbolic link or a Windows junction anywhere on
//! the way, including the theme's own folder, is refused, so a theme can't
//! point Feather at files elsewhere. That holds even if something on the way
//! is swapped while the file is being opened:
//!
//! - On Unix each step is opened with `openat` from the folder opened before
//!   it, never by a full path, and with `O_NOFOLLOW`, so a step replaced by a
//!   link is refused rather than followed. The file is opened without
//!   blocking, so a FIFO in its place is refused instead of stalling.
//! - On Windows each step is opened as a handle on the step itself (not what
//!   a link there points to) and checked through that handle. The handles to
//!   the folders on the way are held, without letting others delete or
//!   rename them, until the file is open, so none of them can be replaced
//!   meanwhile.
//!
//! Size limits are applied to what is actually read, not only to what the
//! file claimed to be.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path};

#[derive(Debug)]
pub enum OpenError {
    Missing,
    /// A symbolic link or junction, at the step named.
    Link(String),
    /// Something other than a folder on the way, or other than a regular
    /// file at the end (a folder, a FIFO, a device).
    NotAFile,
    /// A path that isn't plain names inside the root.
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

/// Opens `relative` inside `root` for reading, step by step as described
/// above. `root` itself is trusted; `relative` must be plain names (the
/// theme's folder, then the file's path in it). Returns the file and its
/// size.
pub fn open_inside(root: &Path, relative: &Path) -> Result<(File, u64), OpenError> {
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
    let file = platform::open(root, &parts)?;
    let meta = file.metadata().map_err(OpenError::Io)?;
    if !meta.is_file() {
        return Err(OpenError::NotAFile);
    }
    Ok((file, meta.len()))
}

/// The steps so far, for naming the one that is a link.
fn shown(parts: &[&std::ffi::OsStr], upto: usize) -> String {
    parts[..=upto]
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(unix)]
mod platform {
    use super::{OpenError, shown};
    use std::ffi::{CString, OsStr};
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    fn c_name(name: &OsStr) -> Result<CString, OpenError> {
        CString::new(name.as_bytes()).map_err(|_| OpenError::Outside)
    }

    fn open_at(dir: Option<&OwnedFd>, name: &CString, flags: libc::c_int) -> io::Result<OwnedFd> {
        let fd = unsafe {
            match dir {
                Some(dir) => libc::openat(dir.as_raw_fd(), name.as_ptr(), flags),
                None => libc::open(name.as_ptr(), flags),
            }
        };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: a new descriptor that nothing else owns.
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        }
    }

    /// Whether `name` in `dir` is a symbolic link, without following it.
    fn is_link_at(dir: &OwnedFd, name: &CString) -> bool {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `stat` is written by fstatat before it is read, and only
        // read when the call succeeded.
        let ok = unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } == 0;
        ok && (unsafe { stat.assume_init() }.st_mode & libc::S_IFMT) == libc::S_IFLNK
    }

    pub fn open(root: &Path, parts: &[&OsStr]) -> Result<File, OpenError> {
        // The root is trusted, links and all.
        let root = CString::new(root.as_os_str().as_bytes()).map_err(|_| OpenError::Outside)?;
        let mut dir = open_at(
            None,
            &root,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => OpenError::Missing,
            _ => OpenError::Io(e),
        })?;
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let flags = libc::O_RDONLY
                | libc::O_NOFOLLOW
                | libc::O_CLOEXEC
                | if last {
                    // A FIFO opens at once instead of waiting for a writer,
                    // and is then refused for not being a regular file.
                    libc::O_NONBLOCK
                } else {
                    libc::O_DIRECTORY
                };
            let name = c_name(part)?;
            let next = open_at(Some(&dir), &name, flags).map_err(|e| {
                match e.raw_os_error() {
                    Some(libc::ENOENT) => OpenError::Missing,
                    // O_NOFOLLOW on a link: ELOOP (Linux, macOS) or EMLINK
                    // (BSDs); with O_DIRECTORY too, ENOTDIR. Either way it was
                    // refused; this only works out what to call it.
                    Some(libc::ELOOP | libc::EMLINK | libc::ENOTDIR) => {
                        if is_link_at(&dir, &name) {
                            OpenError::Link(shown(parts, i))
                        } else {
                            OpenError::NotAFile
                        }
                    }
                    _ => OpenError::Io(e),
                }
            })?;
            if last {
                return Ok(File::from(next));
            }
            dir = next;
        }
        Err(OpenError::Outside)
    }
}

#[cfg(windows)]
mod platform {
    use super::{OpenError, shown};
    use std::ffi::OsStr;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::Path;

    /// Open the step itself, even if it is a link, so it can be seen for
    /// what it is.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    /// Needed to open a folder at all.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;

    /// A handle on a folder that others can read and write in, but not
    /// delete or rename while it is held.
    fn hold(path: &Path, follow: bool) -> io::Result<File> {
        let mut flags = FILE_FLAG_BACKUP_SEMANTICS;
        if !follow {
            flags |= FILE_FLAG_OPEN_REPARSE_POINT;
        }
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(flags)
            .open(path)
    }

    fn error(e: io::Error) -> OpenError {
        match e.kind() {
            io::ErrorKind::NotFound => OpenError::Missing,
            _ => OpenError::Io(e),
        }
    }

    pub fn open(root: &Path, parts: &[&OsStr]) -> Result<File, OpenError> {
        // The root is trusted, links and all; holding it keeps it in place.
        let mut held = vec![hold(root, true).map_err(error)?];
        let mut path = root.to_owned();
        for (i, part) in parts.iter().enumerate() {
            path.push(part);
            let last = i + 1 == parts.len();
            let handle = if last {
                OpenOptions::new()
                    .read(true)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                    .open(&path)
            } else {
                hold(&path, false)
            }
            .map_err(error)?;
            // Checked on the handle: what was actually opened.
            let meta = handle.metadata().map_err(OpenError::Io)?;
            if meta.file_type().is_symlink() {
                return Err(OpenError::Link(shown(parts, i)));
            }
            if last {
                drop(held);
                return Ok(handle);
            }
            if !meta.is_dir() {
                return Err(OpenError::NotAFile);
            }
            held.push(handle);
        }
        Err(OpenError::Outside)
    }
}

#[cfg(not(any(unix, windows)))]
mod platform {
    use super::OpenError;
    use std::ffi::OsStr;
    use std::fs::File;
    use std::path::Path;

    pub fn open(_root: &Path, _parts: &[&OsStr]) -> Result<File, OpenError> {
        Err(OpenError::Io(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "theme files aren't supported on this system",
        )))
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
    use std::fs;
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
        // The theme's own folder being a link, the first step after the root.
        if link_folder(&outside, &dir.join("theme")) {
            let error = open_inside(&dir, Path::new("theme/secret.png")).unwrap_err();
            assert!(
                matches!(&error, OpenError::Link(step) if step == "theme"),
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
