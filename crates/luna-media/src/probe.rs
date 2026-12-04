use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VideoProbeInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
}

#[derive(Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    #[serde(default)]
    format: Option<FfprobeFormat>,
}

#[derive(Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    r_frame_rate: Option<String>,
    duration: Option<String>,
}

#[derive(Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
}

pub fn probe_video(path: &Path) -> Result<VideoProbeInfo> {
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "stream=codec_type,width,height,r_frame_rate,duration:format=duration",
        "-of",
        "json",
    ])
    .arg(path);

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let output = cmd.output().context("Failed to execute ffprobe")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("ffprobe failed: {}", stderr.trim()));
    }

    let parsed: FfprobeOutput =
        serde_json::from_slice(&output.stdout).context("Invalid ffprobe JSON output")?;

    let mut info = VideoProbeInfo::default();
    if let Some(fmt) = parsed.format {
        if let Some(d) = fmt.duration.and_then(|s| s.parse::<f64>().ok()) {
            info.duration = d;
        }
    }

    for stream in parsed.streams {
        match stream.codec_type.as_deref() {
            Some("video") => {
                info.width = stream.width.unwrap_or(0);
                info.height = stream.height.unwrap_or(0);
                if let Some(rate) = stream.r_frame_rate {
                    info.fps = parse_rational(&rate).unwrap_or(30.0);
                }
                if info.duration <= 0.0 {
                    if let Some(d) = stream.duration.and_then(|s| s.parse::<f64>().ok()) {
                        info.duration = d;
                    }
                }
            }
            Some("audio") => {
                info.has_audio = true;
            }
            _ => {}
        }
    }

    Ok(info)
}

fn parse_rational(raw: &str) -> Option<f64> {
    let (num, den) = raw.split_once('/')?;
    let n: f64 = num.parse().ok()?;
    let d: f64 = den.parse().ok()?;
    if d > 0.0 { Some(n / d) } else { None }
}
