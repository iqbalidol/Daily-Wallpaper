#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Wonderful Indonesia Wallpaper — a Bing Wallpaper–style app.
//! Automatically changes the Windows wallpaper on a set schedule.
//! The image source is decided centrally: point the app at a backend URL
//! that serves a JSON feed of images, and it will use those. The galleries
//! bundled in `Gallery\*.json` are embedded at build time and always
//! available as samples.

use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, ColorImage, TextureHandle};

const DEFAULT_WINDOW_SIZE: [f32; 2] = [540.0, 980.0];
const MIN_SIZE: [f32; 2] = [480.0, 640.0];

/// A library entry with this address means "pictures added from this PC".
const LOCAL_SOURCE: &str = "local://images";
/// Pseudo-address of the virtual Favourites gallery: it gathers the marked
/// pictures from every gallery and never downloads anything itself.
const FAV_SOURCE: &str = "fav://images";
/// Virtual gallery that combines every installed and bundled feed in one
/// list. Its pictures are still downloaded lazily when it is selected.
const ALL_SOURCE: &str = "all://images";
const ALL_DISPLAY_NAME: &str = "All Images";
/// Rough size of one not-yet-cached picture, used for the download estimate
/// shown before All Images starts downloading.
const APPROX_IMAGE_BYTES: u64 = 360 * 1024;
/// Installed feed files are addressed with this pseudo-URL prefix: the file
/// named after it lives in `feeds\` next to the exe (or the exe folder for
/// older installs), so `sample://01 Flat Architectural Icon.json` is that file.
const SAMPLE_PREFIX: &str = "sample://";
// Feed lists embedded at build time (`Gallery\*.json`), so every bundled
// gallery is available even when the app runs without the installer.
include!(concat!(env!("OUT_DIR"), "/payload_feeds.rs"));
/// Keep local picture sets small: every one is decoded and kept as a texture.
const MAX_LOCAL_IMAGES: usize = 20;
const MAX_LOCAL_PER_PICK: usize = 10;
const MAX_LOCAL_FILE_BYTES: u64 = 30 * 1024 * 1024;
/// How many favourite pictures the Favourites gallery loads at once.
const MAX_FAVOURITES_SHOWN: usize = 30;

// ---------------------------------------------------------------------------
// Update check
// ---------------------------------------------------------------------------

/// Newest published release, as reported by the GitHub API.
const RELEASES_API: &str =
    "https://api.github.com/repos/iqbalidol/Daily-Wallpaper/releases/latest";
/// Human page opened when the person clicks the update badge.
const RELEASES_PAGE: &str = "https://github.com/iqbalidol/Daily-Wallpaper/releases/latest";

/// A newer release than the running build.
struct UpdateInfo {
    tag: String,
    url: String,
}

/// Parse "v1.2.3", "1.2" or "1.2.3-beta.1" into a comparable tuple.
fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

/// Whether `latest` is a later version than `current` (unparseable = no).
fn version_is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// Check the newest GitHub release on a worker thread. Only a release newer
/// than this build is sent back; errors are ignored (the check is silent).
fn check_for_update(tx: Sender<Option<UpdateInfo>>) {
    std::thread::spawn(move || {
        let info = (|| -> Option<UpdateInfo> {
            let agent = ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(8))
                .build();
            let body: serde_json::Value = agent
                .get(RELEASES_API)
                .set(
                    "User-Agent",
                    concat!("WonderfulIndonesiaWallpaper/", env!("CARGO_PKG_VERSION")),
                )
                .set("Accept", "application/vnd.github+json")
                .call()
                .ok()?
                .into_json()
                .ok()?;
            let tag = body.get("tag_name")?.as_str()?.to_string();
            if !version_is_newer(&tag, env!("CARGO_PKG_VERSION")) {
                return None;
            }
            let url = body
                .get("html_url")
                .and_then(|v| v.as_str())
                .unwrap_or(RELEASES_PAGE)
                .to_string();
            Some(UpdateInfo { tag, url })
        })();
        let _ = tx.send(info);
    });
}

/// Open a URL with the system's default handler.
fn open_url(url: &str) {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let _ = ShellExecuteW(
                None,
                windows::core::w!("open"),
                PCWSTR(wide.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn main() -> eframe::Result<()> {
    // Optional: --screenshot <file.png> draws ~120 frames, saves the window
    // as a PNG and exits. Used by Craft Anything to check the build.
    let args: Vec<String> = std::env::args().collect();
    let mut screenshot_path: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--screenshot" if i + 1 < args.len() => {
                screenshot_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            // Silent launch: start hidden in the tray (used at Windows startup).
            "--tray" => i += 1,
            _ => i += 1,
        }
    }
    let start_hidden = args.iter().any(|a| a == "--tray") && screenshot_path.is_none();

    // Only one copy may run at a time. Starting the app again (shortcut,
    // Start Menu, exe) just brings the running window back to the front.
    if screenshot_path.is_none() && signal_running_instance() {
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(DEFAULT_WINDOW_SIZE)
            .with_min_inner_size(MIN_SIZE)
            .with_icon(load_icon())
            .with_title("Wonderful Indonesia Wallpaper")
            .with_decorations(false)
            .with_visible(!start_hidden),
        ..Default::default()
    };

    eframe::run_native(
        "Wonderful Indonesia Wallpaper",
        options,
        Box::new(move |cc| Ok(Box::new(DailyDesktop::new(cc, screenshot_path.clone(), start_hidden)))),
    )
}

// ---------------------------------------------------------------------------
// Wallpapers
// ---------------------------------------------------------------------------

struct Wallpaper {
    title: String,
    copyright: String,
    /// Small copy for the gallery grid, dropped once uploaded as a texture.
    thumb_image: Option<ColorImage>,
    /// Address this image came from (None for images without one). Used as
    /// the stable key for favourites and for hiding deleted images.
    url: Option<String>,
    /// The downloaded file exactly as received. The full-size picture is
    /// decoded and uploaded only while it is previewed or applied, so holding
    /// a whole gallery costs a thumbnail plus the file bytes per picture.
    source_bytes: Arc<Vec<u8>>,
    orig_w: u32,
    orig_h: u32,
    thumb_texture: Option<TextureHandle>,
    #[allow(dead_code)]
    from_feed: bool,
}

/// The one full-size picture decoded for the preview card. When the selection
/// changes the old texture is retired and the previous pixels are released.
/// Keeping the source `Arc` alive also guarantees its address cannot be reused
/// by a different picture while this preview is cached.
struct PreviewCache {
    index: usize,
    source: Arc<Vec<u8>>,
    texture: TextureHandle,
}

/// One feed image after decoding, ready to become a wallpaper.
/// The buffers are shared (`Arc`) so the worker-to-window hand-off never
/// copies megabytes of pixels or file bytes.
struct FetchedImage {
    url: String,
    title: String,
    copyright: String,
    orig_w: u32,
    orig_h: u32,
    /// Small copy for the gallery grid, made while the picture is decoded.
    thumb: Arc<image::RgbaImage>,
    /// The downloaded file exactly as received; this is what the disk cache
    /// stores (writing it is instant, no slow re-encoding needed).
    source_bytes: Arc<Vec<u8>>,
}

/// What the disk cache needs for one downloaded image. It deliberately holds
/// no pixel buffer: the cache stores the original downloaded file, so the
/// decoded image can be turned into a wallpaper and dropped right away.
struct CachedItem {
    url: String,
    title: String,
    copyright: String,
    orig_w: u32,
    orig_h: u32,
    source_bytes: Arc<Vec<u8>>,
}

impl FetchedImage {
    fn into_wallpaper(self) -> Wallpaper {
        let (tw, th) = (self.thumb.width() as usize, self.thumb.height() as usize);
        let thumb = ColorImage::from_rgba_unmultiplied([tw, th], self.thumb.as_raw());
        Wallpaper {
            title: self.title,
            copyright: self.copyright,
            thumb_image: Some(thumb),
            url: Some(self.url),
            source_bytes: self.source_bytes,
            orig_w: self.orig_w,
            orig_h: self.orig_h,
            thumb_texture: None,
            from_feed: true,
        }
    }
}

impl Wallpaper {
    /// Small texture for the gallery grid (the full picture is decoded and
    /// uploaded only while it is previewed or applied).
    fn thumb_texture(&mut self, ctx: &egui::Context, idx: usize) -> TextureHandle {
        if self.thumb_texture.is_none() {
            let image = self.thumb_image.take().expect("wallpaper thumbnail");
            self.thumb_texture = Some(ctx.load_texture(
                format!("thumb_{idx}"),
                image,
                egui::TextureOptions::LINEAR,
            ));
        }
        self.thumb_texture.as_ref().unwrap().clone()
    }
}

/// App icon, from the bundled logo picture.
fn load_icon() -> egui::IconData {
    static PNG: &[u8] = include_bytes!("../assets/logo.png");
    let img = image::load_from_memory(PNG)
        .expect("bundled logo")
        .resize_exact(48, 48, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    egui::IconData {
        rgba: img.into_raw(),
        width: 48,
        height: 48,
    }
}

// ---------------------------------------------------------------------------
// Central image source (backend feed)
// ---------------------------------------------------------------------------

enum NetMsg {
    /// One freshly downloaded image.
    Entry {
        item: FetchedImage,
        done: usize,
        total: usize,
    },
    /// One image read from the disk cache, shown while the feed re-checks.
    CachedEntry {
        wallpaper: Wallpaper,
        index: usize,
        total: usize,
    },
    /// Progress of the active load (pictures handled so far / total).
    Progress { done: usize, total: usize },
    /// The picture addresses the feed currently lists, sent before the
    /// pictures so the app can drop saved ones that disappeared.
    FeedEntries(Vec<String>),
    FeedFinished,
    Error(String),
}

/// One feed entry (address + display data).
#[derive(Clone)]
struct FeedEntry {
    url: String,
    title: String,
    copyright: String,
}

/// Parse the feed JSON into entries: either
///   ["https://host/img1.jpg", ...]
/// or
///   [{"url": "https://host/img1.jpg", "title": "Nice place", "copyright": "A. Photographer"}, ...]
/// ("credit" and "author" also work for the copyright line.)
fn parse_feed_entries(body: &serde_json::Value) -> Result<Vec<FeedEntry>, String> {
    let items = match body {
        serde_json::Value::Array(items) => items,
        _ => return Err("Feed must be a JSON array".to_string()),
    };
    let entries: Vec<FeedEntry> = items
        .iter()
        .filter_map(|it| match it {
            serde_json::Value::String(s) => {
                let title = s.rsplit('/').next().unwrap_or("From feed").to_string();
                Some(FeedEntry {
                    url: s.clone(),
                    title,
                    copyright: String::new(),
                })
            }
            serde_json::Value::Object(map) => {
                let url = map.get("url")?.as_str()?.to_string();
                let title = map
                    .get("title")
                    .and_then(|t| t.as_str())
                    .unwrap_or("From feed")
                    .to_string();
                let copyright = ["copyright", "credit", "author"]
                    .iter()
                    .find_map(|k| map.get(*k).and_then(|c| c.as_str()))
                    .unwrap_or("")
                    .to_string();
                Some(FeedEntry {
                    url,
                    title,
                    copyright,
                })
            }
            _ => None,
        })
        .collect();
    if entries.is_empty() {
        return Err("Feed contained no image URLs".to_string());
    }
    Ok(entries)
}

/// Decode already-read image bytes (feed download or a local file).
/// Longest side of the gallery thumbnails. Small textures upload fast and
/// keep VRAM low; the full picture is decoded only for the preview.
const THUMB_MAX: u32 = 480;

fn decode_image(
    url: String,
    title: String,
    copyright: String,
    bytes: Vec<u8>,
) -> Result<FetchedImage, String> {
    let dyn_img = image::load_from_memory(&bytes).map_err(|e| format!("Bad image: {e}"))?;
    let orig_w = dyn_img.width();
    let orig_h = dyn_img.height();
    // Small copy for the gallery grid. `thumbnail` does not keep the aspect
    // ratio (it fills the requested size exactly), so ask for proportional
    // dimensions ourselves. The full-size pixels are dropped right away: only
    // the original file bytes and the thumbnail are kept, and the full
    // picture is decoded again when it is previewed or applied.
    let scale = (THUMB_MAX as f32 / orig_w as f32)
        .min(THUMB_MAX as f32 / orig_h as f32);
    let tw = ((orig_w as f32 * scale).round() as u32).max(1);
    let th = ((orig_h as f32 * scale).round() as u32).max(1);
    let thumb = dyn_img.thumbnail(tw, th).to_rgba8();
    drop(dyn_img);
    let source_bytes = Arc::new(bytes);
    Ok(FetchedImage {
        url,
        title,
        copyright,
        orig_w,
        orig_h,
        thumb: Arc::new(thumb),
        source_bytes,
    })
}

/// Decode the full-size picture from its original file bytes, capped to the
/// 2560x1440 display size. Called only for the picture being previewed.
fn decode_full_image(bytes: &[u8]) -> Result<ColorImage, String> {
    let dyn_img = image::load_from_memory(bytes).map_err(|e| format!("Bad image: {e}"))?;
    let img = if dyn_img.width() > 2560 || dyn_img.height() > 1440 {
        dyn_img.thumbnail(2560, 1440)
    } else {
        dyn_img
    };
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    Ok(ColorImage::from_rgba_unmultiplied([w, h], rgba.as_raw()))
}

/// Download + decode one image (called on a worker thread).
fn download_image(entry: &FeedEntry) -> Result<FetchedImage, String> {
    let resp = ureq::get(&entry.url)
        .timeout(Duration::from_secs(30))
        .call()
        .map_err(|e| format!("Image download failed: {e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(24 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Image read failed: {e}"))?;
    decode_image(
        entry.url.clone(),
        entry.title.clone(),
        entry.copyright.clone(),
        bytes,
    )
}

/// Read one picture chosen from this PC (called on a worker thread).
fn load_local_image(path: &str) -> Result<FetchedImage, String> {
    let p = std::path::Path::new(path);
    let bytes = std::fs::read(p).map_err(|e| format!("Could not read: {e}"))?;
    let title = p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "My picture".to_string());
    decode_image(
        path.to_string(),
        title,
        "Added by you".to_string(),
        bytes,
    )
}

/// Folder of installed feed files, next to the exe.
fn feeds_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .map(|d| d.join("feeds"))
}

/// Installed feed files (`feeds\*.json`) plus the galleries embedded at
/// build time, as library entries. The files only carry the list of picture
/// URLs: the pictures themselves are downloaded when a gallery is selected.
fn installed_feeds() -> Vec<FeedSource> {
    let mut out = Vec::new();
    if let Some(dir) = feeds_dir() {
        let mut files: Vec<String> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().is_file())
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().to_string();
                        if name.to_ascii_lowercase().ends_with(".json") {
                            Some(name)
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        for file in files {
            out.push(FeedSource {
                name: feed_display_name(&file),
                url: format!("{SAMPLE_PREFIX}{file}"),
            });
        }
    }
    // Every bundled gallery is always available, even without the folder,
    // so the app still has pictures when run straight from target\debug.
    for (name, _bytes) in PAYLOAD_FEEDS.iter().copied() {
        let url = format!("{SAMPLE_PREFIX}{name}");
        if !out.iter().any(|f| f.url == url) {
            out.push(FeedSource {
                name: feed_display_name(name),
                url,
            });
        }
    }
    // The "01 ..." file prefix orders the list on purpose: the first entry
    // is the default gallery, so keep the whole list sorted by address.
    out.sort_by(|a, b| a.url.cmp(&b.url));
    out
}

/// Drop a leading ordering prefix: "01 Flat Architectural Icon" ->
/// "Flat Architectural Icon" (but "1920s-gallery" stays untouched).
fn strip_order_prefix(s: &str) -> &str {
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits == 0 || digits == s.len() {
        return s;
    }
    let rest = &s[digits..];
    if rest.starts_with([' ', '-', '_']) {
        rest.trim_start_matches([' ', '-', '_'])
    } else {
        s
    }
}

/// "yogya.json" -> "Yogya", "raja-ampat.json" -> "Raja Ampat".
fn feed_display_name(file: &str) -> String {
    let stem = if file.to_ascii_lowercase().ends_with(".json") {
        &file[..file.len() - 5]
    } else {
        file
    };
    strip_order_prefix(stem).split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse an installed feed file: `feeds\<name>`, the old `<name>` next to the
/// exe, or any bundled gallery embedded at build time. Editable without
/// rebuilding when the file exists.
fn load_sample_feed(name: &str) -> Result<Vec<FeedEntry>, String> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let raw = exe_dir
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join("feeds").join(name)).ok())
        .or_else(|| {
            exe_dir
                .as_ref()
                .and_then(|d| std::fs::read_to_string(d.join(name)).ok())
        })
        .or_else(|| {
            PAYLOAD_FEEDS
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string())
        })
        .ok_or_else(|| format!("Feed file {name} was not found."))?;
    let body: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("Feed is not valid JSON: {e}"))?;
    parse_feed_entries(&body)
}

/// Every installed/bundled gallery combined in dropdown order, with duplicate
/// picture addresses removed. Used by the virtual "All Images" gallery: only
/// the JSON lists are read here; pictures are still downloaded lazily when
/// the gallery is shown.
fn all_gallery_entries() -> Result<Vec<FeedEntry>, String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for src in installed_feeds() {
        let Some(name) = src.url.strip_prefix(SAMPLE_PREFIX) else {
            continue;
        };
        for entry in load_sample_feed(name)? {
            if seen.insert(entry.url.clone()) {
                out.push(entry);
            }
        }
    }
    if out.is_empty() {
        return Err("No galleries found.".to_string());
    }
    Ok(out)
}

/// What the All Images confirmation needs to know before switching.
struct AllImagesSummary {
    total: usize,
    missing: usize,
    approx_bytes: u64,
}

/// Count the combined feed's pictures and how many are not cached yet, and
/// estimate the total size (cached files count by their real size, missing
/// ones use the average picture size).
fn all_images_summary() -> Result<AllImagesSummary, String> {
    let entries = all_gallery_entries()?;
    let cached = global_cache_map();
    let total = entries.len();
    let mut missing = 0usize;
    let mut approx_bytes = 0u64;
    for entry in &entries {
        match cached.get(&entry.url) {
            Some(c) => {
                let len = std::fs::metadata(cache_dir().join(&c.file))
                    .map(|m| m.len())
                    .unwrap_or(APPROX_IMAGE_BYTES);
                approx_bytes = approx_bytes.saturating_add(len);
            }
            None => {
                missing += 1;
                approx_bytes = approx_bytes.saturating_add(APPROX_IMAGE_BYTES);
            }
        }
    }
    Ok(AllImagesSummary {
        total,
        missing,
        approx_bytes,
    })
}

/// Shown when All Images still has pictures to download.
struct AllImagesPrompt {
    total: usize,
    missing: usize,
    approx_bytes: u64,
}

/// Keep the virtual All Images entry at the end of the dropdown.
fn ensure_all_feed_last(library: &mut Vec<FeedSource>) {
    library.retain(|f| f.url != ALL_SOURCE);
    library.push(FeedSource {
        name: ALL_DISPLAY_NAME.to_string(),
        url: ALL_SOURCE.to_string(),
    });
}

/// How long the worker rests between two pictures. Downloads run one at a
/// time with a small pause so images trickle into the window gradually
/// instead of all at once: the interface stays responsive and the CPU is
/// never hammered while a feed loads for the first time.
const FETCH_PAUSE_MS: u64 = 150;

/// Load a feed on a worker thread. When `show_cached` is set, the pictures
/// already saved on disk are sent first (one message each) so they appear
/// right away; then the feed is re-checked and its pictures are downloaded
/// one at a time (lazy loading), followed by `FeedFinished`.
fn fetch_feed(url: String, show_cached: bool, cancel: Arc<AtomicBool>, tx: Sender<NetMsg>) {
    std::thread::spawn(move || {
        let entries = (|| -> Result<Vec<FeedEntry>, String> {
            if url == ALL_SOURCE {
                return all_gallery_entries();
            }
            if let Some(name) = url.strip_prefix(SAMPLE_PREFIX) {
                return load_sample_feed(name);
            }
            let body: serde_json::Value = ureq::get(&url)
                .timeout(Duration::from_secs(20))
                .call()
                .map_err(|e| format!("Request failed: {e}"))?
                .into_json()
                .map_err(|e| format!("Feed is not valid JSON: {e}"))?;
            parse_feed_entries(&body)
        })();

        let entries = match entries {
            Ok(e) => e,
            Err(e) => {
                if !cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(NetMsg::Error(e));
                }
                return;
            }
        };

        // Tell the app what the feed lists right now: saved pictures that
        // disappeared from it are dropped, and the cache is pruned to match.
        let feed_urls: Vec<String> = entries.iter().map(|e| e.url.clone()).collect();
        if tx.send(NetMsg::FeedEntries(feed_urls.clone())).is_err() {
            return;
        }
        let total = entries.len();
        if tx.send(NetMsg::Progress { done: 0, total }).is_err() {
            return;
        }

        // Galleries share their cache. `show_cached` streams the saved pictures
        // right away; All Images always shows and reuses cached files so it
        // never downloads a picture an individual gallery already saved.
        let show_cached = show_cached || url == ALL_SOURCE;
        let reuse_cache = show_cached;
        let cached_all = if reuse_cache {
            global_cache_map()
        } else {
            std::collections::HashMap::new()
        };
        let mut cached_for_stream: Vec<CacheIndexEntry> = Vec::new();
        let mut cached_urls: std::collections::HashSet<String> = std::collections::HashSet::new();
        if reuse_cache {
            for e in &entries {
                if let Some(c) = cached_all.get(&e.url) {
                    cached_urls.insert(e.url.clone());
                    if show_cached {
                        cached_for_stream.push(c.clone());
                    }
                }
            }
        }
        let cached_count = cached_for_stream.len();
        if show_cached
            && !cached_for_stream.is_empty()
            && !stream_cached_wallpapers(cached_for_stream, total, &cancel, &tx)
        {
            return;
        }
        if cancel.load(Ordering::Relaxed) {
            return;
        }

        let mut processed = cached_count;
        for (idx, entry) in entries.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if cached_urls.contains(&entry.url) {
                // Already shown from the cache (or skipped on an All Images
                // re-check): nothing to download.
                if !show_cached {
                    processed += 1;
                    if tx
                        .send(NetMsg::Progress {
                            done: processed.min(total),
                            total,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                continue;
            }
            let done = idx + 1;
            match download_image(entry) {
                Ok(item) => {
                    if tx.send(NetMsg::Entry { item, done, total }).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    let _ = tx.send(NetMsg::Error(e));
                }
            }
            processed += 1;
            if tx
                .send(NetMsg::Progress {
                    done: processed.min(total),
                    total,
                })
                .is_err()
            {
                return;
            }
            if idx + 1 < total {
                std::thread::sleep(Duration::from_millis(FETCH_PAUSE_MS));
            }
        }
        if !cancel.load(Ordering::Relaxed) {
            let _ = tx.send(NetMsg::FeedFinished);
        }
    });
}

/// Load a feed URL in the background and count its pictures, so the
/// Add-a-feed dialog can say "Feed found · N pictures" before adding.
fn check_feed_url(url: String, tx: Sender<Result<usize, String>>) {
    std::thread::spawn(move || {
        let result = (|| -> Result<usize, String> {
            if let Some(name) = url.strip_prefix(SAMPLE_PREFIX) {
                return load_sample_feed(name).map(|entries| entries.len());
            }
            let body: serde_json::Value = ureq::get(&url)
                .timeout(Duration::from_secs(20))
                .call()
                .map_err(|e| format!("Request failed: {e}"))?
                .into_json()
                .map_err(|e| format!("Not valid JSON: {e}"))?;
            parse_feed_entries(&body).map(|entries| entries.len())
        })();
        let _ = tx.send(result);
    });
}

/// Read + decode pictures the person added from this PC, one at a time on a
/// worker thread so the window never blocks on a big photo.
fn fetch_local_images(paths: Vec<String>, cancel: Arc<AtomicBool>, tx: Sender<NetMsg>) {
    std::thread::spawn(move || {
        let total = paths.len();
        let _ = tx.send(NetMsg::Progress { done: 0, total });
        for (idx, path) in paths.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let done = idx + 1;
            match load_local_image(path) {
                Ok(item) => {
                    if tx.send(NetMsg::Entry { item, done, total }).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    let _ = tx.send(NetMsg::Error(format!("{}: {e}", path)));
                }
            }
            if tx.send(NetMsg::Progress { done, total }).is_err() {
                return;
            }
            if idx + 1 < total {
                std::thread::sleep(Duration::from_millis(FETCH_PAUSE_MS));
            }
        }
        if !cancel.load(Ordering::Relaxed) {
            let _ = tx.send(NetMsg::FeedFinished);
        }
    });
}

/// A favourite picture resolved to something the app can show.
enum FavouriteSource {
    /// A picture added from this PC (absolute path).
    Local(String),
    /// An entry of one of the feeds' disk caches.
    Cached(CacheIndexEntry),
    /// Not saved on this machine yet: downloaded and cached under
    /// `fav://images` so it is instant next time.
    Remote(String),
}

/// Title for a favourite that was never saved: the file name of its URL.
fn favourite_title(url: &str) -> String {
    let name = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or(url);
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    stem.replace("%20", " ")
}

/// Load the favourite pictures and stream them to the app: saved ones come
/// from the disk cache or local files, the rest are downloaded once and
/// cached under `fav://images`.
fn fetch_favourite_images(
    favourites: Vec<String>,
    local_images: Vec<String>,
    cancel: Arc<AtomicBool>,
    tx: Sender<NetMsg>,
) {
    std::thread::spawn(move || {
        let all_favourites = favourites.clone();
        // Every feed's cache index, keyed by picture URL.
        let cached = global_cache_map();

        // Resolve in the saved order.
        let mut sources: Vec<FavouriteSource> = Vec::new();
        for url in favourites {
            if sources.len() >= MAX_FAVOURITES_SHOWN {
                break;
            }
            if local_images.iter().any(|p| p == &url) && std::path::Path::new(&url).is_file() {
                sources.push(FavouriteSource::Local(url));
            } else if let Some(entry) = cached.get(&url) {
                if cache_dir().join(&entry.file).is_file() {
                    sources.push(FavouriteSource::Cached(entry.clone()));
                }
            } else {
                sources.push(FavouriteSource::Remote(url));
            }
        }

        let total = sources.len();
        let _ = tx.send(NetMsg::Progress { done: 0, total });
        let mut saved: Vec<CachedItem> = Vec::new();
        let mut failures = 0;
        for (index, source) in sources.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let item = match source {
                FavouriteSource::Local(path) => load_local_image(&path).ok(),
                FavouriteSource::Cached(e) => std::fs::read(cache_dir().join(&e.file))
                    .ok()
                    .and_then(|bytes| decode_image(e.url, e.title, e.copyright, bytes).ok()),
                FavouriteSource::Remote(url) => {
                    let entry = FeedEntry {
                        title: favourite_title(&url),
                        url,
                        copyright: String::new(),
                    };
                    match download_image(&entry) {
                        Ok(item) => {
                            failures = 0;
                            saved.push(CachedItem {
                                url: item.url.clone(),
                                title: item.title.clone(),
                                copyright: item.copyright.clone(),
                                orig_w: item.orig_w,
                                orig_h: item.orig_h,
                                source_bytes: Arc::clone(&item.source_bytes),
                            });
                            Some(item)
                        }
                        Err(_) => {
                            failures += 1;
                            None
                        }
                    }
                }
            };
            if let Some(item) = item {
                if tx
                    .send(NetMsg::CachedEntry {
                        wallpaper: item.into_wallpaper(),
                        index,
                        total,
                    })
                    .is_err()
                {
                    return;
                }
            }
            if tx
                .send(NetMsg::Progress {
                    done: index + 1,
                    total,
                })
                .is_err()
            {
                return;
            }
            // Give up early when the network is clearly unreachable.
            if failures >= 3 {
                break;
            }
            if index + 1 < total {
                std::thread::sleep(Duration::from_millis(FETCH_PAUSE_MS));
            }
        }
        if !cancel.load(Ordering::Relaxed) && !saved.is_empty() {
            write_cache(FAV_SOURCE, &saved, &all_favourites);
        }
        let _ = tx.send(NetMsg::FeedFinished);
    });
}

// ---------------------------------------------------------------------------
// Setting the Windows wallpaper
// ---------------------------------------------------------------------------

fn wallpaper_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir());
    let dir = base.join("DailyDesktop");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

// ---------------------------------------------------------------------------
// Image cache (keep downloads on disk; re-use when the feed is unchanged)
// ---------------------------------------------------------------------------

fn cache_dir() -> PathBuf {
    let dir = wallpaper_dir().join("cache");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn url_hash(s: &str) -> u64 {
    // FNV-1a
    let mut h = 0xcbf29ce484222325u64;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn cache_key(url: &str) -> String {
    format!("{:016x}", url_hash(url))
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct CacheIndex {
    entries: Vec<CacheIndexEntry>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
struct CacheIndexEntry {
    url: String,
    title: String,
    copyright: String,
    /// "shown.png" or "orig.<ext>" inside the cache folder.
    file: String,
    orig_w: u32,
    orig_h: u32,
}

fn cache_index_path(feed_url: &str) -> PathBuf {
    cache_dir().join(format!("index_{}.json", cache_key(feed_url)))
}

fn load_cache_index(feed_url: &str) -> Vec<CacheIndexEntry> {
    std::fs::read_to_string(cache_index_path(feed_url))
        .ok()
        .and_then(|t| serde_json::from_str::<CacheIndex>(&t).ok())
        .map(|i| i.entries)
        .unwrap_or_default()
}

/// Every cached picture from every feed index, keyed by its picture URL, with
/// the file checked on disk. Galleries share these files, so a picture cached
/// by one gallery is reused by All Images (and by the other galleries) instead
/// of being downloaded again.
fn global_cache_map() -> std::collections::HashMap<String, CacheIndexEntry> {
    let mut cached = std::collections::HashMap::new();
    let dir = cache_dir();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for f in rd.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if !(name.starts_with("index_") && name.ends_with(".json")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(f.path()) else {
                continue;
            };
            let Ok(idx) = serde_json::from_str::<CacheIndex>(&text) else {
                continue;
            };
            for entry in idx.entries {
                if dir.join(&entry.file).is_file() {
                    cached.entry(entry.url.clone()).or_insert(entry);
                }
            }
        }
    }
    cached
}

/// Save the images for a feed: the downloaded file itself per image (no
/// re-encoding — that was slow enough to freeze the window) plus an
/// index_<hash>.json. Only image files not referenced by any feed index are
/// removed, so caching one source never wipes another source's cache.
fn write_cache(feed_url: &str, items: &[CachedItem], feed_urls: &[String]) {
    let mut index = CacheIndex::default();
    // Keep the saved copies of pictures that are still listed and were not
    // downloaded again this time.
    for entry in load_cache_index(feed_url) {
        let still_listed = feed_urls.iter().any(|u| u == &entry.url);
        let redownloaded = items.iter().any(|c| c.url == entry.url);
        if still_listed && !redownloaded && cache_dir().join(&entry.file).is_file() {
            index.entries.push(entry);
        }
    }
    for item in items {
        let key = cache_key(&item.url);
        let file = format!("orig_{key}.{}", extension_of(&item.source_bytes));
        let path = cache_dir().join(&file);
        if std::fs::write(&path, item.source_bytes.as_slice()).is_ok() {
            index.entries.push(CacheIndexEntry {
                url: item.url.clone(),
                title: item.title.clone(),
                copyright: item.copyright.clone(),
                file,
                orig_w: item.orig_w,
                orig_h: item.orig_h,
            });
        }
    }
    let _ = std::fs::write(
        cache_index_path(feed_url),
        serde_json::to_string_pretty(&index).unwrap_or_default(),
    );
    cleanup_orphan_cache_files();
}

/// Remove the cached index for one feed and prune any unreferenced image files.
#[allow(dead_code)]
fn remove_feed_cache(feed_url: &str) {
    let _ = std::fs::remove_file(cache_index_path(feed_url));
    cleanup_orphan_cache_files();
}

/// Forget one picture in the shared cache (used when the person deletes it
/// from any gallery): drop matching entries from every feed index, then prune
/// files that are no longer referenced.
fn remove_cached_url(_feed_url: &str, url: &str) {
    let dir = cache_dir();
    let mut touched = false;
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for f in rd.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if !(name.starts_with("index_") && name.ends_with(".json")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(f.path()) else {
                continue;
            };
            let Ok(mut index) = serde_json::from_str::<CacheIndex>(&text) else {
                continue;
            };
            let before = index.entries.len();
            index.entries.retain(|e| e.url != url);
            if index.entries.len() != before {
                let _ = std::fs::write(
                    f.path(),
                    serde_json::to_string_pretty(&index).unwrap_or_default(),
                );
                touched = true;
            }
        }
    }
    if touched {
        cleanup_orphan_cache_files();
    }
}

/// Delete cached image files that are no longer referenced by any `index_*.json`.
fn cleanup_orphan_cache_files() {
    let dir = cache_dir();
    let mut referenced = std::collections::HashSet::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for f in rd.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if name.starts_with("index_") && name.ends_with(".json") {
                if let Ok(text) = std::fs::read_to_string(f.path()) {
                    if let Ok(idx) = serde_json::from_str::<CacheIndex>(&text) {
                        for entry in idx.entries {
                            referenced.insert(entry.file);
                        }
                    }
                }
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for f in rd.flatten() {
            let name = f.file_name().to_string_lossy().to_string();
            if !name.starts_with("index_") && !referenced.contains(&name) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}

/// Decode a feed's cached images straight from disk (no network) and send
/// each one to the app the moment it is ready. Called on a worker thread:
/// decoding the saved files takes long enough that doing it on the UI thread
/// made the window stutter. Returns false if the job was cancelled or the
/// app stopped listening.
fn stream_cached_wallpapers(
    entries: Vec<CacheIndexEntry>,
    feed_total: usize,
    cancel: &AtomicBool,
    tx: &Sender<NetMsg>,
) -> bool {
    let cached_total = entries.len();
    for (index, e) in entries.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let path = cache_dir().join(&e.file);
        if let Ok(bytes) = std::fs::read(&path) {
            // Cache files hold the original downloaded bytes; decode them the
            // same way as a fresh download (old "shown_*.png" entries still work).
            if let Ok(item) = decode_image(e.url.clone(), e.title.clone(), e.copyright.clone(), bytes) {
                if tx
                    .send(NetMsg::CachedEntry {
                        wallpaper: item.into_wallpaper(),
                        index,
                        total: cached_total,
                    })
                    .is_err()
                {
                    return false;
                }
            }
        }
        if tx
            .send(NetMsg::Progress {
                done: index + 1,
                total: feed_total,
            })
            .is_err()
        {
            return false;
        }
    }
    true
}

fn extension_of(bytes: &[u8]) -> &'static str {
    if bytes.len() > 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        "jpg"
    } else if bytes.len() > 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        "png"
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else if bytes.len() > 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        "gif"
    } else if bytes.len() > 2 && &bytes[0..2] == b"BM" {
        "bmp"
    } else {
        "png"
    }
}

/// One monitor as reported by the Windows desktop-wallpaper interface.
#[derive(Clone)]
struct MonitorInfo {
    /// Stable device path used by `IDesktopWallpaper`.
    device: String,
    /// Friendly label for the dropdown ("Display 1 · 1920×1080").
    label: String,
}

fn wide_string(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The Windows per-monitor wallpaper interface (Windows 8+).
#[cfg(windows)]
fn desktop_wallpaper() -> Option<windows::Win32::UI::Shell::IDesktopWallpaper> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL).ok()
    }
}

/// Every monitor Windows knows about, for the Display dropdown.
#[cfg(windows)]
fn list_monitors() -> Vec<MonitorInfo> {
    use windows::core::PWSTR;
    let mut out = Vec::new();
    if let Some(dw) = desktop_wallpaper() {
        unsafe {
            let count = dw.GetMonitorDevicePathCount().unwrap_or(0);
            for i in 0..count {
                if let Ok(path) = dw.GetMonitorDevicePathAt(i) {
                    let device = path.to_string().unwrap_or_default();
                    if device.is_empty() {
                        continue;
                    }
                    let device_w = wide_string(&device);
                    let size = dw
                        .GetMonitorRECT(PWSTR(device_w.as_ptr() as *mut u16))
                        .map(|r| (r.right - r.left, r.bottom - r.top))
                        .unwrap_or((0, 0));
                    let label = if size.0 > 0 && size.1 > 0 {
                        format!("Display {} · {}×{}", i + 1, size.0, size.1)
                    } else {
                        format!("Display {}", i + 1)
                    };
                    out.push(MonitorInfo { device, label });
                }
            }
        }
    }
    out
}

#[cfg(not(windows))]
fn list_monitors() -> Vec<MonitorInfo> {
    Vec::new()
}

/// Put a picture on one monitor only, leaving the others alone.
#[cfg(windows)]
fn set_monitor_wallpaper(
    device: &str,
    path: &std::path::Path,
    fit: WallpaperFit,
) -> Result<(), String> {
    use windows::core::PWSTR;
    let dw = desktop_wallpaper()
        .ok_or_else(|| "The Windows wallpaper interface is not available.".to_string())?;
    let device_w = wide_string(device);
    let path_w = wide_string(&path.to_string_lossy());
    unsafe {
        dw.SetPosition(fit.desktop_position())
            .map_err(|e| format!("Could not set the wallpaper style: {e}"))?;
        dw.SetWallpaper(
            PWSTR(device_w.as_ptr() as *mut u16),
            PWSTR(path_w.as_ptr() as *mut u16),
        )
        .map_err(|e| format!("Windows refused the wallpaper: {e}"))?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn set_monitor_wallpaper(
    _device: &str,
    _path: &std::path::Path,
    _fit: WallpaperFit,
) -> Result<(), String> {
    Err("Per-monitor wallpapers only work on Windows.".to_string())
}

/// Point Windows at the photo. When the source file is already within the cap
/// and Windows can use it (JPEG/PNG/BMP), the original bytes are applied
/// untouched (exact colour); otherwise the file is decoded, shrunk to the cap
/// and written as a high-quality JPEG (fast to encode, unlike a 2560x1440 PNG
/// which took seconds and froze the window while it saved).
/// With `monitor`, only that screen changes; otherwise all displays do.
/// On other platforms this only reports what it would do.
fn apply_wallpaper(
    w: &Wallpaper,
    fit: WallpaperFit,
    monitor: Option<&MonitorInfo>,
) -> Result<String, String> {
    let windows_ok = matches!(extension_of(w.source_bytes.as_slice()), "jpg" | "png" | "bmp");
    let needs_shrink = w.orig_w > 2560 || w.orig_h > 1440 || !windows_ok;
    let path = if !needs_shrink {
        let p = wallpaper_dir().join(format!(
            "current.{}",
            extension_of(w.source_bytes.as_slice())
        ));
        std::fs::write(&p, w.source_bytes.as_slice())
            .map_err(|e| format!("Could not save wallpaper file: {e}"))?;
        p
    } else {
        let p = wallpaper_dir().join("current.jpg");
        let dyn_img = image::load_from_memory(w.source_bytes.as_slice())
            .map_err(|e| format!("Bad image: {e}"))?;
        let img = if w.orig_w > 2560 || w.orig_h > 1440 {
            dyn_img.thumbnail(2560, 1440)
        } else {
            dyn_img
        };
        let rgb = img.to_rgb8();
        let (cw, ch) = (rgb.width(), rgb.height());
        let file = std::fs::File::create(&p)
            .map_err(|e| format!("Could not save wallpaper file: {e}"))?;
        let mut writer = std::io::BufWriter::new(file);
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 92);
        encoder
            .encode(rgb.as_raw(), cw, ch, image::ExtendedColorType::Rgb8)
            .map_err(|e| format!("Could not save wallpaper file: {e}"))?;
        p
    };

    // A single monitor goes through the per-monitor interface so the other
    // screens keep their own pictures.
    if let Some(m) = monitor {
        set_monitor_wallpaper(&m.device, &path, fit)?;
        return Ok(format!(
            "Wallpaper set to “{}” on {}.",
            w.title, m.label
        ));
    }

    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
        };

        // Fit style chosen in the app (fill by default), tiling only for Tile.
        let (style, tile) = fit.registry();
        if let Ok(key) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey_with_flags("Control Panel\\Desktop", winreg::enums::KEY_WRITE)
        {
            let _ = key.set_value("WallpaperStyle", &style.to_string());
            let _ = key.set_value("TileWallpaper", &tile.to_string());
        }

        let wide = HSTRING::from(path.to_string_lossy().to_string());
        unsafe {
            SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                Some(wide.as_ptr() as *mut _),
                SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
            )
        }
        .map_err(|e| format!("Windows refused the wallpaper: {e}"))?;
        Ok(format!("Wallpaper set to “{}”.", w.title))
    }

    #[cfg(not(windows))]
    {
        Ok(format!(
            "Saved “{}” to {} (wallpaper setting only works on Windows).",
            w.title,
            path.display()
        ))
    }
}

// ---------------------------------------------------------------------------
// Settings (remembered between runs)
// ---------------------------------------------------------------------------

fn settings_path() -> PathBuf {
    wallpaper_dir().join("settings.json")
}

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
struct FeedSource {
    name: String,
    url: String,
}

/// How the wallpaper is fitted on the desktop (the Windows "Fit" setting).
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
enum WallpaperFit {
    #[default]
    Fill,
    Fit,
    Stretch,
    Center,
    Tile,
}

impl WallpaperFit {
    const ALL: [Self; 5] = [Self::Fill, Self::Fit, Self::Stretch, Self::Center, Self::Tile];

    fn label(self) -> &'static str {
        match self {
            Self::Fill => "Fill screen",
            Self::Fit => "Fit to screen",
            Self::Stretch => "Stretch",
            Self::Center => "Center",
            Self::Tile => "Tile",
        }
    }

    /// (WallpaperStyle, TileWallpaper) values Windows reads from the registry.
    fn registry(self) -> (&'static str, &'static str) {
        match self {
            Self::Fill => ("10", "0"),
            Self::Fit => ("6", "0"),
            Self::Stretch => ("2", "0"),
            Self::Center => ("0", "0"),
            Self::Tile => ("1", "1"),
        }
    }

    /// The same styles as the Windows desktop-wallpaper interface sees them.
    #[cfg(windows)]
    fn desktop_position(self) -> windows::Win32::UI::Shell::DESKTOP_WALLPAPER_POSITION {
        use windows::Win32::UI::Shell::{
            DESKTOP_WALLPAPER_POSITION, DWPOS_CENTER, DWPOS_FILL, DWPOS_FIT, DWPOS_STRETCH,
            DWPOS_TILE,
        };
        let pos: DESKTOP_WALLPAPER_POSITION = match self {
            Self::Fill => DWPOS_FILL,
            Self::Fit => DWPOS_FIT,
            Self::Stretch => DWPOS_STRETCH,
            Self::Center => DWPOS_CENTER,
            Self::Tile => DWPOS_TILE,
        };
        pos
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq, Default)]
enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::System => "Follow system",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    fn as_egui(self) -> egui::ThemePreference {
        match self {
            Self::System => egui::ThemePreference::System,
            Self::Light => egui::ThemePreference::Light,
            Self::Dark => egui::ThemePreference::Dark,
        }
    }
}

fn draw_theme_icon(ui: &egui::Ui, mode: ThemeMode, rect: egui::Rect, color: Color32, bg: Color32) {
    let p = ui.painter();
    let c = rect.center();
    match mode {
        ThemeMode::System => {
            let screen = egui::Rect::from_center_size(c + egui::vec2(0.0, -1.5), egui::vec2(13.0, 9.0));
            p.rect_stroke(screen, 2.0, egui::Stroke::new(1.5_f32, color));
            p.line_segment(
                [egui::pos2(c.x, c.y + 3.0), egui::pos2(c.x, c.y + 5.5)],
                egui::Stroke::new(1.5_f32, color),
            );
            p.line_segment(
                [egui::pos2(c.x - 3.8, c.y + 5.5), egui::pos2(c.x + 3.8, c.y + 5.5)],
                egui::Stroke::new(1.5_f32, color),
            );
        }
        ThemeMode::Light => {
            p.circle_filled(c, 3.2, color);
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                let dir = egui::vec2(a.cos(), a.sin());
                p.line_segment(
                    [c + dir * 5.0, c + dir * 7.2],
                    egui::Stroke::new(1.5_f32, color),
                );
            }
        }
        ThemeMode::Dark => {
            p.circle_filled(c, 6.0, color);
            p.circle_filled(c + egui::vec2(2.8, -2.0), 5.0, bg);
        }
    }
}

#[derive(Clone, Copy)]
enum WinButton {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// A Windows-style caption button drawn by us (the native frame is removed).
fn window_button(ui: &mut egui::Ui, kind: WinButton) -> egui::Response {
    // Standard Windows 11 caption button: 46x32 with a small 10 px glyph.
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(46.0, 32.0), egui::Sense::click());
    let close = matches!(kind, WinButton::Close);
    let p = palette(ui);
    let bg = if resp.hovered() {
        if close {
            Color32::from_rgb(0xc4, 0x2b, 0x1c)
        } else {
            p.hover
        }
    } else {
        Color32::TRANSPARENT
    };
    let fg = if resp.hovered() && close {
        Color32::WHITE
    } else {
        p.text
    };
    ui.painter().rect_filled(rect, 0.0, bg);
    let c = rect.center();
    let stroke = egui::Stroke::new(1.4_f32, fg);
    match kind {
        WinButton::Minimize => {
            ui.painter()
                .line_segment([c + egui::vec2(-5.0, 0.0), c + egui::vec2(5.0, 0.0)], stroke);
        }
        WinButton::Maximize => {
            ui.painter().rect_stroke(
                egui::Rect::from_center_size(c, egui::vec2(9.0, 9.0)),
                0.0,
                stroke,
            );
        }
        WinButton::Restore => {
            ui.painter().rect_stroke(
                egui::Rect::from_center_size(c + egui::vec2(1.5, 1.5), egui::vec2(7.0, 7.0)),
                0.0,
                stroke,
            );
            ui.painter().rect_stroke(
                egui::Rect::from_center_size(c - egui::vec2(1.5, 1.5), egui::vec2(7.0, 7.0)),
                0.0,
                stroke,
            );
        }
        WinButton::Close => {
            ui.painter().line_segment(
                [c + egui::vec2(-5.0, -5.0), c + egui::vec2(5.0, 5.0)],
                stroke,
            );
            ui.painter().line_segment(
                [c + egui::vec2(5.0, -5.0), c + egui::vec2(-5.0, 5.0)],
                stroke,
            );
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Which window edge (if any) the pointer is close to, for frameless resizing.
fn edge_at(pos: egui::Pos2, screen: egui::Rect) -> Option<egui::ResizeDirection> {
    let m = 6.0;
    let left = pos.x <= screen.left() + m;
    let right = pos.x >= screen.right() - m;
    let top = pos.y <= screen.top() + m;
    let bottom = pos.y >= screen.bottom() - m;
    use egui::ResizeDirection as R;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(R::NorthWest),
        (_, true, true, _) => Some(R::NorthEast),
        (true, _, _, true) => Some(R::SouthWest),
        (_, true, _, true) => Some(R::SouthEast),
        (true, _, _, _) => Some(R::West),
        (_, true, _, _) => Some(R::East),
        (_, _, true, _) => Some(R::North),
        (_, _, _, true) => Some(R::South),
        _ => None,
    }
}

fn resize_cursor(dir: egui::ResizeDirection) -> egui::CursorIcon {
    use egui::ResizeDirection as R;
    match dir {
        R::North | R::South => egui::CursorIcon::ResizeVertical,
        R::East | R::West => egui::CursorIcon::ResizeHorizontal,
        R::NorthEast | R::SouthWest => egui::CursorIcon::ResizeNeSw,
        R::NorthWest | R::SouthEast => egui::CursorIcon::ResizeNwSe,
    }
}

fn toggle_maximized(ctx: &egui::Context) {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
}

/// A small on/off switch (44x22, 14 px dot). Clicking flips `on`.
fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let p = palette(ui);
    let (rect, mut resp) =
        ui.allocate_exact_size(egui::vec2(44.0, 22.0), egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let rounding = egui::Rounding::same(11.0);
    if *on {
        let fill = if resp.hovered() {
            p.accent.gamma_multiply(0.92)
        } else {
            p.accent
        };
        ui.painter().rect_filled(rect, rounding, fill);
    } else {
        ui.painter().rect(
            rect,
            rounding,
            Color32::TRANSPARENT,
            egui::Stroke::new(1.0_f32, p.border),
        );
    }
    let r = 7.0;
    let x0 = rect.left() + 4.0 + r;
    let x1 = rect.right() - 4.0 - r;
    let knob = if *on { Color32::WHITE } else { p.secondary };
    ui.painter()
        .circle_filled(egui::pos2(x0 + (x1 - x0) * t, rect.center().y), r, knob);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Soft dark gradient at the bottom of the preview, behind its caption.
fn paint_bottom_gradient(painter: &egui::Painter, rect: egui::Rect, height: f32) {
    let steps = 14;
    for i in 0..steps {
        let t0 = i as f32 / steps as f32;
        let t1 = (i + 1) as f32 / steps as f32;
        let band = egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.bottom() - height + height * t0),
            egui::pos2(rect.right(), rect.bottom() - height + height * t1),
        );
        let alpha = (185.0 * t1.powf(1.6)) as u8;
        let rounding = if i + 1 == steps {
            egui::Rounding {
                nw: 0.0,
                ne: 0.0,
                sw: 8.0,
                se: 8.0,
            }
        } else {
            egui::Rounding::ZERO
        };
        painter.rect_filled(band, rounding, Color32::from_black_alpha(alpha));
    }
}

/// Windows keeps the `WS_CAPTION` style even for frameless winit windows (the
/// non-client area is only hidden in `WM_NCCALCSIZE`), so the top of the
/// window is still treated as a native caption: clicks there start the OS move
/// loop instead of reaching egui, which made our own caption row freeze. Strip
/// the caption style so every click in the top row is ours.
#[cfg(windows)]
fn strip_native_caption(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = match cc.window_handle() {
        Ok(h) => h,
        Err(_) => return None,
    };
    let RawWindowHandle::Win32(win) = handle.as_raw() else {
        return None;
    };
    let hwnd = win.hwnd.get() as isize;
    clear_caption_style(hwnd);
    round_window_corners(hwnd);
    Some(hwnd)
}

/// Windows 11: ask the compositor for rounded window corners, like every
/// other app. Harmless on Windows 10 (the call simply fails there).
#[cfg(windows)]
fn round_window_corners(hwnd_val: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    };
    let hwnd = HWND(hwnd_val as *mut _);
    let preference = DWMWCP_ROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &preference as *const _ as *const core::ffi::c_void,
            std::mem::size_of_val(&preference) as u32,
        );
    }
}

/// Remove `WS_CAPTION` again if the windowing system put it back (winit can
/// re-apply styles when the window is shown), and force Windows to re-run its
/// non-client calculation so hit-testing matches the visible frameless window.
#[cfg(windows)]
fn clear_caption_style(hwnd_val: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongW, SetWindowLongW, SetWindowPos, GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_CAPTION,
    };
    let hwnd = HWND(hwnd_val as *mut _);
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        let new_style = style & !(WS_CAPTION.0 as i32);
        if new_style != style {
            SetWindowLongW(hwnd, GWL_STYLE, new_style);
            let _ = SetWindowPos(
                hwnd,
                HWND::default(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOZORDER
                    | SWP_NOACTIVATE,
            );
        }
    }
}

#[cfg(not(windows))]
fn strip_native_caption(_cc: &eframe::CreationContext<'_>) -> Option<isize> {
    None
}

#[cfg(not(windows))]
fn clear_caption_style(_hwnd: isize) {}

// ---------------------------------------------------------------------------
// Single instance
// ---------------------------------------------------------------------------

/// Marker file a second launch drops to ask the running copy to show itself.
fn show_marker_path() -> PathBuf {
    std::env::temp_dir().join("wonderful_indonesia_wallpaper.show")
}

/// Returns true when another copy is already running. In that case this copy
/// asks the running one to bring its window back and the caller should exit.
#[cfg(windows)]
fn signal_running_instance() -> bool {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{BOOL, ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_PAINT};
    unsafe {
        // Named mutex lives as long as this process; Windows releases it on
        // exit. The handle is intentionally kept open (never closed).
        let created = CreateMutexW(None, BOOL(0), w!("Local\\WonderfulIndonesiaWallpaper"));
        if created.is_err() || GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        // Let the running copy know it should show its window.
        let _ = std::fs::write(show_marker_path(), b"show");
        if let Ok(hwnd) =
            FindWindowW(PCWSTR::null(), w!("Wonderful Indonesia Wallpaper"))
        {
            // Wakes the UI thread even when the window is hidden in the tray.
            let _ = PostMessageW(hwnd, WM_PAINT, WPARAM(0), LPARAM(0));
        }
    }
    true
}

#[cfg(not(windows))]
fn signal_running_instance() -> bool {
    false
}

// ---------------------------------------------------------------------------
// Tray event pump
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum TrayAction {
    Show,
    Next,
    Quit,
}

static TRAY_ACTIONS: std::sync::Mutex<Vec<TrayAction>> = std::sync::Mutex::new(Vec::new());
static WINDOW_HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Bring the window back to life from the tray thread. On Windows egui stops
/// painting hidden windows, so `request_repaint` is not enough: posting
/// WM_PAINT to the window makes winit hand a redraw to eframe, which runs one
/// more `update()` without showing the window.
#[cfg(windows)]
fn wake_window(hwnd_val: isize) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_PAINT};
    let hwnd = HWND(hwnd_val as *mut _);
    unsafe {
        let _ = PostMessageW(hwnd, WM_PAINT, WPARAM(0), LPARAM(0));
    }
}

#[cfg(not(windows))]
fn wake_window(_hwnd_val: isize) {}

/// Collect tray menu/clicks on a worker thread and wake the UI thread. Runs
/// for the lifetime of the app; egui cannot do this itself while hidden.
fn spawn_tray_pump(hwnd: Option<isize>) {
    use std::sync::atomic::Ordering;
    std::thread::spawn(move || {
        let mut last_wake = Instant::now();
        loop {
        let mut event = false;
        while let Ok(ev) = tray_icon::menu::MenuEvent::receiver().try_recv() {
            let action = match ev.id.0.as_str() {
                "show" => Some(TrayAction::Show),
                "next" => Some(TrayAction::Next),
                "quit" => Some(TrayAction::Quit),
                _ => None,
            };
            if let Some(action) = action {
                if let Ok(mut q) = TRAY_ACTIONS.lock() {
                    q.push(action);
                }
                event = true;
            }
        }
        // Left click on the icon brings the window back; right click opens the menu.
        while let Ok(ev) = tray_icon::TrayIconEvent::receiver().try_recv() {
            if let tray_icon::TrayIconEvent::Click {
                button: tray_icon::MouseButton::Left,
                ..
            } = ev
            {
                if let Ok(mut q) = TRAY_ACTIONS.lock() {
                    q.push(TrayAction::Show);
                }
                event = true;
            }
        }
        // Keep the background timers (auto change, feed re-check) ticking
        // while the window sits hidden in the tray: nudge it about once a
        // second, or immediately when a tray event arrives.
        if let Some(h) = hwnd {
            let due = WINDOW_HIDDEN.load(Ordering::Relaxed)
                && last_wake.elapsed() >= Duration::from_secs(1);
            if event || due {
                wake_window(h);
                last_wake = Instant::now();
            }
        }
        std::thread::sleep(Duration::from_millis(40));
        }
    });
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedSettings {
    auto_change: bool,
    interval_min: u64,
    #[serde(default)]
    feed_url: String,
    #[serde(default)]
    feed_library: Vec<FeedSource>,
    #[serde(default)]
    active_feed: Option<String>,
    selected: usize,
    start_with_windows: bool,
    #[serde(default)]
    window_size: [f32; 2],
    /// Version of the default window size the saved size belongs to. Older
    /// files (0) are ignored once so the new default takes effect.
    #[serde(default)]
    window_size_version: u32,
    last_applied_unix: u64,
    #[serde(default)]
    applied_title: Option<String>,
    /// Address of the wallpaper currently on the desktop (exact match for the
    /// "Active" badge; older files only have the title).
    #[serde(default)]
    applied_url: Option<String>,
    #[serde(default)]
    theme_mode: ThemeMode,
    /// Image addresses marked as favourites.
    #[serde(default)]
    favorites: Vec<String>,
    /// Image addresses the person deleted from the list; they stay hidden
    /// even after the feed is fetched again.
    #[serde(default)]
    hidden: Vec<String>,
    #[serde(default)]
    slideshow_on: bool,
    #[serde(default = "default_slide_secs")]
    slide_secs: u64,
    /// Pictures the person added from this PC (absolute file paths).
    #[serde(default)]
    local_images: Vec<String>,
    /// How the wallpaper is fitted on the desktop.
    #[serde(default)]
    fit: WallpaperFit,
    /// True once the person picked something in the Gallery dropdown. Until
    /// then the app opens on the first installed gallery.
    #[serde(default)]
    gallery_chosen: bool,
}

fn default_slide_secs() -> u64 {
    8
}

/// Bump when DEFAULT_WINDOW_SIZE changes so the new default is used once
/// even if an older size was saved in settings.json.
const WINDOW_SIZE_VERSION: u32 = 4;

/// Size used by `--screenshot` (defaults to the old 940x680 check size).
/// Set DD_SHOT_SIZE=540x980 to check the default window layout.
fn screenshot_size() -> [f32; 2] {
    if let Ok(v) = std::env::var("DD_SHOT_SIZE") {
        if let Some((w, h)) = v.split_once('x') {
            if let (Ok(w), Ok(h)) = (w.trim().parse::<f32>(), h.trim().parse::<f32>()) {
                return [w, h];
            }
        }
    }
    [940.0, 680.0]
}

fn read_settings(path: &std::path::Path) -> Option<SavedSettings> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn load_settings() -> Option<SavedSettings> {
    let path = settings_path();
    if let Some(s) = read_settings(&path) {
        return Some(s);
    }
    // The main file is missing or unreadable: recover the last good copy.
    let backup = path.with_extension("json.bak");
    if let Some(s) = read_settings(&backup) {
        let _ = std::fs::copy(&backup, &path);
        return Some(s);
    }
    None
}

fn save_settings(s: &SavedSettings) {
    if let Ok(text) = serde_json::to_string_pretty(s) {
        let path = settings_path();
        let tmp = path.with_extension("json.tmp");
        // Write the new file aside, keep the previous good one as a backup,
        // then swap it in. Writing in place could leave a truncated file if
        // the process is killed mid-write (e.g. at Windows shutdown), which
        // silently reset every setting on the next start.
        if std::fs::write(&tmp, &text).is_ok() {
            if path.exists() {
                let _ = std::fs::copy(&path, path.with_extension("json.bak"));
            }
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

/// Whether the app is registered to start with Windows. The registry is the
/// real answer (it is what Windows runs at sign-in), so the checkbox follows
/// it even if the settings file was lost.
#[cfg(windows)]
fn run_at_startup_enabled() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run")
        .map(|key| {
            key.get_value::<String, _>("WonderfulIndonesiaWallpaper").is_ok()
                || key.get_value::<String, _>("DailyDesktop").is_ok()
        })
        .unwrap_or(false)
}

#[cfg(not(windows))]
fn run_at_startup_enabled() -> bool {
    false
}

/// Add or remove the app from the list of programs Windows starts at login.
/// It is added with the silent flag so sign-in refreshes the wallpaper
/// without popping a window up.
fn set_run_at_startup(exe: &std::path::Path, enable: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey_with_flags(
                "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                winreg::enums::KEY_WRITE,
            )
            .map_err(|e| format!("Could not open startup list: {e}"))?;
        if enable {
            key.set_value(
                "WonderfulIndonesiaWallpaper",
                &format!("\"{}\" --tray", exe.to_string_lossy()),
            )
            .map_err(|e| format!("Could not add to startup: {e}"))?;
            // Drop the value written by the old name.
            let _ = key.delete_value("DailyDesktop");
        } else {
            let _ = key.delete_value("WonderfulIndonesiaWallpaper");
            let _ = key.delete_value("DailyDesktop");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (exe, enable);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Look & feel: palette, fonts, icons and the shared custom widgets
// ---------------------------------------------------------------------------

/// Colours for one theme, matching the design spec.
#[derive(Clone, Copy)]
struct Palette {
    bg: Color32,
    card: Color32,
    border: Color32,
    text: Color32,
    secondary: Color32,
    accent: Color32,
    on_accent: Color32,
    selected: Color32,
    danger: Color32,
    hover: Color32,
    success: Color32,
}

impl Palette {
    fn of(dark: bool) -> Self {
        if dark {
            Self {
                bg: Color32::from_rgb(0x20, 0x20, 0x20),
                card: Color32::from_rgb(0x2c, 0x2c, 0x2c),
                border: Color32::from_rgb(0x44, 0x44, 0x44),
                text: Color32::WHITE,
                secondary: Color32::from_rgb(0xcc, 0xcc, 0xcc),
                accent: Color32::from_rgb(0x4c, 0xc2, 0xff),
                on_accent: Color32::from_rgb(0x00, 0x24, 0x3a),
                selected: Color32::from_rgb(0x0c, 0x3a, 0x56),
                danger: Color32::from_rgb(0xff, 0x9b, 0x93),
                hover: Color32::from_rgb(0x38, 0x38, 0x38),
                success: Color32::from_rgb(0x6c, 0xcb, 0x5f),
            }
        } else {
            Self {
                bg: Color32::from_rgb(0xf3, 0xf3, 0xf3),
                card: Color32::WHITE,
                border: Color32::from_rgb(0xdc, 0xdc, 0xdc),
                text: Color32::from_rgb(0x1a, 0x1a, 0x1a),
                secondary: Color32::from_rgb(0x54, 0x54, 0x54),
                accent: Color32::from_rgb(0x0f, 0x6c, 0xbd),
                on_accent: Color32::WHITE,
                selected: Color32::from_rgb(0xe3, 0xf0, 0xfb),
                danger: Color32::from_rgb(0xa8, 0x20, 0x1a),
                hover: Color32::from_rgb(0xf0, 0xf0, 0xf0),
                success: Color32::from_rgb(0x0f, 0x7b, 0x0f),
            }
        }
    }
}

fn palette(ui: &egui::Ui) -> Palette {
    Palette::of(ui.visuals().dark_mode)
}

fn regular(size: f32) -> egui::FontId {
    egui::FontId::proportional(size)
}

fn semibold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("semibold".into()))
}

fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("bold".into()))
}

/// Load Segoe UI (the Windows system font) and register the weight families
/// used by the design. Called once at startup.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let dir = std::path::Path::new("C:\\Windows\\Fonts");
    let read = |name: &str| std::fs::read(dir.join(name)).ok();

    if let Some(bytes) = read("segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe".to_owned(), egui::FontData::from_owned(bytes));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe".to_owned());
    }
    // Fallback chain for the weight families: the weight face (if present),
    // then everything the regular family has (so emoji/icons still render).
    let proportional = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (family, file) in [("semibold", "segoeuib.ttf"), ("bold", "segoeuib.ttf")] {
        let mut list = Vec::new();
        if let Some(bytes) = read(file) {
            let key = format!("{family}_face");
            fonts
                .font_data
                .insert(key.clone(), egui::FontData::from_owned(bytes));
            list.push(key);
        }
        list.extend(proportional.iter().cloned());
        fonts
            .families
            .insert(egui::FontFamily::Name(family.into()), list);
    }
    ctx.set_fonts(fonts);
}

fn text_styles() -> std::collections::BTreeMap<egui::TextStyle, egui::FontId> {
    [
        (egui::TextStyle::Heading, semibold(14.0)),
        (egui::TextStyle::Body, regular(13.0)),
        (egui::TextStyle::Button, regular(13.0)),
        (egui::TextStyle::Small, regular(12.0)),
        (egui::TextStyle::Monospace, egui::FontId::monospace(12.0)),
    ]
    .into()
}

/// egui visuals built from the palette (used for standard widgets, popups,
/// text edits… while the custom widgets paint themselves).
fn app_visuals(dark: bool) -> egui::Visuals {
    let p = Palette::of(dark);
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.override_text_color = Some(p.text);
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.extreme_bg_color = p.card;
    v.faint_bg_color = p.card;
    v.code_bg_color = p.card;
    v.window_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.window_rounding = egui::Rounding::same(10.0);
    v.menu_rounding = egui::Rounding::same(8.0);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.danger;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = p.selected;
    v.selection.stroke = egui::Stroke::new(1.0_f32, p.accent);
    v.widgets.noninteractive.bg_fill = p.card;
    v.widgets.noninteractive.weak_bg_fill = p.card;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, p.secondary);
    v.widgets.inactive.bg_fill = p.card;
    v.widgets.inactive.weak_bg_fill = p.card;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, p.accent);
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.active.bg_fill = p.selected;
    v.widgets.active.weak_bg_fill = p.selected;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, p.accent);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.open.bg_fill = p.card;
    v.widgets.open.weak_bg_fill = p.card;
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v
}

/// Line icons drawn by hand (the bundled emoji font has no matching set).
#[derive(Clone, Copy)]
enum Icon {
    Monitor,
    Star(bool),
    Trash,
    Plus,
    Dots,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    Check,
    Shuffle,
}

fn paint_icon(
    painter: &egui::Painter,
    icon: Icon,
    center: egui::Pos2,
    size: f32,
    color: Color32,
) {
    use egui::pos2;
    let s = size / 2.0;
    let stroke = egui::Stroke::new(1.6_f32, color);
    let line = |pts: Vec<egui::Pos2>, stroke: egui::Stroke| {
        painter.add(egui::Shape::line(pts, stroke));
    };
    match icon {
        Icon::Monitor => {
            painter.rect_stroke(
                egui::Rect::from_center_size(center + egui::vec2(0.0, -s * 0.2), egui::vec2(s * 1.6, s * 1.1)),
                2.0,
                stroke,
            );
            line(
                vec![center + egui::vec2(0.0, s * 0.35), center + egui::vec2(0.0, s * 0.7)],
                stroke,
            );
            line(
                vec![center + egui::vec2(-s * 0.45, s * 0.7), center + egui::vec2(s * 0.45, s * 0.7)],
                stroke,
            );
        }
        Icon::Star(filled) => {
            let mut pts = Vec::with_capacity(10);
            for i in 0..10 {
                let r = if i % 2 == 0 { s * 0.85 } else { s * 0.36 };
                let a = -std::f32::consts::FRAC_PI_2
                    + i as f32 * std::f32::consts::PI / 5.0;
                pts.push(center + egui::vec2(a.cos(), a.sin()) * r);
            }
            let stroke = if filled {
                egui::Stroke::new(2.4_f32, color)
            } else {
                stroke
            };
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        Icon::Trash => {
            line(
                vec![center + egui::vec2(-s * 0.85, -s * 0.5), center + egui::vec2(s * 0.85, -s * 0.5)],
                stroke,
            );
            line(
                vec![center + egui::vec2(-s * 0.3, -s * 0.75), center + egui::vec2(s * 0.3, -s * 0.75)],
                stroke,
            );
            line(
                vec![
                    center + egui::vec2(-s * 0.6, -s * 0.5),
                    center + egui::vec2(-s * 0.45, s * 0.8),
                    center + egui::vec2(s * 0.45, s * 0.8),
                    center + egui::vec2(s * 0.6, -s * 0.5),
                ],
                stroke,
            );
            line(
                vec![center + egui::vec2(-s * 0.18, -s * 0.1), center + egui::vec2(-s * 0.14, s * 0.5)],
                stroke,
            );
            line(
                vec![center + egui::vec2(s * 0.18, -s * 0.1), center + egui::vec2(s * 0.14, s * 0.5)],
                stroke,
            );
        }
        Icon::Plus => {
            line(
                vec![center + egui::vec2(-s * 0.6, 0.0), center + egui::vec2(s * 0.6, 0.0)],
                stroke,
            );
            line(
                vec![center + egui::vec2(0.0, -s * 0.6), center + egui::vec2(0.0, s * 0.6)],
                stroke,
            );
        }
        Icon::Dots => {
            for dx in [-s * 0.55, 0.0, s * 0.55] {
                painter.circle_filled(center + egui::vec2(dx, 0.0), 1.6, color);
            }
        }
        Icon::ChevronDown => line(
            vec![
                center + egui::vec2(-s * 0.5, -s * 0.22),
                center + egui::vec2(0.0, s * 0.28),
                center + egui::vec2(s * 0.5, -s * 0.22),
            ],
            stroke,
        ),
        Icon::ChevronLeft => line(
            vec![
                center + egui::vec2(s * 0.25, -s * 0.5),
                center + egui::vec2(-s * 0.3, 0.0),
                center + egui::vec2(s * 0.25, s * 0.5),
            ],
            stroke,
        ),
        Icon::ChevronRight => line(
            vec![
                center + egui::vec2(-s * 0.25, -s * 0.5),
                center + egui::vec2(s * 0.3, 0.0),
                center + egui::vec2(-s * 0.25, s * 0.5),
            ],
            stroke,
        ),
        Icon::Check => line(
            vec![
                center + egui::vec2(-s * 0.5, 0.0),
                center + egui::vec2(-s * 0.1, s * 0.4),
                center + egui::vec2(s * 0.55, -s * 0.4),
            ],
            stroke,
        ),
        Icon::Shuffle => {
            let pt = |x: f32, y: f32| center + egui::vec2(x * s, y * s);
            line(
                vec![
                    pt(-0.85, -0.45),
                    pt(-0.35, -0.45),
                    pt(0.35, 0.45),
                    pt(0.78, 0.45),
                ],
                stroke,
            );
            line(
                vec![
                    pt(-0.85, 0.45),
                    pt(-0.35, 0.45),
                    pt(0.35, -0.45),
                    pt(0.78, -0.45),
                ],
                stroke,
            );
            for y in [-0.45_f32, 0.45] {
                line(
                    vec![pt(0.42, y - 0.3), pt(0.82, y), pt(0.42, y + 0.3)],
                    stroke,
                );
            }
        }
    }
    let _ = pos2;
}

/// 2px accent outline for keyboard focus.
fn focus_outline(ui: &egui::Ui, resp: &egui::Response, rounding: f32, p: Palette) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            resp.rect.expand(2.0),
            rounding + 2.0,
            egui::Stroke::new(2.0_f32, p.accent),
        );
    }
}

/// Primary action button: accent background, bold label, icon on the left.
/// A disabled button keeps its label and icon, just dimmed.
fn primary_button(
    ui: &mut egui::Ui,
    label: &str,
    icon: Icon,
    width: f32,
    enabled: bool,
) -> egui::Response {
    let p = palette(ui);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 36.0), sense);
    let fill = if !enabled {
        p.accent.gamma_multiply(0.35)
    } else if resp.is_pointer_button_down_on() {
        p.accent.gamma_multiply(0.8)
    } else if resp.hovered() {
        p.accent.gamma_multiply(0.9)
    } else {
        p.accent
    };
    ui.painter().rect_filled(rect, 6.0, fill);
    let text_color = if enabled {
        p.on_accent
    } else {
        p.on_accent.gamma_multiply(0.6)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), bold(13.0), text_color);
    let icon_w = 16.0;
    let gap = 7.0;
    let total = icon_w + gap + galley.size().x;
    let x0 = rect.center().x - total / 2.0;
    paint_icon(
        ui.painter(),
        icon,
        egui::pos2(x0 + icon_w / 2.0, rect.center().y),
        16.0,
        text_color,
    );
    ui.painter().galley(
        egui::pos2(x0 + icon_w + gap, rect.center().y - galley.size().y / 2.0),
        galley,
        text_color,
    );
    if resp.clicked() {
        resp.request_focus();
    }
    focus_outline(ui, &resp, 6.0, p);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// 36x36 secondary button (white card, 1px border, line icon). A disabled
/// button keeps its icon, just dimmed.
fn square_button(ui: &mut egui::Ui, icon: Icon, danger: bool, enabled: bool) -> egui::Response {
    let p = palette(ui);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(36.0, 36.0), sense);
    let fill = if resp.hovered() && enabled {
        p.hover
    } else {
        p.card
    };
    ui.painter()
        .rect(rect, 6.0, fill, egui::Stroke::new(1.0_f32, p.border));
    let color = if !enabled {
        p.secondary.gamma_multiply(0.5)
    } else if danger {
        p.danger
    } else {
        p.text
    };
    paint_icon(ui.painter(), icon, rect.center(), 16.0, color);
    if resp.clicked() {
        resp.request_focus();
    }
    focus_outline(ui, &resp, 6.0, p);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Small "+ Add" button (32 px tall, card background, 1px border).
fn add_button(ui: &mut egui::Ui) -> egui::Response {
    let p = palette(ui);
    let galley = ui
        .painter()
        .layout_no_wrap("Add".to_string(), regular(13.0), p.text);
    let width = 10.0 + 14.0 + 6.0 + galley.size().x + 10.0;
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, 32.0), egui::Sense::click());
    let fill = if resp.hovered() { p.hover } else { p.card };
    ui.painter()
        .rect(rect, 6.0, fill, egui::Stroke::new(1.0_f32, p.border));
    let icon_center = egui::pos2(rect.left() + 10.0 + 7.0, rect.center().y);
    paint_icon(ui.painter(), Icon::Plus, icon_center, 14.0, p.text);
    ui.painter().galley(
        egui::pos2(
            icon_center.x + 7.0 + 6.0,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        p.text,
    );
    if resp.clicked() {
        resp.request_focus();
    }
    focus_outline(ui, &resp, 6.0, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 32x32 button with the three-dot icon.
fn dots_button(ui: &mut egui::Ui) -> egui::Response {
    let p = palette(ui);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    let fill = if resp.hovered() { p.hover } else { p.card };
    ui.painter()
        .rect(rect, 6.0, fill, egui::Stroke::new(1.0_f32, p.border));
    paint_icon(ui.painter(), Icon::Dots, rect.center(), 16.0, p.text);
    if resp.clicked() {
        resp.request_focus();
    }
    focus_outline(ui, &resp, 6.0, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 32x32 button with crossed arrows to shuffle the current gallery order.
fn shuffle_button(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let p = palette(ui);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), sense);
    let fill = if resp.hovered() && enabled {
        p.hover
    } else {
        p.card
    };
    ui.painter()
        .rect(rect, 6.0, fill, egui::Stroke::new(1.0_f32, p.border));
    let color = if enabled {
        p.text
    } else {
        p.secondary.gamma_multiply(0.5)
    };
    paint_icon(ui.painter(), Icon::Shuffle, rect.center(), 16.0, color);
    if resp.clicked() {
        resp.request_focus();
    }
    focus_outline(ui, &resp, 6.0, p);
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Tiny xorshift generator so Shuffle needs no extra crate dependency.
struct ShuffleRng(u64);

impl ShuffleRng {
    fn from_clock() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let seed = nanos
            ^ (std::ptr::addr_of!(nanos) as usize as u64).rotate_left(17)
            ^ 0x9e37_79b9_7f4a_7c15;
        Self(if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed })
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        if n <= 1 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i + 1);
            items.swap(i, j);
        }
    }
}

/// A dropdown control (32 px tall, card background, 1px border, chevron on
/// the right) that opens the popup built by `add_contents`.
fn dropdown<R>(
    ui: &mut egui::Ui,
    id: egui::Id,
    width: f32,
    selected: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let p = palette(ui);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, 32.0), egui::Sense::click());
    let fill = if resp.hovered() { p.hover } else { p.card };
    ui.painter()
        .rect(rect, 6.0, fill, egui::Stroke::new(1.0_f32, p.border));
    // Clip long names to the room left of the chevron.
    let max_text = rect.width() - 20.0 - 14.0 - 10.0;
    let mut text = selected.to_string();
    while !text.is_empty()
        && ui
            .painter()
            .layout_no_wrap(text.clone(), regular(13.0), p.text)
            .size()
            .x
            > max_text
    {
        text.pop();
    }
    if text != selected {
        text.push('…');
    }
    ui.painter().text(
        egui::pos2(rect.left() + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        regular(13.0),
        p.text,
    );
    paint_icon(
        ui.painter(),
        Icon::ChevronDown,
        egui::pos2(rect.right() - 14.0, rect.center().y),
        14.0,
        p.secondary,
    );
    let popup_id = id.with("popup");
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    let mut out = None;
    egui::popup::popup_below_widget(
        ui,
        popup_id,
        &resp,
        // Picking an entry closes the list (same as egui's ComboBox).
        egui::popup::PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.set_min_width(rect.width());
            out = Some(add_contents(ui));
        },
    );
    out
}

/// Segmented filter control (All / Favourites). Returns the clicked index.
fn segmented(ui: &mut egui::Ui, id: egui::Id, items: &[(String, bool)]) -> Option<usize> {
    let p = palette(ui);
    let font = regular(12.0);
    let font_sel = semibold(12.0);
    let widths: Vec<f32> = items
        .iter()
        .map(|(t, _)| {
            // Favourites uses the semibold face when selected: size the pill
            // for the wider of the two so the text never spills over.
            let normal = ui
                .painter()
                .layout_no_wrap(t.clone(), font.clone(), p.secondary)
                .size()
                .x;
            let selected = ui
                .painter()
                .layout_no_wrap(t.clone(), font_sel.clone(), p.text)
                .size()
                .x;
            normal.max(selected) + 22.0
        })
        .collect();
    let gap = 4.0_f32;
    let total: f32 =
        widths.iter().sum::<f32>() + gap * items.len().saturating_sub(1) as f32 + 6.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(total, 30.0), egui::Sense::hover());
    ui.painter()
        .rect(rect, 8.0, p.card, egui::Stroke::new(1.0_f32, p.border));
    let mut x = rect.left() + 3.0;
    let mut clicked = None;
    for (i, ((text, selected), w)) in items.iter().zip(widths.iter()).enumerate() {
        let seg = egui::Rect::from_min_size(
            egui::pos2(x, rect.top() + 3.0),
            egui::vec2(*w, 24.0),
        );
        let r = ui.interact(seg, id.with(i), egui::Sense::click());
        if *selected {
            ui.painter().rect(
                seg,
                6.0,
                p.selected,
                egui::Stroke::new(1.0_f32, p.accent),
            );
        } else if r.hovered() {
            ui.painter().rect_filled(seg, 6.0, p.hover);
        }
        let (f, color) = if *selected {
            (font_sel.clone(), p.text)
        } else {
            (font.clone(), p.secondary)
        };
        let g = ui.painter().layout_no_wrap(text.clone(), f, color);
        ui.painter()
            .galley(seg.center() - g.size() / 2.0, g, color);
        if r.clicked() {
            clicked = Some(i);
        }
        x += w + gap;
    }
    clicked
}

/// RSS mark for the Add-a-feed dialog icon.
fn draw_rss(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let o = egui::pos2(rect.left() + 10.0, rect.bottom() - 10.0);
    painter.circle_filled(o + egui::vec2(1.6, -1.6), 2.2, color);
    for r in [7.0_f32, 12.5] {
        let mut pts = Vec::new();
        for i in 0..=14 {
            let a = -std::f32::consts::FRAC_PI_2
                + (i as f32 / 14.0) * std::f32::consts::FRAC_PI_2;
            pts.push(o + egui::vec2(a.cos(), a.sin()) * r);
        }
        painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0_f32, color)));
    }
}

/// Rounded progress track with an accent fill for `frac` (0..=1).
fn paint_progress_bar(
    painter: &egui::Painter,
    rect: egui::Rect,
    frac: f32,
    p: &Palette,
) {
    let radius = rect.height() / 2.0;
    painter.rect_filled(rect, radius, p.border);
    let frac = frac.clamp(0.0, 1.0);
    if frac > 0.0 {
        let w = (rect.width() * frac).max(rect.height()).min(rect.width());
        let fill = egui::Rect::from_min_size(rect.min, egui::vec2(w, rect.height()));
        painter.rect_filled(fill, radius, p.accent);
    }
}

/// Download (arrow into a tray) for the All Images confirmation dialog.
fn draw_download_icon(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.26;
    let stroke = egui::Stroke::new(2.2_f32, color);
    // Shaft and arrow head pointing down.
    painter.line_segment(
        [egui::pos2(c.x, c.y - s * 1.1), egui::pos2(c.x, c.y + s * 0.45)],
        stroke,
    );
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(c.x - s * 0.55, c.y - s * 0.1),
            egui::pos2(c.x, c.y + s * 0.48),
            egui::pos2(c.x + s * 0.55, c.y - s * 0.1),
        ],
        stroke,
    ));
    // Open tray under the arrow.
    painter.add(egui::Shape::line(
        vec![
            egui::pos2(c.x - s * 0.95, c.y + s * 0.65),
            egui::pos2(c.x - s * 0.95, c.y + s * 1.15),
            egui::pos2(c.x + s * 0.95, c.y + s * 1.15),
            egui::pos2(c.x + s * 0.95, c.y + s * 0.65),
        ],
        stroke,
    ));
}

/// 32x32 close (X) button used in the dialog header.
fn icon_x_button(ui: &mut egui::Ui) -> egui::Response {
    let p = palette(ui);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, p.hover);
    }
    let c = rect.center();
    let stroke = egui::Stroke::new(
        1.5_f32,
        if resp.hovered() { p.text } else { p.secondary },
    );
    ui.painter()
        .line_segment([c + egui::vec2(-5.0, -5.0), c + egui::vec2(5.0, 5.0)], stroke);
    ui.painter()
        .line_segment([c + egui::vec2(5.0, -5.0), c + egui::vec2(-5.0, 5.0)], stroke);
    if resp.clicked() {
        resp.request_focus();
    }
    focus_outline(ui, &resp, 6.0, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Text button used in the dialog footer (primary = accent fill).
fn text_button(ui: &mut egui::Ui, label: &str, primary: bool) -> egui::Response {
    let p = palette(ui);
    let enabled = ui.is_enabled();
    let font = if primary { semibold(13.0) } else { regular(13.0) };
    let text_color = if primary && enabled {
        p.on_accent
    } else if primary {
        p.secondary
    } else {
        p.text
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, text_color);
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(galley.size().x + 28.0, 36.0),
        egui::Sense::click(),
    );
    if primary {
        let base = if enabled { p.accent } else { p.border };
        let fill = if resp.hovered() && enabled {
            base.gamma_multiply(0.9)
        } else {
            base
        };
        ui.painter().rect_filled(rect, 6.0, fill);
    } else {
        let fill = if resp.hovered() { p.hover } else { p.card };
        ui.painter()
            .rect(rect, 6.0, fill, egui::Stroke::new(1.0_f32, p.border));
    }
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, text_color);
    if resp.clicked() {
        resp.request_focus();
    }
    focus_outline(ui, &resp, 6.0, p);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 36 px tall dialog text field: 1px border, 6 px corners and a 2px accent
/// line at the bottom while it has focus.
fn dialog_input(ui: &mut egui::Ui, text: &mut String, hint: &str) -> egui::Response {
    let p = palette(ui);
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 36.0),
        egui::Sense::hover(),
    );
    ui.painter()
        .rect(rect, 6.0, p.card, egui::Stroke::new(1.0_f32, p.border));
    let inner = rect.shrink2(egui::vec2(6.0, 1.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.spacing_mut().item_spacing = egui::Vec2::ZERO;
    let resp = child.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .frame(false)
            .margin(egui::Margin::symmetric(4.0, 8.0))
            .desired_width(f32::INFINITY),
    );
    if resp.has_focus() {
        let y = rect.bottom() - 1.5;
        ui.painter().line_segment(
            [
                egui::pos2(rect.left() + 6.0, y),
                egui::pos2(rect.right() - 6.0, y),
            ],
            egui::Stroke::new(2.0_f32, p.accent),
        );
    }
    resp
}

fn current_exe() -> std::path::PathBuf {
    std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("daily_desktop.exe"))
}

// ---------------------------------------------------------------------------
// The app
// ---------------------------------------------------------------------------

const INTERVALS: &[(u64, &str)] = &[
    (1, "Every 1 minute"),
    (15, "Every 15 minutes"),
    (30, "Every 30 minutes"),
    (60, "Every hour"),
    (180, "Every 3 hours"),
    (1440, "Once a day"),
];

struct DailyDesktop {
    wallpapers: Vec<Wallpaper>,
    /// Source the current `wallpapers` list belongs to: the feed's URL, or
    /// empty when no gallery is active. Used to avoid mixing lists.
    list_source: String,
    selected: usize,
    auto_change: bool,
    interval_min: u64,
    next_change: Instant,
    feed_library: Vec<FeedSource>,
    active_feed: Option<usize>,
    fetching: bool,
    /// Progress of the active load (pictures handled so far / total).
    fetch_progress: Option<(usize, usize)>,
    /// Full-size picture decoded for the preview card only.
    preview: Option<PreviewCache>,
    /// Clear the current list when the first image of the active fetch arrives.
    replacing_list_for_fetch: bool,
    /// Whether the saved-from-disk pictures of the active fetch started showing.
    cached_list_started: bool,
    /// Title we tried to keep selected across a background feed refresh.
    preserve_selected_title: Option<String>,
    /// Images that have arrived from the feed currently being fetched,
    /// waiting to be saved to the disk cache when the fetch ends.
    pending_feed: Vec<CachedItem>,
    pending_feed_url: String,
    /// Picture addresses the feed being fetched currently lists.
    pending_feed_urls: Vec<String>,
    last_feed_check: Option<Instant>,
    net_rx: Option<Receiver<NetMsg>>,
    /// Set to stop the worker thread of the fetch currently running (when
    /// the person switches source before it finished).
    fetch_cancel: Option<Arc<AtomicBool>>,
    log: Vec<String>,
    applied_title: Option<String>,
    applied_url: Option<String>,
    last_applied_unix: u64,
    startup_refresh_pending: bool,
    start_hidden: bool,
    /// Frames left to hide the window again when started silently: eframe
    /// always shows it after its first paint, even when created hidden.
    hide_frames: u8,
    start_with_windows: bool,
    theme_mode: ThemeMode,
    last_persist: Instant,
    /// The real window size we asked for / last saw.
    cur_window_size: [f32; 2],
    /// Window size to restore after the window has been shown once (set in
    /// the constructor from the saved settings).
    restore_size: Option<[f32; 2]>,
    /// Feed to load (cache + re-fetch) after the window is shown, so the heavy
    /// image decoding doesn't block the first frame.
    deferred_feed: Option<String>,
    tray: Option<tray_icon::TrayIcon>,
    tray_menu: Option<tray_icon::menu::Menu>,
    window_visible: bool,
    quit_requested: bool,
    screenshot_path: Option<PathBuf>,
    frames_drawn: u32,
    screenshot_requested: bool,
    /// While screenshot mode settles at its fixed size.
    screenshot_hold: bool,
    /// Stop waiting for the gallery to load after this instant.
    screenshot_deadline: Option<Instant>,
    /// Favourites (image URLs) and images deleted from the list.
    favorites: Vec<String>,
    hidden: Vec<String>,
    /// In-app slideshow: only changes the preview, never the desktop.
    slideshow_on: bool,
    slide_secs: u64,
    next_slide: Instant,
    /// Add-feed popup state and its form fields.
    show_add_feed: bool,
    /// Confirmation before All Images downloads the pictures not cached yet.
    all_images_prompt: Option<AllImagesPrompt>,
    new_source_name: String,
    new_source_url: String,
    /// Add-a-feed dialog: request the first focus on the next frame.
    add_feed_focus_pending: bool,
    /// Add-a-feed dialog: index of the widget that has (or last had) focus.
    dialog_focus: usize,
    /// URL whose background check is tracked, its debounce/worker state and
    /// the result (number of pictures, or an error).
    feed_check_url: String,
    feed_check_due: Option<Instant>,
    feed_check_rx: Option<(String, Receiver<Result<usize, String>>)>,
    feed_check: Option<Result<usize, String>>,
    /// Grab offset inside the window while dragging the custom caption row.
    drag_grab: Option<egui::Vec2>,
    /// Native window handle, so the Windows caption style can be kept off.
    caption_hwnd: Option<isize>,
    /// Absolute paths of pictures added from this PC.
    local_images: Vec<String>,
    /// Old textures held for one frame before dropping so wgpu never frees
    /// a texture on the same Queue::submit where it was uploaded.
    retired_textures: Vec<TextureHandle>,
    /// How the wallpaper is fitted on the desktop.
    fit: WallpaperFit,
    /// Monitors reported by Windows (for per-monitor wallpapers).
    monitors: Vec<MonitorInfo>,
    monitors_loaded: bool,
    /// Which monitor "Set as wallpaper" targets (None = all displays).
    display_target: Option<usize>,
    /// Whether the person ever chose a gallery (keeps the default otherwise).
    gallery_chosen: bool,
    /// Titles applied during this run, oldest first (for Undo / History).
    apply_history: Vec<String>,
    /// Small app logo drawn in the title bar.
    logo_texture: Option<TextureHandle>,
    /// Whether the virtual Favourites gallery is showing.
    favourites_view: bool,
    /// Whether the window was already clamped/centred on the monitor once.
    screen_positioned: bool,
    /// Newer release found by the background check (badge in the status bar).
    update_available: Option<UpdateInfo>,
    /// Channel of the update check currently running.
    update_rx: Option<Receiver<Option<UpdateInfo>>>,
}

impl DailyDesktop {
    fn new(_cc: &eframe::CreationContext<'_>, screenshot_path: Option<PathBuf>, start_hidden: bool) -> Self {
        let caption_hwnd = strip_native_caption(_cc);
        WINDOW_HIDDEN.store(
            start_hidden && screenshot_path.is_none(),
            std::sync::atomic::Ordering::Relaxed,
        );
        let wallpapers = Vec::new();
        // If the last active feed was the local picture collection, load it
        // right away so the app opens on the user's pictures instead of an
        // empty window. Decoding happens on a worker thread.
        let saved = load_settings();
        let mut deferred = None;
        if let Some(af) = saved.as_ref().and_then(|s| s.active_feed.clone()) {
            if af == LOCAL_SOURCE && screenshot_path.is_none() {
                deferred = Some(LOCAL_SOURCE.to_string());
            }
        }
        let interval_min = saved.as_ref().map(|s| s.interval_min).unwrap_or(1440);
        let slide_secs = saved
            .as_ref()
            .map(|s| s.slide_secs.max(2))
            .unwrap_or(8);
        let selected = saved
            .as_ref()
            .map(|s| s.selected.min(wallpapers.len().saturating_sub(1)))
            .unwrap_or(0);

        // The source library: saved feeds, plus migrating an old single-URL
        // setting. Starts empty on a fresh install.
        let mut feed_library = saved
            .as_ref()
            .map(|s| s.feed_library.clone())
            .unwrap_or_default();
        // Remove the old placeholder entry that pointed at "your-server".
        feed_library.retain(|f| !f.url.contains("your-server"));
        // Installed and bundled galleries are always listed.
        for feed in installed_feeds().into_iter().rev() {
            feed_library.retain(|f| f.url != feed.url);
            feed_library.insert(0, feed);
        }
        if let Some(s) = saved.as_ref() {
            if !s.feed_url.trim().is_empty()
                && !feed_library.iter().any(|f| f.url == s.feed_url)
            {
                feed_library.push(FeedSource {
                    name: "My source".to_string(),
                    url: s.feed_url.clone(),
                });
            }
        }
        // The virtual All Images gallery is always present and always last.
        ensure_all_feed_last(&mut feed_library);
        let gallery_chosen = saved
            .as_ref()
            .map(|s| s.gallery_chosen)
            .unwrap_or(false);
        let saved_active = saved
            .as_ref()
            .and_then(|s| s.active_feed.as_deref())
            .filter(|u| *u != ALL_SOURCE)
            .and_then(|u| feed_library.iter().position(|f| f.url == u));
        let active_feed = if feed_library.is_empty() {
            None
        } else if gallery_chosen {
            // Restore the chosen gallery; if it is gone, fall back to the
            // first one (the default gallery).
            saved_active.or(Some(0))
        } else {
            // Nothing chosen yet: open on the first gallery, which is the
            // default one.
            Some(0)
        };

        let screenshot_deadline = screenshot_path
            .as_ref()
            .map(|_| Instant::now() + Duration::from_secs(120));

        // Look for a newer GitHub release in the background. Skipped in
        // screenshot mode so the shot stays deterministic.
        let update_rx = if screenshot_path.is_none() {
            let (tx, rx) = channel();
            check_for_update(tx);
            Some(rx)
        } else {
            None
        };

        let mut app = Self {
            wallpapers,
            list_source: String::new(),
            selected,
            auto_change: saved.as_ref().map(|s| s.auto_change).unwrap_or(true),
            interval_min,
            next_change: Instant::now() + Duration::from_secs(interval_min.max(1) * 60),
            feed_library,
            active_feed,
            fetching: false,
            fetch_progress: None,
            preview: None,
            replacing_list_for_fetch: false,
            cached_list_started: false,
            preserve_selected_title: None,
            pending_feed: Vec::new(),
            pending_feed_url: String::new(),
            pending_feed_urls: Vec::new(),
            last_feed_check: None,
            net_rx: None,
            fetch_cancel: None,
            log: Vec::new(),
            applied_title: saved.as_ref().and_then(|s| s.applied_title.clone()),
            applied_url: saved.as_ref().and_then(|s| s.applied_url.clone()),
            last_applied_unix: saved.as_ref().map(|s| s.last_applied_unix).unwrap_or(0),
            startup_refresh_pending: true,
            start_hidden,
            hide_frames: if start_hidden { 3 } else { 0 },
            // The Run registry value is what Windows actually starts at
            // sign-in, so it wins over a stale settings file.
            start_with_windows: run_at_startup_enabled(),
            theme_mode: saved.as_ref().map(|s| s.theme_mode).unwrap_or_default(),
            last_persist: Instant::now(),
            cur_window_size: DEFAULT_WINDOW_SIZE,
            restore_size: None,
            deferred_feed: None,
            tray: None,
            tray_menu: None,
            window_visible: screenshot_path.is_none() && !start_hidden,
            quit_requested: false,
            screenshot_path,
            frames_drawn: 0,
            screenshot_requested: false,
            screenshot_hold: false,
            screenshot_deadline,
            favorites: saved.as_ref().map(|s| s.favorites.clone()).unwrap_or_default(),
            hidden: saved.as_ref().map(|s| s.hidden.clone()).unwrap_or_default(),
            slideshow_on: saved.as_ref().map(|s| s.slideshow_on).unwrap_or(false),
            slide_secs,
            next_slide: Instant::now() + Duration::from_secs(slide_secs),
            show_add_feed: false,
            all_images_prompt: None,
            new_source_name: String::new(),
            new_source_url: String::new(),
            add_feed_focus_pending: false,
            dialog_focus: 0,
            feed_check_url: String::new(),
            feed_check_due: None,
            feed_check_rx: None,
            feed_check: None,
            drag_grab: None,
            caption_hwnd,
            local_images: saved
                .as_ref()
                .map(|s| s.local_images.clone())
                .unwrap_or_default(),
            retired_textures: Vec::new(),
            fit: saved.as_ref().map(|s| s.fit).unwrap_or_default(),
            monitors: Vec::new(),
            monitors_loaded: false,
            display_target: None,
            gallery_chosen,
            favourites_view: false,
            apply_history: Vec::new(),
            logo_texture: None,
            screen_positioned: false,
            update_available: None,
            update_rx,
        };
        // Defer the (potentially slow) cache load + feed re-check until the
        // window has been shown: doing it here blocks the first frame for many
        // seconds with a large cache, so the window appears never to open.
        // The gallery is the only content now (there are no built-in
        // scenes), so screenshot mode loads it too and the shot shows the
        // real interface instead of an empty shell.
        app.deferred_feed = app
            .active_feed
            .map(|i| app.feed_library[i].url.clone())
            .or(deferred);
        // Decide the window size to restore (applied after the first shown
        // frame — issuing it earlier leaves the window hidden on this machine).
        if app.screenshot_path.is_none() {
            if let Some(s) = saved.as_ref() {
                // Sizes saved by builds with the old default (before
                // WINDOW_SIZE_VERSION) are ignored once so the new default
                // window size opens; later resizes are remembered as usual.
                if s.window_size_version >= WINDOW_SIZE_VERSION {
                    let [w, h] = s.window_size;
                    if w >= MIN_SIZE[0] && h >= MIN_SIZE[1] && w <= 7680.0 && h <= 4320.0 {
                        app.restore_size = Some([w, h]);
                        app.cur_window_size = [w, h];
                    }
                }
            }
        }
        // The saved window size is applied after the first frame (below) rather
        // than here: issuing size/visibility commands before the window has
        // been shown once leaves it hidden on this machine.
        install_fonts(&_cc.egui_ctx);
        _cc.egui_ctx.set_theme(app.theme_mode.as_egui());
        if app.screenshot_path.is_some() {
            let size = screenshot_size();
            _cc.egui_ctx
                .send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                    size[0], size[1],
                )));
            app.screenshot_hold = true;
        }
        app.ensure_tray();
        // Closing the window tucks it into the tray instead of quitting —
        // except in screenshot mode, or when started hidden at sign-in.
        if app.screenshot_path.is_none() && !start_hidden {
            app.log_line("Tip: closing the window keeps the app running in the tray.");
        }
        app
    }

    /// Keep the saved settings fresh (about once a second), including the
    /// current window size so the app opens the way it was left. The window
    /// minimum itself is enforced by the OS (with_min_inner_size).
    fn tick(&mut self, ctx: &egui::Context) {
        // Track real size changes (the person resizing the window). We only
        // trust the reported inner rect once it differs from the whole
        // "screen" — at startup the screen is wrongly the window's own size.
        let r = ctx.screen_rect();
        let inner = ctx.input(|i| i.viewport().inner_rect);
        if let Some(inner) = inner {
            let screen_broken =
                (r.width() - inner.width()).abs() < 2.0 && (r.height() - inner.height()).abs() < 2.0;
            if !screen_broken {
                self.cur_window_size = [
                    inner.width().max(MIN_SIZE[0]),
                    inner.height().max(MIN_SIZE[1]),
                ];
            }
        }
        if self.last_persist.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_persist = Instant::now();
        let size = self.window_size(ctx);
        self.persist(size);
    }

    fn say(&mut self, msg: impl Into<String>) {
        self.log_line(msg);
    }

    fn log_line(&mut self, msg: impl Into<String>) {
        self.log.push(msg.into());
        if self.log.len() > 6 {
            self.log.remove(0);
        }
    }

    /// Collect the result of the background update check when it finishes.
    fn poll_update_check(&mut self) {
        let received = self.update_rx.as_ref().map(|rx| rx.try_recv());
        match received {
            Some(Ok(Some(info))) => {
                self.update_rx = None;
                self.say(format!(
                    "Update available: {} (this build is v{}). Click the badge to open it.",
                    info.tag,
                    env!("CARGO_PKG_VERSION")
                ));
                self.update_available = Some(info);
            }
            Some(Ok(None)) | Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.update_rx = None;
            }
            _ => {}
        }
    }

    /// Create the tray icon and its menu once.
    fn ensure_tray(&mut self) {
        if std::env::var_os("DD_NO_TRAY").is_some() {
            return;
        }
        if self.tray.is_some() || self.screenshot_path.is_some() {
            return;
        }
        let menu = tray_icon::menu::Menu::new();
        let _ = menu.append(&tray_icon::menu::MenuItem::with_id(
            tray_icon::menu::MenuId::new("show"),
            "Show Wonderful Indonesia Wallpaper",
            true,
            None,
        ));
        let _ = menu.append(&tray_icon::menu::MenuItem::with_id(
            tray_icon::menu::MenuId::new("next"),
            "Change wallpaper now",
            true,
            None,
        ));
        let _ = menu.append(&tray_icon::menu::PredefinedMenuItem::separator());
        let _ = menu.append(&tray_icon::menu::MenuItem::with_id(
            tray_icon::menu::MenuId::new("quit"),
            "Quit",
            true,
            None,
        ));
        let icon = tray_icon::Icon::from_rgba(load_icon().rgba, 48, 48)
            .expect("tray icon from rgba");
        match tray_icon::TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            .with_tooltip("Wonderful Indonesia Wallpaper — wallpaper refresher")
            .with_icon(icon)
            .build()
        {
            Ok(tray) => {
                self.tray = Some(tray);
                self.tray_menu = Some(menu);
                // egui stops repainting while the window is hidden, so tray
                // events are collected on a worker thread (which also nudges
                // the hidden window so auto-change timers keep running).
                spawn_tray_pump(self.caption_hwnd);
            }
            Err(e) => self.log_line(format!("Could not add the tray icon: {e}")),
        }
    }

    /// React to tray menu clicks. Returns once handled.
    fn poll_tray(&mut self, ctx: &egui::Context) {
        let actions: Vec<TrayAction> = match TRAY_ACTIONS.lock() {
            Ok(mut q) => q.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        for action in actions {
            match action {
                TrayAction::Show => self.show_window(ctx),
                TrayAction::Next => {
                    self.step(1);
                    self.apply_selected();
                    self.reset_timer();
                }
                TrayAction::Quit => {
                    self.quit_requested = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
        // A second launch (launcher, Start Menu, exe) drops this marker; bring
        // the window back instead of opening another copy. Ignore stale ones.
        let marker = show_marker_path();
        if let Ok(meta) = std::fs::metadata(&marker) {
            let _ = std::fs::remove_file(&marker);
            let fresh = meta
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|age| age.as_secs() < 5)
                .unwrap_or(false);
            if fresh && self.screenshot_path.is_none() {
                self.show_window(ctx);
            }
        }
    }

    /// Bring the window back from the tray (clearing minimized state too).
    fn show_window(&mut self, ctx: &egui::Context) {
        self.window_visible = true;
        WINDOW_HIDDEN.store(false, std::sync::atomic::Ordering::Relaxed);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn hide_to_tray(&mut self, ctx: &egui::Context) {
        self.window_visible = false;
        WINDOW_HIDDEN.store(true, std::sync::atomic::Ordering::Relaxed);
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        self.log_line("Running in the tray — right-click the icon to show or quit.");
    }

    fn step(&mut self, dir: i64) {
        let n = self.wallpapers.len() as i64;
        if n == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected as i64 + dir).rem_euclid(n) as usize;
    }

    /// Randomize the current gallery's display and slideshow order without
    /// touching the gallery data. The selected picture stays selected.
    fn shuffle_wallpapers(&mut self) {
        if self.wallpapers.len() < 2 {
            self.say(if self.wallpapers.is_empty() {
                "Nothing to shuffle yet."
            } else {
                "Need at least 2 pictures to shuffle."
            });
            return;
        }
        let mut rng = ShuffleRng::from_clock();
        let selected = self.wallpapers.remove(self.selected);
        rng.shuffle(&mut self.wallpapers);
        let pos = rng.below(self.wallpapers.len() + 1);
        self.wallpapers.insert(pos, selected);
        self.selected = pos;
        // The full-size preview is still the same picture; keep it cached
        // under its new index instead of decoding it again.
        if let Some(p) = &mut self.preview {
            if Arc::ptr_eq(&p.source, &self.wallpapers[pos].source_bytes) {
                p.index = pos;
            }
        }
        self.say(format!(
            "Gallery shuffled ({} pictures).",
            self.wallpapers.len()
        ));
    }

    fn is_favorite(&self, url: &str) -> bool {
        self.favorites.iter().any(|f| f == url)
    }

    fn is_hidden(&self, url: &str) -> bool {
        self.hidden.iter().any(|h| h == url)
    }

    /// Toggle the favourite mark on one image. Images without an address
    /// can't be favourited.
    fn toggle_favorite(&mut self, idx: usize) {
        let Some(url) = self.wallpapers.get(idx).and_then(|w| w.url.clone()) else {
            self.say("This image has no address to save.");
            return;
        };
        if let Some(pos) = self.favorites.iter().position(|f| *f == url) {
            self.favorites.remove(pos);
            self.say("Removed from favourites.");
        } else {
            self.favorites.push(url);
            self.say("Added to favourites.");
        }
        self.persist(self.cur_window_size);
    }

    /// Add or find the "My images" library entry.
    fn ensure_local_source(&mut self) -> usize {
        if !self.feed_library.iter().any(|f| f.url == LOCAL_SOURCE) {
            self.feed_library.push(FeedSource {
                name: "My images".to_string(),
                url: LOCAL_SOURCE.to_string(),
            });
        }
        // Adding a gallery must never push All Images out of the last slot.
        ensure_all_feed_last(&mut self.feed_library);
        self.feed_library
            .iter()
            .position(|f| f.url == LOCAL_SOURCE)
            .unwrap_or(0)
    }

    /// Ask for pictures from this PC and switch to them. Kept deliberately
    /// small: 20 pictures total, up to 10 per pick, 30 MB per file; decoding
    /// happens on a worker thread so the window never freezes.
    fn add_local_images(&mut self) {
        let remaining = MAX_LOCAL_IMAGES.saturating_sub(self.local_images.len());
        if remaining == 0 {
            self.say(format!(
                "The list is full ({MAX_LOCAL_IMAGES} pictures). Delete a few first."
            ));
            return;
        }
        let picked = rfd::FileDialog::new()
            .set_title("Add pictures from this PC")
            .add_filter("Pictures", &["png", "jpg", "jpeg", "webp", "bmp", "gif"])
            .pick_files();
        let Some(files) = picked else {
            return;
        };
        let cap = remaining.min(MAX_LOCAL_PER_PICK);
        let mut added = 0usize;
        let mut skipped = 0usize;
        for path in files {
            if added >= cap {
                skipped += 1;
                continue;
            }
            let s = path.to_string_lossy().to_string();
            if self.local_images.iter().any(|p| p == &s) {
                skipped += 1;
                continue;
            }
            let small_enough = std::fs::metadata(&path)
                .map(|m| m.is_file() && m.len() <= MAX_LOCAL_FILE_BYTES)
                .unwrap_or(false);
            if !small_enough {
                skipped += 1;
                continue;
            }
            // Re-adding a previously deleted picture should show it again.
            self.hidden.retain(|h| h != &s);
            self.local_images.push(s);
            added += 1;
        }
        if added == 0 {
            self.say(format!(
                "No pictures added — only up to {MAX_LOCAL_PER_PICK} files at a time, max 30 MB each."
            ));
            return;
        }
        let idx = self.ensure_local_source();
        self.active_feed = Some(idx);
        self.favourites_view = false;
        self.clear_wallpapers();
        self.list_source = LOCAL_SOURCE.to_string();
        self.selected = 0;
        self.persist(self.cur_window_size);
        self.say(format!(
            "Added {added} picture(s) from this PC{}{}.",
            if skipped > 0 {
                format!(", skipped {skipped}")
            } else {
                String::new()
            },
            if self.local_images.len() >= MAX_LOCAL_IMAGES {
                " — the list is now full"
            } else {
                ""
            }
        ));
        self.start_fetch(LOCAL_SOURCE.to_string());
    }

    /// Remove one image from the current list and remember it as deleted, so a
    /// later feed refresh doesn't bring it back. Its cached file is dropped too.
    fn delete_wallpaper(&mut self, idx: usize) {
        if idx >= self.wallpapers.len() {
            return;
        }
        let wp = self.wallpapers.remove(idx);
        self.clear_preview();
        let title = wp.title.clone();
        if let Some(tex) = wp.thumb_texture {
            self.retired_textures.push(tex);
        }
        if let Some(url) = wp.url {
            if !self.is_hidden(&url) {
                self.hidden.push(url.clone());
            }
            if self.list_source == LOCAL_SOURCE {
                // Deleting a local picture also forgets the chosen file.
                self.local_images.retain(|p| p != &url);
            } else {
                remove_cached_url(&self.list_source, &url);
            }
        }
        if self.wallpapers.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.wallpapers.len() {
            self.selected = self.wallpapers.len() - 1;
        }
        self.persist(self.cur_window_size);
        self.say(format!("Deleted “{title}” from the list."));
    }

    /// Retire existing wallpaper textures to be freed on the next frame, then
    /// clear the list (and the full-size preview texture).
    fn clear_wallpapers(&mut self) {
        self.clear_preview();
        for wp in self.wallpapers.drain(..) {
            if let Some(tex) = wp.thumb_texture {
                self.retired_textures.push(tex);
            }
        }
    }

    /// Release the decoded full-size preview texture.
    fn clear_preview(&mut self) {
        if let Some(old) = self.preview.take() {
            self.retired_textures.push(old.texture);
        }
    }

    /// Decode and upload the full-size picture only for the previewed item,
    /// retiring the previous one when the selection changes.
    fn preview_texture(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
    ) -> Result<TextureHandle, String> {
        let key = {
            let w = self
                .wallpapers
                .get(idx)
                .ok_or_else(|| "No picture selected.".to_string())?;
            Arc::clone(&w.source_bytes)
        };
        if let Some(p) = &self.preview {
            if p.index == idx && Arc::ptr_eq(&p.source, &key) {
                return Ok(p.texture.clone());
            }
        }
        let image = decode_full_image(&key)?;
        if let Some(old) = self.preview.take() {
            self.retired_textures.push(old.texture);
        }
        let texture = ctx.load_texture(
            format!("preview_{idx}"),
            image,
            egui::TextureOptions::LINEAR,
        );
        self.preview = Some(PreviewCache {
            index: idx,
            source: key,
            texture: texture.clone(),
        });
        Ok(texture)
    }

    /// Switch to the virtual All Images gallery. When some pictures are not
    /// cached yet, ask first (count + approximate size); when everything is
    /// already saved, open it immediately without a prompt.
    fn request_all_images(&mut self) {
        match all_images_summary() {
            Ok(summary) if summary.missing == 0 => {
                self.all_images_prompt = None;
                self.gallery_chosen = true;
                if let Some(idx) = self.feed_library.iter().position(|f| f.url == ALL_SOURCE) {
                    self.open_gallery(Some(idx));
                }
            }
            Ok(summary) => {
                self.all_images_prompt = Some(AllImagesPrompt {
                    total: summary.total,
                    missing: summary.missing,
                    approx_bytes: summary.approx_bytes,
                });
            }
            Err(e) => self.say(format!("Could not read the galleries: {e}")),
        }
    }

    /// Show one gallery from the library, or an empty list when `None`.
    fn open_gallery(&mut self, idx: Option<usize>) {
        self.favourites_view = false;
        // Drop any fetch still in progress so its images can't mix in.
        self.cancel_fetch();
        self.active_feed = idx;
        self.clear_wallpapers();
        self.selected = 0;
        let url = idx.map(|i| self.feed_library[i].url.clone());
        match url {
            Some(url) => {
                self.list_source = url.clone();
                self.persist(self.cur_window_size);
                self.start_fetch_with_cache(url);
            }
            None => {
                self.list_source = String::new();
                self.persist(self.cur_window_size);
            }
        }
    }

    /// Show the virtual Favourites view: every marked picture that is
    /// already on this machine (saved cache or local files). The active
    /// gallery is kept so switching back to Gallery reloads it.
    fn open_favourites(&mut self) {
        self.favourites_view = true;
        self.clear_wallpapers();
        self.list_source = FAV_SOURCE.to_string();
        self.selected = 0;
        self.start_favourites_fetch();
    }

    fn apply_selected(&mut self) {
        if self.wallpapers.is_empty() {
            self.say("No image to apply yet — pick a source first.");
            return;
        }
        let title = self.wallpapers[self.selected].title.clone();
        let url = self.wallpapers[self.selected].url.clone();
        // History is keyed by address so duplicate titles stay distinct.
        let key = url.clone().unwrap_or_else(|| title.clone());
        let target = self
            .display_target
            .and_then(|i| self.monitors.get(i))
            .cloned();
        match apply_wallpaper(&self.wallpapers[self.selected], self.fit, target.as_ref()) {
            Ok(msg) => {
                self.applied_title = Some(title.clone());
                self.applied_url = url;
                self.last_applied_unix = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                if self.apply_history.last() != Some(&key) {
                    self.apply_history.push(key);
                    if self.apply_history.len() > 20 {
                        self.apply_history.remove(0);
                    }
                }
                self.persist(self.cur_window_size);
                self.say(msg);
            }
            Err(e) => self.say(format!("Could not apply wallpaper: {e}")),
        }
    }

    /// Go back to the wallpaper applied before the current one (Undo).
    fn undo_apply(&mut self) {
        if self.apply_history.len() < 2 {
            return;
        }
        self.apply_history.pop();
        let prev = self.apply_history.last().cloned().unwrap_or_default();
        if let Some(idx) = self
            .wallpapers
            .iter()
            .position(|w| w.url.as_deref() == Some(prev.as_str()))
        {
            self.selected = idx;
            self.apply_selected();
        } else {
            self.say("The previous wallpaper is no longer in this gallery.");
        }
    }

    /// On startup, restore the remaining countdown from `last_applied_unix`.
    /// When `auto_change` is enabled and the interval has already elapsed (or
    /// on silent startup with no previous apply), refresh the wallpaper once
    /// images are ready.
    fn startup_refresh(&mut self) {
        if self.screenshot_path.is_some() || !self.startup_refresh_pending {
            return;
        }
        // Wait for the active source to finish loading: the picture applied
        // last is selected again at the end, so re-applying it is safe.
        if self.fetching {
            return;
        }
        self.startup_refresh_pending = false;
        let interval_secs = self.interval_min.max(1) * 60;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let elapsed = now.saturating_sub(self.last_applied_unix);
        let overdue = self.last_applied_unix == 0 || elapsed >= interval_secs;

        if self.auto_change && !self.wallpapers.is_empty() {
            if (self.last_applied_unix != 0 && elapsed >= interval_secs)
                || (self.last_applied_unix == 0 && self.start_hidden)
            {
                // Re-apply the wallpaper that was active; never step to a
                // different picture at sign-in.
                self.apply_selected();
                self.reset_timer();
                return;
            }
        }
        if !overdue {
            let left = interval_secs.saturating_sub(elapsed);
            self.next_change = Instant::now() + Duration::from_secs(left);
        }
    }

    /// The current window size: the value we last requested or observed. The
    /// screen rect is unreliable here (it reports the window's own size at
    /// startup on this machine), so we never derive the window size from it.
    fn window_size(&self, ctx: &egui::Context) -> [f32; 2] {
        let _ = ctx;
        self.cur_window_size
    }

    fn persist(&self, window_size: [f32; 2]) {
        save_settings(&SavedSettings {
            auto_change: self.auto_change,
            interval_min: self.interval_min,
            feed_url: String::new(),
            feed_library: self.feed_library.clone(),
            // The virtual All Images entry is never restored across restarts:
            // it starts on the regular gallery so any download can be confirmed.
            active_feed: self
                .active_feed
                .map(|i| self.feed_library[i].url.clone())
                .filter(|u| u != ALL_SOURCE),
            selected: self.selected,
            start_with_windows: self.start_with_windows,
            window_size,
            window_size_version: WINDOW_SIZE_VERSION,
            last_applied_unix: self.last_applied_unix,
            applied_title: self.applied_title.clone(),
            applied_url: self.applied_url.clone(),
            theme_mode: self.theme_mode,
            favorites: self.favorites.clone(),
            hidden: self.hidden.clone(),
            slideshow_on: self.slideshow_on,
            slide_secs: self.slide_secs,
            local_images: self.local_images.clone(),
            fit: self.fit,
            gallery_chosen: self.gallery_chosen,
        });
    }

    fn reset_timer(&mut self) {
        self.next_change = Instant::now() + Duration::from_secs(self.interval_min.max(1) * 60);
    }

    fn start_fetch(&mut self, url: String) {
        let url = url.trim().to_string();
        if url.is_empty() {
            self.say("That source has no address yet.");
            return;
        }
        if url == LOCAL_SOURCE {
            self.start_local_fetch();
            return;
        }
        self.begin_fetch(url, false);
    }

    /// Load a feed and show the pictures already saved on disk first, if any.
    /// The cache is read on the worker thread so the window never stalls.
    fn start_fetch_with_cache(&mut self, url: String) {
        let url = url.trim().to_string();
        if url == LOCAL_SOURCE {
            self.start_local_fetch();
            return;
        }
        self.begin_fetch(url, true);
    }

    fn begin_fetch(&mut self, url: String, show_cached: bool) {
        // Stop the worker of a previous fetch still running in the background.
        if let Some(cancel) = self.fetch_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.preserve_selected_title = self
            .wallpapers
            .get(self.selected)
            .map(|w| w.title.clone());
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.net_rx = Some(rx);
        self.fetch_cancel = Some(Arc::clone(&cancel));
        self.fetching = true;
        self.fetch_progress = None;
        self.replacing_list_for_fetch = true;
        self.cached_list_started = false;
        self.last_feed_check = Some(Instant::now());
        self.pending_feed.clear();
        self.pending_feed_urls.clear();
        self.pending_feed_url = url.clone();
        if url == ALL_SOURCE {
            self.say("Loading All Images…".to_string());
        } else if let Some(file) = url.strip_prefix(SAMPLE_PREFIX) {
            let label = self
                .feed_library
                .iter()
                .find(|f| f.url == url)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| file.to_string());
            self.say(format!("Loading {label}…"));
        } else {
            self.say(format!("Contacting {url} …"));
        }
        fetch_feed(url, show_cached, cancel, tx);
    }

    /// Stop any fetch in progress and forget its pending messages.
    fn cancel_fetch(&mut self) {
        if let Some(cancel) = self.fetch_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.net_rx = None;
        self.fetching = false;
        self.fetch_progress = None;
        self.replacing_list_for_fetch = false;
        self.cached_list_started = false;
        self.preserve_selected_title = None;
        self.pending_feed.clear();
        self.pending_feed_urls.clear();
    }

    /// Load the pictures added from this PC, off the UI thread.
    fn start_local_fetch(&mut self) {
        if self.local_images.is_empty() {
            self.say("No pictures added yet — use “Add pictures from this PC…” below.");
            return;
        }
        if let Some(cancel) = self.fetch_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.preserve_selected_title = self
            .wallpapers
            .get(self.selected)
            .map(|w| w.title.clone());
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.net_rx = Some(rx);
        self.fetch_cancel = Some(Arc::clone(&cancel));
        self.fetching = true;
        self.fetch_progress = None;
        self.replacing_list_for_fetch = true;
        self.cached_list_started = false;
        self.last_feed_check = Some(Instant::now());
        self.pending_feed.clear();
        self.pending_feed_urls.clear();
        self.pending_feed_url = LOCAL_SOURCE.to_string();
        self.say(format!(
            "Loading {} picture(s) from this PC…",
            self.local_images.len()
        ));
        fetch_local_images(self.local_images.clone(), cancel, tx);
    }

    /// Load the favourite pictures already saved on this machine, off the UI
    /// thread. Nothing is downloaded in this phase.
    fn start_favourites_fetch(&mut self) {
        self.cancel_fetch();
        if self.favorites.is_empty() {
            self.say("No favourites yet — tap the star on any picture.");
            return;
        }
        self.preserve_selected_title = None;
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.net_rx = Some(rx);
        self.fetch_cancel = Some(Arc::clone(&cancel));
        self.fetching = true;
        self.fetch_progress = None;
        self.replacing_list_for_fetch = true;
        self.cached_list_started = false;
        self.pending_feed.clear();
        self.pending_feed_urls.clear();
        self.pending_feed_url = FAV_SOURCE.to_string();
        self.say(format!(
            "Loading favourites ({} marked)…",
            self.favorites.len()
        ));
        fetch_favourite_images(self.favorites.clone(), self.local_images.clone(), cancel, tx);
    }

    fn poll_net(&mut self, ctx: &egui::Context) {
        loop {
            let msg = match &self.net_rx {
                Some(rx) => rx.try_recv(),
                None => break,
            };
            // While the window is visible only one new picture is taken per
            // frame: this spreads texture uploads over several frames so the
            // interface keeps painting smoothly when pictures arrive.
            let mut one_per_frame = false;
            match msg {
                Ok(NetMsg::CachedEntry {
                    wallpaper,
                    index,
                    total,
                }) => {
                    if self.replacing_list_for_fetch {
                        if !self.cached_list_started {
                            self.cached_list_started = true;
                            self.clear_wallpapers();
                            self.list_source = self.pending_feed_url.clone();
                            self.selected = 0;
                        }
                        // Images the person deleted stay away.
                        let hidden = wallpaper
                            .url
                            .as_deref()
                            .map(|u| self.is_hidden(u))
                            .unwrap_or(false);
                        if !hidden {
                            let idx = self.wallpapers.len();
                            if self.preserve_selected_title.as_deref()
                                == Some(wallpaper.title.as_str())
                            {
                                self.selected = idx;
                            }
                            self.wallpapers.push(wallpaper);
                        }
                        if index + 1 == total && self.pending_feed_url != FAV_SOURCE {
                            let n = self.wallpapers.len();
                            if n > 0 {
                                self.say(format!(
                                    "Showing {n} saved image(s) while the source re-checks…"
                                ));
                            }
                        }
                        one_per_frame = self.window_visible;
                        ctx.request_repaint();
                    }
                }
                Ok(NetMsg::Entry { item, done, total }) => {
                    // First entry of this fetch: switch the list to this
                    // source. When its saved pictures are already showing,
                    // keep them (clearing here made the gallery load twice)
                    // and just refresh each picture as the new copy arrives.
                    if self.replacing_list_for_fetch || self.list_source != self.pending_feed_url {
                        self.list_source = self.pending_feed_url.clone();
                        if !self.cached_list_started {
                            self.clear_wallpapers();
                            self.selected = 0;
                        }
                        self.replacing_list_for_fetch = false;
                    }
                    // Images the person deleted stay away, even if the feed
                    // still lists them.
                    if self.is_hidden(&item.url) {
                        continue;
                    }
                    // Only the downloaded file bytes are kept for the cache
                    // (shared by Arc, no copy); the decoded pixels go straight
                    // into the wallpaper instead of being kept twice.
                    self.pending_feed.push(CachedItem {
                        url: item.url.clone(),
                        title: item.title.clone(),
                        copyright: item.copyright.clone(),
                        orig_w: item.orig_w,
                        orig_h: item.orig_h,
                        source_bytes: Arc::clone(&item.source_bytes),
                    });
                    let wp = item.into_wallpaper();
                    let title = wp.title.clone();
                    let url = wp.url.clone();
                    // Refresh a picture that is already listed instead of
                    // adding a duplicate of the saved copy shown first.
                    let idx = match url.as_deref().and_then(|u| {
                        self.wallpapers
                            .iter()
                            .position(|w| w.url.as_deref() == Some(u))
                    }) {
                        Some(i) => {
                            if let Some(tex) = self.wallpapers[i].thumb_texture.take() {
                                self.retired_textures.push(tex);
                            }
                            self.wallpapers[i] = wp;
                            i
                        }
                        None => {
                            self.wallpapers.push(wp);
                            self.wallpapers.len() - 1
                        }
                    };
                    if self.preserve_selected_title.as_deref() == Some(title.as_str()) {
                        self.selected = idx;
                    }
                    self.say(format!("Image {done} of {total} ready…"));
                    one_per_frame = self.window_visible;
                    ctx.request_repaint();
                }
                Ok(NetMsg::Progress { done, total }) => {
                    self.fetch_progress = Some((done, total));
                    ctx.request_repaint();
                }
                Ok(NetMsg::FeedEntries(urls)) => {
                    self.pending_feed_urls = urls;
                }
                Ok(NetMsg::FeedFinished) => {
                    let count = self.pending_feed.len();
                    let url = self.pending_feed_url.clone();
                    let feed_urls = std::mem::take(&mut self.pending_feed_urls);
                    // Saved pictures that are no longer in the feed are
                    // dropped now that the fresh list is complete.
                    if self.cached_list_started && url != LOCAL_SOURCE && !feed_urls.is_empty() {
                        self.wallpapers.retain(|w| match w.url.as_deref() {
                            Some(u) => feed_urls.iter().any(|f| f == u),
                            None => false,
                        });
                        if self.wallpapers.is_empty() {
                            self.selected = 0;
                        } else {
                            self.selected = self.selected.min(self.wallpapers.len() - 1);
                        }
                    }
                    // Save to the cache for instant startup next time: the
                    // freshly downloaded files plus the saved copies still
                    // listed. Local pictures already live on disk.
                    if url != LOCAL_SOURCE && !feed_urls.is_empty() {
                        write_cache(&url, &self.pending_feed, &feed_urls);
                    }
                    self.pending_feed.clear();
                    if count > 0 {
                        self.say(format!("Got {count} image(s) from your source."));
                    } else if self.pending_feed_url == FAV_SOURCE {
                        let n = self.wallpapers.len();
                        let total = self.favorites.len();
                        if n > 0 {
                            if total > n {
                                self.say(format!(
                                    "Showing {n} favourite(s); {} link(s) could not be loaded.",
                                    total - n
                                ));
                            } else {
                                self.say(format!("Showing {n} favourite(s)."));
                            }
                        } else {
                            self.say("No favourite pictures could be loaded.");
                        }
                    } else if self.cached_list_started {
                        let n = self.wallpapers.len();
                        self.say(format!("Gallery is up to date ({n} picture(s))."));
                    } else {
                        self.say("The source answered but no images loaded — keeping current ones.");
                    }
                    // At startup, select the wallpaper that was applied last
                    // so the sign-in refresh re-applies it instead of another.
                    if self.startup_refresh_pending {
                        if let Some(applied) = &self.applied_url {
                            if let Some(idx) = self
                                .wallpapers
                                .iter()
                                .position(|w| w.url.as_deref() == Some(applied.as_str()))
                            {
                                self.selected = idx;
                            }
                        }
                    }
                    self.replacing_list_for_fetch = false;
                    self.preserve_selected_title = None;
                    self.fetching = false;
                    self.fetch_progress = None;
                    self.net_rx = None;
                    self.fetch_cancel = None;
                    self.last_feed_check = Some(Instant::now());
                }
                Ok(NetMsg::Error(e)) => {
                    self.say(format!("Source problem: {e}"));
                    // Non-fatal: other images may still arrive; the batch ends
                    // on FeedFinished.
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.replacing_list_for_fetch = false;
                    self.preserve_selected_title = None;
                    self.fetching = false;
                    self.fetch_progress = None;
                    self.net_rx = None;
                    self.fetch_cancel = None;
                    break;
                }
            }
            if one_per_frame {
                break;
            }
        }
    }

    fn maybe_auto_change(&mut self, ctx: &egui::Context) {
        if self.screenshot_path.is_none() {
            // Periodically re-check the active feed in the background while running
            // in the tray (at least every hour, up to every 6 hours) so new server
            // wallpapers appear without restarting the app.
            if let Some(idx) = self.active_feed {
                if !self.fetching && !self.favourites_view {
                    let recheck_secs = (self.interval_min.max(60) * 60).min(6 * 3600);
                    let should_recheck = self
                        .last_feed_check
                        .map(|t| t.elapsed() >= Duration::from_secs(recheck_secs))
                        .unwrap_or(false);
                    if should_recheck {
                        let url = self.feed_library[idx].url.clone();
                        if url != LOCAL_SOURCE {
                            self.start_fetch(url);
                        }
                    }
                }
            }

            // In-app slideshow: only the preview changes; the desktop is left
            // alone. Respects the "Favourites only" filter via step().
            if self.slideshow_on && Instant::now() >= self.next_slide {
                if self.wallpapers.len() > 1 {
                    self.step(1);
                }
                self.next_slide =
                    Instant::now() + Duration::from_secs(self.slide_secs.max(2));
            }

            if self.auto_change && Instant::now() >= self.next_change && !self.wallpapers.is_empty() {
                if self.wallpapers.len() > 1 {
                    self.step(1);
                }
                self.apply_selected();
                self.reset_timer();
            }
        }
        ctx.request_repaint_after(if self.window_visible {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(1)
        });
    }

    // ------------------------------------------------------------------
    // Main window layout
    // ------------------------------------------------------------------

    /// Whether this wallpaper is the one currently on the desktop. Matches by
    /// address (exact, handles duplicate titles); older settings only have a
    /// title, so fall back to that.
    fn is_active_wallpaper(&self, wp: &Wallpaper) -> bool {
        match (&self.applied_url, &wp.url) {
            (Some(a), Some(u)) => a == u,
            _ => self.applied_title.as_deref() == Some(wp.title.as_str()),
        }
    }

    /// Name of the active gallery, as shown in the dropdown and the caption.
    fn current_gallery_name(&self) -> String {
        if self.favourites_view {
            return "Favourites".to_string();
        }
        self.active_feed
            .map(|i| {
                if self.feed_library[i].url == LOCAL_SOURCE {
                    format!("My images ({})", self.local_images.len())
                } else {
                    self.feed_library[i].name.clone()
                }
            })
            .unwrap_or_else(|| "No gallery".to_string())
    }

    /// The app logo as a texture, loaded once.
    fn ensure_logo_texture(&mut self, ctx: &egui::Context) -> TextureHandle {
        if self.logo_texture.is_none() {
            let icon = load_icon();
            let img = ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            self.logo_texture =
                Some(ctx.load_texture("app_logo_small", img, egui::TextureOptions::LINEAR));
        }
        self.logo_texture.as_ref().unwrap().clone()
    }

    /// Large preview card: the picture with overlay arrows, the
    /// "Preview · not your active wallpaper" tag and the caption.
    /// While nothing is loaded, an animated spinner keeps the same space.
    fn preview_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, height: Option<f32>) {
        let p = palette(ui);
        let preview_w = ui.available_width().max(160.0);
        // Fixed height in the one-column layout; 16:9 in the right panel.
        let preview_h = height.unwrap_or(preview_w * 9.0 / 16.0);
        let has_images = !self.wallpapers.is_empty();
        if has_images {
            self.selected = self.selected.min(self.wallpapers.len() - 1);
        }
        let loading_text = if self.fetching {
            match self.active_feed.and_then(|i| self.feed_library.get(i)) {
                Some(f) if f.url == LOCAL_SOURCE => "Loading your pictures…".to_string(),
                Some(f) => format!("Loading {}…", f.name),
                None => "Loading pictures…".to_string(),
            }
        } else {
            "No pictures to show yet".to_string()
        };

        if has_images {
            let tex = match self.preview_texture(ctx, self.selected) {
                Ok(tex) => tex,
                Err(e) => {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(preview_w, preview_h),
                        egui::Sense::hover(),
                    );
                    ui.painter()
                        .rect_filled(rect, egui::Rounding::same(10.0), p.card);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("Could not preview this picture: {e}"),
                        regular(13.0),
                        p.danger,
                    );
                    return;
                }
            };
            let title = self.wallpapers[self.selected].title.clone();
            let copyright = self.wallpapers[self.selected].copyright.clone();
            let gallery_name = self.current_gallery_name();
            let is_active = self.is_active_wallpaper(&self.wallpapers[self.selected]);

            // Center-crop the picture to the card.
            let tex_aspect = tex.size_vec2().x / tex.size_vec2().y.max(1.0);
            let slot_aspect = preview_w / preview_h;
            let (uw, uh) = if tex_aspect > slot_aspect {
                (slot_aspect / tex_aspect, 1.0)
            } else {
                (1.0, tex_aspect / slot_aspect)
            };
            let u0 = (1.0 - uw) / 2.0;
            let v0 = (1.0 - uh) / 2.0;
            let img = egui::Image::new((tex.id(), tex.size_vec2()))
                .uv(egui::Rect::from_min_max(
                    egui::pos2(u0, v0),
                    egui::pos2(u0 + uw, v0 + uh),
                ))
                .maintain_aspect_ratio(false)
                .fit_to_exact_size(egui::vec2(preview_w, preview_h))
                .rounding(10.0);
            let resp = ui.add(img);
            let rect = resp.rect;

            // Caption: soft dark gradient with title + gallery · copyright.
            paint_bottom_gradient(ui.painter(), rect, 96.0);
            ui.painter().text(
                egui::pos2(rect.left() + 16.0, rect.bottom() - 34.0),
                egui::Align2::LEFT_BOTTOM,
                title,
                semibold(20.0),
                Color32::WHITE,
            );
            let sub = if copyright.trim().is_empty() {
                gallery_name
            } else {
                format!("{gallery_name} · © {copyright}")
            };
            ui.painter().text(
                egui::pos2(rect.left() + 16.0, rect.bottom() - 14.0),
                egui::Align2::LEFT_BOTTOM,
                sub,
                regular(12.0),
                Color32::from_white_alpha(235),
            );

            // "Preview · not your active wallpaper" capsule, top-left.
            if !is_active {
                let galley = ui.painter().layout_no_wrap(
                    "Preview · not your active wallpaper".to_string(),
                    regular(12.0),
                    Color32::WHITE,
                );
                let tag = egui::Rect::from_min_size(
                    rect.left_top() + egui::vec2(10.0, 10.0),
                    galley.size() + egui::vec2(20.0, 10.0),
                );
                ui.painter()
                    .rect_filled(tag, tag.height() / 2.0, Color32::from_black_alpha(184));
                ui.painter()
                    .galley(tag.min + egui::vec2(10.0, 5.0), galley, Color32::WHITE);
            }

            // Round overlay arrows, 10 px from the edges.
            for (side, icon) in [(-1.0_f32, Icon::ChevronLeft), (1.0_f32, Icon::ChevronRight)] {
                let center = egui::pos2(
                    if side < 0.0 {
                        rect.left() + 30.0
                    } else {
                        rect.right() - 30.0
                    },
                    rect.center().y,
                );
                let circle = egui::Rect::from_center_size(center, egui::Vec2::splat(40.0));
                let ar = ui.interact(
                    circle,
                    egui::Id::new(("preview_arrow", side as i32)),
                    egui::Sense::click(),
                );
                let bg = if ar.hovered() {
                    Color32::from_black_alpha(195)
                } else {
                    Color32::from_black_alpha(166)
                };
                ui.painter().circle_filled(center, 20.0, bg);
                paint_icon(ui.painter(), icon, center, 20.0, Color32::WHITE);
                if ar.clicked() {
                    self.step(side as i64);
                }
            }
        } else {
            let (rect, _resp) = ui.allocate_exact_size(
                egui::vec2(preview_w, preview_h),
                egui::Sense::hover(),
            );
            ui.painter().rect_filled(rect, egui::Rounding::same(10.0), p.card);
            if self.fetching {
                // Animated loading indicator while the pictures arrive.
                let spinner_rect = egui::Rect::from_center_size(
                    rect.center() + egui::vec2(0.0, -12.0),
                    egui::vec2(42.0, 42.0),
                );
                egui::Spinner::new()
                    .size(42.0)
                    .color(p.accent)
                    .paint_at(ui, spinner_rect);
                ui.painter().text(
                    rect.center() + egui::vec2(0.0, 28.0),
                    egui::Align2::CENTER_CENTER,
                    loading_text,
                    regular(13.0),
                    p.secondary,
                );
                if let Some((done, total)) = self.fetch_progress {
                    if total > 0 {
                        let bar = egui::Rect::from_center_size(
                            rect.center() + egui::vec2(0.0, 54.0),
                            egui::vec2((preview_w * 0.55).clamp(140.0, 320.0), 6.0),
                        );
                        paint_progress_bar(ui.painter(), bar, done as f32 / total as f32, &p);
                        ui.painter().text(
                            rect.center() + egui::vec2(0.0, 72.0),
                            egui::Align2::CENTER_CENTER,
                            format!("{done} of {total}"),
                            regular(11.0),
                            p.secondary,
                        );
                    }
                }
            } else {
                // Nothing to show: a faded logo stands in for the picture.
                let tex = self.ensure_logo_texture(ctx);
                let side = 96.0_f32
                    .min(rect.height() * 0.3)
                    .min(rect.width() * 0.3);
                let image_rect = egui::Rect::from_center_size(
                    rect.center() + egui::vec2(0.0, -18.0),
                    egui::vec2(side, side),
                );
                ui.painter().image(
                    tex.id(),
                    image_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::from_white_alpha(150),
                );
                ui.painter().text(
                    rect.center() + egui::vec2(0.0, 64.0),
                    egui::Align2::CENTER_CENTER,
                    loading_text,
                    regular(13.0),
                    p.secondary,
                );
            }
        }
    }

    /// "Set as wallpaper" plus favourite and delete, then the explanation.
    /// `max_primary` keeps the main button from stretching (right panel).
    fn preview_actions(&mut self, ui: &mut egui::Ui, max_primary: Option<f32>) {
        let p = palette(ui);
        let has_images = !self.wallpapers.is_empty();
        let sel_url = if has_images {
            self.wallpapers[self.selected].url.clone()
        } else {
            None
        };
        let sel_is_fav = sel_url
            .as_deref()
            .map(|u| self.is_favorite(u))
            .unwrap_or(false);
        let width = ui.available_width();
        let gap = 8.0;
        let side = 36.0;
        let mut main_w = (width - 2.0 * (side + gap)).max(120.0);
        if let Some(max) = max_primary {
            main_w = main_w.min(max);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let apply =
                primary_button(ui, "Set as wallpaper", Icon::Monitor, main_w, has_images);
            if apply.clicked() {
                self.apply_selected();
                self.reset_timer();
            }
            let star = square_button(ui, Icon::Star(sel_is_fav), false, sel_url.is_some());
            if star.clicked() {
                self.toggle_favorite(self.selected);
            }
            if sel_url.is_none() {
                let _ = star.on_hover_text("This image has no address to save.");
            }
            let del = square_button(ui, Icon::Trash, true, has_images);
            if del.clicked() {
                self.delete_wallpaper(self.selected);
            }
        });
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("ℹ")
                    .font(regular(12.0))
                    .color(p.secondary),
            );
            ui.label(
                egui::RichText::new(
                    "Browsing previews does not change your desktop. Choose “Set as wallpaper” to apply.",
                )
                .font(regular(12.0))
                .color(p.secondary),
            );
        });
    }

    /// "Gallery" row: source dropdown, Add menu and the "…" menu.
    fn gallery_header(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        let p = palette(ui);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Gallery")
                    .font(regular(13.0))
                    .color(p.secondary),
            );
            let current_name = self.current_gallery_name();
            let drop_w =
                (ui.available_width() - 64.0 - 32.0 - 16.0 - 40.0 - 8.0).clamp(120.0, 240.0);
            let chosen = dropdown(
                ui,
                egui::Id::new("feed_dd"),
                drop_w,
                &current_name,
                |ui| {
                    let mut chosen = None;
                    for i in 0..self.feed_library.len() {
                        let name = self.feed_library[i].name.clone();
                        let label = if self.feed_library[i].url == LOCAL_SOURCE {
                            format!("My images ({})", self.local_images.len())
                        } else {
                            name
                        };
                        if ui
                            .selectable_label(self.active_feed == Some(i), label)
                            .clicked()
                        {
                            chosen = Some(i);
                        }
                    }
                    chosen
                },
            );
            if let Some(Some(i)) = chosen {
                if self
                    .feed_library
                    .get(i)
                    .map(|f| f.url == ALL_SOURCE)
                    .unwrap_or(false)
                {
                    // All Images asks first when some pictures are not cached;
                    // it sets gallery_chosen only once the switch happens.
                    self.request_all_images();
                } else {
                    // The person picked a gallery: stop defaulting to the first one.
                    self.gallery_chosen = true;
                    // Swap to this source right away (the loading placeholder
                    // keeps the layout steady). Its saved images are decoded on
                    // a worker thread and appear as they are ready, followed by
                    // the fresh feed.
                    self.open_gallery(Some(i));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let dots = dots_button(ui);
                let dots_id = egui::Id::new("gallery_dots");
                if dots.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(dots_id));
                }
                egui::popup::popup_below_widget(
                    ui,
                    dots_id,
                    &dots,
                    egui::popup::PopupCloseBehavior::CloseOnClick,
                    |ui| {
                        ui.set_min_width(170.0);
                        let can_remove = self
                            .active_feed
                            .and_then(|i| self.feed_library.get(i))
                            .map(|f| f.url != ALL_SOURCE)
                            .unwrap_or(false);
                        if ui
                            .add_enabled(
                                can_remove,
                                egui::Button::new("Remove gallery").frame(false),
                            )
                            .clicked()
                        {
                            if let Some(i) = self.active_feed {
                                let gone = self.feed_library.remove(i);
                                if gone.url == LOCAL_SOURCE {
                                    self.local_images.clear();
                                } else {
                                    remove_feed_cache(&gone.url);
                                }
                                // Fall back to the first gallery left (the
                                // default one), or to an empty list.
                                let next =
                                    if self.feed_library.is_empty() { None } else { Some(0) };
                                self.open_gallery(next);
                                self.say(format!(
                                    "Removed “{}” from the library.",
                                    gone.name
                                ));
                            }
                        }
                    },
                );
                ui.add_space(8.0);
                let add = add_button(ui);
                let add_id = egui::Id::new("gallery_add");
                if add.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(add_id));
                }
                egui::popup::popup_below_widget(
                    ui,
                    add_id,
                    &add,
                    egui::popup::PopupCloseBehavior::CloseOnClick,
                    |ui| {
                        ui.set_min_width(190.0);
                        if ui
                            .add(egui::Button::new("Pictures from this PC…").frame(false))
                            .clicked()
                        {
                            self.add_local_images();
                        }
                        if ui
                            .add(egui::Button::new("Feed (JSON URL)…").frame(false))
                            .clicked()
                        {
                            self.show_add_feed = true;
                            self.add_feed_focus_pending = true;
                        }
                    },
                );
                ui.add_space(8.0);
                let can_shuffle = self.wallpapers.len() >= 2;
                let shuffle = shuffle_button(ui, can_shuffle);
                let shuffle = if can_shuffle {
                    shuffle.on_hover_text("Shuffle gallery order")
                } else {
                    shuffle.on_hover_text("Need at least 2 pictures to shuffle.")
                };
                if shuffle.clicked() && can_shuffle {
                    self.shuffle_wallpapers();
                }
            });
        });
        if self.fetching {
            if let Some((done, total)) = self.fetch_progress {
                if total > 0 {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let text = if done >= total {
                            format!("Finishing {total} picture(s)…")
                        } else {
                            format!("Loading {} of {}…", done, total)
                        };
                        ui.label(
                            egui::RichText::new(text)
                                .font(regular(12.0))
                                .color(p.secondary),
                        );
                        ui.add_space(4.0);
                        let bar_w = ui.available_width().clamp(60.0, 420.0);
                        let (bar_rect, _) = ui.allocate_exact_size(
                            egui::vec2(bar_w, 6.0),
                            egui::Sense::hover(),
                        );
                        paint_progress_bar(
                            ui.painter(),
                            bar_rect,
                            done as f32 / total as f32,
                            &p,
                        );
                    });
                }
            }
        }
    }

    /// Filter chips + hint, then the thumbnail grid (3 rows max, thin
    /// overlay scroll bar).
    fn gallery_grid(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, wide: bool) {
        let p = palette(ui);
        ui.horizontal(|ui| {
            let total = self.wallpapers.len();
            // Across every gallery: what the Favourites view gathers.
            let fav_count = self.favorites.len();
            let items = [
                (
                    if self.favourites_view {
                        "Gallery".to_string()
                    } else {
                        format!("Gallery ({total})")
                    },
                    !self.favourites_view,
                ),
                (format!("Favourites ({fav_count})"), self.favourites_view),
            ];
            match segmented(ui, egui::Id::new("view_seg"), &items) {
                Some(0) => {
                    if self.favourites_view {
                        let idx = self.active_feed;
                        self.open_gallery(idx);
                    }
                }
                Some(1) => {
                    if !self.favourites_view {
                        self.open_favourites();
                    }
                }
                _ => {}
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new("Select a picture to preview")
                        .font(regular(12.0))
                        .color(p.secondary),
                );
            });
        });
        ui.add_space(6.0);

        let gap = 10.0_f32;
        // Margin around the cells so the selected outline (3 px stroke,
        // 2 px offset) is never clipped by the scroll area.
        let pad = 8.0_f32;
        let bar_w = ui.spacing().scroll.allocated_width();
        let inner_w = (ui.available_width() - bar_w - pad * 2.0).max(160.0);
        // One column: 3 fixed columns. Two panels: auto-fill with a 160 px
        // minimum, thumbnails in 16:10.
        let cols = if wide {
            (((inner_w + gap) / (160.0 + gap)).floor() as usize).clamp(1, 10)
        } else {
            3
        };
        let thumb_w = (inner_w - gap * (cols as f32 - 1.0)) / cols as f32;
        // Wallpapers are 16:9, so a 16:9 tile shows them whole; pictures with
        // another aspect are cropped (never stretched).
        let thumb_h = thumb_w * 9.0 / 16.0;
        let row_stride = thumb_h + gap;
        // Favourites whose link could not be loaded (dead link or offline)
        // are still listed as placeholders, so the count never lies.
        let missing: Vec<String> = if self.favourites_view && !self.fetching {
            let loaded: std::collections::HashSet<&str> = self
                .wallpapers
                .iter()
                .filter_map(|w| w.url.as_deref())
                .collect();
            self.favorites
                .iter()
                .filter(|u| {
                    let u = u.as_str();
                    !loaded.contains(u) && !self.is_hidden(u)
                })
                .take(MAX_FAVOURITES_SHOWN)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let items = self.wallpapers.len() + missing.len();
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("gallery_scroll")
            .scroll_bar_visibility(
                egui::containers::scroll_area::ScrollBarVisibility::AlwaysVisible,
            );
        if wide {
            // Fills the rest of the left panel and scrolls on its own.
            scroll = scroll.auto_shrink([false, false]);
        } else {
            // Exactly 3 rows tall (plus the padding), so no sliver of a 4th
            // row peeks out.
            scroll = scroll.max_height(row_stride * 3.0 - gap + pad);
        }
        if self.wallpapers.is_empty() && missing.is_empty() {
            let msg = if self.fetching {
                "Pictures will appear here one by one as they arrive…"
            } else if self.favourites_view {
                "No saved favourite pictures are available yet."
            } else {
                "No pictures to show."
            };
            ui.label(
                egui::RichText::new(msg)
                    .font(regular(12.0))
                    .color(p.secondary),
            );
            return;
        }
        // Only the rows on screen are laid out, so only their thumbnails are
        // turned into textures.
        let rows = (items + cols - 1) / cols;
        scroll.show_rows(ui, row_stride, rows, |ui, row_range| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
                // Room above the first row so the selected outline is not
                // clipped by the scroll viewport.
                ui.add_space(pad);
                for row in row_range {
                    let row_start = row * cols;
                    let row_end = (row_start + cols).min(items);
                    ui.horizontal(|ui| {
                        ui.add_space(pad);
                        for idx in row_start..row_end {
                            if idx >= self.wallpapers.len() {
                                let url = missing[idx - self.wallpapers.len()].clone();
                                self.missing_tile(ui, ctx, &url, thumb_w, thumb_h);
                                continue;
                            }
                            let tex = self.wallpapers[idx].thumb_texture(ctx, idx);
                            let tex_size = tex.size_vec2();
                            let title = self.wallpapers[idx].title.clone();
                            let is_fav = self.wallpapers[idx]
                                .url
                                .as_deref()
                                .map(|u| self.is_favorite(u))
                                .unwrap_or(false);
                            // Fill the tile, cropping (never stretching) when
                            // the picture has another aspect.
                            let tex_aspect = tex_size.x / tex_size.y.max(1.0);
                            let slot_aspect = thumb_w / thumb_h;
                            let (uw, uh) = if tex_aspect > slot_aspect {
                                (slot_aspect / tex_aspect, 1.0)
                            } else {
                                (1.0, tex_aspect / slot_aspect)
                            };
                            let u0 = (1.0 - uw) / 2.0;
                            let v0 = (1.0 - uh) / 2.0;
                            let uv_rect = egui::Rect::from_min_max(
                                egui::pos2(u0, v0),
                                egui::pos2(u0 + uw, v0 + uh),
                            );
                            let resp = ui.add(
                                egui::Image::new((tex.id(), egui::vec2(thumb_w, thumb_h)))
                                    .uv(uv_rect)
                                    .maintain_aspect_ratio(false)
                                    .rounding(8.0)
                                    .sense(egui::Sense::click()),
                            );
                            let rect = resp.rect;

                            ui.painter().rect_stroke(
                                rect,
                                8.0,
                                egui::Stroke::new(1.0_f32, p.border),
                            );
                            if idx == self.selected {
                                ui.painter().rect_stroke(
                                    rect.expand(3.5),
                                    11.0,
                                    egui::Stroke::new(3.0_f32, p.accent),
                                );
                            } else if resp.hovered() {
                                ui.painter().rect_stroke(
                                    rect.expand(1.0),
                                    9.0,
                                    egui::Stroke::new(1.5_f32, p.accent.gamma_multiply(0.7)),
                                );
                            }

                            // "Active" badge: this is the picture on the desktop.
                            if self.is_active_wallpaper(&self.wallpapers[idx]) {
                                let galley = ui.painter().layout_no_wrap(
                                    "Active".to_string(),
                                    semibold(11.0),
                                    p.on_accent,
                                );
                                let badge = egui::Rect::from_min_size(
                                    rect.left_top() + egui::vec2(6.0, 6.0),
                                    galley.size() + egui::vec2(26.0, 6.0),
                                );
                                ui.painter().rect_filled(
                                    badge,
                                    badge.height() / 2.0,
                                    p.accent,
                                );
                                paint_icon(
                                    ui.painter(),
                                    Icon::Check,
                                    egui::pos2(badge.left() + 9.0, badge.center().y),
                                    10.0,
                                    p.on_accent,
                                );
                                ui.painter().galley(
                                    egui::pos2(
                                        badge.left() + 16.0,
                                        badge.center().y - galley.size().y / 2.0,
                                    ),
                                    galley,
                                    p.on_accent,
                                );
                            }

                            if is_fav {
                                let badge =
                                    rect.right_top() + egui::vec2(-12.0, 10.0);
                                ui.painter().circle_filled(
                                    badge,
                                    9.0,
                                    Color32::from_black_alpha(150),
                                );
                                ui.painter().text(
                                    badge,
                                    egui::Align2::CENTER_CENTER,
                                    "★",
                                    egui::FontId::proportional(12.0),
                                    Color32::from_rgb(0xff, 0xd7, 0x5e),
                                );
                            }

                            let clicked = resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(&title)
                                .clicked();
                            if clicked {
                                self.selected = idx;
                                self.apply_selected();
                                self.reset_timer();
                            }
                        }
                    });
                }
            });
        });
    }

    /// Placeholder for a favourite whose link can't be loaded: keeps it
    /// visible (and removable) instead of silently dropping it.
    fn missing_tile(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        url: &str,
        w: f32,
        h: f32,
    ) {
        let p = palette(ui);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
        ui.painter()
            .rect(rect, 8.0, p.card, egui::Stroke::new(1.0_f32, p.border));
        let tex = self.ensure_logo_texture(ctx);
        let side = (h * 0.4).min(w * 0.26);
        ui.painter().image(
            tex.id(),
            egui::Rect::from_center_size(
                rect.center() - egui::vec2(0.0, h * 0.18),
                egui::vec2(side, side),
            ),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::from_white_alpha(110),
        );
        ui.painter().text(
            rect.center() + egui::vec2(0.0, h * 0.2),
            egui::Align2::CENTER_CENTER,
            favourite_title(url),
            regular(11.0),
            p.text,
        );
        ui.painter().text(
            rect.center() + egui::vec2(0.0, h * 0.36),
            egui::Align2::CENTER_CENTER,
            "Unavailable",
            regular(10.0),
            p.danger.gamma_multiply(0.8),
        );

        // A visible remove button, so a dead favourite is easy to clean up.
        let close = egui::Rect::from_center_size(
            rect.right_top() + egui::vec2(-12.0, 12.0),
            egui::vec2(18.0, 18.0),
        );
        let cresp = ui.interact(
            close,
            egui::Id::new(("missing_remove", url)),
            egui::Sense::click(),
        );
        ui.painter().circle_filled(
            close.center(),
            9.0,
            if cresp.hovered() { p.hover } else { p.card },
        );
        ui.painter()
            .circle_stroke(close.center(), 9.0, egui::Stroke::new(1.0_f32, p.border));
        let c = close.center();
        let s = 3.0;
        ui.painter().line_segment(
            [c + egui::vec2(-s, -s), c + egui::vec2(s, s)],
            egui::Stroke::new(1.4_f32, p.secondary),
        );
        ui.painter().line_segment(
            [c + egui::vec2(s, -s), c + egui::vec2(-s, s)],
            egui::Stroke::new(1.4_f32, p.secondary),
        );
        if cresp.clicked() {
            self.favorites.retain(|f| f != url);
        }

        let resp = resp.on_hover_text(
            "This saved link can't be loaded. Remove it with the × or right-click.",
        );
        resp.context_menu(|ui| {
            if ui.button("Remove from favourites").clicked() {
                self.favorites.retain(|f| f != url);
                ui.close_menu();
            }
        });
    }

    /// Two-panel layout for wide windows (≥ 880 px): the gallery (toolbar +
    /// its own scrolling grid) on the left, and a fixed 380 px panel on the
    /// right with the preview, actions and settings. The right panel never
    /// scrolls.
    fn wide_layout(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let p = palette(ui);
        let full = ui.available_rect_before_wrap();
        let right_w = 380.0_f32;
        let left_w = (full.width() - right_w).max(320.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, full.height()),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::Frame::none()
                        .inner_margin(egui::Margin {
                            left: 18.0,
                            right: 18.0,
                            top: 8.0,
                            bottom: 0.0,
                        })
                        .show(ui, |ui| {
                            self.gallery_header(ui, ctx);
                        });
                    egui::Frame::none()
                        .inner_margin(egui::Margin {
                            left: 18.0,
                            right: 18.0,
                            top: 4.0,
                            bottom: 8.0,
                        })
                        .show(ui, |ui| {
                            self.gallery_grid(ui, ctx, true);
                        });
                },
            );
            egui::Frame::none()
                .inner_margin(egui::Margin {
                    left: 20.0,
                    right: 20.0,
                    top: 8.0,
                    bottom: 8.0,
                })
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_w - 40.0, full.height()),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            self.preview_card(ui, ctx, None);
                            ui.add_space(8.0);
                            self.preview_actions(ui, Some(320.0));
                            ui.add_space(14.0);
                            self.settings_card(ui);
                        },
                    );
                });
        });
        // Divider between the two panels.
        ui.painter().vline(
            full.left() + left_w + 0.5,
            full.y_range(),
            egui::Stroke::new(1.0_f32, p.border),
        );
    }

    /// Bottom card: automatic change, fit/display and Windows startup.
    fn settings_card(&mut self, ui: &mut egui::Ui) {
        let outer = palette(ui);
        egui::Frame::none()
            .fill(outer.card)
            .stroke(egui::Stroke::new(1.0_f32, outer.border))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(16.0, 14.0))
            .show(ui, |ui| {
                let p = palette(ui);
                // Compact vertical rhythm inside the card.
                ui.spacing_mut().item_spacing.y = 4.0;
                // Row 1: automatic wallpaper change.
                ui.horizontal(|ui| {
                    let text_w = (ui.available_width() - 52.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(text_w);
                        ui.label(
                            egui::RichText::new("Change wallpaper automatically")
                                .font(semibold(14.0))
                                .color(p.text),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new("Rotates through the selected gallery")
                                .font(regular(12.0))
                                .color(p.secondary),
                        );
                    });
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if toggle_switch(ui, &mut self.auto_change).changed() {
                                self.reset_timer();
                            }
                        },
                    );
                });
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
                // Row 2: interval.
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Interval")
                            .font(regular(13.0))
                            .color(p.text),
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let interval_before = self.interval_min;
                            let current = INTERVALS
                                .iter()
                                .find(|(m, _)| *m == self.interval_min)
                                .map(|(_, l)| *l)
                                .unwrap_or("Once a day");
                            dropdown(
                                ui,
                                egui::Id::new("interval_dd"),
                                130.0,
                                current,
                                |ui| {
                                    for (mins, label) in INTERVALS {
                                        if ui
                                            .selectable_label(
                                                self.interval_min == *mins,
                                                *label,
                                            )
                                            .clicked()
                                        {
                                            self.interval_min = *mins;
                                        }
                                    }
                                },
                            );
                            if self.interval_min != interval_before {
                                self.reset_timer();
                            }
                        },
                    );
                });
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
                // Row 3: fit.
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Fit")
                            .font(regular(13.0))
                            .color(p.text),
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            dropdown(ui, egui::Id::new("fit_dd"), 130.0, self.fit.label(), |ui| {
                                for f in WallpaperFit::ALL {
                                    if ui.selectable_label(self.fit == f, f.label()).clicked() {
                                        self.fit = f;
                                    }
                                }
                            });
                        },
                    );
                });
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
                // Row 4: display (which monitor "Set as wallpaper" targets).
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Display")
                            .font(regular(13.0))
                            .color(p.text),
                    );
                    let display_text = self
                        .display_target
                        .and_then(|i| self.monitors.get(i))
                        .map(|m| m.label.clone())
                        .unwrap_or_else(|| "All displays".to_string());
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            dropdown(
                                ui,
                                egui::Id::new("display_dd"),
                                150.0,
                                &display_text,
                                |ui| {
                                    // Re-scan every time the list is opened so a
                                    // monitor plugged in later shows up without a
                                    // "Detect" button.
                                    self.monitors = list_monitors();
                                    if let Some(t) = self.display_target {
                                        if t >= self.monitors.len() {
                                            self.display_target = None;
                                        }
                                    }
                                    if ui
                                        .selectable_label(
                                            self.display_target.is_none(),
                                            "All displays",
                                        )
                                        .clicked()
                                    {
                                        self.display_target = None;
                                    }
                                    let labels: Vec<String> = self
                                        .monitors
                                        .iter()
                                        .map(|m| m.label.clone())
                                        .collect();
                                    for (i, label) in labels.into_iter().enumerate() {
                                        if ui
                                            .selectable_label(
                                                self.display_target == Some(i),
                                                label,
                                            )
                                            .clicked()
                                        {
                                            self.display_target = Some(i);
                                        }
                                    }
                                    if self.monitors.len() <= 1 {
                                        ui.label(
                                            egui::RichText::new("One monitor detected")
                                                .small()
                                                .color(p.secondary),
                                        );
                                    }
                                },
                            );
                        },
                    );
                });
                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);
                // Row 3: start with Windows.
                ui.horizontal(|ui| {
                    let text_w = (ui.available_width() - 52.0).max(120.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(text_w);
                        ui.label(
                            egui::RichText::new("Start with Windows")
                                .font(semibold(14.0))
                                .color(p.text),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new(
                                "Runs in the system tray and refreshes the wallpaper at sign-in",
                            )
                            .font(regular(12.0))
                            .color(p.secondary),
                        );
                    });
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let mut sw = self.start_with_windows;
                            if toggle_switch(ui, &mut sw).changed() {
                                self.start_with_windows = sw;
                                match set_run_at_startup(&current_exe(), sw) {
                                    Ok(()) => {
                                        self.say(if sw {
                                            "Will start with Windows and refresh the wallpaper at every sign-in."
                                        } else {
                                            "Removed from Windows startup."
                                        });
                                    }
                                    Err(e) => {
                                        self.start_with_windows = !sw;
                                        self.say(e);
                                    }
                                }
                            }
                        },
                    );
                });
            });
    }

    /// Bottom bar: last status message, Undo and History.
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = palette(ui);
        let full = ui.max_rect();
        ui.painter().hline(
            full.x_range(),
            full.top(),
            egui::Stroke::new(1.0_f32, p.border),
        );
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 40.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add_space(18.0);
                let last = self.log.last().cloned().unwrap_or_default();
                // Reserve room for Undo / History (and the update badge) on
                // the right so a long status message is truncated instead of
                // running under them.
                let right_w = if self.update_available.is_some() {
                    310.0_f32
                } else {
                    200.0
                }
                .min(ui.available_width() * 0.6);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width() - right_w, 24.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        let (icon_rect, _) = ui.allocate_exact_size(
                            egui::vec2(14.0, 14.0),
                            egui::Sense::hover(),
                        );
                        paint_icon(
                            ui.painter(),
                            Icon::Check,
                            icon_rect.center(),
                            14.0,
                            p.text,
                        );
                        ui.add_space(10.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&last)
                                    .font(regular(12.0))
                                    .color(p.text),
                            )
                            .truncate(),
                        )
                        .on_hover_text(last);
                    },
                );
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.add_space(18.0);
                        // Version tag, small and muted, in the corner.
                        ui.label(
                            egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                                .font(regular(11.0))
                                .color(p.secondary),
                        );
                        ui.add_space(14.0);
                        // History: plain secondary text with a chevron.
                        let font = regular(12.0);
                        let galley = ui.painter().layout_no_wrap(
                            "History".to_string(),
                            font,
                            p.secondary,
                        );
                        let w = galley.size().x + 16.0;
                        let (rect, resp) = ui.allocate_exact_size(
                            egui::vec2(w, 24.0),
                            egui::Sense::click(),
                        );
                        ui.painter().galley(
                            egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
                            galley,
                            p.secondary,
                        );
                        paint_icon(
                            ui.painter(),
                            Icon::ChevronRight,
                            egui::pos2(rect.right() - 5.0, rect.center().y),
                            9.0,
                            p.secondary,
                        );
                        let popup_id = egui::Id::new("history_popup");
                        if resp.clicked() {
                            ui.memory_mut(|m| m.toggle_popup(popup_id));
                        }
                        egui::popup::popup_above_or_below_widget(
                            ui,
                            popup_id,
                            &resp,
                            egui::AboveOrBelow::Above,
                            egui::popup::PopupCloseBehavior::CloseOnClick,
                            |ui| {
                                ui.set_min_width(220.0);
                                let hist: Vec<String> = self
                                    .apply_history
                                    .iter()
                                    .rev()
                                    .take(8)
                                    .cloned()
                                    .collect();
                                if hist.is_empty() {
                                    ui.label("Nothing applied yet.");
                                }
                                for key in hist {
                                    let found = self.wallpapers.iter().position(|w| {
                                        w.url.as_deref() == Some(key.as_str())
                                    });
                                    let label = found
                                        .map(|i| self.wallpapers[i].title.clone())
                                        .unwrap_or(key);
                                    if ui
                                        .add_enabled(
                                            found.is_some(),
                                            egui::Button::new(label).frame(false),
                                        )
                                        .clicked()
                                    {
                                        if let Some(idx) = found {
                                            self.selected = idx;
                                            self.apply_selected();
                                            self.reset_timer();
                                        }
                                    }
                                }
                            },
                        );
                        ui.add_space(12.0);
                        // Undo: accent semibold text, no box.
                        let can_undo = self.apply_history.len() >= 2;
                        let undo = ui.add_enabled(
                            can_undo,
                            egui::Button::new(
                                egui::RichText::new("Undo")
                                    .font(semibold(12.0))
                                    .color(p.accent),
                            )
                            .frame(false),
                        );
                        if undo.clicked() {
                            self.undo_apply();
                        }
                        // Update badge: "Update v0.2.0", opens the release page.
                        if let Some(info) = &self.update_available {
                            let galley = ui.painter().layout_no_wrap(
                                format!("Update {}", info.tag),
                                semibold(12.0),
                                p.accent,
                            );
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(galley.size().x + 20.0, 22.0),
                                egui::Sense::click(),
                            );
                            if resp.hovered() {
                                ui.painter().rect_filled(rect, 11.0, p.hover);
                            }
                            ui.painter().galley(
                                egui::pos2(
                                    rect.left() + 10.0,
                                    rect.center().y - galley.size().y / 2.0,
                                ),
                                galley,
                                p.accent,
                            );
                            let resp = resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "A newer version is available (this build is v{}). Click to open the release page.",
                                    env!("CARGO_PKG_VERSION")
                                ));
                            if resp.clicked() {
                                open_url(&info.url);
                            }
                            ui.add_space(12.0);
                        }
                    },
                );
            },
        );
    }

    /// The Add-a-feed dialog, drawn as a modal inside the window: dimmed
    /// background, centred 440 px card, focus kept inside (Tab cycles, Esc
    /// closes, Enter adds when possible).
    fn add_feed_modal(&mut self, ctx: &egui::Context) {
        if !self.show_add_feed {
            return;
        }
        let dark = ctx.style().visuals.dark_mode;
        let p = Palette::of(dark);

        // Dim the app and block pointer input behind the dialog.
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("add_feed_dim"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_black_alpha(if dark { 140 } else { 97 }),
                );
            });

        // Background check of the URL, debounced while typing.
        let url = self.new_source_url.trim().to_string();
        if url != self.feed_check_url {
            self.feed_check_url = url.clone();
            self.feed_check = None;
            self.feed_check_rx = None;
            self.feed_check_due =
                if url.starts_with("http://") || url.starts_with("https://") {
                    Some(Instant::now() + Duration::from_millis(450))
                } else {
                    None
                };
        }
        let mut checked = None;
        if let Some((u, rx)) = &self.feed_check_rx {
            match rx.try_recv() {
                Ok(res) => checked = Some((u.clone(), res)),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    checked = Some((u.clone(), Err("The check stopped.".to_string())))
                }
            }
        }
        if let Some((u, res)) = checked {
            if u == self.feed_check_url {
                self.feed_check = Some(res);
            }
            self.feed_check_rx = None;
        }
        if let Some(due) = self.feed_check_due {
            if Instant::now() >= due && self.feed_check_rx.is_none() {
                self.feed_check_due = None;
                let (tx, rx) = channel();
                self.feed_check_rx = Some((url.clone(), rx));
                check_feed_url(url, tx);
            }
        }

        let found = match &self.feed_check {
            Some(Ok(n)) => Some(*n),
            _ => None,
        };
        let can_add = !self.new_source_name.trim().is_empty() && found.is_some();
        let mut do_add = false;
        let mut do_close = false;

        egui::Area::new(egui::Id::new("add_feed_dialog"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let mut r_name: Option<egui::Response> = None;
                let mut r_url: Option<egui::Response> = None;
                let mut r_cancel: Option<egui::Response> = None;
                let mut r_add: Option<egui::Response> = None;
                let mut r_close: Option<egui::Response> = None;

                egui::Frame::none()
                    .fill(p.card)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .rounding(10.0)
                    .shadow(egui::epaint::Shadow {
                        offset: egui::vec2(0.0, 16.0),
                        blur: 48.0,
                        spread: 0.0,
                        color: Color32::from_black_alpha(89),
                    })
                    .show(ui, |ui| {
                        ui.set_width(440.0);
                        egui::Frame::none()
                            .inner_margin(egui::Margin {
                                left: 20.0,
                                right: 20.0,
                                top: 16.0,
                                bottom: 16.0,
                            })
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    let (icon_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(36.0, 36.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(icon_rect, 8.0, p.accent);
                                    draw_rss(ui.painter(), icon_rect, p.on_accent);
                                    ui.add_space(10.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new("Add a feed")
                                                .font(semibold(18.0))
                                                .color(p.text),
                                        );
                                        ui.label(
                                            egui::RichText::new(
                                                "Get wallpapers from an online source.",
                                            )
                                            .font(regular(12.0))
                                            .color(p.secondary),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            r_close = Some(icon_x_button(ui));
                                        },
                                    );
                                });
                                ui.add_space(12.0);
                                ui.label(
                                    egui::RichText::new("Feed name")
                                        .font(semibold(13.0))
                                        .color(p.text),
                                );
                                ui.add_space(4.0);
                                r_name = Some(dialog_input(
                                    ui,
                                    &mut self.new_source_name,
                                    "My wallpapers",
                                ));
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new("JSON URL")
                                        .font(semibold(13.0))
                                        .color(p.text),
                                );
                                ui.add_space(4.0);
                                r_url = Some(dialog_input(
                                    ui,
                                    &mut self.new_source_url,
                                    "https://example.com/wallpapers.json",
                                ));
                                ui.add_space(5.0);
                                ui.label(
                                    egui::RichText::new(
                                        "Must be a link to a .json file. We check it before adding.",
                                    )
                                    .font(regular(12.0))
                                    .color(p.secondary),
                                );
                                if let Some(res) = &self.feed_check {
                                    ui.add_space(3.0);
                                    match res {
                                        Ok(n) => {
                                            ui.horizontal(|ui| {
                                                let (r, _) = ui.allocate_exact_size(
                                                    egui::vec2(12.0, 12.0),
                                                    egui::Sense::hover(),
                                                );
                                                paint_icon(
                                                    ui.painter(),
                                                    Icon::Check,
                                                    r.center(),
                                                    12.0,
                                                    p.success,
                                                );
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "Feed found · {n} pictures"
                                                    ))
                                                    .font(regular(12.0))
                                                    .color(p.success),
                                                );
                                            });
                                        }
                                        Err(e) => {
                                            ui.label(
                                                egui::RichText::new(e)
                                                    .font(regular(12.0))
                                                    .color(p.danger),
                                            );
                                        }
                                    }
                                } else if self.feed_check_rx.is_some()
                                    || self.feed_check_due.is_some()
                                {
                                    ui.add_space(3.0);
                                    ui.label(
                                        egui::RichText::new("Checking the link…")
                                            .font(regular(12.0))
                                            .color(p.secondary),
                                    );
                                }
                            });
                        ui.separator();
                        egui::Frame::none()
                            .fill(p.bg)
                            .rounding(egui::Rounding {
                                nw: 0.0,
                                ne: 0.0,
                                sw: 10.0,
                                se: 10.0,
                            })
                            .inner_margin(egui::Margin::symmetric(20.0, 14.0))
                            .show(ui, |ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        r_add = Some(
                                            ui.add_enabled_ui(can_add, |ui| {
                                                text_button(ui, "Add to library", true)
                                            })
                                            .inner,
                                        );
                                        ui.add_space(8.0);
                                        r_cancel = Some(text_button(ui, "Cancel", false));
                                    },
                                );
                            });
                    });

                // Button clicks close the dialog or add the feed.
                if r_close.as_ref().map(|r| r.clicked()).unwrap_or(false) {
                    do_close = true;
                }
                if r_cancel.as_ref().map(|r| r.clicked()).unwrap_or(false) {
                    do_close = true;
                }
                if can_add && r_add.as_ref().map(|r| r.clicked()).unwrap_or(false) {
                    do_add = true;
                }

                // Focus: starts on the name field, Tab/Shift+Tab cycle through
                // the dialog's widgets only.
                let widgets = [&r_name, &r_url, &r_cancel, &r_add, &r_close];
                if self.add_feed_focus_pending {
                    if let Some(r) = &r_name {
                        r.request_focus();
                    }
                    self.add_feed_focus_pending = false;
                }
                for (i, r) in widgets.iter().enumerate() {
                    if let Some(r) = r {
                        if r.has_focus() {
                            self.dialog_focus = i;
                        }
                    }
                }
                let tab = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab));
                let back = ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab));
                if tab || back {
                    let n = widgets.len();
                    self.dialog_focus = if tab {
                        (self.dialog_focus + 1) % n
                    } else {
                        (self.dialog_focus + n - 1) % n
                    };
                    if let Some(r) = widgets[self.dialog_focus] {
                        r.request_focus();
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    do_close = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) && can_add {
                    do_add = true;
                }
            });

        if do_add {
            let url = self.new_source_url.trim().to_string();
            let name = self.new_source_name.trim().to_string();
            if self.feed_library.iter().any(|f| f.url == url) {
                self.say("That URL is already in the library.");
            } else {
                self.feed_library.push(FeedSource {
                    name: name.clone(),
                    url: url.clone(),
                });
                // Keep the virtual All Images gallery in its last slot.
                ensure_all_feed_last(&mut self.feed_library);
                self.active_feed = self.feed_library.iter().position(|f| f.url == url);
                self.favourites_view = false;
                self.persist(self.cur_window_size);
                self.say(format!("Added “{name}” to the library."));
                self.start_fetch(url);
                do_close = true;
            }
        }
        if do_close {
            self.show_add_feed = false;
            self.new_source_name.clear();
            self.new_source_url.clear();
            self.feed_check_url.clear();
            self.feed_check = None;
            self.feed_check_rx = None;
            self.feed_check_due = None;
        }
    }

    /// Confirmation shown when All Images contains pictures that are not
    /// cached yet: dimmed background, centred card with the count and
    /// approximate size, and Download all / Cancel.
    fn all_images_modal(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &self.all_images_prompt else {
            return;
        };
        let total = prompt.total;
        let missing = prompt.missing;
        let approx_mb = prompt.approx_bytes as f64 / (1024.0 * 1024.0);
        let dark = ctx.style().visuals.dark_mode;
        let p = Palette::of(dark);

        // Dim the app and block pointer input behind the dialog.
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("all_images_dim"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_black_alpha(if dark { 140 } else { 97 }),
                );
            });

        let mut do_confirm = false;
        let mut do_cancel = false;
        egui::Area::new(egui::Id::new("all_images_dialog"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                let mut r_confirm: Option<egui::Response> = None;
                let mut r_cancel: Option<egui::Response> = None;
                egui::Frame::none()
                    .fill(p.card)
                    .stroke(egui::Stroke::new(1.0_f32, p.border))
                    .rounding(10.0)
                    .shadow(egui::epaint::Shadow {
                        offset: egui::vec2(0.0, 16.0),
                        blur: 48.0,
                        spread: 0.0,
                        color: Color32::from_black_alpha(89),
                    })
                    .show(ui, |ui| {
                        ui.set_width(440.0);
                        egui::Frame::none()
                            .inner_margin(egui::Margin {
                                left: 20.0,
                                right: 20.0,
                                top: 16.0,
                                bottom: 16.0,
                            })
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    let (icon_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(36.0, 36.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(icon_rect, 8.0, p.accent);
                                    draw_download_icon(ui.painter(), icon_rect, p.on_accent);
                                    ui.add_space(10.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new("Download all images")
                                                .font(semibold(18.0))
                                                .color(p.text),
                                        );
                                        ui.label(
                                            egui::RichText::new(
                                                "All Images combines every gallery in one list.",
                                            )
                                            .font(regular(12.0))
                                            .color(p.secondary),
                                        );
                                    });
                                });
                                ui.add_space(12.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "All Images contains {total} pictures (±{approx_mb:.1} MB). Download all pictures now?"
                                    ))
                                    .font(regular(14.0))
                                    .color(p.text),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{missing} of {total} pictures are not saved yet; the rest come from the cache."
                                    ))
                                    .font(regular(12.0))
                                    .color(p.secondary),
                                );
                            });
                        ui.separator();
                        egui::Frame::none()
                            .fill(p.bg)
                            .rounding(egui::Rounding {
                                nw: 0.0,
                                ne: 0.0,
                                sw: 10.0,
                                se: 10.0,
                            })
                            .inner_margin(egui::Margin::symmetric(20.0, 14.0))
                            .show(ui, |ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        r_confirm = Some(text_button(ui, "Download all", true));
                                        ui.add_space(8.0);
                                        r_cancel = Some(text_button(ui, "Cancel", false));
                                    },
                                );
                            });
                    });
                if r_confirm.as_ref().map(|r| r.clicked()).unwrap_or(false) {
                    do_confirm = true;
                }
                if r_cancel.as_ref().map(|r| r.clicked()).unwrap_or(false) {
                    do_cancel = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    do_cancel = true;
                }
            });

        if do_confirm {
            self.all_images_prompt = None;
            self.gallery_chosen = true;
            if let Some(idx) = self.feed_library.iter().position(|f| f.url == ALL_SOURCE) {
                self.open_gallery(Some(idx));
            }
        } else if do_cancel {
            // Cancel keeps the current gallery untouched.
            self.all_images_prompt = None;
        }
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        if self.screenshot_path.is_none() {
            return;
        }
        self.frames_drawn += 1;
        ctx.request_repaint();
        // Wait until the window actually reports the requested size.
        if self.screenshot_hold {
            let r = ctx.screen_rect();
            let want = screenshot_size();
            if (r.width() - want[0]).abs() < 1.0 && (r.height() - want[1]).abs() < 1.0 {
                self.screenshot_hold = false;
            } else {
                self.frames_drawn = 0;
                return;
            }
        }
        // Wait for the gallery to finish loading: downloads take longer than
        // the frame budget. Never hang on a broken feed: stop waiting at the
        // deadline and take the shot with whatever arrived.
        if self.fetching
            && self
                .screenshot_deadline
                .map(|d| Instant::now() < d)
                .unwrap_or(false)
        {
            return;
        }
        if self.frames_drawn >= 120 && !self.screenshot_requested {
            self.screenshot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        if self.screenshot_requested {
            let events = ctx.input(|i| i.events.clone());
            for ev in events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    let path = self.screenshot_path.clone().unwrap();
                    let size = image.size;
                    let mut png = image::RgbaImage::new(size[0] as u32, size[1] as u32);
                    for (x, y, c) in png.enumerate_pixels_mut() {
                        let p = image[(x as usize, y as usize)];
                        *c = image::Rgba([p.r(), p.g(), p.b(), p.a()]);
                    }
                    let _ = png.save(&path);
                    std::process::exit(0);
                }
            }
        }
    }
}

impl eframe::App for DailyDesktop {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.retired_textures.clear();
        // eframe shows the window after its first paint even when it was
        // created hidden (its post_rendering calls set_visible(true)). When
        // launched silently at sign-in, hide it again for a few frames so it
        // really stays in the tray.
        if self.hide_frames > 0 {
            self.hide_frames -= 1;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        if self.show_add_feed || self.all_images_prompt.is_some() {
            // The modal owns the input: don't let the page scroll behind it.
            ctx.input_mut(|i| {
                i.raw_scroll_delta = egui::Vec2::ZERO;
                i.smooth_scroll_delta = egui::Vec2::ZERO;
            });
        }
        if let Some(hwnd) = self.caption_hwnd {
            clear_caption_style(hwnd);
        }
        self.ensure_tray();
        self.poll_tray(ctx);
        self.poll_net(ctx);
        self.poll_update_check();

        // Monitors are listed once, on first use, for per-monitor wallpapers.
        if !self.monitors_loaded {
            self.monitors = list_monitors();
            self.monitors_loaded = true;
            if let Some(t) = self.display_target {
                if t >= self.monitors.len() {
                    self.display_target = None;
                }
            }
        }

        // Frameless window: the edges are our own resize handles. The native
        // caption is stripped above, but the thick frame stays so the OS can
        // perform the resize once we tell it which edge was grabbed.
        if self.screenshot_path.is_none()
            && !ctx.input(|i| i.viewport().maximized.unwrap_or(false))
        {
            let screen = ctx.screen_rect();
            if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                if let Some(dir) = edge_at(pos, screen) {
                    ctx.set_cursor_icon(resize_cursor(dir));
                    if ctx.input(|i| i.pointer.primary_pressed()) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
                    }
                }
            }
        }

        // Apply the saved window size once, after the window has been shown for
        // the first time (issuing it in the constructor hid the window here).
        if let Some(size) = self.restore_size.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                size[0], size[1],
            )));
        }

        // Keep the window on the monitor: the OS may open a tall window partly
        // below the screen (its default placement ignores the final size).
        // Shrink to the monitor if needed, then centre it once.
        if !self.screen_positioned && self.screenshot_path.is_none() {
            if let Some(mon) = ctx.input(|i| i.viewport().monitor_size) {
                if mon.x > 1.0 && mon.y > 1.0 {
                    let margin = 16.0;
                    let w = self.cur_window_size[0].min(mon.x - margin);
                    let h = self.cur_window_size[1].min(mon.y - margin);
                    if w != self.cur_window_size[0] || h != self.cur_window_size[1] {
                        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                            egui::vec2(w, h),
                        ));
                    }
                    let x = ((mon.x - w) / 2.0).max(0.0);
                    let y = ((mon.y - h) / 2.0).max(0.0);
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(
                        egui::pos2(x, y),
                    ));
                    self.screen_positioned = true;
                }
            }
        }

        // Load the saved feed before `startup_refresh` runs so overdue startup
        // refreshes apply the configured feed. Both the
        // saved cache and the fresh download are read on a worker thread, so
        // the window appears instantly and fills in as pictures arrive.
        if let Some(url) = self.deferred_feed.take() {
            self.clear_wallpapers();
            self.list_source = url.clone();
            self.selected = 0;
            if url == LOCAL_SOURCE {
                // Local pictures are read from disk on a worker thread; there
                // is no cache to show first.
                self.start_fetch(url);
            } else {
                self.start_fetch_with_cache(url);
            }
        }

        self.startup_refresh();
        self.maybe_auto_change(ctx);
        self.handle_screenshot(ctx);
        self.tick(ctx);

        // The X button hides the window to the tray instead of quitting.
        if self.screenshot_path.is_none() && !self.quit_requested {
            let close = ctx.input(|i| i.viewport().close_requested());
            if close && self.window_visible {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.hide_to_tray(ctx);
            }
        }

        let dark = ctx.style().visuals.dark_mode;
        let mut style = (*ctx.style()).clone();
        style.visuals = app_visuals(dark);
        style.text_styles = text_styles();
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 4.0);
        // Thin overlay scroll bars everywhere (no thick solid bar inside the
        // gallery grid).
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        ctx.set_style(style);

        // The small logo shown in the title bar (the exe icon comes from
        // build.rs separately) and used as the empty-preview placeholder.
        let _ = self.ensure_logo_texture(ctx);

        egui::TopBottomPanel::top("top_bar")
            .frame(egui::Frame::none().fill(ctx.style().visuals.panel_fill))
            .show(ctx, |ui| {
                let p = palette(ui);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 44.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(14.0);
                        if let Some(tex) = &self.logo_texture {
                            let (r, _) = ui.allocate_exact_size(
                                egui::vec2(20.0, 20.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().image(
                                tex.id(),
                                r,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                Color32::WHITE,
                            );
                        }
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new("Wonderful Indonesia Wallpaper")
                                .font(semibold(13.0))
                                .color(p.text),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let close = window_button(ui, WinButton::Close);
                                let maximized =
                                    ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                                let max = window_button(
                                    ui,
                                    if maximized {
                                        WinButton::Restore
                                    } else {
                                        WinButton::Maximize
                                    },
                                );
                                let min = window_button(ui, WinButton::Minimize);
                                if min.clicked() {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                                }
                                if max.clicked() {
                                    toggle_maximized(ctx);
                                }
                                if close.clicked() {
                                    if self.screenshot_path.is_some() {
                                        self.quit_requested = true;
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    } else {
                                        self.hide_to_tray(ctx);
                                    }
                                }
                                let _ = min.on_hover_text("Minimize");
                                let _ = max
                                    .on_hover_text(if maximized { "Restore" } else { "Maximize" });
                                let _ =
                                    close.on_hover_text("Close (keeps running in the tray)");

                                // 1x16 separator, then the theme toggle.
                                ui.add_space(12.0);
                                let (sep, _) = ui.allocate_exact_size(
                                    egui::vec2(1.0, 16.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(sep, 0.0, p.border);
                                ui.add_space(12.0);

                                let (btn_rect, btn_resp) = ui.allocate_exact_size(
                                    egui::vec2(40.0, 32.0),
                                    egui::Sense::click(),
                                );
                                if btn_resp.hovered() {
                                    ui.painter().rect_filled(btn_rect, 6.0, p.hover);
                                }
                                draw_theme_icon(ui, self.theme_mode, btn_rect, p.text, p.bg);

                                let next_mode = self.theme_mode.next();
                                let tip = format!(
                                    "Theme: {} (click for {}, right-click to choose)",
                                    self.theme_mode.label(),
                                    next_mode.label()
                                );
                                let btn_resp = btn_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(tip);
                                if btn_resp.clicked() {
                                    self.theme_mode = next_mode;
                                    ctx.set_theme(self.theme_mode.as_egui());
                                    self.persist(self.cur_window_size);
                                }
                                btn_resp.context_menu(|ui| {
                                    for mode in
                                        [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark]
                                    {
                                        if ui
                                            .selectable_label(
                                                self.theme_mode == mode,
                                                mode.label(),
                                            )
                                            .clicked()
                                        {
                                            self.theme_mode = mode;
                                            ctx.set_theme(self.theme_mode.as_egui());
                                            self.persist(self.cur_window_size);
                                            ui.close_menu();
                                        }
                                    }
                                });
                            },
                        );
                    },
                );

            // The caption row drags the window everywhere left of the window
            // controls, so buttons keep working normally. The controls take
            // 203 px on the right (3x46 buttons + theme 40 + separator/spaces).
            let bar_rect = ui.min_rect();
            let drag_right = (bar_rect.right() - 206.0).max(bar_rect.left() + 60.0);
            let drag_rect = egui::Rect::from_min_max(
                bar_rect.min,
                egui::pos2(drag_right, bar_rect.bottom()),
            );
            let drag = ui.interact(
                drag_rect,
                egui::Id::new("window_drag"),
                egui::Sense::click_and_drag(),
            );

            if drag.drag_started()
                && !ctx.input(|i| i.viewport().maximized.unwrap_or(false))
            {
                let pointer = ctx.input(|i| i.pointer.interact_pos());
                let screen = ctx.screen_rect();
                let near_edge = pointer
                    .map(|p| edge_at(p, screen).is_some())
                    .unwrap_or(false);
                if !near_edge {
                    let pos = ctx.input(|i| i.pointer.interact_pos());
                    if let Some(pos) = pos {
                        // `pos` is already local to the window: that is the
                        // grab offset inside the window.
                        self.drag_grab = Some(pos.to_vec2());
                    }
                }
            }
            if drag.dragged() {
                if let Some(off) = self.drag_grab {
                    let outer = ctx.input(|i| i.viewport().outer_rect);
                    let pos = ctx.input(|i| i.pointer.interact_pos());
                    if let (Some(outer), Some(pos)) = (outer, pos) {
                        // Move the window ourselves instead of handing the drag
                        // to the OS (the modal move loop froze the app here).
                        let target = outer.min + pos.to_vec2() - off;
                        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(target));
                    }
                }
            } else {
                self.drag_grab = None;
            }
            if drag.double_clicked() {
                toggle_maximized(ctx);
            }
        });

        egui::TopBottomPanel::bottom("bottom_bar")
            .frame(egui::Frame::none().fill(ctx.style().visuals.panel_fill))
            .show(ctx, |ui| {
                self.status_bar(ui);
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(ctx.style().visuals.panel_fill))
            .show(ctx, |ui| {
                if ui.available_width() >= 880.0 {
                    // Wide window: gallery on the left, fixed panel on the right.
                    self.wide_layout(ui, ctx);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("main_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            egui::Frame::none()
                                .inner_margin(egui::Margin::symmetric(18.0, 6.0))
                                .show(ui, |ui| {
                                    self.preview_card(ui, ctx, Some(262.0));
                                    ui.add_space(6.0);
                                    self.preview_actions(ui, None);
                                    ui.add_space(8.0);
                                    self.gallery_header(ui, ctx);
                                    ui.add_space(4.0);
                                    self.gallery_grid(ui, ctx, false);
                                    ui.add_space(6.0);
                                    self.settings_card(ui);
                                });
                        });
                }
            });

        // Add-a-feed and All Images confirmation dialogs.
        self.add_feed_modal(ctx);
        self.all_images_modal(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_merged_yogyakarta_gallery() {
        let raw = include_str!("../../Gallery/03 Borobudur - Yogyakarta - Prambanan.json");
        let v: serde_json::Value = serde_json::from_str(raw).expect("valid json");
        let entries = parse_feed_entries(&v).expect("parsed entries");
        assert_eq!(entries.len(), 11);
        assert_eq!(entries[0].title, "Sunrise - Borobudur 04");
        assert_eq!(entries[2].title, "Pengrajin Wayang Imogiri");
        assert_eq!(entries[2].copyright, "Fikry Aulia Rahman");
        assert_eq!(entries[10].title, "Warungboto");
        assert_eq!(entries[10].copyright, "Fikry Aulia Rahman");
        assert!(entries.iter().all(|e| e
            .url
            .starts_with("https://iqbalidol.github.io/Daily-Wallpaper/Gallery/Images/Borobudur%20-%20Yogyakarta%20-%20Prambanan/")));
    }

    #[test]
    fn bundled_galleries_have_fifty_unique_pictures() {
        let mut seen = std::collections::HashSet::new();
        for (_, bytes) in PAYLOAD_FEEDS.iter() {
            let v: serde_json::Value =
                serde_json::from_slice(bytes).expect("valid bundled gallery json");
            for e in parse_feed_entries(&v).expect("parsed entries") {
                assert!(seen.insert(e.url.clone()), "duplicate url {}", e.url);
            }
        }
        assert_eq!(seen.len(), 50);
    }

    /// Exercises the real per-monitor COM call by re-applying the picture
    /// that is already on monitor 0, so the desktop looks unchanged.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs a desktop session"]
    fn per_monitor_wallpaper_call_works() {
        use windows::core::HSTRING;
        let dw = desktop_wallpaper().expect("IDesktopWallpaper");
        unsafe {
            let count = dw.GetMonitorDevicePathCount().expect("monitor count");
            assert!(count > 0, "no monitors reported");
            let device = dw
                .GetMonitorDevicePathAt(0)
                .expect("monitor path")
                .to_string()
                .expect("device string");
            let device_h = HSTRING::from(device.clone());
            let current = dw.GetWallpaper(&device_h).expect("get wallpaper");
            let current_path = current.to_string().unwrap_or_default();
            if current_path.is_empty() {
                eprintln!("no wallpaper set on monitor 0; nothing to re-apply");
                return;
            }
            let pos = dw.GetPosition().expect("get position");
            let fit = match pos.0 {
                4 => WallpaperFit::Fill,
                3 => WallpaperFit::Fit,
                2 => WallpaperFit::Stretch,
                1 => WallpaperFit::Tile,
                _ => WallpaperFit::Center,
            };
            set_monitor_wallpaper(&device, std::path::Path::new(&current_path), fit)
                .expect("per-monitor wallpaper call");
            println!("per-monitor call ok on {device} ({count} monitor(s))");
        }
    }

    #[test]
    fn detects_image_extensions() {
        assert_eq!(extension_of(&[0xFF, 0xD8, 0xFF, 0xE0]), "jpg");
        assert_eq!(extension_of(b"\x89PNG\r\n\x1a\nxxxx"), "png");
        assert_eq!(extension_of(b"RIFF1234WEBPxxxx"), "webp");
    }

    #[test]
    fn compares_versions_like_releases() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("0.1.0-beta.2"), Some((0, 1, 0)));
        assert_eq!(parse_version("not-a-version"), None);
        assert!(version_is_newer("v0.2.0", "0.1.0"));
        assert!(version_is_newer("v1.0.0", "0.9.9"));
        assert!(!version_is_newer("v0.1.0", "0.1.0"));
        assert!(!version_is_newer("v0.0.9", "0.1.0"));
        assert!(!version_is_newer("garbage", "0.1.0"));
    }
}
