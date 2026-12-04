use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use gpui_kit::assets::AllAssets;
use gpui_kit::{AssetSource, RenderImage, Result, SharedString};
use luna_media::decode_image_bytes_to_bgra_frame;

const LUNA_LOGO_PNG: &[u8] = include_bytes!("../assets/logo-app.png");
const YOUTUBE_LOGO_SVG: &[u8] = include_bytes!("../assets/youtube-logo.svg");
const INSTAGRAM_LOGO_SVG: &[u8] = include_bytes!("../assets/instagram-logo.svg");
const TIKTOK_LOGO_SVG: &[u8] = include_bytes!("../assets/tiktok-logo.svg");

pub const ICON_YOUTUBE: &str = "luna/youtube-logo.svg";
pub const ICON_INSTAGRAM: &str = "luna/instagram-logo.svg";
pub const ICON_TIKTOK: &str = "luna/tiktok-logo.svg";

static CACHED_LOGO: OnceLock<Option<Arc<RenderImage>>> = OnceLock::new();

pub fn luna_logo_image() -> Option<Arc<RenderImage>> {
    CACHED_LOGO
        .get_or_init(|| {
            decode_image_bytes_to_bgra_frame(LUNA_LOGO_PNG)
                .ok()
                .map(|frame| Arc::new(RenderImage::new(vec![frame])))
        })
        .clone()
}

/// Asset source combining Luna's bundled platform SVGs with GPUI Kit's full icon catalog.
pub struct LunaAssets;

impl AssetSource for LunaAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            ICON_YOUTUBE => Ok(Some(Cow::Borrowed(YOUTUBE_LOGO_SVG))),
            ICON_INSTAGRAM => Ok(Some(Cow::Borrowed(INSTAGRAM_LOGO_SVG))),
            ICON_TIKTOK => Ok(Some(Cow::Borrowed(TIKTOK_LOGO_SVG))),
            _ => AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path == "luna" {
            return Ok(vec![
                ICON_YOUTUBE.into(),
                ICON_INSTAGRAM.into(),
                ICON_TIKTOK.into(),
            ]);
        }
        AllAssets.list(path)
    }
}
