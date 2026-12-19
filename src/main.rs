#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod scan;

use eframe::egui::{
    self, Align, Align2, Button, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin,
    Painter, Panel, Pos2, Rect, Response, RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind,
    Ui, pos2, vec2,
};
use scan::{
    DriveInfo, Entry, FileHit, ScanProgress, ScanResult, drives_from_disks, format_bytes,
    format_count, format_duration, new_disks, refresh_drives, reveal_in_explorer, scan_root,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const BG: Color32 = Color32::from_rgb(13, 16, 22);
const HEADER_BG: Color32 = Color32::from_rgb(16, 20, 28);
const CARD: Color32 = Color32::from_rgb(23, 28, 38);
const CARD_HOVER: Color32 = Color32::from_rgb(28, 34, 46);
const CARD_SELECTED: Color32 = Color32::from_rgb(25, 33, 49);
const ROW: Color32 = Color32::from_rgb(21, 26, 35);
const ROW_HOVER: Color32 = Color32::from_rgb(31, 39, 54);
const BORDER: Color32 = Color32::from_rgb(38, 46, 62);
const BORDER_HOVER: Color32 = Color32::from_rgb(62, 76, 100);
const TRACK: Color32 = Color32::from_rgb(38, 46, 62);
const TEXT: Color32 = Color32::from_rgb(232, 237, 246);
const TEXT_SOFT: Color32 = Color32::from_rgb(180, 190, 208);
const MUTED: Color32 = Color32::from_rgb(125, 136, 158);
const ACCENT: Color32 = Color32::from_rgb(79, 140, 255);
const ACCENT_SOFT: Color32 = Color32::from_rgb(126, 172, 255);
const GOOD: Color32 = Color32::from_rgb(52, 211, 153);
const WARN: Color32 = Color32::from_rgb(251, 191, 36);
const DANGER: Color32 = Color32::from_rgb(248, 113, 113);
const DIR_ICON_BG: Color32 = Color32::from_rgb(31, 48, 82);
const FILE_ICON_BG: Color32 = Color32::from_rgb(38, 46, 62);

const MAX_ENTRIES_SHOWN: usize = 20;
const MAX_FILES_SHOWN: usize = 18;

enum Action {
    SelectDrive(PathBuf),
    Scan(PathBuf),
    Refresh,
    Cancel,
    Reveal(PathBuf, bool),
}

struct ScanHandle {
    root: PathBuf,
    rx: Receiver<ScanResult>,
    cancel: Arc<AtomicBool>,
    progress: Arc<ScanProgress>,
}

struct StorageApp {
    ctx: egui::Context,
    disks: sysinfo::Disks,
    drives: Vec<DriveInfo>,
    selected_mount: Option<PathBuf>,
    quick: Vec<(&'static str, PathBuf)>,
    scan: Option<ScanHandle>,
    result: Option<ScanResult>,
    last_refresh: Instant,
}

impl StorageApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_style(&cc.egui_ctx);

        let disks = new_disks();
        let drives = drives_from_disks(&disks);
        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            disks,
            drives,
            selected_mount: None,
            quick: quick_paths(),
            scan: None,
            result: None,
            last_refresh: Instant::now(),
        };

        if let Some(drive) = pick_default_drive(&app.drives) {
            app.selected_mount = Some(drive.mount.clone());
            app.start_scan(drive.mount.clone());
        }
        app
    }

    fn start_scan(&mut self, root: PathBuf) {
        if let Some(old) = self.scan.take() {
            old.cancel.store(true, Ordering::Relaxed);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(ScanProgress::default());
        let (tx, rx) = mpsc::channel();

        let thread_root = root.clone();
        let thread_cancel = cancel.clone();
        let thread_progress = progress.clone();
        let thread_ctx = self.ctx.clone();
        std::thread::Builder::new()
            .name("storage-scan".into())
            .spawn(move || {
                let result = scan_root(&thread_root, &thread_cancel, &thread_progress);
                let _ = tx.send(result);
                thread_ctx.request_repaint();
            })
            .ok();

        self.result = None;
        self.scan = Some(ScanHandle {
            root,
            rx,
            cancel,
            progress,
        });
    }

    fn poll_scan(&mut self) {
        let polled = match self.scan.as_ref() {
            Some(handle) => match handle.rx.try_recv() {
                Ok(result) => Ok(Some(result)),
                Err(TryRecvError::Empty) => Ok(None),
                Err(TryRecvError::Disconnected) => Err(()),
            },
            None => Ok(None),
        };
        match polled {
            Ok(Some(result)) => {
                self.scan = None;
                self.result = Some(result);
                self.refresh_drives_now();
            }
            Err(()) => self.scan = None,
            Ok(None) => {}
        }
    }

    fn refresh_drives_now(&mut self) {
        self.drives = refresh_drives(&mut self.disks);
        self.last_refresh = Instant::now();

        if let Some(mount) = &self.selected_mount
            && !self.drives.iter().any(|d| &d.mount == mount)
        {
            self.selected_mount = None;
        }
        if self.selected_mount.is_none()
            && let Some(drive) = self.drives.first().cloned()
        {
            self.selected_mount = Some(drive.mount.clone());
            self.start_scan(drive.mount);
        }
    }

    fn apply_actions(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::SelectDrive(mount) => {
                    self.selected_mount = Some(mount.clone());
                    self.start_scan(mount);
                }
                Action::Scan(path) => {
                    if let Some(mount) = self
                        .drives
                        .iter()
                        .find(|d| path.starts_with(&d.mount))
                        .map(|d| d.mount.clone())
                    {
                        self.selected_mount = Some(mount);
                    }
                    self.start_scan(path);
                }
                Action::Refresh => self.refresh_drives_now(),
                Action::Cancel => {
                    if let Some(handle) = &self.scan {
                        handle.cancel.store(true, Ordering::Relaxed);
                    }
                }
                Action::Reveal(path, is_dir) => reveal_in_explorer(&path, is_dir),
            }
        }
    }

    fn draw_header(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        Panel::top("header")
            .resizable(false)
            .exact_size(68.0)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(HEADER_BG)
                    .inner_margin(Margin::symmetric(24, 0)),
            )
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    ui.available_size(),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        paint_logo(ui);
                        ui.add_space(6.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new("Storage Viewer").size(19.0).color(TEXT));
                            ui.label(
                                RichText::new("Pantau ruang penyimpanan & temukan yang makan tempat")
                                    .size(12.0)
                                    .color(MUTED),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let button = Button::new(RichText::new("Segarkan").size(13.5).color(TEXT))
                                .fill(ROW)
                                .stroke(Stroke::new(1.0, BORDER))
                                .corner_radius(10)
                                .min_size(vec2(94.0, 36.0));
                            if ui.add(button).clicked() {
                                actions.push(Action::Refresh);
                            }
                        });
                    },
                );
            });
    }

    fn draw_body(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(Margin::symmetric(24, 18)),
            )
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        self.draw_drives(ui, actions);
                        ui.add_space(22.0);
                        self.draw_scan_section(ui, actions);
                        ui.add_space(14.0);
                        ui.label(
                            RichText::new(
                                "Aplikasi ini hanya menampilkan ukuran; tidak ada file yang dihapus otomatis.",
                            )
                            .size(11.5)
                            .color(MUTED),
                        );
                        ui.add_space(8.0);
                    });
            });
    }

    fn draw_drives(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Penyimpanan").size(15.0).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("Angka diperbarui otomatis")
                        .size(11.5)
                        .color(MUTED),
                );
            });
        });
        ui.add_space(10.0);

        if self.drives.is_empty() {
            Frame::new()
                .fill(CARD)
                .corner_radius(14)
                .stroke(Stroke::new(1.0, BORDER))
                .inner_margin(18)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Tidak ada penyimpanan yang terdeteksi.")
                            .size(14.0)
                            .color(TEXT_SOFT),
                    );
                });
            return;
        }

        let gap = 14.0;
        let avail = ui.available_width();
        let count = self.drives.len() as f32;
        let card_width = if count <= 1.0 {
            avail
        } else {
            ((avail - gap * (count - 1.0)) / count).clamp(292.0, 560.0)
        };

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(gap, gap);
            for drive in &self.drives {
                let selected = self.selected_mount.as_deref() == Some(drive.mount.as_path());
                let resp = drive_card(ui, drive, selected, card_width);
                if resp.clicked() {
                    actions.push(Action::SelectDrive(drive.mount.clone()));
                }
            }
        });

        if !self.quick.is_empty() {
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                ui.label(RichText::new("Langsung ke:").size(12.5).color(MUTED));
                let current_root = self
                    .scan
                    .as_ref()
                    .map(|h| h.root.as_path())
                    .or_else(|| self.result.as_ref().map(|r| r.root.as_path()));
                for (label, path) in &self.quick {
                    let active = current_root == Some(path.as_path());
                    let button = Button::new(
                        RichText::new(*label)
                            .size(12.5)
                            .color(if active { TEXT } else { TEXT_SOFT }),
                    )
                    .fill(if active { CARD_SELECTED } else { ROW })
                    .stroke(Stroke::new(1.0, if active { ACCENT } else { BORDER }))
                    .corner_radius(15)
                    .min_size(vec2(0.0, 28.0));
                    let resp = ui.add(button);
                    if resp.on_hover_text(path.display().to_string()).clicked() {
                        actions.push(Action::Scan(path.clone()));
                    }
                }
            });
        }
    }

    fn draw_scan_section(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let root: Option<PathBuf> = self
            .scan
            .as_ref()
            .map(|h| h.root.clone())
            .or_else(|| self.result.as_ref().map(|r| r.root.clone()));
        let Some(root) = root else {
            return;
        };

        // Breadcrumb row + rescan button
        ui.horizontal(|ui| {
            if let Some(parent) = parent_dir(&root) {
                let back = Button::new(RichText::new("Kembali").size(12.5).color(TEXT_SOFT))
                    .fill(ROW)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(8)
                    .min_size(vec2(0.0, 28.0));
                if ui.add(back).clicked() {
                    actions.push(Action::Scan(parent));
                }
                ui.add_space(4.0);
            } else {
                ui.add_space(1.0);
            }

            let crumbs = breadcrumbs(&root);
            for (index, crumb) in crumbs.iter().enumerate() {
                let is_current = index + 1 == crumbs.len();
                if index > 0 {
                    ui.label(RichText::new("/").size(12.0).color(MUTED));
                }
                let label = crumb_label(crumb);
                let resp = ui.selectable_label(
                    is_current,
                    RichText::new(label)
                        .size(12.5)
                        .color(if is_current { TEXT } else { TEXT_SOFT }),
                );
                if resp.clicked() && !is_current {
                    actions.push(Action::Scan(crumb.clone()));
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let scanning = self.scan.is_some();
                let button = Button::new(RichText::new("Pindai ulang").size(12.5).color(TEXT))
                    .fill(ROW)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(8)
                    .min_size(vec2(0.0, 28.0));
                if ui.add_enabled(!scanning, button).clicked() {
                    actions.push(Action::Scan(root.clone()));
                }
            });
        });
        ui.add_space(10.0);

        if let Some(handle) = &self.scan {
            self.draw_scanning(ui, handle, actions);
        } else if let Some(result) = &self.result {
            self.draw_result(ui, result, actions);
        }
    }

    fn draw_scanning(&self, ui: &mut Ui, handle: &ScanHandle, actions: &mut Vec<Action>) {
        let files = handle.progress.files.load(Ordering::Relaxed);
        let bytes = handle.progress.bytes.load(Ordering::Relaxed);
        Frame::new()
            .fill(CARD)
            .corner_radius(14)
            .stroke(Stroke::new(1.0, BORDER))
            .inner_margin(Margin::symmetric(18, 16))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new(format!("Memindai {} ...", handle.root.display()))
                                .size(13.5)
                                .color(TEXT),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} file ditemukan · {} terbaca",
                                format_count(files),
                                format_bytes(bytes)
                            ))
                            .size(12.0)
                            .color(MUTED),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let button =
                            Button::new(RichText::new("Hentikan").size(12.5).color(TEXT_SOFT))
                                .fill(ROW)
                                .stroke(Stroke::new(1.0, BORDER))
                                .corner_radius(8)
                                .min_size(vec2(0.0, 28.0));
                        if ui.add(button).clicked() {
                            actions.push(Action::Cancel);
                        }
                    });
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Folder tanpa izin akses atau tautan sistem dilewati. Folder besar bisa memakan waktu beberapa detik.",
                    )
                    .size(11.5)
                    .color(MUTED),
                );
            });
    }

    fn draw_result(&self, ui: &mut Ui, result: &ScanResult, actions: &mut Vec<Action>) {
        // Summary line
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
            ui.label(
                RichText::new(format!(
                    "{} item · {} · {} file · {}",
                    format_count(result.entries.len() as u64),
                    format_bytes(result.total_bytes),
                    format_count(result.total_files),
                    format_duration(result.elapsed)
                ))
                .size(12.0)
                .color(MUTED),
            );
            if result.cancelled {
                ui.label(
                    RichText::new("· Dihentikan, hasil mungkin belum lengkap")
                        .size(12.0)
                        .color(WARN),
                );
            } else if result.errors > 0 {
                ui.label(
                    RichText::new(format!(
                        "· {} item tidak bisa diakses",
                        format_count(result.errors)
                    ))
                    .size(12.0)
                    .color(MUTED),
                );
            }
        });
        ui.add_space(8.0);

        if result.total_bytes == 0 && result.entries.is_empty() {
            Frame::new()
                .fill(CARD)
                .corner_radius(14)
                .stroke(Stroke::new(1.0, BORDER))
                .inner_margin(18)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Folder ini kosong atau tidak bisa dibaca.")
                            .size(13.5)
                            .color(TEXT_SOFT),
                    );
                });
            return;
        }

        ui.columns(2, |cols| {
            // Left: direct children of the current folder
            {
                let ui = &mut cols[0];
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Terbesar di folder ini").size(14.0).color(TEXT));
                    ui.label(
                        RichText::new("klik folder untuk masuk")
                            .size(11.5)
                            .color(MUTED),
                    );
                });
                ui.add_space(8.0);
                if result.entries.is_empty() {
                    ui.label(
                        RichText::new("Tidak ada isi yang bisa ditampilkan.")
                            .size(12.5)
                            .color(MUTED),
                    );
                }
                for entry in result.entries.iter().take(MAX_ENTRIES_SHOWN) {
                    let share = fraction(entry.size, result.total_bytes);
                    let clicked = entry_row(ui, entry, share);
                    ui.add_space(6.0);
                    if clicked {
                        if entry.is_dir {
                            actions.push(Action::Scan(entry.path.clone()));
                        } else {
                            actions.push(Action::Reveal(entry.path.clone(), false));
                        }
                    }
                }
                if result.entries.len() > MAX_ENTRIES_SHOWN {
                    ui.label(
                        RichText::new(format!(
                            "Menampilkan {} dari {} item terbesar",
                            MAX_ENTRIES_SHOWN,
                            format_count(result.entries.len() as u64)
                        ))
                        .size(11.5)
                        .color(MUTED),
                    );
                }
            }

            // Right: largest individual files anywhere under the scanned root
            {
                let ui = &mut cols[1];
                ui.horizontal(|ui| {
                    ui.label(RichText::new("File terbesar").size(14.0).color(TEXT));
                    ui.label(
                        RichText::new("klik untuk buka di Explorer")
                            .size(11.5)
                            .color(MUTED),
                    );
                });
                ui.add_space(8.0);
                if result.top_files.is_empty() {
                    ui.label(
                        RichText::new("Tidak ada file yang bisa ditampilkan.")
                            .size(12.5)
                            .color(MUTED),
                    );
                }
                for file in result.top_files.iter().take(MAX_FILES_SHOWN) {
                    let share = fraction(file.size, result.total_bytes);
                    let clicked = file_row(ui, file, share);
                    ui.add_space(6.0);
                    if clicked {
                        actions.push(Action::Reveal(file.path.clone(), false));
                    }
                }
                if result.top_files.len() > MAX_FILES_SHOWN {
                    ui.label(
                        RichText::new(format!(
                            "Menampilkan {} dari {} file terbesar",
                            MAX_FILES_SHOWN,
                            result.top_files.len()
                        ))
                        .size(11.5)
                        .color(MUTED),
                    );
                }
            }
        });

        ui.add_space(10.0);
        Frame::new()
            .fill(CARD)
            .corner_radius(12)
            .stroke(Stroke::new(1.0, BORDER))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Tips: sebelum menghapus, buka dulu foldernya di Explorer. Jangan hapus file sistem seperti pagefile.sys, hiberfil.sys, atau isi folder Windows.",
                    )
                    .size(11.8)
                    .color(TEXT_SOFT),
                );
            });
    }
}

impl eframe::App for StorageApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.poll_scan();
        if self.last_refresh.elapsed() >= Duration::from_secs(3) {
            self.refresh_drives_now();
        }
        if self.scan.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }

        let mut actions = Vec::new();
        self.draw_header(ui, &mut actions);
        self.draw_body(ui, &mut actions);
        self.apply_actions(actions);
    }
}

fn configure_style(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 7.0);
        style.text_styles.insert(
            egui::TextStyle::Body,
            FontId::proportional(14.0),
        );
        style.text_styles.insert(
            egui::TextStyle::Button,
            FontId::proportional(13.5),
        );
        style.text_styles.insert(
            egui::TextStyle::Small,
            FontId::proportional(12.0),
        );
        style.text_styles.insert(
            egui::TextStyle::Heading,
            FontId::proportional(22.0),
        );

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.extreme_bg_color = ROW;
        v.faint_bg_color = CARD;
        v.override_text_color = Some(TEXT);
        v.hyperlink_color = ACCENT_SOFT;
        v.selection.bg_fill = CARD_SELECTED;
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.noninteractive.bg_fill = CARD;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.inactive.weak_bg_fill = ROW;
        v.widgets.inactive.bg_fill = ROW;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_SOFT);
        v.widgets.inactive.corner_radius = CornerRadius::same(8);
        v.widgets.hovered.weak_bg_fill = ROW_HOVER;
        v.widgets.hovered.bg_fill = ROW_HOVER;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.hovered.corner_radius = CornerRadius::same(8);
        v.widgets.active.weak_bg_fill = CARD_SELECTED;
        v.widgets.active.bg_fill = CARD_SELECTED;
        v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.active.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.active.corner_radius = CornerRadius::same(8);
        v.widgets.open.weak_bg_fill = ROW_HOVER;
        v.widgets.open.bg_fill = ROW_HOVER;
        v.widgets.open.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.open.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.open.corner_radius = CornerRadius::same(8);
    });
}

fn pick_default_drive(drives: &[DriveInfo]) -> Option<&DriveInfo> {
    let probe = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    if let Some(probe) = probe
        && let Some(drive) = drives.iter().find(|d| probe.starts_with(&d.mount))
    {
        return Some(drive);
    }
    drives
        .iter()
        .find(|d| d.mount == Path::new("C:\\"))
        .or_else(|| drives.first())
}

fn quick_paths() -> Vec<(&'static str, PathBuf)> {
    let mut out = Vec::new();
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    if let Some(home) = home {
        let candidates = [
            ("Profil Saya", home.clone()),
            ("Downloads", home.join("Downloads")),
            ("AppData", home.join("AppData").join("Local")),
        ];
        for (label, path) in candidates {
            if path.is_dir() {
                out.push((label, path));
            }
        }
    }
    let temp = std::env::temp_dir();
    if temp.is_dir() && !out.iter().any(|(_, p)| *p == temp) {
        out.push(("Temp", temp));
    }
    out
}

fn breadcrumbs(root: &Path) -> Vec<PathBuf> {
    let mut parts: Vec<PathBuf> = root.ancestors().map(Path::to_path_buf).collect();
    parts.reverse();
    parts
}

fn crumb_label(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    }
}

fn parent_dir(root: &Path) -> Option<PathBuf> {
    let parent = root.parent()?;
    if parent == root || parent.as_os_str().is_empty() {
        None
    } else {
        Some(parent.to_path_buf())
    }
}

fn fraction(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (part as f32 / whole as f32).clamp(0.0, 1.0)
    }
}

fn usage_color(used_fraction: f32) -> Color32 {
    if used_fraction >= 0.85 {
        DANGER
    } else if used_fraction >= 0.70 {
        WARN
    } else {
        GOOD
    }
}

fn paint_logo(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::same(10), ACCENT);
    let bar = |y: f32, w: f32, alpha: u8| {
        let r = Rect::from_min_size(
            pos2(rect.left() + 8.0, y),
            vec2(w, if y > rect.top() + 16.0 { 5.0 } else { 4.0 }),
        );
        p.rect_filled(
            r,
            CornerRadius::same(2),
            Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
        );
    };
    bar(rect.top() + 9.0, 18.0, 255);
    bar(rect.top() + 15.5, 12.0, 200);
    bar(rect.top() + 21.5, 15.0, 150);
}

#[allow(clippy::too_many_arguments)]
fn paint_ring(
    p: &Painter,
    center: Pos2,
    radius: f32,
    thickness: f32,
    fraction: f32,
    color: Color32,
    track: Color32,
    label: &str,
) {
    p.circle_stroke(center, radius, Stroke::new(thickness, track));
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction > 0.001 {
        let start = -std::f32::consts::FRAC_PI_2;
        let sweep = fraction * std::f32::consts::TAU;
        let steps = ((sweep / 0.09).ceil() as usize).max(2);
        let points: Vec<Pos2> = (0..=steps)
            .map(|i| {
                let angle = start + sweep * (i as f32 / steps as f32);
                center + vec2(angle.cos(), angle.sin()) * radius
            })
            .collect();
        if let (Some(&first), Some(&last)) = (points.first(), points.last()) {
            p.circle_filled(first, thickness * 0.5, color);
            p.circle_filled(last, thickness * 0.5, color);
        }
        p.add(Shape::line(points, Stroke::new(thickness, color)));
    }
    p.text(
        center,
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(17.0),
        TEXT,
    );
}

fn drive_card(ui: &mut Ui, drive: &DriveInfo, selected: bool, width: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 112.0), Sense::click());
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!(
            "{} · {} · {}",
            drive.mount.display(),
            drive.fs,
            drive.volume
        ));
    let hovered = resp.hovered();
    let fill = if selected {
        CARD_SELECTED
    } else if hovered {
        CARD_HOVER
    } else {
        CARD
    };
    let stroke = if selected {
        Stroke::new(1.5, ACCENT)
    } else if hovered {
        Stroke::new(1.0, BORDER_HOVER)
    } else {
        Stroke::new(1.0, BORDER)
    };

    let p = ui.painter_at(rect);
    p.rect(rect, CornerRadius::same(16), fill, stroke, StrokeKind::Inside);

    let used = drive.used();
    let used_fraction = drive.used_fraction();
    let status = usage_color(used_fraction);
    let center = pos2(rect.left() + 54.0, rect.center().y);
    paint_ring(
        &p,
        center,
        30.0,
        7.0,
        used_fraction,
        status,
        TRACK,
        &format!("{:.0}%", used_fraction * 100.0),
    );

    let text_x = rect.left() + 100.0;
    let title = drive.title();
    let title_rect = p.text(
        pos2(text_x, rect.top() + 28.0),
        Align2::LEFT_CENTER,
        &title,
        FontId::proportional(19.0),
        TEXT,
    );

    // Kind badge (SSD / HDD / Disk)
    let kind_color = if drive.kind == "SSD" { GOOD } else { ACCENT_SOFT };
    let kind_bg = if drive.kind == "SSD" {
        Color32::from_rgb(22, 50, 45)
    } else {
        Color32::from_rgb(29, 43, 70)
    };
    let badge_rect = Rect::from_min_size(
        pos2(title_rect.right() + 8.0, rect.top() + 18.0),
        vec2(38.0, 20.0),
    );
    p.rect_filled(badge_rect, CornerRadius::same(6), kind_bg);
    p.text(
        badge_rect.center(),
        Align2::CENTER_CENTER,
        drive.kind,
        FontId::proportional(10.5),
        kind_color,
    );
    if selected {
        let badge_rect = Rect::from_min_size(
            pos2(badge_rect.right() + 6.0, rect.top() + 18.0),
            vec2(44.0, 20.0),
        );
        p.rect_filled(badge_rect, CornerRadius::same(6), Color32::from_rgb(29, 43, 70));
        p.text(
            badge_rect.center(),
            Align2::CENTER_CENTER,
            "Aktif",
            FontId::proportional(10.5),
            ACCENT_SOFT,
        );
    }

    let sub = if drive.volume.is_empty() {
        drive.fs.clone()
    } else if drive.fs.is_empty() {
        drive.volume.clone()
    } else {
        format!("{} · {}", drive.volume, drive.fs)
    };
    p.text(
        pos2(text_x, rect.top() + 49.0),
        Align2::LEFT_CENTER,
        sub,
        FontId::proportional(11.8),
        MUTED,
    );
    p.text(
        pos2(text_x, rect.top() + 73.0),
        Align2::LEFT_CENTER,
        format!("Terpakai {} dari {}", format_bytes(used), format_bytes(drive.total)),
        FontId::proportional(12.5),
        TEXT_SOFT,
    );
    let free_fraction = 1.0 - used_fraction;
    p.text(
        pos2(text_x, rect.top() + 93.0),
        Align2::LEFT_CENTER,
        format!(
            "Sisa {} ({:.1}%)",
            format_bytes(drive.available),
            free_fraction * 100.0
        ),
        FontId::proportional(12.5),
        status,
    );

    // Wide card: show two big stat blocks on the right
    if width >= 680.0 {
        let divider_x = rect.right() - 286.0;
        p.vline(
            divider_x,
            egui::Rangef::new(rect.top() + 22.0, rect.bottom() - 22.0),
            Stroke::new(1.0, BORDER),
        );
        let stats = [
            (rect.right() - 26.0, format_bytes(used), "Terpakai", TEXT),
            (rect.right() - 170.0, format_bytes(drive.available), "Sisa", status),
        ];
        for (right_x, value, label, color) in stats {
            p.text(
                pos2(right_x, rect.top() + 44.0),
                Align2::RIGHT_CENTER,
                value,
                FontId::proportional(22.0),
                color,
            );
            p.text(
                pos2(right_x, rect.top() + 72.0),
                Align2::RIGHT_CENTER,
                label,
                FontId::proportional(11.8),
                MUTED,
            );
        }
    }

    resp
}

fn entry_row(ui: &mut Ui, entry: &Entry, share: f32) -> bool {
    let action = if entry.is_dir {
        "Buka folder ›"
    } else {
        "Buka di Explorer ›"
    };
    let tooltip = format!(
        "{}\n{} · {:.1}% dari total\n{}",
        entry.path.display(),
        format_bytes(entry.size),
        share * 100.0,
        if entry.is_dir {
            format!("{} file di dalamnya", format_count(entry.files))
        } else {
            "Klik untuk menampilkan di Explorer".to_string()
        }
    );
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip);
    let hovered = resp.hovered();
    let p = ui.painter_at(rect);
    p.rect_filled(
        rect,
        CornerRadius::same(10),
        if hovered { ROW_HOVER } else { ROW },
    );

    paint_item(
        &p,
        rect,
        &entry.name,
        entry.size,
        share,
        entry.is_dir,
        action,
        hovered,
    );
    resp.clicked()
}

fn file_row(ui: &mut Ui, file: &FileHit, share: f32) -> bool {
    let name = file
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.path.display().to_string());
    let tooltip = format!(
        "{}\n{} · {:.1}% dari total\nKlik untuk menampilkan di Explorer",
        file.path.display(),
        format_bytes(file.size),
        share * 100.0
    );
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip);
    let hovered = resp.hovered();
    let p = ui.painter_at(rect);
    p.rect_filled(
        rect,
        CornerRadius::same(10),
        if hovered { ROW_HOVER } else { ROW },
    );
    paint_item(
        &p,
        rect,
        &name,
        file.size,
        share,
        false,
        "Buka di Explorer ›",
        hovered,
    );
    resp.clicked()
}

#[allow(clippy::too_many_arguments)]
fn paint_item(
    p: &Painter,
    rect: Rect,
    name: &str,
    size: u64,
    share: f32,
    is_dir: bool,
    action: &str,
    hovered: bool,
) {
    let icon_rect = Rect::from_min_size(rect.min + vec2(12.0, 11.0), vec2(30.0, 30.0));
    p.rect_filled(
        icon_rect,
        CornerRadius::same(8),
        if is_dir { DIR_ICON_BG } else { FILE_ICON_BG },
    );
    paint_item_icon(
        p,
        icon_rect,
        is_dir,
        if is_dir { ACCENT_SOFT } else { TEXT_SOFT },
    );

    let right = rect.right() - 12.0;
    let size_text = format_bytes(size);
    let action_color = if hovered { ACCENT_SOFT } else { MUTED };
    let name_left = rect.left() + 52.0;
    let name_width = (right - 112.0 - name_left).max(40.0);
    let max_chars = ((name_width / 7.4).floor() as usize).clamp(8, 80);
    let shown = truncate_middle(name, max_chars);

    p.text(
        pos2(name_left, rect.top() + 18.0),
        Align2::LEFT_CENTER,
        shown,
        FontId::proportional(13.8),
        TEXT,
    );
    let bar_width = name_width.min(380.0);
    let bar_rect = Rect::from_min_size(pos2(name_left, rect.top() + 35.0), vec2(bar_width, 5.0));
    paint_bar(
        p,
        bar_rect,
        share,
        if is_dir { ACCENT } else { ACCENT_SOFT },
    );

    p.text(
        pos2(right, rect.top() + 18.0),
        Align2::RIGHT_CENTER,
        size_text,
        FontId::proportional(14.0),
        TEXT,
    );
    p.text(
        pos2(right, rect.top() + 37.0),
        Align2::RIGHT_CENTER,
        action,
        FontId::proportional(11.2),
        action_color,
    );
}

fn paint_item_icon(p: &Painter, rect: Rect, is_dir: bool, color: Color32) {
    let c = rect.center();
    if is_dir {
        let tab = Rect::from_min_size(pos2(c.x - 8.0, c.y - 7.0), vec2(8.0, 4.0));
        p.rect_filled(tab, CornerRadius::same(1), color);
        let body = Rect::from_min_size(pos2(c.x - 8.0, c.y - 4.0), vec2(16.0, 11.0));
        p.rect_filled(body, CornerRadius::same(2), color);
    } else {
        let body = Rect::from_min_size(pos2(c.x - 5.5, c.y - 8.0), vec2(11.0, 16.0));
        p.rect_filled(body, CornerRadius::same(2), color);
        let line = Stroke::new(1.4, Color32::from_rgb(21, 26, 35));
        p.line_segment([pos2(c.x - 2.5, c.y - 2.0), pos2(c.x + 2.5, c.y - 2.0)], line);
        p.line_segment([pos2(c.x - 2.5, c.y + 1.8), pos2(c.x + 2.5, c.y + 1.8)], line);
    }
}

fn paint_bar(p: &Painter, rect: Rect, fraction: f32, color: Color32) {
    let fraction = fraction.clamp(0.0, 1.0);
    p.rect_filled(rect, CornerRadius::same(3), TRACK);
    if fraction > 0.0 {
        let width = (rect.width() * fraction).clamp(3.0, rect.width());
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(width, rect.height())),
            CornerRadius::same(3),
            color,
        );
    }
}

fn truncate_middle(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 4 {
        return text.chars().take(max_chars).collect();
    }
    let keep = max_chars - 1;
    let head = keep.div_ceil(2);
    let tail = keep / 2;
    let chars: Vec<char> = text.chars().collect();
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[count - tail..]);
    out
}

fn app_icon() -> egui::IconData {
    const SIZE: u32 = 64;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let bars = [
        (16.0, 17.0, 48.0, 23.0, 255u8),
        (16.0, 29.0, 41.0, 35.0, 215u8),
        (16.0, 41.0, 44.0, 47.0, 175u8),
    ];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if !in_round_rect(px, py, 4.0, 4.0, 60.0, 60.0, 14.0) {
                continue;
            }
            let mut color = [ACCENT.r(), ACCENT.g(), ACCENT.b(), 255u8];
            for &(x0, y0, x1, y1, alpha) in &bars {
                if in_round_rect(px, py, x0, y0, x1, y1, 3.0) {
                    color = [255, 255, 255, alpha];
                }
            }
            let idx = ((y * SIZE + x) * 4) as usize;
            rgba[idx..idx + 4].copy_from_slice(&color);
        }
    }
    egui::IconData {
        rgba,
        width: SIZE,
        height: SIZE,
    }
}

fn in_round_rect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> bool {
    if px < x0 || px > x1 || py < y0 || py > y1 {
        return false;
    }
    let cx = px.clamp(x0 + radius, x1 - radius);
    let cy = py.clamp(y0 + radius, y1 - radius);
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy <= radius * radius
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Storage Viewer")
            .with_inner_size([1120.0, 800.0])
            .with_min_inner_size([880.0, 600.0])
            .with_icon(app_icon()),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Storage Viewer",
        options,
        Box::new(|cc| Ok(Box::new(StorageApp::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_truncation_keeps_both_ends() {
        assert_eq!(truncate_middle("short.txt", 20), "short.txt");
        let cut = truncate_middle("a-very-long-file-name-that-does-not-fit.bin", 16);
        assert_eq!(cut.chars().count(), 16);
        assert!(cut.starts_with("a-very-"));
        assert!(cut.ends_with(".bin"));
        assert!(cut.contains('…'));
    }

    #[test]
    fn parent_of_drive_root_is_none() {
        let root = if cfg!(windows) { Path::new("C:\\") } else { Path::new("/") };
        assert_eq!(parent_dir(root), None);
        let child = root.join("folder");
        assert_eq!(parent_dir(&child), Some(root.to_path_buf()));
    }

    #[test]
    fn usage_colors_follow_thresholds() {
        assert_eq!(usage_color(0.2), GOOD);
        assert_eq!(usage_color(0.75), WARN);
        assert_eq!(usage_color(0.92), DANGER);
    }
}
