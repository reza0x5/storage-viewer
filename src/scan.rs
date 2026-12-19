//! Disk listing, folder size scanning and small formatting helpers.

use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use sysinfo::{DiskRefreshKind, Disks};

/// How many individual files are remembered as "largest files" during a scan.
const TOP_FILES_LIMIT: usize = 40;

#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub mount: PathBuf,
    pub volume: String,
    pub fs: String,
    pub kind: &'static str,
    pub total: u64,
    pub available: u64,
}

impl DriveInfo {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    pub fn used_fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            self.used() as f32 / self.total as f32
        }
    }

    /// `C:` instead of `C:\` for titles; roots like `/` are kept as-is.
    pub fn title(&self) -> String {
        let text = self.mount.display().to_string();
        let trimmed = text.trim_end_matches(['\\', '/']);
        if trimmed.is_empty() {
            text
        } else {
            trimmed.to_string()
        }
    }
}

pub fn new_disks() -> Disks {
    Disks::new_with_refreshed_list_specifics(DiskRefreshKind::everything())
}

pub fn drives_from_disks(disks: &Disks) -> Vec<DriveInfo> {
    let mut drives: Vec<DriveInfo> = disks
        .list()
        .iter()
        .filter(|d| d.total_space() > 0)
        .map(|d| {
            let kind = match d.kind() {
                sysinfo::DiskKind::SSD => "SSD",
                sysinfo::DiskKind::HDD => "HDD",
                _ => "Disk",
            };
            DriveInfo {
                mount: d.mount_point().to_path_buf(),
                volume: d.name().to_string_lossy().into_owned(),
                fs: d.file_system().to_string_lossy().into_owned(),
                kind,
                total: d.total_space(),
                available: d.available_space(),
            }
        })
        .collect();
    drives.sort_by(|a, b| a.mount.cmp(&b.mount));
    drives.dedup_by(|a, b| a.mount == b.mount);
    drives
}

/// Cheap refresh: only free/total space, not disk kind or IO counters.
pub fn refresh_drives(disks: &mut Disks) -> Vec<DriveInfo> {
    disks.refresh_specifics(true, DiskRefreshKind::nothing().with_storage());
    drives_from_disks(disks)
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    /// Number of files inside (for files themselves this is 1).
    pub files: u64,
}

#[derive(Clone, Debug)]
pub struct FileHit {
    pub path: PathBuf,
    pub size: u64,
}

#[derive(Default, Debug)]
pub struct ScanProgress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
}

#[derive(Clone, Debug)]
pub struct ScanResult {
    pub root: PathBuf,
    pub entries: Vec<Entry>,
    pub top_files: Vec<FileHit>,
    pub total_bytes: u64,
    pub total_files: u64,
    pub errors: u64,
    pub elapsed: Duration,
    pub cancelled: bool,
}

struct Ctx<'a> {
    cancel: &'a AtomicBool,
    progress: &'a ScanProgress,
}

#[derive(Default)]
struct Summary {
    bytes: u64,
    files: u64,
    top: Vec<FileHit>,
}

impl Summary {
    fn merge(&mut self, other: Summary) {
        self.bytes += other.bytes;
        self.files += other.files;
        if other.top.is_empty() {
            return;
        }
        self.top.extend(other.top);
        self.top.sort_unstable_by_key(|f| std::cmp::Reverse(f.size));
        self.top.truncate(TOP_FILES_LIMIT);
    }
}

/// Symlinks and Windows reparse points (junctions, OneDrive placeholders, ...)
/// are skipped so we never count the same data twice or walk in circles.
fn is_link_or_reparse(meta: &fs::Metadata) -> bool {
    let is_symlink = meta.file_type().is_symlink();
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        is_symlink || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        is_symlink
    }
}

fn file_summary(path: PathBuf, size: u64, ctx: &Ctx) -> Summary {
    ctx.progress.files.fetch_add(1, Ordering::Relaxed);
    ctx.progress.bytes.fetch_add(size, Ordering::Relaxed);
    Summary {
        bytes: size,
        files: 1,
        top: vec![FileHit { path, size }],
    }
}

fn scan_entry(entry: &fs::DirEntry, ctx: &Ctx) -> Summary {
    if ctx.cancel.load(Ordering::Relaxed) {
        return Summary::default();
    }
    let meta = match entry.metadata() {
        Ok(meta) => meta,
        Err(_) => {
            ctx.progress.errors.fetch_add(1, Ordering::Relaxed);
            return Summary::default();
        }
    };
    if is_link_or_reparse(&meta) {
        return Summary::default();
    }
    let ft = meta.file_type();
    if ft.is_dir() {
        summarize_dir(&entry.path(), ctx)
    } else if ft.is_file() {
        file_summary(entry.path(), meta.len(), ctx)
    } else {
        Summary::default()
    }
}

fn summarize_dir(dir: &Path, ctx: &Ctx) -> Summary {
    if ctx.cancel.load(Ordering::Relaxed) {
        return Summary::default();
    }
    let read_dir = match fs::read_dir(dir) {
        Ok(read_dir) => read_dir,
        Err(_) => {
            ctx.progress.errors.fetch_add(1, Ordering::Relaxed);
            return Summary::default();
        }
    };
    let mut children = Vec::new();
    for item in read_dir {
        match item {
            Ok(entry) => children.push(entry),
            Err(_) => {
                ctx.progress.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    let mut out = Summary::default();
    if children.len() >= 6 {
        let parts: Vec<Summary> = children.par_iter().map(|e| scan_entry(e, ctx)).collect();
        for part in parts {
            out.merge(part);
        }
    } else {
        for child in &children {
            out.merge(scan_entry(child, ctx));
        }
    }
    out
}

/// Size of every direct child of `root`, plus the largest files anywhere below it.
pub fn scan_root(root: &Path, cancel: &AtomicBool, progress: &ScanProgress) -> ScanResult {
    let started = Instant::now();
    let mut result = ScanResult {
        root: root.to_path_buf(),
        entries: Vec::new(),
        top_files: Vec::new(),
        total_bytes: 0,
        total_files: 0,
        errors: 0,
        elapsed: Duration::ZERO,
        cancelled: false,
    };

    let read_dir = match fs::read_dir(root) {
        Ok(read_dir) => read_dir,
        Err(_) => {
            progress.errors.fetch_add(1, Ordering::Relaxed);
            result.errors = progress.errors.load(Ordering::Relaxed);
            result.elapsed = started.elapsed();
            result.cancelled = cancel.load(Ordering::Relaxed);
            return result;
        }
    };

    let ctx = Ctx { cancel, progress };
    let children: Vec<(PathBuf, String, bool, u64)> = read_dir
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(_) => {
                    progress.errors.fetch_add(1, Ordering::Relaxed);
                    return None;
                }
            };
            if is_link_or_reparse(&meta) {
                return None;
            }
            let ft = meta.file_type();
            if ft.is_dir() {
                Some((entry.path(), entry.file_name().to_string_lossy().into_owned(), true, 0))
            } else if ft.is_file() {
                Some((entry.path(), entry.file_name().to_string_lossy().into_owned(), false, meta.len()))
            } else {
                None
            }
        })
        .collect();

    let scanned: Vec<((PathBuf, String, bool), Summary)> = children
        .into_par_iter()
        .map(|(path, name, is_dir, size)| {
            let summary = if cancel.load(Ordering::Relaxed) {
                Summary::default()
            } else if is_dir {
                summarize_dir(&path, &ctx)
            } else {
                file_summary(path.clone(), size, &ctx)
            };
            ((path, name, is_dir), summary)
        })
        .collect();

    let mut total = Summary::default();
    for ((path, name, is_dir), summary) in scanned {
        result.entries.push(Entry {
            path,
            name,
            size: summary.bytes,
            is_dir,
            files: summary.files,
        });
        total.merge(summary);
    }
    result.entries.sort_unstable_by(|a, b| {
        b.size
            .cmp(&a.size)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    result.total_bytes = total.bytes;
    result.total_files = total.files;
    result.top_files = total.top;
    result.errors = progress.errors.load(Ordering::Relaxed);
    result.elapsed = started.elapsed();
    result.cancelled = cancel.load(Ordering::Relaxed);
    result
}

/// 1024-based units, matching what Windows shows as KB/MB/GB.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn format_count(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('.');
        }
        out.push(ch);
    }
    out
}

pub fn format_duration(d: Duration) -> String {
    if d.as_secs_f32() < 1.0 {
        format!("{:.0} md", d.as_millis())
    } else {
        format!("{:.1} dtk", d.as_secs_f32())
    }
}

/// Opens Explorer with the file selected (or the folder opened).
pub fn reveal_in_explorer(path: &Path, is_dir: bool) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = std::process::Command::new("explorer.exe");
        if is_dir {
            cmd.arg(path);
        } else {
            cmd.raw_arg(format!("/select,\"{}\"", path.display()));
        }
        let _ = cmd.creation_flags(CREATE_NO_WINDOW).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = is_dir;
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = is_dir;
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn temp_dir(name: &str) -> PathBuf {
        let unique = format!(
            "storage-viewer-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn formats_bytes_like_windows() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes(5 * 1024 * 1024 * 1024), "5.0 GB");
        assert_eq!(format_bytes(476 * 1024 * 1024 * 1024), "476 GB");
        assert_eq!(format_bytes(2 * 1024_u64.pow(4)), "2.0 TB");
    }

    #[test]
    fn formats_counts_with_dot_separator() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1_000), "1.000");
        assert_eq!(format_count(12_345_678), "12.345.678");
    }

    #[test]
    fn scans_root_entries_and_top_files() {
        let root = temp_dir("scan");
        fs::create_dir_all(root.join("docs/nested")).unwrap();
        fs::create_dir_all(root.join("pics")).unwrap();
        fs::write(root.join("small.txt"), vec![1u8; 100]).unwrap();
        fs::write(root.join("docs/a.bin"), vec![1u8; 400]).unwrap();
        fs::write(root.join("docs/nested/big.bin"), vec![1u8; 5000]).unwrap();
        fs::write(root.join("docs/nested/small.bin"), vec![1u8; 1000]).unwrap();
        fs::write(root.join("pics/p.jpg"), vec![1u8; 2500]).unwrap();

        let cancel = AtomicBool::new(false);
        let progress = ScanProgress::default();
        let result = scan_root(&root, &cancel, &progress);

        assert!(!result.cancelled);
        assert_eq!(result.total_bytes, 100 + 400 + 5000 + 1000 + 2500);
        assert_eq!(result.total_files, 5);
        assert_eq!(result.entries.len(), 3);
        assert_eq!(result.entries[0].name, "docs");
        assert_eq!(result.entries[0].size, 6400);
        assert!(result.entries[0].is_dir);
        assert_eq!(result.entries[0].files, 3);
        assert_eq!(result.entries[1].name, "pics");
        assert_eq!(result.entries[1].size, 2500);
        assert_eq!(result.entries[2].name, "small.txt");
        assert_eq!(result.entries[2].size, 100);
        assert!(!result.entries[2].is_dir);

        assert_eq!(result.top_files.len(), 5);
        assert_eq!(result.top_files[0].size, 5000);
        assert!(result.top_files[0].path.ends_with("big.bin"));
        assert!(result.top_files.windows(2).all(|w| w[0].size >= w[1].size));

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn honours_cancellation() {
        let root = temp_dir("cancel");
        fs::write(root.join("data.bin"), vec![1u8; 2048]).unwrap();
        let cancel = AtomicBool::new(true);
        let progress = ScanProgress::default();
        let result = scan_root(&root, &cancel, &progress);
        assert!(result.cancelled);
        assert_eq!(result.total_bytes, 0);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_root_reports_error() {
        let cancel = AtomicBool::new(false);
        let progress = ScanProgress::default();
        let result = scan_root(Path::new("/definitely/not/here/xyz"), &cancel, &progress);
        assert_eq!(result.errors, 1);
        assert!(result.entries.is_empty());
    }

    #[test]
    fn drive_title_trims_trailing_separator() {
        let drive = DriveInfo {
            mount: PathBuf::from("C:\\"),
            volume: "Windows".into(),
            fs: "NTFS".into(),
            kind: "SSD",
            total: 1000,
            available: 250,
        };
        assert_eq!(drive.title(), "C:");
        assert_eq!(drive.used(), 750);
        assert!((drive.used_fraction() - 0.75).abs() < 1e-6);
    }
}
