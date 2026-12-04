use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::{
    Animation, AnimationExt as _, Context, Entity, EventEmitter, ImageSource, IntoElement,
    MouseButton, ObjectFit, ParentElement, Render, RenderImage, Styled, Subscription, Task,
    Transformation, Window, deferred, div, img, percentage, prelude::*, px, rgb, rgba, svg,
};
use luna_core::{
    JobStatus, Platform, ProcessMode, ProcessRequest, TrimSegment, VideoInfoResponse,
    format_duration,
};
use luna_media::decode_image_bytes_to_bgra_frame;

use crate::assets::{ICON_INSTAGRAM, ICON_TIKTOK, ICON_YOUTUBE, luna_logo_image};
use crate::state::{SharedRuntime, ShellEvent};
use crate::theme::ObsidianPalette;

const MENU_PAD: f32 = 3.0;
const MENU_ITEM_H: f32 = 28.0;
const MENU_ITEM_GAP: f32 = 2.0;
const MENU_STEP: f32 = MENU_ITEM_H + MENU_ITEM_GAP;
const GLIDE_DURATION_MS: u64 = 220;
const POPOVER_DURATION_MS: u64 = 160;
const CHEVRON_DURATION_MS: u64 = 180;

/// Matches CSS `cubic-bezier(0.16, 1, 0.3, 1)` used by original Luna `--morph-ease`.
fn ease_out_expo(t: f32) -> f32 {
    if t >= 1.0 {
        1.0
    } else if t <= 0.0 {
        0.0
    } else {
        1.0 - 2.0_f32.powf(-10.0 * t)
    }
}

/// Matches CSS `cubic-bezier(0.23, 1, 0.32, 1)` used by `.gliding-menu-indicator`.
fn ease_out_quart(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    1.0 - (1.0 - clamped).powi(4)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveMenu {
    None,
    Platform,
    Mode,
    Quality,
    AspectRatio,
    Fps,
    ClipCount,
    Framing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FramingMode {
    CenterCrop,
    FaceTrack,
    Podcast,
    Gaming,
}

impl FramingMode {
    fn all() -> &'static [Self] {
        &[Self::CenterCrop, Self::FaceTrack, Self::Podcast, Self::Gaming]
    }

    fn label(self) -> &'static str {
        match self {
            Self::CenterCrop => "Center Crop",
            Self::FaceTrack => "Face Track",
            Self::Podcast => "Podcast",
            Self::Gaming => "Gaming",
        }
    }

    fn layout_mode(self) -> &'static str {
        match self {
            Self::Podcast => "podcast",
            Self::Gaming => "gaming",
            Self::CenterCrop | Self::FaceTrack => "standard",
        }
    }

    fn use_face_detect(self) -> bool {
        !matches!(self, Self::CenterCrop)
    }

    fn index(self) -> usize {
        match self {
            Self::CenterCrop => 0,
            Self::FaceTrack => 1,
            Self::Podcast => 2,
            Self::Gaming => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UiPlatform {
    YouTube,
    Reels,
    TikTok,
}

impl UiPlatform {
    fn label(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Reels => "Reels",
            Self::TikTok => "TikTok",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Self::YouTube => "Paste a YouTube link",
            Self::Reels => "Paste an Instagram Reels link",
            Self::TikTok => "Paste a TikTok link",
        }
    }

    fn icon_path(self) -> &'static str {
        match self {
            Self::YouTube => ICON_YOUTUBE,
            Self::Reels => ICON_INSTAGRAM,
            Self::TikTok => ICON_TIKTOK,
        }
    }

    fn render_badge(self) -> gpui_kit::Img {
        img(self.icon_path())
            .w(px(14.))
            .h(px(14.))
            .object_fit(ObjectFit::Contain)
    }
}

pub struct HomeView {
    runtime: SharedRuntime,
    url_input: Entity<InputState>,
    trim_start_input: Entity<InputState>,
    trim_end_input: Entity<InputState>,

    platform: UiPlatform,
    mode: ProcessMode,
    quality: &'static str,
    fps: &'static str,
    video_ratio: &'static str,
    ai_aspect_ratio: &'static str,
    num_clips: u32,
    framing: FramingMode,

    open_menu: ActiveMenu,
    prev_open_menu: ActiveMenu,
    menu_anim_gen: u64,
    hover_from_idx: f32,
    hover_to_idx: f32,
    hover_anim_gen: u64,
    hover_started_at: Instant,

    last_probed_url: String,
    probing: bool,
    probe_error: Option<String>,
    video_info: Option<VideoInfoResponse>,
    thumbnail_image: Option<Arc<RenderImage>>,

    submitting: bool,
    active_job: Option<JobStatus>,
    job_error: Option<String>,
    job_started_at: Option<Instant>,
    job_action_mode: ProcessMode,
    job_framing: FramingMode,
    job_ratio: &'static str,
    job_workspace_name: String,
    expanded_step_idx: Option<usize>,

    // Choose Workspace Modal state
    ws_modal_open: bool,
    ws_mode_existing: bool,
    ws_name_input: Entity<InputState>,
    existing_workspaces: Vec<String>,
    selected_existing_ws: Option<String>,

    _probe_debounce_task: Option<Task<()>>,
    _poll_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ShellEvent> for HomeView {}

impl HomeView {
    pub fn new(runtime: SharedRuntime, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url_input = cx.new(|cx| InputState::new(window, cx).placeholder("Paste a YouTube link"));
        let trim_start_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("00:00")
                .default_value("00:00")
        });
        let trim_end_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("00:30")
                .default_value("00:30")
        });
        let ws_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Video title or any name")
                .default_value("Workspace 01")
        });

        let url_sub = cx.subscribe_in(&url_input, window, |this, _, event: &InputEvent, win, cx| {
            match event {
                InputEvent::Change => {
                    this.handle_url_changed(win, cx);
                }
                InputEvent::PressEnter { .. } => {
                    this.open_workspace_modal(win, cx);
                }
                _ => {}
            }
        });

        let ws_sub = cx.subscribe_in(
            &ws_name_input,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && this.ws_modal_open {
                    this.confirm_and_start_job(cx);
                }
            },
        );

        Self {
            runtime,
            url_input,
            trim_start_input,
            trim_end_input,
            platform: UiPlatform::YouTube,
            mode: ProcessMode::YouTubeVideo,
            quality: "1080",
            fps: "auto",
            video_ratio: "original",
            ai_aspect_ratio: "9:16",
            num_clips: 5,
            framing: FramingMode::CenterCrop,
            open_menu: ActiveMenu::None,
            prev_open_menu: ActiveMenu::None,
            menu_anim_gen: 0,
            hover_from_idx: 0.0,
            hover_to_idx: 0.0,
            hover_anim_gen: 0,
            hover_started_at: Instant::now(),
            last_probed_url: String::new(),
            probing: false,
            probe_error: None,
            video_info: None,
            thumbnail_image: None,
            submitting: false,
            active_job: None,
            job_error: None,
            job_started_at: None,
            job_action_mode: ProcessMode::YouTubeVideo,
            job_framing: FramingMode::CenterCrop,
            job_ratio: "original",
            job_workspace_name: String::new(),
            expanded_step_idx: None,
            ws_modal_open: false,
            ws_mode_existing: false,
            ws_name_input,
            existing_workspaces: Vec::new(),
            selected_existing_ws: None,
            _probe_debounce_task: None,
            _poll_task: None,
            _subs: vec![url_sub, ws_sub],
        }
    }

    fn current_visual_hover_idx(&self) -> f32 {
        let elapsed_ms = self.hover_started_at.elapsed().as_secs_f32() * 1000.0;
        let t = (elapsed_ms / GLIDE_DURATION_MS as f32).clamp(0.0, 1.0);
        let eased = ease_out_quart(t);
        self.hover_from_idx + (self.hover_to_idx - self.hover_from_idx) * eased
    }

    fn active_index_for_menu(&self, menu: ActiveMenu) -> usize {
        match menu {
            ActiveMenu::Platform => match self.platform {
                UiPlatform::YouTube => 0,
                UiPlatform::Reels => 1,
                UiPlatform::TikTok => 2,
            },
            ActiveMenu::Mode => self
                .available_modes()
                .iter()
                .position(|&m| m == self.mode)
                .unwrap_or(0),
            ActiveMenu::Quality => match self.quality {
                "720" => 1,
                "480" => 2,
                _ => 0,
            },
            ActiveMenu::AspectRatio => {
                if self.mode == ProcessMode::AiShortClips {
                    match self.ai_aspect_ratio {
                        "16:9" => 1,
                        "1:1" => 2,
                        "3:4" => 3,
                        _ => 0,
                    }
                } else {
                    match self.video_ratio {
                        "16:9" => 1,
                        "9:16" => 2,
                        "1:1" => 3,
                        "3:4" => 4,
                        _ => 0,
                    }
                }
            }
            ActiveMenu::Fps => match self.fps {
                "30" => 1,
                "60" => 2,
                _ => 0,
            },
            ActiveMenu::ClipCount => match self.num_clips {
                3 => 0,
                5 => 1,
                7 => 2,
                10 => 3,
                _ => 1,
            },
            ActiveMenu::Framing => self.framing.index(),
            ActiveMenu::None => 0,
        }
    }

    fn glide_hover_to(&mut self, target_idx: usize, cx: &mut Context<Self>) {
        let target = target_idx as f32;
        if (self.hover_to_idx - target).abs() < 0.01 {
            return;
        }
        self.hover_from_idx = self.current_visual_hover_idx();
        self.hover_to_idx = target;
        self.hover_anim_gen = self.hover_anim_gen.wrapping_add(1);
        self.hover_started_at = Instant::now();
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.open_menu != ActiveMenu::None {
            self.prev_open_menu = self.open_menu;
            self.open_menu = ActiveMenu::None;
            self.menu_anim_gen = self.menu_anim_gen.wrapping_add(1);
            cx.notify();
        }
    }

    fn toggle_menu(&mut self, menu: ActiveMenu, cx: &mut Context<Self>) {
        self.prev_open_menu = self.open_menu;
        if self.open_menu == menu {
            self.open_menu = ActiveMenu::None;
        } else {
            self.open_menu = menu;
            let active_idx = self.active_index_for_menu(menu) as f32;
            self.hover_from_idx = active_idx;
            self.hover_to_idx = active_idx;
            self.hover_started_at = Instant::now();
        }
        self.menu_anim_gen = self.menu_anim_gen.wrapping_add(1);
        cx.notify();
    }

    fn handle_url_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            self._probe_debounce_task = None;
            self.last_probed_url.clear();
            self.video_info = None;
            self.thumbnail_image = None;
            self.probe_error = None;
            self.probing = false;
            cx.notify();
            return;
        }

        match Platform::detect_from_url(&url) {
            Platform::Instagram if self.platform != UiPlatform::Reels => {
                self.select_platform(UiPlatform::Reels, window, cx);
            }
            Platform::TikTok if self.platform != UiPlatform::TikTok => {
                self.select_platform(UiPlatform::TikTok, window, cx);
            }
            Platform::YouTube if self.platform != UiPlatform::YouTube => {
                self.select_platform(UiPlatform::YouTube, window, cx);
            }
            _ => {}
        }

        if (url.starts_with("http://") || url.starts_with("https://"))
            && Platform::detect_from_url(&url) != Platform::Unknown
            && url != self.last_probed_url
        {
            let tokio = self.runtime.tokio.clone();
            let candidate = url.clone();
            let task = cx.spawn(async move |this, cx| {
                let _ = tokio
                    .spawn(async { tokio::time::sleep(Duration::from_millis(450)).await })
                    .await;
                let _ = this.update(cx, |view, cx| {
                    if view.url_input.read(cx).value().trim() == candidate {
                        view.fetch_video_info(cx);
                    }
                });
            });
            self._probe_debounce_task = Some(task);
        }
    }

    fn select_platform(&mut self, plat: UiPlatform, window: &mut Window, cx: &mut Context<Self>) {
        self.platform = plat;
        self.prev_open_menu = self.open_menu;
        self.open_menu = ActiveMenu::None;
        self.menu_anim_gen = self.menu_anim_gen.wrapping_add(1);
        self.mode = match plat {
            UiPlatform::YouTube => ProcessMode::YouTubeVideo,
            UiPlatform::Reels => ProcessMode::InstagramReels,
            UiPlatform::TikTok => ProcessMode::TikTokVideo,
        };
        let ph = plat.placeholder().to_string();
        self.url_input.update(cx, |s, cx| {
            s.set_placeholder(ph, window, cx);
        });
        cx.notify();
    }

    fn available_modes(&self) -> &'static [ProcessMode] {
        match self.platform {
            UiPlatform::YouTube => &[
                ProcessMode::YouTubeVideo,
                ProcessMode::AiShortClips,
                ProcessMode::YouTubeMp3,
                ProcessMode::YouTubeTrimmer,
            ],
            UiPlatform::Reels => &[ProcessMode::InstagramReels],
            UiPlatform::TikTok => &[ProcessMode::TikTokVideo, ProcessMode::TikTokMp3],
        }
    }

    fn quality_label(&self) -> &'static str {
        match self.quality {
            "720" => "720p HD",
            "480" => "480p SD",
            _ => "1080p FHD",
        }
    }

    fn fps_label(&self) -> &'static str {
        match self.fps {
            "30" => "30 FPS",
            "60" => "60 FPS",
            _ => "Auto FPS",
        }
    }

    fn ratio_label(ratio: &str) -> &'static str {
        match ratio {
            "9:16" => "9:16 Vertical",
            "16:9" => "16:9 Wide",
            "1:1" => "1:1 Square",
            "3:4" => "3:4 Portrait",
            _ => "Original",
        }
    }

    fn fetch_video_info(&mut self, cx: &mut Context<Self>) {
        let url = self.url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            return;
        }
        let Some(api) = self.runtime.api() else {
            return;
        };

        self.last_probed_url = url.clone();
        self.probing = true;
        self.probe_error = None;
        self.thumbnail_image = None;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let result = tokio
                .spawn(async move {
                    let info = api.video_info(&url).await?;
                    let thumb = if let Some(ref thumb_url) = info.thumbnail {
                        api.fetch_bytes(thumb_url)
                            .await
                            .ok()
                            .and_then(|bytes| decode_image_bytes_to_bgra_frame(&bytes).ok())
                            .map(|frame| Arc::new(RenderImage::new(vec![frame])))
                    } else {
                        None
                    };
                    Ok::<_, anyhow::Error>((info, thumb))
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.probing = false;
                match result {
                    Ok(Ok((info, thumb))) => {
                        view.video_info = Some(info);
                        view.thumbnail_image = thumb;
                        view.probe_error = None;
                    }
                    Ok(Err(err)) => {
                        view.probe_error = Some(err.to_string());
                    }
                    Err(err) => {
                        view.probe_error = Some(format!("Lookup failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_framing(&mut self, framing: FramingMode, cx: &mut Context<Self>) {
        self.framing = framing;
        if framing != FramingMode::CenterCrop {
            match self.mode {
                ProcessMode::YouTubeVideo => {
                    if matches!(self.video_ratio, "original" | "16:9") {
                        self.video_ratio = "9:16";
                    }
                }
                ProcessMode::AiShortClips => {
                    if self.ai_aspect_ratio == "16:9" {
                        self.ai_aspect_ratio = "9:16";
                    }
                }
                _ => {}
            }
        }
        self.close_menu(cx);
    }

    fn target_pipeline_label(&self) -> String {
        match self.mode {
            ProcessMode::AiShortClips => match self.framing {
                FramingMode::Gaming => format!("AI Shorts {} • Gaming", self.ai_aspect_ratio),
                FramingMode::Podcast => format!("AI Shorts {} • Podcast", self.ai_aspect_ratio),
                FramingMode::FaceTrack => format!("AI Shorts {} • Face Track", self.ai_aspect_ratio),
                FramingMode::CenterCrop => format!("AI Shorts {} Virality", self.ai_aspect_ratio),
            },
            ProcessMode::YouTubeVideo => match self.framing {
                FramingMode::Gaming => {
                    format!("Full Video {}p • {} Gaming", self.quality, self.video_ratio)
                }
                FramingMode::Podcast => {
                    format!("Full Video {}p • {} Podcast", self.quality, self.video_ratio)
                }
                FramingMode::FaceTrack => {
                    format!("Full Video {}p • {} Face Track", self.quality, self.video_ratio)
                }
                FramingMode::CenterCrop => {
                    if self.video_ratio == "original" {
                        format!("Full Video {}p", self.quality)
                    } else {
                        format!("Full Video {}p • {}", self.quality, self.video_ratio)
                    }
                }
            },
            ProcessMode::YouTubeMp3 => "Audio MP3 320kbps".to_string(),
            ProcessMode::YouTubeTrimmer => format!("Video Trimmer ({})", self.video_ratio),
            ProcessMode::InstagramReels => "Instagram Reels HD".to_string(),
            ProcessMode::TikTokVideo => "TikTok Video (No Watermark)".to_string(),
            ProcessMode::TikTokMp3 => "TikTok Audio MP3".to_string(),
        }
    }

    fn requires_new_workspace(&self) -> bool {
        matches!(
            self.mode,
            ProcessMode::AiShortClips | ProcessMode::YouTubeTrimmer
        )
    }

    fn open_workspace_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let url = self.url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.job_error = Some("Paste a YouTube, Instagram, or TikTok link first.".to_string());
            cx.notify();
            return;
        }
        let Some(api) = self.runtime.api() else {
            self.job_error = Some("Local engine is still starting.".to_string());
            cx.notify();
            return;
        };

        let suggested = self
            .video_info
            .as_ref()
            .map(|v| v.title.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "Workspace 01".to_string());

        self.ws_name_input
            .update(cx, |s, cx| s.set_value(suggested.clone(), window, cx));
        self.ws_mode_existing = false;
        self.ws_modal_open = true;
        self.job_error = None;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        let has_video_title = self
            .video_info
            .as_ref()
            .map(|v| !v.title.trim().is_empty())
            .unwrap_or(false);
        let ws_input = self.ws_name_input.clone();
        let win_handle = window.window_handle();

        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { api.list_vault_projects().await })
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(Ok(data)) = res {
                    let names: Vec<String> = data
                        .projects
                        .iter()
                        .filter(|p| !p.virtual_project)
                        .map(|p| p.display_name().to_string())
                        .collect();
                    if view.selected_existing_ws.is_none() {
                        view.selected_existing_ws = names.first().cloned();
                    }
                    view.existing_workspaces = names;
                    if !has_video_title && data.next_workspace_index > 0 {
                        let fallback = format!("Workspace {:02}", data.next_workspace_index);
                        let _ = cx.update_window(win_handle, |_, win, cx| {
                            ws_input.update(cx, |s, cx| s.set_value(fallback, win, cx));
                        });
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn confirm_and_start_job(&mut self, cx: &mut Context<Self>) {
        let ws_mode = if self.ws_mode_existing && !self.requires_new_workspace() {
            "existing"
        } else {
            "new"
        };
        let ws_name = if ws_mode == "existing" {
            self.selected_existing_ws
                .clone()
                .unwrap_or_else(|| "Workspace 01".to_string())
        } else {
            let typed = self.ws_name_input.read(cx).value().trim().to_string();
            if typed.is_empty() {
                "Workspace 01".to_string()
            } else {
                typed
            }
        };

        self.ws_modal_open = false;
        self.start_job_with_workspace(ws_name, ws_mode.to_string(), cx);
    }

    fn start_job_with_workspace(
        &mut self,
        workspace_name: String,
        workspace_mode: String,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        let url = self.url_input.read(cx).value().trim().to_string();
        if url.is_empty() {
            self.job_error = Some("Paste a YouTube, Instagram, or TikTok link first.".to_string());
            cx.notify();
            return;
        }

        let Some(api) = self.runtime.api() else {
            self.job_error = Some("Local engine is still starting.".to_string());
            cx.notify();
            return;
        };

        let start_time = self.trim_start_input.read(cx).value().trim().to_string();
        let end_time = self.trim_end_input.read(cx).value().trim().to_string();

        let segments = if self.mode == ProcessMode::YouTubeTrimmer {
            Some(vec![TrimSegment {
                start_time: if start_time.is_empty() { "00:00".to_string() } else { start_time.clone() },
                end_time: if end_time.is_empty() { "00:30".to_string() } else { end_time.clone() },
            }])
        } else {
            None
        };

        let supports_framing = matches!(
            self.mode,
            ProcessMode::AiShortClips | ProcessMode::YouTubeVideo
        );
        let active_framing = if supports_framing {
            self.framing
        } else {
            FramingMode::CenterCrop
        };
        let raw_ratio = if self.mode == ProcessMode::AiShortClips {
            self.ai_aspect_ratio
        } else {
            self.video_ratio
        };
        let aspect_ratio = if matches!(active_framing, FramingMode::Gaming | FramingMode::Podcast)
            && matches!(raw_ratio, "original" | "16:9")
        {
            "9:16"
        } else {
            raw_ratio
        };
        let use_face_detect = active_framing.use_face_detect()
            && !matches!(aspect_ratio, "original" | "16:9");
        let layout_mode = if supports_framing && active_framing.layout_mode() != "standard" {
            Some(active_framing.layout_mode().to_string())
        } else {
            None
        };

        let req = ProcessRequest {
            url,
            action: self.mode.action_id().to_string(),
            num_clips: self.num_clips,
            aspect_ratio: aspect_ratio.to_string(),
            use_face_detect,
            layout_mode,
            quality: self.quality.to_string(),
            fps: self.fps.to_string(),
            clip_language: None,
            start_time: if start_time.is_empty() { "00:00".to_string() } else { start_time },
            end_time: if end_time.is_empty() { "00:30".to_string() } else { end_time },
            segments,
            workspace_name: Some(workspace_name.clone()),
            workspace_mode: Some(workspace_mode),
        };

        self.submitting = true;
        self.job_error = None;
        self.job_action_mode = self.mode;
        self.job_framing = active_framing;
        self.job_ratio = aspect_ratio;
        self.job_workspace_name = workspace_name;
        self.job_started_at = Some(Instant::now());
        self.expanded_step_idx = None;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let start_res = tokio.spawn(async move { api.start_process(&req).await }).await;
            let _ = this.update(cx, |view, cx| {
                view.submitting = false;
                match start_res {
                    Ok(Ok(started)) => {
                        view.active_job = Some(JobStatus {
                            id: started.job_id.clone(),
                            status: started.status,
                            stage: Some("queued".to_string()),
                            progress: 2.0,
                            ..Default::default()
                        });
                        view.begin_polling(started.job_id, cx);
                    }
                    Ok(Err(err)) => {
                        view.job_error = Some(err.to_string());
                    }
                    Err(err) => {
                        view.job_error = Some(format!("Failed to start job: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn begin_polling(&mut self, job_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let tokio = self.runtime.tokio.clone();

        let task = cx.spawn(async move |this, cx| {
            loop {
                let poll_api = api.clone();
                let poll_id = job_id.clone();
                let status_res = tokio
                    .spawn(async move { poll_api.job_status(&poll_id).await })
                    .await;

                let mut should_stop = false;
                let updated = this.update(cx, |view, cx| {
                    match status_res {
                        Ok(Ok(status)) => {
                            should_stop = status.is_finished();
                            if status.status == "completed" {
                                cx.emit(ShellEvent::Toast {
                                    message: "Saved to Workspace.".to_string(),
                                    is_error: false,
                                });
                            }
                            view.active_job = Some(status);
                        }
                        Ok(Err(err)) => {
                            view.job_error = Some(format!("Status check failed: {err}"));
                            should_stop = true;
                        }
                        Err(_) => {
                            should_stop = true;
                        }
                    }
                    cx.notify();
                });

                if updated.is_err() || should_stop {
                    break;
                }

                let _ = tokio
                    .spawn(async { tokio::time::sleep(Duration::from_millis(850)).await })
                    .await;
            }
        });

        self._poll_task = Some(task);
    }

    fn cancel_active_job(&mut self, cx: &mut Context<Self>) {
        let Some(job_id) = self.active_job.as_ref().map(|j| j.id.clone()) else {
            return;
        };
        let Some(api) = self.runtime.api() else {
            return;
        };
        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let _ = tokio.spawn(async move { api.cancel_job(&job_id).await }).await;
            let _ = this.update(cx, |view, cx| {
                if let Some(job) = view.active_job.as_mut() {
                    job.status = "cancelled".to_string();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn retry_active_job(&mut self, cx: &mut Context<Self>) {
        let Some(job_id) = self.active_job.as_ref().map(|j| j.id.clone()) else {
            return;
        };
        let Some(api) = self.runtime.api() else {
            return;
        };
        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio.spawn(async move { api.retry_job(&job_id).await }).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(started)) => {
                        view.job_error = None;
                        view.begin_polling(started.job_id, cx);
                    }
                    Ok(Err(err)) => {
                        view.job_error = Some(err.to_string());
                    }
                    Err(err) => {
                        view.job_error = Some(format!("Retry failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Animated 180-degree chevron matching `.pill-control svg` morph rotation.
    fn render_animated_chevron(&self, id: &'static str, menu: ActiveMenu) -> gpui_kit::AnyElement {
        let is_open = self.open_menu == menu;
        let was_open = self.prev_open_menu == menu;
        let anim_gen = self.menu_anim_gen;

        let base_svg = svg()
            .path(IconName::ChevronDown.path())
            .size(px(11.))
            .text_color(ObsidianPalette::text_secondary());

        if is_open {
            base_svg
                .with_animation(
                    (id, anim_gen),
                    Animation::new(Duration::from_millis(CHEVRON_DURATION_MS))
                        .with_easing(ease_out_expo),
                    |el, delta| el.with_transformation(Transformation::rotate(percentage(0.5 * delta))),
                )
                .into_any_element()
        } else if was_open {
            base_svg
                .with_animation(
                    (id, anim_gen),
                    Animation::new(Duration::from_millis(CHEVRON_DURATION_MS))
                        .with_easing(ease_out_expo),
                    |el, delta| {
                        el.with_transformation(Transformation::rotate(percentage(
                            0.5 * (1.0 - delta),
                        )))
                    },
                )
                .into_any_element()
        } else {
            base_svg.into_any_element()
        }
    }

    /// Single smooth gliding highlight pill (`.gliding-menu-indicator`) behind menu rows.
    fn render_gliding_indicator(&self) -> gpui_kit::AnyElement {
        let from_idx = self.hover_from_idx;
        let to_idx = self.hover_to_idx;
        let anim_gen = self.hover_anim_gen;

        div()
            .absolute()
            .left(px(MENU_PAD))
            .right(px(MENU_PAD))
            .h(px(MENU_ITEM_H))
            .rounded(px(6.))
            .bg(rgba(0xffffff16))
            .with_animation(
                ("gliding-pill", anim_gen),
                Animation::new(Duration::from_millis(GLIDE_DURATION_MS))
                    .with_easing(ease_out_quart),
                move |el, delta| {
                    let y = MENU_PAD + (from_idx + (to_idx - from_idx) * delta) * MENU_STEP;
                    el.top(px(y))
                },
            )
            .into_any_element()
    }

    /// Renders a uniform 30px glass pill trigger with an animated vertical floating
    /// popover + 120 FPS gliding hover indicator + 180-degree rotating chevron.
    fn render_dropdown_pill(
        &self,
        id: &'static str,
        chevron_id: &'static str,
        label: String,
        menu: ActiveMenu,
        popover_width: f32,
        items: Vec<gpui_kit::AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let is_open = self.open_menu == menu;
        let menu_gen = self.menu_anim_gen;

        div()
            .relative()
            .child(
                div()
                    .id(id)
                    .h(px(30.))
                    .px_3()
                    .rounded_full()
                    .bg(if is_open {
                        ObsidianPalette::bg_elevated()
                    } else {
                        ObsidianPalette::bg_surface()
                    })
                    .border_1()
                    .border_color(if is_open {
                        ObsidianPalette::border_strong()
                    } else {
                        ObsidianPalette::border_subtle()
                    })
                    .hover(|s| {
                        s.bg(ObsidianPalette::bg_elevated())
                            .border_color(ObsidianPalette::border_strong())
                    })
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_xs()
                    .font_medium()
                    .text_color(ObsidianPalette::text_primary())
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(menu, cx)))
                    .child(label)
                    .child(self.render_animated_chevron(chevron_id, menu)),
            )
            .when(is_open, |wrap| {
                let indicator = self.render_gliding_indicator();
                wrap.child(
                    deferred(
                        div()
                            .absolute()
                            .left_0()
                            .top_full()
                            .w(px(popover_width))
                            .p(px(MENU_PAD))
                            .rounded(px(10.))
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
                                    .gap(px(MENU_ITEM_GAP))
                                    .child(indicator)
                                    .children(items),
                            )
                            .with_animation(
                                ("popover-drop", menu_gen),
                                Animation::new(Duration::from_millis(POPOVER_DURATION_MS))
                                    .with_easing(ease_out_expo),
                                |el, delta| {
                                    // Slides cleanly from +1px down to +6px while fading 0 -> 1
                                    el.mt(px(1.0 + 5.0 * delta)).opacity(delta)
                                },
                            ),
                    )
                    .with_priority(50),
                )
            })
    }

    /// Transparent menu row so the single gliding highlight pill smoothly slides underneath.
    fn menu_row(
        id: (&'static str, usize),
        row_idx: usize,
        label: String,
        active: bool,
        on_pick: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        div()
            .id(id)
            .w_full()
            .h(px(MENU_ITEM_H))
            .px_2p5()
            .rounded(px(6.))
            .flex()
            .items_center()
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
            .on_click(cx.listener(move |this, _, window, cx| on_pick(this, window, cx)))
            .child(label)
            .into_any_element()
    }

    fn render_workspace_modal(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let locked_existing = self.requires_new_workspace();
        let pipeline_label = self.target_pipeline_label();
        let existing_list = self.existing_workspaces.clone();
        let selected_existing = self.selected_existing_ws.clone();

        div()
            .id("choose-ws-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x000000cc))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(440.))
                    .p_6()
                    .rounded(px(18.))
                    .bg(rgb(0x171717))
                    .border_1()
                    .border_color(rgba(0xffffff14))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_4()
                    // Header: Choose Workspace | [x]
                    .child(
                        div()
                            .pb_3p5()
                            .border_b_1()
                            .border_color(rgba(0xffffff10))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(ObsidianPalette::text_primary())
                                    .child("Choose Workspace"),
                            )
                            .child(
                                div()
                                    .id("btn-ws-modal-close")
                                    .w(px(28.))
                                    .h(px(28.))
                                    .rounded(px(8.))
                                    .bg(rgba(0xffffff0a))
                                    .border_1()
                                    .border_color(rgba(0xffffff14))
                                    .hover(|s| {
                                        s.bg(rgba(0xffffff14))
                                            .text_color(ObsidianPalette::text_primary())
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ws_modal_open = false;
                                        cx.notify();
                                    }))
                                    .child(IconName::X),
                            ),
                    )
                    // Segmented Switcher: Create New | Use Existing
                    .child(
                        div()
                            .p_1()
                            .rounded(px(12.))
                            .bg(rgb(0x202020))
                            .border_1()
                            .border_color(rgba(0xffffff0f))
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id("ws-mode-new")
                                    .flex_1()
                                    .py_1p5()
                                    .px_3()
                                    .rounded(px(8.))
                                    .bg(if !self.ws_mode_existing || locked_existing {
                                        rgba(0xffffff16)
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(if !self.ws_mode_existing || locked_existing {
                                        ObsidianPalette::text_primary()
                                    } else {
                                        ObsidianPalette::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ws_mode_existing = false;
                                        cx.notify();
                                    }))
                                    .child(div().text_size(px(13.)).child(IconName::CirclePlus))
                                    .child("Create New"),
                            )
                            .child(
                                div()
                                    .id("ws-mode-existing")
                                    .flex_1()
                                    .py_1p5()
                                    .px_3()
                                    .rounded(px(8.))
                                    .bg(if self.ws_mode_existing && !locked_existing {
                                        rgba(0xffffff16)
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(if locked_existing {
                                        ObsidianPalette::text_muted()
                                    } else if self.ws_mode_existing {
                                        ObsidianPalette::text_primary()
                                    } else {
                                        ObsidianPalette::text_secondary()
                                    })
                                    .when(!locked_existing, |el| {
                                        el.cursor_pointer().on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.ws_mode_existing = true;
                                                cx.notify();
                                            },
                                        ))
                                    })
                                    .child(div().text_size(px(12.)).child(if locked_existing {
                                        IconName::Lock
                                    } else {
                                        IconName::Folder
                                    }))
                                    .child("Use Existing"),
                            ),
                    )
                    // Create New OR Existing Workspace Picker
                    .when(!self.ws_mode_existing || locked_existing, |body| {
                        body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .child("New Workspace Name"),
                                )
                                .child(
                                    div()
                                        .h(px(40.))
                                        .px_3()
                                        .rounded(px(12.))
                                        .bg(rgb(0x202020))
                                        .border_1()
                                        .border_color(rgba(0xffffff16))
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(
                                            div()
                                                .text_size(px(15.))
                                                .text_color(ObsidianPalette::text_primary())
                                                .child(IconName::FolderPlus),
                                        )
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                Input::new(&self.ws_name_input)
                                                    .id("ws-modal-name-input")
                                                    .appearance(false),
                                            ),
                                        ),
                                )
                                .when(locked_existing, |col| {
                                    col.child(
                                        div()
                                            .text_size(px(11.))
                                            .line_height(px(16.))
                                            .text_color(ObsidianPalette::text_muted())
                                            .child("AI Clipper always creates a new workspace folder so transcripts and clips stay isolated."),
                                    )
                                }),
                        )
                    })
                    .when(self.ws_mode_existing && !locked_existing, |body| {
                        body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .child("Select Existing Workspace"),
                                )
                                .child(if existing_list.is_empty() {
                                    div()
                                        .p_3()
                                        .rounded(px(10.))
                                        .bg(rgb(0x202020))
                                        .text_xs()
                                        .text_color(ObsidianPalette::text_muted())
                                        .child("No existing workspaces yet. Switch to Create New.")
                                        .into_any_element()
                                } else {
                                    div()
                                        .id("ws-existing-list")
                                        .max_h(px(136.))
                                        .overflow_y_scroll()
                                        .p_1()
                                        .rounded(px(12.))
                                        .bg(rgb(0x202020))
                                        .border_1()
                                        .border_color(rgba(0xffffff12))
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .children(existing_list.into_iter().enumerate().map(
                                            |(i, ws)| {
                                                let active = selected_existing.as_deref()
                                                    == Some(ws.as_str());
                                                let ws_pick = ws.clone();
                                                div()
                                                    .id(("ws-exist-opt", i))
                                                    .px_3()
                                                    .py_2()
                                                    .rounded(px(8.))
                                                    .bg(if active {
                                                        rgba(0xffffff16)
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .hover(|s| s.bg(rgba(0xffffff0f)))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .text_xs()
                                                    .text_color(if active {
                                                        ObsidianPalette::text_primary()
                                                    } else {
                                                        ObsidianPalette::text_secondary()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.selected_existing_ws =
                                                            Some(ws_pick.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(ws)
                                                    .when(active, |r| {
                                                        r.child(
                                                            div()
                                                                .text_color(
                                                                    ObsidianPalette::accent_text(),
                                                                )
                                                                .child(IconName::Check),
                                                        )
                                                    })
                                            },
                                        ))
                                        .into_any_element()
                                }),
                        )
                    })
                    // Target Pipeline pill
                    .child(
                        div()
                            .px_3p5()
                            .py_2p5()
                            .rounded(px(12.))
                            .bg(rgb(0x1d1d1f))
                            .border_1()
                            .border_color(rgba(0xffffff0d))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .child("Target Pipeline"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(ObsidianPalette::text_primary())
                                    .child(pipeline_label),
                            ),
                    )
                    // Legal/Rights note
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(ObsidianPalette::text_muted())
                            .child("Only process videos you have the rights to use. AI Clip sends the audio or transcript to the providers chosen in Settings."),
                    )
                    // Footer buttons: Cancel | Start
                    .child(
                        div()
                            .pt_1()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2p5()
                            .child(
                                div()
                                    .id("btn-ws-modal-cancel")
                                    .h(px(34.))
                                    .px_4()
                                    .rounded_full()
                                    .bg(rgb(0x262628))
                                    .hover(|s| s.bg(rgb(0x323236)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(ObsidianPalette::text_primary())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ws_modal_open = false;
                                        cx.notify();
                                    }))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id("btn-ws-modal-start")
                                    .h(px(34.))
                                    .px_5()
                                    .rounded_full()
                                    .bg(rgb(0xffffff))
                                    .hover(|s| s.bg(rgb(0xe5e5e5)))
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(rgb(0x0a0a0a))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_and_start_job(cx);
                                    }))
                                    .child("Start"),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_job_panel(&self, job: &JobStatus, cx: &mut Context<Self>) -> impl IntoElement {
        let is_running = !job.is_finished();
        let is_completed = job.status == "completed";
        let is_failed = job.status == "failed";
        let is_cancelled = job.status == "cancelled";
        let stage = job.stage.as_deref().unwrap_or(&job.status);
        let is_ai = self.job_action_mode == ProcessMode::AiShortClips;
        let qual_tag = match self.quality {
            "720" => "720p HD",
            "480" => "480p SD",
            _ => "1080p FHD",
        };
        let elapsed_secs = self
            .job_started_at
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        let elapsed_label = format_duration(elapsed_secs);

        // Exact dynamic headline & subtitle matching app.js lines 3220-3270
        let (headline, subtitle): (&str, String) = if is_completed {
            (
                if is_ai {
                    "Clip generation complete"
                } else {
                    "Download complete"
                },
                if is_ai {
                    "Clips are ready to post".to_string()
                } else {
                    "Saved to Workspace".to_string()
                },
            )
        } else if is_failed {
            (
                "Processing failed",
                job.error
                    .clone()
                    .unwrap_or_else(|| "An error occurred during processing".to_string()),
            )
        } else if is_cancelled {
            ("Process cancelled", "Job was stopped by user".to_string())
        } else if is_ai {
            match stage {
                "checking_transcript" => (
                    "Checking transcript",
                    "Checking for auto-captions or official subtitles".to_string(),
                ),
                "transcript_found" => (
                    "Official transcript found",
                    "Built-in transcript extracted".to_string(),
                ),
                "transcribing" | "transcribing_groq" | "transcribing_local"
                | "extracting_audio" | "uploading" => (
                    "Audio transcription",
                    "Processing audio with AI speech-to-text".to_string(),
                ),
                "detecting_highlights" | "ranking_highlights" => (
                    "Viral Potential & Hook Analysis",
                    "Finding the strongest moments".to_string(),
                ),
                "clipping" | "rendering" => (
                    if self.ai_aspect_ratio == "16:9" {
                        "Render Clips"
                    } else {
                        "Render Vertical Clips"
                    },
                    format!("Encoding {} clips", self.ai_aspect_ratio),
                ),
                "saving" => (
                    "Saving to Workspace",
                    "Adding clips to the selected workspace".to_string(),
                ),
                _ => (
                    "Downloading source video",
                    format!("Downloading the {}p video stream", self.quality),
                ),
            }
        } else {
            match stage {
                "rendering" => (
                    "Rendering video",
                    match self.job_framing {
                        FramingMode::Gaming => {
                            format!("Applying {} Gaming (facecam + gameplay)", self.job_ratio)
                        }
                        FramingMode::Podcast => {
                            format!("Applying {} Podcast framing", self.job_ratio)
                        }
                        FramingMode::FaceTrack => {
                            format!("Applying {} Face Track framing", self.job_ratio)
                        }
                        FramingMode::CenterCrop => {
                            format!("Converting video to {}", self.job_ratio)
                        }
                    },
                ),
                "saving" | "merging" | "processing" => (
                    "Saving to Workspace",
                    "Finalizing media file in Workspace".to_string(),
                ),
                _ => (
                    "Downloading media",
                    format!("Downloading the {} stream", qual_tag),
                ),
            }
        };

        // Build step definitions & per-step state ("done" | "running" | "pending")
        struct StepDef {
            title: &'static str,
            meta: String,
            detail_a: (&'static str, &'static str),
            detail_b: (&'static str, &'static str),
            state: &'static str,
        }

        let steps: Vec<StepDef> = if is_ai {
            let states: [&str; 5] = if is_completed {
                ["done", "done", "done", "done", "done"]
            } else {
                match stage {
                    "checking_transcript" => ["done", "running", "pending", "pending", "pending"],
                    "transcript_found" => ["done", "done", "done", "pending", "pending"],
                    "transcribing" | "transcribing_groq" | "transcribing_local"
                    | "extracting_audio" | "uploading" => {
                        ["done", "done", "running", "pending", "pending"]
                    }
                    "detecting_highlights" | "ranking_highlights" => {
                        ["done", "done", "done", "running", "pending"]
                    }
                    "clipping" | "rendering" | "saving" => {
                        ["done", "done", "done", "done", "running"]
                    }
                    _ => ["running", "pending", "pending", "pending", "pending"],
                }
            };
            vec![
                StepDef {
                    title: "Ingest Video",
                    meta: qual_tag.to_string(),
                    detail_a: ("Video and audio streams", "Chosen quality"),
                    detail_b: ("Demux audio and video streams", "Direct Stream"),
                    state: states[0],
                },
                StepDef {
                    title: "Checking transcript",
                    meta: "YouTube API".to_string(),
                    detail_a: ("Searching for auto-captions and subtitles", "Auto API"),
                    detail_b: ("Reading subtitle timestamps", "Per segment"),
                    state: states[1],
                },
                StepDef {
                    title: "Audio transcription",
                    meta: "Cloud API".to_string(),
                    detail_a: ("Speech-to-text fallback", "When no subtitles"),
                    detail_b: ("Groq, Gemini, ElevenLabs or Whisper", "Many languages"),
                    state: states[2],
                },
                StepDef {
                    title: "Viral Potential & Hook Analysis",
                    meta: "Hook Scoring".to_string(),
                    detail_a: ("Viral potential and retention score", "Top Hooks"),
                    detail_b: ("Framing and hook detection", "AI Ranking"),
                    state: states[3],
                },
                StepDef {
                    title: if self.job_ratio == "16:9" {
                        "Render Clips"
                    } else {
                        "Render Vertical Clips"
                    },
                    meta: match self.job_framing {
                        FramingMode::Gaming => "Gaming • H.264".to_string(),
                        FramingMode::Podcast => "Podcast • H.264".to_string(),
                        FramingMode::FaceTrack => "Face Track • H.264".to_string(),
                        FramingMode::CenterCrop => "H.264".to_string(),
                    },
                    detail_a: ("Hardware encoder when available", "AMF, MF or x264"),
                    detail_b: ("Multi-clip MP4 encoding", "H.264 MP4"),
                    state: states[4],
                },
            ]
        } else {
            let is_audio = matches!(
                self.job_action_mode,
                ProcessMode::YouTubeMp3 | ProcessMode::TikTokMp3
            );
            let has_render_step = !is_audio
                && self.job_action_mode == ProcessMode::YouTubeVideo
                && (self.job_framing != FramingMode::CenterCrop || self.job_ratio != "original");

            if has_render_step {
                let states: [&str; 3] = if is_completed {
                    ["done", "done", "done"]
                } else if matches!(stage, "saving") {
                    ["done", "done", "running"]
                } else if matches!(stage, "rendering" | "processing" | "merging") {
                    ["done", "running", "pending"]
                } else {
                    ["running", "pending", "pending"]
                };
                let render_meta = match self.job_framing {
                    FramingMode::Gaming => format!("{} Gaming", self.job_ratio),
                    FramingMode::Podcast => format!("{} Podcast", self.job_ratio),
                    FramingMode::FaceTrack => format!("{} Face Track", self.job_ratio),
                    FramingMode::CenterCrop => self.job_ratio.to_string(),
                };
                vec![
                    StepDef {
                        title: "Downloading Video",
                        meta: qual_tag.to_string(),
                        detail_a: ("High-speed media stream", "Direct Stream"),
                        detail_b: ("Fetching source video and audio", "yt-dlp"),
                        state: states[0],
                    },
                    StepDef {
                        title: "Reframing & Rendering",
                        meta: render_meta,
                        detail_a: ("Facecam / speaker framing layout", "OpenCV + FFmpeg"),
                        detail_b: ("Hardware accelerated H.264 encode", "H.264 MP4"),
                        state: states[1],
                    },
                    StepDef {
                        title: "Saving to Workspace",
                        meta: "Workspace".to_string(),
                        detail_a: ("Writing metadata and file index", "Local Vault"),
                        detail_b: ("Ready to open in Workspace or Studio", "Instant"),
                        state: states[2],
                    },
                ]
            } else {
                let states: [&str; 2] = if is_completed {
                    ["done", "done"]
                } else if matches!(stage, "saving" | "merging" | "processing" | "rendering") {
                    ["done", "running"]
                } else {
                    ["running", "pending"]
                };
                vec![
                    StepDef {
                        title: if is_audio {
                            "Downloading Audio"
                        } else {
                            "Downloading Video"
                        },
                        meta: if is_audio {
                            "320 kbps MP3".to_string()
                        } else {
                            qual_tag.to_string()
                        },
                        detail_a: ("High-speed media stream", "Direct Stream"),
                        detail_b: ("Lossless merge into output container", "FFmpeg"),
                        state: states[0],
                    },
                    StepDef {
                        title: "Saving to Workspace",
                        meta: "Workspace".to_string(),
                        detail_a: ("Writing metadata and file index", "Local Vault"),
                        detail_b: ("Ready to open in Workspace or Studio", "Instant"),
                        state: states[1],
                    },
                ]
            }
        };

        let live_msg = job
            .stage_detail
            .as_deref()
            .or(job.message.as_deref())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Connecting to stream...")
            .to_string();
        let pct_int = job.progress.clamp(0.0, 100.0).round() as i32;
        let ws_label = job
            .workspace_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                if self.job_workspace_name.is_empty() {
                    "Workspace".to_string()
                } else {
                    self.job_workspace_name.clone()
                }
            });
        let job_badge = format!("JOB-{}", &job.id.chars().take(8).collect::<String>());
        let pid_opt = job.project_id.clone();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            // Top Stage Header: Headline + Subtitle | JOB-xxxxxxxx + [⊗ Cancel]
            .child(
                div()
                    .px_1()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_base()
                                    .font_semibold()
                                    .text_color(if is_failed {
                                        ObsidianPalette::danger_text()
                                    } else {
                                        ObsidianPalette::text_primary()
                                    })
                                    .child(headline),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(ObsidianPalette::text_muted())
                                    .child(job_badge),
                            )
                            .when(is_running, |row| {
                                row.child(
                                    div()
                                        .id("btn-cancel-job")
                                        .px_2p5()
                                        .py_1()
                                        .rounded(px(8.))
                                        .bg(rgba(0xef44441a))
                                        .hover(|s| s.bg(rgba(0xef444430)))
                                        .border_1()
                                        .border_color(rgba(0xef444438))
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(rgb(0xf87171))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_active_job(cx);
                                        }))
                                        .child(div().text_size(px(13.)).child(IconName::CircleX))
                                        .child("Cancel"),
                                )
                            })
                            .when(is_failed && job.retryable, |row| {
                                row.child(
                                    Button::new("btn-retry-job")
                                        .small()
                                        .label("Retry")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.retry_active_job(cx);
                                        })),
                                )
                            }),
                    ),
            )
            // Stacked Pipeline Stepper Cards (exact match to original screenshot)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(steps.into_iter().enumerate().map(|(idx, step)| {
                        let is_step_running = step.state == "running" && is_running;
                        let is_step_done = step.state == "done";
                        let user_expanded = self.expanded_step_idx == Some(idx);
                        let show_body = is_step_running || user_expanded;
                        let msg_for_row = live_msg.clone();
                        let elapsed_for_row = elapsed_label.clone();

                        div()
                            .rounded(px(14.))
                            .bg(if is_step_running {
                                rgb(0x131316)
                            } else {
                                rgb(0x0f0f12)
                            })
                            .border_1()
                            .border_color(if is_step_running {
                                rgba(0xffffff1a)
                            } else {
                                rgba(0xffffff0c)
                            })
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            // Step Header Row
                            .child(
                                div()
                                    .id(("pipe-step-row", idx))
                                    .px_4()
                                    .py_3()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.expanded_step_idx =
                                            if this.expanded_step_idx == Some(idx) {
                                                None
                                            } else {
                                                Some(idx)
                                            };
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            // Numbered circle / white active ring / emerald check
                                            .child(
                                                div()
                                                    .w(px(24.))
                                                    .h(px(24.))
                                                    .rounded_full()
                                                    .bg(if is_step_done {
                                                        rgba(0x10b98124)
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .border_1()
                                                    .border_color(if is_step_done {
                                                        rgba(0x34d399aa)
                                                    } else if is_step_running {
                                                        rgba(0xffffffe0)
                                                    } else {
                                                        rgba(0xffffff22)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(11.))
                                                    .font_semibold()
                                                    .text_color(if is_step_done {
                                                        ObsidianPalette::accent_text()
                                                    } else if is_step_running {
                                                        ObsidianPalette::text_primary()
                                                    } else {
                                                        ObsidianPalette::text_muted()
                                                    })
                                                    .child(if is_step_done {
                                                        IconName::Check.into_any_element()
                                                    } else {
                                                        format!("{}", idx + 1).into_any_element()
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_medium()
                                                    .text_color(if is_step_running || is_step_done {
                                                        ObsidianPalette::text_primary()
                                                    } else {
                                                        ObsidianPalette::text_secondary()
                                                    })
                                                    .child(step.title),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2p5()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(if is_step_running {
                                                        ObsidianPalette::text_secondary()
                                                    } else {
                                                        ObsidianPalette::text_muted()
                                                    })
                                                    .child(step.meta),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .text_color(ObsidianPalette::text_muted())
                                                    .child(IconName::ChevronDown),
                                            ),
                                    ),
                            )
                            // Active step progress bar + live status + elapsed clock
                            .when(is_step_running, |card| {
                                card.child(
                                    div()
                                        .px_4()
                                        .pb_3p5()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_semibold()
                                                        .text_color(ObsidianPalette::accent_text())
                                                        .child(format!("{pct_int}%")),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .child(
                                                            div()
                                                                .text_size(px(11.5))
                                                                .text_color(
                                                                    ObsidianPalette::text_secondary(),
                                                                )
                                                                .child(msg_for_row),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_1()
                                                                .text_size(px(11.5))
                                                                .text_color(
                                                                    ObsidianPalette::text_secondary(),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.))
                                                                        .text_color(
                                                                            ObsidianPalette::accent_text(),
                                                                        )
                                                                        .child(IconName::Clock),
                                                                )
                                                                .child(elapsed_for_row),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            Progress::new(("step-progress", idx))
                                                .value(job.progress.clamp(0.0, 100.0) as f32)
                                                .color(ObsidianPalette::accent_text()),
                                        ),
                                )
                            })
                            // Optional detail sub-rows when user expands any step
                            .when(show_body && !is_step_running, |card| {
                                card.child(
                                    div()
                                        .px_4()
                                        .pb_3()
                                        .pt_1()
                                        .border_t_1()
                                        .border_color(rgba(0xffffff08))
                                        .flex()
                                        .flex_col()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex()
                                                .justify_between()
                                                .text_size(px(11.))
                                                .child(
                                                    div()
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .child(step.detail_a.0),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(ObsidianPalette::text_muted())
                                                        .child(step.detail_a.1),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .justify_between()
                                                .text_size(px(11.))
                                                .child(
                                                    div()
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .child(step.detail_b.0),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(ObsidianPalette::text_muted())
                                                        .child(step.detail_b.1),
                                                ),
                                        ),
                                )
                            })
                    })),
            )
            // Completion Banner (exact match to index.html lines 498-519)
            .when(is_completed, |col| {
                let pid_ws = pid_opt.clone();
                let pid_studio = pid_opt.clone();
                col.child(
                    div()
                        .mt_2()
                        .pt_4()
                        .border_t_1()
                        .border_color(rgba(0xffffff12))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(ObsidianPalette::text_primary())
                                        .child("Processing complete"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .child(format!(
                                            "All tasks completed and saved to workspace: {ws_label}."
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when_some(pid_ws, |row, pid| {
                                    row.child(
                                        div()
                                            .id("btn-completion-open-ws")
                                            .h(px(32.))
                                            .px_3p5()
                                            .rounded_full()
                                            .bg(ObsidianPalette::bg_surface())
                                            .border_1()
                                            .border_color(ObsidianPalette::border_strong())
                                            .hover(|s| s.bg(ObsidianPalette::bg_elevated()))
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(ObsidianPalette::text_primary())
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                cx.emit(ShellEvent::OpenVaultDetail(pid.clone()));
                                            }))
                                            .child(IconName::Folder)
                                            .child("Open Workspace"),
                                    )
                                })
                                .when_some(pid_studio, |row, pid| {
                                    row.child(
                                        div()
                                            .id("btn-completion-open-studio")
                                            .h(px(32.))
                                            .px_4()
                                            .rounded_full()
                                            .bg(rgb(0xffffff))
                                            .hover(|s| s.bg(rgb(0xe5e5e5)))
                                            .flex()
                                            .items_center()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(rgb(0x0a0a0a))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                cx.emit(ShellEvent::OpenStudio {
                                                    project_id: pid.clone(),
                                                    clip_id: None,
                                                });
                                            }))
                                            .child("Open Studio"),
                                    )
                                }),
                        ),
                )
            })
    }
}

impl Render for HomeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let logo = luna_logo_image();
        let primary_cta = match self.mode {
            ProcessMode::AiShortClips => "Generate",
            ProcessMode::YouTubeTrimmer => "Trim",
            _ => "Download",
        };
        let is_video_quality_mode = matches!(
            self.mode,
            ProcessMode::YouTubeVideo | ProcessMode::AiShortClips | ProcessMode::InstagramReels
        );
        let is_full_video = self.mode == ProcessMode::YouTubeVideo;
        let is_ai_clip = self.mode == ProcessMode::AiShortClips;
        let is_trimmer = self.mode == ProcessMode::YouTubeTrimmer;
        let has_secondary_content = self.video_info.is_some()
            || self.probing
            || self.active_job.is_some()
            || self.probe_error.is_some()
            || self.job_error.is_some();

        let mode_items: Vec<_> = self
            .available_modes()
            .iter()
            .copied()
            .enumerate()
            .map(|(i, m)| {
                Self::menu_row(
                    ("mode-opt", i),
                    i,
                    m.label().to_string(),
                    self.mode == m,
                    move |this, _, cx| {
                        this.mode = m;
                        if this.framing != FramingMode::CenterCrop {
                            if m == ProcessMode::YouTubeVideo
                                && matches!(this.video_ratio, "original" | "16:9")
                            {
                                this.video_ratio = "9:16";
                            } else if m == ProcessMode::AiShortClips
                                && this.ai_aspect_ratio == "16:9"
                            {
                                this.ai_aspect_ratio = "9:16";
                            }
                        }
                        this.close_menu(cx);
                    },
                    cx,
                )
            })
            .collect();

        let quality_items: Vec<_> = [
            ("1080", "1080p FHD"),
            ("720", "720p HD"),
            ("480", "480p SD"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (val, lbl))| {
            Self::menu_row(
                ("qual-opt", i),
                i,
                lbl.to_string(),
                self.quality == val,
                move |this, _, cx| {
                    this.quality = val;
                    this.close_menu(cx);
                },
                cx,
            )
        })
        .collect();

        let vratio_items: Vec<_> = [
            ("original", "Original"),
            ("16:9", "16:9 Wide"),
            ("9:16", "9:16 Vertical"),
            ("1:1", "1:1 Square"),
            ("3:4", "3:4 Portrait"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (val, lbl))| {
            Self::menu_row(
                ("vr-opt", i),
                i,
                lbl.to_string(),
                self.video_ratio == val,
                move |this, _, cx| {
                    this.video_ratio = val;
                    if matches!(val, "original" | "16:9") {
                        this.framing = FramingMode::CenterCrop;
                    }
                    this.close_menu(cx);
                },
                cx,
            )
        })
        .collect();

        let airatio_items: Vec<_> = [
            ("9:16", "9:16 Vertical"),
            ("16:9", "16:9 Wide"),
            ("1:1", "1:1 Square"),
            ("3:4", "3:4 Portrait"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (val, lbl))| {
            Self::menu_row(
                ("ar-opt", i),
                i,
                lbl.to_string(),
                self.ai_aspect_ratio == val,
                move |this, _, cx| {
                    this.ai_aspect_ratio = val;
                    if val == "16:9" {
                        this.framing = FramingMode::CenterCrop;
                    }
                    this.close_menu(cx);
                },
                cx,
            )
        })
        .collect();

        let fps_items: Vec<_> = [("auto", "Auto FPS"), ("30", "30 FPS"), ("60", "60 FPS")]
            .into_iter()
            .enumerate()
            .map(|(i, (val, lbl))| {
                Self::menu_row(
                    ("fps-opt", i),
                    i,
                    lbl.to_string(),
                    self.fps == val,
                    move |this, _, cx| {
                        this.fps = val;
                        this.close_menu(cx);
                    },
                    cx,
                )
            })
            .collect();

        let clip_count_items: Vec<_> = [3u32, 5, 7, 10]
            .into_iter()
            .enumerate()
            .map(|(i, count)| {
                Self::menu_row(
                    ("cnt-opt", i),
                    i,
                    format!("{count} Clips"),
                    self.num_clips == count,
                    move |this, _, cx| {
                        this.num_clips = count;
                        this.close_menu(cx);
                    },
                    cx,
                )
            })
            .collect();

        let framing_items: Vec<_> = FramingMode::all()
            .iter()
            .copied()
            .enumerate()
            .map(|(i, mode_opt)| {
                Self::menu_row(
                    ("framing-opt", i),
                    i,
                    mode_opt.label().to_string(),
                    self.framing == mode_opt,
                    move |this, _, cx| {
                        this.select_framing(mode_opt, cx);
                    },
                    cx,
                )
            })
            .collect();

        let platform_open = self.open_menu == ActiveMenu::Platform;
        let menu_gen = self.menu_anim_gen;
        let show_hero = self.active_job.is_none();
        let ws_modal = if self.ws_modal_open {
            Some(self.render_workspace_modal(cx))
        } else {
            None
        };

        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("home-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .px_6()
                    .pb_10()
                    .flex()
                    .flex_col()
                    .items_center()
                    .when(!has_secondary_content, |el| el.justify_center())
                    .when(has_secondary_content, |el| el.pt_6())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.close_menu(cx);
                        }),
                    )
                    .child(
                        div()
                            .max_w(px(680.))
                            .w_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            // Hero Brand Anchor (collapses cleanly when a job is running)
                            .when(show_hero, |col| {
                                col.child(
                                    div()
                                        .pb_5()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap_2()
                                        .when_some(logo, |col, img_handle| {
                                            col.child(
                                                img(ImageSource::Render(img_handle))
                                                    .w(px(64.))
                                                    .h(px(64.))
                                                    .object_fit(ObjectFit::Contain),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_size(px(34.))
                                                .font_bold()
                                                .text_color(ObsidianPalette::text_primary())
                                                .child("Luna"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .text_sm()
                                                .text_color(ObsidianPalette::text_secondary())
                                                .child("Local-first video downloader and AI clipper")
                                                .child("for YouTube, Reels, and TikTok."),
                                        ),
                                )
                            })
                    // Hero Capsule URL Bar
                    .child(
                        div()
                            .w_full()
                            .h(px(50.))
                            .pl_4()
                            .pr_2()
                            .rounded_full()
                            .bg(ObsidianPalette::bg_surface())
                            .border_1()
                            .border_color(ObsidianPalette::border_subtle())
                            .hover(|s| s.border_color(ObsidianPalette::border_strong()))
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .child(IconName::Link2),
                            )
                            .child(
                                div().flex_1().child(
                                    Input::new(&self.url_input)
                                        .id("home-url-input")
                                        .appearance(false),
                                ),
                            )
                            // Integrated Platform Dropdown Pill (Animated upward popover + gliding pill!)
                            .child(
                                div()
                                    .relative()
                                    .child(
                                        div()
                                            .id("btn-platform-dropdown")
                                            .h(px(32.))
                                            .px_3()
                                            .rounded_full()
                                            .bg(ObsidianPalette::bg_elevated())
                                            .border_1()
                                            .border_color(if platform_open {
                                                ObsidianPalette::border_top_glass()
                                            } else {
                                                ObsidianPalette::border_strong()
                                            })
                                            .hover(|s| s.bg(ObsidianPalette::bg_hover()))
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(ObsidianPalette::text_primary())
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_menu(ActiveMenu::Platform, cx);
                                            }))
                                            .child(self.platform.render_badge())
                                            .child(self.platform.label())
                                            .child(self.render_animated_chevron(
                                                "chev-platform",
                                                ActiveMenu::Platform,
                                            )),
                                    )
                                    .when(platform_open, |wrap| {
                                        let indicator = self.render_gliding_indicator();
                                        wrap.child(
                                            deferred(
                                                div()
                                                    .absolute()
                                                    .right_0()
                                                    .bottom_full()
                                                    .w(px(126.))
                                                    .p(px(MENU_PAD))
                                                    .rounded(px(10.))
                                                    .bg(rgb(0x171717))
                                                    .border_1()
                                                    .border_color(rgba(0xffffff15))
                                                    .shadow_lg()
                                                    .occlude()
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation()
                                                    })
                                                    .child(
                                                        div()
                                                            .relative()
                                                            .w_full()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(MENU_ITEM_GAP))
                                                            .child(indicator)
                                                            .children(
                                                                [
                                                                    UiPlatform::YouTube,
                                                                    UiPlatform::Reels,
                                                                    UiPlatform::TikTok,
                                                                ]
                                                                .into_iter()
                                                                .enumerate()
                                                                .map(|(i, plat)| {
                                                                    let active =
                                                                        self.platform == plat;
                                                                    div()
                                                                        .id(("plat-opt", i))
                                                                        .w_full()
                                                                        .h(px(MENU_ITEM_H))
                                                                        .px_2p5()
                                                                        .rounded(px(6.))
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap_2()
                                                                        .text_xs()
                                                                        .font_medium()
                                                                        .text_color(if active {
                                                                            ObsidianPalette::text_primary()
                                                                        } else {
                                                                            ObsidianPalette::text_secondary()
                                                                        })
                                                                        .hover(|s| {
                                                                            s.text_color(ObsidianPalette::text_primary())
                                                                        })
                                                                        .cursor_pointer()
                                                                        .on_hover(cx.listener(
                                                                            move |this,
                                                                                  hovered: &bool,
                                                                                  _,
                                                                                  cx| {
                                                                                if *hovered {
                                                                                    this.glide_hover_to(i, cx);
                                                                                }
                                                                            },
                                                                        ))
                                                                        .on_click(cx.listener(
                                                                            move |this,
                                                                                  _,
                                                                                  window,
                                                                                  cx| {
                                                                                this.select_platform(
                                                                                    plat, window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child(plat.render_badge())
                                                                        .child(plat.label())
                                                                }),
                                                            ),
                                                    )
                                                    .with_animation(
                                                        ("plat-drop", menu_gen),
                                                        Animation::new(Duration::from_millis(
                                                            POPOVER_DURATION_MS,
                                                        ))
                                                        .with_easing(ease_out_expo),
                                                        |el, delta| {
                                                            el.mb(px(2.0 + 6.0 * delta))
                                                                .opacity(delta)
                                                        },
                                                    ),
                                            )
                                            .with_priority(60),
                                        )
                                    }),
                            ),
                    )
                    // Action Strip Directly Below Capsule
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(self.render_dropdown_pill(
                                        "pill-mode",
                                        "chev-mode",
                                        self.mode.label().to_string(),
                                        ActiveMenu::Mode,
                                        146.,
                                        mode_items,
                                        cx,
                                    ))
                                    .when(is_video_quality_mode, |row| {
                                        row.child(self.render_dropdown_pill(
                                            "pill-quality",
                                            "chev-quality",
                                            self.quality_label().to_string(),
                                            ActiveMenu::Quality,
                                            108.,
                                            quality_items,
                                            cx,
                                        ))
                                    })
                                    .when(is_full_video, |row| {
                                        row.child(self.render_dropdown_pill(
                                            "pill-vratio",
                                            "chev-vratio",
                                            Self::ratio_label(self.video_ratio).to_string(),
                                            ActiveMenu::AspectRatio,
                                            122.,
                                            vratio_items,
                                            cx,
                                        ))
                                        .child(self.render_dropdown_pill(
                                            "pill-fps",
                                            "chev-fps",
                                            self.fps_label().to_string(),
                                            ActiveMenu::Fps,
                                            98.,
                                            fps_items,
                                            cx,
                                        ))
                                    })
                                    .when(is_ai_clip, |row| {
                                        row.child(self.render_dropdown_pill(
                                            "pill-airatio",
                                            "chev-airatio",
                                            Self::ratio_label(self.ai_aspect_ratio).to_string(),
                                            ActiveMenu::AspectRatio,
                                            122.,
                                            airatio_items,
                                            cx,
                                        ))
                                        .child(self.render_dropdown_pill(
                                            "pill-clipcount",
                                            "chev-clipcount",
                                            format!("{} Clips", self.num_clips),
                                            ActiveMenu::ClipCount,
                                            92.,
                                            clip_count_items,
                                            cx,
                                        ))
                                    })
                                    .when(is_full_video || is_ai_clip, |row| {
                                        row.child(self.render_dropdown_pill(
                                            "pill-framing",
                                            "chev-framing",
                                            self.framing.label().to_string(),
                                            ActiveMenu::Framing,
                                            126.,
                                            framing_items,
                                            cx,
                                        ))
                                    })
                                    .when(is_trimmer, |row| {
                                        row.child(
                                            div()
                                                .w(px(76.))
                                                .child(Input::new(&self.trim_start_input).id("trim-start").small()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(ObsidianPalette::text_muted())
                                                .child("to"),
                                        )
                                        .child(
                                            div()
                                                .w(px(76.))
                                                .child(Input::new(&self.trim_end_input).id("trim-end").small()),
                                        )
                                    }),
                            )
                            // Right: Single Primary Download / Generate Pill
                            .child(
                                div()
                                    .id("btn-start-job")
                                    .h(px(30.))
                                    .px_4()
                                    .rounded_full()
                                    .bg(ObsidianPalette::bg_elevated())
                                    .border_1()
                                    .border_color(ObsidianPalette::border_strong())
                                    .hover(|s| {
                                        s.bg(ObsidianPalette::white_cta())
                                            .text_color(ObsidianPalette::white_cta_text())
                                    })
                                    .flex()
                                    .items_center()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(ObsidianPalette::text_primary())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_workspace_modal(window, cx);
                                    }))
                                    .child(if self.submitting { "Starting..." } else { primary_cta }),
                            ),
                    )
                    // Auto-probing subtle indicator
                    .when(self.probing && self.video_info.is_none(), |col| {
                        col.child(
                            div()
                                .w_full()
                                .pt_1()
                                .text_xs()
                                .text_color(ObsidianPalette::text_muted())
                                .child("Fetching video details..."),
                        )
                    })
                    // Errors
                    .when_some(self.probe_error.clone(), |col, err| {
                        col.child(
                            div()
                                .w_full()
                                .p_3()
                                .rounded(px(12.))
                                .bg(ObsidianPalette::danger_surface())
                                .border_1()
                                .border_color(ObsidianPalette::danger())
                                .text_xs()
                                .text_color(ObsidianPalette::danger_text())
                                .child(err),
                        )
                    })
                    .when_some(self.job_error.clone(), |col, err| {
                        col.child(
                            div()
                                .w_full()
                                .p_3()
                                .rounded(px(12.))
                                .bg(ObsidianPalette::danger_surface())
                                .border_1()
                                .border_color(ObsidianPalette::danger())
                                .text_xs()
                                .text_color(ObsidianPalette::danger_text())
                                .child(err),
                        )
                    })
                    // Frameless Video Metadata Preview Strip (matches original index.html lines 459-473)
                    .when_some(self.video_info.clone(), |col, info| {
                        let raw_plat = info
                            .platform
                            .clone()
                            .unwrap_or_else(|| self.platform.label().to_string());
                        let platform_label = match raw_plat.to_ascii_lowercase().as_str() {
                            "youtube" => "YouTube",
                            "instagram" | "reels" => "Instagram",
                            "tiktok" => "TikTok",
                            _ => self.platform.label(),
                        };
                        let dur_label = format_duration(info.duration);
                        let thumb = self.thumbnail_image.clone();

                        col.child(
                            div()
                                .w_full()
                                .py_2()
                                .px_1()
                                .flex()
                                .items_center()
                                .gap_3p5()
                                .child(
                                    div()
                                        .w(px(84.))
                                        .h(px(52.))
                                        .rounded(px(11.))
                                        .overflow_hidden()
                                        .bg(ObsidianPalette::bg_surface())
                                        .border_1()
                                        .border_color(rgba(0xffffff18))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when_some(thumb, |box_el, render_img| {
                                            box_el.child(
                                                img(ImageSource::Render(render_img))
                                                    .w_full()
                                                    .h_full()
                                                    .object_fit(ObjectFit::Cover),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(3.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .font_semibold()
                                                        .text_color(ObsidianPalette::text_primary())
                                                        .child(platform_label),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(ObsidianPalette::text_muted())
                                                        .child("•"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .child(dur_label),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(ObsidianPalette::text_primary())
                                                .truncate()
                                                .child(info.title),
                                        ),
                                ),
                        )
                    })
                    // Active Job Progress & 5-Step Pipeline Stepper
                    .when_some(self.active_job.clone(), |col, job| {
                        col.child(div().w_full().mt_2().child(self.render_job_panel(&job, cx)))
                    }),
            ),
            )
            .when_some(ws_modal, |root, modal| root.child(modal))
    }
}
