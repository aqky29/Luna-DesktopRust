use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    #[serde(rename = "youtube")]
    YouTube,
    #[serde(rename = "instagram")]
    Instagram,
    #[serde(rename = "tiktok")]
    TikTok,
    #[serde(other)]
    Unknown,
}

impl Platform {
    pub fn label(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::Instagram => "Instagram",
            Self::TikTok => "TikTok",
            Self::Unknown => "Video",
        }
    }

    pub fn detect_from_url(url: &str) -> Self {
        let lower = url.to_ascii_lowercase();
        if lower.contains("youtube.com") || lower.contains("youtu.be") {
            Self::YouTube
        } else if lower.contains("instagram.com") || lower.contains("instagr.am") {
            Self::Instagram
        } else if lower.contains("tiktok.com") {
            Self::TikTok
        } else {
            Self::Unknown
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessMode {
    YouTubeVideo,
    YouTubeMp3,
    YouTubeTrimmer,
    AiShortClips,
    InstagramReels,
    TikTokVideo,
    TikTokMp3,
}

impl ProcessMode {
    pub fn action_id(self) -> &'static str {
        match self {
            Self::YouTubeVideo => "type_yt_video",
            Self::YouTubeMp3 => "type_yt_mp3",
            Self::YouTubeTrimmer => "type_yt_clip",
            Self::AiShortClips => "type_yt_ai_clip",
            Self::InstagramReels => "type_ig_reels",
            Self::TikTokVideo => "type_tt_video",
            Self::TikTokMp3 => "type_tt_mp3",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::YouTubeVideo => "Full HD Video",
            Self::YouTubeMp3 => "Audio MP3",
            Self::YouTubeTrimmer => "Video Trimmer",
            Self::AiShortClips => "AI Short Clips",
            Self::InstagramReels => "Instagram Reels",
            Self::TikTokVideo => "TikTok Video",
            Self::TikTokMp3 => "TikTok Audio MP3",
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::YouTubeVideo,
            Self::AiShortClips,
            Self::YouTubeMp3,
            Self::YouTubeTrimmer,
            Self::InstagramReels,
            Self::TikTokVideo,
            Self::TikTokMp3,
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoInfoRequest {
    pub url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VideoInfoResponse {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub resolved_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrimSegment {
    pub start_time: String,
    pub end_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessRequest {
    pub url: String,
    pub action: String,
    pub num_clips: u32,
    pub aspect_ratio: String,
    pub use_face_detect: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_mode: Option<String>,
    pub quality: String,
    pub fps: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip_language: Option<String>,
    pub start_time: String,
    pub end_time: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segments: Option<Vec<TrimSegment>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_mode: Option<String>,
}

impl Default for ProcessRequest {
    fn default() -> Self {
        Self {
            url: String::new(),
            action: ProcessMode::YouTubeVideo.action_id().to_string(),
            num_clips: 5,
            aspect_ratio: "9:16".to_string(),
            use_face_detect: false,
            layout_mode: None,
            quality: "1080".to_string(),
            fps: "auto".to_string(),
            clip_language: Some("id".to_string()),
            start_time: "00:00".to_string(),
            end_time: "00:30".to_string(),
            segments: None,
            workspace_name: None,
            workspace_mode: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProcessStartResponse {
    pub job_id: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct JobResultItem {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub vault_url: Option<String>,
    #[serde(default)]
    pub start_time: Option<Value>,
    #[serde(default)]
    pub end_time: Option<Value>,
    #[serde(default)]
    pub score: Option<i64>,
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub size_mb: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct JobStatus {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub stage_detail: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub workspace_name: Option<String>,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub retryable: bool,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub logs: Vec<String>,
    #[serde(default)]
    pub results: Vec<JobResultItem>,
}

impl JobStatus {
    pub fn is_finished(&self) -> bool {
        matches!(
            self.status.as_str(),
            "completed" | "failed" | "cancelled"
        )
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultFileRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default, alias = "file_path")]
    pub path: Option<String>,
    #[serde(default)]
    pub relative_path: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default, alias = "cover_path", alias = "thumbnail_path")]
    pub thumbnail: Option<String>,
    #[serde(default, alias = "file_size")]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub size_mb: Option<f64>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default, alias = "virality_score")]
    pub score: Option<Value>,
    #[serde(default)]
    pub start_time: Option<Value>,
    #[serde(default)]
    pub end_time: Option<Value>,
    #[serde(default)]
    pub aspect_ratio: Option<String>,
    #[serde(default)]
    pub ratio: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub file_type: Option<String>,
    #[serde(default)]
    pub media_type: Option<String>,
}

impl VaultFileRecord {
    pub fn score_int(&self) -> Option<i64> {
        match self.score.as_ref()? {
            Value::Number(n) => n
                .as_i64()
                .or_else(|| n.as_f64().map(|f| f.round() as i64)),
            Value::String(s) => s.trim().parse::<f64>().ok().map(|f| f.round() as i64),
            _ => None,
        }
    }

    pub fn format_time_value(val: Option<&Value>, fallback: &str) -> String {
        match val {
            Some(Value::Number(n)) => format_duration(n.as_f64().unwrap_or(0.0)),
            Some(Value::String(s)) if !s.trim().is_empty() => {
                if let Ok(sec) = s.trim().parse::<f64>() {
                    format_duration(sec)
                } else {
                    s.trim().to_string()
                }
            }
            _ => fallback.to_string(),
        }
    }

    pub fn start_time_display(&self) -> String {
        Self::format_time_value(self.start_time.as_ref(), "00:00")
    }

    pub fn end_time_display(&self) -> String {
        Self::format_time_value(self.end_time.as_ref(), "00:30")
    }

    pub fn is_video(&self) -> bool {
        let lower = self.filename.to_ascii_lowercase();
        lower.ends_with(".mp4")
            || lower.ends_with(".mkv")
            || lower.ends_with(".mov")
            || lower.ends_with(".webm")
    }

    pub fn is_audio(&self) -> bool {
        let lower = self.filename.to_ascii_lowercase();
        lower.ends_with(".mp3")
            || lower.ends_with(".m4a")
            || lower.ends_with(".wav")
            || lower.ends_with(".flac")
            || lower.ends_with(".ogg")
    }

    pub fn orientation(&self) -> &'static str {
        if let (Some(w), Some(h)) = (self.width, self.height) {
            if w > 0 && h > 0 {
                if w == h {
                    return "square";
                }
                return if w > h { "landscape" } else { "portrait" };
            }
        }
        let ratio = self
            .aspect_ratio
            .as_deref()
            .or(self.ratio.as_deref())
            .unwrap_or("")
            .trim();
        match ratio {
            "9:16" | "4:5" | "portrait" => "portrait",
            "1:1" | "square" => "square",
            "16:9" | "landscape" => "landscape",
            _ => "landscape",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultProject {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub workspace_name: String,
    #[serde(default)]
    pub source_title: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub source_channel: Option<String>,
    #[serde(default)]
    pub uploader: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub aspect_ratio: Option<String>,
    #[serde(default)]
    pub crop_ratio: Option<String>,
    #[serde(default)]
    pub transcribe_provider: Option<String>,
    #[serde(default)]
    pub folder_path: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub created_at: Option<Value>,
    #[serde(default)]
    pub saved_at: Option<f64>,
    #[serde(default)]
    pub total_size_bytes: Option<u64>,
    #[serde(default)]
    pub file_count: Option<usize>,
    #[serde(default, rename = "virtual")]
    pub virtual_project: bool,
    #[serde(default)]
    pub files: Vec<VaultFileRecord>,
}

impl VaultProject {
    pub fn display_name(&self) -> &str {
        if !self.workspace_name.trim().is_empty() {
            &self.workspace_name
        } else if let Some(ref title) = self.source_title {
            if !title.trim().is_empty() {
                return title;
            }
            &self.project_id
        } else {
            &self.project_id
        }
    }

    pub fn is_trim_project(&self) -> bool {
        let action = self.action.as_deref().unwrap_or("").to_ascii_lowercase();
        let cat = self.category.as_deref().unwrap_or("").to_ascii_lowercase();
        action == "type_yt_clip" || action == "manual_clip" || cat.contains("trim")
    }

    pub fn is_ai_clipper_canvas(&self) -> bool {
        let action = self.action.as_deref().unwrap_or("").to_ascii_lowercase();
        let cat = self.category.as_deref().unwrap_or("").to_ascii_lowercase();
        action.contains("ai_clip")
            || cat.contains("ai-clip")
            || self.is_trim_project()
    }

    pub fn is_audio_project(&self) -> bool {
        let action = self.action.as_deref().unwrap_or("").to_ascii_lowercase();
        let cat = self.category.as_deref().unwrap_or("").to_ascii_lowercase();
        action.contains("mp3") || cat.contains("audio")
    }

    pub fn supports_studio(&self) -> bool {
        if self.is_audio_project() {
            return false;
        }
        self.files.iter().any(VaultFileRecord::is_video)
    }

    pub fn total_files_bytes(&self) -> u64 {
        let summed: u64 = self.files.iter().filter_map(|f| f.size_bytes).sum();
        if summed > 0 {
            summed
        } else {
            self.total_size_bytes.unwrap_or(0)
        }
    }

    pub fn created_timestamp(&self) -> f64 {
        if let Some(ts) = self.saved_at {
            if ts > 0.0 {
                return ts;
            }
        }
        match &self.created_at {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
            Some(Value::String(s)) => s.parse::<f64>().unwrap_or(0.0),
            _ => 0.0,
        }
    }

    pub fn external_source_url(&self) -> Option<&str> {
        self.source_url
            .as_deref()
            .or(self.url.as_deref())
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
    }

    pub fn source_channel_name(&self) -> &str {
        self.channel
            .as_deref()
            .or(self.source_channel.as_deref())
            .or(self.uploader.as_deref())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("YouTube")
    }

    pub fn detected_aspect_ratio(&self) -> &str {
        self.aspect_ratio
            .as_deref()
            .or(self.crop_ratio.as_deref())
            .or_else(|| {
                self.files
                    .first()
                    .and_then(|f| f.aspect_ratio.as_deref().or(f.ratio.as_deref()))
            })
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("9:16")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StorageStats {
    #[serde(default)]
    pub storage_root: String,
    #[serde(default)]
    pub total_files: usize,
    #[serde(default, alias = "total_bytes")]
    pub total_size_bytes: u64,
    #[serde(default, alias = "total_mb")]
    pub total_size_mb: f64,
    #[serde(default, alias = "total_gb")]
    pub total_size_gb: f64,
    #[serde(default)]
    pub total_size_display: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultProjectsResponse {
    #[serde(default)]
    pub projects: Vec<VaultProject>,
    #[serde(default)]
    pub stats: StorageStats,
    #[serde(default)]
    pub next_workspace_index: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CookieStatus {
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SystemStatus {
    #[serde(default)]
    pub ffmpeg: bool,
    #[serde(default)]
    pub ytdlp: String,
    #[serde(default)]
    pub js_runtime: bool,
    #[serde(default)]
    pub opencv: bool,
    #[serde(default)]
    pub storage: bool,
    #[serde(default)]
    pub cookies: CookieStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub llm_provider: String,
    #[serde(default)]
    pub transcribe_provider: String,
    #[serde(default)]
    pub clip_language: String,
    #[serde(default)]
    pub studio_background: String,
    #[serde(default)]
    pub openai_api_key: String,
    #[serde(default)]
    pub has_openai_api_key: bool,
    #[serde(default)]
    pub openai_base_url: String,
    #[serde(default)]
    pub openai_model: String,
    #[serde(default)]
    pub gemini_api_key: String,
    #[serde(default)]
    pub has_gemini_api_key: bool,
    #[serde(default)]
    pub gemini_model: String,
    #[serde(default)]
    pub groq_api_key: String,
    #[serde(default)]
    pub has_groq_api_key: bool,
    #[serde(default)]
    pub groq_model: String,
    #[serde(default)]
    pub elevenlabs_api_key: String,
    #[serde(default)]
    pub has_elevenlabs_api_key: bool,
    #[serde(default)]
    pub elevenlabs_model: String,
    #[serde(default)]
    pub storage_dir: String,
    #[serde(default)]
    pub status: SystemStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SettingsUpdateRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcribe_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openai_api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openai_base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openai_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gemini_api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groq_api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elevenlabs_api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migrate_files: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubtitleCue {
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StudioSegment {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "sourceStart", alias = "start")]
    pub start: f64,
    #[serde(default, rename = "sourceEnd", alias = "end")]
    pub end: f64,
    #[serde(default = "default_volume")]
    pub volume: u32,
    #[serde(default = "default_speed")]
    pub speed: f64,
    #[serde(default, rename = "speedMode")]
    pub speed_mode: String,
    #[serde(default, rename = "curvePreset")]
    pub curve_preset: String,
    #[serde(default, rename = "curvePoints")]
    pub curve_points: Vec<f64>,
    #[serde(default, rename = "curvePositions")]
    pub curve_positions: Vec<f64>,
    #[serde(default = "default_crop_center", rename = "cropX", alias = "cropPos")]
    pub crop_x: f64,
    #[serde(default = "default_crop_center", rename = "cropY")]
    pub crop_y: f64,
}

fn default_speed() -> f64 {
    1.0
}

fn default_volume() -> u32 {
    100
}

fn default_crop_center() -> f64 {
    50.0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StudioColorConfig {
    #[serde(default)]
    pub look: String,
    #[serde(default)]
    pub brightness: f64,
    #[serde(default)]
    pub contrast: f64,
    #[serde(default)]
    pub saturation: f64,
    #[serde(default)]
    pub exposure: f64,
    #[serde(default)]
    pub temperature: f64,
    #[serde(default)]
    pub vignette: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StudioClip {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tags: String,
    #[serde(default)]
    pub caption: String,
    #[serde(default)]
    pub score: Option<i64>,
    #[serde(default)]
    pub src: String,
    #[serde(default)]
    pub dur: f64,
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(default)]
    pub cues: Vec<SubtitleCue>,
    #[serde(default, rename = "cropRatio")]
    pub crop_ratio: String,
    #[serde(default)]
    pub fade: f64,
    #[serde(default)]
    pub color: StudioColorConfig,
    #[serde(default, rename = "origMuted")]
    pub orig_muted: bool,
    #[serde(default)]
    pub segments: Vec<StudioSegment>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StudioUiState {
    #[serde(default, rename = "subStyle")]
    pub sub_style: String,
    #[serde(default, rename = "subSize")]
    pub sub_size: String,
    #[serde(default, rename = "customScale")]
    pub custom_scale: i32,
    #[serde(default, rename = "subPos")]
    pub sub_pos: String,
    #[serde(default, rename = "posX")]
    pub pos_x: f64,
    #[serde(default, rename = "posY")]
    pub pos_y: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StudioProject {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub workspace_name: String,
    #[serde(default)]
    pub clips: Vec<StudioClip>,
    #[serde(default)]
    pub ui: StudioUiState,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StudioRenderJob {
    #[serde(default, alias = "jobId", alias = "id")]
    pub job_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default, alias = "downloadUrl")]
    pub download_url: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

impl StudioRenderJob {
    pub fn is_done(&self) -> bool {
        matches!(self.status.as_str(), "done" | "completed")
    }

    pub fn is_failed(&self) -> bool {
        matches!(self.status.as_str(), "error" | "failed")
    }

    pub fn is_cancelled(&self) -> bool {
        self.status == "cancelled"
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HealthResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub version: String,
}

pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "00:00".to_string();
    }
    let total = seconds.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_platforms() {
        assert_eq!(
            Platform::detect_from_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            Platform::YouTube
        );
        assert_eq!(
            Platform::detect_from_url("https://youtu.be/dQw4w9WgXcQ"),
            Platform::YouTube
        );
        assert_eq!(
            Platform::detect_from_url("https://www.instagram.com/reel/abc/"),
            Platform::Instagram
        );
        assert_eq!(
            Platform::detect_from_url("https://www.tiktok.com/@user/video/123"),
            Platform::TikTok
        );
    }

    #[test]
    fn parses_settings_payload_from_python_backend() {
        let raw = r#"{
            "llm_provider": "gemini",
            "transcribe_provider": "groq",
            "clip_language": "id",
            "studio_background": "obsidian",
            "openai_api_key": "",
            "has_openai_api_key": false,
            "openai_base_url": "https://api.openai.com/v1",
            "openai_model": "gpt-4o-mini",
            "gemini_api_key": "AIza...1234",
            "has_gemini_api_key": true,
            "gemini_model": "gemini-3.8-flash",
            "groq_api_key": "",
            "has_groq_api_key": false,
            "groq_model": "whisper-large-v3-turbo",
            "elevenlabs_api_key": "",
            "has_elevenlabs_api_key": false,
            "elevenlabs_model": "scribe_v3",
            "storage_dir": "D:\\Luna-Media",
            "status": {
                "ffmpeg": true,
                "ytdlp": "2026.10.26",
                "js_runtime": true,
                "opencv": true,
                "storage": true,
                "cookies": { "exists": false, "name": "cookies.txt", "size": "0 KB" }
            }
        }"#;
        let parsed: AppSettings = serde_json::from_str(raw).expect("valid AppSettings JSON");
        assert_eq!(parsed.llm_provider, "gemini");
        assert!(parsed.has_gemini_api_key);
        assert!(parsed.status.ffmpeg);
        assert!(parsed.status.js_runtime);
    }

    #[test]
    fn formats_durations_and_sizes() {
        assert_eq!(format_duration(0.0), "00:00");
        assert_eq!(format_duration(65.0), "01:05");
        assert_eq!(format_duration(3661.0), "01:01:01");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024 * 1024 * 25), "25.0 MB");
    }

    #[test]
    fn parses_studio_camelcase_segment_and_job_responses() {
        let seg_raw = r#"{
            "id": "seg_1",
            "sourceStart": 1.25,
            "sourceEnd": 19.5,
            "volume": 100,
            "speedMode": "normal",
            "speed": 1.0,
            "cropX": 50.0,
            "cropY": 50.0
        }"#;
        let seg: StudioSegment = serde_json::from_str(seg_raw).expect("valid StudioSegment");
        assert_eq!(seg.start, 1.25);
        assert_eq!(seg.end, 19.5);

        let start_raw = r#"{"ok": true, "jobId": "stj_1234567890"}"#;
        let started: StudioRenderJob = serde_json::from_str(start_raw).expect("valid start job");
        assert_eq!(started.job_id, "stj_1234567890");

        let done_raw = r#"{
            "id": "stj_1234567890",
            "status": "done",
            "stage": "Done",
            "progress": 100,
            "filename": "clip_1.mp4",
            "downloadUrl": "/api/studio/p1/download-export/clip_1.mp4"
        }"#;
        let done: StudioRenderJob = serde_json::from_str(done_raw).expect("valid done job");
        assert!(done.is_done());
        assert_eq!(done.job_id, "stj_1234567890");
        assert_eq!(
            done.download_url.as_deref(),
            Some("/api/studio/p1/download-export/clip_1.mp4")
        );
    }

    #[test]
    fn parses_vault_stats_and_file_size_aliases() {
        let raw = r#"{
            "projects": [{
                "project_id": "proj_1",
                "workspace_name": "Workspace 01",
                "action": "type_ai_clip",
                "channel": "Raymond Chin",
                "files": [{
                    "id": "f1",
                    "filename": "clip_1.mp4",
                    "file_path": "D:\\Luna-Media\\clip_1.mp4",
                    "file_size": 10485760,
                    "virality_score": 95,
                    "start_time": 407.56,
                    "end_time": 437.88,
                    "aspect_ratio": "9:16"
                }]
            }],
            "stats": {
                "storage_root": "D:\\Luna-Media",
                "total_files": 10,
                "total_bytes": 52428800,
                "total_mb": 50.0,
                "total_gb": 0.05
            }
        }"#;
        let resp: VaultProjectsResponse = serde_json::from_str(raw).expect("valid vault response");
        assert_eq!(resp.stats.total_files, 10);
        assert_eq!(resp.stats.total_size_bytes, 52_428_800);
        assert_eq!(resp.projects[0].total_files_bytes(), 10_485_760);
        assert_eq!(resp.projects[0].files[0].score_int(), Some(95));
        assert_eq!(resp.projects[0].files[0].start_time_display(), "06:48");
        assert_eq!(resp.projects[0].files[0].end_time_display(), "07:18");
        assert!(resp.projects[0].is_ai_clipper_canvas());
    }

    #[test]
    fn serializes_process_request_layout_mode() {
        let mut req = ProcessRequest::default();
        let default_json = serde_json::to_string(&req).expect("serialize default");
        assert!(!default_json.contains("layout_mode"));

        req.layout_mode = Some("gaming".to_string());
        let gaming_json = serde_json::to_string(&req).expect("serialize gaming");
        assert!(gaming_json.contains("\"layout_mode\":\"gaming\""));
    }
}
