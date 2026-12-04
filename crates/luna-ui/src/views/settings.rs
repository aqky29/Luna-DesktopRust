use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::StyledExt as _;
use gpui_kit::{
    Animation, AnimationExt as _, Context, Entity, EventEmitter, IntoElement, MouseButton,
    ParentElement, Render, SharedString, Styled, Transformation, Window, deferred, div, percentage,
    prelude::*, px, rgb, rgba, svg,
};
use luna_core::{AppSettings, SettingsUpdateRequest, StorageStats, format_bytes};

use crate::state::{ActiveRoute, SharedRuntime, ShellEvent};
use crate::theme::ObsidianPalette;

const MENU_PAD: f32 = 4.0;
const MENU_HEADER_H: f32 = 24.0;
const MENU_ITEM_H: f32 = 30.0;
const MENU_ITEM_GAP: f32 = 2.0;
const MENU_STEP: f32 = MENU_ITEM_H + MENU_ITEM_GAP;
const GLIDE_DURATION_MS: u64 = 220;
const POPOVER_DURATION_MS: u64 = 160;
const CHEVRON_DURATION_MS: u64 = 180;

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
enum SettingsMenu {
    None,
    LlmProvider,
    TranscribeProvider,
    ClipLanguage,
}

pub struct SettingsView {
    runtime: SharedRuntime,
    loading: bool,
    saving: bool,
    checking_updates: bool,
    checking_system: bool,
    testing_provider: Option<String>,
    key_test_status: HashMap<String, (bool, String)>,
    error: Option<String>,
    settings: AppSettings,
    storage_stats: StorageStats,

    llm_provider: String,
    transcribe_provider: String,
    clip_language: String,

    open_menu: SettingsMenu,
    prev_open_menu: SettingsMenu,
    menu_anim_gen: u64,
    hover_from_idx: f32,
    hover_to_idx: f32,
    hover_anim_gen: u64,
    hover_started_at: Instant,

    gemini_key_input: Entity<InputState>,
    openai_key_input: Entity<InputState>,
    openai_url_input: Entity<InputState>,
    openai_model_input: Entity<InputState>,
    groq_key_input: Entity<InputState>,
    elevenlabs_key_input: Entity<InputState>,
    storage_dir_input: Entity<InputState>,
}

impl EventEmitter<ShellEvent> for SettingsView {}

impl SettingsView {
    pub fn new(runtime: SharedRuntime, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            runtime,
            loading: false,
            saving: false,
            checking_updates: false,
            checking_system: false,
            testing_provider: None,
            key_test_status: HashMap::new(),
            error: None,
            settings: AppSettings::default(),
            storage_stats: StorageStats::default(),
            llm_provider: String::new(),
            transcribe_provider: "groq".to_string(),
            clip_language: "id".to_string(),
            open_menu: SettingsMenu::None,
            prev_open_menu: SettingsMenu::None,
            menu_anim_gen: 0,
            hover_from_idx: 0.0,
            hover_to_idx: 0.0,
            hover_anim_gen: 0,
            hover_started_at: Instant::now(),
            gemini_key_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Enter your Gemini API key...")
                    .masked(true)
            }),
            openai_key_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Enter your API key...")
                    .masked(true)
            }),
            openai_url_input: cx.new(|cx| {
                InputState::new(window, cx).placeholder("https://api.openai.com/v1")
            }),
            openai_model_input: cx.new(|cx| InputState::new(window, cx).placeholder("gpt-4o-mini")),
            groq_key_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Enter your Groq API key...")
                    .masked(true)
            }),
            elevenlabs_key_input: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Enter your ElevenLabs API key...")
                    .masked(true)
            }),
            storage_dir_input: cx.new(|cx| {
                InputState::new(window, cx).placeholder("Example: D:\\Luna-Media")
            }),
        }
    }

    fn current_visual_hover_idx(&self) -> f32 {
        let elapsed_ms = self.hover_started_at.elapsed().as_secs_f32() * 1000.0;
        let t = (elapsed_ms / GLIDE_DURATION_MS as f32).clamp(0.0, 1.0);
        self.hover_from_idx + (self.hover_to_idx - self.hover_from_idx) * ease_out_quart(t)
    }

    fn active_idx_for_menu(&self, menu: SettingsMenu) -> usize {
        match menu {
            SettingsMenu::LlmProvider => match self.llm_provider.as_str() {
                "openai" => 1,
                "gemini" => 2,
                _ => 0,
            },
            SettingsMenu::TranscribeProvider => match self.transcribe_provider.as_str() {
                "gemini" => 1,
                "elevenlabs" => 2,
                "whisper" => 3,
                _ => 0,
            },
            SettingsMenu::ClipLanguage => usize::from(self.clip_language == "en"),
            SettingsMenu::None => 0,
        }
    }

    fn glide_hover_to(&mut self, idx: usize, cx: &mut Context<Self>) {
        let target = idx as f32;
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
        if self.open_menu != SettingsMenu::None {
            self.prev_open_menu = self.open_menu;
            self.open_menu = SettingsMenu::None;
            self.menu_anim_gen = self.menu_anim_gen.wrapping_add(1);
            cx.notify();
        }
    }

    fn toggle_menu(&mut self, menu: SettingsMenu, cx: &mut Context<Self>) {
        self.prev_open_menu = self.open_menu;
        if self.open_menu == menu {
            self.open_menu = SettingsMenu::None;
        } else {
            self.open_menu = menu;
            let idx = self.active_idx_for_menu(menu) as f32;
            self.hover_from_idx = idx;
            self.hover_to_idx = idx;
            self.hover_started_at = Instant::now();
        }
        self.menu_anim_gen = self.menu_anim_gen.wrapping_add(1);
        cx.notify();
    }

    fn llm_label(&self) -> &'static str {
        match self.llm_provider.as_str() {
            "openai" => "OpenAI-compatible",
            "gemini" => "Gemini",
            _ => "Auto",
        }
    }

    fn transcribe_label(&self) -> &'static str {
        match self.transcribe_provider.as_str() {
            "gemini" => "Gemini",
            "elevenlabs" => "ElevenLabs Scribe",
            "whisper" => "Local Whisper",
            _ => "Groq Whisper",
        }
    }

    fn clip_lang_label(&self) -> &'static str {
        if self.clip_language == "en" {
            "English"
        } else {
            "Indonesian"
        }
    }

    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_with_handle(window.window_handle(), cx);
    }

    fn refresh_with_handle(
        &mut self,
        window_handle: gpui_kit::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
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
        let openai_url_input = self.openai_url_input.clone();
        let openai_model_input = self.openai_model_input.clone();
        let storage_dir_input = self.storage_dir_input.clone();

        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    let settings = api.get_settings().await?;
                    let stats = api
                        .list_vault_projects()
                        .await
                        .ok()
                        .map(|v| v.stats)
                        .unwrap_or_default();
                    Ok::<_, anyhow::Error>((settings, stats))
                })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                match res {
                    Ok(Ok((data, stats))) => {
                        if !data.storage_dir.is_empty() {
                            runtime.set_storage_root(data.storage_dir.clone());
                        }
                        view.llm_provider = data.llm_provider.clone();
                        view.transcribe_provider = data.transcribe_provider.clone();
                        view.clip_language = if data.clip_language.is_empty() {
                            "id".to_string()
                        } else {
                            data.clip_language.clone()
                        };
                        let url_val = data.openai_base_url.clone();
                        let model_val = data.openai_model.clone();
                        let storage_val = data.storage_dir.clone();
                        let _ = cx.update_window(window_handle, |_, win, cx| {
                            openai_url_input.update(cx, |s, cx| s.set_value(url_val, win, cx));
                            openai_model_input.update(cx, |s, cx| s.set_value(model_val, win, cx));
                            storage_dir_input.update(cx, |s, cx| s.set_value(storage_val, win, cx));
                        });
                        view.settings = data;
                        view.storage_stats = stats;
                        view.error = None;
                    }
                    Ok(Err(err)) => {
                        view.error = Some(err.to_string());
                    }
                    Err(err) => {
                        view.error = Some(format!("Failed to load settings: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_quick_pref(&mut self, req: SettingsUpdateRequest, label: &'static str, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio.spawn(async move { api.save_settings(&req).await }).await;
            let _ = this.update(cx, |_, cx| {
                match res {
                    Ok(Ok(_)) => cx.emit(ShellEvent::Toast {
                        message: format!("{label} updated."),
                        is_error: false,
                    }),
                    Ok(Err(err)) => cx.emit(ShellEvent::Toast {
                        message: format!("Could not save {label}: {err}"),
                        is_error: true,
                    }),
                    Err(_) => {}
                }
            });
        })
        .detach();
    }

    fn save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };

        let non_empty = |val: String| {
            let trimmed = val.trim().to_string();
            if trimmed.is_empty() { None } else { Some(trimmed) }
        };

        let req = SettingsUpdateRequest {
            llm_provider: Some(self.llm_provider.clone()),
            transcribe_provider: Some(self.transcribe_provider.clone()),
            clip_language: Some(self.clip_language.clone()),
            gemini_api_key: non_empty(self.gemini_key_input.read(cx).value().to_string()),
            openai_api_key: non_empty(self.openai_key_input.read(cx).value().to_string()),
            openai_base_url: non_empty(self.openai_url_input.read(cx).value().to_string()),
            openai_model: non_empty(self.openai_model_input.read(cx).value().to_string()),
            groq_api_key: non_empty(self.groq_key_input.read(cx).value().to_string()),
            elevenlabs_api_key: non_empty(self.elevenlabs_key_input.read(cx).value().to_string()),
            storage_dir: non_empty(self.storage_dir_input.read(cx).value().to_string()),
            migrate_files: Some(false),
        };

        self.saving = true;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move { api.save_settings(&req).await })
                .await;

            let _ = this.update(cx, |view, cx| {
                view.saving = false;
                match res {
                    Ok(Ok(_)) => {
                        cx.emit(ShellEvent::Toast {
                            message: "Settings saved to .env.".to_string(),
                            is_error: false,
                        });
                        let _ = cx.update_window(window_handle, |_, win, cx| {
                            view.gemini_key_input.update(cx, |s, cx| s.set_value("", win, cx));
                            view.openai_key_input.update(cx, |s, cx| s.set_value("", win, cx));
                            view.groq_key_input.update(cx, |s, cx| s.set_value("", win, cx));
                            view.elevenlabs_key_input.update(cx, |s, cx| s.set_value("", win, cx));
                        });
                        view.refresh_with_handle(window_handle, cx);
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Failed to save settings: {err}"),
                            is_error: true,
                        });
                    }
                    Err(err) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Save aborted: {err}"),
                            is_error: true,
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_system_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        self.checking_system = true;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = tokio.spawn(async move { api.check_system().await }).await;
            let _ = this.update(cx, |view, cx| {
                view.checking_system = false;
                match res {
                    Ok(Ok(_)) => {
                        view.refresh_with_handle(window_handle, cx);
                        cx.emit(ShellEvent::Toast {
                            message: "Local dependencies checked.".to_string(),
                            is_error: false,
                        });
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("System check failed: {err}"),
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

    fn check_updates(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        self.checking_updates = true;
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio.spawn(async move { api.check_update().await }).await;
            let _ = this.update(cx, |view, cx| {
                view.checking_updates = false;
                match res {
                    Ok(Ok(val)) => {
                        let available = val
                            .get("update_available")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        let latest = val
                            .get("latest_version")
                            .and_then(|v| v.as_str())
                            .unwrap_or("latest");
                        let current = val
                            .get("current_version")
                            .and_then(|v| v.as_str())
                            .unwrap_or("current");
                        let msg = if available {
                            format!("Update available: {latest} (current: {current}).")
                        } else {
                            format!("Luna is up to date ({current}).")
                        };
                        cx.emit(ShellEvent::Toast {
                            message: msg,
                            is_error: false,
                        });
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Update check failed: {err}"),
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

    fn pick_storage_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let tokio = self.runtime.tokio.clone();
        let storage_input = self.storage_dir_input.clone();
        let window_handle = window.window_handle();

        cx.spawn(async move |this, cx| {
            let folder = tokio
                .spawn(async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Move Luna Workspace Directory")
                        .pick_folder()
                        .await
                })
                .await
                .ok()
                .flatten();

            let Some(handle) = folder else {
                return;
            };
            let path_str = handle.path().to_string_lossy().to_string();
            let save_path = path_str.clone();
            let req = SettingsUpdateRequest {
                storage_dir: Some(save_path),
                migrate_files: Some(true),
                ..Default::default()
            };
            let res = tokio
                .spawn(async move { api.save_settings(&req).await })
                .await;

            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(_)) => {
                        let p = path_str.clone();
                        let _ = cx.update_window(window_handle, |_, win, cx| {
                            storage_input.update(cx, |s, cx| s.set_value(p, win, cx));
                        });
                        view.refresh_with_handle(window_handle, cx);
                        cx.emit(ShellEvent::Toast {
                            message: format!("Workspace directory updated to {path_str}."),
                            is_error: false,
                        });
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Could not move folder: {err}"),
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

    fn import_cookies_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let tokio = self.runtime.tokio.clone();
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let picked = tokio
                .spawn(async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Import Netscape cookies.txt")
                        .add_filter("Cookies", &["txt"])
                        .pick_file()
                        .await
                })
                .await
                .ok()
                .flatten();

            let Some(file_handle) = picked else {
                return;
            };
            let content = match std::fs::read_to_string(file_handle.path()) {
                Ok(c) => c,
                Err(err) => {
                    let _ = this.update(cx, |_, cx| {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Could not read cookies file: {err}"),
                            is_error: true,
                        });
                    });
                    return;
                }
            };

            let res = tokio
                .spawn(async move { api.upload_cookies(&content).await })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(_)) => {
                        view.refresh_with_handle(window_handle, cx);
                        cx.emit(ShellEvent::Toast {
                            message: "cookies.txt imported.".to_string(),
                            is_error: false,
                        });
                    }
                    Ok(Err(err)) => {
                        cx.emit(ShellEvent::Toast {
                            message: format!("Cookie upload failed: {err}"),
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

    fn test_provider_key(&mut self, provider: &'static str, cx: &mut Context<Self>) {
        let Some(api) = self.runtime.api() else {
            return;
        };
        let key_val = match provider {
            "gemini" => self.gemini_key_input.read(cx).value().trim().to_string(),
            "openai" => self.openai_key_input.read(cx).value().trim().to_string(),
            "groq" => self.groq_key_input.read(cx).value().trim().to_string(),
            "elevenlabs" => self.elevenlabs_key_input.read(cx).value().trim().to_string(),
            _ => String::new(),
        };
        let base_url = if provider == "openai" {
            let u = self.openai_url_input.read(cx).value().trim().to_string();
            if u.is_empty() { None } else { Some(u) }
        } else {
            None
        };

        self.testing_provider = Some(provider.to_string());
        cx.notify();

        let tokio = self.runtime.tokio.clone();
        cx.spawn(async move |this, cx| {
            let res = tokio
                .spawn(async move {
                    let key_opt = if key_val.is_empty() { None } else { Some(key_val.as_str()) };
                    api.test_key(provider, key_opt, base_url.as_deref()).await
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.testing_provider = None;
                match res {
                    Ok(Ok(val)) => {
                        let msg = val
                            .get("message")
                            .and_then(|m| m.as_str())
                            .unwrap_or("Connected")
                            .to_string();
                        view.key_test_status
                            .insert(provider.to_string(), (true, msg.clone()));
                    }
                    Ok(Err(err)) => {
                        view.key_test_status
                            .insert(provider.to_string(), (false, err.to_string()));
                    }
                    Err(err) => {
                        view.key_test_status
                            .insert(provider.to_string(), (false, format!("Aborted: {err}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_chevron(&self, id: &'static str, menu: SettingsMenu) -> gpui_kit::AnyElement {
        let is_open = self.open_menu == menu;
        let was_open = self.prev_open_menu == menu;
        let anim_gen = self.menu_anim_gen;

        let base = svg()
            .path(IconName::ChevronDown.path())
            .size(px(13.))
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
                ("settings-glide", anim_gen),
                Animation::new(Duration::from_millis(GLIDE_DURATION_MS))
                    .with_easing(ease_out_quart),
                move |el, delta| {
                    let y = MENU_PAD + MENU_HEADER_H + (from_idx + (to_idx - from_idx) * delta) * MENU_STEP;
                    el.top(px(y))
                },
            )
            .into_any_element()
    }

    fn render_settings_dropdown(
        &self,
        id: &'static str,
        chevron_id: &'static str,
        header: &'static str,
        current_label: &'static str,
        menu: SettingsMenu,
        options: Vec<(&'static str, &'static str, bool)>,
        on_select: impl Fn(&mut Self, &'static str, &mut Context<Self>) + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let is_open = self.open_menu == menu;
        let menu_gen = self.menu_anim_gen;

        let rows: Vec<_> = options
            .into_iter()
            .enumerate()
            .map(|(idx, (val, lbl, active))| {
                let on_pick = on_select.clone();
                div()
                    .id((id, idx))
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
                            this.glide_hover_to(idx, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        on_pick(this, val, cx);
                        this.close_menu(cx);
                    }))
                    .child(lbl)
                    .when(active, |row| {
                        row.child(
                            div()
                                .text_color(ObsidianPalette::accent_text())
                                .text_size(px(13.))
                                .child(IconName::Check),
                        )
                    })
            })
            .collect();

        div()
            .relative()
            .w_full()
            .child(
                div()
                    .id(id)
                    .w_full()
                    .h(px(36.))
                    .px_3()
                    .rounded(px(8.))
                    .bg(ObsidianPalette::bg_surface())
                    .border_1()
                    .border_color(if is_open {
                        ObsidianPalette::border_strong()
                    } else {
                        ObsidianPalette::border_subtle()
                    })
                    .hover(|s| s.border_color(ObsidianPalette::border_strong()))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(ObsidianPalette::text_primary())
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(menu, cx)))
                    .child(current_label)
                    .child(self.render_chevron(chevron_id, menu)),
            )
            .when(is_open, |wrap| {
                let indicator = self.render_gliding_indicator();
                wrap.child(
                    deferred(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top_full()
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
                                            .h(px(MENU_HEADER_H))
                                            .px_2p5()
                                            .flex()
                                            .items_center()
                                            .text_size(px(11.))
                                            .text_color(ObsidianPalette::text_muted())
                                            .child(header),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(MENU_ITEM_GAP))
                                            .children(rows),
                                    ),
                            )
                            .with_animation(
                                ("settings-pop", menu_gen),
                                Animation::new(Duration::from_millis(POPOVER_DURATION_MS))
                                    .with_easing(ease_out_expo),
                                |el, delta| el.mt(px(1.0 + 5.0 * delta)).opacity(delta),
                            ),
                    )
                    .with_priority(60),
                )
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_api_key_block(
        &self,
        provider: &'static str,
        label: &'static str,
        input_id: &'static str,
        input_entity: &Entity<InputState>,
        configured: bool,
        masked_hint: &str,
        model_label: Option<String>,
        get_key_url: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let is_testing = self.testing_provider.as_deref() == Some(provider);
        let test_result = self.key_test_status.get(provider).cloned();
        let state_text = if configured {
            format!("Configured ({masked_hint}), leave blank to keep current key")
        } else {
            "Not configured".to_string()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            // Top label + Test Connection • Get Key
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(ObsidianPalette::text_primary())
                            .child(label),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id(SharedString::from(format!("test-conn-{provider}")))
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .text_size(px(11.))
                                    .text_color(ObsidianPalette::text_secondary())
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.test_provider_key(provider, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_color(ObsidianPalette::text_muted())
                                            .text_size(px(12.))
                                            .child(IconName::Activity),
                                    )
                                    .child(if is_testing {
                                        "Testing..."
                                    } else {
                                        "Test Connection"
                                    }),
                            )
                            .when_some(get_key_url, |row, url| {
                                row.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(ObsidianPalette::text_muted())
                                        .child("•"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("get-key-{provider}")))
                                        .text_size(px(11.))
                                        .text_color(ObsidianPalette::text_secondary())
                                        .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |_, _, _, _| {
                                            let _ = open::that(url);
                                        }))
                                        .child("Get Key"),
                                )
                            }),
                    ),
            )
            // Secret Input Box
            .child(
                div()
                    .w_full()
                    .child(Input::new(input_entity).id(input_id).mask_toggle()),
            )
            // Compact Model + State / Test Result row below input
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(ObsidianPalette::text_muted())
                            .child(if let Some(m) = model_label {
                                format!("Model: {m}  |  {state_text}")
                            } else {
                                state_text
                            }),
                    )
                    .when_some(test_result, |row, (ok, msg)| {
                        row.child(
                            div()
                                .text_size(px(11.))
                                .text_color(if ok {
                                    ObsidianPalette::accent_text()
                                } else {
                                    ObsidianPalette::danger_text()
                                })
                                .child(msg),
                        )
                    }),
            )
    }

    fn render_dependency_row(
        label: &'static str,
        ok: bool,
        status_text: String,
        show_border: bool,
    ) -> gpui_kit::Div {
        div()
            .py(px(9.))
            .when(show_border, |el| {
                el.border_b_1().border_color(rgba(0xffffff0a))
            })
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(if ok {
                                ObsidianPalette::accent_text()
                            } else {
                                ObsidianPalette::danger_text()
                            })
                            .child(if ok { IconName::Check } else { IconName::X }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(ObsidianPalette::text_primary())
                            .child(label),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(ObsidianPalette::text_secondary())
                    .child(status_text),
            )
    }
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = &self.settings.status;
        let total_size = self
            .storage_stats
            .total_size_display
            .clone()
            .unwrap_or_else(|| format_bytes(self.storage_stats.total_size_bytes));
        let storage_root_for_open = self.settings.storage_dir.clone();

        let llm_dropdown = self.render_settings_dropdown(
            "dd-llm-provider",
            "chev-llm-provider",
            "Provider",
            self.llm_label(),
            SettingsMenu::LlmProvider,
            vec![
                ("", "Auto", self.llm_provider.is_empty()),
                ("openai", "OpenAI-compatible", self.llm_provider == "openai"),
                ("gemini", "Gemini", self.llm_provider == "gemini"),
            ],
            |this, val, cx| {
                this.llm_provider = val.to_string();
                this.save_quick_pref(
                    SettingsUpdateRequest {
                        llm_provider: Some(val.to_string()),
                        ..Default::default()
                    },
                    "Clip analysis provider",
                    cx,
                );
            },
            cx,
        );

        let transcribe_dropdown = self.render_settings_dropdown(
            "dd-transcribe-provider",
            "chev-transcribe-provider",
            "Provider",
            self.transcribe_label(),
            SettingsMenu::TranscribeProvider,
            vec![
                ("groq", "Groq Whisper", self.transcribe_provider == "groq"),
                ("gemini", "Gemini", self.transcribe_provider == "gemini"),
                (
                    "elevenlabs",
                    "ElevenLabs Scribe",
                    self.transcribe_provider == "elevenlabs",
                ),
                (
                    "whisper",
                    "Local Whisper",
                    self.transcribe_provider == "whisper",
                ),
            ],
            |this, val, cx| {
                this.transcribe_provider = val.to_string();
                this.save_quick_pref(
                    SettingsUpdateRequest {
                        transcribe_provider: Some(val.to_string()),
                        ..Default::default()
                    },
                    "Transcription provider",
                    cx,
                );
            },
            cx,
        );

        let lang_dropdown = self.render_settings_dropdown(
            "dd-clip-lang",
            "chev-clip-lang",
            "Language",
            self.clip_lang_label(),
            SettingsMenu::ClipLanguage,
            vec![
                ("id", "Indonesian", self.clip_language != "en"),
                ("en", "English", self.clip_language == "en"),
            ],
            |this, val, cx| {
                this.clip_language = val.to_string();
                this.save_quick_pref(
                    SettingsUpdateRequest {
                        clip_language: Some(val.to_string()),
                        ..Default::default()
                    },
                    "Clip language",
                    cx,
                );
            },
            cx,
        );

        div()
            .id("settings-scroll")
            .size_full()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_menu(cx);
                }),
            )
            .child(
                div()
                    .max_w(px(940.))
                    .w_full()
                    .mx_auto()
                    .pb_12()
                    .flex()
                    .flex_col()
                    .gap_8()
                    // Back link (matches original luna-back-link)
                    .child(
                        div()
                            .id("settings-back-link")
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .font_medium()
                            .text_color(ObsidianPalette::text_secondary())
                            .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(ShellEvent::Navigate(ActiveRoute::Home));
                            }))
                            .child(IconName::ChevronLeft)
                            .child("Back"),
                    )
                    // Page Header (Settings + Check for Updates + Save Changes)
                    .child(
                        div()
                            .pb_6()
                            .border_b_1()
                            .border_color(ObsidianPalette::border_subtle())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_4()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_size(px(26.))
                                            .font_bold()
                                            .text_color(ObsidianPalette::text_primary())
                                            .child("Settings"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child("Configure API keys, storage, and local dependencies."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("btn-check-updates")
                                            .h(px(32.))
                                            .px_3()
                                            .rounded(px(8.))
                                            .bg(ObsidianPalette::bg_surface())
                                            .border_1()
                                            .border_color(ObsidianPalette::border_subtle())
                                            .hover(|s| {
                                                s.bg(ObsidianPalette::bg_elevated())
                                                    .border_color(ObsidianPalette::border_strong())
                                                    .text_color(ObsidianPalette::text_primary())
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .text_xs()
                                            .text_color(ObsidianPalette::text_secondary())
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.check_updates(cx);
                                            }))
                                            .child(IconName::ArrowDownToLine)
                                            .child(if self.checking_updates {
                                                "Checking..."
                                            } else {
                                                "Check for Updates"
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("btn-settings-save")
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
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_settings(window, cx);
                                            }))
                                            .child(if self.saving {
                                                "Saving..."
                                            } else {
                                                "Save Changes"
                                            }),
                                    ),
                            ),
                    )
                    .when_some(self.error.clone(), |el, err| {
                        el.child(
                            div()
                                .p_3()
                                .rounded(px(10.))
                                .bg(ObsidianPalette::danger_surface())
                                .border_1()
                                .border_color(ObsidianPalette::danger())
                                .text_xs()
                                .text_color(ObsidianPalette::danger_text())
                                .child(err),
                        )
                    })
                    // SECTION 1: AI Providers (Two-column editorial layout: 1/3 Left | 2/3 Right)
                    .child(
                        div()
                            .pb_8()
                            .border_b_1()
                            .border_color(ObsidianPalette::border_subtle())
                            .flex()
                            .gap_10()
                            .child(
                                div()
                                    .w(px(260.))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(ObsidianPalette::text_primary())
                                            .child("AI Providers"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .line_height(px(18.))
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child("API key for clip analysis and transcription."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_5()
                                    // Two side-by-side animated dropdowns
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .flex()
                                                            .flex_col()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_medium()
                                                                    .text_color(ObsidianPalette::text_primary())
                                                                    .child("Clip analysis provider"),
                                                            )
                                                            .child(llm_dropdown),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .flex()
                                                            .flex_col()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_medium()
                                                                    .text_color(ObsidianPalette::text_primary())
                                                                    .child("Transcription provider"),
                                                            )
                                                            .child(transcribe_dropdown),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(ObsidianPalette::text_muted())
                                                    .child("Auto uses OpenAI-compatible when its key is set, otherwise Gemini. Local Whisper requires requirements-whisper.txt."),
                                            ),
                                    )
                                    // Clip Title & Caption Language
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(ObsidianPalette::text_primary())
                                                            .child("Clip Title & Caption Language"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(ObsidianPalette::text_muted())
                                                            .child("AI Short Clips"),
                                                    ),
                                            )
                                            .child(lang_dropdown)
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(ObsidianPalette::text_muted())
                                                    .child("Default language for generated clip titles and captions. Source video titles keep their original language."),
                                            ),
                                    )
                                    // Gemini API Key
                                    .child(self.render_api_key_block(
                                        "gemini",
                                        "Gemini API Key",
                                        "key-gemini",
                                        &self.gemini_key_input,
                                        self.settings.has_gemini_api_key,
                                        &self.settings.gemini_api_key,
                                        Some(if self.settings.gemini_model.is_empty() {
                                            "gemini-3.8-flash".to_string()
                                        } else {
                                            self.settings.gemini_model.clone()
                                        }),
                                        Some("https://aistudio.google.com/app/apikey"),
                                        cx,
                                    ))
                                    // Groq Cloud API Key
                                    .child(self.render_api_key_block(
                                        "groq",
                                        "Groq Cloud API Key",
                                        "key-groq",
                                        &self.groq_key_input,
                                        self.settings.has_groq_api_key,
                                        &self.settings.groq_api_key,
                                        Some(if self.settings.groq_model.is_empty() {
                                            "whisper-large-v3-turbo".to_string()
                                        } else {
                                            self.settings.groq_model.clone()
                                        }),
                                        Some("https://console.groq.com/keys"),
                                        cx,
                                    ))
                                    // ElevenLabs API Key
                                    .child(self.render_api_key_block(
                                        "elevenlabs",
                                        "ElevenLabs API Key",
                                        "key-elevenlabs",
                                        &self.elevenlabs_key_input,
                                        self.settings.has_elevenlabs_api_key,
                                        &self.settings.elevenlabs_api_key,
                                        Some(if self.settings.elevenlabs_model.is_empty() {
                                            "scribe_v3".to_string()
                                        } else {
                                            self.settings.elevenlabs_model.clone()
                                        }),
                                        Some("https://elevenlabs.io/app/api/api-keys"),
                                        cx,
                                    ))
                                    // OpenAI-compatible Base URL, API Key, Model
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(ObsidianPalette::text_primary())
                                                            .child("OpenAI-compatible Base URL"),
                                                    )
                                                    .child(Input::new(&self.openai_url_input).id("openai-base-url")),
                                            )
                                            .child(self.render_api_key_block(
                                                "openai",
                                                "OpenAI-compatible API Key",
                                                "key-openai",
                                                &self.openai_key_input,
                                                self.settings.has_openai_api_key,
                                                &self.settings.openai_api_key,
                                                None,
                                                None,
                                                cx,
                                            ))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(ObsidianPalette::text_primary())
                                                            .child("OpenAI-compatible Model"),
                                                    )
                                                    .child(Input::new(&self.openai_model_input).id("openai-model")),
                                            ),
                                    ),
                            ),
                    )
                    // SECTION 2: Media Storage (1/3 Left | 2/3 Right)
                    .child(
                        div()
                            .pb_8()
                            .border_b_1()
                            .border_color(ObsidianPalette::border_subtle())
                            .flex()
                            .gap_10()
                            .child(
                                div()
                                    .w(px(260.))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(ObsidianPalette::text_primary())
                                            .child("Media Storage"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .line_height(px(18.))
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child("Output directory for saved Workspace media. Move Folder transfers saved media only."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(ObsidianPalette::text_primary())
                                                    .child("Workspace Directory"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .id("btn-move-folder")
                                                            .flex()
                                                            .items_center()
                                                            .gap_1()
                                                            .text_size(px(11.))
                                                            .text_color(ObsidianPalette::text_secondary())
                                                            .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|this, _, window, cx| {
                                                                this.pick_storage_folder(window, cx);
                                                            }))
                                                            .child(IconName::Folder)
                                                            .child("Move Folder"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(ObsidianPalette::text_muted())
                                                            .child("•"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("btn-open-storage-folder")
                                                            .flex()
                                                            .items_center()
                                                            .gap_1()
                                                            .text_size(px(11.))
                                                            .text_color(ObsidianPalette::text_secondary())
                                                            .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                                if !storage_root_for_open.is_empty() {
                                                                    if let Err(err) = open::that(&storage_root_for_open) {
                                                                        cx.emit(ShellEvent::Toast {
                                                                            message: format!("Could not open folder: {err}"),
                                                                            is_error: true,
                                                                        });
                                                                    }
                                                                }
                                                            }))
                                                            .child(IconName::FolderOpen)
                                                            .child("Open Folder"),
                                                    ),
                                            ),
                                    )
                                    .child(Input::new(&self.storage_dir_input).id("settings-storage-input"))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .text_size(px(11.))
                                            .text_color(ObsidianPalette::text_muted())
                                            .child(format!("File Count: {} files", self.storage_stats.total_files))
                                            .child(format!("Total Storage: {total_size}")),
                                    ),
                            ),
                    )
                    // SECTION 3: System Status (Flat Dependency Checklist: 1/3 Left | 2/3 Right)
                    .child(
                        div()
                            .pb_6()
                            .flex()
                            .gap_10()
                            .child(
                                div()
                                    .w(px(260.))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(ObsidianPalette::text_primary())
                                            .child("System Status"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .line_height(px(18.))
                                            .text_color(ObsidianPalette::text_secondary())
                                            .child("Local utilities and processing dependencies."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    // Subheader: Local Dependencies | Check
                                    .child(
                                        div()
                                            .pb_2()
                                            .border_b_1()
                                            .border_color(rgba(0xffffff10))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(ObsidianPalette::text_primary())
                                                    .child("Local Dependencies"),
                                            )
                                            .child(
                                                div()
                                                    .id("btn-check-system")
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_size(px(11.))
                                                    .text_color(ObsidianPalette::text_secondary())
                                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.run_system_check(window, cx);
                                                    }))
                                                    .child(IconName::RefreshCw)
                                                    .child(if self.checking_system || self.loading {
                                                        "Checking..."
                                                    } else {
                                                        "Check"
                                                    }),
                                            ),
                                    )
                                    // Checklist Rows
                                    .child(Self::render_dependency_row(
                                        "FFmpeg & FFprobe",
                                        status.ffmpeg,
                                        if status.ffmpeg { "Ready".into() } else { "Missing".into() },
                                        true,
                                    ))
                                    .child(Self::render_dependency_row(
                                        "yt-dlp Engine",
                                        !status.ytdlp.is_empty(),
                                        if status.ytdlp.is_empty() { "Unavailable".into() } else { status.ytdlp.clone() },
                                        true,
                                    ))
                                    .child(Self::render_dependency_row(
                                        "Deno JS Runtime",
                                        status.js_runtime,
                                        if status.js_runtime { "Ready".into() } else { "Missing".into() },
                                        true,
                                    ))
                                    .child(Self::render_dependency_row(
                                        "OpenCV Face Tracker",
                                        status.opencv,
                                        if status.opencv { "Available".into() } else { "Unavailable".into() },
                                        true,
                                    ))
                                    .child(Self::render_dependency_row(
                                        "Media Directory Access",
                                        status.storage,
                                        if status.storage { "Writable".into() } else { "Read-only".into() },
                                        true,
                                    ))
                                    // Cookies YouTube row with inline Change button
                                    .child(
                                        div()
                                            .py(px(9.))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2p5()
                                                    .child(
                                                        div()
                                                            .text_size(px(14.))
                                                            .text_color(if status.cookies.exists {
                                                                ObsidianPalette::accent_text()
                                                            } else {
                                                                ObsidianPalette::text_muted()
                                                            })
                                                            .child(IconName::Check),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_medium()
                                                                    .text_color(ObsidianPalette::text_primary())
                                                                    .child("Cookies YouTube"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.))
                                                                    .text_color(ObsidianPalette::text_muted())
                                                                    .child("(cookies.txt)"),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_3()
                                                    .child(
                                                        div()
                                                            .id("btn-change-cookies")
                                                            .flex()
                                                            .items_center()
                                                            .gap_1()
                                                            .text_size(px(11.))
                                                            .text_color(ObsidianPalette::text_secondary())
                                                            .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(|this, _, window, cx| {
                                                                this.import_cookies_file(window, cx);
                                                            }))
                                                            .child(IconName::Upload)
                                                            .child("Change"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(ObsidianPalette::text_secondary())
                                                            .child(if status.cookies.exists {
                                                                format!("Loaded ({})", status.cookies.size)
                                                            } else {
                                                                "Not set".to_string()
                                                            }),
                                                    ),
                                            ),
                                    ),
                            ),
                    ),
            )
    }
}
