use gpui_kit::component::StyledExt as _;
use gpui_kit::{Context, EventEmitter, IntoElement, ParentElement, Render, Styled, Window, div, prelude::*, px};

use crate::state::{ActiveRoute, ShellEvent};
use crate::theme::ObsidianPalette;

pub struct GuideView;

impl EventEmitter<ShellEvent> for GuideView {}

impl GuideView {
    pub fn new() -> Self {
        Self
    }

    fn section_card(title: &'static str, body: &'static str) -> impl IntoElement {
        div()
            .p_5()
            .rounded(px(14.))
            .bg(ObsidianPalette::bg_surface())
            .border_1()
            .border_color(ObsidianPalette::border_subtle())
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_semibold()
                    .text_color(ObsidianPalette::text_primary())
                    .child(title),
            )
            .child(
                div()
                    .text_xs()
                    .line_height(px(20.))
                    .text_color(ObsidianPalette::text_secondary())
                    .child(body),
            )
    }
}

impl Render for GuideView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("guide-scroll")
            .size_full()
            .overflow_y_scroll()
            .px_8()
            .py_6()
            .child(
                div()
                    .max_w(px(860.))
                    .w_full()
                    .mx_auto()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_bold()
                                    .text_color(ObsidianPalette::text_primary())
                                    .child("Guide"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(ObsidianPalette::text_secondary())
                                    .child("How to download media, generate AI short clips, and edit videos locally in Luna Desktop."),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(Self::section_card(
                                "1. Video, Reels, TikTok, and MP3 Downloads (Zero API Keys)",
                                "Paste any YouTube, Instagram Reels, or TikTok link into the capsule bar on the Studio home screen. Pick Full HD Video, Audio MP3 (320 kbps), or Video Trimmer, then click Download. Everything runs locally using yt-dlp, Deno, and FFmpeg with no API keys required.",
                            ))
                            .child(Self::section_card(
                                "2. AI Short Clips",
                                "Switch the mode pill to AI Short Clips, choose your target aspect ratio (9:16 Vertical, 16:9 Wide, 1:1 Square, or 3:4 Portrait), clip count, and Center Crop or Face Track. Configure your Gemini or OpenAI-compatible key plus Groq, ElevenLabs, or Local Whisper in Settings before running.",
                            ))
                            .child(Self::section_card(
                                "3. Local Workspace and Native Studio Editor",
                                "All completed downloads and clip runs appear in Workspace organized by platform and media type. Click Open on any video or AI clip workspace to launch the native Studio editor with 30 FPS video preview, synchronized audio, clickable timeline scrubbing, Split, Auto Cut Silence, color looks, and direct MP4 export.",
                            ))
                            .child(Self::section_card(
                                "4. Age or Login Restricted Videos",
                                "Open Settings and use Import cookies.txt to load Netscape cookies exported from your browser. Cookies stay strictly on your local machine.",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .child(
                                div()
                                    .id("guide-go-home")
                                    .px_4()
                                    .py_2()
                                    .rounded_full()
                                    .bg(ObsidianPalette::white_cta())
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(ObsidianPalette::white_cta_text())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(ShellEvent::Navigate(ActiveRoute::Home));
                                    }))
                                    .child("Open Studio Home"),
                            )
                            .child(
                                div()
                                    .id("guide-go-settings")
                                    .px_4()
                                    .py_2()
                                    .rounded_full()
                                    .bg(ObsidianPalette::bg_surface())
                                    .border_1()
                                    .border_color(ObsidianPalette::border_strong())
                                    .text_xs()
                                    .font_medium()
                                    .text_color(ObsidianPalette::text_primary())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(ShellEvent::Navigate(ActiveRoute::Settings));
                                    }))
                                    .child("Configure Settings"),
                            ),
                    ),
            )
    }
}
