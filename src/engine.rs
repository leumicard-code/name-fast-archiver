use anyhow::{anyhow, bail, Context, Result};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use walkdir::WalkDir;
use zip::write::FileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const BUFFER_CAPACITY: usize = 128 * 1024;
const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(40);
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Format {
    TarZstd,
    SevenZ,
    Zip,
    TarGz,
    TarXz,
    Tar,
    Zstd,
    Xz,
}

pub const ALL_FORMATS: [Format; 8] = [
    Format::TarZstd,
    Format::SevenZ,
    Format::Zip,
    Format::TarGz,
    Format::TarXz,
    Format::Tar,
    Format::Zstd,
    Format::Xz,
];

impl Format {
    pub fn from_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        if name.ends_with(".tar.zst") || name.ends_with(".tar.zstd") {
            Some(Self::TarZstd)
        } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
            Some(Self::TarGz)
        } else if name.ends_with(".tar.xz") || name.ends_with(".txz") {
            Some(Self::TarXz)
        } else if name.ends_with(".7z") {
            Some(Self::SevenZ)
        } else if name.ends_with(".tar") {
            Some(Self::Tar)
        } else if name.ends_with(".zip") {
            Some(Self::Zip)
        } else if name.ends_with(".zst") || name.ends_with(".zstd") {
            Some(Self::Zstd)
        } else if name.ends_with(".xz") {
            Some(Self::Xz)
        } else {
            None
        }
    }

    pub fn from_magic(path: &Path) -> Option<Self> {
        let mut file = File::open(path).ok()?;
        let mut buf = [0u8; 265];
        let n = file.read(&mut buf).ok()?;
        let header = &buf[..n];

        if header.starts_with(&[0x50, 0x4B, 0x03, 0x04])
            || header.starts_with(&[0x50, 0x4B, 0x05, 0x06])
            || header.starts_with(&[0x50, 0x4B, 0x07, 0x08])
        {
            Some(Self::Zip)
        } else if header.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
            Some(Self::SevenZ)
        } else if header.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
            Some(Self::Zstd)
        } else if header.starts_with(&[0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00]) {
            Some(Self::Xz)
        } else if header.len() >= 262 && &header[257..262] == b"ustar" {
            Some(Self::Tar)
        } else {
            None
        }
    }

    pub fn detect(path: &Path) -> Option<Self> {
        Self::from_path(path).or_else(|| Self::from_magic(path))
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarZstd => "tar.zst",
            Self::Zstd => "zst",
            Self::SevenZ => "7z",
            Self::TarXz => "tar.xz",
            Self::Xz => "xz",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::TarZstd => "tar.zst  (Ultra-Fast Zstandard)",
            Self::SevenZ => "7z  (High Ratio LZMA)",
            Self::Zip => "zip  (Universal Cross-Platform)",
            Self::TarGz => "tar.gz  (Standard Gzip)",
            Self::TarXz => "tar.xz  (Maximum XZ Ratio)",
            Self::Tar => "tar  (Uncompressed Container)",
            Self::Zstd => "zst  (Single-File Zstandard)",
            Self::Xz => "xz  (Single-File XZ)",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::TarZstd => "TAR.ZST",
            Self::SevenZ => "7Z",
            Self::Zip => "ZIP",
            Self::TarGz => "TAR.GZ",
            Self::TarXz => "TAR.XZ",
            Self::Tar => "TAR",
            Self::Zstd => "ZST",
            Self::Xz => "XZ",
        }
    }

    pub fn is_single_stream(self) -> bool {
        matches!(self, Self::Zstd | Self::Xz)
    }

    pub fn supports_level(self) -> bool {
        !matches!(self, Self::Tar | Self::SevenZ)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum ConflictPolicy {
    Overwrite,
    Skip,
    AutoRename,
    Error,
}

impl ConflictPolicy {
    pub fn label(self) -> &'static str {
        match self {
            Self::Overwrite => "Overwrite existing",
            Self::Skip => "Skip existing",
            Self::AutoRename => "Auto-rename",
            Self::Error => "Stop on conflict",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProgressInfo {
    pub items_done: usize,
    pub items_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current_name: String,
}

impl ProgressInfo {
    pub fn fraction(&self) -> Option<f64> {
        if self.bytes_total > 0 {
            Some((self.bytes_done as f64 / self.bytes_total as f64).clamp(0.0, 1.0))
        } else if self.items_total > 0 {
            Some((self.items_done as f64 / self.items_total as f64).clamp(0.0, 1.0))
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub size: Option<u64>,
    pub compressed: Option<u64>,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
pub struct BrowserRow {
    pub name: String,
    pub full_path: String,
    pub size: Option<u64>,
    pub compressed: Option<u64>,
    pub is_dir: bool,
    #[allow(dead_code)]
    pub child_count: usize,
    pub kind_label: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum IconKind {
    Folder,
    Archive,
    Code,
    Image,
    Media,
    Document,
    File,
}

pub fn icon_kind_for_entry(name: &str, is_dir: bool) -> IconKind {
    if is_dir {
        return IconKind::Folder;
    }
    let lower = name.to_lowercase();
    if lower.ends_with(".tar.zst")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".txz")
    {
        return IconKind::Archive;
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    match ext {
        "zip" | "7z" | "tar" | "zst" | "zstd" | "xz" | "gz" | "bz2" | "rar" | "iso" | "jar"
        | "apk" | "whl" => IconKind::Archive,
        "rs" | "c" | "cc" | "cpp" | "h" | "hpp" | "py" | "js" | "ts" | "tsx" | "jsx" | "go"
        | "java" | "kt" | "sh" | "bash" | "fish" | "toml" | "yaml" | "yml" | "json" | "xml"
        | "html" | "css" | "scss" | "wgsl" | "glsl" | "sql" | "cmake" => IconKind::Code,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "bmp" | "ico" | "tga" | "tiff" => {
            IconKind::Image
        }
        "mp3" | "flac" | "wav" | "ogg" | "opus" | "aac" | "m4a" | "mp4" | "mkv" | "webm"
        | "avi" | "mov" => IconKind::Media,
        "pdf" | "txt" | "md" | "markdown" | "rst" | "doc" | "docx" | "odt" | "csv" | "log"
        | "ini" | "conf" | "license" => IconKind::Document,
        _ => IconKind::File,
    }
}

pub fn kind_label_for_entry(name: &str, is_dir: bool) -> String {
    if is_dir {
        return "File folder".to_string();
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_uppercase());
    match ext {
        Some(e) if !e.is_empty() => format!("{e} File"),
        _ => "File".to_string(),
    }
}

pub fn format_size(bytes: u64) -> String {
    const K: u64 = 1024;
    const M: u64 = K * 1024;
    const G: u64 = M * 1024;
    if bytes >= G {
        format!("{:.2} GB", bytes as f64 / G as f64)
    } else if bytes >= M {
        format!("{:.2} MB", bytes as f64 / M as f64)
    } else if bytes >= K {
        format!("{:.1} KB", bytes as f64 / K as f64)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_opt_size(bytes: Option<u64>) -> String {
    match bytes {
        Some(b) => format_size(b),
        None => "—".to_string(),
    }
}

pub fn ratio_percent_value(size: Option<u64>, compressed: Option<u64>) -> Option<f64> {
    match (size, compressed) {
        (Some(s), Some(c)) if s > 0 => {
            let saved = (1.0 - (c as f64 / s as f64)) * 100.0;
            Some(saved.clamp(-99.0, 100.0))
        }
        _ => None,
    }
}

pub fn ratio_percent_text(size: Option<u64>, compressed: Option<u64>) -> String {
    match ratio_percent_value(size, compressed) {
        Some(saved) => format!("{saved:.0}%"),
        None => "—".to_string(),
    }
}

pub fn normalize_entry_path(raw: &str) -> String {
    raw.replace('\\', "/")
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect::<Vec<_>>()
        .join("/")
}

#[derive(Default)]
struct FolderAgg {
    size: u64,
    has_known_size: bool,
    compressed: u64,
    has_known_compressed: bool,
    has_unknown_compressed: bool,
    child_files: usize,
}

/// Builds an Explorer-friendly list for `current_dir` (empty string = archive root).
/// When `search_query` is non-empty, returns matching entries across the entire archive.
pub fn build_directory_view(
    entries: &[Entry],
    current_dir: &str,
    search_query: &str,
) -> Vec<BrowserRow> {
    let query = search_query.trim().to_lowercase();
    if !query.is_empty() {
        let mut seen = HashSet::new();
        let mut matches = Vec::new();
        for e in entries {
            let norm = normalize_entry_path(&e.path);
            if norm.is_empty() || !seen.insert((norm.clone(), e.is_dir)) {
                continue;
            }
            if norm.to_lowercase().contains(&query) {
                let name = norm.rsplit('/').next().unwrap_or(&norm).to_string();
                matches.push(BrowserRow {
                    kind_label: kind_label_for_entry(&name, e.is_dir),
                    name: norm.clone(),
                    full_path: norm,
                    size: e.size,
                    compressed: e.compressed,
                    is_dir: e.is_dir,
                    child_count: 0,
                });
            }
        }
        matches.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        return matches;
    }

    let prefix = normalize_entry_path(current_dir);
    let mut folders: BTreeMap<String, FolderAgg> = BTreeMap::new();
    let mut files: Vec<BrowserRow> = Vec::new();
    let mut seen_files: HashSet<String> = HashSet::new();

    for e in entries {
        let norm = normalize_entry_path(&e.path);
        if norm.is_empty() {
            continue;
        }

        let rel = if prefix.is_empty() {
            norm.as_str()
        } else if let Some(rest) = norm.strip_prefix(&prefix) {
            if let Some(stripped) = rest.strip_prefix('/') {
                stripped
            } else {
                continue;
            }
        } else {
            continue;
        };

        if rel.is_empty() {
            continue;
        }

        if let Some((head, tail)) = rel.split_once('/') {
            let full_folder = if prefix.is_empty() {
                head.to_string()
            } else {
                format!("{prefix}/{head}")
            };
            let agg = folders.entry(full_folder).or_default();
            if !tail.is_empty() && !e.is_dir {
                agg.child_files += 1;
                if let Some(sz) = e.size {
                    agg.size = agg.size.saturating_add(sz);
                    agg.has_known_size = true;
                }
                if let Some(comp) = e.compressed {
                    agg.compressed = agg.compressed.saturating_add(comp);
                    agg.has_known_compressed = true;
                } else {
                    agg.has_unknown_compressed = true;
                }
            }
        } else if e.is_dir {
            let full_folder = if prefix.is_empty() {
                rel.to_string()
            } else {
                format!("{prefix}/{rel}")
            };
            folders.entry(full_folder).or_default();
        } else if seen_files.insert(norm.clone()) {
            files.push(BrowserRow {
                kind_label: kind_label_for_entry(rel, false),
                name: rel.to_string(),
                full_path: norm,
                size: e.size,
                compressed: e.compressed,
                is_dir: false,
                child_count: 0,
            });
        }
    }

    let mut rows: Vec<BrowserRow> = folders
        .into_iter()
        .map(|(full_path, agg)| {
            let name = full_path.rsplit('/').next().unwrap_or(&full_path).to_string();
            let kind_label = if agg.child_files > 0 {
                format!(
                    "Folder ({} file{})",
                    agg.child_files,
                    if agg.child_files == 1 { "" } else { "s" }
                )
            } else {
                "Empty folder".to_string()
            };
            let compressed = if agg.has_known_compressed && !agg.has_unknown_compressed {
                Some(agg.compressed)
            } else {
                None
            };
            let size = if agg.has_known_size || agg.child_files == 0 {
                Some(agg.size)
            } else {
                None
            };
            BrowserRow {
                name,
                full_path,
                size,
                compressed,
                is_dir: true,
                child_count: agg.child_files,
                kind_label,
            }
        })
        .collect();

    files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    rows.extend(files);
    rows
}

pub fn compression_level_description(format: Format, level: i32) -> String {
    if !format.supports_level() {
        return match format {
            Format::Tar => "Uncompressed container".to_string(),
            Format::SevenZ => "Default LZMA preset".to_string(),
            _ => "Default".to_string(),
        };
    }
    let level = level.clamp(0, 19);
    let mapped = compression_level(format, level);
    let tier = match level {
        0 => "Store / Fastest",
        1..=4 => "Fast",
        5..=9 => "Balanced",
        10..=15 => "High",
        _ => {
            if matches!(format, Format::Xz | Format::TarXz) {
                "Ultra (High RAM!)"
            } else {
                "Ultra"
            }
        }
    };
    format!("Lv.{level} ({tier} • native {mapped})")
}

fn compression_level(format: Format, level: i32) -> u32 {
    let level = level.clamp(0, 19) as u32;
    match format {
        Format::Zstd | Format::TarZstd => level.clamp(1, 19),
        Format::Zip | Format::TarGz | Format::Xz | Format::TarXz => {
            ((level as f64 / 19.0) * 9.0).round() as u32
        }
        _ => 5,
    }
}

pub fn collect_input_stats_with_cancel(paths: &[PathBuf], cancel: &AtomicBool) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    for path in paths {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Ok(meta) = fs::symlink_metadata(path) {
            if meta.is_file() {
                files += 1;
                bytes = bytes.saturating_add(meta.len());
            } else if meta.is_dir() {
                for entry in WalkDir::new(path).follow_links(false).into_iter().flatten() {
                    if cancel.load(Ordering::Relaxed) {
                        return (files, bytes);
                    }
                    if entry.file_type().is_file() {
                        if let Ok(m) = entry.metadata() {
                            files += 1;
                            bytes = bytes.saturating_add(m.len());
                        }
                    }
                }
            }
        }
    }
    (files, bytes)
}

#[derive(Clone, Debug)]
struct SourceItem {
    full_path: PathBuf,
    archive_rel: PathBuf,
    is_dir: bool,
    size: u64,
}

fn collect_source_items(paths: &[&Path], cancel: &AtomicBool) -> Result<Vec<SourceItem>> {
    let mut result = Vec::new();
    let mut seen_sources = HashSet::new();
    let mut seen_archive_paths = HashSet::new();

    for path in paths {
        check_cancel(cancel)?;
        let metadata = fs::symlink_metadata(path)
            .with_context(|| format!("Cannot access: {}", path.display()))?;

        if metadata.file_type().is_symlink() {
            bail!("Symlinks are not supported as inputs: {}", path.display());
        }

        if metadata.is_file() {
            let canonical = path
                .canonicalize()
                .with_context(|| format!("Cannot resolve: {}", path.display()))?;
            if seen_sources.insert(canonical.clone()) {
                let name = path.file_name().context("Invalid file name")?;
                let rel = PathBuf::from(name);
                let norm = normalize_entry_path(&rel.to_string_lossy());
                if !seen_archive_paths.insert(norm.clone()) {
                    bail!(
                        "Duplicate archive path '{norm}' (from {}). Place conflicting files in separate folders.",
                        path.display()
                    );
                }
                result.push(SourceItem {
                    full_path: canonical,
                    archive_rel: rel,
                    is_dir: false,
                    size: metadata.len(),
                });
            }
        } else if metadata.is_dir() {
            let root = path
                .canonicalize()
                .with_context(|| format!("Cannot resolve: {}", path.display()))?;
            let base = root.parent().unwrap_or(&root);

            let mut dir_entries: Vec<(PathBuf, PathBuf)> = Vec::new();
            let mut non_empty_dirs: HashSet<PathBuf> = HashSet::new();

            for item in WalkDir::new(&root).follow_links(false) {
                check_cancel(cancel)?;
                let entry = item.with_context(|| format!("Failed to scan: {}", path.display()))?;
                if entry.file_type().is_symlink() {
                    continue;
                }

                let full = entry.path().to_path_buf();
                let relative = full
                    .strip_prefix(base)
                    .context("Failed to create archive-relative path")?
                    .to_path_buf();
                if relative.as_os_str().is_empty() {
                    continue;
                }

                if entry.file_type().is_dir() {
                    dir_entries.push((full, relative));
                } else if entry.file_type().is_file() {
                    if !seen_sources.insert(full.clone()) {
                        continue;
                    }
                    let norm = normalize_entry_path(&relative.to_string_lossy());
                    if !seen_archive_paths.insert(norm.clone()) {
                        bail!(
                            "Duplicate archive path '{norm}' (from {}).",
                            full.display()
                        );
                    }
                    let mut p = relative.parent();
                    while let Some(anc) = p {
                        if anc.as_os_str().is_empty() {
                            break;
                        }
                        non_empty_dirs.insert(anc.to_path_buf());
                        p = anc.parent();
                    }
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    result.push(SourceItem {
                        full_path: full,
                        archive_rel: relative,
                        is_dir: false,
                        size,
                    });
                }
            }

            // Preserve empty directories
            for (full, relative) in dir_entries {
                if !non_empty_dirs.contains(&relative) && seen_sources.insert(full.clone()) {
                    let norm = normalize_entry_path(&relative.to_string_lossy());
                    if seen_archive_paths.insert(norm) {
                        result.push(SourceItem {
                            full_path: full,
                            archive_rel: relative,
                            is_dir: true,
                            size: 0,
                        });
                    }
                }
            }
        } else {
            bail!("Unsupported input type: {}", path.display());
        }
    }

    Ok(result)
}

fn ensure_output_not_input(items: &[SourceItem], output: &Path) -> Result<()> {
    if output.exists() {
        let out = output
            .canonicalize()
            .with_context(|| format!("Cannot resolve output: {}", output.display()))?;
        if items.iter().any(|it| it.full_path == out) {
            bail!("Output archive cannot overwrite one of its input files");
        }
    } else if let (Some(parent), Some(name)) = (output.parent(), output.file_name()) {
        if let Ok(parent) = parent.canonicalize() {
            let candidate = parent.join(name);
            if items.iter().any(|it| it.full_path == candidate) {
                bail!("Output archive conflicts with an input file");
            }
        }
    }
    Ok(())
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        bail!("Operation cancelled by user");
    }
    Ok(())
}

struct ProgressReporter<'a, F>
where
    F: Fn(&ProgressInfo),
{
    info: ProgressInfo,
    last_emit: Instant,
    cb: &'a F,
}

impl<'a, F> ProgressReporter<'a, F>
where
    F: Fn(&ProgressInfo),
{
    fn new(items_total: usize, bytes_total: u64, cb: &'a F) -> Self {
        Self {
            info: ProgressInfo {
                items_done: 0,
                items_total,
                bytes_done: 0,
                bytes_total,
                current_name: String::new(),
            },
            last_emit: Instant::now() - PROGRESS_MIN_INTERVAL,
            cb,
        }
    }

    fn set_item(&mut self, items_done: usize, name: &str) {
        self.info.items_done = items_done;
        self.info.current_name.clear();
        self.info.current_name.push_str(name);
        self.maybe_emit(true);
    }

    fn add_bytes(&mut self, delta: u64) {
        self.info.bytes_done = self.info.bytes_done.saturating_add(delta);
        self.maybe_emit(false);
    }

    fn set_bytes(&mut self, bytes_done: u64) {
        self.info.bytes_done = bytes_done;
        self.maybe_emit(false);
    }

    fn maybe_emit(&mut self, force: bool) {
        let now = Instant::now();
        if force || now.duration_since(self.last_emit) >= PROGRESS_MIN_INTERVAL {
            self.last_emit = now;
            (self.cb)(&self.info);
        }
    }

    fn finish(&mut self) {
        if self.info.bytes_total > 0 {
            self.info.bytes_done = self.info.bytes_total;
        }
        if self.info.items_total > 0 {
            self.info.items_done = self.info.items_total;
        }
        (self.cb)(&self.info);
    }
}

struct CancelCountingReader<'a, R: Read> {
    inner: R,
    cancel: &'a AtomicBool,
    bytes_read: Arc<AtomicU64>,
}

impl<'a, R: Read> Read for CancelCountingReader<'a, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Operation cancelled by user",
            ));
        }
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.bytes_read.fetch_add(n as u64, Ordering::Relaxed);
        }
        Ok(n)
    }
}

struct CancelCallbackReader<'a, R: Read, F: FnMut(u64)> {
    inner: R,
    cancel: &'a AtomicBool,
    on_bytes: F,
}

impl<'a, R: Read, F: FnMut(u64)> Read for CancelCallbackReader<'a, R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Operation cancelled by user",
            ));
        }
        let n = self.inner.read(buf)?;
        if n > 0 {
            (self.on_bytes)(n as u64);
        }
        Ok(n)
    }
}

fn copy_with_cancel<R, W, F>(
    reader: &mut R,
    writer: &mut W,
    cancel: &AtomicBool,
    mut on_bytes: F,
) -> io::Result<u64>
where
    R: Read + ?Sized,
    W: Write + ?Sized,
    F: FnMut(u64),
{
    let mut buf = vec![0u8; BUFFER_CAPACITY];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Operation cancelled by user",
            ));
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        total = total.saturating_add(n as u64);
        on_bytes(n as u64);
    }
    Ok(total)
}

fn unique_temp_path(output: &Path) -> Result<PathBuf> {
    let file_name = output.file_name().context("Output path has no file name")?;
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    Ok(output.with_file_name(format!(
        ".{}.{}.{}.partial",
        file_name.to_string_lossy(),
        std::process::id(),
        seq
    )))
}

fn finalize_temp_file(temp: &Path, output: &Path) -> Result<()> {
    match fs::rename(temp, output) {
        Ok(()) => Ok(()),
        Err(first_err) => {
            if !output.exists() {
                let _ = fs::remove_file(temp);
                return Err(first_err)
                    .with_context(|| format!("Cannot finalize archive: {}", output.display()));
            }
            // Safe replacement with rollback (especially needed on Windows)
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let fname = output
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "archive".to_string());
            let backup = output.with_file_name(format!(".{fname}.{}.{seq}.bak", std::process::id()));
            fs::rename(output, &backup)
                .with_context(|| format!("Cannot replace existing output: {}", output.display()))?;
            match fs::rename(temp, output) {
                Ok(()) => {
                    let _ = fs::remove_file(&backup);
                    Ok(())
                }
                Err(rename_err) => {
                    let _ = fs::rename(&backup, output);
                    let _ = fs::remove_file(temp);
                    Err(rename_err)
                        .with_context(|| format!("Cannot finalize archive: {}", output.display()))
                }
            }
        }
    }
}

pub fn compress_with_cancel<F>(
    inputs: &[&Path],
    output: &Path,
    format: Format,
    level: i32,
    cancel: &AtomicBool,
    on_progress: F,
) -> Result<()>
where
    F: Fn(&ProgressInfo),
{
    if inputs.is_empty() {
        bail!("No input paths selected");
    }
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Cannot create output directory: {}", parent.display()))?;
        }
    }

    let items = collect_source_items(inputs, cancel)?;
    if items.is_empty() {
        bail!("No files or folders found in the selected input paths");
    }
    ensure_output_not_input(&items, output)?;

    let total_bytes: u64 = items.iter().map(|i| i.size).sum();
    let mut reporter = ProgressReporter::new(items.len(), total_bytes, &on_progress);

    let temp = unique_temp_path(output)?;
    let _ = fs::remove_file(&temp);

    let result = match format {
        Format::Zip => create_zip(&items, &temp, level, cancel, &mut reporter),
        Format::Tar | Format::TarGz | Format::TarXz | Format::TarZstd => {
            create_tar(&items, &temp, format, level, cancel, &mut reporter)
        }
        Format::SevenZ => create_7z(&items, &temp, cancel, &mut reporter),
        Format::Zstd => create_zstd(&items, &temp, level, cancel, &mut reporter),
        Format::Xz => create_xz(&items, &temp, level, cancel, &mut reporter),
    };

    if let Err(err) = result {
        let _ = fs::remove_file(&temp);
        if cancel.load(Ordering::Relaxed) {
            bail!("Operation cancelled by user");
        }
        return Err(err);
    }

    finalize_temp_file(&temp, output)?;
    reporter.finish();
    Ok(())
}

struct SelectionFilter {
    exact: HashSet<String>,
    prefixes: Vec<String>,
}

impl SelectionFilter {
    fn from_slice(selected: Option<&[String]>) -> Option<Self> {
        let sel = selected?;
        if sel.is_empty() {
            return None;
        }
        let mut exact = HashSet::with_capacity(sel.len());
        let mut prefixes = Vec::with_capacity(sel.len());
        for p in sel {
            let norm = normalize_entry_path(p);
            if !norm.is_empty() {
                prefixes.push(format!("{norm}/"));
                exact.insert(norm);
            }
        }
        if exact.is_empty() {
            None
        } else {
            Some(Self { exact, prefixes })
        }
    }

    fn matches(&self, entry_path: &str) -> bool {
        let norm = normalize_entry_path(entry_path);
        self.exact.contains(&norm) || self.prefixes.iter().any(|pref| norm.starts_with(pref))
    }
}

fn filter_matches(filter: Option<&SelectionFilter>, entry_path: &str) -> bool {
    match filter {
        None => true,
        Some(f) => f.matches(entry_path),
    }
}

pub fn extract_with_options<F>(
    archive: &Path,
    dest: &Path,
    selected: Option<&[String]>,
    policy: ConflictPolicy,
    cancel: &AtomicBool,
    on_progress: F,
) -> Result<usize>
where
    F: Fn(&ProgressInfo),
{
    let format = Format::detect(archive).context("Unsupported or unrecognized archive format")?;
    fs::create_dir_all(dest)?;
    let dest = dest
        .canonicalize()
        .context("Cannot resolve extraction directory")?;
    let filter = SelectionFilter::from_slice(selected);

    let res = match format {
        Format::Zip => extract_zip(archive, &dest, filter.as_ref(), policy, cancel, &on_progress),
        Format::Tar | Format::TarGz | Format::TarXz | Format::TarZstd => extract_tar(
            archive,
            &dest,
            format,
            filter.as_ref(),
            policy,
            cancel,
            &on_progress,
        ),
        Format::SevenZ => extract_7z(archive, &dest, filter.as_ref(), policy, cancel, &on_progress),
        Format::Zstd | Format::Xz => {
            extract_single_stream(archive, &dest, format, policy, cancel, &on_progress)
        }
    };

    if res.is_err() && cancel.load(Ordering::Relaxed) {
        bail!("Operation cancelled by user");
    }
    res
}

#[allow(dead_code)]
pub fn list_archive(path: &Path) -> Result<Vec<Entry>> {
    let cancel = AtomicBool::new(false);
    list_archive_with_cancel(path, &cancel, |_| {})
}

pub fn list_archive_with_cancel<F>(
    path: &Path,
    cancel: &AtomicBool,
    on_progress: F,
) -> Result<Vec<Entry>>
where
    F: Fn(&ProgressInfo),
{
    let format = Format::detect(path).context("Unsupported or unrecognized archive format")?;
    let res = match format {
        Format::Zip => list_zip(path, cancel, &on_progress),
        Format::Tar | Format::TarGz | Format::TarXz | Format::TarZstd => {
            list_tar(path, format, cancel, &on_progress)
        }
        Format::SevenZ => list_7z(path, cancel),
        Format::Zstd | Format::Xz => {
            check_cancel(cancel)?;
            let compressed_len = fs::metadata(path).map(|m| m.len()).ok();
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("output")
                .to_string();
            Ok(vec![Entry {
                path: stem,
                size: None,
                compressed: compressed_len,
                is_dir: false,
            }])
        }
    };
    if res.is_err() && cancel.load(Ordering::Relaxed) {
        bail!("Operation cancelled by user");
    }
    res
}

pub fn test_archive<F>(path: &Path, cancel: &AtomicBool, on_progress: F) -> Result<(usize, u64)>
where
    F: Fn(&ProgressInfo),
{
    let format = Format::detect(path).context("Unsupported or unrecognized archive format")?;
    let res = match format {
        Format::Zip => {
            let mut zip =
                ZipArchive::new(BufReader::with_capacity(BUFFER_CAPACITY, File::open(path)?))?;
            let total_items = zip.len();
            let mut total_bytes = 0u64;
            for i in 0..total_items {
                if let Ok(e) = zip.by_index(i) {
                    if !e.is_dir() {
                        total_bytes = total_bytes.saturating_add(e.size());
                    }
                }
            }
            let mut reporter = ProgressReporter::new(total_items, total_bytes, &on_progress);
            let mut checked = 0usize;
            let mut bytes = 0u64;
            for i in 0..total_items {
                check_cancel(cancel)?;
                let mut entry = zip.by_index(i)?;
                let name = entry.name().to_owned();
                reporter.set_item(i + 1, &name);
                if !entry.is_dir() {
                    let copied = copy_with_cancel(&mut entry, &mut io::sink(), cancel, |n| {
                        reporter.add_bytes(n);
                    })?;
                    bytes = bytes.saturating_add(copied);
                }
                checked += 1;
            }
            reporter.finish();
            Ok((checked, bytes))
        }
        Format::Tar | Format::TarGz | Format::TarXz | Format::TarZstd => {
            let archive_size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let counter = Arc::new(AtomicU64::new(0));
            let reader = open_tar_reader(path, format, cancel, Arc::clone(&counter))?;
            let mut archive = tar::Archive::new(reader);
            let mut reporter = ProgressReporter::new(0, archive_size, &on_progress);
            let mut checked = 0usize;
            let mut bytes = 0u64;

            for item in archive.entries()? {
                check_cancel(cancel)?;
                let mut entry = item?;
                let name = entry.path()?.to_string_lossy().into_owned();
                checked += 1;
                reporter.set_bytes(counter.load(Ordering::Relaxed));
                reporter.set_item(checked, &name);
                if entry.header().entry_type().is_file() {
                    let copied = copy_with_cancel(&mut entry, &mut io::sink(), cancel, |_| {
                        reporter.set_bytes(counter.load(Ordering::Relaxed));
                    })?;
                    bytes = bytes.saturating_add(copied);
                }
            }
            reporter.finish();
            Ok((checked, bytes))
        }
        Format::SevenZ => {
            let file = File::open(path)?;
            let len = file.metadata()?.len();
            let mut reader =
                sevenz_rust::SevenZReader::new(file, len, sevenz_rust::Password::empty())
                    .map_err(|e| anyhow!("Cannot open 7z archive: {e}"))?;
            let total_items = reader.archive().files.len();
            let total_bytes: u64 = reader
                .archive()
                .files
                .iter()
                .filter(|f| !f.is_directory())
                .map(|f| f.size())
                .sum();
            let mut reporter = ProgressReporter::new(total_items, total_bytes, &on_progress);
            let mut checked = 0usize;
            let mut bytes = 0u64;

            reader
                .for_each_entries(|entry, r| {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                    checked += 1;
                    reporter.set_item(checked, entry.name());
                    if !entry.is_directory() && entry.size() > 0 {
                        match copy_with_cancel(r, &mut io::sink(), cancel, |n| {
                            reporter.add_bytes(n);
                        }) {
                            Ok(copied) => bytes = bytes.saturating_add(copied),
                            Err(_) if cancel.load(Ordering::Relaxed) => return Ok(false),
                            Err(e) => return Err(sevenz_rust::Error::io(e)),
                        }
                    }
                    Ok(true)
                })
                .map_err(|e| anyhow!("7z integrity check failed: {e}"))?;
            check_cancel(cancel)?;
            reporter.finish();
            Ok((checked, bytes))
        }
        Format::Zstd | Format::Xz => {
            check_cancel(cancel)?;
            let archive_size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("stream");
            let mut reporter = ProgressReporter::new(1, archive_size, &on_progress);
            reporter.set_item(1, name);
            let counter = Arc::new(AtomicU64::new(0));
            let file = File::open(path)?;
            let counting = CancelCountingReader {
                inner: file,
                cancel,
                bytes_read: Arc::clone(&counter),
            };
            let buffered = BufReader::with_capacity(BUFFER_CAPACITY, counting);
            let mut reader: Box<dyn Read + '_> = match format {
                Format::Zstd => Box::new(zstd::stream::read::Decoder::with_buffer(buffered)?),
                Format::Xz => Box::new(xz2::read::XzDecoder::new(buffered)),
                _ => unreachable!(),
            };
            let bytes = copy_with_cancel(&mut reader, &mut io::sink(), cancel, |_| {
                reporter.set_bytes(counter.load(Ordering::Relaxed));
            })?;
            reporter.finish();
            Ok((1, bytes))
        }
    };

    if res.is_err() && cancel.load(Ordering::Relaxed) {
        bail!("Operation cancelled by user");
    }
    res
}

fn create_zip<F>(
    items: &[SourceItem],
    output: &Path,
    level: i32,
    cancel: &AtomicBool,
    reporter: &mut ProgressReporter<'_, F>,
) -> Result<()>
where
    F: Fn(&ProgressInfo),
{
    let native_level = compression_level(Format::Zip, level);
    let options = if native_level == 0 {
        FileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .large_file(true)
    } else {
        FileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(native_level as i32))
            .large_file(true)
    };
    let out = File::create(output)?;
    let mut zip = ZipWriter::new(BufWriter::with_capacity(BUFFER_CAPACITY, out));

    for (idx, item) in items.iter().enumerate() {
        check_cancel(cancel)?;
        let name = archive_name(&item.archive_rel)?;
        reporter.set_item(idx + 1, &name);
        if item.is_dir {
            let dir_name = if name.ends_with('/') {
                name
            } else {
                format!("{name}/")
            };
            zip.add_directory(&dir_name, options)?;
        } else {
            zip.start_file(&name, options)?;
            let mut input = BufReader::with_capacity(BUFFER_CAPACITY, File::open(&item.full_path)?);
            copy_with_cancel(&mut input, &mut zip, cancel, |n| reporter.add_bytes(n))?;
        }
    }
    let mut inner = zip.finish()?;
    inner.flush()?;
    Ok(())
}

enum TarStream {
    Plain(BufWriter<File>),
    Gz(flate2::write::GzEncoder<BufWriter<File>>),
    Xz(xz2::write::XzEncoder<BufWriter<File>>),
    Zstd(zstd::stream::write::Encoder<'static, BufWriter<File>>),
}

impl Write for TarStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(w) => w.write(buf),
            Self::Gz(w) => w.write(buf),
            Self::Xz(w) => w.write(buf),
            Self::Zstd(w) => w.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(w) => w.flush(),
            Self::Gz(w) => w.flush(),
            Self::Xz(w) => w.flush(),
            Self::Zstd(w) => w.flush(),
        }
    }
}

impl TarStream {
    fn finish(self) -> Result<()> {
        match self {
            Self::Plain(mut w) => w.flush()?,
            Self::Gz(w) => {
                let mut inner = w.finish()?;
                inner.flush()?;
            }
            Self::Xz(w) => {
                let mut inner = w.finish()?;
                inner.flush()?;
            }
            Self::Zstd(w) => {
                let mut inner = w.finish()?;
                inner.flush()?;
            }
        }
        Ok(())
    }
}

fn zstd_threads() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(1)
        .clamp(1, 8)
}

fn create_tar<F>(
    items: &[SourceItem],
    output: &Path,
    format: Format,
    level: i32,
    cancel: &AtomicBool,
    reporter: &mut ProgressReporter<'_, F>,
) -> Result<()>
where
    F: Fn(&ProgressInfo),
{
    let out = File::create(output)?;
    let buffered = BufWriter::with_capacity(BUFFER_CAPACITY, out);
    let level = compression_level(format, level);

    let stream = match format {
        Format::Tar => TarStream::Plain(buffered),
        Format::TarGz => TarStream::Gz(flate2::write::GzEncoder::new(
            buffered,
            flate2::Compression::new(level),
        )),
        Format::TarXz => TarStream::Xz(xz2::write::XzEncoder::new(buffered, level)),
        Format::TarZstd => {
            let mut encoder = zstd::stream::write::Encoder::new(buffered, level as i32)?;
            let _ = encoder.multithread(zstd_threads());
            TarStream::Zstd(encoder)
        }
        _ => bail!("Invalid format for TAR writer"),
    };

    let mut tar = tar::Builder::new(stream);
    for (idx, item) in items.iter().enumerate() {
        check_cancel(cancel)?;
        let name = archive_name(&item.archive_rel)?;
        reporter.set_item(idx + 1, &name);
        if item.is_dir {
            tar.append_dir(&item.archive_rel, &item.full_path)
                .with_context(|| format!("Failed to add directory {name} to archive"))?;
        } else {
            let file = File::open(&item.full_path)?;
            let meta = file.metadata()?;
            let mut header = tar::Header::new_gnu();
            header.set_metadata(&meta);
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(meta.len());
            header.set_cksum();
            let mut reader = CancelCallbackReader {
                inner: BufReader::with_capacity(BUFFER_CAPACITY, file),
                cancel,
                on_bytes: |n| reporter.add_bytes(n),
            };
            tar.append_data(&mut header, &item.archive_rel, &mut reader)
                .with_context(|| format!("Failed to add {name} to archive"))?;
        }
    }

    let stream = tar.into_inner()?;
    stream.finish()?;
    Ok(())
}

fn open_output_file(target: &Path, policy: ConflictPolicy) -> Result<Option<File>> {
    match policy {
        ConflictPolicy::Overwrite => {
            let file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(target)
                .with_context(|| format!("Cannot write file: {}", target.display()))?;
            Ok(Some(file))
        }
        ConflictPolicy::Skip => match OpenOptions::new().write(true).create_new(true).open(target) {
            Ok(file) => Ok(Some(file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(None),
            Err(e) => Err(e).with_context(|| format!("Cannot create file: {}", target.display())),
        },
        ConflictPolicy::Error => {
            let file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)
                .with_context(|| {
                    format!(
                        "Cannot create extracted file (already exists?): {}",
                        target.display()
                    )
                })?;
            Ok(Some(file))
        }
        ConflictPolicy::AutoRename => {
            match OpenOptions::new().write(true).create_new(true).open(target) {
                Ok(file) => return Ok(Some(file)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    return Err(e)
                        .with_context(|| format!("Cannot create file: {}", target.display()))
                }
            }
            let parent = target.parent().unwrap_or_else(|| Path::new("."));
            let stem = target
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("file");
            let ext = target.extension().and_then(|s| s.to_str());
            for n in 1u32..=10_000 {
                let candidate_name = match ext {
                    Some(e) if !e.is_empty() => format!("{stem} ({n}).{e}"),
                    _ => format!("{stem} ({n})"),
                };
                let candidate = parent.join(candidate_name);
                match OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&candidate)
                {
                    Ok(file) => return Ok(Some(file)),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => {
                        return Err(e).with_context(|| {
                            format!("Cannot create renamed file: {}", candidate.display())
                        })
                    }
                }
            }
            bail!(
                "Could not find unique filename for {}",
                target.display()
            );
        }
    }
}

fn extract_zip<F>(
    archive: &Path,
    dest: &Path,
    filter: Option<&SelectionFilter>,
    policy: ConflictPolicy,
    cancel: &AtomicBool,
    on_progress: &F,
) -> Result<usize>
where
    F: Fn(&ProgressInfo),
{
    let mut zip = ZipArchive::new(BufReader::with_capacity(BUFFER_CAPACITY, File::open(archive)?))?;
    let total = zip.len();

    let mut matched_count = 0usize;
    let mut total_bytes = 0u64;
    for i in 0..total {
        if let Ok(entry) = zip.by_index(i) {
            if filter_matches(filter, entry.name()) {
                matched_count += 1;
                if !entry.is_dir() {
                    total_bytes = total_bytes.saturating_add(entry.size());
                }
            }
        }
    }

    let mut reporter = ProgressReporter::new(matched_count, total_bytes, on_progress);
    let mut processed = 0usize;
    let mut extracted = 0usize;

    for i in 0..total {
        check_cancel(cancel)?;
        let mut entry = zip.by_index(i)?;
        let raw_name = entry.name().to_owned();
        if !filter_matches(filter, &raw_name) {
            continue;
        }
        processed += 1;
        reporter.set_item(processed, &raw_name);

        let rel = match entry.enclosed_name() {
            Some(p) => p.to_path_buf(),
            None => bail!("Unsafe path in ZIP entry: {raw_name}"),
        };
        validate_relative_path(&rel)?;
        let outpath = dest.join(&rel);
        ensure_no_symlink_ancestors(dest, &outpath)?;

        if entry.is_dir() {
            fs::create_dir_all(&outpath)?;
        } else {
            if let Some(parent) = outpath.parent() {
                fs::create_dir_all(parent)?;
                ensure_no_symlink_ancestors(dest, &outpath)?;
            }
            if let Some(file) = open_output_file(&outpath, policy)? {
                let mut out = BufWriter::with_capacity(BUFFER_CAPACITY, file);
                copy_with_cancel(&mut entry, &mut out, cancel, |n| reporter.add_bytes(n))?;
                out.flush()?;
                extracted += 1;
            } else {
                reporter.add_bytes(entry.size());
            }
        }
    }
    reporter.finish();
    Ok(extracted)
}

fn list_zip<F>(path: &Path, cancel: &AtomicBool, on_progress: &F) -> Result<Vec<Entry>>
where
    F: Fn(&ProgressInfo),
{
    let mut zip = ZipArchive::new(BufReader::with_capacity(BUFFER_CAPACITY, File::open(path)?))?;
    let total = zip.len();
    let mut reporter = ProgressReporter::new(total, 0, on_progress);
    let mut entries = Vec::with_capacity(total);
    for i in 0..total {
        check_cancel(cancel)?;
        let f = zip.by_index(i)?;
        if i % 256 == 0 {
            reporter.set_item(i + 1, f.name());
        }
        entries.push(Entry {
            path: f.name().to_owned(),
            size: Some(f.size()),
            compressed: Some(f.compressed_size()),
            is_dir: f.is_dir(),
        });
    }
    Ok(entries)
}

fn open_tar_reader<'a>(
    archive_path: &Path,
    format: Format,
    cancel: &'a AtomicBool,
    bytes_read: Arc<AtomicU64>,
) -> Result<Box<dyn Read + 'a>> {
    let file = File::open(archive_path)?;
    let counting = CancelCountingReader {
        inner: file,
        cancel,
        bytes_read,
    };
    let buffered = BufReader::with_capacity(BUFFER_CAPACITY, counting);
    Ok(match format {
        Format::Tar => Box::new(buffered),
        Format::TarGz => Box::new(flate2::read::GzDecoder::new(buffered)),
        Format::TarZstd => Box::new(zstd::stream::read::Decoder::with_buffer(buffered)?),
        Format::TarXz => Box::new(xz2::read::XzDecoder::new(buffered)),
        _ => bail!("Invalid format for TAR reader"),
    })
}

fn extract_tar<F>(
    archive_path: &Path,
    dest: &Path,
    format: Format,
    filter: Option<&SelectionFilter>,
    policy: ConflictPolicy,
    cancel: &AtomicBool,
    on_progress: &F,
) -> Result<usize>
where
    F: Fn(&ProgressInfo),
{
    let archive_size = fs::metadata(archive_path).map(|m| m.len()).unwrap_or(0);
    let counter = Arc::new(AtomicU64::new(0));
    let reader = open_tar_reader(archive_path, format, cancel, Arc::clone(&counter))?;
    let mut tar = tar::Archive::new(reader);
    let mut reporter = ProgressReporter::new(0, archive_size, on_progress);
    let mut idx = 0usize;
    let mut extracted = 0usize;

    for item in tar.entries()? {
        check_cancel(cancel)?;
        let mut entry = item?;
        let entry_type = entry.header().entry_type();
        let rel = entry.path().context("Invalid path in TAR entry")?.into_owned();
        let rel_str = rel.to_string_lossy().into_owned();

        validate_relative_path(&rel)
            .with_context(|| format!("Unsafe path in TAR archive: {}", rel.display()))?;

        reporter.set_bytes(counter.load(Ordering::Relaxed));

        if !filter_matches(filter, &rel_str) {
            continue;
        }

        idx += 1;
        reporter.set_item(idx, &rel_str);

        let target = dest.join(&rel);
        ensure_no_symlink_ancestors(dest, &target)?;

        if entry_type.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if !entry_type.is_file() {
            continue;
        }

        let parent = target.parent().context("TAR entry has no parent directory")?;
        fs::create_dir_all(parent)?;
        ensure_no_symlink_ancestors(dest, &target)?;

        if let Some(file) = open_output_file(&target, policy)? {
            let mut output = BufWriter::with_capacity(BUFFER_CAPACITY, file);
            copy_with_cancel(&mut entry, &mut output, cancel, |_| {
                reporter.set_bytes(counter.load(Ordering::Relaxed));
            })?;
            output.flush()?;
            extracted += 1;
        }
    }

    reporter.finish();
    Ok(extracted)
}

fn list_tar<F>(
    path: &Path,
    format: Format,
    cancel: &AtomicBool,
    on_progress: &F,
) -> Result<Vec<Entry>>
where
    F: Fn(&ProgressInfo),
{
    let archive_size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let counter = Arc::new(AtomicU64::new(0));
    let reader = open_tar_reader(path, format, cancel, Arc::clone(&counter))?;
    let mut archive = tar::Archive::new(reader);
    let mut reporter = ProgressReporter::new(0, archive_size, on_progress);
    let mut entries = Vec::new();

    for item in archive.entries()? {
        check_cancel(cancel)?;
        let entry = item?;
        let etype = entry.header().entry_type();
        if !etype.is_file() && !etype.is_dir() {
            continue;
        }
        let p = entry.path()?.to_string_lossy().into_owned();
        entries.push(Entry {
            path: p.clone(),
            size: Some(entry.header().size()?),
            compressed: None,
            is_dir: etype.is_dir(),
        });
        reporter.set_bytes(counter.load(Ordering::Relaxed));
        if entries.len() % 128 == 0 {
            reporter.set_item(entries.len(), &p);
        }
    }
    reporter.finish();
    Ok(entries)
}

fn create_7z<F>(
    items: &[SourceItem],
    output: &Path,
    cancel: &AtomicBool,
    reporter: &mut ProgressReporter<'_, F>,
) -> Result<()>
where
    F: Fn(&ProgressInfo),
{
    let mut writer = sevenz_rust::SevenZWriter::create(output)?;
    for (idx, item) in items.iter().enumerate() {
        check_cancel(cancel)?;
        let name = archive_name(&item.archive_rel)?;
        reporter.set_item(idx + 1, &name);
        let entry = sevenz_rust::SevenZArchiveEntry::from_path(&item.full_path, name.clone());
        if item.is_dir {
            writer
                .push_archive_entry::<io::Empty>(entry, None)
                .with_context(|| format!("Failed to add directory {name} to 7z archive"))?;
        } else {
            let input = CancelCallbackReader {
                inner: BufReader::with_capacity(BUFFER_CAPACITY, File::open(&item.full_path)?),
                cancel,
                on_bytes: |n| reporter.add_bytes(n),
            };
            writer
                .push_archive_entry(entry, Some(input))
                .with_context(|| format!("Failed to add {name} to 7z archive"))?;
        }
    }
    writer
        .finish()
        .map_err(|e| anyhow!("Failed to finish 7z archive: {e}"))?;
    Ok(())
}

fn extract_7z<F>(
    archive: &Path,
    dest: &Path,
    filter: Option<&SelectionFilter>,
    policy: ConflictPolicy,
    cancel: &AtomicBool,
    on_progress: &F,
) -> Result<usize>
where
    F: Fn(&ProgressInfo),
{
    let file = File::open(archive)?;
    let len = file.metadata()?.len();
    let mut reader = sevenz_rust::SevenZReader::new(file, len, sevenz_rust::Password::empty())
        .map_err(|e| anyhow!("Cannot open 7z archive: {e}"))?;
    let total_items = reader.archive().files.len();
    let total_bytes: u64 = reader
        .archive()
        .files
        .iter()
        .filter(|f| !f.is_directory())
        .map(|f| f.size())
        .sum();
    let mut reporter = ProgressReporter::new(total_items, total_bytes, on_progress);
    let mut idx = 0usize;
    let mut extracted = 0usize;

    reader
        .for_each_entries(|entry, r| {
            if cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            idx += 1;
            let raw_name = entry.name();
            if !filter_matches(filter, raw_name) {
                if !entry.is_directory() && entry.size() > 0 {
                    match copy_with_cancel(r, &mut io::sink(), cancel, |n| reporter.add_bytes(n)) {
                        Ok(_) => {}
                        Err(_) if cancel.load(Ordering::Relaxed) => return Ok(false),
                        Err(e) => return Err(sevenz_rust::Error::io(e)),
                    }
                }
                return Ok(true);
            }

            let rel = PathBuf::from(raw_name.replace('\\', "/"));
            validate_relative_path(&rel)
                .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
            let target = dest.join(&rel);
            ensure_no_symlink_ancestors(dest, &target)
                .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;

            reporter.set_item(idx, raw_name);

            if entry.is_directory() {
                fs::create_dir_all(&target).map_err(sevenz_rust::Error::io)?;
            } else {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(sevenz_rust::Error::io)?;
                    ensure_no_symlink_ancestors(dest, &target)
                        .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
                }
                match open_output_file(&target, policy)
                    .map_err(|e| sevenz_rust::Error::other(e.to_string()))?
                {
                    Some(out_file) => {
                        let mut out = BufWriter::with_capacity(BUFFER_CAPACITY, out_file);
                        if entry.size() > 0 {
                            match copy_with_cancel(r, &mut out, cancel, |n| reporter.add_bytes(n)) {
                                Ok(_) => {}
                                Err(_) if cancel.load(Ordering::Relaxed) => return Ok(false),
                                Err(e) => return Err(sevenz_rust::Error::io(e)),
                            }
                        }
                        out.flush().map_err(sevenz_rust::Error::io)?;
                        extracted += 1;
                    }
                    None => {
                        if entry.size() > 0 {
                            match copy_with_cancel(r, &mut io::sink(), cancel, |n| {
                                reporter.add_bytes(n);
                            }) {
                                Ok(_) => {}
                                Err(_) if cancel.load(Ordering::Relaxed) => return Ok(false),
                                Err(e) => return Err(sevenz_rust::Error::io(e)),
                            }
                        }
                    }
                }
            }
            Ok(true)
        })
        .map_err(|e| anyhow!("7z extraction failed: {e}"))?;

    check_cancel(cancel)?;
    reporter.finish();
    Ok(extracted)
}

fn list_7z(path: &Path, cancel: &AtomicBool) -> Result<Vec<Entry>> {
    check_cancel(cancel)?;
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    let archive = sevenz_rust::Archive::read(
        &mut BufReader::new(file),
        len,
        sevenz_rust::Password::empty().as_slice(),
    )
    .map_err(|e| anyhow!("Cannot read 7z directory: {e}"))?;

    let mut entries = Vec::with_capacity(archive.files.len());
    for entry in &archive.files {
        check_cancel(cancel)?;
        entries.push(Entry {
            path: entry.name().to_owned(),
            size: Some(entry.size()),
            compressed: None,
            is_dir: entry.is_directory(),
        });
    }
    Ok(entries)
}

fn create_zstd<F>(
    items: &[SourceItem],
    output: &Path,
    level: i32,
    cancel: &AtomicBool,
    reporter: &mut ProgressReporter<'_, F>,
) -> Result<()>
where
    F: Fn(&ProgressInfo),
{
    let files: Vec<&SourceItem> = items.iter().filter(|i| !i.is_dir).collect();
    if files.len() != 1 || items.len() != 1 {
        bail!("Standalone .zst compression accepts exactly one input file (use .tar.zst for folders or multiple files)");
    }
    check_cancel(cancel)?;
    let item = files[0];
    let name = archive_name(&item.archive_rel)?;
    reporter.set_item(1, &name);
    let mut input = BufReader::with_capacity(BUFFER_CAPACITY, File::open(&item.full_path)?);
    let output = BufWriter::with_capacity(BUFFER_CAPACITY, File::create(output)?);
    let mut encoder =
        zstd::stream::write::Encoder::new(output, compression_level(Format::Zstd, level) as i32)?;
    let _ = encoder.multithread(zstd_threads());
    copy_with_cancel(&mut input, &mut encoder, cancel, |n| reporter.add_bytes(n))?;
    let mut inner = encoder.finish()?;
    inner.flush()?;
    Ok(())
}

fn create_xz<F>(
    items: &[SourceItem],
    output: &Path,
    level: i32,
    cancel: &AtomicBool,
    reporter: &mut ProgressReporter<'_, F>,
) -> Result<()>
where
    F: Fn(&ProgressInfo),
{
    let files: Vec<&SourceItem> = items.iter().filter(|i| !i.is_dir).collect();
    if files.len() != 1 || items.len() != 1 {
        bail!("Standalone .xz compression accepts exactly one input file (use .tar.xz for folders or multiple files)");
    }
    check_cancel(cancel)?;
    let item = files[0];
    let name = archive_name(&item.archive_rel)?;
    reporter.set_item(1, &name);
    let mut input = BufReader::with_capacity(BUFFER_CAPACITY, File::open(&item.full_path)?);
    let output = BufWriter::with_capacity(BUFFER_CAPACITY, File::create(output)?);
    let mut encoder = xz2::write::XzEncoder::new(output, compression_level(Format::Xz, level));
    copy_with_cancel(&mut input, &mut encoder, cancel, |n| reporter.add_bytes(n))?;
    let mut inner = encoder.finish()?;
    inner.flush()?;
    Ok(())
}

fn extract_single_stream<F>(
    archive: &Path,
    dest: &Path,
    format: Format,
    policy: ConflictPolicy,
    cancel: &AtomicBool,
    on_progress: &F,
) -> Result<usize>
where
    F: Fn(&ProgressInfo),
{
    check_cancel(cancel)?;
    let stem = archive
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .unwrap_or("extracted_file");
    let rel = Path::new(stem);
    validate_relative_path(rel)?;
    let target = dest.join(rel);
    ensure_no_symlink_ancestors(dest, &target)?;

    let archive_size = fs::metadata(archive).map(|m| m.len()).unwrap_or(0);
    let mut reporter = ProgressReporter::new(1, archive_size, on_progress);
    reporter.set_item(1, stem);

    let counter = Arc::new(AtomicU64::new(0));
    let file = File::open(archive)?;
    let counting = CancelCountingReader {
        inner: file,
        cancel,
        bytes_read: Arc::clone(&counter),
    };
    let buffered = BufReader::with_capacity(BUFFER_CAPACITY, counting);
    let mut reader: Box<dyn Read + '_> = match format {
        Format::Zstd => Box::new(zstd::stream::read::Decoder::with_buffer(buffered)?),
        Format::Xz => Box::new(xz2::read::XzDecoder::new(buffered)),
        _ => unreachable!(),
    };

    if let Some(out_file) = open_output_file(&target, policy)? {
        let mut out = BufWriter::with_capacity(BUFFER_CAPACITY, out_file);
        copy_with_cancel(&mut reader, &mut out, cancel, |_| {
            reporter.set_bytes(counter.load(Ordering::Relaxed));
        })?;
        out.flush()?;
        reporter.finish();
        Ok(1)
    } else {
        reporter.finish();
        Ok(0)
    }
}

fn archive_name(path: &Path) -> Result<String> {
    validate_relative_path(path)?;
    let name = path.to_string_lossy().replace('\\', "/");
    if name.is_empty() {
        bail!("Empty archive entry path");
    }
    Ok(name)
}

fn validate_relative_path(path: &Path) -> Result<()> {
    if path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        bail!("Unsafe archive path: {}", path.display());
    }
    Ok(())
}

fn ensure_no_symlink_ancestors(root: &Path, target: &Path) -> Result<()> {
    let rel = target
        .strip_prefix(root)
        .context("Output path is outside extraction directory")?;
    let mut current = root.to_path_buf();
    for component in rel.components() {
        if let Component::Normal(part) = component {
            current.push(part);
            if let Ok(meta) = fs::symlink_metadata(&current) {
                if meta.file_type().is_symlink() {
                    bail!("Refusing to write through symlink: {}", current.display());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("fast_archiver_test_{tag}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn roundtrip_tar_zst_zip_and_7z_with_empty_dirs_and_test() {
        let base = temp_dir("roundtrip");
        let src = base.join("sample_project");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::create_dir_all(src.join("empty_dir")).unwrap();
        fs::write(src.join("readme.txt"), b"hello fast fltk archiver!").unwrap();
        fs::write(src.join("sub/main.rs"), b"fn main() { println!(\"ok\"); }").unwrap();

        let cancel = AtomicBool::new(false);
        for fmt in [Format::TarZstd, Format::Zip, Format::SevenZ] {
            let out = base.join(format!("out.{}", fmt.extension()));
            compress_with_cancel(&[src.as_path()], &out, fmt, 5, &cancel, |_| {}).unwrap();

            let entries = list_archive(&out).unwrap();
            assert!(!entries.is_empty());

            let root_rows = build_directory_view(&entries, "", "");
            assert_eq!(root_rows.len(), 1);
            assert!(root_rows[0].is_dir);
            assert_eq!(root_rows[0].name, "sample_project");
            if fmt == Format::Zip {
                assert!(root_rows[0].compressed.is_some());
            }

            let sub_rows = build_directory_view(&entries, "sample_project", "");
            assert_eq!(sub_rows.len(), 3); // empty_dir, sub, readme.txt

            let (checked, _) = test_archive(&out, &cancel, |_| {}).unwrap();
            assert!(checked >= 2);

            let ext_dir = base.join(format!("ext_{}", fmt.extension()));
            let sel = vec!["sample_project/sub".to_string()];
            let count = extract_with_options(
                &out,
                &ext_dir,
                Some(&sel),
                ConflictPolicy::Error,
                &cancel,
                |_| {},
            )
            .unwrap();
            assert_eq!(count, 1);
            assert!(ext_dir.join("sample_project/sub/main.rs").is_file());
            assert!(!ext_dir.join("sample_project/readme.txt").exists());
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn normalizes_weird_paths_without_ghost_folders() {
        assert_eq!(normalize_entry_path("/./foo//bar/./baz.txt"), "foo/bar/baz.txt");
        assert_eq!(normalize_entry_path("a\\b\\\\c.rs"), "a/b/c.rs");

        let entries = vec![
            Entry {
                path: "folder/".into(),
                size: Some(0),
                compressed: Some(0),
                is_dir: true,
            },
            Entry {
                path: "folder//hello.txt".into(),
                size: Some(100),
                compressed: Some(40),
                is_dir: false,
            },
        ];
        let root = build_directory_view(&entries, "", "");
        assert_eq!(root.len(), 1);
        assert_eq!(root[0].compressed, Some(40));

        let inner = build_directory_view(&entries, "folder", "");
        assert_eq!(inner.len(), 1);
        assert_eq!(inner[0].name, "hello.txt");
    }

    #[test]
    fn rejects_duplicate_archive_names_and_handles_conflicts() {
        let base = temp_dir("conflicts");
        fs::create_dir_all(base.join("a")).unwrap();
        fs::create_dir_all(base.join("b")).unwrap();
        let f1 = base.join("a/same.txt");
        let f2 = base.join("b/same.txt");
        fs::write(&f1, b"first").unwrap();
        fs::write(&f2, b"second").unwrap();

        let cancel = AtomicBool::new(false);
        let dup_out = base.join("dup.zip");
        assert!(compress_with_cancel(
            &[f1.as_path(), f2.as_path()],
            &dup_out,
            Format::Zip,
            3,
            &cancel,
            |_| {}
        )
        .is_err());

        let ok_out = base.join("single.zip");
        compress_with_cancel(&[f1.as_path()], &ok_out, Format::Zip, 3, &cancel, |_| {}).unwrap();

        let dest = base.join("dest");
        extract_with_options(&ok_out, &dest, None, ConflictPolicy::Error, &cancel, |_| {}).unwrap();
        assert_eq!(
            extract_with_options(&ok_out, &dest, None, ConflictPolicy::Skip, &cancel, |_| {})
                .unwrap(),
            0
        );
        assert_eq!(
            extract_with_options(
                &ok_out,
                &dest,
                None,
                ConflictPolicy::AutoRename,
                &cancel,
                |_| {}
            )
            .unwrap(),
            1
        );
        assert!(dest.join("same (1).txt").is_file());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn rejects_parent_traversal_paths() {
        assert!(validate_relative_path(Path::new("../etc/passwd")).is_err());
        assert!(validate_relative_path(Path::new("/etc/passwd")).is_err());
        assert!(validate_relative_path(Path::new("safe/folder/file.txt")).is_ok());
    }
}
