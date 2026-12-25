// ============================================================================
// ui.rs — Fast Archiver Modern GTK 4 + libadwaita UI (NextBurn Standard)
// ============================================================================

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use adw::prelude::*;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use crate::config::ArchiverConfig;
use crate::engine::{
    self, BrowserRow, ConflictPolicy, Entry, Format, IconKind, ProgressInfo, ALL_FORMATS,
};
use crate::themes::{StudioTheme, ALL_THEMES};

const APP_ID: &str = "io.github.shaykadosh.FastArchiver";

const COL_TYPE_W: i32 = 135;
const COL_SIZE_W: i32 = 95;
const COL_PACKED_W: i32 = 95;
const COL_SAVED_W: i32 = 72;
const COL_KIND_W: i32 = 90;
const COL_ITEM_W: i32 = 280;

#[derive(Clone)]
struct QueueEntry {
    path: PathBuf,
    name: String,
    location: String,
    is_dir: bool,
}

enum UiEvent {
    TaskProgress(ProgressInfo),
    ListFinished {
        path: PathBuf,
        format: Format,
        disk_size: u64,
        result: Result<Vec<Entry>, String>,
    },
    ExtractFinished {
        dest: PathBuf,
        result: Result<usize, String>,
    },
    TestFinished {
        result: Result<(usize, u64), String>,
    },
    CompressFinished {
        output: PathBuf,
        result: Result<(), String>,
    },
    InputStatsReady {
        generation: u64,
        files: usize,
        bytes: u64,
    },
}

struct AppState {
    cfg: ArchiverConfig,
    css_provider: gtk::CssProvider,
    window: adw::ApplicationWindow,
    toast_overlay: adw::ToastOverlay,
    view_stack: adw::ViewStack,
    header_format_badge: gtk::Label,

    // Explorer widgets
    btn_open: gtk::Button,
    btn_extract_all: gtk::Button,
    btn_extract_sel: gtk::Button,
    btn_test: gtk::Button,
    conflict_dropdown: gtk::DropDown,
    btn_root: gtk::Button,
    btn_up: gtk::Button,
    breadcrumb_box: gtk::Box,
    search_entry: gtk::SearchEntry,
    explore_stack: gtk::Stack,
    explore_store: gio::ListStore,
    explore_sel: gtk::MultiSelection,
    sort_header_btns: [gtk::Button; 5],
    archive_stats_label: gtk::Label,

    // Create widgets
    btn_add_files: gtk::Button,
    btn_add_folder: gtk::Button,
    btn_remove_queue: gtk::Button,
    btn_clear_queue: gtk::Button,
    queue_stats_label: gtk::Label,
    queue_stack: gtk::Stack,
    queue_store: gio::ListStore,
    queue_sel: gtk::MultiSelection,
    format_combo: adw::ComboRow,
    level_row: adw::ActionRow,
    level_scale: gtk::Scale,
    output_entry: adw::EntryRow,
    btn_browse_output: gtk::Button,
    btn_create_archive: gtk::Button,

    // Bottom progress & telemetry card
    progress_bar: gtk::ProgressBar,
    phase_label: gtk::Label,
    pill_speed: gtk::Label,
    pill_progress: gtk::Label,
    pill_eta: gtk::Label,
    btn_cancel: gtk::Button,

    // State
    current_archive: Option<PathBuf>,
    current_format: Option<Format>,
    current_disk_size: u64,
    entries: Vec<Entry>,
    current_dir: String,
    search_query: String,
    sort_col: usize,
    sort_asc: bool,
    visible_rows: Vec<BrowserRow>,

    queue_items: Vec<QueueEntry>,
    stats_generation: u64,
    stats_cancel: Arc<AtomicBool>,

    busy: bool,
    task_label: String,
    task_started: Option<Instant>,
    cancel_flag: Arc<AtomicBool>,
    updating_ui: bool,
    ui_tx: async_channel::Sender<UiEvent>,
}

pub fn run() {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    let active_state: Rc<RefCell<Option<Rc<RefCell<AppState>>>>> = Rc::new(RefCell::new(None));

    {
        let active_state = Rc::clone(&active_state);
        app.connect_activate(move |app| {
            let st = ensure_window(app, &active_state);
            st.borrow().window.present();
        });
    }

    {
        let active_state = Rc::clone(&active_state);
        app.connect_open(move |app, files, _hint| {
            let st = ensure_window(app, &active_state);
            st.borrow().window.present();
            if let Some(first) = files.iter().find_map(|f| f.path()) {
                if first.is_file() {
                    start_list_archive(&st, first);
                }
            }
        });
    }

    app.run();
}

fn ensure_window(
    app: &adw::Application,
    slot: &Rc<RefCell<Option<Rc<RefCell<AppState>>>>>,
) -> Rc<RefCell<AppState>> {
    if let Some(existing) = slot.borrow().as_ref() {
        return Rc::clone(existing);
    }
    let st = build_ui(app);
    *slot.borrow_mut() = Some(Rc::clone(&st));
    st
}

fn build_ui(app: &adw::Application) -> Rc<RefCell<AppState>> {
    let cfg = ArchiverConfig::load();
    let theme = StudioTheme::by_index(cfg.theme_index);
    theme.apply_adwaita();

    let css_provider = gtk::CssProvider::new();
    css_provider.load_from_string(&theme.to_gtk_css());
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &css_provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Fast Archiver")
        .default_width(1060)
        .default_height(720)
        .width_request(760)
        .height_request(520)
        .build();
    window.add_css_class("archiver-win");

    // ── HeaderBar + ViewSwitcher + Hamburger Menu ───────────────────────────
    let view_stack = adw::ViewStack::new();
    view_stack.set_vexpand(true);
    view_stack.set_hexpand(true);

    let view_switcher = adw::ViewSwitcher::builder()
        .stack(&view_stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();

    let header = adw::HeaderBar::new();
    header.add_css_class("archiver-header");
    header.set_title_widget(Some(&view_switcher));

    let btn_header_open = gtk::Button::builder()
        .icon_name("document-open-symbolic")
        .tooltip_text("Open Archive (Ctrl+O)")
        .build();
    header.pack_start(&btn_header_open);

    let header_format_badge = gtk::Label::new(Some(""));
    header_format_badge.add_css_class("status-badge");
    header_format_badge.set_visible(false);
    header.pack_start(&header_format_badge);

    // Three-line Hamburger menu (exact NextBurn pattern)
    let main_menu = gio::Menu::new();
    let themes_menu = gio::Menu::new();
    for (idx, t) in ALL_THEMES.iter().enumerate() {
        themes_menu.append(Some(t.name), Some(&format!("win.theme::{idx}")));
    }
    main_menu.append_submenu(Some("Themes / ערכות צבעים"), &themes_menu);

    let sec_tools = gio::Menu::new();
    sec_tools.append(Some("Open Archive..."), Some("win.open"));
    sec_tools.append(Some("Test Integrity"), Some("win.test_archive"));
    main_menu.append_section(None, &sec_tools);

    let sec_about = gio::Menu::new();
    sec_about.append(Some("About Developer / אודות המפתח"), Some("win.about"));
    main_menu.append_section(None, &sec_about);

    let menu_btn = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&main_menu)
        .tooltip_text("Menu (Themes, Tools, About)")
        .build();
    header.pack_end(&menu_btn);

    // ═══════════════════════ TAB 1: ARCHIVE EXPLORER ═══════════════════════
    let explore_page = gtk::Box::new(gtk::Orientation::Vertical, 10);
    explore_page.set_margin_top(12);
    explore_page.set_margin_bottom(8);
    explore_page.set_margin_start(14);
    explore_page.set_margin_end(14);

    // Action Toolbar Card
    let explore_toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    explore_toolbar.add_css_class("explorer-card");
    explore_toolbar.add_css_class("toolbar-pad");

    let btn_open = make_pill_button("Open Archive", "document-open-symbolic", true, false);
    let btn_extract_all = make_pill_button("Extract All", "folder-download-symbolic", false, false);
    btn_extract_all.set_sensitive(false);
    let btn_extract_sel = make_pill_button("Extract Selected", "edit-copy-symbolic", false, false);
    btn_extract_sel.set_sensitive(false);
    let btn_test = make_pill_button("Test Integrity", "security-high-symbolic", false, false);
    btn_test.set_sensitive(false);

    let toolbar_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    toolbar_spacer.set_hexpand(true);

    let conflict_labels: Vec<&str> = [
        ConflictPolicy::Overwrite,
        ConflictPolicy::Skip,
        ConflictPolicy::AutoRename,
        ConflictPolicy::Error,
    ]
    .iter()
    .map(|p| p.label())
    .collect();
    let conflict_dropdown = gtk::DropDown::from_strings(&conflict_labels);
    conflict_dropdown.set_selected(conflict_to_index(cfg.conflict_policy));
    conflict_dropdown.set_valign(gtk::Align::Center);
    conflict_dropdown.set_tooltip_text(Some("Conflict handling when extracting files"));

    explore_toolbar.append(&btn_open);
    explore_toolbar.append(&btn_extract_all);
    explore_toolbar.append(&btn_extract_sel);
    explore_toolbar.append(&btn_test);
    explore_toolbar.append(&toolbar_spacer);
    explore_toolbar.append(&conflict_dropdown);
    explore_page.append(&explore_toolbar);

    // Navigation & Live Search Bar
    let nav_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);

    let btn_root = gtk::Button::builder()
        .icon_name("go-home-symbolic")
        .tooltip_text("Archive Root")
        .sensitive(false)
        .valign(gtk::Align::Center)
        .build();
    let btn_up = gtk::Button::builder()
        .icon_name("go-up-symbolic")
        .tooltip_text("Up one folder (Backspace)")
        .sensitive(false)
        .valign(gtk::Align::Center)
        .build();

    let breadcrumb_box = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    breadcrumb_box.set_valign(gtk::Align::Center);
    let crumb_scroll = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .min_content_height(32)
        .child(&breadcrumb_box)
        .build();
    crumb_scroll.add_css_class("breadcrumb-bar");

    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text("Search files...")
        .width_request(240)
        .valign(gtk::Align::Center)
        .tooltip_text("Filter files across the archive (Ctrl+F)")
        .build();

    nav_bar.append(&btn_root);
    nav_bar.append(&btn_up);
    nav_bar.append(&crumb_scroll);
    nav_bar.append(&search_entry);
    explore_page.append(&nav_bar);

    // Explorer Body Stack: Welcome StatusPage OR Virtualized File Browser
    let explore_stack = gtk::Stack::new();
    explore_stack.set_vexpand(true);
    explore_stack.set_hexpand(true);
    explore_stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    explore_stack.set_transition_duration(140);

    let welcome_open_btn = gtk::Button::builder()
        .label("Open Archive")
        .halign(gtk::Align::Center)
        .build();
    welcome_open_btn.add_css_class("suggested-action");
    welcome_open_btn.add_css_class("primary-action-btn");

    let welcome_page = adw::StatusPage::builder()
        .icon_name("package-x-generic-symbolic")
        .title("Drop an archive here or click to open")
        .description("Supports .tar.zst, .7z, .zip, .tar.gz, .tar.xz, .tar, .zst, .xz\nDrop regular files or folders anywhere to create a new archive")
        .child(&welcome_open_btn)
        .build();
    welcome_page.add_css_class("explorer-card");
    explore_stack.add_named(&welcome_page, Some("welcome"));

    // Browser Card
    let browser_card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    browser_card.add_css_class("explorer-card");
    browser_card.set_vexpand(true);
    browser_card.set_hexpand(true);
    browser_card.set_overflow(gtk::Overflow::Hidden);

    let header_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header_row.add_css_class("explorer-header");

    let hdr_name = make_sort_button("Name ▲", true, 0, gtk::Align::Start);
    let hdr_type = make_sort_button("Type", false, COL_TYPE_W, gtk::Align::Start);
    let hdr_size = make_sort_button("Size", false, COL_SIZE_W, gtk::Align::End);
    let hdr_packed = make_sort_button("Packed", false, COL_PACKED_W, gtk::Align::End);
    let hdr_saved = make_sort_button("Saved", false, COL_SAVED_W, gtk::Align::End);

    header_row.append(&hdr_name);
    header_row.append(&hdr_type);
    header_row.append(&hdr_size);
    header_row.append(&hdr_packed);
    header_row.append(&hdr_saved);
    browser_card.append(&header_row);

    let sort_header_btns = [hdr_name, hdr_type, hdr_size, hdr_packed, hdr_saved];

    let explore_store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let explore_sel = gtk::MultiSelection::new(Some(explore_store.clone()));
    let explore_factory = build_explorer_factory();
    let explore_listview = gtk::ListView::new(Some(explore_sel.clone()), Some(explore_factory));
    explore_listview.add_css_class("archive-list");
    explore_listview.set_vexpand(true);
    explore_listview.set_hexpand(true);
    explore_listview.set_single_click_activate(false);

    let explore_scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&explore_listview)
        .build();
    browser_card.append(&explore_scroll);

    explore_stack.add_named(&browser_card, Some("browser"));
    explore_stack.set_visible_child_name("welcome");
    explore_page.append(&explore_stack);

    // Archive Stats Strip
    let archive_stats_label = gtk::Label::new(Some("Ready — drop an archive or click Open Archive"));
    archive_stats_label.set_halign(gtk::Align::Start);
    archive_stats_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    archive_stats_label.add_css_class("muted-label");
    archive_stats_label.add_css_class("tnum");
    explore_page.append(&archive_stats_label);

    view_stack.add_titled_with_icon(
        &explore_page,
        Some("explore"),
        "Archive Explorer",
        "folder-open-symbolic",
    );

    // ═══════════════════════ TAB 2: CREATE ARCHIVE ═════════════════════════
    let create_page = gtk::Box::new(gtk::Orientation::Vertical, 10);
    create_page.set_margin_top(12);
    create_page.set_margin_bottom(8);
    create_page.set_margin_start(14);
    create_page.set_margin_end(14);

    let create_toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    create_toolbar.add_css_class("explorer-card");
    create_toolbar.add_css_class("toolbar-pad");

    let btn_add_files = make_pill_button("Add Files", "list-add-symbolic", true, false);
    let btn_add_folder = make_pill_button("Add Folder", "folder-new-symbolic", false, false);
    let btn_remove_queue = make_pill_button("Remove Selected", "list-remove-symbolic", false, false);
    btn_remove_queue.set_sensitive(false);
    let btn_clear_queue = make_pill_button("Clear All", "user-trash-symbolic", false, true);
    btn_clear_queue.set_sensitive(false);

    let q_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    q_spacer.set_hexpand(true);

    let queue_stats_label = gtk::Label::new(Some("Drop files or folders anywhere"));
    queue_stats_label.add_css_class("muted-label");
    queue_stats_label.add_css_class("tnum");
    queue_stats_label.set_ellipsize(gtk::pango::EllipsizeMode::End);

    create_toolbar.append(&btn_add_files);
    create_toolbar.append(&btn_add_folder);
    create_toolbar.append(&btn_remove_queue);
    create_toolbar.append(&btn_clear_queue);
    create_toolbar.append(&q_spacer);
    create_toolbar.append(&queue_stats_label);
    create_page.append(&create_toolbar);

    // Queue Body Stack: Empty StatusPage OR Queue ListView
    let queue_stack = gtk::Stack::new();
    queue_stack.set_vexpand(true);
    queue_stack.set_hexpand(true);
    queue_stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    queue_stack.set_transition_duration(140);

    let queue_empty = adw::StatusPage::builder()
        .icon_name("document-new-symbolic")
        .title("Drop files or folders here")
        .description("Use Add Files / Add Folder above, or drag items directly from Dolphin")
        .build();
    queue_empty.add_css_class("explorer-card");
    queue_empty.set_vexpand(true);
    queue_stack.add_named(&queue_empty, Some("empty"));

    let queue_card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    queue_card.add_css_class("explorer-card");
    queue_card.set_vexpand(true);
    queue_card.set_hexpand(true);
    queue_card.set_overflow(gtk::Overflow::Hidden);

    let q_hdr = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    q_hdr.add_css_class("explorer-header");

    let qh_item = gtk::Label::builder()
        .label("Item")
        .halign(gtk::Align::Start)
        .width_request(COL_ITEM_W)
        .build();
    let qh_kind = gtk::Label::builder()
        .label("Kind")
        .halign(gtk::Align::Start)
        .width_request(COL_KIND_W)
        .build();
    let qh_loc = gtk::Label::builder()
        .label("Location")
        .halign(gtk::Align::Start)
        .hexpand(true)
        .build();
    qh_item.add_css_class("muted-label");
    qh_kind.add_css_class("muted-label");
    qh_loc.add_css_class("muted-label");
    q_hdr.append(&qh_item);
    q_hdr.append(&qh_kind);
    q_hdr.append(&qh_loc);
    queue_card.append(&q_hdr);

    let queue_store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let queue_sel = gtk::MultiSelection::new(Some(queue_store.clone()));
    let queue_factory = build_queue_factory();
    let queue_listview = gtk::ListView::new(Some(queue_sel.clone()), Some(queue_factory));
    queue_listview.add_css_class("archive-list");
    queue_listview.set_vexpand(true);
    queue_listview.set_hexpand(true);

    let queue_scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&queue_listview)
        .build();
    queue_card.append(&queue_scroll);

    queue_stack.add_named(&queue_card, Some("list"));
    queue_stack.set_visible_child_name("empty");
    create_page.append(&queue_stack);

    // Archive Options Card (NextBurn AdwPreferencesGroup standard!)
    let grp_opts = adw::PreferencesGroup::builder()
        .title("Archive Options")
        .build();

    let format_labels: Vec<&str> = ALL_FORMATS.iter().map(|f| f.display_label()).collect();
    let format_combo = adw::ComboRow::builder()
        .title("Archive Format")
        .model(&gtk::StringList::new(&format_labels))
        .build();
    let init_fmt_idx = ALL_FORMATS
        .iter()
        .position(|&f| f == cfg.format)
        .unwrap_or(0) as u32;
    format_combo.set_selected(init_fmt_idx);

    let level_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 19.0, 1.0);
    level_scale.set_increments(1.0, 5.0);
    level_scale.set_round_digits(0);
    level_scale.set_draw_value(false);
    level_scale.set_value(cfg.level.clamp(0, 19) as f64);
    level_scale.set_width_request(240);
    level_scale.set_valign(gtk::Align::Center);
    level_scale.set_sensitive(cfg.format.supports_level());

    let level_row = adw::ActionRow::builder()
        .title("Compression Level")
        .subtitle(engine::compression_level_description(cfg.format, cfg.level))
        .build();
    level_row.add_suffix(&level_scale);

    let output_entry = adw::EntryRow::builder()
        .title("Output Archive Path")
        .build();
    let default_out = cfg
        .last_dir
        .clone()
        .or_else(dirs::desktop_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(format!("archive.{}", cfg.format.extension()));
    output_entry.set_text(&default_out.to_string_lossy());

    let btn_browse_output = gtk::Button::builder()
        .label("Browse...")
        .valign(gtk::Align::Center)
        .build();
    btn_browse_output.add_css_class("pill");
    output_entry.add_suffix(&btn_browse_output);

    grp_opts.add(&format_combo);
    grp_opts.add(&level_row);
    grp_opts.add(&output_entry);
    create_page.append(&grp_opts);

    // Centered Primary CTA (NextBurn START button style)
    let cta_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    cta_row.set_halign(gtk::Align::Center);
    cta_row.set_margin_top(2);
    cta_row.set_margin_bottom(2);

    let btn_create_archive = gtk::Button::builder()
        .label("📦  Create Archive")
        .sensitive(false)
        .build();
    btn_create_archive.add_css_class("suggested-action");
    btn_create_archive.add_css_class("primary-action-btn");
    cta_row.append(&btn_create_archive);
    create_page.append(&cta_row);

    view_stack.add_titled_with_icon(
        &create_page,
        Some("create"),
        "Create Archive",
        "package-x-generic-symbolic",
    );

    // ── Bottom Progress & Telemetry Card (pinned beneath ViewStack) ─────────
    let bottom_wrap = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bottom_wrap.set_margin_top(2);
    bottom_wrap.set_margin_bottom(12);
    bottom_wrap.set_margin_start(14);
    bottom_wrap.set_margin_end(14);

    let telemetry_card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    telemetry_card.add_css_class("explorer-card");
    telemetry_card.add_css_class("telemetry-pad");

    let progress_bar = gtk::ProgressBar::new();
    progress_bar.set_fraction(0.0);

    let telemetry_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);

    let phase_label = gtk::Label::new(Some("Idle"));
    phase_label.set_halign(gtk::Align::Start);
    phase_label.set_hexpand(true);
    phase_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    phase_label.add_css_class("phase-title");

    let pill_speed = make_telemetry_pill("Speed: -- MB/s");
    let pill_progress = make_telemetry_pill("Progress: 0%");
    let pill_eta = make_telemetry_pill("ETA: --:--");

    let btn_cancel = gtk::Button::builder()
        .label("Cancel")
        .sensitive(false)
        .valign(gtk::Align::Center)
        .build();
    btn_cancel.add_css_class("destructive-action");
    btn_cancel.add_css_class("pill");

    telemetry_row.append(&phase_label);
    telemetry_row.append(&pill_speed);
    telemetry_row.append(&pill_progress);
    telemetry_row.append(&pill_eta);
    telemetry_row.append(&btn_cancel);

    telemetry_card.append(&progress_bar);
    telemetry_card.append(&telemetry_row);
    bottom_wrap.append(&telemetry_card);

    // ── Assemble Window ─────────────────────────────────────────────────────
    let main_vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    main_vbox.append(&view_stack);
    main_vbox.append(&bottom_wrap);

    let toast_overlay = adw::ToastOverlay::new();
    toast_overlay.set_child(Some(&main_vbox));

    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&header);
    toolbar_view.set_content(Some(&toast_overlay));
    window.set_content(Some(&toolbar_view));

    let (ui_tx, ui_rx) = async_channel::unbounded::<UiEvent>();

    let state = Rc::new(RefCell::new(AppState {
        cfg,
        css_provider,
        window: window.clone(),
        toast_overlay,
        view_stack,
        header_format_badge,
        btn_open,
        btn_extract_all,
        btn_extract_sel,
        btn_test,
        conflict_dropdown,
        btn_root,
        btn_up,
        breadcrumb_box,
        search_entry,
        explore_stack,
        explore_store,
        explore_sel,
        sort_header_btns,
        archive_stats_label,
        btn_add_files,
        btn_add_folder,
        btn_remove_queue,
        btn_clear_queue,
        queue_stats_label,
        queue_stack,
        queue_store,
        queue_sel,
        format_combo,
        level_row,
        level_scale,
        output_entry,
        btn_browse_output,
        btn_create_archive,
        progress_bar,
        phase_label,
        pill_speed,
        pill_progress,
        pill_eta,
        btn_cancel,
        current_archive: None,
        current_format: None,
        current_disk_size: 0,
        entries: Vec::new(),
        current_dir: String::new(),
        search_query: String::new(),
        sort_col: 0,
        sort_asc: true,
        visible_rows: Vec::new(),
        queue_items: Vec::new(),
        stats_generation: 0,
        stats_cancel: Arc::new(AtomicBool::new(false)),
        busy: false,
        task_label: String::new(),
        task_started: None,
        cancel_flag: Arc::new(AtomicBool::new(false)),
        updating_ui: false,
        ui_tx,
    }));

    rebuild_breadcrumbs(&state);

    // ── Async Channel Event Loop (0% CPU at idle) ───────────────────────────
    {
        let st = Rc::clone(&state);
        glib::MainContext::default().spawn_local(async move {
            while let Ok(ev) = ui_rx.recv().await {
                handle_ui_event(&st, ev);
            }
        });
    }

    // ── Window Actions (Themes, Open, Test, About) ──────────────────────────
    setup_window_actions(&state);

    // ── Drag & Drop anywhere on window (multi-file FileList + single File) ──
    let drop_target = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
    drop_target.set_types(&[gdk::FileList::static_type(), gio::File::static_type()]);
    {
        let wrap = main_vbox.clone();
        drop_target.connect_enter(move |_, _, _| {
            wrap.add_css_class("drop-active");
            gdk::DragAction::COPY
        });
    }
    {
        let wrap = main_vbox.clone();
        drop_target.connect_leave(move |_| {
            wrap.remove_css_class("drop-active");
        });
    }
    {
        let st = Rc::clone(&state);
        let wrap = main_vbox.clone();
        drop_target.connect_drop(move |_, val, _, _| {
            wrap.remove_css_class("drop-active");
            if st.borrow().busy {
                return false;
            }
            let mut paths = Vec::new();
            if let Ok(list) = val.get::<gdk::FileList>() {
                for f in list.files() {
                    if let Some(p) = f.path() {
                        paths.push(p);
                    }
                }
            } else if let Ok(file) = val.get::<gio::File>() {
                if let Some(p) = file.path() {
                    paths.push(p);
                }
            }
            if paths.is_empty() {
                return false;
            }
            handle_files_dropped(&st, paths);
            true
        });
    }
    window.add_controller(drop_target);

    // ── Keyboard Shortcuts ──────────────────────────────────────────────────
    let key_ctrl = gtk::EventControllerKey::new();
    {
        let st = Rc::clone(&state);
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            if ctrl && (key == gdk::Key::o || key == gdk::Key::O) {
                open_archive_dialog(&st);
                return glib::Propagation::Stop;
            }
            if ctrl && (key == gdk::Key::f || key == gdk::Key::F) {
                let s = st.borrow();
                s.view_stack.set_visible_child_name("explore");
                s.search_entry.grab_focus();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Escape {
                let busy = st.borrow().busy;
                if busy {
                    cancel_active_task(&st);
                } else {
                    let has_search = !st.borrow().search_query.is_empty();
                    if has_search {
                        let se = st.borrow().search_entry.clone();
                        se.set_text("");
                    }
                }
                return glib::Propagation::Stop;
            }
            let focus_is_editable = gtk::prelude::GtkWindowExt::focus(&st.borrow().window)
                .map(|w| w.is::<gtk::Editable>() || w.is::<gtk::Text>())
                .unwrap_or(false);
            if !focus_is_editable {
                let page = st
                    .borrow()
                    .view_stack
                    .visible_child_name()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                if key == gdk::Key::BackSpace && page == "explore" {
                    go_up_dir(&st);
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Delete && page == "create" {
                    remove_selected_queue(&st);
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
    }
    window.add_controller(key_ctrl);

    // ── Widget Signals ──────────────────────────────────────────────────────
    {
        let st = Rc::clone(&state);
        btn_header_open.connect_clicked(move |_| open_archive_dialog(&st));
    }
    {
        let st = Rc::clone(&state);
        welcome_open_btn.connect_clicked(move |_| open_archive_dialog(&st));
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_open.clone();
        btn.connect_clicked(move |_| open_archive_dialog(&st));
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_extract_all.clone();
        btn.connect_clicked(move |_| prompt_and_extract(&st, false));
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_extract_sel.clone();
        btn.connect_clicked(move |_| prompt_and_extract(&st, true));
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_test.clone();
        btn.connect_clicked(move |_| start_test_archive(&st));
    }
    {
        let st = Rc::clone(&state);
        let dd = st.borrow().conflict_dropdown.clone();
        dd.connect_selected_notify(move |d| {
            let policy = index_to_conflict(d.selected());
            let mut s = st.borrow_mut();
            s.cfg.conflict_policy = policy;
            s.cfg.save();
        });
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_root.clone();
        btn.connect_clicked(move |_| {
            let changed = {
                let mut s = st.borrow_mut();
                if s.current_dir.is_empty() {
                    false
                } else {
                    s.current_dir.clear();
                    true
                }
            };
            if changed {
                refresh_explorer_rows(&st);
            }
        });
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_up.clone();
        btn.connect_clicked(move |_| go_up_dir(&st));
    }
    {
        let st = Rc::clone(&state);
        let se = st.borrow().search_entry.clone();
        se.connect_search_changed(move |entry| {
            let is_updating = st.borrow().updating_ui;
            if is_updating {
                return;
            }
            st.borrow_mut().search_query = entry.text().to_string();
            refresh_explorer_rows(&st);
        });
    }
    for col in 0..5 {
        let st = Rc::clone(&state);
        let btn = st.borrow().sort_header_btns[col].clone();
        btn.connect_clicked(move |_| {
            {
                let mut s = st.borrow_mut();
                if s.sort_col == col {
                    s.sort_asc = !s.sort_asc;
                } else {
                    s.sort_col = col;
                    s.sort_asc = true;
                }
            }
            refresh_explorer_rows(&st);
        });
    }
    {
        let st = Rc::clone(&state);
        let sel = st.borrow().explore_sel.clone();
        sel.connect_selection_changed(move |_, _, _| {
            update_archive_stats(&st);
            update_explorer_buttons(&st);
        });
    }
    {
        let st = Rc::clone(&state);
        explore_listview.connect_activate(move |_, pos| {
            let target_dir = st.borrow().visible_rows.get(pos as usize).and_then(|r| {
                if r.is_dir {
                    Some(r.full_path.clone())
                } else {
                    None
                }
            });
            if let Some(dir) = target_dir {
                let se = {
                    let mut s = st.borrow_mut();
                    s.updating_ui = true;
                    s.search_query.clear();
                    s.current_dir = dir;
                    s.search_entry.clone()
                };
                se.set_text("");
                st.borrow_mut().updating_ui = false;
                refresh_explorer_rows(&st);
            }
        });
    }

    // Create Tab Signals
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_add_files.clone();
        btn.connect_clicked(move |_| add_files_dialog(&st));
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_add_folder.clone();
        btn.connect_clicked(move |_| add_folder_dialog(&st));
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_remove_queue.clone();
        btn.connect_clicked(move |_| remove_selected_queue(&st));
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_clear_queue.clone();
        btn.connect_clicked(move |_| clear_queue(&st));
    }
    {
        let st = Rc::clone(&state);
        let sel = st.borrow().queue_sel.clone();
        sel.connect_selection_changed(move |_, _, _| {
            update_queue_buttons(&st);
        });
    }
    {
        let st = Rc::clone(&state);
        let fc = st.borrow().format_combo.clone();
        fc.connect_selected_notify(move |combo| {
            let idx = combo.selected() as usize;
            let Some(&fmt) = ALL_FORMATS.get(idx) else {
                return;
            };
            let (scale, level_row, out_entry, level, cur_out) = {
                let mut s = st.borrow_mut();
                s.cfg.format = fmt;
                s.cfg.save();
                (
                    s.level_scale.clone(),
                    s.level_row.clone(),
                    s.output_entry.clone(),
                    s.cfg.level,
                    s.output_entry.text().trim().to_string(),
                )
            };
            scale.set_sensitive(fmt.supports_level());
            level_row.set_subtitle(&engine::compression_level_description(fmt, level));
            if !cur_out.is_empty() {
                let updated = replace_archive_extension(Path::new(&cur_out), fmt);
                out_entry.set_text(&updated.to_string_lossy());
            }
        });
    }
    {
        let st = Rc::clone(&state);
        let scale = st.borrow().level_scale.clone();
        scale.connect_value_changed(move |sc| {
            let lv = sc.value().round() as i32;
            let (fmt, row) = {
                let mut s = st.borrow_mut();
                s.cfg.level = lv.clamp(0, 19);
                s.cfg.save();
                (s.cfg.format, s.level_row.clone())
            };
            row.set_subtitle(&engine::compression_level_description(fmt, lv));
        });
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_browse_output.clone();
        btn.connect_clicked(move |_| browse_output_dialog(&st));
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_create_archive.clone();
        btn.connect_clicked(move |_| start_compress(&st));
    }
    {
        let st = Rc::clone(&state);
        let btn = st.borrow().btn_cancel.clone();
        btn.connect_clicked(move |_| cancel_active_task(&st));
    }

    // Cancel background tasks cleanly on window close
    {
        let st = Rc::clone(&state);
        window.connect_close_request(move |_| {
            let s = st.borrow();
            s.cancel_flag.store(true, Ordering::Relaxed);
            s.stats_cancel.store(true, Ordering::Relaxed);
            s.cfg.save();
            glib::Propagation::Proceed
        });
    }

    state
}

fn setup_window_actions(st: &Rc<RefCell<AppState>>) {
    let win = st.borrow().window.clone();
    let init_idx = st.borrow().cfg.theme_index.to_string();

    let act_theme = gio::SimpleAction::new_stateful(
        "theme",
        Some(glib::VariantTy::STRING),
        &init_idx.to_variant(),
    );
    {
        let st = Rc::clone(st);
        act_theme.connect_activate(move |action, param| {
            if let Some(val_str) = param.and_then(|v| v.get::<String>()) {
                if let Ok(idx) = val_str.parse::<usize>() {
                    action.set_state(&val_str.to_variant());
                    let theme = StudioTheme::by_index(idx);
                    theme.apply_adwaita();
                    {
                        let mut s = st.borrow_mut();
                        s.css_provider.load_from_string(&theme.to_gtk_css());
                        s.cfg.theme_index = idx % ALL_THEMES.len();
                        s.cfg.save();
                        s.toast_overlay
                            .add_toast(adw::Toast::new(&format!("Theme: {}", theme.name)));
                    }
                }
            }
        });
    }
    win.add_action(&act_theme);

    let act_open = gio::SimpleAction::new("open", None);
    {
        let st = Rc::clone(st);
        act_open.connect_activate(move |_, _| open_archive_dialog(&st));
    }
    win.add_action(&act_open);

    let act_test = gio::SimpleAction::new("test_archive", None);
    {
        let st = Rc::clone(st);
        act_test.connect_activate(move |_, _| start_test_archive(&st));
    }
    win.add_action(&act_test);

    let act_about = gio::SimpleAction::new("about", None);
    {
        let st = Rc::clone(st);
        act_about.connect_activate(move |_, _| open_about_dialog(&st));
    }
    win.add_action(&act_about);
}

fn open_about_dialog(st: &Rc<RefCell<AppState>>) {
    let win = st.borrow().window.clone();

    let header = adw::HeaderBar::new();
    header.add_css_class("archiver-header");

    let content = gtk::Box::new(gtk::Orientation::Vertical, 14);
    content.set_margin_top(16);
    content.set_margin_bottom(22);
    content.set_margin_start(22);
    content.set_margin_end(22);

    let icon = gtk::Image::from_icon_name("package-x-generic-symbolic");
    icon.set_pixel_size(64);
    icon.add_css_class("icon-doc");

    let hero = gtk::Label::new(Some("Fast Archiver V1.0"));
    hero.add_css_class("about-hero-title");

    let tagline = gtk::Label::new(Some(
        "Modern Rust + GTK 4 + libadwaita Archive Explorer & Compressor\nWayland-native UI powered by a zero-bloat multi-threaded Rust engine",
    ));
    tagline.set_justify(gtk::Justification::Center);
    tagline.set_wrap(true);

    let dev_card = gtk::Box::new(gtk::Orientation::Vertical, 8);
    dev_card.add_css_class("about-dev-card");

    let lbl_dev_role = gtk::Label::new(Some("Developer / אודות המפתח"));
    lbl_dev_role.set_halign(gtk::Align::Start);
    lbl_dev_role.add_css_class("muted-label");

    let lbl_dev_name = gtk::Label::new(Some("Shay Kadosh — Studio Desktop Suite"));
    lbl_dev_name.set_halign(gtk::Align::Start);
    lbl_dev_name.add_css_class("about-dev-name");

    let lbl_features = gtk::Label::new(Some(
        "• Formats: .tar.zst, .7z, .zip, .tar.gz, .tar.xz, .tar, .zst, .xz\n\
         • Multi-threaded Zstandard (zstdmt) + Magic Bytes detection\n\
         • Selective extraction, conflict policies & integrity testing\n\
         • Safe atomic archive replacement & symlink/path traversal protection\n\
         • 12 Studio Color Themes (NextBurn Standard) with live switching",
    ));
    lbl_features.set_halign(gtk::Align::Start);
    lbl_features.set_wrap(true);

    dev_card.append(&lbl_dev_role);
    dev_card.append(&lbl_dev_name);
    dev_card.append(&lbl_features);

    let btn_ok = gtk::Button::builder().label("Close / סגור").build();
    btn_ok.add_css_class("pill");
    btn_ok.set_halign(gtk::Align::Center);

    content.append(&icon);
    content.append(&hero);
    content.append(&tagline);
    content.append(&dev_card);
    content.append(&btn_ok);

    let tb = adw::ToolbarView::new();
    tb.add_top_bar(&header);
    tb.set_content(Some(&content));

    let dlg = adw::Dialog::builder()
        .title("About Fast Archiver")
        .content_width(460)
        .child(&tb)
        .build();
    dlg.add_css_class("archiver-dialog");

    {
        let d = dlg.clone();
        btn_ok.connect_clicked(move |_| {
            d.close();
        });
    }

    dlg.present(Some(&win));
}

// ── ListView Row Factories ──────────────────────────────────────────────────

fn build_explorer_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();

    factory.connect_setup(|_, list_item| {
        let Some(item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row_box.set_margin_start(8);
        row_box.set_margin_end(8);
        row_box.set_valign(gtk::Align::Center);

        let icon = gtk::Image::new();
        icon.set_pixel_size(18);
        icon.set_valign(gtk::Align::Center);

        let lbl_name = gtk::Label::new(None);
        lbl_name.set_halign(gtk::Align::Start);
        lbl_name.set_hexpand(true);
        lbl_name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);

        let lbl_type = gtk::Label::new(None);
        lbl_type.set_halign(gtk::Align::Start);
        lbl_type.set_width_request(COL_TYPE_W);
        lbl_type.set_ellipsize(gtk::pango::EllipsizeMode::End);
        lbl_type.add_css_class("muted-label");

        let lbl_size = gtk::Label::new(None);
        lbl_size.set_halign(gtk::Align::End);
        lbl_size.set_width_request(COL_SIZE_W);
        lbl_size.add_css_class("tnum");

        let lbl_packed = gtk::Label::new(None);
        lbl_packed.set_halign(gtk::Align::End);
        lbl_packed.set_width_request(COL_PACKED_W);
        lbl_packed.add_css_class("muted-label");
        lbl_packed.add_css_class("tnum");

        let lbl_saved = gtk::Label::new(None);
        lbl_saved.set_halign(gtk::Align::End);
        lbl_saved.set_width_request(COL_SAVED_W);
        lbl_saved.add_css_class("tnum");

        row_box.append(&icon);
        row_box.append(&lbl_name);
        row_box.append(&lbl_type);
        row_box.append(&lbl_size);
        row_box.append(&lbl_packed);
        row_box.append(&lbl_saved);
        item.set_child(Some(&row_box));
    });

    factory.connect_bind(|_, list_item| {
        let Some(item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(row_box) = item.child().and_then(|w| w.downcast::<gtk::Box>().ok()) else {
            return;
        };
        let Some(boxed) = item.item().and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) else {
            return;
        };
        let row = boxed.borrow::<BrowserRow>();

        let Some(icon_w) = row_box.first_child() else {
            return;
        };
        let Some(icon) = icon_w.downcast_ref::<gtk::Image>() else {
            return;
        };
        let Some(name_w) = icon_w.next_sibling() else {
            return;
        };
        let Some(type_w) = name_w.next_sibling() else {
            return;
        };
        let Some(size_w) = type_w.next_sibling() else {
            return;
        };
        let Some(packed_w) = size_w.next_sibling() else {
            return;
        };
        let Some(saved_w) = packed_w.next_sibling() else {
            return;
        };

        let kind = engine::icon_kind_for_entry(&row.name, row.is_dir);
        let (icon_name, icon_cls) = icon_spec(kind);
        icon.set_icon_name(Some(icon_name));
        for cls in [
            "icon-folder",
            "icon-archive",
            "icon-code",
            "icon-image",
            "icon-media",
            "icon-doc",
            "icon-file",
        ] {
            icon.remove_css_class(cls);
        }
        icon.add_css_class(icon_cls);

        if let Some(lbl) = name_w.downcast_ref::<gtk::Label>() {
            if row.is_dir {
                lbl.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(&row.name)));
            } else {
                lbl.set_text(&row.name);
            }
        }
        if let Some(lbl) = type_w.downcast_ref::<gtk::Label>() {
            lbl.set_text(&row.kind_label);
        }
        if let Some(lbl) = size_w.downcast_ref::<gtk::Label>() {
            lbl.set_text(&engine::format_opt_size(row.size));
        }
        if let Some(lbl) = packed_w.downcast_ref::<gtk::Label>() {
            lbl.set_text(&engine::format_opt_size(row.compressed));
        }
        if let Some(lbl) = saved_w.downcast_ref::<gtk::Label>() {
            lbl.set_text(&engine::ratio_percent_text(row.size, row.compressed));
            lbl.remove_css_class("ratio-good");
            lbl.remove_css_class("muted-label");
            match engine::ratio_percent_value(row.size, row.compressed) {
                Some(v) if v > 0.5 => lbl.add_css_class("ratio-good"),
                _ => lbl.add_css_class("muted-label"),
            }
        }
    });

    factory
}

fn build_queue_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();

    factory.connect_setup(|_, list_item| {
        let Some(item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row_box.set_margin_start(8);
        row_box.set_margin_end(8);
        row_box.set_valign(gtk::Align::Center);

        let icon = gtk::Image::new();
        icon.set_pixel_size(18);

        let lbl_item = gtk::Label::new(None);
        lbl_item.set_halign(gtk::Align::Start);
        lbl_item.set_width_request(COL_ITEM_W - 26);
        lbl_item.set_ellipsize(gtk::pango::EllipsizeMode::Middle);

        let lbl_kind = gtk::Label::new(None);
        lbl_kind.set_halign(gtk::Align::Start);
        lbl_kind.set_width_request(COL_KIND_W);
        lbl_kind.add_css_class("muted-label");

        let lbl_loc = gtk::Label::new(None);
        lbl_loc.set_halign(gtk::Align::Start);
        lbl_loc.set_hexpand(true);
        lbl_loc.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        lbl_loc.add_css_class("muted-label");

        row_box.append(&icon);
        row_box.append(&lbl_item);
        row_box.append(&lbl_kind);
        row_box.append(&lbl_loc);
        item.set_child(Some(&row_box));
    });

    factory.connect_bind(|_, list_item| {
        let Some(item) = list_item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(row_box) = item.child().and_then(|w| w.downcast::<gtk::Box>().ok()) else {
            return;
        };
        let Some(boxed) = item.item().and_then(|o| o.downcast::<glib::BoxedAnyObject>().ok()) else {
            return;
        };
        let q = boxed.borrow::<QueueEntry>();

        let Some(icon_w) = row_box.first_child() else {
            return;
        };
        let Some(icon) = icon_w.downcast_ref::<gtk::Image>() else {
            return;
        };
        let Some(name_w) = icon_w.next_sibling() else {
            return;
        };
        let Some(kind_w) = name_w.next_sibling() else {
            return;
        };
        let Some(loc_w) = kind_w.next_sibling() else {
            return;
        };

        let kind = engine::icon_kind_for_entry(&q.name, q.is_dir);
        let (icon_name, icon_cls) = icon_spec(kind);
        icon.set_icon_name(Some(icon_name));
        for cls in [
            "icon-folder",
            "icon-archive",
            "icon-code",
            "icon-image",
            "icon-media",
            "icon-doc",
            "icon-file",
        ] {
            icon.remove_css_class(cls);
        }
        icon.add_css_class(icon_cls);

        if let Some(lbl) = name_w.downcast_ref::<gtk::Label>() {
            lbl.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(&q.name)));
        }
        if let Some(lbl) = kind_w.downcast_ref::<gtk::Label>() {
            lbl.set_text(if q.is_dir { "Folder" } else { "File" });
        }
        if let Some(lbl) = loc_w.downcast_ref::<gtk::Label>() {
            lbl.set_text(&q.location);
        }
    });

    factory
}

fn icon_spec(kind: IconKind) -> (&'static str, &'static str) {
    match kind {
        IconKind::Folder => ("folder-symbolic", "icon-folder"),
        IconKind::Archive => ("package-x-generic-symbolic", "icon-archive"),
        IconKind::Code => ("text-x-script-symbolic", "icon-code"),
        IconKind::Image => ("image-x-generic-symbolic", "icon-image"),
        IconKind::Media => ("multimedia-player-symbolic", "icon-media"),
        IconKind::Document => ("text-x-generic-symbolic", "icon-doc"),
        IconKind::File => ("application-x-executable-symbolic", "icon-file"),
    }
}

// ── File Dialogs & Operations ───────────────────────────────────────────────

fn open_archive_dialog(st: &Rc<RefCell<AppState>>) {
    let (win, last_dir, busy) = {
        let s = st.borrow();
        (s.window.clone(), s.cfg.last_dir.clone(), s.busy)
    };
    if busy {
        return;
    }

    let filter_archives = gtk::FileFilter::new();
    filter_archives.set_name(Some("Archives (.tar.zst, .7z, .zip, .tar.gz, .tar.xz, .tar, .zst, .xz)"));
    for pat in [
        "*.zip", "*.7z", "*.tar", "*.tgz", "*.txz", "*.gz", "*.zst", "*.zstd", "*.xz",
        "*.tar.gz", "*.tar.xz", "*.tar.zst", "*.tar.zstd",
    ] {
        filter_archives.add_pattern(pat);
    }
    let filter_all = gtk::FileFilter::new();
    filter_all.set_name(Some("All Files"));
    filter_all.add_pattern("*");

    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter_archives);
    filters.append(&filter_all);

    let builder = gtk::FileDialog::builder()
        .title("Open Archive")
        .filters(&filters)
        .default_filter(&filter_archives)
        .modal(true);
    let dialog = if let Some(dir) = last_dir.filter(|d| d.exists()) {
        builder.initial_folder(&gio::File::for_path(dir)).build()
    } else {
        builder.build()
    };

    let st_ref = Rc::clone(st);
    dialog.open(Some(&win), gio::Cancellable::NONE, move |res| {
        if let Ok(file) = res {
            if let Some(path) = file.path() {
                if let Some(parent) = path.parent() {
                    let mut s = st_ref.borrow_mut();
                    s.cfg.last_dir = Some(parent.to_path_buf());
                    s.cfg.save();
                }
                start_list_archive(&st_ref, path);
            }
        }
    });
}

fn add_files_dialog(st: &Rc<RefCell<AppState>>) {
    let (win, last_dir) = {
        let s = st.borrow();
        (s.window.clone(), s.cfg.last_dir.clone())
    };
    let builder = gtk::FileDialog::builder()
        .title("Select Files to Compress")
        .modal(true);
    let dialog = if let Some(dir) = last_dir.filter(|d| d.exists()) {
        builder.initial_folder(&gio::File::for_path(dir)).build()
    } else {
        builder.build()
    };

    let st_ref = Rc::clone(st);
    dialog.open_multiple(Some(&win), gio::Cancellable::NONE, move |res| {
        if let Ok(model) = res {
            let mut paths = Vec::new();
            for i in 0..model.n_items() {
                if let Some(f) = model.item(i).and_then(|o| o.downcast::<gio::File>().ok()) {
                    if let Some(p) = f.path() {
                        paths.push(p);
                    }
                }
            }
            if !paths.is_empty() {
                if let Some(parent) = paths[0].parent() {
                    let mut s = st_ref.borrow_mut();
                    s.cfg.last_dir = Some(parent.to_path_buf());
                    s.cfg.save();
                }
                add_to_queue(&st_ref, paths);
            }
        }
    });
}

fn add_folder_dialog(st: &Rc<RefCell<AppState>>) {
    let (win, last_dir) = {
        let s = st.borrow();
        (s.window.clone(), s.cfg.last_dir.clone())
    };
    let builder = gtk::FileDialog::builder()
        .title("Select Folder to Compress")
        .modal(true);
    let dialog = if let Some(dir) = last_dir.filter(|d| d.exists()) {
        builder.initial_folder(&gio::File::for_path(dir)).build()
    } else {
        builder.build()
    };

    let st_ref = Rc::clone(st);
    dialog.select_folder(Some(&win), gio::Cancellable::NONE, move |res| {
        if let Ok(file) = res {
            if let Some(path) = file.path() {
                if let Some(parent) = path.parent() {
                    let mut s = st_ref.borrow_mut();
                    s.cfg.last_dir = Some(parent.to_path_buf());
                    s.cfg.save();
                }
                add_to_queue(&st_ref, vec![path]);
            }
        }
    });
}

fn browse_output_dialog(st: &Rc<RefCell<AppState>>) {
    let (win, cur_str, fmt) = {
        let s = st.borrow();
        (
            s.window.clone(),
            s.output_entry.text().trim().to_string(),
            s.cfg.format,
        )
    };
    let cur = PathBuf::from(&cur_str);
    let mut builder = gtk::FileDialog::builder()
        .title("Save Archive As")
        .modal(true);
    if let Some(parent) = cur.parent().filter(|p| p.exists()) {
        builder = builder.initial_folder(&gio::File::for_path(parent));
    }
    if let Some(name) = cur.file_name().and_then(|s| s.to_str()) {
        builder = builder.initial_name(name);
    }
    let dialog = builder.build();

    let st_ref = Rc::clone(st);
    dialog.save(Some(&win), gio::Cancellable::NONE, move |res| {
        if let Ok(file) = res {
            if let Some(chosen) = file.path() {
                let final_path = if Format::from_path(&chosen).is_some() {
                    chosen
                } else {
                    replace_archive_extension(&chosen, fmt)
                };
                let out_entry = st_ref.borrow().output_entry.clone();
                out_entry.set_text(&final_path.to_string_lossy());
            }
        }
    });
}

fn prompt_and_extract(st: &Rc<RefCell<AppState>>, selected_only: bool) {
    let (win, archive, last_dir, policy, selected_paths) = {
        let s = st.borrow();
        if s.busy {
            return;
        }
        let Some(archive) = s.current_archive.clone() else {
            return;
        };
        let sel_paths = if selected_only {
            let bitset = s.explore_sel.selection();
            let count = bitset.size();
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                let idx = bitset.nth(i as u32) as usize;
                if let Some(r) = s.visible_rows.get(idx) {
                    out.push(r.full_path.clone());
                }
            }
            if out.is_empty() {
                return;
            }
            Some(out)
        } else {
            None
        };
        (
            s.window.clone(),
            archive,
            s.cfg.last_dir.clone(),
            s.cfg.conflict_policy,
            sel_paths,
        )
    };

    let title = if selected_only {
        "Extract Selected Items To..."
    } else {
        "Extract All Files To..."
    };
    let builder = gtk::FileDialog::builder().title(title).modal(true);
    let init_dir = last_dir
        .filter(|d| d.exists())
        .or_else(|| archive.parent().map(Path::to_path_buf));
    let dialog = if let Some(dir) = init_dir {
        builder.initial_folder(&gio::File::for_path(dir)).build()
    } else {
        builder.build()
    };

    let st_ref = Rc::clone(st);
    dialog.select_folder(Some(&win), gio::Cancellable::NONE, move |res| {
        if let Ok(file) = res {
            if let Some(dest) = file.path() {
                let (tx, cancel) = {
                    let mut s = st_ref.borrow_mut();
                    s.cfg.last_dir = Some(dest.clone());
                    s.cfg.save();
                    (s.ui_tx.clone(), Arc::clone(&s.cancel_flag))
                };
                let label = if selected_only {
                    "Extracting selected..."
                } else {
                    "Extracting archive..."
                };
                set_busy(&st_ref, true, label);
                let arch = archive.clone();
                let dest_bg = dest.clone();
                thread::spawn(move || {
                    let tx_p = tx.clone();
                    let res = engine::extract_with_options(
                        &arch,
                        &dest_bg,
                        selected_paths.as_deref(),
                        policy,
                        &cancel,
                        |info| {
                            let _ = tx_p.send_blocking(UiEvent::TaskProgress(info.clone()));
                        },
                    )
                    .map_err(|e| format!("{e:#}"));
                    let _ = tx.send_blocking(UiEvent::ExtractFinished { dest, result: res });
                });
            }
        }
    });
}

fn start_list_archive(st: &Rc<RefCell<AppState>>, path: PathBuf) {
    let Some(format) = Format::detect(&path) else {
        let msg = format!("Unsupported archive format: {}", path.display());
        set_status(st, &msg, true, false);
        show_toast(st, &msg);
        return;
    };
    let disk_size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".to_string());

    {
        let s = st.borrow();
        if s.busy {
            return;
        }
        s.view_stack.set_visible_child_name("explore");
    }
    set_busy(st, true, &format!("Reading {name}..."));

    let (tx, cancel) = {
        let s = st.borrow();
        (s.ui_tx.clone(), Arc::clone(&s.cancel_flag))
    };
    thread::spawn(move || {
        let tx_p = tx.clone();
        let res = engine::list_archive_with_cancel(&path, &cancel, |info| {
            let _ = tx_p.send_blocking(UiEvent::TaskProgress(info.clone()));
        })
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send_blocking(UiEvent::ListFinished {
            path,
            format,
            disk_size,
            result: res,
        });
    });
}

fn start_test_archive(st: &Rc<RefCell<AppState>>) {
    let (archive, busy, tx, cancel) = {
        let s = st.borrow();
        (
            s.current_archive.clone(),
            s.busy,
            s.ui_tx.clone(),
            Arc::clone(&s.cancel_flag),
        )
    };
    if busy {
        return;
    }
    let Some(archive) = archive else {
        return;
    };
    set_busy(st, true, "Verifying archive integrity...");
    thread::spawn(move || {
        let tx_p = tx.clone();
        let res = engine::test_archive(&archive, &cancel, |info| {
            let _ = tx_p.send_blocking(UiEvent::TaskProgress(info.clone()));
        })
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send_blocking(UiEvent::TestFinished { result: res });
    });
}

fn start_compress(st: &Rc<RefCell<AppState>>) {
    let (busy, inputs, out_str, format, level, tx, cancel) = {
        let s = st.borrow();
        (
            s.busy,
            s.queue_items.iter().map(|i| i.path.clone()).collect::<Vec<_>>(),
            s.output_entry.text().trim().to_string(),
            s.cfg.format,
            s.cfg.level,
            s.ui_tx.clone(),
            Arc::clone(&s.cancel_flag),
        )
    };
    if busy {
        return;
    }
    if inputs.is_empty() {
        set_status(st, "Add at least one file or folder first.", true, false);
        show_toast(st, "Add at least one file or folder first.");
        return;
    }
    if out_str.is_empty() {
        set_status(st, "Specify an output archive path.", true, false);
        show_toast(st, "Specify an output archive path.");
        return;
    }
    if format.is_single_stream() && (inputs.len() != 1 || inputs[0].is_dir()) {
        let msg = "Single-file formats (.zst / .xz) accept exactly one file. Switch to tar.zst or tar.xz.";
        set_status(st, msg, true, false);
        show_toast(st, msg);
        return;
    }

    let output = PathBuf::from(out_str);
    set_busy(st, true, &format!("Compressing ({})...", format.short_badge()));

    thread::spawn(move || {
        let refs: Vec<&Path> = inputs.iter().map(PathBuf::as_path).collect();
        let tx_p = tx.clone();
        let res = engine::compress_with_cancel(
            &refs,
            &output,
            format,
            level,
            &cancel,
            |info| {
                let _ = tx_p.send_blocking(UiEvent::TaskProgress(info.clone()));
            },
        )
        .map_err(|e| format!("{e:#}"));
        let _ = tx.send_blocking(UiEvent::CompressFinished { output, result: res });
    });
}

fn handle_files_dropped(st: &Rc<RefCell<AppState>>, paths: Vec<PathBuf>) {
    let active_page = st
        .borrow()
        .view_stack
        .visible_child_name()
        .map(|s| s.to_string())
        .unwrap_or_default();

    if paths.len() == 1
        && paths[0].is_file()
        && Format::detect(&paths[0]).is_some()
        && active_page == "explore"
    {
        start_list_archive(st, paths[0].clone());
    } else {
        st.borrow().view_stack.set_visible_child_name("create");
        add_to_queue(st, paths);
    }
}

fn add_to_queue(st: &Rc<RefCell<AppState>>, paths: Vec<PathBuf>) {
    let (store, stack, out_entry, suggested) = {
        let mut s = st.borrow_mut();
        let was_empty = s.queue_items.is_empty();
        let mut first_added: Option<PathBuf> = None;
        let existing: std::collections::HashSet<PathBuf> =
            s.queue_items.iter().map(|i| i.path.clone()).collect();

        let mut added = Vec::new();
        for path in paths {
            if existing.contains(&path) {
                continue;
            }
            let is_dir = path.is_dir();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let location = path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            if first_added.is_none() {
                first_added = Some(path.clone());
            }
            let entry = QueueEntry {
                path,
                name,
                location,
                is_dir,
            };
            s.queue_items.push(entry.clone());
            added.push(glib::BoxedAnyObject::new(entry));
        }

        let suggested = if was_empty {
            first_added.and_then(|first| {
                let stem = first
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .filter(|n| !n.is_empty())
                    .unwrap_or("archive");
                first
                    .parent()
                    .map(|p| p.join(format!("{stem}.{}", s.cfg.format.extension())))
            })
        } else {
            None
        };

        let store = s.queue_store.clone();
        let stack = s.queue_stack.clone();
        let out_entry = s.output_entry.clone();
        (store, stack, out_entry, (added, suggested))
    };

    if !suggested.0.is_empty() {
        let objs: Vec<glib::Object> = suggested
            .0
            .into_iter()
            .map(|b| b.upcast::<glib::Object>())
            .collect();
        let pos = store.n_items();
        store.splice(pos, 0, &objs);
    }
    if let Some(path) = suggested.1 {
        out_entry.set_text(&path.to_string_lossy());
    }
    stack.set_visible_child_name(if store.n_items() > 0 { "list" } else { "empty" });
    update_queue_buttons(st);
    recompute_queue_stats(st);
}

fn remove_selected_queue(st: &Rc<RefCell<AppState>>) {
    let (store, stack, indices) = {
        let s = st.borrow();
        let bitset = s.queue_sel.selection();
        let count = bitset.size();
        if count == 0 {
            return;
        }
        let mut idx_set = std::collections::HashSet::with_capacity(count as usize);
        for i in 0..count {
            idx_set.insert(bitset.nth(i as u32) as usize);
        }
        (s.queue_store.clone(), s.queue_stack.clone(), idx_set)
    };

    let objs: Vec<glib::Object> = {
        let mut s = st.borrow_mut();
        let mut i = 0;
        s.queue_items.retain(|_| {
            let keep = !indices.contains(&i);
            i += 1;
            keep
        });
        s.queue_items
            .iter()
            .cloned()
            .map(|e| glib::BoxedAnyObject::new(e).upcast::<glib::Object>())
            .collect()
    };

    store.splice(0, store.n_items(), &objs);
    stack.set_visible_child_name(if store.n_items() > 0 { "list" } else { "empty" });
    update_queue_buttons(st);
    recompute_queue_stats(st);
}

fn clear_queue(st: &Rc<RefCell<AppState>>) {
    let (store, stack) = {
        let mut s = st.borrow_mut();
        s.queue_items.clear();
        (s.queue_store.clone(), s.queue_stack.clone())
    };
    store.remove_all();
    stack.set_visible_child_name("empty");
    update_queue_buttons(st);
    recompute_queue_stats(st);
}

fn recompute_queue_stats(st: &Rc<RefCell<AppState>>) {
    let (paths, gen, cancel, tx, lbl) = {
        let mut s = st.borrow_mut();
        s.stats_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        s.stats_cancel = Arc::clone(&cancel);
        s.stats_generation += 1;
        let gen = s.stats_generation;
        let paths: Vec<PathBuf> = s.queue_items.iter().map(|i| i.path.clone()).collect();
        (paths, gen, cancel, s.ui_tx.clone(), s.queue_stats_label.clone())
    };

    if paths.is_empty() {
        lbl.set_text("Drop files or folders anywhere");
        return;
    }
    lbl.set_text("Scanning input size...");

    thread::spawn(move || {
        let (files, bytes) = engine::collect_input_stats_with_cancel(&paths, &cancel);
        if !cancel.load(Ordering::Relaxed) {
            let _ = tx.send_blocking(UiEvent::InputStatsReady {
                generation: gen,
                files,
                bytes,
            });
        }
    });
}

fn cancel_active_task(st: &Rc<RefCell<AppState>>) {
    let busy = {
        let s = st.borrow();
        if s.busy {
            s.cancel_flag.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    };
    if busy {
        set_status(st, "Cancelling...", false, false);
    }
}

fn go_up_dir(st: &Rc<RefCell<AppState>>) {
    let changed = {
        let mut s = st.borrow_mut();
        if s.current_dir.is_empty() {
            false
        } else {
            if let Some((parent, _)) = s.current_dir.rsplit_once('/') {
                s.current_dir = parent.to_string();
            } else {
                s.current_dir.clear();
            }
            true
        }
    };
    if changed {
        refresh_explorer_rows(st);
    }
}

// ── UI State Updates & Event Handler ────────────────────────────────────────

fn handle_ui_event(st: &Rc<RefCell<AppState>>, ev: UiEvent) {
    match ev {
        UiEvent::TaskProgress(info) => {
            let (busy, started, label, bar, p_speed, p_prog, p_eta) = {
                let s = st.borrow();
                (
                    s.busy,
                    s.task_started,
                    s.task_label.clone(),
                    s.progress_bar.clone(),
                    s.pill_speed.clone(),
                    s.pill_progress.clone(),
                    s.pill_eta.clone(),
                )
            };
            if !busy {
                return;
            }
            let elapsed = started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);

            if let Some(frac) = info.fraction() {
                bar.set_fraction(frac.clamp(0.0, 1.0));
                p_prog.set_text(&format!("Progress: {:.0}%", frac * 100.0));
                if elapsed > 0.25 && info.bytes_done > 0 {
                    let bps = info.bytes_done as f64 / elapsed;
                    p_speed.set_text(&format!("Speed: {:.1} MB/s", bps / (1024.0 * 1024.0)));
                    if info.bytes_total > info.bytes_done && bps > 1.0 {
                        let rem =
                            ((info.bytes_total - info.bytes_done) as f64 / bps).round() as u64;
                        p_eta.set_text(&format!("ETA: {:02}:{:02}", rem / 60, rem % 60));
                    } else {
                        p_eta.set_text("ETA: 00:00");
                    }
                }
            } else {
                bar.pulse();
                p_prog.set_text(&format!("{} items", info.items_done));
            }

            if !info.current_name.is_empty() {
                set_status(st, &format!("{label}  {}", info.current_name), false, false);
            }
        }
        UiEvent::ListFinished {
            path,
            format,
            disk_size,
            result,
        } => {
            set_busy(st, false, "");
            match result {
                Ok(entries) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Archive".to_string());
                    let total = entries.len();
                    let (win, se, badge, stack, bar, p_prog) = {
                        let mut s = st.borrow_mut();
                        s.updating_ui = true;
                        s.current_archive = Some(path);
                        s.current_format = Some(format);
                        s.current_disk_size = disk_size;
                        s.entries = entries;
                        s.current_dir.clear();
                        s.search_query.clear();
                        (
                            s.window.clone(),
                            s.search_entry.clone(),
                            s.header_format_badge.clone(),
                            s.explore_stack.clone(),
                            s.progress_bar.clone(),
                            s.pill_progress.clone(),
                        )
                    };
                    se.set_text("");
                    st.borrow_mut().updating_ui = false;
                    badge.set_text(format.short_badge());
                    badge.set_visible(true);
                    stack.set_visible_child_name("browser");
                    win.set_title(Some(&format!("{name} — Fast Archiver")));
                    bar.set_fraction(1.0);
                    p_prog.set_text("Ready");
                    refresh_explorer_rows(st);
                    let msg = format!("Opened {name} ({total} entries)");
                    set_status(st, &msg, false, true);
                }
                Err(err) => {
                    st.borrow().progress_bar.set_fraction(0.0);
                    st.borrow().pill_progress.set_text("Failed");
                    let msg = format!("Open failed: {err}");
                    set_status(st, &msg, true, false);
                    show_toast(st, &msg);
                }
            }
        }
        UiEvent::ExtractFinished { dest, result } => {
            let elapsed = st
                .borrow()
                .task_started
                .map(|t| t.elapsed().as_secs_f64())
                .unwrap_or(0.0);
            set_busy(st, false, "");
            match result {
                Ok(count) => {
                    st.borrow().progress_bar.set_fraction(1.0);
                    st.borrow().pill_progress.set_text("Done");
                    st.borrow().pill_eta.set_text("ETA: 00:00");
                    let msg = format!(
                        "Extracted {count} file{} to {} ({elapsed:.1}s)",
                        if count == 1 { "" } else { "s" },
                        dest.display()
                    );
                    set_status(st, &msg, false, true);
                    show_toast(st, &msg);
                }
                Err(err) => {
                    st.borrow().progress_bar.set_fraction(0.0);
                    st.borrow().pill_progress.set_text("Failed");
                    let msg = format!("Extraction failed: {err}");
                    set_status(st, &msg, true, false);
                    show_toast(st, &msg);
                }
            }
        }
        UiEvent::TestFinished { result } => {
            let elapsed = st
                .borrow()
                .task_started
                .map(|t| t.elapsed().as_secs_f64())
                .unwrap_or(0.0);
            set_busy(st, false, "");
            match result {
                Ok((checked, bytes)) => {
                    st.borrow().progress_bar.set_fraction(1.0);
                    st.borrow().pill_progress.set_text("Verified OK");
                    let msg = format!(
                        "Integrity OK — {checked} entries verified ({}) in {elapsed:.1}s",
                        engine::format_size(bytes)
                    );
                    set_status(st, &msg, false, true);
                    show_toast(st, &msg);
                }
                Err(err) => {
                    st.borrow().progress_bar.set_fraction(0.0);
                    st.borrow().pill_progress.set_text("Failed");
                    let msg = format!("Integrity check failed: {err}");
                    set_status(st, &msg, true, false);
                    show_toast(st, &msg);
                }
            }
        }
        UiEvent::CompressFinished { output, result } => {
            let elapsed = st
                .borrow()
                .task_started
                .map(|t| t.elapsed().as_secs_f64())
                .unwrap_or(0.0);
            set_busy(st, false, "");
            match result {
                Ok(()) => {
                    let out_size = fs::metadata(&output).map(|m| m.len()).unwrap_or(0);
                    let name = output
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| output.display().to_string());
                    st.borrow().progress_bar.set_fraction(1.0);
                    st.borrow().pill_progress.set_text("Done");
                    st.borrow().pill_eta.set_text("ETA: 00:00");
                    let msg = format!(
                        "Created {name} ({}) in {elapsed:.1}s",
                        engine::format_size(out_size)
                    );
                    set_status(st, &msg, false, true);
                    show_toast(st, &msg);
                }
                Err(err) => {
                    st.borrow().progress_bar.set_fraction(0.0);
                    st.borrow().pill_progress.set_text("Failed");
                    let msg = format!("Compression failed: {err}");
                    set_status(st, &msg, true, false);
                    show_toast(st, &msg);
                }
            }
        }
        UiEvent::InputStatsReady {
            generation,
            files,
            bytes,
        } => {
            let (matches, count, lbl) = {
                let s = st.borrow();
                (
                    generation == s.stats_generation,
                    s.queue_items.len(),
                    s.queue_stats_label.clone(),
                )
            };
            if matches {
                lbl.set_text(&format!(
                    "{count} queued  •  {files} file{}  •  {} total",
                    if files == 1 { "" } else { "s" },
                    engine::format_size(bytes)
                ));
            }
        }
    }
}

fn set_busy(st: &Rc<RefCell<AppState>>, busy: bool, label: &str) {
    let (bar, p_speed, p_prog, p_eta, b_can, b_open, b_addf, b_addd) = {
        let mut s = st.borrow_mut();
        s.busy = busy;
        if busy {
            s.task_label = label.to_string();
            s.task_started = Some(Instant::now());
            s.cancel_flag.store(false, Ordering::Relaxed);
        }
        (
            s.progress_bar.clone(),
            s.pill_speed.clone(),
            s.pill_progress.clone(),
            s.pill_eta.clone(),
            s.btn_cancel.clone(),
            s.btn_open.clone(),
            s.btn_add_files.clone(),
            s.btn_add_folder.clone(),
        )
    };
    if busy {
        bar.set_fraction(0.0);
        p_speed.set_text("Speed: -- MB/s");
        p_prog.set_text("Starting...");
        p_eta.set_text("ETA: --:--");
        b_can.set_sensitive(true);
        b_open.set_sensitive(false);
        b_addf.set_sensitive(false);
        b_addd.set_sensitive(false);
        set_status(st, label, false, false);
    } else {
        b_can.set_sensitive(false);
        b_open.set_sensitive(true);
        b_addf.set_sensitive(true);
        b_addd.set_sensitive(true);
    }
    update_explorer_buttons(st);
    update_queue_buttons(st);
}

fn set_status(st: &Rc<RefCell<AppState>>, msg: &str, is_error: bool, is_success: bool) {
    let lbl = st.borrow().phase_label.clone();
    lbl.set_text(msg);
    lbl.remove_css_class("error-text");
    lbl.remove_css_class("success-text");
    if is_error {
        lbl.add_css_class("error-text");
    } else if is_success {
        lbl.add_css_class("success-text");
    }
}

fn show_toast(st: &Rc<RefCell<AppState>>, msg: &str) {
    let overlay = st.borrow().toast_overlay.clone();
    let toast = adw::Toast::new(msg);
    toast.set_timeout(4);
    overlay.add_toast(toast);
}

fn refresh_explorer_rows(st: &Rc<RefCell<AppState>>) {
    let (store, btns, sort_col, sort_asc, objs) = {
        let mut s = st.borrow_mut();
        let mut rows = engine::build_directory_view(&s.entries, &s.current_dir, &s.search_query);
        sort_browser_rows(&mut rows, s.sort_col, s.sort_asc);
        let objs: Vec<glib::Object> = rows
            .iter()
            .cloned()
            .map(|r| glib::BoxedAnyObject::new(r).upcast::<glib::Object>())
            .collect();
        s.visible_rows = rows;
        (
            s.explore_store.clone(),
            s.sort_header_btns.clone(),
            s.sort_col,
            s.sort_asc,
            objs,
        )
    };

    let titles = ["Name", "Type", "Size", "Packed", "Saved"];
    for (idx, btn) in btns.iter().enumerate() {
        let title = titles[idx];
        let text = if idx == sort_col {
            format!("{title} {}", if sort_asc { "▲" } else { "▼" })
        } else {
            title.to_string()
        };
        if let Some(lbl) = btn.child().and_then(|c| c.downcast::<gtk::Label>().ok()) {
            lbl.set_text(&text);
        } else {
            btn.set_label(&text);
        }
    }

    store.splice(0, store.n_items(), &objs);
    rebuild_breadcrumbs(st);
    update_archive_stats(st);
    update_explorer_buttons(st);
}

fn rebuild_breadcrumbs(st: &Rc<RefCell<AppState>>) {
    let (box_ref, archive_name, current_dir, search_query) = {
        let s = st.borrow();
        let name = s
            .current_archive
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        (
            s.breadcrumb_box.clone(),
            name,
            s.current_dir.clone(),
            s.search_query.clone(),
        )
    };

    while let Some(child) = box_ref.first_child() {
        box_ref.remove(&child);
    }

    let Some(name) = archive_name else {
        let lbl = gtk::Label::new(Some("No archive open"));
        lbl.add_css_class("muted-label");
        lbl.set_margin_start(6);
        box_ref.append(&lbl);
        return;
    };

    let root_btn = gtk::Button::builder().label(&name).build();
    root_btn.add_css_class("flat");
    root_btn.add_css_class("breadcrumb-btn");
    {
        let st_ref = Rc::clone(st);
        root_btn.connect_clicked(move |_| {
            let se = {
                let mut s = st_ref.borrow_mut();
                s.updating_ui = true;
                s.current_dir.clear();
                s.search_query.clear();
                s.search_entry.clone()
            };
            se.set_text("");
            st_ref.borrow_mut().updating_ui = false;
            refresh_explorer_rows(&st_ref);
        });
    }
    box_ref.append(&root_btn);

    if !search_query.trim().is_empty() {
        let sep = gtk::Label::new(Some("›"));
        sep.add_css_class("muted-label");
        let lbl = gtk::Label::new(Some(&format!("Search: \"{}\"", search_query.trim())));
        lbl.set_margin_start(4);
        box_ref.append(&sep);
        box_ref.append(&lbl);
        return;
    }

    if !current_dir.is_empty() {
        let mut accum = String::new();
        for seg in current_dir.split('/').filter(|s| !s.is_empty()) {
            if !accum.is_empty() {
                accum.push('/');
            }
            accum.push_str(seg);
            let target = accum.clone();

            let sep = gtk::Label::new(Some("›"));
            sep.add_css_class("muted-label");
            box_ref.append(&sep);

            let btn = gtk::Button::builder().label(seg).build();
            btn.add_css_class("flat");
            btn.add_css_class("breadcrumb-btn");
            let st_ref = Rc::clone(st);
            btn.connect_clicked(move |_| {
                st_ref.borrow_mut().current_dir = target.clone();
                refresh_explorer_rows(&st_ref);
            });
            box_ref.append(&btn);
        }
    }
}

fn update_archive_stats(st: &Rc<RefCell<AppState>>) {
    let (lbl, text) = {
        let s = st.borrow();
        if s.current_format.is_none() {
            (
                s.archive_stats_label.clone(),
                "Ready — drop an archive or click Open Archive".to_string(),
            )
        } else {
            let total_files = s.entries.iter().filter(|e| !e.is_dir).count();
            let total_uncompressed: u64 = s.entries.iter().filter_map(|e| e.size).sum();
            let visible = s.visible_rows.len();
            let sel = s.explore_sel.selection().size();
            let sel_str = if sel > 0 {
                format!("  •  {sel} selected")
            } else {
                String::new()
            };
            (
                s.archive_stats_label.clone(),
                format!(
                    "{visible} shown  •  {total_files} files  •  Unpacked: {}  •  Archive: {}{sel_str}",
                    engine::format_size(total_uncompressed),
                    engine::format_size(s.current_disk_size),
                ),
            )
        }
    };
    lbl.set_text(&text);
}

fn update_explorer_buttons(st: &Rc<RefCell<AppState>>) {
    let (has_archive, has_sel, has_dir, b_ea, b_es, b_test, b_root, b_up) = {
        let s = st.borrow();
        let sel = s.explore_sel.selection().size() > 0;
        (
            s.current_archive.is_some() && !s.busy,
            sel,
            !s.current_dir.is_empty(),
            s.btn_extract_all.clone(),
            s.btn_extract_sel.clone(),
            s.btn_test.clone(),
            s.btn_root.clone(),
            s.btn_up.clone(),
        )
    };
    b_ea.set_sensitive(has_archive);
    b_es.set_sensitive(has_archive && has_sel);
    b_test.set_sensitive(has_archive);
    b_root.set_sensitive(has_archive && has_dir);
    b_up.set_sensitive(has_archive && has_dir);
}

fn update_queue_buttons(st: &Rc<RefCell<AppState>>) {
    let (busy, has_items, has_sel, b_rm, b_clr, b_create) = {
        let s = st.borrow();
        let sel = s.queue_sel.selection().size() > 0;
        (
            s.busy,
            !s.queue_items.is_empty(),
            sel,
            s.btn_remove_queue.clone(),
            s.btn_clear_queue.clone(),
            s.btn_create_archive.clone(),
        )
    };
    b_rm.set_sensitive(!busy && has_sel);
    b_clr.set_sensitive(!busy && has_items);
    b_create.set_sensitive(!busy && has_items);
}

// ── Helpers ─────────────────────────────────────────────────────────────────

fn make_pill_button(label: &str, icon: &str, primary: bool, destructive: bool) -> gtk::Button {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    content.set_halign(gtk::Align::Center);
    let img = gtk::Image::from_icon_name(icon);
    let lbl = gtk::Label::new(Some(label));
    content.append(&img);
    content.append(&lbl);

    let btn = gtk::Button::builder()
        .child(&content)
        .valign(gtk::Align::Center)
        .build();
    btn.add_css_class("pill");
    if primary {
        btn.add_css_class("suggested-action");
    } else if destructive {
        btn.add_css_class("destructive-action");
    }
    btn
}

fn make_sort_button(label: &str, expand: bool, width: i32, align: gtk::Align) -> gtk::Button {
    let lbl = gtk::Label::new(Some(label));
    lbl.set_halign(gtk::Align::Fill);
    lbl.set_xalign(if align == gtk::Align::End { 1.0 } else { 0.0 });
    lbl.set_hexpand(true);
    let btn = gtk::Button::builder()
        .child(&lbl)
        .hexpand(expand)
        .build();
    btn.add_css_class("flat");
    if width > 0 {
        btn.set_width_request(width);
    }
    btn
}

fn make_telemetry_pill(text: &str) -> gtk::Label {
    let lbl = gtk::Label::new(Some(text));
    lbl.add_css_class("telemetry-pill");
    lbl.set_valign(gtk::Align::Center);
    lbl
}

fn conflict_to_index(p: ConflictPolicy) -> u32 {
    match p {
        ConflictPolicy::Overwrite => 0,
        ConflictPolicy::Skip => 1,
        ConflictPolicy::AutoRename => 2,
        ConflictPolicy::Error => 3,
    }
}

fn index_to_conflict(idx: u32) -> ConflictPolicy {
    match idx {
        0 => ConflictPolicy::Overwrite,
        1 => ConflictPolicy::Skip,
        2 => ConflictPolicy::AutoRename,
        _ => ConflictPolicy::Error,
    }
}

fn replace_archive_extension(path: &Path, new_format: Format) -> PathBuf {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".to_string());
    let lower = name.to_lowercase();
    let known_exts = [
        ".tar.zstd",
        ".tar.zst",
        ".tar.gz",
        ".tar.xz",
        ".tgz",
        ".txz",
        ".7z",
        ".zip",
        ".tar",
        ".zstd",
        ".zst",
        ".xz",
    ];
    let mut stem = name.as_str();
    for ext in known_exts {
        if lower.ends_with(ext) {
            stem = &name[..name.len() - ext.len()];
            break;
        }
    }
    let stem = if stem.is_empty() { "archive" } else { stem };
    path.with_file_name(format!("{stem}.{}", new_format.extension()))
}

fn sort_browser_rows(rows: &mut [BrowserRow], col: usize, asc: bool) {
    rows.sort_by(|a, b| {
        let dir_ord = b.is_dir.cmp(&a.is_dir);
        if dir_ord != std::cmp::Ordering::Equal {
            return dir_ord;
        }
        let ord = match col {
            0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            1 => a
                .kind_label
                .to_lowercase()
                .cmp(&b.kind_label.to_lowercase()),
            2 => a.size.unwrap_or(0).cmp(&b.size.unwrap_or(0)),
            3 => a.compressed.unwrap_or(0).cmp(&b.compressed.unwrap_or(0)),
            4 => {
                let ra = engine::ratio_percent_value(a.size, a.compressed).unwrap_or(-999.0);
                let rb = engine::ratio_percent_value(b.size, b.compressed).unwrap_or(-999.0);
                ra.total_cmp(&rb)
            }
            _ => std::cmp::Ordering::Equal,
        };
        if asc {
            ord
        } else {
            ord.reverse()
        }
    });
}
