//! Every image the app shows is loaded here.
//!
//! egui's stock loaders give up easily, and a README pays for it with a red
//! warning icon: an SVG badge whose address does not end in `.svg`, a GIF (egui
//! tags those addresses with a frame number the file loader then cannot find),
//! `logo.png?raw=true`, a path from the repository root, or a link to the
//! picture's page on GitHub rather than to the picture. This loader works out
//! where the image really is, goes by what the data is rather than what the
//! address looks like, decodes off the UI thread, and, when an image truly
//! cannot be had, shows a quiet placeholder instead of an error.

use eframe::egui::{
    self, ColorImage, Vec2,
    load::{Bytes, BytesPoll, ImageLoadResult, ImageLoader, ImagePoll, SizeHint},
    mutex::Mutex,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Marks a display size carried in an image's address. See [`sized`].
const SIZE_MARK: &str = "#feather:";

/// Appends the size an `<img>` tag asked for to its address, where the loader
/// will find it. Markdown itself has no way to say how big an image should be.
pub fn sized(address: &str, width: Option<u32>, height: Option<u32>) -> String {
    match (width, height) {
        (Some(w), Some(h)) => format!("{address}{SIZE_MARK}w={w},h={h}"),
        (Some(w), None) => format!("{address}{SIZE_MARK}w={w}"),
        (None, Some(h)) => format!("{address}{SIZE_MARK}h={h}"),
        (None, None) => address.to_owned(),
    }
}

/// The size an address asks for, in points, and the address without it.
fn wanted_size(uri: &str) -> (&str, Option<u32>, Option<u32>) {
    let Some((address, mark)) = uri.rsplit_once(SIZE_MARK) else {
        return (uri, None, None);
    };
    let (mut width, mut height) = (None, None);
    for part in mark.split(',') {
        match part.split_once('=') {
            Some(("w", v)) => width = v.parse().ok().filter(|v| *v > 0),
            Some(("h", v)) => height = v.parse().ok().filter(|v| *v > 0),
            _ => {}
        }
    }
    (address, width, height)
}

/// Installs egui's image loaders with Feather's in front of them, and returns
/// Feather's so it can be told which repository is open.
pub fn install(ctx: &egui::Context) -> Arc<Loader> {
    egui_extras::install_image_loaders(ctx);
    // Added last, so every image comes to it first.
    let loader = Arc::new(Loader::new());
    ctx.add_image_loader(loader.clone());
    loader
}

/// The `file://` address of `path`. Feather's loader reads it back as
/// exactly this path, whatever else is in the folder (see [`Scope::local`]).
///
/// On Windows that is `file:///C:/dir/a.png`, or `file://server/share/a.png`
/// for a network share. (`format!("file://{}", path.display())` gives
/// `file://C:\dir\a.png`, which egui's own file loader takes for a share on
/// a server called "C:", so the image never loads.)
pub fn file_uri(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        windows_file_uri(&path)
    } else {
        format!("file://{}", escape(&path))
    }
}

/// The address relative links in a document in `dir` are put after.
pub fn folder_uri(dir: &Path) -> String {
    let mut uri = file_uri(dir);
    if !uri.ends_with('/') {
        uri.push('/');
    }
    uri
}

/// [`file_uri`] for a Windows path. Not behind `cfg(windows)`, so that it is
/// tested everywhere.
fn windows_file_uri(path: &str) -> String {
    format!("file://{}", windows_uri_path_from(path, escape))
}

/// The part after `file://` of a Windows path's address, with each part of
/// the path passed through `escape`.
fn windows_uri_path_from(path: &str, escape: fn(&str) -> String) -> String {
    let path = path.replace('\\', "/");
    // `\\?\C:\dir` and `\\?\UNC\server\share`, as `canonicalize` gives them.
    let path = match path.strip_prefix("//?/") {
        Some(rest) => match rest.strip_prefix("UNC/") {
            Some(share) => format!("//{share}"),
            None => rest.to_owned(),
        },
        None => path,
    };
    match path.strip_prefix("//") {
        // A network share: the server is the address's host.
        Some(share) => escape(share),
        None => format!("/{}", escape(path.trim_start_matches('/'))),
    }
}

/// Whether what follows `file://` is a bare Windows path, `C:\dir\a.png` or
/// `\\server\share\a.png`, rather than the address of one.
fn is_bare_windows_path(path: &str) -> bool {
    path.contains('\\') || path.as_bytes().get(1) == Some(&b':')
}

/// Escapes what would otherwise be read as an escape, a query or a fragment
/// rather than as part of the path. An address is decoded exactly once, so
/// this round-trips every path.
fn escape(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            '%' => out.push_str("%25"),
            '#' => out.push_str("%23"),
            '?' => out.push_str("%3F"),
            c => out.push(c),
        }
    }
    out
}

/// The file the part of a `file://` address after the scheme names,
/// percent-decoded once when `decode` is set.
fn uri_path(path: &str, decode: bool) -> PathBuf {
    let path = if decode {
        percent_decode(path)
    } else {
        path.into()
    };
    PathBuf::from(if cfg!(windows) {
        windows_uri_path(&path)
    } else {
        path.into_owned()
    })
}

/// The Windows path the part of a `file://` address after the scheme names.
fn windows_uri_path(path: &str) -> String {
    match path.strip_prefix('/') {
        Some(local) => local.to_owned(),
        None => format!("//{path}"),
    }
}

/// The address without a query (`?raw=true`) or fragment.
fn without_query(address: &str) -> &str {
    address.split(['?', '#']).next().unwrap_or(address)
}

/// `rel`, already decoded, inside `root`; `None` when it would leave it by
/// being absolute, naming a drive, or climbing out with `..`.
fn inside(root: &Path, rel: &str) -> Option<PathBuf> {
    use std::path::Component;
    let mut path = root.to_path_buf();
    let mut depth = 0usize;
    for part in Path::new(rel).components() {
        match part {
            // Pushed alone, a part must still be just a name. On Windows
            // "C:b" in the middle of a path is one, but pushing it would
            // replace everything before it with drive C.
            Component::Normal(part)
                if Path::new(part).components().eq([Component::Normal(part)]) =>
            {
                path.push(part);
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => {
                path.pop();
                depth -= 1;
            }
            Component::Normal(_)
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => return None,
        }
    }
    path.starts_with(root).then_some(path)
}

/// A number for each read and decode started, so that a late result can tell
/// whether its slot is still waiting for it.
fn next_job() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A cache entry that may be waiting on a job in another thread.
trait Slot {
    /// The job it is waiting for, if any.
    fn job(&self) -> Option<u64>;
}

/// Puts the result of `job` in the slot at `key`, but only if that slot is
/// still waiting for that very job: not if it was forgotten in the meantime,
/// or forgotten and started again (an edited file being read anew). Returns
/// whether it did.
fn publish<K, Q, V>(slots: &Mutex<HashMap<K, V>>, key: &Q, job: u64, value: V) -> bool
where
    K: std::borrow::Borrow<Q> + Eq + std::hash::Hash,
    Q: Eq + std::hash::Hash + ?Sized,
    V: Slot,
{
    match slots.lock().get_mut(key) {
        Some(slot) if slot.job() == Some(job) => {
            *slot = value;
            true
        }
        _ => false,
    }
}

/// Where an image's bytes come from.
#[derive(Debug, PartialEq)]
enum Source {
    /// Exactly this file, read by [`Loader`] itself.
    File(PathBuf),
    /// Anything egui's loaders fetch: the web, or bytes built into the app.
    Uri(String),
    /// Nowhere: an address that would leave the repository.
    Nowhere,
}

/// What addresses are resolved against: the open repository.
#[derive(Default)]
struct Scope {
    root: PathBuf,
    /// `owner/name` on GitHub, lowercase, when the repository lives there.
    github: Option<String>,
}

impl Scope {
    /// Where the image a document addressed this way really is.
    fn resolve(&self, uri: &str) -> Source {
        if let Some(path) = uri.strip_prefix("file://") {
            return self.local(path);
        }
        if let Some(found) = self.github_file(uri) {
            return found;
        }
        Source::Uri(uri.to_owned())
    }

    /// `path` is the part of a `file://` address after the scheme. It is
    /// decoded exactly once, as a browser would, so the address of a file
    /// named `a#b.png` cannot be read as `a%23b.png` or the other way round.
    fn local(&self, path: &str) -> Source {
        // `format!("file://{}", path.display())` gives these on Windows:
        // a path as it is written, not an address to decode.
        let bare = cfg!(windows) && is_bare_windows_path(path);
        let owned;
        let path = if bare {
            owned = windows_uri_path_from(path, str::to_owned);
            owned.as_str()
        } else {
            path
        };
        let decoded = |text: &str| -> String {
            if bare {
                text.to_owned()
            } else {
                percent_decode(text).into_owned()
            }
        };
        // The viewer puts the document's folder in front of every relative
        // address, so one that began with "/" now has "//" in it. GitHub reads
        // those from the top of the repository, whatever the document's own
        // folder holds, and never from outside it.
        if !self.root.as_os_str().is_empty()
            && let Some((_, rest)) = path.split_once("//")
        {
            if let Some(file) = inside(&self.root, &decoded(rest)).filter(|f| f.exists()) {
                return Source::File(file);
            }
            // "?raw=true" and the like mean something to GitHub, not to a disk.
            return inside(&self.root, &decoded(without_query(rest)))
                .map_or(Source::Nowhere, Source::File);
        }
        let file = uri_path(path, !bare);
        if file.exists() {
            return Source::File(file);
        }
        Source::File(uri_path(without_query(path), !bare))
    }

    /// A link to a file on GitHub, as the file itself: straight from disk when
    /// it is in this repository (which also works for private ones), otherwise
    /// from GitHub's raw file host.
    fn github_file(&self, uri: &str) -> Option<Source> {
        let rest = uri
            .strip_prefix("https://")
            .or_else(|| uri.strip_prefix("http://"))?;
        let rest = without_query(rest);
        let (host, path) = rest.split_once('/')?;
        let mut parts = path.splitn(3, '/');
        let (owner, name, tail) = (parts.next()?, parts.next()?, parts.next()?);
        let (page, tail) = match host {
            "github.com" | "www.github.com" => {
                let (kind, tail) = tail.split_once('/')?;
                if kind != "blob" && kind != "raw" {
                    return None;
                }
                (kind == "blob", tail)
            }
            "raw.githubusercontent.com" => (false, tail),
            _ => return None,
        };
        let tail = tail.strip_prefix("refs/heads/").unwrap_or(tail);
        let slug = format!("{owner}/{name}").to_lowercase();
        if self.github.as_deref() == Some(slug.as_str()) {
            // `tail` is "<branch>/<path>", and a branch name can contain
            // slashes, so try every split.
            let mut candidate = tail;
            while let Some((_, shorter)) = candidate.split_once('/') {
                if let Some(file) = inside(&self.root, &percent_decode(shorter))
                    && file.is_file()
                {
                    return Some(Source::File(file));
                }
                candidate = shorter;
            }
        }
        page.then(|| {
            Source::Uri(format!(
                "https://raw.githubusercontent.com/{owner}/{name}/{tail}"
            ))
        })
    }
}

/// `%20` and friends, as the bytes they stand for.
fn percent_decode(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('%') {
        return text.into();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((high * 16 + low) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned().into()
}

/// A file being read for [`Loader`].
#[derive(Clone)]
enum Read {
    /// Being read by the job numbered so.
    Reading(u64),
    Ready(Arc<[u8]>),
    Failed,
}

impl Slot for Read {
    fn job(&self) -> Option<u64> {
        match self {
            Read::Reading(job) => Some(*job),
            Read::Ready(_) | Read::Failed => None,
        }
    }
}

enum Raster {
    /// Being decoded by the job numbered so.
    Decoding(u64),
    Ready(Arc<ColorImage>),
    /// Could not be fetched or decoded. Drawn as the placeholder.
    Failed,
}

impl Slot for Raster {
    fn job(&self) -> Option<u64> {
        match self {
            Raster::Decoding(job) => Some(*job),
            Raster::Ready(_) | Raster::Failed => None,
        }
    }
}

pub struct Loader {
    scope: Mutex<Scope>,
    /// Photos and screenshots, by address.
    rasters: Arc<Mutex<HashMap<String, Raster>>>,
    /// SVGs, which are drawn afresh for each size they are shown at.
    vectors: Mutex<HashMap<(String, SizeHint), Arc<ColorImage>>>,
    placeholders: Mutex<HashMap<SizeHint, Arc<ColorImage>>>,
    /// Files from disk, by exact path. Read here rather than by egui's file
    /// loader, which tries an address both as written and decoded and so can
    /// open the wrong one of `a#b.png` and `a%23b.png`.
    files: Arc<Mutex<HashMap<PathBuf, Read>>>,
    options: resvg::usvg::Options<'static>,
}

const PLACEHOLDER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="150" height="28">
    <rect x="0.5" y="0.5" width="149" height="27" rx="6" fill="#888" fill-opacity="0.1" stroke="#888" stroke-opacity="0.35"/>
    <text x="75" y="18" text-anchor="middle" font-size="12" fill="#8a8a8a">Image unavailable</text>
</svg>"##;

impl Loader {
    pub fn new() -> Self {
        let mut options = resvg::usvg::Options::default();
        // Text is drawn with the app's own font. Loading every font on the
        // system instead would add a noticeable pause at startup.
        let fonts = options.fontdb_mut();
        fonts.load_font_data(include_bytes!("../assets/fonts/Inter-Regular.ttf").to_vec());
        fonts.load_font_data(include_bytes!("../assets/fonts/Inter-SemiBold.ttf").to_vec());
        for generic in [
            resvg::usvg::fontdb::Database::set_sans_serif_family,
            resvg::usvg::fontdb::Database::set_serif_family,
            resvg::usvg::fontdb::Database::set_monospace_family,
            resvg::usvg::fontdb::Database::set_cursive_family,
            resvg::usvg::fontdb::Database::set_fantasy_family,
        ] {
            generic(fonts, "Inter");
        }
        options.font_family = "Inter".to_owned();
        Self {
            scope: Mutex::default(),
            rasters: Arc::default(),
            vectors: Mutex::default(),
            placeholders: Mutex::default(),
            files: Arc::default(),
            options,
        }
    }

    /// Tells the loader which repository is open, so it can find images that
    /// are addressed from its root or by their GitHub link.
    pub fn set_repository(&self, root: &Path, github: Option<String>) {
        *self.scope.lock() = Scope {
            root: root.to_owned(),
            github: github.map(|slug| slug.to_lowercase()),
        };
        // What an address resolves to may have changed.
        self.rasters.lock().clear();
        self.vectors.lock().clear();
    }

    fn placeholder(&self, size_hint: SizeHint) -> ImageLoadResult {
        let mut cache = self.placeholders.lock();
        let image = match cache.get(&size_hint) {
            Some(image) => image.clone(),
            None => {
                let image = egui_extras::image::load_svg_bytes_with_size(
                    PLACEHOLDER.as_bytes(),
                    size_hint,
                    &self.options,
                )
                .unwrap_or_else(|_| ColorImage::filled([1, 1], egui::Color32::TRANSPARENT));
                let image = Arc::new(image);
                cache.insert(size_hint, image.clone());
                image
            }
        };
        Ok(ImagePoll::Ready { image })
    }

    /// The bytes of `path`, read off the UI thread.
    fn read(&self, ctx: &egui::Context, path: &Path) -> Read {
        let mut files = self.files.lock();
        if let Some(read) = files.get(path) {
            return read.clone();
        }
        let job = next_job();
        files.insert(path.to_owned(), Read::Reading(job));
        drop(files);
        let files = self.files.clone();
        let path = path.to_owned();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let read = match std::fs::read(&path) {
                Ok(bytes) => Read::Ready(bytes.into()),
                Err(_) => Read::Failed,
            };
            publish(&files, path.as_path(), job, read);
            ctx.request_repaint();
        });
        Read::Reading(job)
    }

    fn fail(&self, uri: &str, size_hint: SizeHint) -> ImageLoadResult {
        self.rasters.lock().insert(uri.to_owned(), Raster::Failed);
        self.placeholder(size_hint)
    }
}

/// Whether these bytes are an SVG document, whatever the address says.
fn looks_like_svg(uri: &str, mime: Option<&str>, bytes: &[u8]) -> bool {
    if egui::load::has_extension(uri, "svg") || mime.is_some_and(|m| m.contains("svg")) {
        return true;
    }
    // Skip a byte-order mark and whitespace, then an XML prolog or comments.
    let head = &bytes[..bytes.len().min(1024)];
    let text = String::from_utf8_lossy(head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with("<svg")
        || (text.starts_with("<?xml") || text.starts_with("<!--")) && text.contains("<svg")
}

/// The pixel size to decode to and the point size to show at, given the size
/// the document asked for (if any) and the largest texture the GPU takes.
fn fit(
    original: [u32; 2],
    width: Option<u32>,
    height: Option<u32>,
    pixels_per_point: f32,
    max_side: u32,
) -> ([u32; 2], Option<Vec2>) {
    let [w, h] = [original[0].max(1) as f32, original[1].max(1) as f32];
    let shown = match (width, height) {
        (Some(width), Some(height)) => Some(Vec2::new(width as f32, height as f32)),
        (Some(width), None) => Some(Vec2::new(width as f32, width as f32 * h / w)),
        (None, Some(height)) => Some(Vec2::new(height as f32 * w / h, height as f32)),
        (None, None) => None,
    };
    // Never enlarge: decode to what the screen will show, or less.
    let scale = shown.map_or(1.0, |shown| {
        (shown.x * pixels_per_point / w).max(shown.y * pixels_per_point / h)
    });
    let scale = scale
        .min(max_side as f32 / w)
        .min(max_side as f32 / h)
        .min(1.0);
    let pixels = [
        ((w * scale).round() as u32).max(1),
        ((h * scale).round() as u32).max(1),
    ];
    (pixels, shown)
}

fn decode(
    bytes: &[u8],
    width: Option<u32>,
    height: Option<u32>,
    pixels_per_point: f32,
    max_side: u32,
) -> Result<ColorImage, String> {
    let image = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let original = [image.width(), image.height()];
    let (pixels, shown) = fit(original, width, height, pixels_per_point, max_side);
    let image = if pixels == original {
        image
    } else {
        image.resize_exact(pixels[0], pixels[1], image::imageops::FilterType::Triangle)
    };
    let rgba = image.to_rgba8();
    let mut image =
        ColorImage::from_rgba_unmultiplied([pixels[0] as usize, pixels[1] as usize], &rgba);
    if let Some(shown) = shown {
        image.source_size = shown;
    }
    Ok(image)
}

impl ImageLoader for Loader {
    fn id(&self) -> &str {
        "feather::images::Loader"
    }

    fn load(&self, ctx: &egui::Context, uri: &str, size_hint: SizeHint) -> ImageLoadResult {
        // egui adds "#<frame>" to the address of anything that could be animated.
        let uri = egui::decode_animated_image_uri(uri).map_or(uri, |(uri, _)| uri);
        match self.rasters.lock().get(uri) {
            Some(Raster::Ready(image)) => {
                return Ok(ImagePoll::Ready {
                    image: image.clone(),
                });
            }
            Some(Raster::Decoding(_)) => return Ok(ImagePoll::Pending { size: None }),
            Some(Raster::Failed) => return self.placeholder(size_hint),
            None => {}
        }
        let vector_key = (uri.to_owned(), size_hint);
        if let Some(image) = self.vectors.lock().get(&vector_key) {
            return Ok(ImagePoll::Ready {
                image: image.clone(),
            });
        }

        let (address, width, height) = wanted_size(uri);
        let source = self.scope.lock().resolve(address);
        let (bytes, mime, source) = match source {
            Source::File(path) => match self.read(ctx, &path) {
                Read::Ready(bytes) => (
                    Bytes::Shared(bytes),
                    None,
                    path.to_string_lossy().into_owned(),
                ),
                Read::Reading(_) => return Ok(ImagePoll::Pending { size: None }),
                Read::Failed => return self.fail(uri, size_hint),
            },
            Source::Uri(source) => match ctx.try_load_bytes(&source) {
                Ok(BytesPoll::Ready { bytes, mime, .. }) => (bytes, mime, source),
                Ok(BytesPoll::Pending { size }) => return Ok(ImagePoll::Pending { size }),
                Err(_) => return self.fail(uri, size_hint),
            },
            Source::Nowhere => return self.fail(uri, size_hint),
        };

        if looks_like_svg(&source, mime.as_deref(), &bytes) {
            let hint = match (width, height) {
                (Some(width), _) => {
                    SizeHint::Width((width as f32 * ctx.pixels_per_point()).round() as u32)
                }
                (None, Some(height)) => {
                    SizeHint::Height((height as f32 * ctx.pixels_per_point()).round() as u32)
                }
                (None, None) => size_hint,
            };
            return match egui_extras::image::load_svg_bytes_with_size(&bytes, hint, &self.options) {
                Ok(mut image) => {
                    if width.is_some() || height.is_some() {
                        // Show it at the size asked for, however many pixels that took.
                        let [w, h] = image.size;
                        image.source_size = Vec2::new(w as f32, h as f32) / ctx.pixels_per_point();
                    }
                    let image = Arc::new(image);
                    self.vectors.lock().insert(vector_key, image.clone());
                    Ok(ImagePoll::Ready { image })
                }
                Err(_) => self.fail(uri, size_hint),
            };
        }

        // Decoding a large screenshot takes long enough to notice: not on this thread.
        let job = next_job();
        self.rasters
            .lock()
            .insert(uri.to_owned(), Raster::Decoding(job));
        let rasters = self.rasters.clone();
        let key = uri.to_owned();
        let ctx = ctx.clone();
        let pixels_per_point = ctx.pixels_per_point();
        let max_side = ctx.input(|i| i.max_texture_side).min(8192) as u32;
        std::thread::spawn(move || {
            let raster = match decode(&bytes, width, height, pixels_per_point, max_side) {
                Ok(image) => Raster::Ready(Arc::new(image)),
                Err(_) => Raster::Failed,
            };
            publish(&rasters, key.as_str(), job, raster);
            ctx.request_repaint();
        });
        Ok(ImagePoll::Pending { size: None })
    }

    fn forget(&self, uri: &str) {
        // The file may have changed: read it again next time.
        let address = egui::decode_animated_image_uri(uri).map_or(uri, |(uri, _)| uri);
        if let Source::File(path) = self.scope.lock().resolve(wanted_size(address).0) {
            self.files.lock().remove(&path);
        }
        let same = |cached: &str| cached == uri || wanted_size(cached).0 == uri;
        self.rasters.lock().retain(|cached, _| !same(cached));
        self.vectors.lock().retain(|(cached, _), _| !same(cached));
    }

    fn forget_all(&self) {
        self.rasters.lock().clear();
        self.vectors.lock().clear();
        self.files.lock().clear();
    }

    fn has_pending(&self) -> bool {
        self.rasters
            .lock()
            .values()
            .any(|raster| matches!(raster, Raster::Decoding(_)))
            || self
                .files
                .lock()
                .values()
                .any(|read| matches!(read, Read::Reading(_)))
    }

    fn byte_size(&self) -> usize {
        let size = |image: &ColorImage| image.pixels.len() * size_of::<egui::Color32>();
        let rasters: usize = self
            .rasters
            .lock()
            .values()
            .map(|raster| match raster {
                Raster::Ready(image) => size(image),
                Raster::Decoding(_) | Raster::Failed => 0,
            })
            .sum();
        let vectors: usize = self.vectors.lock().values().map(|image| size(image)).sum();
        let files: usize = self
            .files
            .lock()
            .values()
            .map(|read| match read {
                Read::Ready(bytes) => bytes.len(),
                Read::Reading(_) | Read::Failed => 0,
            })
            .sum();
        rasters + vectors + files
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BADGE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="90" height="20" role="img">
        <rect width="90" height="20" rx="3" fill="#555"/>
        <text x="45" y="14" fill="#fff" text-anchor="middle" font-family="Verdana,Geneva,DejaVu Sans,sans-serif" font-size="11">Next.js</text>
    </svg>"##;

    #[test]
    fn recognises_svg_by_content_not_address() {
        let badge = "https://img.shields.io/badge/Next.js-15-black";
        assert!(looks_like_svg(
            badge,
            Some("image/svg+xml;charset=utf-8"),
            b""
        ));
        assert!(looks_like_svg(badge, None, BADGE.as_bytes()));
        assert!(looks_like_svg(
            badge,
            None,
            b"<?xml version=\"1.0\"?>\n<svg></svg>"
        ));
        assert!(looks_like_svg("file:///a/logo.svg", None, b""));
        assert!(!looks_like_svg(badge, Some("image/png"), b"\x89PNG\r\n"));
        assert!(!looks_like_svg(
            badge,
            None,
            b"<html><body>Not found</body></html>"
        ));
    }

    #[test]
    fn draws_badge_text_with_the_bundled_font() {
        let loader = Loader::new();
        let render = |svg: &str| {
            egui_extras::image::load_svg_bytes_with_size(
                svg.as_bytes(),
                SizeHint::default(),
                &loader.options,
            )
            .expect("valid svg")
        };
        let with_text = render(BADGE);
        let without_text = render(&BADGE.replace("Next.js", ""));
        assert_eq!(with_text.size, [90, 20]);
        // The label is asked for in fonts we don't have; it must still be drawn.
        assert_ne!(with_text.pixels, without_text.pixels);
    }

    #[test]
    fn finds_images_the_way_github_does() {
        let dir = std::env::temp_dir().join(format!("feather-images-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs/my shots")).unwrap();
        std::fs::write(dir.join("docs/logo.png"), b"x").unwrap();
        std::fs::write(dir.join("docs/my shots/a.png"), b"x").unwrap();
        let scope = Scope {
            root: dir.clone(),
            github: Some("nyaughh/feather".to_owned()),
        };
        let root = folder_uri(&dir);
        let address = |rel: &str| format!("{root}{rel}");
        let file = |rel: &str| Source::File(dir.join(rel));
        let resolve = |uri: &str| scope.resolve(uri);

        // Plain relative paths, decoded once.
        assert_eq!(resolve(&address("docs/logo.png")), file("docs/logo.png"));
        assert_eq!(
            resolve(&address("docs/./my shots/a.png")),
            file("docs/my shots/a.png")
        );
        assert_eq!(
            resolve(&address("docs/my%20shots/a.png")),
            file("docs/my shots/a.png")
        );
        // Query strings are dropped.
        assert_eq!(
            resolve(&address("docs/logo.png?raw=true")),
            file("docs/logo.png")
        );
        // "/docs/logo.png" written in docs/guide.md means the repository's docs folder.
        assert_eq!(
            resolve(&address("docs//docs/logo.png")),
            file("docs/logo.png")
        );
        assert_eq!(
            resolve(&address("docs//docs/my%20shots/a.png?raw=true")),
            file("docs/my shots/a.png")
        );
        // An address built from a bare Windows path is read as written.
        if cfg!(windows) {
            let bare = format!("file://{}", dir.display());
            assert_eq!(
                resolve(&format!(r"{bare}\docs\logo.png")),
                file("docs/logo.png")
            );
            assert_eq!(
                resolve(&format!(r"{bare}\docs/logo.png?raw=true")),
                file("docs/logo.png")
            );
            assert_eq!(
                resolve(&format!(r"{bare}\docs//docs/logo.png")),
                file("docs/logo.png")
            );
        }
        // Links to this repository on GitHub come from disk, whatever the branch.
        for link in [
            "https://github.com/Nyaughh/feather/blob/main/docs/logo.png",
            "https://github.com/Nyaughh/feather/raw/feat/new-ui/docs/logo.png?raw=true",
            "https://raw.githubusercontent.com/nyaughh/feather/refs/heads/main/docs/logo.png",
        ] {
            assert_eq!(resolve(link), file("docs/logo.png"), "{link}");
        }
        assert_eq!(
            resolve("https://github.com/Nyaughh/feather/blob/main/docs/my%20shots/a.png"),
            file("docs/my shots/a.png")
        );
        // Someone else's file page becomes the file.
        assert_eq!(
            scope.resolve("https://github.com/rust-lang/rust/blob/master/logo.png?raw=true"),
            Source::Uri("https://raw.githubusercontent.com/rust-lang/rust/master/logo.png".into())
        );
        // Everything else passes through.
        for other in [
            "https://img.shields.io/badge/a-b-green",
            "https://github.com/user-attachments/assets/1234",
            "https://raw.githubusercontent.com/rust-lang/rust/master/logo.png",
        ] {
            assert_eq!(scope.resolve(other), Source::Uri(other.into()));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn addresses_from_the_repository_root_stay_in_it() {
        let parent = scratch("root");
        let dir = parent.join("repo");
        std::fs::create_dir_all(dir.join("docs/assets")).unwrap();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("docs/assets/foo.png"), b"docs").unwrap();
        std::fs::write(dir.join("assets/foo.png"), b"root").unwrap();
        std::fs::write(parent.join("secret.png"), b"outside").unwrap();
        let scope = Scope {
            root: dir.clone(),
            github: Some("nyaughh/feather".to_owned()),
        };
        let docs = folder_uri(&dir.join("docs"));

        // "/assets/foo.png" in docs/guide.md is the repository's, even though
        // the document's folder has one by that name too.
        assert_eq!(
            scope.resolve(&format!("{docs}/assets/foo.png")),
            Source::File(dir.join("assets/foo.png"))
        );
        assert_eq!(
            scope.resolve(&format!("{docs}assets/foo.png")),
            Source::File(dir.join("docs/assets/foo.png"))
        );
        // Going up inside the repository is fine.
        assert_eq!(
            scope.resolve(&format!("{docs}/docs/../assets/foo.png")),
            Source::File(dir.join("assets/foo.png"))
        );

        // Nothing from the root may leave it, before or after decoding.
        let mut escapes = vec![
            "/../secret.png".to_owned(),
            "/..%2Fsecret.png".to_owned(),
            "/docs/..%2F..%2Fsecret.png".to_owned(),
            "/%2E%2E/secret.png".to_owned(),
            format!(
                "/{}",
                file_uri(&parent.join("secret.png")).trim_start_matches("file://")
            ),
            format!("/{}", escape(&parent.join("secret.png").to_string_lossy())),
        ];
        if cfg!(windows) {
            let secret = parent.join("secret.png").display().to_string();
            escapes.push(format!(
                "/{}",
                secret.replace(std::path::MAIN_SEPARATOR, "%5C")
            ));
            escapes.push("/..%5Csecret.png".to_owned());
            escapes.push(format!("/{}", &secret[..2]));
        }
        for escape in escapes {
            let address = format!("{docs}{escape}");
            let resolved = scope.resolve(&address);
            assert_eq!(resolved, Source::Nowhere, "{address}");
        }
        // Nor may a link to this repository on GitHub.
        for link in [
            "https://github.com/Nyaughh/feather/blob/main/..%2Fsecret.png",
            "https://github.com/Nyaughh/feather/blob/main/%2E%2E/secret.png",
            "https://raw.githubusercontent.com/nyaughh/feather/main/..%2Fsecret.png",
        ] {
            let resolved = scope.resolve(link);
            assert!(
                !matches!(resolved, Source::File(_)),
                "{link} -> {resolved:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn sizes_from_img_tags_survive_the_trip_through_markdown() {
        assert_eq!(wanted_size("file:///a.png"), ("file:///a.png", None, None));
        let address = sized("https://x.dev/a.png", Some(120), None);
        assert_eq!(
            wanted_size(&address),
            ("https://x.dev/a.png", Some(120), None)
        );
        let address = sized("a.gif", Some(40), Some(20));
        // egui's frame number comes after ours and is taken off first.
        let framed = format!("{address}#0");
        let (unframed, _) = egui::decode_animated_image_uri(&framed).unwrap();
        assert_eq!(wanted_size(unframed), ("a.gif", Some(40), Some(20)));
    }

    #[test]
    fn decodes_to_the_size_shown_and_never_enlarges() {
        // A 1000px logo shown 100 points wide on a 2x screen needs 200 pixels.
        let (pixels, shown) = fit([1000, 500], Some(100), None, 2.0, 8192);
        assert_eq!(pixels, [200, 100]);
        assert_eq!(shown, Some(Vec2::new(100.0, 50.0)));
        // A small image asked to be large keeps its pixels and is stretched.
        let (pixels, shown) = fit([50, 50], None, Some(200), 1.0, 8192);
        assert_eq!(pixels, [50, 50]);
        assert_eq!(shown, Some(Vec2::new(200.0, 200.0)));
        // No size asked for: as it is, unless the GPU cannot take it.
        assert_eq!(fit([640, 480], None, None, 2.0, 8192), ([640, 480], None));
        assert_eq!(fit([16384, 1024], None, None, 1.0, 8192).0, [8192, 512]);
    }

    #[test]
    fn decodes_a_gif_and_reports_garbage() {
        // The smallest valid GIF: one transparent pixel.
        let gif: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
        let image = decode(gif, None, None, 1.0, 8192).expect("valid gif");
        assert_eq!(image.size, [1, 1]);
        assert!(decode(b"<html>Not found</html>", None, None, 1.0, 8192).is_err());
    }

    #[test]
    fn file_uris_are_ones_egui_reads() {
        // Windows paths, as `display()` and `canonicalize` give them.
        let cases = [
            (
                r"C:\Users\a\repo\x.png",
                "file:///C:/Users/a/repo/x.png",
                "C:/Users/a/repo/x.png",
            ),
            (
                r"\\?\C:\Users\a\x.png",
                "file:///C:/Users/a/x.png",
                "C:/Users/a/x.png",
            ),
            (
                r"\\server\share\x.png",
                "file://server/share/x.png",
                "//server/share/x.png",
            ),
            (
                r"\\?\UNC\server\share\x.png",
                "file://server/share/x.png",
                "//server/share/x.png",
            ),
            (
                r"C:\a b\#1 100%.png",
                "file:///C:/a b/%231 100%25.png",
                "C:/a b/#1 100%.png",
            ),
        ];
        for (path, uri, read_back) in cases {
            assert_eq!(windows_file_uri(path), uri, "{path}");
            // egui's file loader reads it back as the same file.
            let rest = uri.strip_prefix("file://").unwrap();
            assert_eq!(windows_uri_path(&percent_decode(rest)), read_back, "{uri}");
        }
        assert!(is_bare_windows_path(r"C:\x.png"));
        assert!(is_bare_windows_path("C:/x.png"));
        assert!(is_bare_windows_path(r"\\server\share\x.png"));
        assert!(!is_bare_windows_path("/C:/x.png"));
        assert!(!is_bare_windows_path("server/share/x.png"));
        assert!(!is_bare_windows_path("/home/a/x.png"));

        if cfg!(windows) {
            assert_eq!(file_uri(Path::new(r"C:\repo\docs")), "file:///C:/repo/docs");
            assert_eq!(
                folder_uri(Path::new(r"\\?\C:\repo\docs")),
                "file:///C:/repo/docs/"
            );
        } else {
            assert_eq!(
                file_uri(Path::new("/home/a b/#1 100%.png")),
                "file:///home/a b/%231 100%25.png"
            );
            assert_eq!(
                folder_uri(Path::new("/home/a/docs")),
                "file:///home/a/docs/"
            );
            assert_eq!(folder_uri(Path::new("/")), "file:///");
        }
    }

    /// egui set up as the app sets it up, without a window.
    fn headless() -> (egui::Context, Arc<Loader>) {
        let ctx = egui::Context::default();
        let loader = install(&ctx);
        (ctx, loader)
    }

    /// Loads `uri` as an `egui::Image` would, waiting for it to be read and decoded.
    fn load(ctx: &egui::Context, uri: &str) -> Arc<ColorImage> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            match ctx.try_load_image(uri, SizeHint::default()) {
                Ok(ImagePoll::Ready { image }) => return image,
                Ok(ImagePoll::Pending { .. }) => {
                    assert!(std::time::Instant::now() < deadline, "{uri} never loaded");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("{uri}: {error}"),
            }
        }
    }

    /// Whether `image` is the "Image unavailable" note rather than the picture.
    fn is_placeholder(loader: &Loader, image: &Arc<ColorImage>) -> bool {
        loader
            .placeholders
            .lock()
            .values()
            .any(|placeholder| Arc::ptr_eq(placeholder, image))
    }

    /// A folder to write test images into, with characters in its name that
    /// an address has to escape.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("feather {name} #1 100% {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const COLOUR: [u8; 4] = [200, 40, 40, 255];

    fn write_image(path: &Path, format: image::ImageFormat) {
        let picture = image::RgbaImage::from_pixel(6, 4, image::Rgba(COLOUR));
        let picture = match format {
            // These two have no alpha channel.
            image::ImageFormat::Jpeg | image::ImageFormat::Bmp => {
                image::DynamicImage::from(image::DynamicImage::ImageRgba8(picture).to_rgb8())
            }
            _ => image::DynamicImage::ImageRgba8(picture),
        };
        picture.save_with_format(path, format).unwrap();
    }

    const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="6" height="4"><rect width="6" height="4" fill="#c82828"/></svg>"##;

    fn assert_picture(loader: &Loader, image: &Arc<ColorImage>, what: &str) {
        assert!(!is_placeholder(loader, image), "{what} did not load");
        assert_eq!(image.size, [6, 4], "{what}");
        let pixel = image.pixels[image.width() + 1].to_srgba_unmultiplied();
        for (got, want) in pixel.iter().zip(COLOUR) {
            // JPEG is lossy.
            assert!(got.abs_diff(want) <= 12, "{what}: {pixel:?}");
        }
    }

    #[test]
    fn every_format_loads_from_disk_through_egui() {
        use image::ImageFormat;
        let dir = scratch("formats");
        let (ctx, loader) = headless();
        for (name, format) in [
            ("a.png", ImageFormat::Png),
            ("a.jpg", ImageFormat::Jpeg),
            ("a.jpeg", ImageFormat::Jpeg),
            ("a.gif", ImageFormat::Gif),
            ("a.webp", ImageFormat::WebP),
            ("a.bmp", ImageFormat::Bmp),
            ("a.ico", ImageFormat::Ico),
            ("UPPER.PNG", ImageFormat::Png),
        ] {
            let path = dir.join(name);
            write_image(&path, format);
            assert!(crate::document::is_image(name), "{name}");
            // The address the file view shows it by.
            let file = crate::document::load(&path, name);
            assert!(matches!(file.body, crate::document::Body::Image), "{name}");
            let image = load(&ctx, &file.uri());
            assert_picture(&loader, &image, name);
            // An address built by hand the old way works too.
            let image = load(&ctx, &format!("file://{}", path.display()));
            assert_picture(&loader, &image, &format!("{name} (bare path)"));
        }
        // egui puts a frame number after anything that could be animated.
        let image = load(&ctx, &format!("{}#0", file_uri(&dir.join("a.gif"))));
        assert_picture(&loader, &image, "a.gif#0");

        let svg = dir.join("a.svg");
        std::fs::write(&svg, SQUARE).unwrap();
        let image = load(&ctx, &file_uri(&svg));
        assert_picture(&loader, &image, "a.svg");

        // A file that is not there, or not a picture, is the quiet note.
        let missing = load(&ctx, &file_uri(&dir.join("missing.png")));
        assert!(is_placeholder(&loader, &missing));
        std::fs::write(dir.join("junk.png"), b"<html>Not found</html>").unwrap();
        let junk = load(&ctx, &file_uri(&dir.join("junk.png")));
        assert!(is_placeholder(&loader, &junk));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_file_loads_as_itself_beside_its_escaped_twin() {
        // A plain folder name: escaping one would hide the twin from a
        // loader that tries the address as written first.
        let dir = std::env::temp_dir().join(format!("feather-twins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut twins = vec![
            ("a#b.png", "a%23b.png"),
            ("a%b.png", "a%25b.png"),
            ("a b.png", "a%20b.png"),
            ("a#1.png", "a%231.png"),
        ];
        // Windows has no `?` in file names.
        if !cfg!(windows) {
            twins.push(("a?b.png", "a%3Fb.png"));
        }
        let (ctx, loader) = headless();
        let mut width = 1;
        for (plain, escaped) in twins {
            // A different size for each, so each can be told apart.
            let mut sizes = Vec::new();
            for name in [plain, escaped] {
                width += 1;
                image::RgbaImage::from_pixel(width, 3, image::Rgba(COLOUR))
                    .save_with_format(dir.join(name), image::ImageFormat::Png)
                    .unwrap();
                sizes.push((name, [width as usize, 3]));
            }
            for (name, size) in sizes {
                let file = crate::document::load(&dir.join(name), name);
                let image = load(&ctx, &file.uri());
                assert!(!is_placeholder(&loader, &image), "{name}");
                assert_eq!(image.size, size, "{name} loaded its twin");
                // And from a document in the same folder, by its own name escaped.
                let image = load(&ctx, &format!("{}{}", folder_uri(&dir), escape(name)));
                assert_eq!(image.size, size, "{name} from a document");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edited_image_is_read_again_once_forgotten() {
        let dir = scratch("edited");
        let path = dir.join("a.png");
        let save = |width| {
            image::RgbaImage::from_pixel(width, 3, image::Rgba(COLOUR))
                .save_with_format(&path, image::ImageFormat::Png)
                .unwrap();
        };
        let (ctx, _loader) = headless();
        save(2);
        let uri = crate::document::load(&path, "a.png").uri();
        assert_eq!(load(&ctx, &uri).size, [2, 3]);
        save(5);
        // What the app does when it sees the file change.
        ctx.forget_image(&uri);
        assert_eq!(load(&ctx, &uri).size, [5, 3]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_that_looks_like_a_drive_stays_inside_the_root() {
        let root = std::env::temp_dir().join("feather-root");
        for rel in [
            "a/C:b.png",
            "a/C:/b.png",
            "docs/C:",
            "a/c:..",
            "a/D:x/y.png",
        ] {
            if cfg!(windows) {
                // Pushed alone, "C:b.png" would have replaced the root with
                // drive C.
                assert_eq!(inside(&root, rel), None, "{rel}");
            } else {
                // Elsewhere ":" is just a letter in a name.
                let found = inside(&root, rel).unwrap();
                assert!(found.starts_with(&root), "{rel}");
            }
        }
        if cfg!(windows) {
            let mut pushed = root.clone();
            pushed.push("C:b.png");
            assert!(!pushed.starts_with(&root), "what this guards against");
        }
        // Ordinary names are kept as they are.
        assert_eq!(
            inside(&root, "docs/./a b/../c.png"),
            Some(root.join("docs").join("c.png"))
        );
        // And through a document's address.
        let scope = Scope {
            root: root.clone(),
            github: None,
        };
        let docs = folder_uri(&root.join("docs"));
        for rel in [
            "/docs/C:secret.png",
            "/docs/C:%2Fsecret.png",
            "/a/C:%5Cx.png",
        ] {
            let resolved = scope.resolve(&format!("{docs}{rel}"));
            if cfg!(windows) {
                assert_eq!(resolved, Source::Nowhere, "{rel}");
            } else {
                assert!(
                    matches!(&resolved, Source::File(path) if path.starts_with(&root)),
                    "{rel} -> {resolved:?}"
                );
            }
        }
    }

    #[test]
    fn a_late_result_only_lands_in_the_slot_still_waiting_for_it() {
        // A file is read, forgotten because it changed, and read again
        // before the first, slow read finishes.
        let files: Mutex<HashMap<PathBuf, Read>> = Mutex::default();
        let path = Path::new("a.png");
        let (first, second) = (next_job(), next_job());
        files.lock().insert(path.to_owned(), Read::Reading(first));
        files.lock().remove(path);
        files.lock().insert(path.to_owned(), Read::Reading(second));
        // The stale bytes, or a stale failure, are dropped.
        assert!(!publish(
            &files,
            path,
            first,
            Read::Ready(b"old".as_slice().into())
        ));
        assert!(!publish(&files, path, first, Read::Failed));
        assert!(matches!(files.lock().get(path), Some(Read::Reading(job)) if *job == second));
        // The current read lands, once.
        assert!(publish(
            &files,
            path,
            second,
            Read::Ready(b"new".as_slice().into())
        ));
        assert!(matches!(files.lock().get(path), Some(Read::Ready(bytes)) if &bytes[..] == b"new"));
        assert!(!publish(&files, path, second, Read::Failed));
        // Nothing lands in a slot that was forgotten for good.
        files.lock().remove(path);
        assert!(!publish(&files, path, second, Read::Failed));
        assert!(files.lock().get(path).is_none());

        // The same for decoded pictures.
        let rasters: Mutex<HashMap<String, Raster>> = Mutex::default();
        let key = "file:///a.png";
        let (first, second) = (next_job(), next_job());
        rasters
            .lock()
            .insert(key.to_owned(), Raster::Decoding(first));
        rasters.lock().remove(key);
        rasters
            .lock()
            .insert(key.to_owned(), Raster::Decoding(second));
        let old = Arc::new(ColorImage::filled([1, 1], egui::Color32::RED));
        let new = Arc::new(ColorImage::filled([2, 2], egui::Color32::BLUE));
        assert!(!publish(&rasters, key, first, Raster::Ready(old)));
        assert!(!publish(&rasters, key, first, Raster::Failed));
        assert!(publish(&rasters, key, second, Raster::Ready(new)));
        assert!(
            matches!(rasters.lock().get(key), Some(Raster::Ready(image)) if image.size == [2, 2])
        );
    }

    #[test]
    fn feathers_loader_is_installed_in_front_of_eguis() {
        let (ctx, loader) = headless();
        assert!(ctx.is_loader_installed(egui_extras::loaders::file_loader::FileLoader::ID));
        assert!(ctx.is_loader_installed(egui_extras::loaders::http_loader::EhttpLoader::ID));
        assert!(ctx.is_loader_installed(loader.id()));
        // egui tries the last one added first.
        let loaders = ctx.loaders();
        let images = loaders.image.lock();
        assert_eq!(images.last().map(|l| l.id()), Some(loader.id()));
        drop(images);
        // egui's own loaders would report an error here; Feather's comes
        // first and draws the note instead.
        let image = load(&ctx, "file:///nowhere/at/all.png");
        assert!(is_placeholder(&loader, &image));
    }

    /// One frame, with nothing to draw it on.
    fn run_pass(ctx: &egui::Context, show: impl FnMut(&mut egui::Ui)) {
        // Tall enough that no image is scrolled out of sight.
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(1200.0, 20000.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, show).textures_delta.clear();
    }

    /// Whether an image whose address ends with `wanted` has been shown and
    /// is no longer loading.
    fn settled(loader: &Loader, wanted: &str) -> bool {
        let raster =
            loader.rasters.lock().iter().any(|(uri, raster)| {
                uri.ends_with(wanted) && !matches!(raster, Raster::Decoding(_))
            });
        raster
            || loader
                .vectors
                .lock()
                .keys()
                .any(|(uri, _)| uri.ends_with(wanted))
    }

    /// Shows `markdown` as the app does, for a document in `folder`, until
    /// the images whose addresses end with `wanted` have loaded or failed.
    fn show_markdown(
        ctx: &egui::Context,
        loader: &Loader,
        folder: &Path,
        markdown: &str,
        wanted: &[&str],
    ) {
        let prepared = crate::markdown::prepare(markdown).into_owned();
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            run_pass(ctx, |ui| {
                egui_commonmark::CommonMarkViewer::new()
                    .default_implicit_uri_scheme(folder_uri(folder))
                    .max_image_width(Some(780))
                    .show(ui, &mut cache, &prepared);
            });
            let missing: Vec<_> = wanted
                .iter()
                .filter(|wanted| !settled(loader, wanted))
                .collect();
            if missing.is_empty() && !ctx.has_pending_images() {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "never shown: {missing:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn markdown_images_load_from_every_kind_of_address() {
        use image::ImageFormat;
        let root = scratch("markdown");
        std::fs::create_dir_all(root.join("docs/shots")).unwrap();
        std::fs::create_dir_all(root.join("assets")).unwrap();
        write_image(&root.join("docs/shots/a.png"), ImageFormat::Png);
        write_image(&root.join("docs/shots/my pic.bmp"), ImageFormat::Bmp);
        write_image(&root.join("assets/b.gif"), ImageFormat::Gif);
        write_image(&root.join("assets/c.webp"), ImageFormat::WebP);
        write_image(&root.join("assets/e.jpg"), ImageFormat::Jpeg);
        std::fs::write(root.join("assets/d.svg"), SQUARE).unwrap();

        let (ctx, loader) = headless();
        loader.set_repository(&root, Some("Nyaughh/feather".to_owned()));
        // docs/guide.md
        let guide = "\
![relative](./shots/a.png)
![plain](shots/a.png)
![from the root](/assets/b.gif)
![parent](../assets/c.webp)
![raw](shots/a.png?raw=true)
![escaped space](shots/my%20pic.bmp)
![space](<shots/my pic.bmp>)
![github page](https://github.com/Nyaughh/feather/blob/main/assets/e.jpg)

<img src=\"shots/a.png\" width=\"40\">
<p align=\"center\"><img src=\"../assets/c.webp\" alt=\"logo\"></p>

![vector](../assets/d.svg)
";
        let wanted = [
            "docs/./shots/a.png",
            "docs/shots/a.png",
            "docs//assets/b.gif",
            "docs/../assets/c.webp",
            "docs/shots/a.png?raw=true",
            "docs/shots/my%20pic.bmp",
            "docs/shots/my pic.bmp",
            "blob/main/assets/e.jpg",
            "docs/shots/a.png#feather:w=40",
            "docs/../assets/d.svg",
        ];
        show_markdown(&ctx, &loader, &root.join("docs"), guide, &wanted);

        // Every one was drawn, none is the "Image unavailable" note.
        let failed: Vec<_> = loader
            .rasters
            .lock()
            .iter()
            .filter(|(_, raster)| !matches!(raster, Raster::Ready(_)))
            .map(|(uri, _)| uri.clone())
            .collect();
        assert!(failed.is_empty(), "did not load: {failed:?}");
        assert!(loader.placeholders.lock().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn this_repositorys_readme_shows_its_screenshot() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let readme = std::fs::read_to_string(root.join("README.md")).unwrap();
        let screenshot = readme
            .lines()
            .filter_map(|line| {
                line.strip_prefix("![")?
                    .split_once("](")?
                    .1
                    .strip_suffix(')')
            })
            .find(|path| path.starts_with("site/shots/"))
            .expect("the README should embed a site screenshot");
        let (ctx, loader) = headless();
        loader.set_repository(root, Some("Nyaughh/feather".to_owned()));
        show_markdown(&ctx, &loader, root, &readme, &[screenshot]);
        let rasters = loader.rasters.lock();
        let shot = rasters
            .iter()
            .find(|(uri, _)| uri.ends_with(screenshot))
            .map(|(_, raster)| raster);
        match shot {
            Some(Raster::Ready(image)) => assert!(image.size[0] > 1000, "{:?}", image.size),
            _ => panic!("the README's screenshot did not load"),
        }
    }

    #[test]
    fn the_welcome_logo_loads() {
        let (ctx, loader) = headless();
        let logo = egui::Image::new(egui::include_image!("../assets/brand/icon-48.svg"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let mut size = None;
            run_pass(&ctx, |ui| {
                if let Ok(egui::load::TexturePoll::Ready { texture }) =
                    logo.load_for_size(ui.ctx(), Vec2::splat(44.0))
                {
                    size = Some(texture.size);
                }
            });
            if let Some(size) = size {
                assert!(size.x >= 44.0 && size.y >= 44.0, "{size:?}");
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the logo never loaded"
            );
        }
        assert!(
            loader.placeholders.lock().is_empty(),
            "the logo was the note"
        );
        assert!(!loader.vectors.lock().is_empty());
    }

    #[test]
    fn the_repositorys_own_assets_load() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let (ctx, loader) = headless();
        for rel in [
            "assets/icon.png",
            "assets/icon.ico",
            "assets/brand/og-base.png",
            "site/shots/readme.webp",
        ] {
            let path = root.join(rel);
            let image = load(&ctx, &file_uri(&path));
            assert!(!is_placeholder(&loader, &image), "{rel}");
            // As large as the GPU takes, which headless egui says is 2048.
            let original = image::image_dimensions(&path).unwrap();
            let max_side = ctx.input(|i| i.max_texture_side) as u32;
            let ([w, h], _) = fit([original.0, original.1], None, None, 1.0, max_side);
            assert_eq!(image.size, [w as usize, h as usize], "{rel}");
        }
        for rel in ["assets/brand/icon.svg", "assets/brand/feather-black.svg"] {
            let image = load(&ctx, &file_uri(&root.join(rel)));
            assert!(!is_placeholder(&loader, &image), "{rel}");
        }
    }
}
