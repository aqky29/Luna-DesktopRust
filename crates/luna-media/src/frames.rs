use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, anyhow};
use image::{Frame, RgbaImage};

/// Decodes a single video frame at `timestamp_sec` using FFmpeg, scaled to fit
/// within `max_width` while keeping aspect ratio, returning a ready-to-upload
/// `image::Frame` in BGRA pixel order for GPUI's `RenderImage`.
pub fn decode_frame_bgra(
    video_path: &Path,
    timestamp_sec: f64,
    max_width: u32,
) -> Result<Frame> {
    let ts = format!("{:.3}", timestamp_sec.max(0.0));
    let scale_filter = format!("scale='min({max_width},iw)':-2");

    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-ss",
        &ts,
        "-i",
    ])
    .arg(video_path)
    .args([
        "-frames:v",
        "1",
        "-vf",
        &scale_filter,
        "-f",
        "image2pipe",
        "-vcodec",
        "png",
        "-",
    ]);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let output = cmd.output().context("Failed to execute ffmpeg for frame decode")?;
    if !output.status.success() || output.stdout.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("ffmpeg frame decode failed: {}", err.trim()));
    }

    decode_image_bytes_to_bgra_frame(&output.stdout)
}

/// Converts PNG/JPEG/WebP image bytes to a BGRA `image::Frame` suitable for GPUI `RenderImage`.
pub fn decode_image_bytes_to_bgra_frame(bytes: &[u8]) -> Result<Frame> {
    let mut rgba: RgbaImage = image::load_from_memory(bytes)
        .context("Failed to decode image bytes")?
        .to_rgba8();

    // GPUI expects BGRA byte order in RenderImage frames.
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }

    Ok(Frame::new(rgba))
}

/// Decodes an entire horizontal timeline filmstrip in a single FFmpeg pass,
/// returning a ready-to-upload BGRA `image::Frame` (`cols * tile_w` by `tile_h`).
pub fn decode_filmstrip_bgra(
    video_path: &Path,
    duration_sec: f64,
    cols: u32,
    tile_w: u32,
    tile_h: u32,
) -> Result<Frame> {
    let cols = cols.clamp(4, 28);
    let dur = duration_sec.max(0.5);
    let fps = (cols as f64) / dur;
    let vf = format!(
        "fps={fps:.5},scale={tile_w}:{tile_h}:force_original_aspect_ratio=increase,crop={tile_w}:{tile_h},tile={cols}x1"
    );

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(video_path)
        .args([
            "-vf",
            &vf,
            "-frames:v",
            "1",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "-",
        ]);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let output = cmd
        .output()
        .context("Failed to execute ffmpeg for filmstrip decode")?;
    if !output.status.success() || output.stdout.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("ffmpeg filmstrip decode failed: {}", err.trim()));
    }

    decode_image_bytes_to_bgra_frame(&output.stdout)
}
