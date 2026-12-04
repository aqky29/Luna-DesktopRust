use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::Sizable as _;
use gpui_kit::{
    Bounds, ClipboardItem, Context, Entity, EventEmitter, ImageSource, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement, Pixels, Render, RenderImage, Styled,
    Subscription, Task, Window, canvas, div, img, prelude::*, px, rgb, rgba,
};
use luna_core::{
    StudioClip, StudioProject, StudioRenderJob, format_duration, resolve_media_file_path,
};
use luna_media::{
    RealtimePlayer, active_cue_at, decode_filmstrip_bgra, decode_frame_bgra, split_segment_at,
    total_timeline_duration,
};
use serde_json::json;

use crate::state::{ActiveRoute, SharedRuntime, ShellEvent};
use crate::theme::ObsidianPalette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AiRightTab {
    Subtitle,
    Caption,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FvRightTab {
    Basic,
    Speed,
    Adjust,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimelineDrag {
    None,
    Scrub,
    TrimStart,
    TrimEnd,
}

#[derive(Debug, Clone)]
struct AttachedMusic {
    filename: String,
    asset_name: String,
    volume: i32,
}

pub struct StudioView {
    runtime: SharedRuntime,
    project: Option<StudioProject>,
    selected_clip_idx: usize,
    ai_tab: AiRightTab,
    fv_tab: FvRightTab,
    stage_expanded: bool,
    preview_muted: bool,

    loading: bool,
    error: Option<String>,

    // Playback & video stage state
    playhead_sec: f64,
    playing: bool,
    frame_image: Option<Arc<RenderImage>>,
    frame_aspect: Option<f32>,
    stale_images: Vec<Arc<RenderImage>>,
    frame_loading: bool,
    frame_error: Option<String>,
    active_player: Option<Arc<Mutex<RealtimePlayer>>>,

    // Draggable subtitle on preview stage + magnetic center snap guides
    stage_inner_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    media_frame_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    subtitle_drag: Option<(f32, f32, bool)>,
    snap_v_visible: bool,
    snap_h_visible: bool,
    suppress_stage_click: bool,

    // Timeline filmstrip + scrubbing/trimming
    filmstrips: HashMap<String, Arc<RenderImage>>,
    timeline_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    timeline_drag: TimelineDrag,

    // Editable inputs for Current Line, Caption, Title, Hashtags
    cue_input: Entity<InputState>,
    caption_input: Entity<InputState>,
    title_input: Entity<InputState>,
    tags_input: Entity<InputState>,
    synced_cue_idx: Option<usize>,
    needs_meta_sync: bool,
    attached_music: Option<AttachedMusic>,
    uploading_music: bool,

    saving: bool,
    detecting_silence: bool,
    export_job: Option<StudioRenderJob>,

    _subs: Vec<Subscription>,
    _playback_task: Option<Task<()>>,
    _export_poll_task: Option<Task<()>>,
}

impl EventEmitter<ShellEvent> for StudioView {}

impl StudioView {
    pub fn new(runtime: SharedRuntime, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cue_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Current subtitle line...")
        });
        let caption_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Write or customize clip caption...")
        });
        let title_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Clip hook or title..."));
        let tags_input = cx.new(|cx| InputState::new(window, cx).placeholder("#topic #shorts"));

        let subs = vec![
            cx.subscribe_in(&cue_input, window, |this, entity, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let val = entity.read(cx).value().to_string();
                    this.apply_active_cue_text(val, cx);
                }
            }),
            cx.subscribe_in(
                &caption_input,
                window,
                |this, entity, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        let val = entity.read(cx).value().to_string();
                        if let Some(clip) = this.current_clip_mut() {
                            clip.caption = val;
                        }
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(
                &title_input,
                window,
                |this, entity, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        let val = entity.read(cx).value().to_string();
                        if let Some(clip) = this.current_clip_mut() {
                            clip.title = val;
                        }
                        cx.notify();
                    }
                },
            ),
            cx.subscribe_in(&tags_input, window, |this, entity, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let val = entity.read(cx).value().to_string();
                    if let Some(clip) = this.current_clip_mut() {
                        clip.tags = val;
                    }
                    cx.notify();
                }
            }),
        ];

        Self {
            runtime,
            project: None,
            selected_clip_idx: 0,
            ai_tab: AiRightTab::Subtitle,
            fv_tab: FvRightTab::Basic,
            stage_expanded: false,
            preview_muted: false,
            loading: false,
            error: None,
            playhead_sec: 0.0,
            playing: false,
            frame_image: None,
            frame_aspect: None,
            stale_images: Vec::new(),
            frame_loading: false,
            frame_error: None,
            active_player: None,
            stage_inner_bounds: Arc::new(Mutex::new(None)),
            media_frame_bounds: Arc::new(Mutex::new(None)),
            subtitle_drag: None,
            snap_v_visible: false,
            snap_h_visible: false,
            suppress_stage_click: false,
            filmstrips: HashMap::new(),
            timeline_bounds: Arc::new(Mutex::new(None)),
            timeline_drag: TimelineDrag::None,
            cue_input,
            caption_input,
            title_input,
            tags_input,
            synced_cue_idx: None,
            needs_meta_sync: false,
            attached_music: None,
            uploading_music: false,
            saving: false,
            detecting_silence: false,
            export_job: None,
            _subs: subs,
            _playback_task: None,
            _export_poll_task: None,
        }
    }

    fn handle_subtitle_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.subtitle_drag = Some((f32::from(event.position.x), f32::from(event.position.y), false));
        self.suppress_stage_click = false;
        cx.notify();
    }

    fn handle_stage_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((start_x, start_y, dragged)) = self.subtitle_drag else {
            return;
        };
        let mx = f32::from(event.position.x);
        let my = f32::from(event.position.y);
        if !dragged {
            let dist = ((mx - start_x).powi(2) + (my - start_y).powi(2)).sqrt();
            if dist < 4.0 {
                return;
            }
            self.subtitle_drag = Some((start_x, start_y, true));
        }

        let Some(bounds) = self.media_frame_bounds.lock().ok().and_then(|g| *g) else {
            return;
        };
        let w = f32::from(bounds.size.width).max(1.0);
        let h = f32::from(bounds.size.height).max(1.0);
        let raw_x = (((mx - f32::from(bounds.origin.x)) / w) * 100.0).clamp(15.0, 85.0) as f64;
        let raw_y = (((my - f32::from(bounds.origin.y)) / h) * 100.0).clamp(10.0, 92.0) as f64;

        const SNAP_THRESHOLD: f64 = 2.4;
        let snap_x = (raw_x - 50.0).abs() <= SNAP_THRESHOLD;
        let snap_y = (raw_y - 50.0).abs() <= SNAP_THRESHOLD;

        if let Some(proj) = self.project.as_mut() {
            proj.ui.sub_pos = "custom".to_string();
            proj.ui.pos_x = if snap_x { 50.0 } else { raw_x };
            proj.ui.pos_y = if snap_y { 50.0 } else { raw_y };
        }
        self.snap_v_visible = snap_x;
        self.snap_h_visible = snap_y;
        self.suppress_stage_click = true;
        cx.notify();
    }

    fn handle_stage_mouse_up(&mut self, cx: &mut Context<Self>) {
        let Some((_, _, dragged)) = self.subtitle_drag.take() else {
            return;
        };
        self.snap_v_visible = false;
        self.snap_h_visible = false;
        if dragged {
            self.suppress_stage_click = true;
        } else {
            self.ai_tab = AiRightTab::Subtitle;
        }
        cx.notify();
    }

    fn set_frame_image(&mut self, next: Option<Arc<RenderImage>>) {
        if next.is_none() {
            self.frame_aspect = None;
        }
        if let Some(old) = std::mem::replace(&mut self.frame_image, next) {
            self.stale_images.push(old);
        }
    }

    fn current_video_aspect(&self, proj: &StudioProject) -> f32 {
        if proj.mode == "full_video" {
            let ratio = self
                .current_clip()
                .map(|c| c.crop_ratio.as_str())
                .unwrap_or("original");
            match ratio {
                "9:16" => return 9.0 / 16.0,
                "3:4" => return 3.0 / 4.0,
                "1:1" => return 1.0,
                "16:9" => return 16.0 / 9.0,
                _ => {}
            }
        }
        if let Some(ar) = self.frame_aspect {
            if ar.is_finite() && ar > 0.15 && ar < 5.0 {
                return ar;
            }
        }
        if proj.mode == "full_video" {
            16.0 / 9.0
        } else {
            9.0 / 16.0
        }
    }

    fn is_sub_style_off(style: &str) -> bool {
        matches!(style.trim(), "" | "off" | "none")
    }

    fn split_balanced_two_lines(text: &str) -> Vec<String> {
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let joined = words.join(" ");
        if words.len() <= 2 || joined.chars().count() <= 18 {
            return vec![joined];
        }
        let total = joined.chars().count() as f32;
        let mut acc = 0.0_f32;
        let mut best_idx = (words.len() + 1) / 2;
        let mut best_diff = f32::MAX;
        for i in 1..words.len() {
            acc += words[i - 1].chars().count() as f32 + 1.0;
            let diff = (acc - total * 0.5).abs();
            if diff < best_diff {
                best_diff = diff;
                best_idx = i;
            }
        }
        vec![words[..best_idx].join(" "), words[best_idx..].join(" ")]
    }

    /// Computes the active word index within a cue based on playhead progress weighted by word length.
    fn active_word_index(words: &[&str], progress_frac: f64) -> usize {
        if words.is_empty() {
            return 0;
        }
        let weights: Vec<f64> = words
            .iter()
            .map(|w| w.chars().count().max(2) as f64)
            .collect();
        let total: f64 = weights.iter().sum::<f64>().max(1.0);
        let target = progress_frac.clamp(0.0, 0.9999) * total;
        let mut acc = 0.0;
        for (i, w) in weights.iter().enumerate() {
            acc += *w;
            if target < acc {
                return i;
            }
        }
        words.len() - 1
    }

    /// Renders a single floating word with crisp multi-directional outline + optional neon glow halo,
    /// eliminating muddy background boxes on viral subtitle styles.
    fn render_stroked_word(
        word: &str,
        font_px: f32,
        fg: gpui_kit::Rgba,
        stroke: gpui_kit::Rgba,
        glow: Option<gpui_kit::Rgba>,
        stroke_px: f32,
    ) -> gpui_kit::Div {
        let lh = font_px * 1.22;
        let layer = |dx: f32, dy: f32, col: gpui_kit::Rgba| {
            div()
                .absolute()
                .left(px(dx))
                .top(px(dy))
                .whitespace_nowrap()
                .text_size(px(font_px))
                .line_height(px(lh))
                .font_extrabold()
                .text_color(col)
                .child(word.to_string())
        };

        let mut wrap = div().relative().flex().items_center().flex_shrink_0();

        if let Some(gc) = glow {
            let g = stroke_px + 1.4;
            wrap = wrap
                .child(layer(-g, 0.0, gc))
                .child(layer(g, 0.0, gc))
                .child(layer(0.0, -g, gc))
                .child(layer(0.0, g, gc))
                .child(layer(-g * 0.7, -g * 0.7, gc))
                .child(layer(g * 0.7, g * 0.7, gc));
        }

        let s = stroke_px;
        wrap.child(layer(-s, 0.0, stroke))
            .child(layer(s, 0.0, stroke))
            .child(layer(0.0, -s, stroke))
            .child(layer(0.0, s, stroke))
            .child(layer(s * 0.85, s * 1.15, stroke))
            // Foreground word in normal flow determines exact box dimensions
            .child(
                div()
                    .relative()
                    .whitespace_nowrap()
                    .text_size(px(font_px))
                    .line_height(px(lh))
                    .font_extrabold()
                    .text_color(fg)
                    .child(word.to_string()),
            )
    }

    fn stop_player_inner(&mut self) {
        self.playing = false;
        self._playback_task = None;
        if let Some(player_arc) = self.active_player.take() {
            if let Ok(mut guard) = player_arc.lock() {
                guard.stop();
            }
        }
    }

    pub fn pause_playback(&mut self, cx: &mut Context<Self>) {
        if self.playing || self.active_player.is_some() {
            self.stop_player_inner();
            cx.notify();
        }
    }

    pub fn load_project(
        &mut self,
        project_id: String,
        clip_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.runtime.api() else {
            self.error = Some("Luna backend is not connected.".to_string());
            cx.notify();
            return;
        };

        self.loading = true;
        self.error = None;
        self.stop_player_inner();
        self.set_frame_image(None);
        self.export_job = None;
        self.stage_expanded = false;
        self.attached_music = None;
        self.synced_cue_idx = None;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { api.load_studio_project(&project_id).await })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                match res {
                    Ok(Ok(mut proj)) => {
                        if proj.ui.sub_style.trim().is_empty() {
                            proj.ui.sub_style = "off".to_string();
                        }
                        if proj.ui.sub_size.trim().is_empty() {
                            proj.ui.sub_size = "medium".to_string();
                        }
                        if proj.ui.sub_pos.trim().is_empty() {
                            proj.ui.sub_pos = "bottom".to_string();
                        }
                        if proj.ui.custom_scale <= 0 {
                            proj.ui.custom_scale = 100;
                        }
                        if proj.ui.pos_x <= 0.0 {
                            proj.ui.pos_x = 50.0;
                        }
                        if proj.ui.pos_y <= 0.0 {
                            proj.ui.pos_y = 78.0;
                        }

                        let target_idx = clip_id
                            .as_deref()
                            .and_then(|cid| {
                                proj.clips
                                    .iter()
                                    .position(|c| c.id == cid || c.filename == cid)
                            })
                            .unwrap_or(0);
                        view.selected_clip_idx = target_idx;
                        view.playhead_sec = proj
                            .clips
                            .get(target_idx)
                            .map(|c| c.start.max(0.0))
                            .unwrap_or(0.0);
                        view.project = Some(proj);
                        view.error = None;
                        view.synced_cue_idx = None;
                        view.needs_meta_sync = true;
                        view.request_frame_decode(cx);
                        view.request_filmstrip_decode(cx);
                    }
                    Ok(Err(err)) => {
                        view.error = Some(err.to_string());
                    }
                    Err(err) => {
                        view.error = Some(format!("Failed to load Studio project: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_clip_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(clip) = self.current_clip().cloned() else {
            return;
        };
        let cap = clip.caption.clone();
        let title = clip.title.clone();
        let tags = clip.tags.clone();
        self.caption_input
            .update(cx, |s, cx| s.set_value(cap, window, cx));
        self.title_input
            .update(cx, |s, cx| s.set_value(title, window, cx));
        self.tags_input
            .update(cx, |s, cx| s.set_value(tags, window, cx));
        self.sync_active_cue_input(window, cx, true);
    }

    fn sync_active_cue_input(&mut self, window: &mut Window, cx: &mut Context<Self>, force: bool) {
        let found = self.current_clip().and_then(|c| {
            c.cues
                .iter()
                .enumerate()
                .find(|(_, cue)| self.playhead_sec >= cue.start && self.playhead_sec <= cue.end)
                .map(|(idx, cue)| (idx, cue.text.clone()))
                .or_else(|| c.cues.first().map(|cue| (0, cue.text.clone())))
        });
        let next_idx = found.as_ref().map(|(i, _)| *i);
        if !force && next_idx == self.synced_cue_idx {
            return;
        }
        self.synced_cue_idx = next_idx;
        let text = found.map(|(_, t)| t).unwrap_or_default();
        self.cue_input
            .update(cx, |s, cx| s.set_value(text, window, cx));
    }

    fn apply_active_cue_text(&mut self, text: String, cx: &mut Context<Self>) {
        let target_idx = self.synced_cue_idx;
        if let Some(clip) = self.current_clip_mut() {
            if let Some(idx) = target_idx {
                if let Some(cue) = clip.cues.get_mut(idx) {
                    cue.text = text;
                }
            }
        }
        cx.notify();
    }

    fn current_clip(&self) -> Option<&StudioClip> {
        self.project
            .as_ref()
            .and_then(|p| p.clips.get(self.selected_clip_idx))
    }

    fn current_clip_mut(&mut self) -> Option<&mut StudioClip> {
        let idx = self.selected_clip_idx;
        self.project.as_mut().and_then(|p| p.clips.get_mut(idx))
    }

    fn current_clip_local_path(&self) -> Option<PathBuf> {
        let clip = self.current_clip()?;
        let root = self.runtime.storage_root();
        if root.is_empty() {
            return None;
        }
        resolve_media_file_path(&root, &clip.src)
    }

    fn active_clip_duration(&self) -> f64 {
        let Some(clip) = self.current_clip() else {
            return 1.0;
        };
        if clip.dur > 0.1 {
            clip.dur
        } else if clip.end > 0.1 {
            clip.end
        } else {
            let seg_dur = total_timeline_duration(&clip.segments, 10.0);
            if seg_dur > 0.1 { seg_dur } else { 10.0 }
        }
    }

    fn active_trim_range(&self) -> (f64, f64) {
        let dur = self.active_clip_duration();
        let Some(clip) = self.current_clip() else {
            return (0.0, dur);
        };
        let start = clip.start.clamp(0.0, (dur - 0.5).max(0.0));
        let end = if clip.end > start + 0.2 {
            clip.end.min(dur)
        } else {
            dur
        };
        (start, end)
    }

    fn request_frame_decode(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.current_clip_local_path() else {
            self.frame_error = Some("Local video file could not be resolved.".to_string());
            cx.notify();
            return;
        };
        if !path.exists() {
            self.frame_error = Some(format!("Video file not found: {}", path.display()));
            cx.notify();
            return;
        }

        let ts = self.playhead_sec.max(0.0);
        let tokio = self.runtime.tokio.clone();
        self.frame_loading = true;
        self.frame_error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn_blocking(move || decode_frame_bgra(&path, ts, 960))
                .await;

            let _ = this.update(cx, |view, cx| {
                view.frame_loading = false;
                match res {
                    Ok(Ok(frame)) => {
                        let (fw, fh) = frame.buffer().dimensions();
                        if fw > 0 && fh > 0 {
                            view.frame_aspect = Some(fw as f32 / fh as f32);
                        }
                        view.set_frame_image(Some(Arc::new(RenderImage::new(vec![frame]))));
                        view.frame_error = None;
                    }
                    Ok(Err(err)) => {
                        view.frame_error = Some(err.to_string());
                    }
                    Err(err) => {
                        view.frame_error = Some(format!("Frame decode aborted: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request_filmstrip_decode(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.current_clip_local_path() else {
            return;
        };
        if !path.exists() {
            return;
        }
        let key = path.to_string_lossy().to_string();
        if self.filmstrips.contains_key(&key) {
            return;
        }
        let dur = self.active_clip_duration();
        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn_blocking(move || decode_filmstrip_bgra(&path, dur, 18, 56, 72))
                .await;
            let _ = this.update(cx, |view, cx| {
                if let Ok(Ok(frame)) = res {
                    view.filmstrips
                        .insert(key, Arc::new(RenderImage::new(vec![frame])));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn current_playback_speed(&self) -> f64 {
        self.current_clip()
            .and_then(|c| c.segments.first())
            .map(|s| s.speed.clamp(0.25, 4.0))
            .unwrap_or(1.0)
    }

    fn is_audio_muted(&self) -> bool {
        self.preview_muted
            || self
                .current_clip()
                .map(|c| c.orig_muted)
                .unwrap_or(false)
    }

    fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.playing {
            self.stop_player_inner();
            cx.notify();
            return;
        }

        let Some(path) = self.current_clip_local_path() else {
            self.frame_error = Some("Local video file could not be resolved.".to_string());
            cx.notify();
            return;
        };
        if !path.exists() {
            self.frame_error = Some(format!("Video file not found: {}", path.display()));
            cx.notify();
            return;
        }

        let (trim_start, trim_end) = self.active_trim_range();
        if self.playhead_sec < trim_start || self.playhead_sec >= (trim_end - 0.15) {
            self.playhead_sec = trim_start;
        }

        let start_sec = self.playhead_sec;
        let speed = self.current_playback_speed();
        let muted = self.is_audio_muted();
        let tokio = self.runtime.tokio.clone();

        self.playing = true;
        self.frame_loading = true;
        self.frame_error = None;
        cx.notify();

        self._playback_task = Some(cx.spawn(async move |this, cx| {
            let started = tokio
                .spawn_blocking(move || RealtimePlayer::start(&path, start_sec, speed, muted, 960))
                .await;

            let player_arc = match started {
                Ok(Ok(player)) => Arc::new(Mutex::new(player)),
                Ok(Err(err)) => {
                    let _ = this.update(cx, |view, cx| {
                        view.playing = false;
                        view.frame_loading = false;
                        view.frame_error = Some(format!("Playback failed: {err}"));
                        cx.notify();
                    });
                    return;
                }
                Err(err) => {
                    let _ = this.update(cx, |view, cx| {
                        view.playing = false;
                        view.frame_loading = false;
                        view.frame_error = Some(format!("Playback aborted: {err}"));
                        cx.notify();
                    });
                    return;
                }
            };

            let attached = this
                .update(cx, |view, cx| {
                    if !view.playing {
                        return false;
                    }
                    view.frame_loading = false;
                    view.active_player = Some(player_arc.clone());
                    cx.notify();
                    true
                })
                .unwrap_or(false);

            if !attached {
                if let Ok(mut guard) = player_arc.lock() {
                    guard.stop();
                }
                return;
            }

            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(12))
                    .await;

                let (frame_opt, now_pts, finished) = match player_arc.lock() {
                    Ok(mut guard) => {
                        let frame = guard.poll_frame();
                        let pts = guard.current_time_sec();
                        let done = guard.is_finished();
                        (frame, pts, done)
                    }
                    Err(_) => break,
                };

                let keep_running = this
                    .update(cx, |view, cx| {
                        if !view.playing {
                            return false;
                        }
                        let (t_start, t_end) = view.active_trim_range();
                        let mut dirty = false;
                        if let Some(pkt) = frame_opt {
                            let (fw, fh) = pkt.frame.buffer().dimensions();
                            if fw > 0 && fh > 0 {
                                view.frame_aspect = Some(fw as f32 / fh as f32);
                            }
                            view.set_frame_image(Some(Arc::new(RenderImage::new(vec![
                                pkt.frame,
                            ]))));
                            view.playhead_sec = pkt.pts_sec.clamp(0.0, t_end);
                            dirty = true;
                        } else if (now_pts - view.playhead_sec).abs() >= 0.04 {
                            view.playhead_sec = now_pts.clamp(0.0, t_end);
                            dirty = true;
                        }

                        if finished || view.playhead_sec >= (t_end - 0.04) {
                            view.stop_player_inner();
                            view.playhead_sec = t_start;
                            view.request_frame_decode(cx);
                            cx.notify();
                            return false;
                        }
                        if dirty {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);

                if !keep_running {
                    break;
                }
            }
        }));
    }

    fn restart_playback_if_playing(&mut self, cx: &mut Context<Self>) {
        if self.playing {
            self.stop_player_inner();
            self.toggle_play(cx);
        }
    }

    fn seek_to(&mut self, sec: f64, cx: &mut Context<Self>) {
        let was_playing = self.playing;
        self.stop_player_inner();
        let dur = self.active_clip_duration();
        self.playhead_sec = sec.clamp(0.0, dur);
        self.synced_cue_idx = None;
        if was_playing {
            self.toggle_play(cx);
        } else {
            self.request_frame_decode(cx);
        }
    }

    fn select_clip(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_player_inner();
        self.selected_clip_idx = idx;
        let (t_start, _) = self.active_trim_range();
        self.playhead_sec = t_start;
        self.synced_cue_idx = None;
        self.sync_clip_inputs(window, cx);
        self.request_frame_decode(cx);
        self.request_filmstrip_decode(cx);
        cx.notify();
    }

    fn reset_trim(&mut self, cx: &mut Context<Self>) {
        let dur = self.active_clip_duration();
        if let Some(clip) = self.current_clip_mut() {
            clip.start = 0.0;
            clip.end = dur;
        }
        self.seek_to(0.0, cx);
        cx.notify();
    }

    fn pick_and_upload_music(&mut self, from_video: bool, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let Some(clip) = self.current_clip() else {
            return;
        };
        let project_id = proj.project_id.clone();
        let clip_id = clip.id.clone();
        let tokio = self.runtime.tokio.clone();

        self.uploading_music = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let picked = tokio
                .spawn(async move {
                    let dialog = if from_video {
                        rfd::AsyncFileDialog::new()
                            .set_title("Extract Audio from Video")
                            .add_filter("Video Files", &["mp4", "mov", "mkv", "m4v", "avi", "webm"])
                    } else {
                        rfd::AsyncFileDialog::new()
                            .set_title("Add Background Music")
                            .add_filter("Audio Files", &["mp3", "wav", "m4a", "aac", "ogg", "flac"])
                    };
                    dialog.pick_file().await
                })
                .await
                .ok()
                .flatten();

            let Some(handle) = picked else {
                let _ = this.update(cx, |view, cx| {
                    view.uploading_music = false;
                    cx.notify();
                });
                return;
            };

            let file_path = handle.path().to_path_buf();
            let filename = file_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("music.mp3")
                .to_string();
            let bytes = match std::fs::read(&file_path) {
                Ok(b) => b,
                Err(err) => {
                    let _ = this.update(cx, |view, cx| {
                        view.uploading_music = false;
                        cx.emit(ShellEvent::Toast {
                            message: format!("Could not read file: {err}"),
                            is_error: true,
                        });
                        cx.notify();
                    });
                    return;
                }
            };

            let upload_name = filename.clone();
            let res = tokio
                .spawn(async move {
                    api.upload_studio_music(&project_id, &clip_id, &upload_name, bytes)
                        .await
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.uploading_music = false;
                match res {
                    Ok(Ok(val)) => {
                        let asset = val
                            .get("assetName")
                            .or_else(|| val.get("asset_name"))
                            .and_then(|v| v.as_str())
                            .unwrap_or(&filename)
                            .to_string();
                        let display = val
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&filename)
                            .to_string();
                        view.attached_music = Some(AttachedMusic {
                            filename: display.clone(),
                            asset_name: asset,
                            volume: 35,
                        });
                        cx.emit(ShellEvent::Toast {
                            message: if from_video {
                                format!("Extracted audio from {display}.")
                            } else {
                                format!("Added music: {display}.")
                            },
                            is_error: false,
                        });
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Audio upload failed: {err}"),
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

    fn download_current_clip_mp4(&self, cx: &mut Context<Self>) {
        // If an export just completed, save that exported file; otherwise save the current clip's MP4 directly
        if let Some(ref job) = self.export_job {
            if job.is_done() && job.download_url.is_some() {
                self.save_exported_file(cx);
                return;
            }
        }
        let Some(path) = self.current_clip_local_path() else {
            cx.emit(ShellEvent::Toast {
                message: "No local clip file found.".to_string(),
                is_error: true,
            });
            return;
        };
        let default_name = self
            .current_clip()
            .map(|c| c.filename.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "clip.mp4".to_string());
        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let picked = tokio
                .spawn(async move {
                    rfd::AsyncFileDialog::new()
                        .set_title("Download Clip MP4")
                        .set_file_name(&default_name)
                        .add_filter("MP4 Video", &["mp4"])
                        .save_file()
                        .await
                })
                .await
                .ok()
                .flatten();
            let Some(dest) = picked else {
                return;
            };
            let dst = dest.path().to_path_buf();
            let copied = tokio.spawn_blocking(move || std::fs::copy(&path, &dst)).await;
            let _ = this.update(cx, |_, cx| match copied {
                Ok(Ok(_)) => cx.emit(ShellEvent::Toast {
                    message: "Clip MP4 saved.".to_string(),
                    is_error: false,
                }),
                Ok(Err(err)) => cx.emit(ShellEvent::Toast {
                    message: format!("Could not save MP4: {err}"),
                    is_error: true,
                }),
                Err(_) => {}
            });
        })
        .detach();
    }

    fn build_save_payload(&self) -> Option<serde_json::Value> {
        let proj = self.project.as_ref()?;
        Some(json!({
            "ui": proj.ui,
            "clips": proj.clips,
        }))
    }

    fn split_at_playhead(&mut self, cx: &mut Context<Self>) {
        let pos = self.playhead_sec;
        let Some(clip) = self.current_clip_mut() else {
            return;
        };
        if split_segment_at(&mut clip.segments, pos) {
            cx.emit(ShellEvent::Toast {
                message: format!("Split clip at {}.", format_duration(pos)),
                is_error: false,
            });
            cx.notify();
        } else {
            cx.emit(ShellEvent::Toast {
                message: "Move playhead inside a segment to split.".to_string(),
                is_error: true,
            });
        }
    }

    fn detect_silence(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let Some(clip) = self.current_clip() else {
            return;
        };
        let project_id = proj.project_id.clone();
        let clip_id = clip.id.clone();

        self.detecting_silence = true;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { api.detect_silence(&project_id, &clip_id).await })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.detecting_silence = false;
                match res {
                    Ok(Ok(val)) => {
                        let kept = val
                            .get("segments")
                            .and_then(|v| v.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0);
                        if let Some(segs_val) = val.get("segments") {
                            if let Ok(parsed) = serde_json::from_value(segs_val.clone()) {
                                if let Some(clip) = view.current_clip_mut() {
                                    clip.segments = parsed;
                                }
                            }
                        }
                        cx.emit(ShellEvent::Toast {
                            message: format!("Auto Cut Silence applied ({kept} active segments)."),
                            is_error: false,
                        });
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Silence detection failed: {err}"),
                            is_error: true,
                        });
                    }
                    Err(err) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Silence task aborted: {err}"),
                            is_error: true,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_export(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let Some(clip) = self.current_clip() else {
            return;
        };

        let project_id = proj.project_id.clone();
        let clip_id = clip.id.clone();
        let (trim_start, trim_end) = self.active_trim_range();
        let save_payload = self.build_save_payload();

        let mut payload = json!({
            "start": trim_start,
            "end": trim_end,
            "cropRatio": clip.crop_ratio,
            "origMuted": clip.orig_muted,
            "subStyle": proj.ui.sub_style,
            "subSize": proj.ui.sub_size,
            "customScale": proj.ui.custom_scale,
            "subPos": proj.ui.sub_pos,
            "posX": proj.ui.pos_x,
            "posY": proj.ui.pos_y,
            "cues": clip.cues,
            "color": clip.color,
            "segments": clip.segments,
        });
        if let Some(ref music) = self.attached_music {
            payload["musicAsset"] = json!(music.asset_name);
            payload["musicVol"] = json!(music.volume);
        }

        self.saving = true;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let pid_save = project_id.clone();
            let res = tokio
                .spawn(async move {
                    if let Some(sp) = save_payload {
                        let _ = api.save_studio_state(&pid_save, &sp).await;
                    }
                    api.start_studio_export(&project_id, &clip_id, &payload)
                        .await
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.saving = false;
                match res {
                    Ok(Ok(job)) => {
                        let jid = job.job_id.clone();
                        view.export_job = Some(job);
                        view.start_export_poll(jid, cx);
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Export failed to start: {err}"),
                            is_error: true,
                        });
                    }
                    Err(err) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Export task aborted: {err}"),
                            is_error: true,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_export_poll(&mut self, job_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let tokio = self.runtime.tokio.clone();

        self._export_poll_task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(800))
                .await;
            let api_c = api.clone();
            let jid_c = job_id.clone();
            let status_res = tokio
                .spawn(async move { api_c.studio_job_status(&jid_c).await })
                .await;

            let stop = this
                .update(cx, |view, cx| {
                    if let Ok(Ok(job)) = status_res {
                        let done = job.is_done();
                        let failed = job.is_failed();
                        let err_msg = job.error.clone();
                        view.export_job = Some(job);
                        if done {
                            cx.emit(ShellEvent::Toast {
                                message: "Export complete. Click Save MP4 to choose destination."
                                    .to_string(),
                                is_error: false,
                            });
                        } else if failed {
                            cx.emit(ShellEvent::Toast {
                                message: err_msg.unwrap_or_else(|| "Export failed.".to_string()),
                                is_error: true,
                            });
                        }
                        cx.notify();
                        done || failed
                    } else {
                        false
                    }
                })
                .unwrap_or(true);

            if stop {
                break;
            }
        }));
    }

    fn cancel_export(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let Some(job_id) = self.export_job.as_ref().map(|j| j.job_id.clone()) else {
            return;
        };
        let tokio = self.runtime.tokio.clone();
        self._export_poll_task = None;
        cx.spawn(async move |this, cx| {
            let _ = tokio
                .spawn(async move { api.cancel_studio_job(&job_id).await })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.export_job = None;
                cx.emit(ShellEvent::Toast {
                    message: "Export cancelled.".to_string(),
                    is_error: false,
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn save_exported_file(&self, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let Some(job) = self.export_job.as_ref() else {
            return;
        };
        let Some(url) = job.download_url.clone() else {
            return;
        };
        let default_name = job
            .filename
            .clone()
            .unwrap_or_else(|| "luna_export.mp4".to_string());
        let tokio = self.runtime.tokio.clone();

        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    let dest = rfd::AsyncFileDialog::new()
                        .set_title("Save Exported Video")
                        .set_file_name(&default_name)
                        .add_filter("MP4 Video", &["mp4"])
                        .save_file()
                        .await;
                    let Some(handle) = dest else {
                        return Ok::<Option<String>, anyhow::Error>(None);
                    };
                    let bytes = api.fetch_bytes(&url).await?;
                    std::fs::write(handle.path(), &bytes)?;
                    Ok(Some(handle.path().to_string_lossy().to_string()))
                })
                .await;

            let _ = this.update(cx, |_, cx| match res {
                Ok(Ok(Some(saved_path))) => cx.emit(ShellEvent::Toast {
                    message: format!("Export saved to {saved_path}."),
                    is_error: false,
                }),
                Ok(Ok(None)) => {}
                Ok(Err(err)) => cx.emit(ShellEvent::Toast {
                    message: format!("Could not save export: {err}"),
                    is_error: true,
                }),
                Err(_) => {}
            });
        })
        .detach();
    }

    fn pointer_to_timeline_sec(&self, pointer_x: Pixels) -> Option<f64> {
        let bounds = self.timeline_bounds.lock().ok().and_then(|g| *g)?;
        let width = f32::from(bounds.size.width).max(1.0);
        let rel = (f32::from(pointer_x - bounds.origin.x) / width).clamp(0.0, 1.0);
        Some((rel as f64) * self.active_clip_duration())
    }

    fn handle_timeline_pointer_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(sec) = self.pointer_to_timeline_sec(event.position.x) else {
            return;
        };
        let dur = self.active_clip_duration();
        let (t_start, t_end) = self.active_trim_range();
        let handle_tol = (dur * 0.025).max(0.45);

        if (sec - t_start).abs() <= handle_tol {
            self.timeline_drag = TimelineDrag::TrimStart;
        } else if (sec - t_end).abs() <= handle_tol {
            self.timeline_drag = TimelineDrag::TrimEnd;
        } else {
            self.timeline_drag = TimelineDrag::Scrub;
            self.seek_to(sec, cx);
        }
    }

    fn handle_timeline_pointer_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.timeline_drag == TimelineDrag::None {
            return;
        }
        let Some(sec) = self.pointer_to_timeline_sec(event.position.x) else {
            return;
        };
        let dur = self.active_clip_duration();
        match self.timeline_drag {
            TimelineDrag::None => {}
            TimelineDrag::Scrub => {
                self.stop_player_inner();
                self.playhead_sec = sec.clamp(0.0, dur);
                self.synced_cue_idx = None;
                cx.notify();
            }
            TimelineDrag::TrimStart => {
                let (_, t_end) = self.active_trim_range();
                let next = sec.clamp(0.0, (t_end - 0.5).max(0.0));
                if let Some(clip) = self.current_clip_mut() {
                    clip.start = next;
                }
                if self.playhead_sec < next {
                    self.playhead_sec = next;
                }
                cx.notify();
            }
            TimelineDrag::TrimEnd => {
                let (t_start, _) = self.active_trim_range();
                let next = sec.clamp((t_start + 0.5).min(dur), dur);
                if let Some(clip) = self.current_clip_mut() {
                    clip.end = next;
                }
                if self.playhead_sec > next {
                    self.playhead_sec = next;
                }
                cx.notify();
            }
        }
    }

    fn handle_timeline_pointer_up(&mut self, cx: &mut Context<Self>) {
        if self.timeline_drag == TimelineDrag::Scrub {
            self.request_frame_decode(cx);
        }
        self.timeline_drag = TimelineDrag::None;
    }

    fn render_check_dot() -> gpui_kit::Div {
        div()
            .w(px(14.))
            .h(px(14.))
            .rounded_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x0a0a0a))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(9.5))
            .child(IconName::Check)
    }

    fn render_left_panel(&self, proj: &StudioProject, cx: &mut Context<Self>) -> gpui_kit::Div {
        let is_fv = proj.mode == "full_video";
        let orig_muted = self.current_clip().map(|c| c.orig_muted).unwrap_or(false);
        let music_label = self
            .attached_music
            .as_ref()
            .map(|m| m.filename.clone())
            .unwrap_or_else(|| "Add Music".to_string());

        div()
            .w(px(228.))
            .flex_shrink_0()
            .h_full()
            .p_3()
            .rounded(px(20.))
            .bg(rgb(0x141414))
            .border_1()
            .border_color(rgba(0xffffff0f))
            .flex()
            .flex_col()
            .justify_between()
            .gap_3()
            // Top: AI Clips / Videos pill list
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .px_1()
                            .text_xs()
                            .font_semibold()
                            .text_color(ObsidianPalette::text_secondary())
                            .child(if is_fv { "Videos" } else { "AI Clips" }),
                    )
                    .child(
                        div()
                            .id("studio-clips-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(proj.clips.iter().enumerate().map(|(i, clip)| {
                                let active = i == self.selected_clip_idx;
                                let label = if is_fv {
                                    if !clip.name.trim().is_empty() {
                                        clip.name.clone()
                                    } else {
                                        format!("Video {}", i + 1)
                                    }
                                } else {
                                    format!("Clip {}", i + 1)
                                };
                                div()
                                    .id(("studio-clip-pill", i))
                                    .px_3()
                                    .py_2()
                                    .rounded_full()
                                    .bg(if active {
                                        rgb(0x242424)
                                    } else {
                                        rgb(0x141414)
                                    })
                                    .hover(|s| {
                                        s.bg(if active {
                                            rgb(0x242424)
                                        } else {
                                            rgb(0x1c1c1c)
                                        })
                                        .text_color(ObsidianPalette::text_primary())
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(if active {
                                        ObsidianPalette::text_primary()
                                    } else {
                                        ObsidianPalette::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, win, cx| {
                                        this.select_clip(i, win, cx);
                                    }))
                                    .child(div().truncate().child(label))
                                    .when(active, |row| row.child(Self::render_check_dot()))
                            })),
                    ),
            )
            // Bottom: Audio section (Original | Add Music + Extract from Video)
            .child(
                div()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(rgba(0xffffff0f))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .px_1()
                            .text_xs()
                            .font_semibold()
                            .text_color(ObsidianPalette::text_secondary())
                            .child("Audio"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("btn-studio-orig-audio")
                                    .flex_1()
                                    .h(px(50.))
                                    .px_1p5()
                                    .rounded(px(12.))
                                    .bg(if !orig_muted {
                                        rgb(0x1d1d1d)
                                    } else {
                                        rgb(0x171717)
                                    })
                                    .border_1()
                                    .border_color(if !orig_muted {
                                        rgba(0xffffff16)
                                    } else {
                                        rgba(0xffffff0a)
                                    })
                                    .hover(|s| s.bg(rgb(0x252525)))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_1()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(clip) = this.current_clip_mut() {
                                            clip.orig_muted = !clip.orig_muted;
                                        }
                                        this.restart_playback_if_playing(cx);
                                        cx.notify();
                                    }))
                                    .child(if !orig_muted {
                                        Self::render_check_dot()
                                    } else {
                                        div()
                                            .w(px(14.))
                                            .h(px(14.))
                                            .rounded_full()
                                            .bg(rgba(0xffffff18))
                                            .text_color(ObsidianPalette::text_muted())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(9.5))
                                            .child(IconName::VolumeX)
                                    })
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(if !orig_muted {
                                                ObsidianPalette::text_primary()
                                            } else {
                                                ObsidianPalette::text_muted()
                                            })
                                            .child("Original"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("btn-studio-add-music")
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(50.))
                                    .px_1p5()
                                    .rounded(px(12.))
                                    .bg(if self.attached_music.is_some() {
                                        rgb(0x1d1d1d)
                                    } else {
                                        rgb(0x191919)
                                    })
                                    .border_1()
                                    .border_color(if self.attached_music.is_some() {
                                        rgba(0xffffff1c)
                                    } else {
                                        rgba(0xffffff0d)
                                    })
                                    .hover(|s| s.bg(rgb(0x222222)))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_1()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pick_and_upload_music(false, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child(IconName::Music),
                                    )
                                    .child(
                                        div()
                                            .max_w_full()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child(if self.uploading_music {
                                                "Loading...".to_string()
                                            } else {
                                                music_label
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("btn-studio-extract-video")
                            .w_full()
                            .h(px(30.))
                            .rounded(px(12.))
                            .bg(rgb(0x1a1a1a))
                            .hover(|s| s.bg(rgb(0x242424)))
                            .border_1()
                            .border_color(rgba(0xffffff12))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .text_size(px(11.))
                            .font_medium()
                            .text_color(ObsidianPalette::text_primary())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pick_and_upload_music(true, cx);
                            }))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(ObsidianPalette::text_secondary())
                                    .child(IconName::AudioLines),
                            )
                            .child("Extract from Video"),
                    ),
            )
    }

    fn render_right_panel(&self, proj: &StudioProject, cx: &mut Context<Self>) -> gpui_kit::Div {
        if proj.mode == "full_video" {
            self.render_fv_right_panel(proj, cx)
        } else {
            self.render_ai_right_panel(proj, cx)
        }
    }

    fn render_ai_right_panel(
        &self,
        proj: &StudioProject,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let sub_off = Self::is_sub_style_off(&proj.ui.sub_style);
        let cur_style = proj.ui.sub_style.as_str();
        let cur_size = proj.ui.sub_size.as_str();
        let cur_pos = proj.ui.sub_pos.as_str();

        let cue_range_str = self
            .current_clip()
            .and_then(|c| {
                self.synced_cue_idx
                    .and_then(|idx| c.cues.get(idx))
                    .or_else(|| c.cues.first())
            })
            .map(|cue| {
                format!(
                    "{} - {}",
                    format_duration(cue.start),
                    format_duration(cue.end)
                )
            })
            .unwrap_or_else(|| "00:00 - 00:00".to_string());

        let caption_len = self.caption_input.read(cx).value().chars().count();

        div()
            .w(px(264.))
            .flex_shrink_0()
            .h_full()
            .p_3()
            .rounded(px(20.))
            .bg(rgb(0x141414))
            .border_1()
            .border_color(rgba(0xffffff0f))
            .flex()
            .flex_col()
            .gap_3()
            // Top Tabs: [✓] Subtitle | Caption
            .child(
                div()
                    .pb_2()
                    .border_b_1()
                    .border_color(rgba(0xffffff0f))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child({
                        let active = self.ai_tab == AiRightTab::Subtitle;
                        div()
                            .id("ai-tab-subtitle")
                            .flex_1()
                            .h(px(28.))
                            .rounded_full()
                            .bg(if active {
                                rgb(0x262626)
                            } else {
                                rgb(0x141414)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(if active {
                                ObsidianPalette::text_primary()
                            } else {
                                ObsidianPalette::text_secondary()
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ai_tab = AiRightTab::Subtitle;
                                cx.notify();
                            }))
                            .when(active, |el| el.child(Self::render_check_dot()))
                            .child("Subtitle")
                    })
                    .child({
                        let active = self.ai_tab == AiRightTab::Caption;
                        div()
                            .id("ai-tab-caption")
                            .flex_1()
                            .h(px(28.))
                            .rounded_full()
                            .bg(if active {
                                rgb(0x262626)
                            } else {
                                rgb(0x141414)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1p5()
                            .text_size(px(11.5))
                            .font_medium()
                            .text_color(if active {
                                ObsidianPalette::text_primary()
                            } else {
                                ObsidianPalette::text_secondary()
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ai_tab = AiRightTab::Caption;
                                cx.notify();
                            }))
                            .when(active, |el| el.child(Self::render_check_dot()))
                            .child("Caption")
                    }),
            )
            // Body
            .child(
                div()
                    .id("studio-ai-right-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3p5()
                    .when(self.ai_tab == AiRightTab::Subtitle, |col| {
                        col
                            // Style: 2x3 grid (Off, Selene, Pulse, Neon, Box, Editorial)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .px_1()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child("Style"),
                                    )
                                    .child({
                                        let style_card = |id: &'static str,
                                                          style_key: &'static str,
                                                          active: bool,
                                                          preview: gpui_kit::AnyElement,
                                                          cx: &mut Context<Self>| {
                                            div()
                                                .id(id)
                                                .relative()
                                                .flex_1()
                                                .h(px(46.))
                                                .rounded(px(11.))
                                                .bg(if active {
                                                    rgb(0x242424)
                                                } else {
                                                    rgb(0x1a1a1a)
                                                })
                                                .border_1()
                                                .border_color(if active {
                                                    rgba(0xffffffdc)
                                                } else {
                                                    rgba(0xffffff10)
                                                })
                                                .hover(|s| {
                                                    s.bg(rgb(0x222222))
                                                        .border_color(if active {
                                                            rgba(0xffffffdc)
                                                        } else {
                                                            rgba(0xffffff26)
                                                        })
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(p) = this.project.as_mut() {
                                                        p.ui.sub_style = style_key.to_string();
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(preview)
                                                .when(active, |card| {
                                                    card.child(
                                                        div()
                                                            .absolute()
                                                            .top(px(4.))
                                                            .right(px(4.))
                                                            .child(Self::render_check_dot()),
                                                    )
                                                })
                                        };

                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1p5()
                                            // Row 1: Off | Selene
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_1p5()
                                                    .child(style_card(
                                                        "sub-style-off",
                                                        "off",
                                                        sub_off,
                                                        div()
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(if sub_off {
                                                                ObsidianPalette::text_primary()
                                                            } else {
                                                                ObsidianPalette::text_secondary()
                                                            })
                                                            .child("Off")
                                                            .into_any_element(),
                                                        cx,
                                                    ))
                                                    .child(style_card(
                                                        "sub-style-selene",
                                                        "selene",
                                                        cur_style == "selene",
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(px(10.))
                                                                    .line_height(px(11.5))
                                                                    .font_medium()
                                                                    .text_color(ObsidianPalette::text_secondary())
                                                                    .child("Se"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.5))
                                                                    .line_height(px(12.5))
                                                                    .font_bold()
                                                                    .text_color(ObsidianPalette::text_primary())
                                                                    .child("lene"),
                                                            )
                                                            .into_any_element(),
                                                        cx,
                                                    )),
                                            )
                                            // Row 2: Pulse (Word-Pop Gold) | Neon (Word-Glow Emerald)
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_1p5()
                                                    .child(style_card(
                                                        "sub-style-pulse",
                                                        "pulse",
                                                        cur_style == "pulse",
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(px(8.5))
                                                                    .line_height(px(10.))
                                                                    .font_bold()
                                                                    .text_color(rgb(0xffffff))
                                                                    .child("WORD"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.))
                                                                    .line_height(px(13.))
                                                                    .font_extrabold()
                                                                    .text_color(rgb(0xffe135))
                                                                    .child("PULSE"),
                                                            )
                                                            .into_any_element(),
                                                        cx,
                                                    ))
                                                    .child(style_card(
                                                        "sub-style-neon",
                                                        "neon",
                                                        cur_style == "neon",
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(px(8.5))
                                                                    .line_height(px(10.))
                                                                    .font_bold()
                                                                    .text_color(rgb(0xffffff))
                                                                    .child("GLOW"),
                                                            )
                                                            .child(Self::render_stroked_word(
                                                                "NEON",
                                                                12.0,
                                                                rgba(0x6ee7b7ff),
                                                                rgba(0x06241ee8),
                                                                Some(rgba(0x34d39955)),
                                                                0.8,
                                                            ))
                                                            .into_any_element(),
                                                        cx,
                                                    )),
                                            )
                                            // Row 3: Box (Cinema Pill) | Editorial (Warm Ivory Italic)
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_1p5()
                                                    .child(style_card(
                                                        "sub-style-box",
                                                        "box",
                                                        cur_style == "box",
                                                        div()
                                                            .px_2()
                                                            .py(px(3.))
                                                            .rounded(px(5.))
                                                            .bg(rgba(0x000000cc))
                                                            .border_1()
                                                            .border_color(rgba(0xffffff22))
                                                            .text_size(px(11.))
                                                            .font_semibold()
                                                            .text_color(rgb(0xffffff))
                                                            .child("Box")
                                                            .into_any_element(),
                                                        cx,
                                                    ))
                                                    .child(style_card(
                                                        "sub-style-editorial",
                                                        "editorial",
                                                        cur_style == "editorial",
                                                        div()
                                                            .text_size(px(11.5))
                                                            .italic()
                                                            .font_medium()
                                                            .text_color(rgb(0xf5efe2))
                                                            .child("Editorial")
                                                            .into_any_element(),
                                                        cx,
                                                    )),
                                            )
                                    }),
                            )
                            // Current Line + Size + Position group (dimmed when Style == Off)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_3p5()
                                    .when(sub_off, |g| g.opacity(0.45))
                                    // Current Line Card
                                    .child(
                                        div()
                                            .p_2p5()
                                            .rounded(px(12.))
                                            .bg(rgb(0x101010))
                                            .border_1()
                                            .border_color(rgba(0xffffff12))
                                            .flex()
                                            .flex_col()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .text_size(px(11.))
                                                    .child(
                                                        div()
                                                            .text_color(ObsidianPalette::text_secondary())
                                                            .child("Current Line"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_color(ObsidianPalette::text_muted())
                                                            .child(cue_range_str),
                                                    ),
                                            )
                                            .child(
                                                Input::new(&self.cue_input)
                                                    .id("studio-cue-input")
                                                    .appearance(false),
                                            ),
                                    )
                                    // Size + Reset
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .px_1()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(ObsidianPalette::text_secondary())
                                                            .child("Size"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("btn-reset-sub-size")
                                                            .text_size(px(11.))
                                                            .text_color(ObsidianPalette::text_muted())
                                                            .hover(|s| {
                                                                s.text_color(
                                                                    ObsidianPalette::text_primary(),
                                                                )
                                                            })
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if let Some(p) =
                                                                    this.project.as_mut()
                                                                {
                                                                    p.ui.sub_size =
                                                                        "medium".to_string();
                                                                    p.ui.custom_scale = 100;
                                                                }
                                                                cx.notify();
                                                            }))
                                                            .child("Reset"),
                                                    ),
                                            )
                                            .child(div().flex().gap(px(2.)).children(
                                                [
                                                    ("small", "Small"),
                                                    ("medium", "Medium"),
                                                    ("large", "Large"),
                                                    ("custom", "Custom"),
                                                ]
                                                .into_iter()
                                                .enumerate()
                                                .map(|(i, (val, lbl))| {
                                                    let active = cur_size == val;
                                                    div()
                                                        .id(("sub-size-pill", i))
                                                        .flex_1()
                                                        .h(px(28.))
                                                        .rounded_full()
                                                        .bg(if active {
                                                            rgb(0x262626)
                                                        } else {
                                                            rgb(0x141414)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(11.))
                                                        .font_medium()
                                                        .text_color(if active {
                                                            ObsidianPalette::text_primary()
                                                        } else {
                                                            ObsidianPalette::text_muted()
                                                        })
                                                        .hover(|s| {
                                                            s.text_color(
                                                                ObsidianPalette::text_primary(),
                                                            )
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some(p) =
                                                                    this.project.as_mut()
                                                                {
                                                                    p.ui.sub_size = val.to_string();
                                                                }
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(lbl)
                                                }),
                                            ))
                                            .when(cur_size == "custom", |box_el| {
                                                let sc = proj.ui.custom_scale;
                                                box_el.child(
                                                    div()
                                                        .pt_1()
                                                        .px_1()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_size(px(11.))
                                                                .text_color(
                                                                    ObsidianPalette::text_muted(),
                                                                )
                                                                .child(format!("Scale: {sc}%")),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .gap_1()
                                                                .child(
                                                                    Button::new("sub-scale-down")
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .label("-")
                                                                        .on_click(cx.listener(
                                                                            |this, _, _, cx| {
                                                                                if let Some(p) =
                                                                                    this.project
                                                                                        .as_mut()
                                                                                {
                                                                                    p.ui.custom_scale =
                                                                                        (p.ui.custom_scale
                                                                                            - 10)
                                                                                            .max(45);
                                                                                }
                                                                                cx.notify();
                                                                            },
                                                                        )),
                                                                )
                                                                .child(
                                                                    Button::new("sub-scale-up")
                                                                        .ghost()
                                                                        .xsmall()
                                                                        .label("+")
                                                                        .on_click(cx.listener(
                                                                            |this, _, _, cx| {
                                                                                if let Some(p) =
                                                                                    this.project
                                                                                        .as_mut()
                                                                                {
                                                                                    p.ui.custom_scale =
                                                                                        (p.ui.custom_scale
                                                                                            + 10)
                                                                                            .min(200);
                                                                                }
                                                                                cx.notify();
                                                                            },
                                                                        )),
                                                                ),
                                                        ),
                                                )
                                            }),
                                    )
                                    // Position + Reset (with X & Y custom controls)
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .px_1()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(
                                                                ObsidianPalette::text_secondary(),
                                                            )
                                                            .child("Position"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("btn-reset-sub-pos")
                                                            .text_size(px(11.))
                                                            .text_color(
                                                                ObsidianPalette::text_muted(),
                                                            )
                                                            .hover(|s| {
                                                                s.text_color(
                                                                    ObsidianPalette::text_primary(),
                                                                )
                                                            })
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                if let Some(p) =
                                                                    this.project.as_mut()
                                                                {
                                                                    p.ui.sub_pos =
                                                                        "bottom".to_string();
                                                                    p.ui.pos_x = 50.0;
                                                                    p.ui.pos_y = 78.0;
                                                                }
                                                                cx.notify();
                                                            }))
                                                            .child("Reset"),
                                                    ),
                                            )
                                            .child(div().flex().gap(px(2.)).children(
                                                [
                                                    ("bottom", "Bottom"),
                                                    ("middle", "Middle"),
                                                    ("top", "Top"),
                                                    ("custom", "Custom"),
                                                ]
                                                .into_iter()
                                                .enumerate()
                                                .map(|(i, (val, lbl))| {
                                                    let active = cur_pos == val;
                                                    div()
                                                        .id(("sub-pos-pill", i))
                                                        .flex_1()
                                                        .h(px(28.))
                                                        .rounded_full()
                                                        .bg(if active {
                                                            rgb(0x262626)
                                                        } else {
                                                            rgb(0x141414)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(11.))
                                                        .font_medium()
                                                        .text_color(if active {
                                                            ObsidianPalette::text_primary()
                                                        } else {
                                                            ObsidianPalette::text_muted()
                                                        })
                                                        .hover(|s| {
                                                            s.text_color(
                                                                ObsidianPalette::text_primary(),
                                                            )
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some(p) =
                                                                    this.project.as_mut()
                                                                {
                                                                    p.ui.sub_pos = val.to_string();
                                                                    if val == "bottom" {
                                                                        p.ui.pos_x = 50.0;
                                                                        p.ui.pos_y = 78.0;
                                                                    } else if val == "middle" {
                                                                        p.ui.pos_x = 50.0;
                                                                        p.ui.pos_y = 50.0;
                                                                    } else if val == "top" {
                                                                        p.ui.pos_x = 50.0;
                                                                        p.ui.pos_y = 14.0;
                                                                    }
                                                                }
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(lbl)
                                                }),
                                            ))
                                            .when(cur_pos == "custom", |box_el| {
                                                let px_val = proj.ui.pos_x.round() as i32;
                                                let py_val = proj.ui.pos_y.round() as i32;
                                                box_el.child(
                                                    div()
                                                        .pt_1()
                                                        .px_1()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_1p5()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.))
                                                                        .text_color(
                                                                            ObsidianPalette::text_muted(),
                                                                        )
                                                                        .child(format!(
                                                                            "X: {px_val}%"
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .gap_1()
                                                                        .child(
                                                                            Button::new("sub-x-left")
                                                                                .ghost()
                                                                                .xsmall()
                                                                                .label("-")
                                                                                .on_click(cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        if let Some(p) =
                                                                                            this.project
                                                                                                .as_mut()
                                                                                        {
                                                                                            p.ui.pos_x =
                                                                                                (p.ui.pos_x - 4.0)
                                                                                                    .max(15.0);
                                                                                        }
                                                                                        cx.notify();
                                                                                    },
                                                                                )),
                                                                        )
                                                                        .child(
                                                                            Button::new("sub-x-right")
                                                                                .ghost()
                                                                                .xsmall()
                                                                                .label("+")
                                                                                .on_click(cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        if let Some(p) =
                                                                                            this.project
                                                                                                .as_mut()
                                                                                        {
                                                                                            p.ui.pos_x =
                                                                                                (p.ui.pos_x + 4.0)
                                                                                                    .min(85.0);
                                                                                        }
                                                                                        cx.notify();
                                                                                    },
                                                                                )),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(11.))
                                                                        .text_color(
                                                                            ObsidianPalette::text_muted(),
                                                                        )
                                                                        .child(format!(
                                                                            "Y: {py_val}%"
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .gap_1()
                                                                        .child(
                                                                            Button::new("sub-y-up")
                                                                                .ghost()
                                                                                .xsmall()
                                                                                .label("-")
                                                                                .on_click(cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        if let Some(p) =
                                                                                            this.project
                                                                                                .as_mut()
                                                                                        {
                                                                                            p.ui.pos_y =
                                                                                                (p.ui.pos_y - 4.0)
                                                                                                    .max(10.0);
                                                                                        }
                                                                                        cx.notify();
                                                                                    },
                                                                                )),
                                                                        )
                                                                        .child(
                                                                            Button::new("sub-y-down")
                                                                                .ghost()
                                                                                .xsmall()
                                                                                .label("+")
                                                                                .on_click(cx.listener(
                                                                                    |this, _, _, cx| {
                                                                                        if let Some(p) =
                                                                                            this.project
                                                                                                .as_mut()
                                                                                        {
                                                                                            p.ui.pos_y =
                                                                                                (p.ui.pos_y + 4.0)
                                                                                                    .min(92.0);
                                                                                        }
                                                                                        cx.notify();
                                                                                    },
                                                                                )),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(10.))
                                                                .text_color(
                                                                    ObsidianPalette::text_muted(),
                                                                )
                                                                .child("Drag subtitle on preview to move freely."),
                                                        ),
                                                )
                                            }),
                                    ),
                            )
                    })
                    .when(self.ai_tab == AiRightTab::Caption, |col| {
                        col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .px_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(ObsidianPalette::text_secondary())
                                                .child("Caption"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(ObsidianPalette::text_muted())
                                                .child(format!("{caption_len} chars")),
                                        ),
                                )
                                .child(
                                    div()
                                        .p_2p5()
                                        .rounded(px(12.))
                                        .bg(rgb(0x101010))
                                        .border_1()
                                        .border_color(rgba(0xffffff12))
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            Input::new(&self.caption_input)
                                                .id("studio-caption-input")
                                                .appearance(false),
                                        )
                                        .child(
                                            div()
                                                .pt_1()
                                                .border_t_1()
                                                .border_color(rgba(0xffffff0a))
                                                .flex()
                                                .justify_end()
                                                .child(
                                                    div()
                                                        .id("btn-copy-caption")
                                                        .p_1()
                                                        .rounded(px(6.))
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .hover(|s| {
                                                            s.bg(rgba(0xffffff12)).text_color(
                                                                ObsidianPalette::text_primary(),
                                                            )
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            let text = this
                                                                .caption_input
                                                                .read(cx)
                                                                .value()
                                                                .to_string();
                                                            cx.write_to_clipboard(
                                                                ClipboardItem::new_string(text),
                                                            );
                                                            cx.emit(ShellEvent::Toast {
                                                                message: "Caption copied."
                                                                    .to_string(),
                                                                is_error: false,
                                                            });
                                                        }))
                                                        .child(
                                                            div()
                                                                .text_size(px(13.))
                                                                .child(IconName::Copy),
                                                        ),
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .px_1()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .child("Title"),
                                )
                                .child(Input::new(&self.title_input).id("studio-title-input")),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .px_1()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .child("Hashtags"),
                                )
                                .child(Input::new(&self.tags_input).id("studio-tags-input")),
                        )
                        .child(
                            div()
                                .id("btn-copy-full-post")
                                .w_full()
                                .h(px(32.))
                                .rounded(px(12.))
                                .bg(rgb(0x1b1b1b))
                                .hover(|s| s.bg(rgb(0x242424)))
                                .border_1()
                                .border_color(rgba(0xffffff12))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_1p5()
                                .text_xs()
                                .font_medium()
                                .text_color(ObsidianPalette::text_primary())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let cap = this.caption_input.read(cx).value().trim().to_string();
                                    let tags = this.tags_input.read(cx).value().trim().to_string();
                                    let full = if tags.is_empty() {
                                        cap
                                    } else if cap.is_empty() {
                                        tags
                                    } else {
                                        format!("{cap}\n\n{tags}")
                                    };
                                    cx.write_to_clipboard(ClipboardItem::new_string(full));
                                    cx.emit(ShellEvent::Toast {
                                        message: "Caption and hashtags copied.".to_string(),
                                        is_error: false,
                                    });
                                }))
                                .child(div().text_size(px(13.)).child(IconName::ClipboardCheck))
                                .child("Copy Caption + Hashtags"),
                        )
                    }),
            )
    }

    fn render_fv_right_panel(
        &self,
        _proj: &StudioProject,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let cur_crop = self
            .current_clip()
            .map(|c| c.crop_ratio.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "original".to_string());
        let cur_speed = self.current_playback_speed();
        let cur_preset = self
            .current_clip()
            .map(|c| c.color.look.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "natural".to_string());
        let cur_vol = self
            .current_clip()
            .and_then(|c| c.segments.first())
            .map(|s| s.volume)
            .unwrap_or(100);

        div()
            .w(px(264.))
            .flex_shrink_0()
            .h_full()
            .p_3()
            .rounded(px(20.))
            .bg(rgb(0x141414))
            .border_1()
            .border_color(rgba(0xffffff0f))
            .flex()
            .flex_col()
            .gap_3()
            // Top Tabs: Basic | Speed | Adjust
            .child(
                div()
                    .pb_2()
                    .border_b_1()
                    .border_color(rgba(0xffffff0f))
                    .flex()
                    .gap_1()
                    .children(
                        [
                            (FvRightTab::Basic, "Basic"),
                            (FvRightTab::Speed, "Speed"),
                            (FvRightTab::Adjust, "Adjust"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (tab, lbl))| {
                            let active = self.fv_tab == tab;
                            div()
                                .id(("fv-tab", i))
                                .flex_1()
                                .h(px(28.))
                                .rounded_full()
                                .bg(if active {
                                    rgb(0x262626)
                                } else {
                                    rgb(0x141414)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_medium()
                                .text_color(if active {
                                    ObsidianPalette::text_primary()
                                } else {
                                    ObsidianPalette::text_secondary()
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.fv_tab = tab;
                                    cx.notify();
                                }))
                                .child(lbl)
                        }),
                    ),
            )
            .child(
                div()
                    .id("studio-fv-right-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3p5()
                    .when(self.fv_tab == FvRightTab::Basic, |col| {
                        col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .px_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(ObsidianPalette::text_secondary())
                                                .child("Aspect Ratio"),
                                        )
                                        .child(
                                            div()
                                                .id("fv-reset-crop")
                                                .text_size(px(11.))
                                                .text_color(ObsidianPalette::text_muted())
                                                .hover(|s| {
                                                    s.text_color(ObsidianPalette::text_primary())
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(c) = this.current_clip_mut() {
                                                        c.crop_ratio = "original".to_string();
                                                    }
                                                    cx.notify();
                                                }))
                                                .child("Reset"),
                                        ),
                                )
                                .child(
                                    div()
                                        .p_1()
                                        .rounded(px(12.))
                                        .bg(rgb(0x101010))
                                        .border_1()
                                        .border_color(rgba(0xffffff0f))
                                        .flex()
                                        .gap(px(2.))
                                        .children(
                                            [
                                                ("original", "Ori"),
                                                ("16:9", "16:9"),
                                                ("9:16", "9:16"),
                                                ("1:1", "1:1"),
                                                ("3:4", "3:4"),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(|(i, (val, lbl))| {
                                                let active = cur_crop == val;
                                                div()
                                                    .id(("fv-crop-chip", i))
                                                    .flex_1()
                                                    .h(px(24.))
                                                    .rounded_full()
                                                    .bg(if active {
                                                        rgb(0x262626)
                                                    } else {
                                                        rgb(0x101010)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(10.5))
                                                    .font_medium()
                                                    .text_color(if active {
                                                        ObsidianPalette::text_primary()
                                                    } else {
                                                        ObsidianPalette::text_muted()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(c) = this.current_clip_mut() {
                                                            c.crop_ratio = val.to_string();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            }),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .pt_2p5()
                                .border_t_1()
                                .border_color(rgba(0xffffff0f))
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .px_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(ObsidianPalette::text_secondary())
                                                .child("Volume"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(ObsidianPalette::text_primary())
                                                .child(format!("{cur_vol}%")),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .children([0, 50, 100, 150].into_iter().enumerate().map(
                                            |(i, v)| {
                                                let active = cur_vol == v;
                                                div()
                                                    .id(("fv-vol-chip", i))
                                                    .flex_1()
                                                    .h(px(26.))
                                                    .rounded_full()
                                                    .bg(if active {
                                                        rgb(0x262626)
                                                    } else {
                                                        rgb(0x101010)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(10.5))
                                                    .text_color(if active {
                                                        ObsidianPalette::text_primary()
                                                    } else {
                                                        ObsidianPalette::text_secondary()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(c) = this.current_clip_mut() {
                                                            for seg in &mut c.segments {
                                                                seg.volume = v;
                                                            }
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(format!("{v}%"))
                                            },
                                        )),
                                ),
                        )
                    })
                    .when(self.fv_tab == FvRightTab::Speed, |col| {
                        col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .px_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(ObsidianPalette::text_secondary())
                                                .child("Clip Speed"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(ObsidianPalette::text_primary())
                                                .child(format!("{cur_speed:.2}x")),
                                        ),
                                )
                                .child(
                                    div()
                                        .p_1()
                                        .rounded(px(12.))
                                        .bg(rgb(0x101010))
                                        .border_1()
                                        .border_color(rgba(0xffffff0f))
                                        .flex()
                                        .gap(px(2.))
                                        .children(
                                            [0.5, 1.0, 1.5, 2.0, 3.0].into_iter().enumerate().map(
                                                |(i, spd)| {
                                                    let active = (cur_speed - spd).abs() < 0.05;
                                                    div()
                                                        .id(("fv-spd-chip", i))
                                                        .flex_1()
                                                        .h(px(26.))
                                                        .rounded_full()
                                                        .bg(if active {
                                                            rgb(0x262626)
                                                        } else {
                                                            rgb(0x101010)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(10.5))
                                                        .text_color(if active {
                                                            ObsidianPalette::text_primary()
                                                        } else {
                                                            ObsidianPalette::text_muted()
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some(c) =
                                                                    this.current_clip_mut()
                                                                {
                                                                    for seg in &mut c.segments {
                                                                        seg.speed = spd;
                                                                    }
                                                                }
                                                                this.restart_playback_if_playing(
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(format!("{spd}x"))
                                                },
                                            ),
                                        ),
                                ),
                        )
                    })
                    .when(self.fv_tab == FvRightTab::Adjust, |col| {
                        let presets = [
                            ("natural", "Natural"),
                            ("warm", "Warm"),
                            ("crisp", "Crisp"),
                            ("cinematic", "Cinema"),
                            ("vivid", "Vivid"),
                            ("bw", "B&W"),
                        ];
                        col.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .px_1()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(ObsidianPalette::text_secondary())
                                                .child("Look"),
                                        )
                                        .child(
                                            div()
                                                .id("fv-reset-color")
                                                .text_size(px(11.))
                                                .text_color(ObsidianPalette::text_muted())
                                                .hover(|s| {
                                                    s.text_color(ObsidianPalette::text_primary())
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(c) = this.current_clip_mut() {
                                                        c.color.look = "natural".to_string();
                                                    }
                                                    cx.notify();
                                                }))
                                                .child("Reset"),
                                        ),
                                )
                                .child(
                                    div()
                                        .p_1p5()
                                        .rounded(px(14.))
                                        .bg(rgb(0x101010))
                                        .border_1()
                                        .border_color(rgba(0xffffff0f))
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .children(presets.into_iter().enumerate().map(
                                            |(i, (val, lbl))| {
                                                let active = cur_preset == val;
                                                div()
                                                    .id(("fv-look-chip", i))
                                                    .w(px(72.))
                                                    .h(px(26.))
                                                    .rounded_full()
                                                    .bg(if active {
                                                        rgb(0x262626)
                                                    } else {
                                                        rgb(0x101010)
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(10.5))
                                                    .text_color(if active {
                                                        ObsidianPalette::text_primary()
                                                    } else {
                                                        ObsidianPalette::text_muted()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(c) = this.current_clip_mut() {
                                                            c.color.look = val.to_string();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lbl)
                                            },
                                        )),
                                ),
                        )
                    }),
            )
    }

    fn render_timeline_panel(
        &self,
        proj: &StudioProject,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let is_fv = proj.mode == "full_video";
        let dur = self.active_clip_duration();
        let (trim_start, trim_end) = self.active_trim_range();
        let start_frac = (trim_start / dur).clamp(0.0, 1.0) as f32;
        let end_frac = (trim_end / dur).clamp(start_frac as f64, 1.0) as f32;
        let play_frac = (self.playhead_sec / dur).clamp(0.0, 1.0) as f32;

        let clip_label = format!("Clip {}", self.selected_clip_idx + 1);
        let filmstrip_img = self
            .current_clip_local_path()
            .and_then(|p| self.filmstrips.get(&p.to_string_lossy().to_string()))
            .cloned();

        // Build evenly spaced time ruler ticks (matching 0s, 5s, 10s, 15s, 20s, 25s, 30s, 34s)
        let tick_step = if dur <= 15.0 {
            2.0
        } else if dur <= 45.0 {
            5.0
        } else if dur <= 120.0 {
            10.0
        } else {
            30.0
        };
        let mut ticks: Vec<(f32, String)> = Vec::new();
        let mut t = 0.0;
        while t < dur - (tick_step * 0.4) {
            ticks.push(((t / dur) as f32, format!("{}s", t.round() as i32)));
            t += tick_step;
        }
        ticks.push((1.0, format!("{}s", dur.round() as i32)));

        let bounds_sink = self.timeline_bounds.clone();
        let bounds_probe = canvas(
            move |bounds, _, _| {
                if let Ok(mut g) = bounds_sink.lock() {
                    *g = Some(bounds);
                }
                bounds
            },
            |_, _, _, _| {},
        )
        .size_full();

        let muted = self.is_audio_muted();

        let timeline_h = if self.attached_music.is_some() {
            196.0
        } else {
            164.0
        };

        div()
            .w_full()
            .h(px(timeline_h))
            .flex_shrink_0()
            .px_5()
            .py_3()
            .rounded(px(20.))
            .bg(rgb(0x141414))
            .border_1()
            .border_color(rgba(0xffffff0f))
            .flex()
            .flex_col()
            .justify_between()
            // Top Transport Row: [Time/Tools] | [|<  ↺  (▶)  ↻  >|] | [🔊]
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    // Left: Full-video split/silence tools + 00:00 - 00:34 range
                    .child(
                        div()
                            .w(px(220.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(is_fv, |row| {
                                row.child(
                                    div()
                                        .id("btn-tl-split")
                                        .w(px(28.))
                                        .h(px(28.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .hover(|s| {
                                            s.bg(rgba(0xffffff10))
                                                .text_color(ObsidianPalette::text_primary())
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.split_at_playhead(cx);
                                        }))
                                        .child(IconName::Scissors),
                                )
                                .child(
                                    div()
                                        .id("btn-tl-silence")
                                        .w(px(28.))
                                        .h(px(28.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(if self.detecting_silence {
                                            ObsidianPalette::accent_text()
                                        } else {
                                            ObsidianPalette::text_secondary()
                                        })
                                        .hover(|s| {
                                            s.bg(rgba(0xffffff10))
                                                .text_color(ObsidianPalette::text_primary())
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.detect_silence(cx);
                                        }))
                                        .child(IconName::AudioWaveform),
                                )
                                .child(div().w(px(1.)).h(px(14.)).bg(rgba(0xffffff1a)))
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .child(format!(
                                        "{} - {}",
                                        format_duration(self.playhead_sec),
                                        format_duration(trim_end)
                                    )),
                            ),
                    )
                    // Center: |<   ↺(-5s)   [ ▶ ]   ↻(+5s)   >|
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .id("btn-seek-start")
                                    .w(px(30.))
                                    .h(px(30.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.seek_to(trim_start, cx);
                                    }))
                                    .child(IconName::SkipBack),
                            )
                            .child(
                                div()
                                    .id("btn-step-back5")
                                    .w(px(30.))
                                    .h(px(30.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.seek_to(this.playhead_sec - 5.0, cx);
                                    }))
                                    .child(IconName::Undo2),
                            )
                            .child(
                                div()
                                    .id("btn-studio-play-circle")
                                    .w(px(36.))
                                    .h(px(36.))
                                    .rounded_full()
                                    .bg(rgb(0xffffff))
                                    .hover(|s| s.bg(rgb(0xe5e5e5)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(rgb(0x0a0a0a))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_play(cx);
                                    }))
                                    .child(if self.playing {
                                        IconName::Pause
                                    } else {
                                        IconName::Play
                                    }),
                            )
                            .child(
                                div()
                                    .id("btn-step-fwd5")
                                    .w(px(30.))
                                    .h(px(30.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.seek_to(this.playhead_sec + 5.0, cx);
                                    }))
                                    .child(IconName::Redo2),
                            )
                            .child(
                                div()
                                    .id("btn-seek-end")
                                    .w(px(30.))
                                    .h(px(30.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.seek_to(trim_end, cx);
                                    }))
                                    .child(IconName::SkipForward),
                            ),
                    )
                    // Right: Preview speaker mute toggle
                    .child(
                        div()
                            .w(px(220.))
                            .flex()
                            .justify_end()
                            .child(
                                div()
                                    .id("btn-tl-mute")
                                    .w(px(28.))
                                    .h(px(28.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if muted {
                                        ObsidianPalette::danger_text()
                                    } else {
                                        ObsidianPalette::text_secondary()
                                    })
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.preview_muted = !this.preview_muted;
                                        this.restart_playback_if_playing(cx);
                                        cx.notify();
                                    }))
                                    .child(if muted {
                                        IconName::VolumeX
                                    } else {
                                        IconName::Volume2
                                    }),
                            ),
                    ),
            )
            // Bottom Filmstrip Track Area (Left Camera Icon | Ruler + Filmstrip + Playhead | Right Reset)
            .child(
                div()
                    .w_full()
                    .pt_2()
                    .flex()
                    .items_stretch()
                    .gap_3()
                    // Left icon rail
                    .child(
                        div()
                            .w(px(20.))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(div().h(px(18.)))
                            .child(
                                div()
                                    .h(px(46.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(ObsidianPalette::text_muted())
                                    .child(IconName::Video),
                            ),
                    )
                    // Center Track (Ruler + White-bordered Filmstrip Clip + Playhead Pin)
                    .child(
                        div()
                            .id("studio-filmstrip-track-area")
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                    this.handle_timeline_pointer_down(ev, cx);
                                }),
                            )
                            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                                this.handle_timeline_pointer_move(ev, cx);
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.handle_timeline_pointer_up(cx);
                                }),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.handle_timeline_pointer_up(cx);
                                }),
                            )
                            // Bounds probe overlay
                            .child(div().absolute().inset_0().child(bounds_probe))
                            // Time Ruler with subtle tick marks
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(20.))
                                    .border_b_1()
                                    .border_color(rgba(0xffffff14))
                                    .children(ticks.into_iter().map(|(frac, lbl)| {
                                        let is_last = frac >= 0.99;
                                        div()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .when(!is_last, |d| d.left(gpui_kit::relative(frac)))
                                            .when(is_last, |d| d.right_0())
                                            .flex()
                                            .flex_col()
                                            .justify_between()
                                            .when(is_last, |d| d.items_end())
                                            .child(
                                                div()
                                                    .text_size(px(9.5))
                                                    .text_color(ObsidianPalette::text_muted())
                                                    .child(lbl),
                                            )
                                            .child(
                                                div()
                                                    .w(px(1.))
                                                    .h(px(4.))
                                                    .bg(rgba(0xffffff30)),
                                            )
                                    })),
                            )
                            // Filmstrip Video Track
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .h(px(46.))
                                    .rounded(px(11.))
                                    .bg(rgb(0x0e0e0e))
                                    .border_1()
                                    .border_color(rgba(0xffffff0a))
                                    // Active white-bordered trimmed clip segment with real filmstrip frames
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(1.))
                                            .bottom(px(1.))
                                            .left(gpui_kit::relative(start_frac))
                                            .right(gpui_kit::relative((1.0 - end_frac).max(0.0)))
                                            .rounded(px(10.))
                                            .bg(rgb(0x1a1a1a))
                                            .border_2()
                                            .border_color(rgb(0xffffff))
                                            .overflow_hidden()
                                            // Real horizontal filmstrip image
                                            .when_some(filmstrip_img, |seg, img_handle| {
                                                seg.child(
                                                    img(ImageSource::Render(img_handle))
                                                        .absolute()
                                                        .inset_0()
                                                        .size_full()
                                                        .opacity(0.78)
                                                        .object_fit(ObjectFit::Fill),
                                                )
                                            })
                                            // Left grab handle + Clip label
                                            .child(
                                                div()
                                                    .absolute()
                                                    .left_0()
                                                    .top_0()
                                                    .bottom_0()
                                                    .px_2()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .w(px(3.))
                                                            .h(px(18.))
                                                            .rounded_full()
                                                            .bg(rgb(0xffffff)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .font_semibold()
                                                            .text_color(rgb(0xffffff))
                                                            .child(clip_label),
                                                    ),
                                            )
                                            // Right duration + grab handle
                                            .child(
                                                div()
                                                    .absolute()
                                                    .right_0()
                                                    .top_0()
                                                    .bottom_0()
                                                    .px_2()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .font_medium()
                                                            .text_color(rgb(0xffffff))
                                                            .child(format_duration(
                                                                (trim_end - trim_start).max(0.0),
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(px(3.))
                                                            .h(px(18.))
                                                            .rounded_full()
                                                            .bg(rgb(0xffffff)),
                                                    ),
                                            ),
                                    ),
                            )
                            // Optional Music Track Row (shown when Add Music / Extract from Video is attached)
                            .when_some(self.attached_music.clone(), |col, music| {
                                col.child(
                                    div()
                                        .w_full()
                                        .h(px(30.))
                                        .px_2p5()
                                        .rounded(px(9.))
                                        .bg(rgb(0x171717))
                                        .border_1()
                                        .border_color(rgba(0xffffff28))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .child(IconName::Music),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .font_medium()
                                                        .text_color(ObsidianPalette::text_primary())
                                                        .truncate()
                                                        .child(music.filename),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .id("music-vol-down")
                                                        .px_1()
                                                        .text_size(px(11.))
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .hover(|s| {
                                                            s.text_color(
                                                                ObsidianPalette::text_primary(),
                                                            )
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(ref mut m) =
                                                                this.attached_music
                                                            {
                                                                m.volume = (m.volume - 10).max(0);
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child("-"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(10.5))
                                                        .text_color(ObsidianPalette::text_primary())
                                                        .child(format!("{}%", music.volume)),
                                                )
                                                .child(
                                                    div()
                                                        .id("music-vol-up")
                                                        .px_1()
                                                        .text_size(px(11.))
                                                        .text_color(ObsidianPalette::text_secondary())
                                                        .hover(|s| {
                                                            s.text_color(
                                                                ObsidianPalette::text_primary(),
                                                            )
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(ref mut m) =
                                                                this.attached_music
                                                            {
                                                                m.volume = (m.volume + 10).min(100);
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child("+"),
                                                )
                                                .child(
                                                    div()
                                                        .id("music-remove")
                                                        .p_0p5()
                                                        .text_size(px(12.))
                                                        .text_color(ObsidianPalette::text_muted())
                                                        .hover(|s| {
                                                            s.text_color(
                                                                ObsidianPalette::danger_text(),
                                                            )
                                                        })
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.attached_music = None;
                                                            cx.notify();
                                                        }))
                                                        .child(IconName::Trash),
                                                ),
                                        ),
                                )
                            })
                            // Crisp white playhead line + top dot
                            .child(
                                div()
                                    .absolute()
                                    .top(px(4.))
                                    .bottom(px(0.))
                                    .left(gpui_kit::relative(play_frac))
                                    .w(px(2.))
                                    .bg(rgb(0xffffff))
                                    .child(
                                        div()
                                            .absolute()
                                            .top(px(-3.))
                                            .left(px(-3.5))
                                            .w(px(9.))
                                            .h(px(9.))
                                            .rounded_full()
                                            .bg(rgb(0xffffff)),
                                    ),
                            ),
                    )
                    // Right action rail: Reset link
                    .child(
                        div()
                            .w(px(44.))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(div().h(px(18.)))
                            .child(
                                div()
                                    .id("btn-tl-reset")
                                    .h(px(46.))
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .text_size(px(11.))
                                    .font_medium()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reset_trim(cx);
                                    }))
                                    .child("Reset"),
                            ),
                    ),
            )
    }
}

impl Render for StudioView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for stale in self.stale_images.drain(..) {
            let _ = window.drop_image(stale);
        }

        // Sync editable inputs when project loads or playhead crosses cues
        if self.project.is_some() {
            if self.needs_meta_sync {
                self.needs_meta_sync = false;
                self.sync_clip_inputs(window, cx);
            } else {
                self.sync_active_cue_input(window, cx, false);
            }
        }

        let Some(proj) = self.project.clone() else {
            return div()
                .size_full()
                .bg(rgb(0x0a0a0a))
                .p_8()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .child(
                    div()
                        .text_base()
                        .font_semibold()
                        .text_color(ObsidianPalette::text_primary())
                        .child(if self.loading {
                            "Loading Studio project..."
                        } else {
                            "No Studio project open"
                        }),
                )
                .when_some(self.error.clone(), |el, err| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(ObsidianPalette::danger_text())
                            .child(err),
                    )
                })
                .child(
                    Button::new("studio-back-vault")
                        .ghost()
                        .small()
                        .label("Back to Workspace")
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(ShellEvent::Navigate(ActiveRoute::Vault));
                        })),
                )
                .into_any_element();
        };

        let active_sub_style = proj.ui.sub_style.clone();
        let show_sub = !Self::is_sub_style_off(&active_sub_style);
        let active_cue_info: Option<(String, f64)> = if show_sub {
            self.current_clip()
                .and_then(|c| active_cue_at(&c.cues, self.playhead_sec))
                .map(|c| {
                    let span = (c.end - c.start).max(0.05);
                    let progress = ((self.playhead_sec - c.start) / span).clamp(0.0, 0.9999);
                    (c.text.clone(), progress)
                })
        } else {
            None
        };

        let sub_font_px = match proj.ui.sub_size.as_str() {
            "small" => 13.0,
            "large" => 20.0,
            "custom" => 16.0 * (proj.ui.custom_scale as f32 / 100.0),
            _ => 16.0,
        };
        let sub_pos_x_frac = match proj.ui.sub_pos.as_str() {
            "custom" => (proj.ui.pos_x as f32 / 100.0).clamp(0.15, 0.85),
            _ => 0.50,
        };
        let sub_pos_y_frac = match proj.ui.sub_pos.as_str() {
            "top" => 0.14,
            "middle" => 0.50,
            "custom" => (proj.ui.pos_y as f32 / 100.0).clamp(0.10, 0.92),
            _ => 0.78,
        };

        // Compute exact fitted preview frame dimensions matching the actual video aspect ratio
        // so 9:16 vertical clips stay crisply vertical with rounded corners and zero wide black box.
        let video_aspect = self.current_video_aspect(&proj);
        let vp_size = window.viewport_size();
        let stage_inner_now = self.stage_inner_bounds.lock().ok().and_then(|g| *g);
        let (avail_w, avail_h) = if let Some(sb) = stage_inner_now {
            (
                (f32::from(sb.size.width) - 28.0).max(120.0),
                (f32::from(sb.size.height) - 28.0).max(160.0),
            )
        } else {
            let side_w = if self.stage_expanded { 0.0 } else { 228.0 + 264.0 + 24.0 };
            (
                (f32::from(vp_size.width) - 32.0 - side_w - 28.0).max(160.0),
                (f32::from(vp_size.height) - 288.0 - 28.0).max(180.0),
            )
        };
        let (fit_w, fit_h) = if (avail_w / avail_h) > video_aspect {
            let h = avail_h.round().max(120.0);
            let w = (h * video_aspect).round().max(96.0);
            (w, h)
        } else {
            let w = avail_w.round().max(120.0);
            let h = (w / video_aspect).round().max(96.0);
            (w, h)
        };

        let stage_outer_sink = self.stage_inner_bounds.clone();
        let stage_outer_probe = canvas(
            move |bounds, _, _| {
                if let Ok(mut g) = stage_outer_sink.lock() {
                    *g = Some(bounds);
                }
                bounds
            },
            |_, _, _, _| {},
        )
        .size_full();

        let frame_bounds_now = self.media_frame_bounds.lock().ok().and_then(|g| *g);
        let stage_bounds_sink = self.media_frame_bounds.clone();
        let stage_bounds_probe = canvas(
            move |bounds, _, _| {
                if let Ok(mut g) = stage_bounds_sink.lock() {
                    *g = Some(bounds);
                }
                bounds
            },
            |_, _, _, _| {},
        )
        .size_full();
        let is_dragging_sub = self.subtitle_drag.map(|(_, _, d)| d).unwrap_or(false);
        let snap_v = self.snap_v_visible;
        let snap_h = self.snap_h_visible;
        let back_pid = proj.project_id.clone();
        let stage_muted = self.is_audio_muted();

        let left_panel = if !self.stage_expanded {
            Some(self.render_left_panel(&proj, cx))
        } else {
            None
        };
        let right_panel = if !self.stage_expanded {
            Some(self.render_right_panel(&proj, cx))
        } else {
            None
        };
        let timeline_panel = self.render_timeline_panel(&proj, cx);

        div()
            .size_full()
            .bg(rgb(0x0a0a0a))
            .p_3()
            .flex()
            .flex_col()
            .gap_2p5()
            // TOP HEADER BAR: < Back / Workspace Name      [↓] [Export]
            .child(
                div()
                    .h(px(36.))
                    .px_1()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .id("btn-studio-back")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.stop_player_inner();
                                        cx.emit(ShellEvent::OpenVaultDetail(back_pid.clone()));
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
                                    .font_medium()
                                    .text_color(ObsidianPalette::text_primary())
                                    .truncate()
                                    .child(proj.workspace_name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(
                                div()
                                    .id("btn-studio-download")
                                    .w(px(30.))
                                    .h(px(30.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.download_current_clip_mp4(cx);
                                    }))
                                    .child(IconName::Download),
                            )
                            .child(
                                div()
                                    .id("btn-studio-export")
                                    .h(px(28.))
                                    .px_3p5()
                                    .rounded_full()
                                    .bg(rgb(0xffffff))
                                    .hover(|s| s.bg(rgb(0xe5e5e5)))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.5))
                                    .font_semibold()
                                    .text_color(rgb(0x0a0a0a))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.start_export(cx);
                                    }))
                                    .child(if self.saving { "Starting..." } else { "Export" }),
                            ),
                    ),
            )
            // Export progress banner (only when active/done)
            .when_some(self.export_job.clone(), |root, job| {
                root.child(
                    div()
                        .px_4()
                        .py_2()
                        .rounded(px(14.))
                        .bg(rgb(0x161618))
                        .border_1()
                        .border_color(rgba(0xffffff18))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_medium()
                                                .text_color(ObsidianPalette::text_primary())
                                                .child(
                                                    job.stage
                                                        .clone()
                                                        .unwrap_or_else(|| job.status.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_color(ObsidianPalette::text_secondary())
                                                .child(format!("{}%", job.progress.round() as i32)),
                                        ),
                                )
                                .child(
                                    Progress::new("studio-export-progress")
                                        .value(job.progress.clamp(0.0, 100.0) as f32),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .when(!job.is_done() && !job.is_failed(), |row| {
                                    row.child(
                                        Button::new("btn-cancel-export")
                                            .danger()
                                            .xsmall()
                                            .label("Cancel")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cancel_export(cx);
                                            })),
                                    )
                                })
                                .when(job.is_done() && job.download_url.is_some(), |row| {
                                    row.child(
                                        Button::new("btn-save-export")
                                            .primary()
                                            .xsmall()
                                            .label("Save MP4")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_exported_file(cx);
                                            })),
                                    )
                                })
                                .child(
                                    div()
                                        .id("btn-dismiss-export")
                                        .text_color(ObsidianPalette::text_muted())
                                        .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.export_job = None;
                                            cx.notify();
                                        }))
                                        .child(IconName::X),
                                ),
                        ),
                )
            })
            // MIDDLE 3-COLUMN LAYOUT: Left Box | Center Stage | Right Box
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .gap_3()
                    .when_some(left_panel, |row, p| row.child(p))
                    // CENTER: Video Preview Stage (supports free subtitle dragging + golden snap guides)
                    .child(
                        div()
                            .id("studio-stage-section")
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .p_3p5()
                            .rounded(px(22.))
                            .bg(rgb(0x101010))
                            .border_1()
                            .border_color(rgba(0xffffff0f))
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                                this.handle_stage_mouse_move(ev, cx);
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.handle_stage_mouse_up(cx);
                                }),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.handle_stage_mouse_up(cx);
                                }),
                            )
                            // Stage outer bounds probe for exact aspect-ratio fitting
                            .child(div().absolute().inset_0().child(stage_outer_probe))
                            // Top-right Fullsize preview toggle
                            .child(
                                div()
                                    .id("btn-stage-expand")
                                    .absolute()
                                    .top_3()
                                    .right_3()
                                    .w(px(30.))
                                    .h(px(30.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stage_expanded = !this.stage_expanded;
                                        if let Ok(mut g) = this.stage_inner_bounds.lock() {
                                            *g = None;
                                        }
                                        cx.notify();
                                    }))
                                    .child(if self.stage_expanded {
                                        IconName::Minimize
                                    } else {
                                        IconName::Maximize
                                    }),
                            )
                            // Floating mini Play + Mute controls when stage is expanded
                            .when(self.stage_expanded, |stage_wrap| {
                                stage_wrap.child(
                                    div()
                                        .absolute()
                                        .bottom_4()
                                        .right_4()
                                        .p_1p5()
                                        .rounded_full()
                                        .bg(rgba(0x141414dc))
                                        .border_1()
                                        .border_color(rgba(0xffffff1a))
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .id("btn-expanded-play")
                                                .w(px(30.))
                                                .h(px(30.))
                                                .rounded_full()
                                                .bg(rgb(0xffffff))
                                                .text_color(rgb(0x0a0a0a))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_play(cx);
                                                }))
                                                .child(if self.playing {
                                                    IconName::Pause
                                                } else {
                                                    IconName::Play
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id("btn-expanded-mute")
                                                .w(px(30.))
                                                .h(px(30.))
                                                .rounded_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(if stage_muted {
                                                    ObsidianPalette::danger_text()
                                                } else {
                                                    ObsidianPalette::text_primary()
                                                })
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.preview_muted = !this.preview_muted;
                                                    this.restart_playback_if_playing(cx);
                                                    cx.notify();
                                                }))
                                                .child(if stage_muted {
                                                    IconName::VolumeX
                                                } else {
                                                    IconName::Volume2
                                                }),
                                        ),
                                )
                            })
                            // Rounded Video Frame Box (exact aspect-ratio fitted, clickable to Play/Pause)
                            .child(
                                div()
                                    .id("studio-media-frame")
                                    .relative()
                                    .w(px(fit_w))
                                    .h(px(fit_h))
                                    .rounded(px(14.))
                                    .bg(rgb(0x000000))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.suppress_stage_click {
                                            this.suppress_stage_click = false;
                                            return;
                                        }
                                        this.toggle_play(cx);
                                    }))
                                    .when_some(self.frame_image.clone(), |stage, img_handle| {
                                        stage.child(
                                            img(ImageSource::Render(img_handle))
                                                .w(px(fit_w))
                                                .h(px(fit_h))
                                                .object_fit(ObjectFit::Cover),
                                        )
                                    })
                                    .when(self.frame_image.is_none(), |stage| {
                                        stage.child(
                                            div()
                                                .px_8()
                                                .text_xs()
                                                .text_color(ObsidianPalette::text_secondary())
                                                .child(
                                                    self.frame_error
                                                        .clone()
                                                        .unwrap_or_else(|| {
                                                            if self.frame_loading {
                                                                "Decoding preview frame..."
                                                                    .to_string()
                                                            } else {
                                                                "Select a clip to preview"
                                                                    .to_string()
                                                            }
                                                        }),
                                                ),
                                        )
                                    })
                                    // Zero-overhead bounds probe for exact drag coordinate math
                                    .child(div().absolute().inset_0().child(stage_bounds_probe))
                                    // Magnetic Golden Center Snap Guides (matching studio.html #ffd54f)
                                    .when(snap_v, |stage| {
                                        stage.child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left(gpui_kit::relative(0.5))
                                                .w(px(1.5))
                                                .bg(rgba(0xffd54feb)),
                                        )
                                    })
                                    .when(snap_h, |stage| {
                                        stage.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .right_0()
                                                .top(gpui_kit::relative(0.5))
                                                .h(px(1.5))
                                                .bg(rgba(0xffd54feb)),
                                        )
                                    })
                                    // Live Draggable Subtitle Overlay (5 curated styles, word-by-word Pulse/Neon, auto-Custom on drag)
                                    .when_some(active_cue_info, |stage, (cue_text, cue_progress)| {
                                        let (fw, fh) = if let Some(b) = frame_bounds_now {
                                            (
                                                f32::from(b.size.width).max(120.0),
                                                f32::from(b.size.height).max(160.0),
                                            )
                                        } else {
                                            (fit_w, fit_h)
                                        };
                                        let box_w = (fw * 0.90).max(100.0);
                                        let left = (fw * sub_pos_x_frac - box_w * 0.5)
                                            .clamp(4.0, (fw - box_w - 4.0).max(4.0));
                                        let top = (fh * sub_pos_y_frac - sub_font_px * 1.15)
                                            .clamp(6.0, (fh - sub_font_px * 2.5).max(6.0));

                                        let style_id = active_sub_style.as_str();
                                        let uppercase = matches!(style_id, "pulse" | "neon");
                                        let display_raw = if uppercase {
                                            cue_text.to_uppercase()
                                        } else {
                                            cue_text
                                        };
                                        let lines = Self::split_balanced_two_lines(&display_raw);
                                        let second_half = cue_progress >= 0.5;
                                        let single_line = lines.len() <= 1;

                                        let inner_content = if matches!(style_id, "pulse" | "neon") {
                                            // Word-by-word viral highlight with crisp real stroke & ZERO muddy dark box
                                            let all_words: Vec<&str> = lines
                                                .iter()
                                                .flat_map(|ln| ln.split_whitespace())
                                                .collect();
                                            let active_word =
                                                Self::active_word_index(&all_words, cue_progress);

                                            let mut word_cursor = 0usize;
                                            let mut line_rows: Vec<gpui_kit::AnyElement> = Vec::new();
                                            for ln in &lines {
                                                let mut word_els: Vec<gpui_kit::AnyElement> =
                                                    Vec::new();
                                                for w in ln.split_whitespace() {
                                                    let is_active = word_cursor == active_word;
                                                    word_cursor += 1;
                                                    let el = if style_id == "pulse" {
                                                        Self::render_stroked_word(
                                                            w,
                                                            if is_active {
                                                                sub_font_px * 1.12
                                                            } else {
                                                                sub_font_px * 1.02
                                                            },
                                                            if is_active {
                                                                rgba(0xffe135ff)
                                                            } else {
                                                                rgba(0xffffffff)
                                                            },
                                                            rgba(0x000000f0),
                                                            None,
                                                            1.45,
                                                        )
                                                    } else {
                                                        // Neon: electric glowing mint-emerald active word + crisp dark outline
                                                        Self::render_stroked_word(
                                                            w,
                                                            if is_active {
                                                                sub_font_px * 1.08
                                                            } else {
                                                                sub_font_px * 1.0
                                                            },
                                                            if is_active {
                                                                rgba(0x6ee7b7ff)
                                                            } else {
                                                                rgba(0xffffffff)
                                                            },
                                                            if is_active {
                                                                rgba(0x062e22f0)
                                                            } else {
                                                                rgba(0x000000e6)
                                                            },
                                                            if is_active {
                                                                Some(rgba(0x34d39958))
                                                            } else {
                                                                None
                                                            },
                                                            1.2,
                                                        )
                                                    };
                                                    word_els.push(el.into_any_element());
                                                }
                                                line_rows.push(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .items_baseline()
                                                        .justify_center()
                                                        .gap_x(px(5.5))
                                                        .children(word_els)
                                                        .into_any_element(),
                                                );
                                            }

                                            div()
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap(px(2.))
                                                .children(line_rows)
                                        } else {
                                            let rendered_lines: Vec<gpui_kit::AnyElement> = lines
                                                .into_iter()
                                                .enumerate()
                                                .map(|(line_idx, line_str)| {
                                                    let active_line = single_line
                                                        || (line_idx == 0 && !second_half)
                                                        || (line_idx == 1 && second_half);
                                                    match style_id {
                                                        "box" => div()
                                                            .text_center()
                                                            .text_size(px(sub_font_px * 0.96))
                                                            .line_height(px(sub_font_px * 1.25))
                                                            .font_bold()
                                                            .text_color(if active_line {
                                                                rgb(0xffffff)
                                                            } else {
                                                                rgba(0xffffffc8)
                                                            })
                                                            .child(line_str)
                                                            .into_any_element(),
                                                        "editorial" => div()
                                                            .relative()
                                                            .child(
                                                                div()
                                                                    .absolute()
                                                                    .left(px(1.))
                                                                    .top(px(1.5))
                                                                    .w_full()
                                                                    .text_center()
                                                                    .text_size(px(sub_font_px))
                                                                    .line_height(px(sub_font_px * 1.28))
                                                                    .italic()
                                                                    .font_medium()
                                                                    .text_color(rgba(0x000000b0))
                                                                    .child(line_str.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .relative()
                                                                    .w_full()
                                                                    .text_center()
                                                                    .text_size(px(sub_font_px))
                                                                    .line_height(px(sub_font_px * 1.28))
                                                                    .italic()
                                                                    .font_medium()
                                                                    .text_color(if active_line {
                                                                        rgb(0xf5efe2)
                                                                    } else {
                                                                        rgba(0xf5efe2b8)
                                                                    })
                                                                    .child(line_str),
                                                            )
                                                            .into_any_element(),
                                                        _ => {
                                                            // Selene: clean white weight contrast with subtle shadow
                                                            let shadow = div()
                                                                .absolute()
                                                                .left(px(1.))
                                                                .top(px(1.5))
                                                                .w_full()
                                                                .text_center()
                                                                .text_size(px(sub_font_px))
                                                                .line_height(px(sub_font_px * 1.25))
                                                                .text_color(rgba(0x000000b8));
                                                            let shadow = if active_line {
                                                                shadow.font_bold()
                                                            } else {
                                                                shadow.font_normal()
                                                            };
                                                            let fg = div()
                                                                .relative()
                                                                .w_full()
                                                                .text_center()
                                                                .text_size(px(sub_font_px))
                                                                .line_height(px(sub_font_px * 1.25));
                                                            let fg = if active_line {
                                                                fg.font_bold().text_color(rgb(0xffffff))
                                                            } else {
                                                                fg.font_normal()
                                                                    .text_color(rgba(0xffffffd8))
                                                            };
                                                            div()
                                                                .relative()
                                                                .child(shadow.child(line_str.clone()))
                                                                .child(fg.child(line_str))
                                                                .into_any_element()
                                                        }
                                                    }
                                                })
                                                .collect();

                                            if style_id == "box" {
                                                div()
                                                    .px_3()
                                                    .py_1p5()
                                                    .rounded(px(8.))
                                                    .bg(rgba(0x000000be))
                                                    .border_1()
                                                    .border_color(rgba(0xffffff1a))
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .children(rendered_lines)
                                            } else {
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .children(rendered_lines)
                                            }
                                        };

                                        stage.child(
                                            div()
                                                .id("studio-draggable-subtitle")
                                                .absolute()
                                                .left(px(left))
                                                .top(px(top))
                                                .w(px(box_w))
                                                .px_1()
                                                .py(px(2.))
                                                .rounded(px(6.))
                                                .border_1()
                                                .border_color(if is_dragging_sub {
                                                    rgba(0xffffff66)
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .hover(|s| s.border_color(rgba(0xffffff55)))
                                                .cursor_grab()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.handle_subtitle_mouse_down(ev, cx);
                                                    }),
                                                )
                                                .flex()
                                                .justify_center()
                                                .child(inner_content),
                                        )
                                    }),
                            ),
                    )
                    .when_some(right_panel, |row, p| row.child(p)),
            )
            // BOTTOM FULL-WIDTH ROUNDED TIMELINE CARD
            .child(timeline_panel)
            .into_any_element()
    }
}
