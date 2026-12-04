#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui_kit::component::TitleBar;
use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use luna_ui::{LunaAssets, LunaShellView, SharedRuntime, apply_luna_obsidian_theme};
use tracing_subscriber::EnvFilter;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("luna-tokio")
        .build()
        .expect("Failed to initialize Tokio runtime");

    let shared_runtime = SharedRuntime::new(tokio_rt.handle().clone());
    let runtime_for_ui = shared_runtime.clone();

    gpui_kit::application()
        .with_assets(LunaAssets)
        .run(move |cx| {
        gpui_kit::init(cx);
        apply_luna_obsidian_theme(cx);

        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(960.), px(640.))),
            ..TitleBar::window_options()
        };

        let runtime = runtime_for_ui.clone();
        gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title("Luna Desktop");
            cx.new(|cx| LunaShellView::new(runtime, window, cx))
        })
        .expect("Failed to open Luna Desktop window");

        cx.activate(true);
    });

    shared_runtime.shutdown();
    drop(tokio_rt);
}
