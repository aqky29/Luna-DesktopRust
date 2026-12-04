use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::Sizable as _;
use gpui_kit::{
    Animation, AnimationExt as _, Bounds, ClipboardItem, Context, Entity, EventEmitter, Hsla,
    ImageSource, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit,
    ParentElement, PathBuilder, Pixels, Render, RenderImage, ScrollDelta, ScrollEvent, Styled,
    Task, Transformation, Window, canvas, deferred, div, fill, hsla, img, percentage, point,
    prelude::*, px, rgb, rgba, size, svg,
};
use luna_core::{
    StorageStats, VaultFileRecord, VaultProject, format_bytes, format_duration,
    resolve_media_file_path,
};
use luna_media::{RealtimePlayer, decode_frame_bgra};

use crate::state::{ActiveRoute, SharedRuntime, ShellEvent};
use crate::theme::ObsidianPalette;

const MENU_PAD: f32 = 4.0;
const MENU_ITEM_H: f32 = 30.0;
const MENU_ITEM_GAP: f32 = 2.0;
const MENU_STEP: f32 = MENU_ITEM_H + MENU_ITEM_GAP;
const GLIDE_DURATION_MS: u64 = 220;
const POPOVER_DURATION_MS: u64 = 160;
const CHEVRON_DURATION_MS: u64 = 180;

const DEFAULT_PAN_X: f32 = 36.0;
const DEFAULT_PAN_Y: f32 = 24.0;
const BASE_NODE_W: f32 = 232.0;
const BASE_CLIP_W: f32 = 258.0;
const BASE_CLIP_THUMB_H: f32 = 198.0;
const BASE_PIPELINE_X: f32 = 296.0;
const BASE_CLIPS_X: f32 = 640.0;
const BASE_CLIP_PITCH_Y: f32 = 342.0;

const DOT_TILE_STEP: u32 = 22;
const DOT_TEX_W: u32 = DOT_TILE_STEP * 120; // 2640 px
const DOT_TEX_H: u32 = DOT_TILE_STEP * 72; // 1584 px

fn cached_dot_grid_image() -> Arc<RenderImage> {
    static DOT_IMG: OnceLock<Arc<RenderImage>> = OnceLock::new();
    DOT_IMG
        .get_or_init(|| {
            // Single pre-baked GPU texture for the entire dotted canvas (1 draw call).
            let mut buf = image::RgbaImage::new(DOT_TEX_W, DOT_TEX_H);
            let dot_px = image::Rgba([255, 255, 255, 30]);
            let mut y = 0;
            while y + 1 < DOT_TEX_H {
                let mut x = 0;
                while x + 1 < DOT_TEX_W {
                    buf.put_pixel(x, y, dot_px);
                    buf.put_pixel(x + 1, y, dot_px);
                    buf.put_pixel(x, y + 1, dot_px);
                    buf.put_pixel(x + 1, y + 1, dot_px);
                    x += DOT_TILE_STEP;
                }
                y += DOT_TILE_STEP;
            }
            Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
        })
        .clone()
}

fn ease_out_expo(t: f32) -> f32 {
    if t >= 1.0 {
        1.0
    } else if t <= 0.0 {
        0.0
    } else {
        1.0 - 2.0_f32.powf(-10.0 * t)
    }
}

fn ease_out_quart(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    1.0 - (1.0 - c).powi(4)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlatformFilter {
    All,
    YouTube,
    Instagram,
    TikTok,
}

impl PlatformFilter {
    const ALL: [Self; 4] = [Self::All, Self::YouTube, Self::Instagram, Self::TikTok];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::YouTube => "YouTube",
            Self::Instagram => "Instagram",
            Self::TikTok => "TikTok",
        }
    }

    fn matches(self, project: &VaultProject) -> bool {
        if self == Self::All {
            return true;
        }
        let p = project
            .platform
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let cat = project
            .category
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        match self {
            Self::All => true,
            Self::YouTube => {
                p.contains("youtube") || cat.contains("youtube") || cat.contains("ai-clip")
            }
            Self::Instagram => p.contains("instagram") || cat.contains("instagram"),
            Self::TikTok => p.contains("tiktok") || cat.contains("tiktok"),
        }
    }

    fn mode_options(self) -> &'static [ModeFilter] {
        match self {
            Self::All | Self::YouTube => &[
                ModeFilter::All,
                ModeFilter::Clips,
                ModeFilter::Trim,
                ModeFilter::Video,
                ModeFilter::Audio,
            ],
            Self::TikTok => &[ModeFilter::All, ModeFilter::Video, ModeFilter::Audio],
            Self::Instagram => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModeFilter {
    All,
    Clips,
    Trim,
    Video,
    Audio,
}

impl ModeFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All Types",
            Self::Clips => "AI Clips",
            Self::Trim => "Video Trimmer",
            Self::Video => "Full Video",
            Self::Audio => "Audio MP3",
        }
    }

    fn matches(self, proj: &VaultProject) -> bool {
        if self == Self::All {
            return true;
        }
        let action = proj.action.as_deref().unwrap_or("").to_ascii_lowercase();
        let cat = proj.category.as_deref().unwrap_or("").to_ascii_lowercase();
        match self {
            Self::All => true,
            Self::Clips => action.contains("ai_clip") || cat.contains("ai-clip"),
            Self::Trim => proj.is_trim_project(),
            Self::Audio => proj.is_audio_project(),
            Self::Video => {
                !proj.is_audio_project()
                    && !proj.is_trim_project()
                    && !action.contains("ai_clip")
                    && !cat.contains("ai-clip")
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortOrder {
    Newest,
    Oldest,
    MostFiles,
    Alpha,
}

impl SortOrder {
    const ALL: [Self; 4] = [Self::Newest, Self::Oldest, Self::MostFiles, Self::Alpha];

    fn label(self) -> &'static str {
        match self {
            Self::Newest => "Newest",
            Self::Oldest => "Oldest",
            Self::MostFiles => "Most Files",
            Self::Alpha => "Name A-Z",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MediaOrientationFilter {
    All,
    Landscape,
    Portrait,
    Square,
}

impl MediaOrientationFilter {
    const ALL: [Self; 4] = [Self::All, Self::Landscape, Self::Portrait, Self::Square];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Landscape => "Landscape",
            Self::Portrait => "Portrait",
            Self::Square => "Square",
        }
    }

    fn matches(self, file: &VaultFileRecord) -> bool {
        match self {
            Self::All => true,
            Self::Landscape => file.orientation() == "landscape",
            Self::Portrait => file.orientation() == "portrait",
            Self::Square => file.orientation() == "square",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VaultMenu {
    None,
    Mode,
    Sort,
    Card(String),
    DetailHeader,
    ClipFile(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RenameTarget {
    Project(String),
    Clip(String),
}

#[derive(Debug, Clone)]
enum CanvasDrag {
    None,
    Pan {
        start_mouse: (f32, f32),
        start_pan: (f32, f32),
    },
    Node {
        key: String,
        start_mouse: (f32, f32),
        start_offset: (f32, f32),
    },
}

pub struct VaultView {
    runtime: SharedRuntime,
    search_input: Entity<InputState>,
    rename_input: Entity<InputState>,
    filter: PlatformFilter,
    mode_filter: ModeFilter,
    sort_order: SortOrder,
    media_filter: MediaOrientationFilter,

    loading: bool,
    error: Option<String>,
    projects: Vec<VaultProject>,
    stats: StorageStats,

    active_project_id: Option<String>,

    // Interactive AI Clipper canvas state
    clipper_pan_x: f32,
    clipper_pan_y: f32,
    clipper_zoom: f32,
    node_offsets: HashMap<String, (f32, f32)>,
    canvas_drag: CanvasDrag,
    canvas_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    mouse_viewport_pos: Option<(f32, f32)>,
    last_spotlight_notify: Instant,
    expanded_caption_idx: Option<usize>,

    // Multi-select files in detail view
    file_selection_mode: bool,
    selected_file_ids: HashSet<String>,
    deleting_batch: bool,

    // Inline 30 FPS clip playback
    inline_playing_file_id: Option<String>,
    inline_player: Option<Arc<Mutex<RealtimePlayer>>>,
    inline_frame: Option<Arc<RenderImage>>,
    stale_inline_frames: Vec<Arc<RenderImage>>,
    inline_pts_sec: f64,
    _inline_task: Option<Task<()>>,

    // Animated popover menus
    open_menu: VaultMenu,
    prev_open_menu: VaultMenu,
    menu_anim_gen: usize,
    hover_from_idx: f32,
    hover_to_idx: f32,
    hover_anim_gen: usize,
    hover_last_change: Instant,

    // Rename & Delete confirmations
    rename_target: Option<RenameTarget>,
    renaming: bool,
    pending_delete_id: Option<String>,
    pending_delete_file_id: Option<String>,

    // Cached decoded video thumbnails
    thumbnails: HashMap<String, Arc<RenderImage>>,
    thumb_in_flight: HashSet<String>,
}

impl EventEmitter<ShellEvent> for VaultView {}

impl VaultView {
    pub fn new(runtime: SharedRuntime, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search videos, titles, captions...")
        });
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("New name"));
        Self {
            runtime,
            search_input,
            rename_input,
            filter: PlatformFilter::All,
            mode_filter: ModeFilter::All,
            sort_order: SortOrder::Newest,
            media_filter: MediaOrientationFilter::All,
            loading: false,
            error: None,
            projects: Vec::new(),
            stats: StorageStats::default(),
            active_project_id: None,
            clipper_pan_x: DEFAULT_PAN_X,
            clipper_pan_y: DEFAULT_PAN_Y,
            clipper_zoom: 1.0,
            node_offsets: HashMap::new(),
            canvas_drag: CanvasDrag::None,
            canvas_bounds: Arc::new(Mutex::new(None)),
            mouse_viewport_pos: None,
            last_spotlight_notify: Instant::now(),
            expanded_caption_idx: None,
            file_selection_mode: false,
            selected_file_ids: HashSet::new(),
            deleting_batch: false,
            inline_playing_file_id: None,
            inline_player: None,
            inline_frame: None,
            stale_inline_frames: Vec::new(),
            inline_pts_sec: 0.0,
            _inline_task: None,
            open_menu: VaultMenu::None,
            prev_open_menu: VaultMenu::None,
            menu_anim_gen: 0,
            hover_from_idx: 0.0,
            hover_to_idx: 0.0,
            hover_anim_gen: 0,
            hover_last_change: Instant::now(),
            rename_target: None,
            renaming: false,
            pending_delete_id: None,
            pending_delete_file_id: None,
            thumbnails: HashMap::new(),
            thumb_in_flight: HashSet::new(),
        }
    }

    pub fn is_in_detail(&self) -> bool {
        self.active_project_id.is_some()
    }

    pub fn stop_inline_playback(&mut self, cx: &mut Context<Self>) {
        let had = self.inline_playing_file_id.is_some() || self.inline_player.is_some();
        self.stop_inline_inner();
        if had {
            cx.notify();
        }
    }

    fn stop_inline_inner(&mut self) {
        self.inline_playing_file_id = None;
        self._inline_task = None;
        if let Some(player_arc) = self.inline_player.take() {
            if let Ok(mut guard) = player_arc.lock() {
                guard.stop();
            }
        }
        if let Some(old) = self.inline_frame.take() {
            self.stale_inline_frames.push(old);
        }
        self.inline_pts_sec = 0.0;
    }

    fn set_inline_frame(&mut self, next: Option<Arc<RenderImage>>) {
        if let Some(old) = std::mem::replace(&mut self.inline_frame, next) {
            self.stale_inline_frames.push(old);
        }
    }

    fn toggle_inline_play(
        &mut self,
        file_id: String,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if self.inline_playing_file_id.as_deref() == Some(file_id.as_str()) {
            self.stop_inline_inner();
            cx.notify();
            return;
        }

        self.stop_inline_inner();
        self.inline_playing_file_id = Some(file_id.clone());
        self.inline_pts_sec = 0.0;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        let target_fid = file_id.clone();
        self._inline_task = Some(cx.spawn(async move |this, cx| {
            let started = tokio
                .spawn_blocking(move || RealtimePlayer::start(&path, 0.0, 1.0, false, 360))
                .await;

            let player_arc = match started {
                Ok(Ok(player)) => Arc::new(Mutex::new(player)),
                Ok(Err(err)) => {
                    let _ = this.update(cx, |view, cx| {
                        view.stop_inline_inner();
                        cx.emit(ShellEvent::Toast {
                            message: format!("Could not play clip inline: {err}"),
                            is_error: true,
                        });
                        cx.notify();
                    });
                    return;
                }
                Err(_) => return,
            };

            let attached = this
                .update(cx, |view, _| {
                    if view.inline_playing_file_id.as_deref() != Some(target_fid.as_str()) {
                        return false;
                    }
                    view.inline_player = Some(player_arc.clone());
                    true
                })
                .unwrap_or(false);

            if !attached {
                if let Ok(mut g) = player_arc.lock() {
                    g.stop();
                }
                return;
            }

            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;

                let (frame_opt, now_pts, finished) = match player_arc.lock() {
                    Ok(mut guard) => {
                        let pkt = guard.poll_frame();
                        let pts = guard.current_time_sec();
                        let done = guard.is_finished();
                        (pkt, pts, done)
                    }
                    Err(_) => break,
                };

                let keep_going = this
                    .update(cx, |view, cx| {
                        if view.inline_playing_file_id.as_deref() != Some(target_fid.as_str()) {
                            return false;
                        }
                        let mut dirty = false;
                        if let Some(pkt) = frame_opt {
                            view.set_inline_frame(Some(Arc::new(RenderImage::new(vec![
                                pkt.frame,
                            ]))));
                            view.inline_pts_sec = pkt.pts_sec;
                            dirty = true;
                        } else if (now_pts - view.inline_pts_sec).abs() >= 0.08 {
                            view.inline_pts_sec = now_pts;
                            dirty = true;
                        }
                        if finished {
                            view.stop_inline_inner();
                            cx.notify();
                            return false;
                        }
                        if dirty {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);

                if !keep_going {
                    break;
                }
            }
        }));
    }

    pub fn close_detail(&mut self, cx: &mut Context<Self>) {
        if self.active_project_id.is_some() {
            self.stop_inline_inner();
            self.active_project_id = None;
            self.expanded_caption_idx = None;
            self.file_selection_mode = false;
            self.selected_file_ids.clear();
            self.pending_delete_file_id = None;
            self.canvas_drag = CanvasDrag::None;
            self.close_menu(cx);
            cx.notify();
        }
    }

    fn reset_clipper_canvas(&mut self, cx: &mut Context<Self>) {
        self.node_offsets.clear();
        self.clipper_pan_x = DEFAULT_PAN_X;
        self.clipper_pan_y = DEFAULT_PAN_Y;
        self.clipper_zoom = 1.0;
        self.expanded_caption_idx = None;
        self.canvas_drag = CanvasDrag::None;
        cx.notify();
    }

    fn node_world_pos(&self, key: &str, base: (f32, f32)) -> (f32, f32) {
        let off = self.node_offsets.get(key).copied().unwrap_or((0.0, 0.0));
        (base.0 + off.0, base.1 + off.1)
    }

    fn current_hover_pos(&self) -> f32 {
        let elapsed = self.hover_last_change.elapsed().as_secs_f32() * 1000.0;
        let t = (elapsed / GLIDE_DURATION_MS as f32).clamp(0.0, 1.0);
        let eased = ease_out_quart(t);
        self.hover_from_idx + (self.hover_to_idx - self.hover_from_idx) * eased
    }

    fn active_index_for_menu(&self, menu: &VaultMenu) -> usize {
        match menu {
            VaultMenu::Mode => self
                .filter
                .mode_options()
                .iter()
                .position(|&m| m == self.mode_filter)
                .unwrap_or(0),
            VaultMenu::Sort => SortOrder::ALL
                .iter()
                .position(|&s| s == self.sort_order)
                .unwrap_or(0),
            _ => 0,
        }
    }

    fn toggle_menu(&mut self, menu: VaultMenu, cx: &mut Context<Self>) {
        self.prev_open_menu = self.open_menu.clone();
        if self.open_menu == menu {
            self.open_menu = VaultMenu::None;
        } else {
            let idx = self.active_index_for_menu(&menu) as f32;
            self.open_menu = menu;
            self.hover_from_idx = idx;
            self.hover_to_idx = idx;
            self.hover_last_change = Instant::now();
            self.hover_anim_gen = self.hover_anim_gen.wrapping_add(1);
        }
        self.menu_anim_gen = self.menu_anim_gen.wrapping_add(1);
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.open_menu != VaultMenu::None {
            self.prev_open_menu = self.open_menu.clone();
            self.open_menu = VaultMenu::None;
            self.menu_anim_gen = self.menu_anim_gen.wrapping_add(1);
            cx.notify();
        }
    }

    fn glide_hover_to(&mut self, target_idx: usize, cx: &mut Context<Self>) {
        let target = target_idx as f32;
        if (self.hover_to_idx - target).abs() < 0.001 {
            return;
        }
        self.hover_from_idx = self.current_hover_pos();
        self.hover_to_idx = target;
        self.hover_last_change = Instant::now();
        self.hover_anim_gen = self.hover_anim_gen.wrapping_add(1);
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            self.error = Some("Waiting for Luna backend connection.".to_string());
            cx.notify();
            return;
        };

        self.loading = true;
        self.error = None;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { api.list_vault_projects().await })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                match res {
                    Ok(Ok(data)) => {
                        if !data.stats.storage_root.is_empty() {
                            runtime.set_storage_root(data.stats.storage_root.clone());
                        }
                        view.projects = data.projects;
                        view.stats = data.stats;
                        if let Some(ref active_id) = view.active_project_id {
                            if !view.projects.iter().any(|p| &p.project_id == active_id) {
                                view.stop_inline_inner();
                                view.active_project_id = None;
                            } else {
                                let pid = active_id.clone();
                                view.ensure_thumbnails_for_project(&pid, cx);
                            }
                        }
                        view.error = None;
                    }
                    Ok(Err(err)) => {
                        view.error = Some(err.to_string());
                    }
                    Err(err) => {
                        view.error = Some(format!("Failed to load Workspace: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_project_detail(&mut self, project_id: String, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.stop_inline_inner();
        self.active_project_id = Some(project_id.clone());
        self.media_filter = MediaOrientationFilter::All;
        self.clipper_pan_x = DEFAULT_PAN_X;
        self.clipper_pan_y = DEFAULT_PAN_Y;
        self.clipper_zoom = 1.0;
        self.node_offsets.clear();
        self.canvas_drag = CanvasDrag::None;
        self.expanded_caption_idx = None;
        self.file_selection_mode = false;
        self.selected_file_ids.clear();
        self.pending_delete_id = None;
        self.pending_delete_file_id = None;
        self.ensure_thumbnails_for_project(&project_id, cx);
        cx.notify();
    }

    fn resolve_file_path(&self, proj: &VaultProject, file: &VaultFileRecord) -> Option<PathBuf> {
        let storage_root = self.runtime.storage_root();
        let direct = file.path.as_deref().map(PathBuf::from);
        if let Some(ref p) = direct {
            if p.exists() {
                return Some(p.clone());
            }
        }
        if let Some(ref rel) = file.relative_path {
            if !storage_root.is_empty() {
                let candidate = PathBuf::from(&storage_root).join(rel);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
        if let Some(ref folder) = proj.folder_path {
            let candidate = PathBuf::from(folder).join(&file.filename);
            if candidate.exists() {
                return Some(candidate);
            }
        }
        if !storage_root.is_empty() {
            if let Some(ref url) = file.url {
                if let Some(resolved) = resolve_media_file_path(&storage_root, url) {
                    if resolved.exists() {
                        return Some(resolved);
                    }
                }
            }
        }
        direct
    }

    fn ensure_thumbnails_for_project(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Some(proj) = self
            .projects
            .iter()
            .find(|p| p.project_id == project_id)
            .cloned()
        else {
            return;
        };

        let mut to_decode: Vec<(String, PathBuf)> = Vec::new();
        for file in proj.files.iter().take(16) {
            if !file.is_video() {
                continue;
            }
            let Some(path) = self.resolve_file_path(&proj, file) else {
                continue;
            };
            if !path.exists() {
                continue;
            }
            let key = path.to_string_lossy().to_string();
            if self.thumbnails.contains_key(&key) || self.thumb_in_flight.contains(&key) {
                continue;
            }
            self.thumb_in_flight.insert(key.clone());
            to_decode.push((key, path));
        }

        if to_decode.is_empty() {
            return;
        }

        let tokio = self.runtime.tokio.clone();
        for (key, path) in to_decode {
            let tokio_clone = tokio.clone();
            cx.spawn(async move |this, cx| {
                let decoded = tokio_clone
                    .spawn_blocking(move || decode_frame_bgra(&path, 1.0, 360))
                    .await;
                let _ = this.update(cx, |view, cx| {
                    view.thumb_in_flight.remove(&key);
                    if let Ok(Ok(frame)) = decoded {
                        view.thumbnails
                            .insert(key, Arc::new(RenderImage::new(vec![frame])));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn begin_rename_project(
        &mut self,
        project_id: String,
        current_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        self.rename_target = Some(RenameTarget::Project(project_id));
        self.rename_input
            .update(cx, |s, cx| s.set_value(current_name, window, cx));
        cx.notify();
    }

    fn begin_rename_clip(
        &mut self,
        item_id: String,
        current_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        self.rename_target = Some(RenameTarget::Clip(item_id));
        self.rename_input
            .update(cx, |s, cx| s.set_value(current_title, window, cx));
        cx.notify();
    }

    fn submit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.rename_target.clone() else {
            return;
        };
        let Some(api) = self.runtime.api() else {
            return;
        };
        let new_name = self.rename_input.read(cx).value().trim().to_string();
        if new_name.is_empty() {
            cx.emit(ShellEvent::Toast {
                message: "Name cannot be empty.".to_string(),
                is_error: true,
            });
            return;
        }

        self.renaming = true;
        cx.notify();
        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let is_clip = matches!(target, RenameTarget::Clip(_));
            let res = tokio
                .spawn(async move {
                    match target {
                        RenameTarget::Project(pid) => api.rename_project(&pid, &new_name).await,
                        RenameTarget::Clip(fid) => {
                            api.rename_vault_item(&fid, &new_name, true).await
                        }
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.renaming = false;
                match res {
                    Ok(Ok(_)) => {
                        view.rename_target = None;
                        cx.emit(ShellEvent::Toast {
                            message: if is_clip {
                                "Clip renamed.".to_string()
                            } else {
                                "Workspace renamed.".to_string()
                            },
                            is_error: false,
                        });
                        view.refresh(cx);
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Rename failed: {err}"),
                            is_error: true,
                        });
                    }
                    Err(err) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Rename aborted: {err}"),
                            is_error: true,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_project(&mut self, project_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let tokio = self.runtime.tokio.clone();
        self.pending_delete_id = None;
        self.close_menu(cx);
        cx.notify();

        cx.spawn(async move |this, cx| {
            let pid = project_id.clone();
            let res = tokio
                .spawn(async move { api.delete_project(&pid).await })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(_)) => {
                        if view.active_project_id.as_deref() == Some(project_id.as_str()) {
                            view.stop_inline_inner();
                            view.active_project_id = None;
                        }
                        cx.emit(ShellEvent::Toast {
                            message: "Workspace deleted.".to_string(),
                            is_error: false,
                        });
                        view.refresh(cx);
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Delete failed: {err}"),
                            is_error: true,
                        });
                    }
                    Err(err) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Delete task failed: {err}"),
                            is_error: true,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_vault_item(&mut self, item_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        if self.inline_playing_file_id.as_deref() == Some(item_id.as_str()) {
            self.stop_inline_inner();
        }
        self.pending_delete_file_id = None;
        self.selected_file_ids.remove(&item_id);
        self.close_menu(cx);
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { api.delete_vault_item(&item_id).await })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(_)) => {
                        cx.emit(ShellEvent::Toast {
                            message: "Media file deleted.".to_string(),
                            is_error: false,
                        });
                        view.refresh(cx);
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Could not delete file: {err}"),
                            is_error: true,
                        });
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_selected_files(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let ids: Vec<String> = self.selected_file_ids.iter().cloned().collect();
        if ids.is_empty() {
            return;
        }
        self.stop_inline_inner();
        self.deleting_batch = true;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    let mut deleted = 0usize;
                    let mut last_err: Option<String> = None;
                    for id in ids {
                        match api.delete_vault_item(&id).await {
                            Ok(_) => deleted += 1,
                            Err(err) => last_err = Some(err.to_string()),
                        }
                    }
                    (deleted, last_err)
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.deleting_batch = false;
                view.file_selection_mode = false;
                view.selected_file_ids.clear();
                if let Ok((deleted, err)) = res {
                    if let Some(e) = err {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Deleted {deleted} clip(s), error: {e}"),
                            is_error: true,
                        });
                    } else {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Deleted {deleted} clip(s)."),
                            is_error: false,
                        });
                    }
                }
                view.refresh(cx);
            });
        })
        .detach();
    }

    fn toggle_file_selected(&mut self, file_id: String, cx: &mut Context<Self>) {
        if self.selected_file_ids.contains(&file_id) {
            self.selected_file_ids.remove(&file_id);
        } else {
            self.selected_file_ids.insert(file_id);
        }
        cx.notify();
    }

    fn save_file_copy(&self, source_path: PathBuf, default_name: String, cx: &mut Context<Self>) {
        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let picked = tokio
                .spawn(async move {
                    rfd::AsyncFileDialog::new()
                        .set_title("Save Media File")
                        .set_file_name(&default_name)
                        .save_file()
                        .await
                })
                .await
                .ok()
                .flatten();

            let Some(dest) = picked else {
                return;
            };
            let dest_path = dest.path().to_path_buf();
            let copy_res = tokio
                .spawn_blocking(move || std::fs::copy(&source_path, &dest_path))
                .await;

            let _ = this.update(cx, |_, cx| match copy_res {
                Ok(Ok(_)) => cx.emit(ShellEvent::Toast {
                    message: "File saved.".to_string(),
                    is_error: false,
                }),
                Ok(Err(err)) => cx.emit(ShellEvent::Toast {
                    message: format!("Could not save file: {err}"),
                    is_error: true,
                }),
                Err(_) => {}
            });
        })
        .detach();
    }

    fn handle_canvas_scroll(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let px_delta = match event.delta {
            ScrollDelta::Pixels(pt) => (f32::from(pt.x), f32::from(pt.y)),
            ScrollDelta::Lines(pt) => (pt.x * 36.0, pt.y * 36.0),
        };

        if event.modifiers.control {
            let bounds = self.canvas_bounds.lock().ok().and_then(|g| *g);
            let (mx, my) = if let Some(b) = bounds {
                (
                    f32::from(event.position.x - b.origin.x),
                    f32::from(event.position.y - b.origin.y),
                )
            } else {
                (400.0, 260.0)
            };

            let old_zoom = self.clipper_zoom;
            let factor = if px_delta.1 > 0.0 { 1.09 } else { 1.0 / 1.09 };
            let new_zoom = (old_zoom * factor).clamp(0.55, 1.6);
            if (new_zoom - old_zoom).abs() > 0.0001 {
                let wx = (mx - self.clipper_pan_x) / old_zoom;
                let wy = (my - self.clipper_pan_y) / old_zoom;
                self.clipper_zoom = new_zoom;
                self.clipper_pan_x = mx - wx * new_zoom;
                self.clipper_pan_y = my - wy * new_zoom;
                cx.notify();
            }
        } else {
            self.clipper_pan_x += px_delta.0;
            self.clipper_pan_y += px_delta.1;
            cx.notify();
        }
    }

    fn handle_canvas_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_vp = self.mouse_viewport_pos;
        if let Some(b) = self.canvas_bounds.lock().ok().and_then(|g| *g) {
            let mx = f32::from(event.position.x - b.origin.x);
            let my = f32::from(event.position.y - b.origin.y);
            self.mouse_viewport_pos = Some((mx, my));
        }

        let pos = (f32::from(event.position.x), f32::from(event.position.y));
        match self.canvas_drag.clone() {
            CanvasDrag::None => {
                // Throttle idle spotlight redraws so mouse movement stays ultra-light
                let moved_enough = match (prev_vp, self.mouse_viewport_pos) {
                    (Some((px0, py0)), Some((px1, py1))) => {
                        (px1 - px0).abs() >= 6.0 || (py1 - py0).abs() >= 6.0
                    }
                    _ => true,
                };
                if moved_enough && self.last_spotlight_notify.elapsed() >= Duration::from_millis(32)
                {
                    self.last_spotlight_notify = Instant::now();
                    cx.notify();
                }
            }
            CanvasDrag::Pan {
                start_mouse,
                start_pan,
            } => {
                self.clipper_pan_x = start_pan.0 + (pos.0 - start_mouse.0);
                self.clipper_pan_y = start_pan.1 + (pos.1 - start_mouse.1);
                cx.notify();
            }
            CanvasDrag::Node {
                key,
                start_mouse,
                start_offset,
            } => {
                let dx = (pos.0 - start_mouse.0) / self.clipper_zoom.max(0.2);
                let dy = (pos.1 - start_mouse.1) / self.clipper_zoom.max(0.2);
                self.node_offsets
                    .insert(key, (start_offset.0 + dx, start_offset.1 + dy));
                cx.notify();
            }
        }
    }

    fn start_node_drag(&mut self, key: String, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let start_offset = self.node_offsets.get(&key).copied().unwrap_or((0.0, 0.0));
        self.canvas_drag = CanvasDrag::Node {
            key,
            start_mouse: (f32::from(event.position.x), f32::from(event.position.y)),
            start_offset,
        };
        cx.notify();
    }

    fn filtered_and_sorted_projects(&self, query: &str) -> Vec<&VaultProject> {
        let q = query.trim().to_ascii_lowercase();
        let mut list: Vec<&VaultProject> = self
            .projects
            .iter()
            .filter(|proj| {
                if !self.filter.matches(proj) {
                    return false;
                }
                if !self.mode_filter.matches(proj) {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                proj.display_name().to_ascii_lowercase().contains(&q)
                    || proj
                        .source_title
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&q)
                    || proj
                        .category
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&q)
                    || proj.files.iter().any(|f| {
                        f.filename.to_ascii_lowercase().contains(&q)
                            || f.title
                                .as_deref()
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .contains(&q)
                            || f.caption
                                .as_deref()
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .contains(&q)
                    })
            })
            .collect();

        match self.sort_order {
            SortOrder::Newest => {
                list.sort_by(|a, b| {
                    b.created_timestamp()
                        .partial_cmp(&a.created_timestamp())
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            SortOrder::Oldest => {
                list.sort_by(|a, b| {
                    a.created_timestamp()
                        .partial_cmp(&b.created_timestamp())
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            SortOrder::MostFiles => {
                list.sort_by(|a, b| {
                    let ca = a.file_count.unwrap_or(a.files.len());
                    let cb = b.file_count.unwrap_or(b.files.len());
                    cb.cmp(&ca)
                });
            }
            SortOrder::Alpha => {
                list.sort_by(|a, b| {
                    a.display_name()
                        .to_ascii_lowercase()
                        .cmp(&b.display_name().to_ascii_lowercase())
                });
            }
        }
        list
    }

    fn badge_style(proj: &VaultProject) -> (Hsla, &'static str) {
        let action = proj.action.as_deref().unwrap_or("").to_ascii_lowercase();
        let cat = proj.category.as_deref().unwrap_or("").to_ascii_lowercase();
        let plat = proj.platform.as_deref().unwrap_or("").to_ascii_lowercase();

        if action.contains("mp3") || cat.contains("audio") {
            (ObsidianPalette::audio_amber(), "Audio MP3")
        } else if action.contains("ai_clip") || cat.contains("ai-clip") {
            (ObsidianPalette::text_primary(), "AI Clipper")
        } else if proj.is_trim_project() {
            (ObsidianPalette::text_primary(), "Video Trimmer")
        } else if plat.contains("instagram") || cat.contains("instagram") {
            (ObsidianPalette::instagram_rose(), "Instagram")
        } else if plat.contains("tiktok") || cat.contains("tiktok") {
            (ObsidianPalette::text_secondary(), "TikTok")
        } else {
            (ObsidianPalette::youtube_red(), "YouTube")
        }
    }

    fn render_chevron(&self, id: &'static str, menu: &VaultMenu) -> gpui_kit::AnyElement {
        let is_open = &self.open_menu == menu;
        let was_open = &self.prev_open_menu == menu;
        let anim_gen = self.menu_anim_gen;

        let base = svg()
            .path(IconName::ChevronDown.path())
            .size(px(11.))
            .text_color(ObsidianPalette::text_muted());

        if is_open {
            base.with_animation(
                (id, anim_gen),
                Animation::new(Duration::from_millis(CHEVRON_DURATION_MS))
                    .with_easing(ease_out_expo),
                |el, delta| el.with_transformation(Transformation::rotate(percentage(0.5 * delta))),
            )
            .into_any_element()
        } else if was_open {
            base.with_animation(
                (id, anim_gen),
                Animation::new(Duration::from_millis(CHEVRON_DURATION_MS))
                    .with_easing(ease_out_expo),
                |el, delta| {
                    el.with_transformation(Transformation::rotate(percentage(0.5 * (1.0 - delta))))
                },
            )
            .into_any_element()
        } else {
            base.into_any_element()
        }
    }

    fn render_gliding_indicator(&self) -> gpui_kit::AnyElement {
        let from_idx = self.hover_from_idx;
        let to_idx = self.hover_to_idx;
        let anim_gen = self.hover_anim_gen;

        div()
            .absolute()
            .left(px(MENU_PAD))
            .right(px(MENU_PAD))
            .h(px(MENU_ITEM_H))
            .rounded(px(7.))
            .bg(rgba(0xffffff14))
            .with_animation(
                ("vault-glide", anim_gen),
                Animation::new(Duration::from_millis(GLIDE_DURATION_MS))
                    .with_easing(ease_out_quart),
                move |el, delta| {
                    let y = MENU_PAD + (from_idx + (to_idx - from_idx) * delta) * MENU_STEP;
                    el.top(px(y))
                },
            )
            .into_any_element()
    }

    fn render_inline_dropdown(
        &self,
        id: &'static str,
        chevron_id: &'static str,
        icon: IconName,
        label: &'static str,
        menu: VaultMenu,
        width: f32,
        items: Vec<(&'static str, bool, usize)>,
        on_select: impl Fn(&mut Self, usize, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let is_open = self.open_menu == menu;
        let menu_gen = self.menu_anim_gen;
        let menu_for_click = menu.clone();

        let rows: Vec<_> = items
            .into_iter()
            .enumerate()
            .map(|(row_idx, (lbl, active, val_idx))| {
                let on_pick = on_select.clone();
                div()
                    .id((id, row_idx))
                    .w_full()
                    .h(px(MENU_ITEM_H))
                    .px_2p5()
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .font_medium()
                    .text_color(if active {
                        ObsidianPalette::text_primary()
                    } else {
                        ObsidianPalette::text_secondary()
                    })
                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                    .cursor_pointer()
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.glide_hover_to(row_idx, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on_pick(this, val_idx, cx);
                        this.close_menu(cx);
                    }))
                    .child(lbl)
            })
            .collect();

        div()
            .relative()
            .child(
                div()
                    .id(id)
                    .h(px(30.))
                    .px_2()
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_xs()
                    .font_medium()
                    .text_color(if is_open {
                        ObsidianPalette::text_primary()
                    } else {
                        ObsidianPalette::text_secondary()
                    })
                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_menu(menu_for_click.clone(), cx);
                    }))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(ObsidianPalette::text_muted())
                            .child(icon),
                    )
                    .child(label)
                    .child(self.render_chevron(chevron_id, &menu)),
            )
            .when(is_open, |wrap| {
                let indicator = self.render_gliding_indicator();
                wrap.child(
                    deferred(
                        div()
                            .absolute()
                            .left_0()
                            .top_full()
                            .w(px(width))
                            .p(px(MENU_PAD))
                            .rounded(px(12.))
                            .bg(rgb(0x171717))
                            .border_1()
                            .border_color(rgba(0xffffff15))
                            .shadow_lg()
                            .occlude()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .child(indicator)
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(MENU_ITEM_GAP))
                                            .children(rows),
                                    ),
                            )
                            .with_animation(
                                ("vault-pop", menu_gen),
                                Animation::new(Duration::from_millis(POPOVER_DURATION_MS))
                                    .with_easing(ease_out_expo),
                                |el, delta| el.mt(px(2.0 + 5.0 * delta)).opacity(delta),
                            ),
                    )
                    .with_priority(60),
                )
            })
    }

    fn render_project_card(
        &self,
        idx: usize,
        proj: &VaultProject,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let pid = proj.project_id.clone();
        let name = proj.display_name().to_string();
        let preview_line = proj
            .source_title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| proj.files.first().map(|f| f.filename.clone()))
            .unwrap_or_else(|| "Media Project".to_string());
        let folder_path = proj.folder_path.clone();
        let is_virtual = proj.virtual_project;
        let confirming_delete = self.pending_delete_id.as_deref() == Some(&pid);
        let menu_open = self.open_menu == VaultMenu::Card(pid.clone());
        let menu_gen = self.menu_anim_gen;
        let (bar_color, badge_label) = Self::badge_style(proj);

        let pid_card_click = pid.clone();
        let pid_open_click = pid.clone();
        let pid_menu_click = pid.clone();
        let pid_rename = pid.clone();
        let name_rename = name.clone();
        let pid_del = pid.clone();

        div()
            .id(("vault-card", idx))
            .flex_1()
            .min_w(px(280.))
            .h(px(164.))
            .rounded(px(16.))
            .bg(ObsidianPalette::bg_surface())
            .border_1()
            .border_color(ObsidianPalette::border_subtle())
            .hover(|s| {
                s.bg(rgb(0x141416))
                    .border_color(ObsidianPalette::border_strong())
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_project_detail(pid_card_click.clone(), cx);
            }))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .px_5()
                    .pt_5()
                    .pb_3()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_semibold()
                            .text_color(ObsidianPalette::text_primary())
                            .truncate()
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(ObsidianPalette::text_secondary())
                            .overflow_hidden()
                            .max_h(px(42.))
                            .child(preview_line),
                    ),
            )
            .child(
                div()
                    .px_5()
                    .py_3p5()
                    .border_t_1()
                    .border_color(rgba(0xffffff08))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .child(div().w(px(3.5)).h(px(10.)).rounded_full().bg(bar_color))
                                    .child(div().w(px(3.5)).h(px(10.)).rounded_full().bg(bar_color))
                                    .child(div().w(px(3.5)).h(px(10.)).rounded_full().bg(bar_color)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_medium()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .child(badge_label),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .when(confirming_delete, |row| {
                                let del_id = pid_del.clone();
                                row.child(
                                    Button::new(("vault-del-confirm", idx))
                                        .danger()
                                        .xsmall()
                                        .label("Delete")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.delete_project(del_id.clone(), cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id(("vault-del-cancel", idx))
                                        .text_xs()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pending_delete_id = None;
                                            cx.notify();
                                        }))
                                        .child("Cancel"),
                                )
                            })
                            .when(!confirming_delete, |row| {
                                row.when(!is_virtual, |r| {
                                    let indicator = self.render_gliding_indicator();
                                    let f_path = folder_path.clone();
                                    let pid_ask_del = pid_del.clone();
                                    r.child(
                                        div()
                                            .relative()
                                            .child(
                                                div()
                                                    .id(("vault-more", idx))
                                                    .w(px(24.))
                                                    .h(px(24.))
                                                    .rounded(px(6.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_color(if menu_open {
                                                        ObsidianPalette::text_primary()
                                                    } else {
                                                        ObsidianPalette::text_muted()
                                                    })
                                                    .hover(|s| {
                                                        s.bg(rgba(0xffffff0f))
                                                            .text_color(ObsidianPalette::text_primary())
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_menu(
                                                            VaultMenu::Card(pid_menu_click.clone()),
                                                            cx,
                                                        );
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_size(px(14.))
                                                            .child(IconName::EllipsisVertical),
                                                    ),
                                            )
                                            .when(menu_open, |wrap| {
                                                wrap.child(
                                                    deferred(
                                                        div()
                                                            .absolute()
                                                            .right_0()
                                                            .top_full()
                                                            .w(px(164.))
                                                            .p(px(MENU_PAD))
                                                            .rounded(px(12.))
                                                            .bg(rgb(0x171717))
                                                            .border_1()
                                                            .border_color(rgba(0xffffff15))
                                                            .shadow_lg()
                                                            .occlude()
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                |_, _, cx| cx.stop_propagation(),
                                                            )
                                                            .child(
                                                                div()
                                                                    .relative()
                                                                    .w_full()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .child(indicator)
                                                                    .child(
                                                                        div()
                                                                            .flex()
                                                                            .flex_col()
                                                                            .gap(px(MENU_ITEM_GAP))
                                                                            .child(
                                                                                div()
                                                                                    .id(("card-rename", idx))
                                                                                    .w_full()
                                                                                    .h(px(MENU_ITEM_H))
                                                                                    .px_2p5()
                                                                                    .rounded(px(7.))
                                                                                    .flex()
                                                                                    .items_center()
                                                                                    .gap_2()
                                                                                    .text_xs()
                                                                                    .text_color(ObsidianPalette::text_primary())
                                                                                    .cursor_pointer()
                                                                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                        if *h { this.glide_hover_to(0, cx); }
                                                                                    }))
                                                                                    .on_click(cx.listener(move |this, _, win, cx| {
                                                                                        this.begin_rename_project(pid_rename.clone(), name_rename.clone(), win, cx);
                                                                                    }))
                                                                                    .child(IconName::Pencil)
                                                                                    .child("Rename"),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .id(("card-folder", idx))
                                                                                    .w_full()
                                                                                    .h(px(MENU_ITEM_H))
                                                                                    .px_2p5()
                                                                                    .rounded(px(7.))
                                                                                    .flex()
                                                                                    .items_center()
                                                                                    .gap_2()
                                                                                    .text_xs()
                                                                                    .text_color(ObsidianPalette::text_primary())
                                                                                    .cursor_pointer()
                                                                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                        if *h { this.glide_hover_to(1, cx); }
                                                                                    }))
                                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                                        this.close_menu(cx);
                                                                                        if let Some(ref p) = f_path {
                                                                                            if let Err(err) = open::that(p) {
                                                                                                cx.emit(ShellEvent::Toast {
                                                                                                    message: format!("Could not open folder: {err}"),
                                                                                                    is_error: true,
                                                                                                });
                                                                                            }
                                                                                        }
                                                                                    }))
                                                                                    .child(IconName::FolderOpen)
                                                                                    .child("Open Folder"),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .id(("card-delete", idx))
                                                                                    .w_full()
                                                                                    .h(px(MENU_ITEM_H))
                                                                                    .px_2p5()
                                                                                    .rounded(px(7.))
                                                                                    .flex()
                                                                                    .items_center()
                                                                                    .gap_2()
                                                                                    .text_xs()
                                                                                    .text_color(ObsidianPalette::danger_text())
                                                                                    .cursor_pointer()
                                                                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                        if *h { this.glide_hover_to(2, cx); }
                                                                                    }))
                                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                                        this.close_menu(cx);
                                                                                        this.pending_delete_id = Some(pid_ask_del.clone());
                                                                                        cx.notify();
                                                                                    }))
                                                                                    .child(IconName::Trash)
                                                                                    .child("Delete"),
                                                                            ),
                                                                    ),
                                                            )
                                                            .with_animation(
                                                                ("vault-card-pop", menu_gen),
                                                                Animation::new(Duration::from_millis(
                                                                    POPOVER_DURATION_MS,
                                                                ))
                                                                .with_easing(ease_out_expo),
                                                                |el, delta| {
                                                                    el.mt(px(2.0 + 4.0 * delta))
                                                                        .opacity(delta)
                                                                },
                                                            ),
                                                    )
                                                    .with_priority(70),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w(px(1.))
                                            .h(px(12.))
                                            .bg(ObsidianPalette::border_subtle()),
                                    )
                                })
                                .child(
                                    div()
                                        .id(("vault-open-detail", idx))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(ObsidianPalette::text_primary())
                                        .hover(|s| s.text_color(ObsidianPalette::text_secondary()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_project_detail(pid_open_click.clone(), cx);
                                        }))
                                        .child("Open")
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(ObsidianPalette::text_secondary())
                                                .child(IconName::ChevronRight),
                                        ),
                                )
                            }),
                    ),
            )
    }

    fn render_rename_modal(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let modal_title = match self.rename_target {
            Some(RenameTarget::Clip(_)) => "Rename Clip",
            _ => "Rename Workspace",
        };
        div()
            .id("rename-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x000000aa))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(400.))
                    .p_5()
                    .rounded(px(16.))
                    .bg(rgb(0x141416))
                    .border_1()
                    .border_color(ObsidianPalette::border_strong())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(ObsidianPalette::text_primary())
                                    .child(modal_title),
                            )
                            .child(
                                div()
                                    .id("btn-rename-close")
                                    .text_color(ObsidianPalette::text_muted())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rename_target = None;
                                        cx.notify();
                                    }))
                                    .child(IconName::X),
                            ),
                    )
                    .child(Input::new(&self.rename_input).id("vault-rename-input"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("btn-rename-cancel")
                                    .h(px(32.))
                                    .px_3()
                                    .rounded(px(8.))
                                    .bg(ObsidianPalette::bg_surface())
                                    .border_1()
                                    .border_color(ObsidianPalette::border_subtle())
                                    .hover(|s| s.border_color(ObsidianPalette::border_strong()))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rename_target = None;
                                        cx.notify();
                                    }))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id("btn-rename-save")
                                    .h(px(32.))
                                    .px_4()
                                    .rounded(px(8.))
                                    .bg(ObsidianPalette::white_cta())
                                    .hover(|s| s.bg(ObsidianPalette::text_secondary()))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(ObsidianPalette::white_cta_text())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.submit_rename(cx);
                                    }))
                                    .child(if self.renaming { "Saving..." } else { "Save" }),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_ai_clipper_detail(
        &self,
        proj: &VaultProject,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let pid = proj.project_id.clone();
        let pid_studio = pid.clone();
        let pid_rename = pid.clone();
        let name_rename = proj.display_name().to_string();
        let pid_delete = pid.clone();
        let can_studio = proj.supports_studio();
        let is_trim = proj.is_trim_project();
        let zoom = self.clipper_zoom;
        let pan_x = self.clipper_pan_x;
        let pan_y = self.clipper_pan_y;
        let zoom_pct = (zoom * 100.0).round() as i32;
        let confirming_delete = self.pending_delete_id.as_deref() == Some(&pid);
        let selection_mode = self.file_selection_mode;
        let selected_count = self.selected_file_ids.len();

        let source_title = proj
            .source_title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| proj.files.first().and_then(|f| f.title.as_deref()))
            .unwrap_or("Source Video")
            .to_string();
        let source_channel = proj.source_channel_name().to_string();
        let ext_url = proj.external_source_url().map(ToOwned::to_owned);
        let display_url = ext_url.as_ref().map(|u| {
            let trimmed = u
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_start_matches("www.");
            if trimmed.len() > 26 {
                format!("{}...", &trimmed[..24])
            } else {
                trimmed.to_string()
            }
        });
        let ratio = proj.detected_aspect_ratio().to_string();
        let transcribe = proj
            .transcribe_provider
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Groq Cloud Whisper")
            .to_string();

        let steps: Vec<(&'static str, String)> = if is_trim {
            vec![
                ("Download", "yt-dlp".to_string()),
                ("Engine", "Video Trimmer".to_string()),
                ("Crop Ratio", ratio),
                ("Segments", format!("{} Clips", proj.files.len())),
            ]
        } else {
            vec![
                ("Download", "yt-dlp".to_string()),
                ("Transcribe", transcribe),
                ("Virality LLM", "AI Ranking".to_string()),
                ("Crop Ratio", ratio),
            ]
        };

        let node_w = BASE_NODE_W * zoom;
        let clip_w = BASE_CLIP_W * zoom;
        let thumb_h = BASE_CLIP_THUMB_H * zoom;

        // Compute screen positions of Source, Pipeline, and every Clip node
        let src_world = self.node_world_pos("source", (0.0, 0.0));
        let pipe_world = self.node_world_pos("pipeline", (BASE_PIPELINE_X, 0.0));
        let src_screen = (pan_x + src_world.0 * zoom, pan_y + src_world.1 * zoom);
        let pipe_screen = (pan_x + pipe_world.0 * zoom, pan_y + pipe_world.1 * zoom);

        let mut clip_positions: Vec<(f32, f32)> = Vec::with_capacity(proj.files.len());
        for idx in 0..proj.files.len() {
            let key = format!("clip-{idx}");
            let base = (BASE_CLIPS_X, idx as f32 * BASE_CLIP_PITCH_Y);
            let w = self.node_world_pos(&key, base);
            clip_positions.push((pan_x + w.0 * zoom, pan_y + w.1 * zoom));
        }

        // Layer 0: Single GPU dot-grid texture + local cursor spotlight + cubic Bezier cables
        let dot_step = (DOT_TILE_STEP as f32 * zoom).clamp(16.0, 34.0);
        let dot_scale = dot_step / DOT_TILE_STEP as f32;
        let dot_off_x = pan_x.rem_euclid(dot_step) - dot_step;
        let dot_off_y = pan_y.rem_euclid(dot_step) - dot_step;
        let dot_grid_img = cached_dot_grid_image();
        let is_dragging = !matches!(self.canvas_drag, CanvasDrag::None);

        let bounds_sink = self.canvas_bounds.clone();
        let mouse_pos = if is_dragging {
            None
        } else {
            self.mouse_viewport_pos
        };
        let cable_src_end = (src_screen.0 + node_w, src_screen.1 + 26.0 * zoom);
        let cable_pipe_in = (pipe_screen.0, pipe_screen.1 + 26.0 * zoom);
        let cable_pipe_out = (pipe_screen.0 + node_w, pipe_screen.1 + 26.0 * zoom);
        let cable_clip_targets: Vec<(f32, f32)> = clip_positions
            .iter()
            .map(|(x, y)| (*x, *y + 26.0 * zoom))
            .collect();

        let backdrop_canvas = canvas(
            move |bounds, _, _| {
                if let Ok(mut g) = bounds_sink.lock() {
                    *g = Some(bounds);
                }
                bounds
            },
            move |bounds, _, window, _| {
                let ox = f32::from(bounds.origin.x);
                let oy = f32::from(bounds.origin.y);

                // 1. Local cursor spotlight ONLY inside a 150px radius (~70 dots max, no sqrt!)
                if let Some((mx, my)) = mouse_pos {
                    let radius = 150.0_f32;
                    let radius_sq = radius * radius;
                    let rem_x = pan_x.rem_euclid(dot_step);
                    let rem_y = pan_y.rem_euclid(dot_step);
                    let dot_sz = (2.2 * dot_scale).clamp(1.6, 3.0);

                    let start_col = ((mx - radius - rem_x) / dot_step).floor() as i32;
                    let end_col = ((mx + radius - rem_x) / dot_step).ceil() as i32;
                    let start_row = ((my - radius - rem_y) / dot_step).floor() as i32;
                    let end_row = ((my + radius - rem_y) / dot_step).ceil() as i32;

                    for row in start_row..=end_row {
                        let y = rem_y + row as f32 * dot_step;
                        let dy = y - my;
                        let dy_sq = dy * dy;
                        for col in start_col..=end_col {
                            let x = rem_x + col as f32 * dot_step;
                            let dx = x - mx;
                            let d_sq = dx * dx + dy_sq;
                            if d_sq < radius_sq {
                                let factor = 1.0 - (d_sq / radius_sq);
                                let alpha = 0.28 * factor * factor;
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            point(px(ox + x), px(oy + y)),
                                            size(px(dot_sz), px(dot_sz)),
                                        ),
                                        hsla(0.0, 0.0, 1.0, alpha),
                                    )
                                    .corner_radii(px(dot_sz * 0.5)),
                                );
                            }
                        }
                    }
                }

                // Helper to paint a smooth horizontal cubic Bezier cable
                let paint_cable = |window: &mut Window, a: (f32, f32), b: (f32, f32)| {
                    let p0 = point(px(ox + a.0), px(oy + a.1));
                    let p3 = point(px(ox + b.0), px(oy + b.1));
                    let dx = (b.0 - a.0).abs().max(72.0 * zoom) * 0.52;
                    let c1 = point(px(ox + a.0 + dx), px(oy + a.1));
                    let c2 = point(px(ox + b.0 - dx), px(oy + b.1));
                    let mut pb = PathBuilder::stroke(px((1.25 * zoom).clamp(1.0, 2.0)));
                    pb.move_to(p0);
                    pb.cubic_bezier_to(p3, c1, c2);
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, rgba(0xffffff38));
                    }
                };

                // 2. Cable: Source -> AI Pipeline
                paint_cable(window, cable_src_end, cable_pipe_in);

                // 3. Branching Cables: AI Pipeline -> Every Clip Card
                for target in &cable_clip_targets {
                    paint_cable(window, cable_pipe_out, *target);
                }
            },
        )
        .size_full();

        // Build draggable Clip Cards
        let clip_nodes: Vec<_> = proj
            .files
            .iter()
            .enumerate()
            .map(|(idx, file)| {
                let (cx_pos, cy_pos) = clip_positions[idx];
                let node_key = format!("clip-{idx}");
                let file_id = file.id.clone();
                let title = file
                    .title
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("Clip #{}", idx + 1));
                let caption = if !is_trim {
                    file.caption
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned)
                } else {
                    None
                };
                let score = file.score_int().unwrap_or(90);
                let resolved_path = self.resolve_file_path(proj, file);
                let is_playing = self.inline_playing_file_id.as_deref() == Some(&file_id);
                let preview_img = if is_playing {
                    self.inline_frame.clone().or_else(|| {
                        resolved_path
                            .as_ref()
                            .and_then(|p| self.thumbnails.get(&p.to_string_lossy().to_string()))
                            .cloned()
                    })
                } else {
                    resolved_path
                        .as_ref()
                        .and_then(|p| self.thumbnails.get(&p.to_string_lossy().to_string()))
                        .cloned()
                };
                let has_preview = preview_img.is_some();
                let caption_open = self.expanded_caption_idx == Some(idx);
                let file_menu_open = self.open_menu == VaultMenu::ClipFile(file_id.clone());
                let file_del_confirm = self.pending_delete_file_id.as_deref() == Some(&file_id);
                let is_selected = self.selected_file_ids.contains(&file_id);
                let menu_gen = self.menu_anim_gen;

                let play_path = resolved_path.clone();
                let play_fid = file_id.clone();
                let dl_path = resolved_path.clone();
                let dl_name = if file.filename.is_empty() {
                    format!("clip_{}.mp4", idx + 1)
                } else {
                    file.filename.clone()
                };

                let fid_menu = file_id.clone();
                let fid_studio = file_id.clone();
                let pid_for_clip_studio = pid.clone();
                let fid_select = file_id.clone();
                let fid_card_sel = file_id.clone();
                let fid_rename = file_id.clone();
                let title_for_rename = title.clone();
                let fid_ask_del = file_id.clone();
                let fid_confirm_del = file_id.clone();
                let caption_for_popover = caption.clone();

                div()
                    .id(("clip-node-wrap", idx))
                    .absolute()
                    .left(px(cx_pos))
                    .top(px(cy_pos))
                    .w(px(clip_w))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if this.file_selection_mode {
                                this.toggle_file_selected(fid_card_sel.clone(), cx);
                            } else {
                                this.start_node_drag(node_key.clone(), ev, cx);
                            }
                        }),
                    )
                    // Main Clip Card
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .rounded(px(14.))
                            .bg(rgb(0x171717))
                            .border_1()
                            .border_color(if is_selected {
                                ObsidianPalette::accent_text()
                            } else {
                                rgba(0xffffff14).into()
                            })
                            .shadow_lg()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            // Multi-select checkmark badge
                            .when(selection_mode, |card| {
                                card.child(
                                    div()
                                        .absolute()
                                        .top_2()
                                        .right_2()
                                        .w(px(20.))
                                        .h(px(20.))
                                        .rounded_full()
                                        .bg(if is_selected {
                                            ObsidianPalette::accent()
                                        } else {
                                            rgba(0x00000088).into()
                                        })
                                        .border_1()
                                        .border_color(if is_selected {
                                            ObsidianPalette::accent_text()
                                        } else {
                                            rgba(0xffffff55).into()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.))
                                        .text_color(ObsidianPalette::text_primary())
                                        .when(is_selected, |b| b.child(IconName::Check)),
                                )
                            })
                            // Inline 30 FPS Video Player / Thumbnail Area
                            .child(
                                div()
                                    .id(("clip-inline-player", idx))
                                    .relative()
                                    .w_full()
                                    .h(px(thumb_h))
                                    .bg(rgb(0x050507))
                                    .border_b_1()
                                    .border_color(rgba(0xffffff0f))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.file_selection_mode {
                                            this.toggle_file_selected(play_fid.clone(), cx);
                                            return;
                                        }
                                        if let Some(ref p) = play_path {
                                            this.toggle_inline_play(
                                                play_fid.clone(),
                                                p.clone(),
                                                cx,
                                            );
                                        }
                                    }))
                                    .when_some(preview_img, |box_el, img_handle| {
                                        box_el.child(
                                            img(ImageSource::Render(img_handle))
                                                .size_full()
                                                .object_fit(ObjectFit::Contain),
                                        )
                                    })
                                    .when(!has_preview, |box_el| {
                                        box_el.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap_1()
                                                .text_color(ObsidianPalette::text_muted())
                                                .child(IconName::Film)
                                                .child(
                                                    div()
                                                        .text_size(px(10.))
                                                        .child("Click to play"),
                                                ),
                                        )
                                    })
                                    // Subtle Play / Playing Pill Overlay
                                    .child(
                                        div()
                                            .absolute()
                                            .bottom_2()
                                            .left_2()
                                            .px_2()
                                            .py(px(3.))
                                            .rounded_full()
                                            .bg(rgba(0x000000aa))
                                            .border_1()
                                            .border_color(rgba(0xffffff22))
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_size(px(10.))
                                            .font_medium()
                                            .text_color(ObsidianPalette::text_primary())
                                            .child(if is_playing {
                                                IconName::Pause
                                            } else {
                                                IconName::Play
                                            })
                                            .child(if is_playing {
                                                format_duration(self.inline_pts_sec)
                                            } else {
                                                "Play".to_string()
                                            }),
                                    ),
                            )
                            // Clip Title (draggable grab area)
                            .child(
                                div()
                                    .px_3()
                                    .pt_2p5()
                                    .pb_1()
                                    .cursor_grab()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(ObsidianPalette::text_primary())
                                    .truncate()
                                    .child(title),
                            )
                            // Caption trigger row (opens floating popover on right) + Copy button
                            .when_some(caption, |card, cap_text| {
                                let cap_copy = cap_text.clone();
                                card.child(
                                    div()
                                        .mx_1p5()
                                        .mb_1p5()
                                        .px_2()
                                        .py_1()
                                        .rounded(px(8.))
                                        .bg(if caption_open {
                                            rgba(0xffffff10)
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .hover(|s| s.bg(rgba(0xffffff0a)))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .child(
                                            div()
                                                .id(("clip-caption-toggle", idx))
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(11.))
                                                .text_color(ObsidianPalette::text_secondary())
                                                .hover(|s| {
                                                    s.text_color(ObsidianPalette::text_primary())
                                                })
                                                .truncate()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.expanded_caption_idx =
                                                        if this.expanded_caption_idx == Some(idx) {
                                                            None
                                                        } else {
                                                            Some(idx)
                                                        };
                                                    cx.notify();
                                                }))
                                                .child(cap_text),
                                        )
                                        .child(
                                            div()
                                                .id(("clip-caption-copy", idx))
                                                .p_1()
                                                .rounded(px(6.))
                                                .text_color(ObsidianPalette::text_secondary())
                                                .hover(|s| {
                                                    s.bg(rgba(0xffffff14))
                                                        .text_color(ObsidianPalette::text_primary())
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(cap_copy.clone()),
                                                    );
                                                    cx.emit(ShellEvent::Toast {
                                                        message: "Caption copied.".to_string(),
                                                        is_error: false,
                                                    });
                                                }))
                                                .child(
                                                    div().text_size(px(12.)).child(IconName::Copy),
                                                ),
                                        ),
                                )
                            })
                            // Bottom bar: Score % + Clip # | ⋮ (Studio / Select / Rename / Delete) | Download
                            .child(
                                div()
                                    .px_3()
                                    .py_2p5()
                                    .border_t_1()
                                    .border_color(rgba(0xffffff0a))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(ObsidianPalette::text_primary())
                                                    .child(if is_trim {
                                                        format!("Clip #{}", idx + 1)
                                                    } else {
                                                        format!("Score {score}%")
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .text_color(ObsidianPalette::text_secondary())
                                                    .child(if is_trim {
                                                        format!(
                                                            "{} - {}",
                                                            file.start_time_display(),
                                                            file.end_time_display()
                                                        )
                                                    } else {
                                                        format!("Clip #{}", idx + 1)
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .when(file_del_confirm, |row| {
                                                let del_id = fid_confirm_del.clone();
                                                row.child(
                                                    Button::new(("clip-del-yes", idx))
                                                        .danger()
                                                        .xsmall()
                                                        .label("Delete")
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.delete_vault_item(
                                                                    del_id.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id(("clip-del-no", idx))
                                                        .text_xs()
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.pending_delete_file_id = None;
                                                            cx.notify();
                                                        }))
                                                        .child("Cancel"),
                                                )
                                            })
                                            .when(!file_del_confirm, |row| {
                                                let indicator = self.render_gliding_indicator();
                                                row.child(
                                                    div()
                                                        .relative()
                                                        .child(
                                                            div()
                                                                .id(("clip-more", idx))
                                                                .w(px(24.))
                                                                .h(px(24.))
                                                                .rounded(px(6.))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .text_color(ObsidianPalette::text_muted())
                                                                .hover(|s| {
                                                                    s.bg(rgba(0xffffff0f)).text_color(
                                                                        ObsidianPalette::text_primary(),
                                                                    )
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.toggle_menu(
                                                                            VaultMenu::ClipFile(
                                                                                fid_menu.clone(),
                                                                            ),
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(13.))
                                                                        .child(
                                                                            IconName::EllipsisVertical,
                                                                        ),
                                                                ),
                                                        )
                                                        .when(file_menu_open, |wrap| {
                                                            wrap.child(
                                                                deferred(
                                                                    div()
                                                                        .absolute()
                                                                        .right_0()
                                                                        .top_full()
                                                                        .w(px(164.))
                                                                        .p(px(MENU_PAD))
                                                                        .rounded(px(12.))
                                                                        .bg(rgb(0x171717))
                                                                        .border_1()
                                                                        .border_color(rgba(0xffffff15))
                                                                        .shadow_lg()
                                                                        .occlude()
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            |_, _, cx| {
                                                                                cx.stop_propagation()
                                                                            },
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .relative()
                                                                                .w_full()
                                                                                .flex()
                                                                                .flex_col()
                                                                                .child(indicator)
                                                                                .child(
                                                                                    div()
                                                                                        .flex()
                                                                                        .flex_col()
                                                                                        .gap(px(MENU_ITEM_GAP))
                                                                                        .child(
                                                                                            div()
                                                                                                .id(("clip-open-studio", idx))
                                                                                                .w_full()
                                                                                                .h(px(MENU_ITEM_H))
                                                                                                .px_2p5()
                                                                                                .rounded(px(7.))
                                                                                                .flex()
                                                                                                .items_center()
                                                                                                .gap_2()
                                                                                                .text_xs()
                                                                                                .text_color(ObsidianPalette::text_primary())
                                                                                                .cursor_pointer()
                                                                                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                                    if *h { this.glide_hover_to(0, cx); }
                                                                                                }))
                                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                                    this.close_menu(cx);
                                                                                                    this.stop_inline_inner();
                                                                                                    cx.emit(ShellEvent::OpenStudio {
                                                                                                        project_id: pid_for_clip_studio.clone(),
                                                                                                        clip_id: Some(fid_studio.clone()),
                                                                                                    });
                                                                                                }))
                                                                                                .child(IconName::Play)
                                                                                                .child("Open in Studio"),
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .id(("clip-select", idx))
                                                                                                .w_full()
                                                                                                .h(px(MENU_ITEM_H))
                                                                                                .px_2p5()
                                                                                                .rounded(px(7.))
                                                                                                .flex()
                                                                                                .items_center()
                                                                                                .gap_2()
                                                                                                .text_xs()
                                                                                                .text_color(ObsidianPalette::text_primary())
                                                                                                .cursor_pointer()
                                                                                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                                    if *h { this.glide_hover_to(1, cx); }
                                                                                                }))
                                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                                    this.close_menu(cx);
                                                                                                    this.file_selection_mode = true;
                                                                                                    this.selected_file_ids.insert(fid_select.clone());
                                                                                                    cx.notify();
                                                                                                }))
                                                                                                .child(IconName::Check)
                                                                                                .child("Select"),
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .id(("clip-rename", idx))
                                                                                                .w_full()
                                                                                                .h(px(MENU_ITEM_H))
                                                                                                .px_2p5()
                                                                                                .rounded(px(7.))
                                                                                                .flex()
                                                                                                .items_center()
                                                                                                .gap_2()
                                                                                                .text_xs()
                                                                                                .text_color(ObsidianPalette::text_primary())
                                                                                                .cursor_pointer()
                                                                                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                                    if *h { this.glide_hover_to(2, cx); }
                                                                                                }))
                                                                                                .on_click(cx.listener(move |this, _, win, cx| {
                                                                                                    this.begin_rename_clip(
                                                                                                        fid_rename.clone(),
                                                                                                        title_for_rename.clone(),
                                                                                                        win,
                                                                                                        cx,
                                                                                                    );
                                                                                                }))
                                                                                                .child(IconName::Pencil)
                                                                                                .child("Rename"),
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .id(("clip-ask-del", idx))
                                                                                                .w_full()
                                                                                                .h(px(MENU_ITEM_H))
                                                                                                .px_2p5()
                                                                                                .rounded(px(7.))
                                                                                                .flex()
                                                                                                .items_center()
                                                                                                .gap_2()
                                                                                                .text_xs()
                                                                                                .text_color(ObsidianPalette::danger_text())
                                                                                                .cursor_pointer()
                                                                                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                                    if *h { this.glide_hover_to(3, cx); }
                                                                                                }))
                                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                                    this.close_menu(cx);
                                                                                                    this.pending_delete_file_id = Some(fid_ask_del.clone());
                                                                                                    cx.notify();
                                                                                                }))
                                                                                                .child(IconName::Trash)
                                                                                                .child("Delete"),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                        .with_animation(
                                                                            ("clip-menu-pop", menu_gen),
                                                                            Animation::new(
                                                                                Duration::from_millis(
                                                                                    POPOVER_DURATION_MS,
                                                                                ),
                                                                            )
                                                                            .with_easing(ease_out_expo),
                                                                            |el, delta| {
                                                                                el.mt(px(2.0 + 4.0 * delta))
                                                                                    .opacity(delta)
                                                                            },
                                                                        ),
                                                                )
                                                                .with_priority(80),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(1.))
                                                        .h(px(12.))
                                                        .bg(ObsidianPalette::border_subtle()),
                                                )
                                                .child(
                                                    div()
                                                        .id(("clip-download", idx))
                                                        .w(px(26.))
                                                        .h(px(26.))
                                                        .rounded(px(6.))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .hover(|s| {
                                                            s.bg(rgba(0xffffff12)).text_color(
                                                                ObsidianPalette::text_primary(),
                                                            )
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some(ref path) = dl_path {
                                                                    this.save_file_copy(
                                                                        path.clone(),
                                                                        dl_name.clone(),
                                                                        cx,
                                                                    );
                                                                }
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(14.))
                                                                .child(IconName::Download),
                                                        ),
                                                )
                                            }),
                                    ),
                            ),
                    )
                    // Floating Caption Popover to the RIGHT of the clip card (never changes card height!)
                    .when(caption_open, |wrap| {
                        if let Some(full_caption) = caption_for_popover {
                            let copy_text = full_caption.clone();
                            wrap.child(
                                deferred(
                                    div()
                                        .absolute()
                                        .left_full()
                                        .top(px(thumb_h - 40.0))
                                        .ml_3()
                                        .w(px(280.))
                                        .p_3p5()
                                        .rounded(px(14.))
                                        .bg(rgb(0x171717))
                                        .border_1()
                                        .border_color(rgba(0xffffff1c))
                                        .shadow_lg()
                                        .occlude()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .flex()
                                        .flex_col()
                                        .gap_2p5()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .font_semibold()
                                                        .text_color(ObsidianPalette::text_muted())
                                                        .child(format!("Clip #{} Caption", idx + 1)),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .child(
                                                            div()
                                                                .id(("cap-pop-copy", idx))
                                                                .px_2()
                                                                .py(px(2.))
                                                                .rounded(px(6.))
                                                                .bg(rgba(0xffffff0f))
                                                                .hover(|s| s.bg(rgba(0xffffff1a)))
                                                                .text_size(px(10.5))
                                                                .text_color(ObsidianPalette::text_primary())
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |_, _, _, cx| {
                                                                        cx.write_to_clipboard(
                                                                            ClipboardItem::new_string(
                                                                                copy_text.clone(),
                                                                            ),
                                                                        );
                                                                        cx.emit(ShellEvent::Toast {
                                                                            message: "Caption copied."
                                                                                .to_string(),
                                                                            is_error: false,
                                                                        });
                                                                    },
                                                                ))
                                                                .child("Copy"),
                                                        )
                                                        .child(
                                                            div()
                                                                .id(("cap-pop-close", idx))
                                                                .text_color(
                                                                    ObsidianPalette::text_muted(),
                                                                )
                                                                .hover(|s| {
                                                                    s.text_color(
                                                                        ObsidianPalette::text_primary(),
                                                                    )
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.expanded_caption_idx =
                                                                            None;
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child(IconName::X),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(("cap-pop-body", idx))
                                                .max_h(px(220.))
                                                .overflow_y_scroll()
                                                .text_size(px(12.))
                                                .line_height(px(19.))
                                                .text_color(ObsidianPalette::text_primary())
                                                .child(full_caption),
                                        ),
                                )
                                .with_priority(90),
                            )
                        } else {
                            wrap
                        }
                    })
            })
            .collect();

        div()
            .relative()
            .size_full()
            .bg(rgb(0x060608))
            .flex()
            .flex_col()
            // Top bar: < Back / Workspace Name   [Open Studio]
            .child(
                div()
                    .w_full()
                    .px_6()
                    .py_3p5()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .min_w_0()
                            .child(
                                div()
                                    .id("clipper-back-btn")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_detail(cx);
                                    }))
                                    .child(IconName::ChevronLeft)
                                    .child("Back"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(ObsidianPalette::text_muted())
                                    .child("/"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_bold()
                                    .text_color(ObsidianPalette::text_primary())
                                    .truncate()
                                    .child(proj.display_name().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(confirming_delete, |row| {
                                let del_id = pid_delete.clone();
                                row.child(
                                    Button::new("clipper-confirm-delete")
                                        .danger()
                                        .xsmall()
                                        .label("Confirm Delete")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.delete_project(del_id.clone(), cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("clipper-cancel-delete")
                                        .text_xs()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pending_delete_id = None;
                                            cx.notify();
                                        }))
                                        .child("Cancel"),
                                )
                            })
                            .when(can_studio, |row| {
                                row.child(
                                    div()
                                        .id("btn-clipper-open-studio")
                                        .h(px(30.))
                                        .px_4()
                                        .rounded_full()
                                        .bg(ObsidianPalette::white_cta())
                                        .hover(|s| s.bg(ObsidianPalette::text_secondary()))
                                        .flex()
                                        .items_center()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(ObsidianPalette::white_cta_text())
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.stop_inline_inner();
                                            cx.emit(ShellEvent::OpenStudio {
                                                project_id: pid_studio.clone(),
                                                clip_id: None,
                                            });
                                        }))
                                        .child("Open Studio"),
                                )
                            }),
                    ),
            )
            // Interactive Infinite Dotted Canvas Viewport (Pan + Ctrl+Scroll Zoom + Draggable Nodes + Bezier Cables)
            .child(
                div()
                    .id("clipper-canvas-viewport")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .cursor_grab()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            this.close_menu(cx);
                            this.expanded_caption_idx = None;
                            this.canvas_drag = CanvasDrag::Pan {
                                start_mouse: (f32::from(ev.position.x), f32::from(ev.position.y)),
                                start_pan: (this.clipper_pan_x, this.clipper_pan_y),
                            };
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(Self::handle_canvas_mouse_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if !matches!(this.canvas_drag, CanvasDrag::None) {
                                this.canvas_drag = CanvasDrag::None;
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if !matches!(this.canvas_drag, CanvasDrag::None) {
                                this.canvas_drag = CanvasDrag::None;
                                cx.notify();
                            }
                        }),
                    )
                    .on_scroll(cx.listener(Self::handle_canvas_scroll))
                    // Layer 0a: 1-draw-call pre-baked GPU dotted grid texture
                    .child(
                        div()
                            .absolute()
                            .left(px(dot_off_x))
                            .top(px(dot_off_y))
                            .w(px(DOT_TEX_W as f32 * dot_scale))
                            .h(px(DOT_TEX_H as f32 * dot_scale))
                            .child(
                                img(ImageSource::Render(dot_grid_img))
                                    .size_full()
                                    .object_fit(ObjectFit::Fill),
                            ),
                    )
                    // Layer 0b: Local Spotlight + Branching Bezier Cables
                    .child(div().absolute().inset_0().child(backdrop_canvas))
                    // Layer 1: NODE 1 (Source - Ingested)
                    .child(
                        div()
                            .id("node-source")
                            .absolute()
                            .left(px(src_screen.0))
                            .top(px(src_screen.1))
                            .w(px(node_w))
                            .rounded(px(14.))
                            .bg(rgb(0x171717))
                            .border_1()
                            .border_color(rgba(0xffffff14))
                            .shadow_lg()
                            .overflow_hidden()
                            .cursor_grab()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.start_node_drag("source".to_string(), ev, cx);
                                }),
                            )
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px_3p5()
                                    .py_2p5()
                                    .bg(rgba(0xffffff05))
                                    .border_b_1()
                                    .border_color(rgba(0xffffff0f))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_semibold()
                                            .text_color(ObsidianPalette::text_primary())
                                            .child("Source"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child("Ingested"),
                                    ),
                            )
                            .child(Self::render_node_kv("Input Video", source_title, true))
                            .child(Self::render_node_kv("Channel / Source", source_channel, true))
                            .child(
                                div()
                                    .px_3p5()
                                    .py_2p5()
                                    .border_b_1()
                                    .border_color(rgba(0xffffff0a))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(9.5))
                                            .text_color(ObsidianPalette::text_muted())
                                            .child("Link YouTube"),
                                    )
                                    .child(if let (Some(url), Some(disp)) = (ext_url, display_url) {
                                        div()
                                            .id("clipper-source-url")
                                            .text_size(px(11.5))
                                            .font_medium()
                                            .text_color(ObsidianPalette::text_primary())
                                            .hover(|s| s.underline())
                                            .truncate()
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(move |_, _, _, _| {
                                                let _ = open::that(&url);
                                            }))
                                            .child(disp)
                                            .into_any_element()
                                    } else {
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(ObsidianPalette::text_muted())
                                            .child("Source unavailable")
                                            .into_any_element()
                                    }),
                            )
                            .child(Self::render_node_kv(
                                "Total Clips",
                                format!("{} Clips", proj.files.len()),
                                false,
                            )),
                    )
                    // Layer 1: NODE 2 (AI Pipeline / Trim Pipeline - Task)
                    .child(
                        div()
                            .id("node-pipeline")
                            .absolute()
                            .left(px(pipe_screen.0))
                            .top(px(pipe_screen.1))
                            .w(px(node_w))
                            .rounded(px(14.))
                            .bg(rgb(0x171717))
                            .border_1()
                            .border_color(rgba(0xffffff14))
                            .shadow_lg()
                            .overflow_hidden()
                            .cursor_grab()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.start_node_drag("pipeline".to_string(), ev, cx);
                                }),
                            )
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px_3p5()
                                    .py_2p5()
                                    .bg(rgba(0xffffff05))
                                    .border_b_1()
                                    .border_color(rgba(0xffffff0f))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_semibold()
                                            .text_color(ObsidianPalette::text_primary())
                                            .child(if is_trim {
                                                "Trim Pipeline"
                                            } else {
                                                "AI Pipeline"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child("Task"),
                                    ),
                            )
                            .children(steps.into_iter().enumerate().map(|(i, (lbl, val))| {
                                div()
                                    .px_3p5()
                                    .py_2p5()
                                    .when(i < 3, |d| {
                                        d.border_b_1().border_color(rgba(0xffffff0a))
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_size(px(9.5))
                                                    .text_color(ObsidianPalette::text_muted())
                                                    .child(lbl),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_medium()
                                                    .text_color(ObsidianPalette::text_primary())
                                                    .truncate()
                                                    .child(val),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(ObsidianPalette::accent_text())
                                            .child(IconName::Check),
                                    )
                            })),
                    )
                    // Layer 1: NODE 3+ (Draggable Output Clip Cards)
                    .when(clip_nodes.is_empty(), |vp| {
                        vp.child(
                            div()
                                .absolute()
                                .left(px(pan_x + BASE_CLIPS_X * zoom))
                                .top(px(pan_y))
                                .w(px(clip_w))
                                .p_4()
                                .rounded(px(14.))
                                .bg(rgb(0x171717))
                                .border_1()
                                .border_color(rgba(0xffffff14))
                                .text_xs()
                                .text_color(ObsidianPalette::text_secondary())
                                .child("No clips have finished rendering yet."),
                        )
                    })
                    .children(clip_nodes),
            )
            // Floating bottom-left ID badge
            .child(
                div()
                    .absolute()
                    .bottom_5()
                    .left_6()
                    .px_2p5()
                    .py_1()
                    .rounded(px(7.))
                    .bg(rgb(0x171717))
                    .border_1()
                    .border_color(rgba(0xffffff18))
                    .text_size(px(10.5))
                    .text_color(ObsidianPalette::text_primary())
                    .child(format!("ID: {pid}")),
            )
            // Floating bottom-center Multi-Select Bar (when selection mode active)
            .when(selection_mode, |root| {
                root.child(
                    div()
                        .absolute()
                        .bottom_5()
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_4()
                                .py_2()
                                .rounded_full()
                                .bg(rgb(0x171717))
                                .border_1()
                                .border_color(rgba(0xffffff22))
                                .shadow_lg()
                                .flex()
                                .items_center()
                                .gap_3()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(ObsidianPalette::text_primary())
                                        .child(format!("{selected_count} selected")),
                                )
                                .child(
                                    Button::new("btn-batch-delete")
                                        .danger()
                                        .xsmall()
                                        .label(if self.deleting_batch {
                                            "Deleting..."
                                        } else {
                                            "Delete Selected"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.delete_selected_files(cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("btn-batch-cancel")
                                        .text_xs()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.file_selection_mode = false;
                                            this.selected_file_ids.clear();
                                            cx.notify();
                                        }))
                                        .child("Cancel"),
                                ),
                        ),
                )
            })
            // Floating right vertical canvas toolbar
            .child(
                div()
                    .absolute()
                    .right_5()
                    .top(px(140.))
                    .p_1p5()
                    .rounded_full()
                    .bg(rgb(0x171717))
                    .border_1()
                    .border_color(rgba(0xffffff18))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("bar-reset-layout")
                            .w(px(30.))
                            .h(px(30.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(ObsidianPalette::text_secondary())
                            .hover(|s| {
                                s.bg(rgba(0xffffff12))
                                    .text_color(ObsidianPalette::text_primary())
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_clipper_canvas(cx);
                            }))
                            .child(div().text_size(px(13.)).child(IconName::RotateCcw)),
                    )
                    .when(!proj.virtual_project, |bar| {
                        bar.child(
                            div()
                                .id("bar-rename-ws")
                                .w(px(30.))
                                .h(px(30.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(ObsidianPalette::text_secondary())
                                .hover(|s| {
                                    s.bg(rgba(0xffffff12))
                                        .text_color(ObsidianPalette::text_primary())
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, win, cx| {
                                    this.begin_rename_project(
                                        pid_rename.clone(),
                                        name_rename.clone(),
                                        win,
                                        cx,
                                    );
                                }))
                                .child(div().text_size(px(13.)).child(IconName::Pencil)),
                        )
                        .child(
                            div()
                                .id("bar-del-ws")
                                .w(px(30.))
                                .h(px(30.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(ObsidianPalette::text_secondary())
                                .hover(|s| {
                                    s.bg(ObsidianPalette::danger_surface())
                                        .text_color(ObsidianPalette::danger_text())
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.pending_delete_id = Some(pid.clone());
                                    cx.notify();
                                }))
                                .child(div().text_size(px(13.)).child(IconName::Trash)),
                        )
                    })
                    .child(div().w(px(16.)).h(px(1.)).my_1().bg(rgba(0xffffff16)))
                    .child(
                        div()
                            .id("bar-zoom-in")
                            .w(px(30.))
                            .h(px(30.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(ObsidianPalette::text_secondary())
                            .hover(|s| {
                                s.bg(rgba(0xffffff12))
                                    .text_color(ObsidianPalette::text_primary())
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clipper_zoom = (this.clipper_zoom + 0.1).min(1.6);
                                cx.notify();
                            }))
                            .child(div().text_size(px(13.)).child(IconName::Plus)),
                    )
                    .child(
                        div()
                            .id("bar-zoom-label")
                            .py_0p5()
                            .text_size(px(10.))
                            .font_medium()
                            .text_color(ObsidianPalette::text_secondary())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clipper_zoom = 1.0;
                                cx.notify();
                            }))
                            .child(format!("{zoom_pct}%")),
                    )
                    .child(
                        div()
                            .id("bar-zoom-out")
                            .w(px(30.))
                            .h(px(30.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(ObsidianPalette::text_secondary())
                            .hover(|s| {
                                s.bg(rgba(0xffffff12))
                                    .text_color(ObsidianPalette::text_primary())
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clipper_zoom = (this.clipper_zoom - 0.1).max(0.55);
                                cx.notify();
                            }))
                            .child(div().text_size(px(13.)).child(IconName::Minus)),
                    ),
            )
    }

    fn render_node_kv(label: &'static str, value: String, show_border: bool) -> gpui_kit::Div {
        div()
            .px_3p5()
            .py_2p5()
            .when(show_border, |d| {
                d.border_b_1().border_color(rgba(0xffffff0a))
            })
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(ObsidianPalette::text_muted())
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .font_medium()
                    .text_color(ObsidianPalette::text_primary())
                    .truncate()
                    .child(value),
            )
    }

    fn render_standard_detail(
        &self,
        proj: &VaultProject,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let pid = proj.project_id.clone();
        let pid_studio = pid.clone();
        let pid_rename = pid.clone();
        let name_rename = proj.display_name().to_string();
        let pid_del = pid.clone();
        let folder_path = proj.folder_path.clone();
        let can_studio = proj.supports_studio();
        let total_size = format_bytes(proj.total_files_bytes());
        let file_count = proj.files.len();
        let header_menu_open = self.open_menu == VaultMenu::DetailHeader;
        let menu_gen = self.menu_anim_gen;
        let confirming_delete = self.pending_delete_id.as_deref() == Some(&pid);

        let visible_files: Vec<(usize, &VaultFileRecord)> = proj
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| self.media_filter.matches(f))
            .collect();

        let orient_counts: Vec<(MediaOrientationFilter, usize)> = MediaOrientationFilter::ALL
            .into_iter()
            .map(|f| {
                let c = proj.files.iter().filter(|item| f.matches(item)).count();
                (f, c)
            })
            .collect();

        div()
            .id("vault-standard-detail-scroll")
            .size_full()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_menu(cx)),
            )
            .child(
                div()
                    .max_w(px(1080.))
                    .w_full()
                    .mx_auto()
                    .pb_12()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        div()
                            .pb_4()
                            .border_b_1()
                            .border_color(rgba(0xffffff0f))
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_4()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .id("std-back-btn")
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(ObsidianPalette::text_secondary())
                                                    .hover(|s| {
                                                        s.text_color(ObsidianPalette::text_primary())
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.close_detail(cx);
                                                    }))
                                                    .child(IconName::ChevronLeft)
                                                    .child("Back"),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(ObsidianPalette::text_muted())
                                                    .child("/"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(ObsidianPalette::text_muted())
                                                    .child(pid.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .when(confirming_delete, |row| {
                                                let del_id = pid_del.clone();
                                                row.child(
                                                    Button::new("std-confirm-delete")
                                                        .danger()
                                                        .xsmall()
                                                        .label("Confirm Delete")
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.delete_project(
                                                                    del_id.clone(),
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("std-cancel-delete")
                                                        .text_xs()
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.pending_delete_id = None;
                                                            cx.notify();
                                                        }))
                                                        .child("Cancel"),
                                                )
                                            })
                                            .when(can_studio, |row| {
                                                row.child(
                                                    div()
                                                        .id("btn-std-open-studio")
                                                        .h(px(28.))
                                                        .px_3p5()
                                                        .rounded_full()
                                                        .bg(ObsidianPalette::white_cta())
                                                        .hover(|s| {
                                                            s.bg(ObsidianPalette::text_secondary())
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .text_xs()
                                                        .font_semibold()
                                                        .text_color(ObsidianPalette::white_cta_text())
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.stop_inline_inner();
                                                                cx.emit(ShellEvent::OpenStudio {
                                                                    project_id: pid_studio.clone(),
                                                                    clip_id: None,
                                                                });
                                                            },
                                                        ))
                                                        .child("Open Studio"),
                                                )
                                            })
                                            .when(!proj.virtual_project, |row| {
                                                let indicator = self.render_gliding_indicator();
                                                let f_path = folder_path.clone();
                                                let ask_del = pid_del.clone();
                                                row.child(
                                                    div()
                                                        .relative()
                                                        .child(
                                                            div()
                                                                .id("btn-std-header-more")
                                                                .w(px(28.))
                                                                .h(px(28.))
                                                                .rounded(px(8.))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .text_color(
                                                                    ObsidianPalette::text_secondary(),
                                                                )
                                                                .hover(|s| {
                                                                    s.bg(rgba(0xffffff0f))
                                                                        .text_color(ObsidianPalette::text_primary())
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.toggle_menu(
                                                                            VaultMenu::DetailHeader,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(IconName::EllipsisVertical),
                                                        )
                                                        .when(header_menu_open, |wrap| {
                                                            wrap.child(
                                                                deferred(
                                                                    div()
                                                                        .absolute()
                                                                        .right_0()
                                                                        .top_full()
                                                                        .w(px(164.))
                                                                        .p(px(MENU_PAD))
                                                                        .rounded(px(12.))
                                                                        .bg(rgb(0x171717))
                                                                        .border_1()
                                                                        .border_color(rgba(0xffffff15))
                                                                        .shadow_lg()
                                                                        .occlude()
                                                                        .on_mouse_down(
                                                                            MouseButton::Left,
                                                                            |_, _, cx| {
                                                                                cx.stop_propagation()
                                                                            },
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .relative()
                                                                                .w_full()
                                                                                .flex()
                                                                                .flex_col()
                                                                                .child(indicator)
                                                                                .child(
                                                                                    div()
                                                                                        .flex()
                                                                                        .flex_col()
                                                                                        .gap(px(MENU_ITEM_GAP))
                                                                                        .child(
                                                                                            div()
                                                                                                .id("std-menu-rename")
                                                                                                .w_full()
                                                                                                .h(px(MENU_ITEM_H))
                                                                                                .px_2p5()
                                                                                                .rounded(px(7.))
                                                                                                .flex()
                                                                                                .items_center()
                                                                                                .gap_2()
                                                                                                .text_xs()
                                                                                                .text_color(ObsidianPalette::text_primary())
                                                                                                .cursor_pointer()
                                                                                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                                    if *h { this.glide_hover_to(0, cx); }
                                                                                                }))
                                                                                                .on_click(cx.listener(move |this, _, win, cx| {
                                                                                                    this.begin_rename_project(pid_rename.clone(), name_rename.clone(), win, cx);
                                                                                                }))
                                                                                                .child(IconName::Pencil)
                                                                                                .child("Rename"),
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .id("std-menu-folder")
                                                                                                .w_full()
                                                                                                .h(px(MENU_ITEM_H))
                                                                                                .px_2p5()
                                                                                                .rounded(px(7.))
                                                                                                .flex()
                                                                                                .items_center()
                                                                                                .gap_2()
                                                                                                .text_xs()
                                                                                                .text_color(ObsidianPalette::text_primary())
                                                                                                .cursor_pointer()
                                                                                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                                    if *h { this.glide_hover_to(1, cx); }
                                                                                                }))
                                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                                    this.close_menu(cx);
                                                                                                    if let Some(ref p) = f_path {
                                                                                                        let _ = open::that(p);
                                                                                                    }
                                                                                                }))
                                                                                                .child(IconName::FolderOpen)
                                                                                                .child("Open Folder"),
                                                                                        )
                                                                                        .child(
                                                                                            div()
                                                                                                .id("std-menu-del")
                                                                                                .w_full()
                                                                                                .h(px(MENU_ITEM_H))
                                                                                                .px_2p5()
                                                                                                .rounded(px(7.))
                                                                                                .flex()
                                                                                                .items_center()
                                                                                                .gap_2()
                                                                                                .text_xs()
                                                                                                .text_color(ObsidianPalette::danger_text())
                                                                                                .cursor_pointer()
                                                                                                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                                                                    if *h { this.glide_hover_to(2, cx); }
                                                                                                }))
                                                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                                                    this.close_menu(cx);
                                                                                                    this.pending_delete_id = Some(ask_del.clone());
                                                                                                    cx.notify();
                                                                                                }))
                                                                                                .child(IconName::Trash)
                                                                                                .child("Delete"),
                                                                                        ),
                                                                                ),
                                                                        )
                                                                        .with_animation(
                                                                            ("std-menu-pop", menu_gen),
                                                                            Animation::new(
                                                                                Duration::from_millis(
                                                                                    POPOVER_DURATION_MS,
                                                                                ),
                                                                            )
                                                                            .with_easing(ease_out_expo),
                                                                            |el, delta| {
                                                                                el.mt(px(2.0 + 4.0 * delta))
                                                                                    .opacity(delta)
                                                                            },
                                                                        ),
                                                                )
                                                                .with_priority(70),
                                                            )
                                                        }),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(20.))
                                            .font_bold()
                                            .text_color(ObsidianPalette::text_primary())
                                            .child(proj.display_name().to_string()),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .text_xs()
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child(format!(
                                                "{file_count} Media {}",
                                                if file_count == 1 { "File" } else { "Files" }
                                            ))
                                            .child("•")
                                            .child(format!("{total_size} Total")),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child("Media File List"),
                                    )
                                    .child(
                                        div()
                                            .p(px(3.))
                                            .rounded(px(10.))
                                            .bg(rgba(0xffffff08))
                                            .border_1()
                                            .border_color(ObsidianPalette::border_subtle())
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .children(orient_counts.into_iter().enumerate().map(
                                                |(i, (f, cnt))| {
                                                    let active = self.media_filter == f;
                                                    div()
                                                        .id(("media-orient-tab", i))
                                                        .px_2p5()
                                                        .py_1()
                                                        .rounded(px(7.))
                                                        .bg(if active {
                                                            rgba(0xffffff1a)
                                                        } else {
                                                            rgba(0x00000000)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(if active {
                                                            ObsidianPalette::text_primary()
                                                        } else {
                                                            ObsidianPalette::text_secondary()
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.media_filter = f;
                                                            cx.notify();
                                                        }))
                                                        .child(f.label())
                                                        .child(
                                                            div()
                                                                .text_size(px(10.))
                                                                .text_color(ObsidianPalette::text_muted())
                                                                .child(cnt.to_string()),
                                                        )
                                                },
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(ObsidianPalette::text_muted())
                                    .child(format!("{} files shown", visible_files.len())),
                            ),
                    )
                    .child(if visible_files.is_empty() {
                        div()
                            .py_16()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_2()
                            .text_color(ObsidianPalette::text_muted())
                            .child(IconName::Film)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .child("There are no files matching this filter."),
                            )
                    } else {
                        let chunks: Vec<Vec<(usize, &VaultFileRecord)>> =
                            visible_files.chunks(3).map(|c| c.to_vec()).collect();
                        div().flex().flex_col().gap_5().children(chunks.into_iter().map(
                            |row_items| {
                                let pad = 3usize.saturating_sub(row_items.len());
                                div()
                                    .w_full()
                                    .flex()
                                    .gap_5()
                                    .children(row_items.into_iter().map(|(idx, file)| {
                                        self.render_standard_file_card(idx, proj, file, cx)
                                    }))
                                    .children((0..pad).map(|_| div().flex_1().min_w(px(260.))))
                            },
                        ))
                    }),
            )
    }

    fn render_standard_file_card(
        &self,
        idx: usize,
        proj: &VaultProject,
        file: &VaultFileRecord,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let resolved_path = self.resolve_file_path(proj, file);
        let fid = file.id.clone();
        let is_audio = file.is_audio();
        let is_playing = self.inline_playing_file_id.as_deref() == Some(&fid);
        let preview_img = if is_playing && !is_audio {
            self.inline_frame.clone().or_else(|| {
                resolved_path
                    .as_ref()
                    .and_then(|p| self.thumbnails.get(&p.to_string_lossy().to_string()))
                    .cloned()
            })
        } else {
            resolved_path
                .as_ref()
                .and_then(|p| self.thumbnails.get(&p.to_string_lossy().to_string()))
                .cloned()
        };
        let has_preview = preview_img.is_some();
        let title = file
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&file.filename)
            .to_string();
        let size_text = file
            .size_bytes
            .map(format_bytes)
            .or_else(|| file.size_mb.map(|mb| format!("{mb:.1} MB")))
            .unwrap_or_else(|| "Media".to_string());
        let dur_text = file.duration.filter(|d| *d > 0.0).map(format_duration);
        let play_p = resolved_path.clone();
        let play_fid = fid.clone();
        let open_btn_p = resolved_path.clone();
        let dl_p = resolved_path.clone();
        let dl_name = file.filename.clone();
        let del_confirm = self.pending_delete_file_id.as_deref() == Some(&fid);

        div()
            .flex_1()
            .min_w(px(260.))
            .rounded(px(14.))
            .bg(ObsidianPalette::bg_surface())
            .border_1()
            .border_color(ObsidianPalette::border_subtle())
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(("std-file-thumb", idx))
                    .relative()
                    .w_full()
                    .h(px(176.))
                    .bg(rgb(0x070709))
                    .border_b_1()
                    .border_color(rgba(0xffffff0a))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(ref p) = play_p {
                            if is_audio {
                                let _ = open::that(p);
                            } else {
                                this.toggle_inline_play(play_fid.clone(), p.clone(), cx);
                            }
                        }
                    }))
                    .when_some(preview_img, |el, img_handle| {
                        el.child(
                            img(ImageSource::Render(img_handle))
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        )
                    })
                    .when(!has_preview, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .text_color(if is_audio {
                                    ObsidianPalette::audio_amber()
                                } else {
                                    ObsidianPalette::text_muted()
                                })
                                .child(if is_audio {
                                    IconName::Music
                                } else {
                                    IconName::Film
                                })
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(ObsidianPalette::text_secondary())
                                        .child(if is_audio {
                                            "Audio MP3 (click to play)"
                                        } else {
                                            "Video (click to play)"
                                        }),
                                ),
                        )
                    })
                    .when(!is_audio, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom_2()
                                .left_2()
                                .px_2()
                                .py(px(3.))
                                .rounded_full()
                                .bg(rgba(0x000000aa))
                                .border_1()
                                .border_color(rgba(0xffffff22))
                                .flex()
                                .items_center()
                                .gap_1()
                                .text_size(px(10.))
                                .text_color(ObsidianPalette::text_primary())
                                .child(if is_playing {
                                    IconName::Pause
                                } else {
                                    IconName::Play
                                })
                                .child(if is_playing {
                                    format_duration(self.inline_pts_sec)
                                } else {
                                    "Play".to_string()
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .p_3p5()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(ObsidianPalette::text_primary())
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(ObsidianPalette::text_secondary())
                                    .child(if let Some(d) = dur_text {
                                        format!("{size_text} • {d}")
                                    } else {
                                        size_text
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when(del_confirm, |row| {
                                        let del_id = fid.clone();
                                        row.child(
                                            Button::new(("std-file-del-yes", idx))
                                                .danger()
                                                .xsmall()
                                                .label("Delete")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_vault_item(del_id.clone(), cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id(("std-file-del-no", idx))
                                                .text_xs()
                                                .text_color(ObsidianPalette::text_secondary())
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.pending_delete_file_id = None;
                                                    cx.notify();
                                                }))
                                                .child("Cancel"),
                                        )
                                    })
                                    .when(!del_confirm, |row| {
                                        let ask_del = fid.clone();
                                        row.child(
                                            div()
                                                .id(("std-file-open", idx))
                                                .p_1()
                                                .rounded(px(6.))
                                                .text_color(ObsidianPalette::text_secondary())
                                                .hover(|s| {
                                                    s.bg(rgba(0xffffff12)).text_color(
                                                        ObsidianPalette::text_primary(),
                                                    )
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |_, _, _, _| {
                                                    if let Some(ref p) = open_btn_p {
                                                        let _ = open::that(p);
                                                    }
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(px(13.))
                                                        .child(IconName::ExternalLink),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(("std-file-save", idx))
                                                .p_1()
                                                .rounded(px(6.))
                                                .text_color(ObsidianPalette::text_secondary())
                                                .hover(|s| {
                                                    s.bg(rgba(0xffffff12)).text_color(
                                                        ObsidianPalette::text_primary(),
                                                    )
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(ref p) = dl_p {
                                                        this.save_file_copy(
                                                            p.clone(),
                                                            dl_name.clone(),
                                                            cx,
                                                        );
                                                    }
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(px(13.))
                                                        .child(IconName::Download),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id(("std-file-ask-del", idx))
                                                .p_1()
                                                .rounded(px(6.))
                                                .text_color(ObsidianPalette::text_muted())
                                                .hover(|s| {
                                                    s.bg(ObsidianPalette::danger_surface())
                                                        .text_color(ObsidianPalette::danger_text())
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.pending_delete_file_id =
                                                        Some(ask_del.clone());
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div().text_size(px(13.)).child(IconName::Trash),
                                                ),
                                        )
                                    }),
                            ),
                    ),
            )
    }
}

impl Render for VaultView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Free stale inline playback textures from GPU VRAM every frame
        for stale in self.stale_inline_frames.drain(..) {
            let _ = window.drop_image(stale);
        }

        let rename_modal = self.rename_target.as_ref().map(|_| self.render_rename_modal(cx));

        // If inside a Workspace Detail page, render either AI Clipper Canvas or Standard Detail
        if let Some(ref active_id) = self.active_project_id {
            if let Some(proj) = self
                .projects
                .iter()
                .find(|p| &p.project_id == active_id)
                .cloned()
            {
                let detail = if proj.is_ai_clipper_canvas() {
                    self.render_ai_clipper_detail(&proj, cx).into_any_element()
                } else {
                    self.render_standard_detail(&proj, cx).into_any_element()
                };
                return div()
                    .relative()
                    .size_full()
                    .child(detail)
                    .when_some(rename_modal, |root, modal| root.child(modal))
                    .into_any_element();
            }
        }

        // MAIN WORKSPACE LIST VIEW
        let query = self.search_input.read(cx).value().to_string();
        let filtered: Vec<VaultProject> = self
            .filtered_and_sorted_projects(&query)
            .into_iter()
            .cloned()
            .collect();

        let counts: Vec<(PlatformFilter, usize)> = PlatformFilter::ALL
            .into_iter()
            .map(|f| {
                let c = self.projects.iter().filter(|p| f.matches(p)).count();
                (f, c)
            })
            .collect();

        let mode_opts = self.filter.mode_options();
        let mode_dropdown = if !mode_opts.is_empty() {
            let items: Vec<(&'static str, bool, usize)> = mode_opts
                .iter()
                .enumerate()
                .map(|(i, &m)| (m.label(), m == self.mode_filter, i))
                .collect();
            let opts_copy: Vec<ModeFilter> = mode_opts.to_vec();
            Some(self.render_inline_dropdown(
                "vault-dd-mode",
                "vault-chev-mode",
                IconName::Funnel,
                self.mode_filter.label(),
                VaultMenu::Mode,
                142.0,
                items,
                move |this, idx, cx| {
                    if let Some(&picked) = opts_copy.get(idx) {
                        this.mode_filter = picked;
                        cx.notify();
                    }
                },
                cx,
            ))
        } else {
            None
        };

        let sort_items: Vec<(&'static str, bool, usize)> = SortOrder::ALL
            .iter()
            .enumerate()
            .map(|(i, &s)| (s.label(), s == self.sort_order, i))
            .collect();
        let sort_dropdown = self.render_inline_dropdown(
            "vault-dd-sort",
            "vault-chev-sort",
            IconName::ListFilter,
            self.sort_order.label(),
            VaultMenu::Sort,
            132.0,
            sort_items,
            |this, idx, cx| {
                if let Some(&picked) = SortOrder::ALL.get(idx) {
                    this.sort_order = picked;
                    cx.notify();
                }
            },
            cx,
        );

        let search_has_text = !query.trim().is_empty();

        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("vault-scroll-container")
                    .size_full()
                    .overflow_y_scroll()
                    .px_8()
                    .py_6()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.close_menu(cx)),
                    )
                    .child(
                        div()
                            .max_w(px(1100.))
                            .w_full()
                            .mx_auto()
                            .pb_12()
                            .flex()
                            .flex_col()
                            .gap_6()
                            .child(
                                div()
                                    .text_size(px(28.))
                                    .font_bold()
                                    .text_color(ObsidianPalette::text_primary())
                                    .child("Workspace"),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .border_b_1()
                                    .border_color(ObsidianPalette::border_subtle())
                                    .flex()
                                    .items_end()
                                    .justify_between()
                                    .gap_4()
                                    .child(
                                        div().flex().items_center().gap_6().children(
                                            counts.into_iter().enumerate().map(|(i, (f, count))| {
                                                let active = self.filter == f;
                                                div()
                                                    .id(("vault-tab", i))
                                                    .pb_3()
                                                    .border_b_2()
                                                    .border_color(if active {
                                                        ObsidianPalette::text_primary()
                                                    } else {
                                                        gpui_kit::transparent_black()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.filter = f;
                                                        let opts = f.mode_options();
                                                        if !opts.contains(&this.mode_filter) {
                                                            this.mode_filter = ModeFilter::All;
                                                        }
                                                        this.close_menu(cx);
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_size(px(13.))
                                                            .font_semibold()
                                                            .text_color(if active {
                                                                ObsidianPalette::text_primary()
                                                            } else {
                                                                ObsidianPalette::text_secondary()
                                                            })
                                                            .child(f.label()),
                                                    )
                                                    .when(active && count > 0, |tab| {
                                                        tab.child(
                                                            div()
                                                                .px_1p5()
                                                                .py(px(1.))
                                                                .rounded(px(6.))
                                                                .bg(ObsidianPalette::bg_elevated())
                                                                .text_size(px(11.))
                                                                .font_medium()
                                                                .text_color(
                                                                    ObsidianPalette::text_primary(),
                                                                )
                                                                .child(count.to_string()),
                                                        )
                                                    })
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .pb_2()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .when_some(mode_dropdown, |row, dd| row.child(dd))
                                            .child(sort_dropdown)
                                            .child(
                                                div()
                                                    .w(px(236.))
                                                    .h(px(34.))
                                                    .px_3()
                                                    .rounded(px(11.))
                                                    .bg(rgba(0xffffff0a))
                                                    .border_1()
                                                    .border_color(rgba(0xffffff16))
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .text_size(px(13.))
                                                            .text_color(
                                                                ObsidianPalette::text_muted(),
                                                            )
                                                            .child(IconName::Search),
                                                    )
                                                    .child(
                                                        div().flex_1().min_w_0().child(
                                                            Input::new(&self.search_input)
                                                                .id("vault-search-input")
                                                                .appearance(false),
                                                        ),
                                                    )
                                                    .when(search_has_text, |box_el| {
                                                        box_el.child(
                                                            div()
                                                                .id("vault-search-clear")
                                                                .text_size(px(12.))
                                                                .text_color(
                                                                    ObsidianPalette::text_muted(),
                                                                )
                                                                .hover(|s| {
                                                                    s.text_color(
                                                                        ObsidianPalette::text_primary(),
                                                                    )
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    |this, _, win, cx| {
                                                                        this.search_input.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    "", win, cx,
                                                                                );
                                                                            },
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child(IconName::X),
                                                        )
                                                    }),
                                            ),
                                    ),
                            )
                            .when_some(self.error.clone(), |el, err| {
                                el.child(
                                    div()
                                        .p_3p5()
                                        .rounded(px(12.))
                                        .bg(ObsidianPalette::danger_surface())
                                        .border_1()
                                        .border_color(ObsidianPalette::danger())
                                        .text_xs()
                                        .text_color(ObsidianPalette::danger_text())
                                        .child(err),
                                )
                            })
                            .child(if self.loading && self.projects.is_empty() {
                                div()
                                    .py_16()
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .px_5()
                                            .py_2p5()
                                            .rounded(px(14.))
                                            .bg(ObsidianPalette::bg_surface())
                                            .border_1()
                                            .border_color(ObsidianPalette::border_subtle())
                                            .text_xs()
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child("Loading Workspace..."),
                                    )
                            } else if filtered.is_empty() {
                                let (empty_title, empty_desc) = if !query.trim().is_empty() {
                                    (
                                        "Not found",
                                        format!(
                                            "No projects match the search \"{}\".",
                                            query.trim()
                                        ),
                                    )
                                } else if self.filter != PlatformFilter::All
                                    || self.mode_filter != ModeFilter::All
                                {
                                    (
                                        "Empty Category",
                                        "No projects match this filter yet.".to_string(),
                                    )
                                } else {
                                    (
                                        "Empty Workspace",
                                        "No projects in Workspace yet.".to_string(),
                                    )
                                };
                                div()
                                    .py_16()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_semibold()
                                            .text_color(ObsidianPalette::text_primary())
                                            .child(empty_title),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child(empty_desc),
                                    )
                                    .child(
                                        div()
                                            .id("btn-empty-open-studio")
                                            .mt_3()
                                            .h(px(34.))
                                            .px_4()
                                            .rounded(px(9.))
                                            .bg(ObsidianPalette::white_cta())
                                            .hover(|s| s.bg(ObsidianPalette::text_secondary()))
                                            .flex()
                                            .items_center()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(ObsidianPalette::white_cta_text())
                                            .cursor_pointer()
                                            .on_click(cx.listener(|_, _, _, cx| {
                                                cx.emit(ShellEvent::Navigate(ActiveRoute::Home));
                                            }))
                                            .child("Open Studio"),
                                    )
                            } else {
                                let rows: Vec<Vec<(usize, VaultProject)>> = filtered
                                    .into_iter()
                                    .enumerate()
                                    .collect::<Vec<_>>()
                                    .chunks(3)
                                    .map(|c| c.to_vec())
                                    .collect();

                                div().flex().flex_col().gap_5().children(rows.into_iter().map(
                                    |row_items| {
                                        let pad = 3usize.saturating_sub(row_items.len());
                                        div()
                                            .w_full()
                                            .flex()
                                            .gap_5()
                                            .children(row_items.into_iter().map(|(idx, proj)| {
                                                self.render_project_card(idx, &proj, cx)
                                            }))
                                            .children((0..pad).map(|_| {
                                                div().flex_1().min_w(px(280.))
                                            }))
                                    },
                                ))
                            }),
                    ),
            )
            .when_some(rename_modal, |root, modal| root.child(modal))
            .into_any_element()
    }
}
