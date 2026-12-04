use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::TitleBar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::{
    Animation, AnimationExt as _, Context, Entity, ImageSource, IntoElement, ObjectFit,
    ParentElement, Render, Styled, Subscription, Window, div, img, prelude::*, px,
};
use luna_bridge::{LunaApiClient, SidecarHandle};

use crate::assets::luna_logo_image;
use crate::state::{ActiveRoute, BackendStatus, SharedRuntime, ShellEvent};
use crate::theme::ObsidianPalette;
use crate::views::{GuideView, HomeView, SettingsView, StudioView, VaultView};

struct ToastMessage {
    text: String,
    is_error: bool,
}

pub struct LunaShellView {
    runtime: SharedRuntime,
    route: ActiveRoute,
    tab_from_x: f32,
    tab_to_x: f32,
    tab_from_w: f32,
    tab_to_w: f32,
    tab_anim_gen: u64,
    backend_status: BackendStatus,
    toast: Option<ToastMessage>,
    last_in_vault_detail: bool,

    home: Entity<HomeView>,
    vault: Entity<VaultView>,
    studio: Entity<StudioView>,
    guide: Entity<GuideView>,
    settings: Entity<SettingsView>,
    _subs: Vec<Subscription>,
}

impl LunaShellView {
    pub fn new(runtime: SharedRuntime, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = cx.new(|cx| HomeView::new(runtime.clone(), window, cx));
        let vault = cx.new(|cx| VaultView::new(runtime.clone(), window, cx));
        let studio = cx.new(|cx| StudioView::new(runtime.clone(), window, cx));
        let guide = cx.new(|_| GuideView::new());
        let settings = cx.new(|cx| SettingsView::new(runtime.clone(), window, cx));

        let subs = vec![
            cx.subscribe_in(&home, window, Self::handle_shell_event),
            cx.subscribe_in(&vault, window, Self::handle_shell_event),
            cx.observe(&vault, |this, vault, cx| {
                let in_detail = vault.read(cx).is_in_detail();
                if in_detail != this.last_in_vault_detail {
                    this.last_in_vault_detail = in_detail;
                    cx.notify();
                }
            }),
            cx.subscribe_in(&studio, window, Self::handle_shell_event),
            cx.subscribe_in(&guide, window, Self::handle_shell_event),
            cx.subscribe_in(&settings, window, Self::handle_shell_event),
        ];

        let mut shell = Self {
            runtime,
            route: ActiveRoute::Home,
            tab_from_x: 3.0,
            tab_to_x: 3.0,
            tab_from_w: 64.0,
            tab_to_w: 64.0,
            tab_anim_gen: 0,
            backend_status: BackendStatus::Starting,
            toast: None,
            last_in_vault_detail: false,
            home,
            vault,
            studio,
            guide,
            settings,
            _subs: subs,
        };

        shell.bootstrap_backend(window, cx);
        shell
    }

    fn handle_shell_event<T: 'static>(
        &mut self,
        _: &Entity<T>,
        event: &ShellEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ShellEvent::Navigate(route) => {
                self.navigate(*route, window, cx);
            }
            ShellEvent::OpenStudio {
                project_id,
                clip_id,
            } => {
                self.vault.update(cx, |v, cx| v.stop_inline_playback(cx));
                self.route = ActiveRoute::Studio;
                let pid = project_id.clone();
                let cid = clip_id.clone();
                self.studio.update(cx, |s, cx| s.load_project(pid, cid, cx));
                cx.notify();
            }
            ShellEvent::OpenVaultDetail(project_id) => {
                if self.route == ActiveRoute::Studio {
                    self.studio.update(cx, |s, cx| s.pause_playback(cx));
                }
                self.route = ActiveRoute::Vault;
                let pid = project_id.clone();
                self.vault.update(cx, |v, cx| {
                    v.open_project_detail(pid, cx);
                    v.refresh(cx);
                });
                self.last_in_vault_detail = true;
                cx.notify();
            }
            ShellEvent::Toast { message, is_error } => {
                self.toast = Some(ToastMessage {
                    text: message.clone(),
                    is_error: *is_error,
                });
                cx.notify();
            }
        }
    }

    fn navigate(&mut self, route: ActiveRoute, window: &mut Window, cx: &mut Context<Self>) {
        if self.route == ActiveRoute::Studio && route != ActiveRoute::Studio {
            self.studio.update(cx, |s, cx| s.pause_playback(cx));
        }
        if self.route == ActiveRoute::Vault && route != ActiveRoute::Vault {
            self.vault.update(cx, |v, cx| v.stop_inline_playback(cx));
        }
        if matches!(route, ActiveRoute::Home | ActiveRoute::Vault) && self.route != route {
            self.tab_from_x = self.tab_to_x;
            self.tab_from_w = self.tab_to_w;
            if route == ActiveRoute::Home {
                self.tab_to_x = 3.0;
                self.tab_to_w = 64.0;
            } else {
                self.tab_to_x = 69.0;
                self.tab_to_w = 90.0;
            }
            self.tab_anim_gen = self.tab_anim_gen.wrapping_add(1);
        }
        self.route = route;
        match route {
            ActiveRoute::Vault => {
                self.vault.update(cx, |v, cx| {
                    v.close_detail(cx);
                    v.refresh(cx);
                });
            }
            ActiveRoute::Settings => {
                self.settings.update(cx, |s, cx| s.refresh(window, cx));
            }
            _ => {}
        }
        cx.notify();
    }

    fn bootstrap_backend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.backend_status = BackendStatus::Starting;
        cx.notify();

        let runtime = self.runtime.clone();
        let tokio = self.runtime.tokio.clone();
        let window_handle = window.window_handle();

        cx.spawn(async move |this, cx| {
            let start_res = tokio
                .spawn(async move {
                    let handle = SidecarHandle::start_or_connect().await?;
                    let base_url = handle.base_url().to_string();
                    let managed = handle.is_managed();
                    let client = LunaApiClient::new(&base_url)?;
                    let storage_dir = client
                        .get_settings()
                        .await
                        .ok()
                        .map(|s| s.storage_dir)
                        .unwrap_or_default();
                    Ok::<_, anyhow::Error>((handle, client, base_url, managed, storage_dir))
                })
                .await;

            let _ = this.update(cx, |shell, cx| {
                match start_res {
                    Ok(Ok((handle, client, base_url, managed, storage_dir))) => {
                        runtime.set_connected(handle, client);
                        if !storage_dir.is_empty() {
                            runtime.set_storage_root(storage_dir);
                        }
                        shell.backend_status = BackendStatus::Connected { base_url, managed };
                        shell.vault.update(cx, |v, cx| v.refresh(cx));
                        let settings_entity = shell.settings.clone();
                        let _ = cx.update_window(window_handle, |_, win, cx| {
                            settings_entity.update(cx, |s, cx| s.refresh(win, cx));
                        });
                    }
                    Ok(Err(err)) => {
                        shell.backend_status = BackendStatus::Error(err.to_string());
                    }
                    Err(err) => {
                        shell.backend_status =
                            BackendStatus::Error(format!("Sidecar startup task failed: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Original Luna centered floating pill navbar:
    /// ( [Logo] Luna | ( Studio | Workspace ) | Guide • ⚙ )
    fn render_floating_pill_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let logo = luna_logo_image();
        let home_active = self.route == ActiveRoute::Home;
        let vault_active = self.route == ActiveRoute::Vault;
        let guide_active = self.route == ActiveRoute::Guide;
        let settings_active = self.route == ActiveRoute::Settings;

        div()
            .w_full()
            .pt_3()
            .pb_2()
            .flex()
            .justify_center()
            .child(
                div()
                    .h(px(46.))
                    .px_3()
                    .rounded_full()
                    .bg(ObsidianPalette::bg_surface())
                    .border_1()
                    .border_color(ObsidianPalette::border_subtle())
                    .flex()
                    .items_center()
                    .gap_3()
                    // Brand Anchor
                    .child(
                        div()
                            .id("pill-nav-brand")
                            .pl_1()
                            .pr_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.navigate(ActiveRoute::Home, window, cx);
                            }))
                            .when_some(logo, |row, img_handle| {
                                row.child(
                                    img(ImageSource::Render(img_handle))
                                        .w(px(18.))
                                        .h(px(18.))
                                        .object_fit(ObjectFit::Contain),
                                )
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .font_bold()
                                    .text_color(ObsidianPalette::text_primary())
                                    .child("Luna"),
                            ),
                    )
                    // Hairline divider
                    .child(div().w(px(1.)).h(px(18.)).bg(ObsidianPalette::border_subtle()))
                    // Center Segmented Tabs (Studio | Workspace) with smooth sliding pill
                    .child({
                        let show_pill = home_active || vault_active;
                        let from_x = self.tab_from_x;
                        let to_x = self.tab_to_x;
                        let from_w = self.tab_from_w;
                        let to_w = self.tab_to_w;
                        let anim_gen = self.tab_anim_gen;

                        div()
                            .relative()
                            .h(px(32.))
                            .p(px(3.))
                            .rounded_full()
                            .bg(ObsidianPalette::pill_track())
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .when(show_pill, |track| {
                                track.child(
                                    div()
                                        .absolute()
                                        .top(px(3.))
                                        .h(px(26.))
                                        .rounded_full()
                                        .bg(ObsidianPalette::pill_active())
                                        .with_animation(
                                            ("nav-tab-pill", anim_gen),
                                            Animation::new(Duration::from_millis(240)).with_easing(
                                                |t| 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3),
                                            ),
                                            move |el, delta| {
                                                el.left(px(from_x + (to_x - from_x) * delta))
                                                    .w(px(from_w + (to_w - from_w) * delta))
                                            },
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .id("pill-tab-home")
                                    .w(px(64.))
                                    .h(px(26.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(if home_active {
                                        ObsidianPalette::text_primary()
                                    } else {
                                        ObsidianPalette::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.navigate(ActiveRoute::Home, window, cx);
                                    }))
                                    .child("Studio"),
                            )
                            .child(
                                div()
                                    .id("pill-tab-vault")
                                    .w(px(90.))
                                    .h(px(26.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(if vault_active {
                                        ObsidianPalette::text_primary()
                                    } else {
                                        ObsidianPalette::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.navigate(ActiveRoute::Vault, window, cx);
                                    }))
                                    .child("Workspace"),
                            )
                    })
                    // Hairline divider
                    .child(div().w(px(1.)).h(px(18.)).bg(ObsidianPalette::border_subtle()))
                    // Right: Guide • Settings Icon
                    .child(
                        div()
                            .pr_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("pill-nav-guide")
                                    .px_1()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(if guide_active {
                                        ObsidianPalette::text_primary()
                                    } else {
                                        ObsidianPalette::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.navigate(ActiveRoute::Guide, window, cx);
                                    }))
                                    .child("Guide"),
                            )
                            .child(
                                div()
                                    .w(px(3.))
                                    .h(px(3.))
                                    .rounded_full()
                                    .bg(ObsidianPalette::text_muted()),
                            )
                            .child(
                                div()
                                    .id("pill-nav-settings")
                                    .w(px(26.))
                                    .h(px(26.))
                                    .rounded_full()
                                    .bg(if settings_active {
                                        ObsidianPalette::pill_active()
                                    } else {
                                        ObsidianPalette::bg_surface()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if settings_active {
                                        ObsidianPalette::text_primary()
                                    } else {
                                        ObsidianPalette::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.navigate(ActiveRoute::Settings, window, cx);
                                    }))
                                    .child(IconName::Settings),
                            ),
                    ),
            )
    }
}

impl Render for LunaShellView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (dot_color, status_text) = match &self.backend_status {
            BackendStatus::Starting => (ObsidianPalette::warning_text(), "Starting engine..."),
            BackendStatus::Connected { .. } => (ObsidianPalette::accent(), "Ready"),
            BackendStatus::Error(_) => (ObsidianPalette::danger(), "Engine offline"),
        };

        let in_vault_detail =
            self.route == ActiveRoute::Vault && self.vault.read(cx).is_in_detail();
        let show_pill_nav = self.route != ActiveRoute::Studio && !in_vault_detail;

        div()
            .size_full()
            .bg(ObsidianPalette::bg_void())
            .text_color(ObsidianPalette::text_primary())
            .flex()
            .flex_col()
            // Minimal Void TitleBar
            .child(
                TitleBar::new().child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pr_4()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(6.))
                                        .h(px(6.))
                                        .rounded_full()
                                        .bg(dot_color),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(ObsidianPalette::text_muted())
                                        .child(status_text),
                                ),
                        )
                        .when(matches!(self.backend_status, BackendStatus::Error(_)), |row| {
                            row.child(
                                Button::new("btn-retry-backend")
                                    .danger()
                                    .small()
                                    .label("Restart Engine")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.bootstrap_backend(window, cx);
                                    })),
                            )
                        }),
                ),
            )
            // Backend connection error banner if failed
            .when_some(
                match &self.backend_status {
                    BackendStatus::Error(msg) => Some(msg.clone()),
                    _ => None,
                },
                |el, err| {
                    el.child(
                        div()
                            .px_5()
                            .py_2()
                            .bg(ObsidianPalette::danger_surface())
                            .border_b_1()
                            .border_color(ObsidianPalette::danger())
                            .text_xs()
                            .text_color(ObsidianPalette::danger_text())
                            .child(format!("Local backend error: {err}")),
                    )
                },
            )
            // Centered Floating Pill Navbar (hidden inside fullscreen Studio Editor)
            .when(show_pill_nav, |el| el.child(self.render_floating_pill_nav(cx)))
            // Inline notification toast when present
            .when_some(self.toast.as_ref(), |el, toast| {
                let border = if toast.is_error {
                    ObsidianPalette::danger()
                } else {
                    ObsidianPalette::border_strong()
                };
                let bg = if toast.is_error {
                    ObsidianPalette::danger_surface()
                } else {
                    ObsidianPalette::bg_elevated()
                };
                let text = if toast.is_error {
                    ObsidianPalette::danger_text()
                } else {
                    ObsidianPalette::text_primary()
                };
                let msg = toast.text.clone();

                el.child(
                    div()
                        .w_full()
                        .px_6()
                        .pt_1()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .max_w(px(680.))
                                .w_full()
                                .px_4()
                                .py_2()
                                .rounded_full()
                                .bg(bg)
                                .border_1()
                                .border_color(border)
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(div().text_xs().text_color(text).child(msg))
                                .child(
                                    div()
                                        .id("btn-dismiss-toast")
                                        .text_xs()
                                        .text_color(ObsidianPalette::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(ObsidianPalette::text_primary()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toast = None;
                                            cx.notify();
                                        }))
                                        .child("Dismiss"),
                                ),
                        ),
                )
            })
            // Active Content View
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(match self.route {
                        ActiveRoute::Home => self.home.clone().into_any_element(),
                        ActiveRoute::Vault => self.vault.clone().into_any_element(),
                        ActiveRoute::Studio => self.studio.clone().into_any_element(),
                        ActiveRoute::Guide => self.guide.clone().into_any_element(),
                        ActiveRoute::Settings => self.settings.clone().into_any_element(),
                    }),
            )
    }
}
