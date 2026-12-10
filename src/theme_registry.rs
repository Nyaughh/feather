//! User-initiated downloads and local imports share one bounded, data-only installer.
mod audio;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{safe_fs, theme_files as themes};

const API: &str = "https://feather.lh3k.dev/api/themes";
pub const PUBLISH: &str = "https://feather.lh3k.dev/themes/#publish";
const MAX_FILES: usize = 40;
const MAX_BYTES: usize = 2 * 1024 * 1024;
// Room for base64, filenames, and JSON syntax, even in pretty-printed bundles.
const MAX_JSON: u64 = 3 * 1024 * 1024;
const UNAVAILABLE: &str =
    "The theme registry is unavailable. Try again or import a downloaded .feathertheme file.";

#[derive(Deserialize)]
pub struct Entry {
    pub slug: String,
    pub name: String,
    pub version: u64,
}

#[derive(Deserialize)]
struct Listing {
    themes: Vec<Entry>,
    #[serde(rename = "nextCursor")]
    next: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    files: Vec<BundleFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleFile {
    name: String,
    data: String,
}

fn device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| matches!(n.as_bytes(), [b'0'..=b'9']))
        })
}

fn valid_slug(slug: &str) -> bool {
    slug.len() <= 64
        && !device_name(slug)
        && slug.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 120 && !name.chars().any(char::is_control)
}

fn valid_filename(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_ascii_lowercase();
    name.len() <= 128
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && !name.ends_with('.')
        && !device_name(name)
        && !matches!(
            stem.as_str(),
            "persona-lobby" | "persona-activate" | "persona-back" | "persona-hover"
        )
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn get(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .max_redirects(0)
        .build()
        .new_agent();
    let mut response = agent
        .get(url)
        .header("Accept", "application/json")
        .call()
        .map_err(|_| UNAVAILABLE)?;
    if !response.status().is_success() {
        return Err(UNAVAILABLE.into());
    }
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|_| UNAVAILABLE.into())
}

fn list(api: &str, after: Option<&str>) -> Result<Listing, String> {
    let url = match after {
        None => api.to_owned(),
        Some(slug) if valid_slug(slug) => format!("{api}?after={slug}"),
        Some(_) => return Err("Invalid registry cursor.".into()),
    };
    let body = get(&url, 512 * 1024)?;
    let listing: Listing = serde_json::from_slice(&body).map_err(|_| UNAVAILABLE)?;
    let mut previous = after.unwrap_or("");
    if listing.themes.len() > 100 {
        return Err("The registry returned too many themes in one page.".into());
    }
    for entry in &listing.themes {
        if !valid_slug(&entry.slug)
            || !valid_name(&entry.name)
            || entry.version == 0
            || entry.slug.as_str() <= previous
        {
            return Err("The registry returned an invalid theme listing.".into());
        }
        previous = &entry.slug;
    }
    if listing
        .next
        .as_ref()
        .is_some_and(|next| listing.themes.last().is_none_or(|last| last.slug != *next))
    {
        return Err("The registry returned an invalid next page.".into());
    }
    Ok(listing)
}

fn download(api: &str, slug: &str, root: &Path) -> Result<Installed, String> {
    if !valid_slug(slug) {
        return Err("Invalid registry theme address.".into());
    }
    install(&get(&format!("{api}?slug={slug}"), MAX_JSON)?, root)
}

fn from_file(path: &Path, root: &Path) -> Result<Installed, String> {
    let parent = path.parent().ok_or("Choose a theme bundle.")?;
    let filename = path.file_name().ok_or("Choose a theme bundle.")?;
    let (file, _) = safe_fs::open_inside(parent, Path::new(filename)).map_err(|e| e.to_string())?;
    let body = safe_fs::read_bounded(file, MAX_JSON).map_err(|e| match e {
        safe_fs::ReadError::TooBig => "The theme bundle is too large.".into(),
        safe_fs::ReadError::Io(e) => e.to_string(),
    })?;
    install(&body, root)
}

fn decode_bundle(body: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if body.len() as u64 > MAX_JSON {
        return Err("The theme bundle is too large.".into());
    }
    let bundle: Bundle = serde_json::from_slice(body).map_err(|_| "Invalid .feathertheme file.")?;
    if !(1..=MAX_FILES).contains(&bundle.files.len()) {
        return Err(format!("A theme must contain 1–{MAX_FILES} files."));
    }
    let mut files = BTreeMap::new();
    let mut names = HashSet::new();
    let mut remaining = MAX_BYTES;
    for BundleFile { name, data } in bundle.files {
        if !valid_filename(&name) || !names.insert(name.to_ascii_lowercase()) {
            return Err("The bundle contains an unsafe or duplicate filename.".into());
        }
        if data.len() > remaining.div_ceil(3) * 4 {
            return Err("The theme exceeds the 2 MiB size limit.".into());
        }
        let bytes = STANDARD
            .decode(data)
            .map_err(|_| format!("{name} has invalid base64 data."))?;
        remaining = remaining
            .checked_sub(bytes.len())
            .ok_or("The theme exceeds the 2 MiB size limit.")?;
        if bytes.is_empty() {
            return Err(format!("{name} is empty."));
        }
        files.insert(name, bytes);
    }
    Ok(files)
}

fn manifest(files: &BTreeMap<String, Vec<u8>>) -> Result<toml::Table, String> {
    let bytes = files
        .get(themes::MANIFEST)
        .ok_or("The bundle needs a theme.toml file.")?;
    if bytes.len() as u64 > themes::MAX_MANIFEST_BYTES {
        return Err("theme.toml exceeds 256 KiB.".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "theme.toml must be UTF-8.")?;
    let root: toml::Table = text
        .trim_start_matches('\u{feff}')
        .parse()
        .map_err(|e: toml::de::Error| format!("Invalid theme.toml: {}", e.message()))?;
    let mut used = HashSet::from([themes::MANIFEST]);
    for (section, key) in [
        ("background", "image"),
        ("character", "image"),
        ("sound", "file"),
        ("interaction", "hover"),
        ("interaction", "activate"),
        ("interaction", "back"),
    ] {
        let Some(table) = root.get(section) else {
            continue;
        };
        let Some(name) = table.get(key).and_then(toml::Value::as_str) else {
            continue;
        };
        if !valid_filename(name) {
            return Err(format!("[{section}] {key} must be a plain filename."));
        }
        if section == "background"
            && table
                .get("type")
                .and_then(toml::Value::as_str)
                .is_some_and(|t| !t.trim().eq_ignore_ascii_case("image"))
        {
            return Err("Remove the unused [background] image reference.".into());
        }
        if !files.contains_key(name) {
            return Err(format!("The bundle is missing {name}."));
        }
        used.insert(name);
    }
    if let Some(extra) = files.keys().find(|n| !used.contains(n.as_str())) {
        return Err(format!("{extra} is not used by this theme."));
    }
    Ok(root)
}

fn media(name: &str, data: &[u8]) -> Result<(), String> {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let err = || format!("{name} is not a valid {ext} file.");
    match ext.as_str() {
        "jpg" | "jpeg" | "png" => {
            let format = if ext == "png" {
                image::ImageFormat::Png
            } else {
                image::ImageFormat::Jpeg
            };
            let mut reader = image::ImageReader::with_format(Cursor::new(data), format);
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(themes::MAX_IMAGE_SIDE);
            limits.max_image_height = Some(themes::MAX_IMAGE_SIDE);
            reader.limits(limits);
            reader.decode().map_err(|_| err())?;
        }
        "mp3" | "ogg" | "flac" | "wav" => {
            if !audio::valid_audio(data, &ext) {
                return Err(err());
            }
        }
        _ => return Err(format!("{name} has an unsupported file type.")),
    }
    Ok(())
}

#[derive(Debug)]
pub struct Installed {
    pub id: String,
    name: String,
}

fn install(body: &[u8], root: &Path) -> Result<Installed, String> {
    let files = decode_bundle(body)?;
    let table = manifest(&files)?;
    fs::create_dir_all(root).map_err(io_error)?;
    let staging = tempfile::Builder::new()
        .prefix(".import-")
        .tempdir_in(root)
        .map_err(io_error)?;
    let mut hash = Sha256::new();
    for (name, data) in &files {
        if name != themes::MANIFEST {
            media(name, data)?;
        }
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update((data.len() as u64).to_le_bytes());
        hash.update(data);
        fs::File::create_new(staging.path().join(name))
            .and_then(|mut file| file.write_all(data))
            .map_err(io_error)?;
    }
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let folder = format!("import-{digest}");
    let id = format!("{}{folder}", themes::FILE_PREFIX);
    let parsed = themes::parse_table(&table, &id, Some(staging.path()), true)?;
    if let Some(error) = parsed.broken.into_iter().next() {
        return Err(error);
    }
    let name = parsed.theme.name;
    if !valid_name(&name) {
        return Err("A theme needs a name of 1–120 printable characters.".into());
    }
    let dest = root.join(&folder);
    // A new revision gets its own directory. Do not replace even an empty
    // local directory. Concurrent imports of identical data can share it.
    // Serialize the capacity check and final rename across Feather windows.
    // Keep the lock file so every importer locks the same inode.
    let lock_name = Path::new(".registry-install.lock");
    let lock = match fs::File::create_new(root.join(lock_name)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            safe_fs::open_inside(root, lock_name)
                .map_err(|e| e.to_string())?
                .0
        }
        Err(e) => return Err(io_error(e)),
    };
    lock.try_lock()
        .map_err(|_| "Another window is installing a theme. Try again.")?;
    if !dest.try_exists().map_err(io_error)? {
        let entries = fs::read_dir(root).map_err(io_error)?;
        let mut folders = 0;
        for (count, entry) in entries.enumerate() {
            let entry = entry.map_err(io_error)?;
            if count >= themes::MAX_WATCHED_ENTRIES - 1 {
                return Err("The themes folder is full.".into());
            }
            if !entry.file_name().to_string_lossy().starts_with('.')
                && entry.file_type().map_err(io_error)?.is_dir()
            {
                folders += 1;
            }
        }
        if folders >= themes::MAX_THEMES {
            return Err("The themes folder is full.".into());
        }
        match rename_new(staging.path(), &dest) {
            Ok(()) => {
                let _ = staging.keep();
                return Ok(Installed { id, name });
            }
            Err(e) if !dest.is_dir() => return Err(io_error(e)),
            Err(_) => {}
        }
    }
    if !matches_files(root, &folder, &files) {
        return Err(
            "The install folder already exists with different contents. Your files were preserved."
                .into(),
        );
    }
    Ok(Installed { id, name })
}

fn matches_files(root: &Path, folder: &str, files: &BTreeMap<String, Vec<u8>>) -> bool {
    // Open every expected file through the loader's no-link reader.
    for (name, expected) in files {
        let Ok((file, len)) = safe_fs::open_inside(root, &Path::new(folder).join(name)) else {
            return false;
        };
        if len != expected.len() as u64
            || !safe_fs::read_bounded(file, len).is_ok_and(|b| b == *expected)
        {
            return false;
        }
    }
    fs::read_dir(root.join(folder))
        .is_ok_and(|entries| entries.take(files.len() + 1).count() == files.len())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<u16>>()
    };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both pointers address NUL-terminated paths for this call.
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(from.as_ptr(), to.as_ptr()) }
        == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn rename_new(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::other(
        "Atomic theme installation is unavailable on this platform.",
    ))
}

fn io_error(e: io::Error) -> String {
    format!("Couldn't install the theme: {e}")
}

pub enum Request {
    Browse(usize),
    Download(String),
    File(PathBuf),
}

enum Reply {
    Listing {
        page: usize,
        after: Option<String>,
        listing: Listing,
    },
    Installed(Installed),
}

#[derive(Default)]
pub struct Registry {
    pub entries: Vec<Entry>,
    pub message: String,
    pub next_cursor: Option<String>,
    // The cursor for each visited page after the first one.
    starts: Vec<String>,
    job: Option<Receiver<Result<Reply, String>>>,
}

impl Registry {
    pub fn page(&self) -> usize {
        self.starts.len()
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn start(&mut self, request: Request, root: Option<PathBuf>, ctx: &egui::Context) {
        self.start_at(API, request, root, ctx);
    }

    fn start_at(
        &mut self,
        api: &str,
        request: Request,
        root: Option<PathBuf>,
        ctx: &egui::Context,
    ) {
        if self.busy() {
            return;
        }
        let after = match &request {
            Request::Browse(page) if *page > 0 => {
                let cursor = if *page == self.page() + 1 {
                    self.next_cursor.as_ref()
                } else {
                    self.starts.get(*page - 1)
                };
                let Some(cursor) = cursor else { return };
                Some(cursor.clone())
            }
            _ => None,
        };
        self.message = match &request {
            Request::Browse(_) => "Loading themes…",
            _ => "Checking and installing theme…",
        }
        .into();
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        let ctx = ctx.clone();
        let api = api.to_owned();
        std::thread::spawn(move || {
            let root = root
                .as_deref()
                .ok_or_else(|| "The themes folder is unavailable.".to_owned());
            let result = match request {
                Request::Browse(page) => {
                    list(&api, after.as_deref()).map(|listing| Reply::Listing {
                        page,
                        after,
                        listing,
                    })
                }
                Request::Download(slug) => root
                    .and_then(|r| download(&api, &slug, r))
                    .map(Reply::Installed),
                Request::File(path) => root.and_then(|r| from_file(&path, r)).map(Reply::Installed),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub fn poll(&mut self, settings: &mut crate::settings::Settings, library: &themes::Library) {
        let Some(rx) = &self.job else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err("Theme import was interrupted. Try again.".into())
            }
        };
        self.job = None;
        self.message = match result {
            Ok(Reply::Listing {
                page,
                after,
                listing,
            }) => {
                self.starts.truncate(page.saturating_sub(1));
                self.starts.extend(after);
                self.entries = listing.themes;
                self.next_cursor = listing.next;
                if self.entries.is_empty() {
                    if page == 0 {
                        "No themes have been published yet.".into()
                    } else {
                        "There are no more themes on this page.".into()
                    }
                } else {
                    String::new()
                }
            }
            Ok(Reply::Installed(theme)) => {
                settings.theme_name = theme.id;
                library.rescan();
                format!("Selected {}.", theme.name)
            }
            Err(e) => e,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    const TOML: &str = "name = 'Blue ink'\n[dark]\npanel = '#123456'\ntext = '#ffffff'\n";
    const CUE: &[u8] = include_bytes!("../assets/themes/persona/hover.wav");

    fn bundle(text: &str, assets: &[(&str, &[u8])]) -> Vec<u8> {
        let mut files = vec![json!({"name": "theme.toml", "data": STANDARD.encode(text)})];
        files.extend(
            assets
                .iter()
                .map(|(name, data)| json!({"name": name, "data": STANDARD.encode(data)})),
        );
        serde_json::to_vec(&json!({"files": files})).unwrap()
    }

    fn server(replies: Vec<(&'static str, Vec<u8>)>) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/themes", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            for (request, data) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                let mut head = BufReader::new(&stream);
                head.read_line(&mut line).unwrap();
                assert!(line.starts_with(request), "{line}");
                for header in head.lines() {
                    if header.unwrap().is_empty() {
                        break;
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len()
                )
                .unwrap();
                stream.write_all(&data).unwrap();
            }
        });
        (url, handle)
    }

    #[test]
    fn browse_download_and_apply_offline() {
        let tmp = tempfile::tempdir().unwrap();
        let text = format!("{TOML}[interaction]\nhover='cue.wav'\n");
        let data = bundle(&text, &[("cue.wav", CUE)]);
        let (url, server) = server(vec![
            (
                "GET /api/themes ",
                br#"{"themes":[{"slug":"blue-ink","name":"Blue ink","version":2}]}"#.to_vec(),
            ),
            ("GET /api/themes?slug=blue-ink ", data.clone()),
        ]);
        let entries = list(&url, None).unwrap().themes;
        assert_eq!(entries[0].version, 2);
        let installed = download(&url, &entries[0].slug, tmp.path()).unwrap();
        server.join().unwrap();

        // The website download reuses the installation and the same UI
        // completion path, without opening a picker or audio device.
        let website = tempfile::tempdir().unwrap();
        let path = website.path().join("blue-ink.feathertheme");
        fs::write(&path, data).unwrap();
        let ctx = egui::Context::default();
        let mut library = themes::Library::watch(Some(tmp.path().into()), &ctx);
        let mut settings = crate::settings::Settings::default();
        let mut registry = Registry::default();
        registry.start(Request::File(path), Some(tmp.path().into()), &ctx);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while registry.busy() || library.find(&installed.id).is_none() {
            library.poll();
            registry.poll(&mut settings, &library);
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(settings.theme_name, installed.id);
        assert_eq!(registry.message, "Selected Blue ink.");
        assert!(library.find(&installed.id).unwrap().interaction.has_cues());
        crate::theme::apply(&ctx, &settings, &library);
        assert_eq!(
            crate::theme::bg_panel(),
            egui::Color32::from_rgb(0x12, 0x34, 0x56)
        );
    }

    #[test]
    fn supported_media_pass_the_complete_installer() {
        let root = tempfile::tempdir().unwrap();
        // Tiny silent test signals encoded with FFmpeg from anullsrc, mono,
        // 22050 Hz, 0.1 s. The tests themselves need no external tools.
        for (name, data) in [
            (
                "track.mp3",
                &include_bytes!("../tests/theme-registry/silence.mp3")[..],
            ),
            (
                "track.flac",
                &include_bytes!("../tests/theme-registry/silence.flac")[..],
            ),
            (
                "track.ogg",
                &include_bytes!("../tests/theme-registry/silence.ogg")[..],
            ),
            ("track.wav", CUE),
        ] {
            let text = format!("{TOML}[sound]\nfile='{name}'");
            install(&bundle(&text, &[(name, data)]), root.path()).unwrap();
        }
        for (name, format) in [
            ("picture.jpg", image::ImageFormat::Jpeg),
            ("picture.png", image::ImageFormat::Png),
        ] {
            let mut data = Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(1, 1)
                .write_to(&mut data, format)
                .unwrap();
            let text = format!("{TOML}[background]\nimage='{name}'");
            install(&bundle(&text, &[(name, data.get_ref())]), root.path()).unwrap();
        }
    }

    #[test]
    fn invalid_bundles_leave_no_install_or_staging_folder() {
        let root = tempfile::tempdir().unwrap();
        let invalid = [
            bundle("name='No colors'", &[]),
            bundle(&format!("{TOML}radius=100"), &[]),
            bundle(&format!("{TOML}bogus=true"), &[]),
            bundle(
                &format!("{TOML}[background]\ntype='none'\nimage='absent.png'"),
                &[],
            ),
            bundle(TOML, &[("extra.wav", CUE)]),
            bundle(TOML, &[("THEME.toml", b"x")]),
            bundle(TOML, &[("../x", b"x")]),
            bundle(TOML, &[("CON.png", b"x")]),
            bundle(TOML, &[("persona-lobby.wav", CUE)]),
            bundle(
                &format!("{TOML}[sound]\nfile='other.wav'"),
                &[("Other.wav", CUE)],
            ),
            bundle(
                &format!("{TOML}[sound]\nfile='./cue.wav'"),
                &[("cue.wav", CUE)],
            ),
            bundle(
                &format!("{TOML}[sound]\nfile='cue.mp3'"),
                &[("cue.mp3", CUE)],
            ),
            bundle(
                &format!("{TOML}[sound]\nfile='cue.wav'"),
                &[("cue.wav", &CUE[..CUE.len() - 2])],
            ),
            bundle(
                &format!("{TOML}[character]\nimage='pic.png'"),
                &[("pic.png", b"bad png")],
            ),
            bundle(
                &format!("{TOML}[character]\nimage='pic.svg'"),
                &[("pic.svg", b"<svg/>")],
            ),
            bundle(&"x".repeat(themes::MAX_MANIFEST_BYTES as usize + 1), &[]),
            bundle(TOML, &[("large.wav", &vec![0; MAX_BYTES])]),
            bundle(TOML, &vec![("x.wav", CUE); MAX_FILES]),
            br#"{"files":[{"name":"theme.toml","data":"$"}]}"#.to_vec(),
            br#"{"files":[],"run":"unrecognized"}"#.to_vec(),
        ];
        for body in invalid {
            assert!(install(&body, root.path()).is_err());
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        }
    }

    #[test]
    fn edited_themes_and_unrelated_directories_survive_updates() {
        let root = tempfile::tempdir().unwrap();
        let local = root.path().join("blue-ink");
        fs::create_dir(&local).unwrap();
        fs::write(local.join("theme.toml"), "my theme").unwrap();
        let v1 = bundle(TOML, &[]);
        let installed = install(&v1, root.path()).unwrap();
        let dir = root
            .path()
            .join(installed.id.strip_prefix(themes::FILE_PREFIX).unwrap());
        fs::write(dir.join("theme.toml"), "my edit").unwrap();
        assert!(install(&v1, root.path()).is_err());
        let v2 = install(
            &bundle(&TOML.replace("#123456", "#234567"), &[]),
            root.path(),
        )
        .unwrap();
        assert_ne!(installed.id, v2.id);
        assert_eq!(
            fs::read_to_string(dir.join("theme.toml")).unwrap(),
            "my edit"
        );
        assert_eq!(
            fs::read_to_string(local.join("theme.toml")).unwrap(),
            "my theme"
        );
    }

    #[test]
    fn import_respects_existing_themes_and_loader_capacity() {
        let root = tempfile::tempdir().unwrap();
        for n in 0..themes::MAX_THEMES {
            fs::create_dir(root.path().join(format!("local-{n}"))).unwrap();
        }
        assert!(
            install(&bundle(TOML, &[]), root.path())
                .unwrap_err()
                .contains("folder is full")
        );
        assert_eq!(
            fs::read_dir(root.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.path().is_dir())
                .count(),
            themes::MAX_THEMES
        );
    }

    #[test]
    fn next_page_retry_back_and_refresh() {
        let first = json!({"themes":[{"slug":"a","name":"A","version":1}], "nextCursor":"a"})
            .to_string()
            .into_bytes();
        let second = json!({"themes":[{"slug":"b","name":"B","version":2}]})
            .to_string()
            .into_bytes();
        let (url, server) = server(vec![
            ("GET /api/themes ", first.clone()),
            ("GET /api/themes?after=a ", b"unavailable".to_vec()),
            ("GET /api/themes?after=a ", second.clone()),
            ("GET /api/themes ", first.clone()),
            ("GET /api/themes?after=a ", second),
            ("GET /api/themes ", first),
        ]);
        let mut registry = Registry::default();
        let mut settings = crate::settings::Settings::default();
        let library = themes::Library::bundled_only();
        let ctx = egui::Context::default();
        for (request, page, slug, next, failed) in [
            (0, 0, "a", Some("a"), false),
            (1, 0, "a", Some("a"), true),
            (1, 1, "b", None, false),
            (0, 0, "a", Some("a"), false),
            (1, 1, "b", None, false),
            (0, 0, "a", Some("a"), false),
        ] {
            registry.start_at(&url, Request::Browse(request), None, &ctx);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while registry.busy() {
                registry.poll(&mut settings, &library);
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(registry.page(), page);
            assert_eq!(registry.entries[0].slug, slug);
            assert_eq!(registry.next_cursor.as_deref(), next);
            assert_eq!(registry.message == UNAVAILABLE, failed);
        }
        server.join().unwrap();
    }

    /// Release smoke test for an actual download from the website.
    #[test]
    #[ignore = "set FEATHER_TEST_THEME_BUNDLE to a downloaded .feathertheme"]
    fn apply_website_download() {
        let path = PathBuf::from(std::env::var_os("FEATHER_TEST_THEME_BUNDLE").unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let mut settings = crate::settings::Settings::default();
        let ctx = egui::Context::default();
        let mut registry = Registry::default();
        let mut library = themes::Library::watch(Some(tmp.path().into()), &ctx);
        registry.start(Request::File(path), library.dir.clone(), &ctx);
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        loop {
            library.poll();
            registry.poll(&mut settings, &library);
            if !registry.busy()
                && let Some(loaded) = library.find(&settings.theme_name)
            {
                crate::theme::apply(&ctx, &settings, &library);
                let panel = crate::theme::bg_panel();
                assert!(panel == loaded.dark.bg_panel || panel == loaded.light.bg_panel);
                println!(
                    "Applied {} from {} with panel #{:02x}{:02x}{:02x}",
                    loaded.name,
                    loaded.id,
                    panel.r(),
                    panel.g(),
                    panel.b()
                );
                break;
            }
            assert!(std::time::Instant::now() < deadline, "{}", registry.message);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn registry_errors_offer_local_import() {
        let (url, server) = server(vec![("GET /api/themes ", b"offline".to_vec())]);
        assert_eq!(list(&url, None).err().unwrap(), UNAVAILABLE);
        server.join().unwrap();
        assert!(!valid_slug("hello?slug=other"));
        assert!(!valid_slug("com0"));
    }
}
