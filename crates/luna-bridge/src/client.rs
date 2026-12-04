use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use luna_core::{
    AppSettings, HealthResponse, JobStatus, ProcessRequest, ProcessStartResponse,
    SettingsUpdateRequest, StudioProject, StudioRenderJob, VaultProjectsResponse,
    VideoInfoRequest, VideoInfoResponse,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

#[derive(Clone)]
pub struct LunaApiClient {
    base_url: String,
    http: reqwest::Client,
}

impl LunaApiClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .context("Failed to initialize HTTP client")?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn absolute_url(&self, path_or_url: &str) -> String {
        if path_or_url.starts_with("http://") || path_or_url.starts_with("https://") {
            path_or_url.to_string()
        } else if path_or_url.starts_with('/') {
            format!("{}{}", self.base_url, path_or_url)
        } else {
            format!("{}/{}", self.base_url, path_or_url)
        }
    }

    async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self.http.get(&url).send().await.with_context(|| format!("GET {path}"))?;
        parse_response(resp).await
    }

    async fn post_json<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .http
            .post(&url)
            .json(body)
            .send()
            .await
            .with_context(|| format!("POST {path}"))?;
        parse_response(resp).await
    }

    async fn patch_json<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .http
            .patch(&url)
            .json(body)
            .send()
            .await
            .with_context(|| format!("PATCH {path}"))?;
        parse_response(resp).await
    }

    async fn delete_json<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .http
            .delete(&url)
            .send()
            .await
            .with_context(|| format!("DELETE {path}"))?;
        parse_response(resp).await
    }

    pub async fn health(&self) -> Result<HealthResponse> {
        self.get_json("/api/health").await
    }

    pub async fn video_info(&self, url: &str) -> Result<VideoInfoResponse> {
        self.post_json(
            "/api/info",
            &VideoInfoRequest {
                url: url.trim().to_string(),
            },
        )
        .await
    }

    pub async fn start_process(&self, req: &ProcessRequest) -> Result<ProcessStartResponse> {
        self.post_json("/api/process", req).await
    }

    pub async fn job_status(&self, job_id: &str) -> Result<JobStatus> {
        self.get_json(&format!("/api/status/{job_id}")).await
    }

    pub async fn cancel_job(&self, job_id: &str) -> Result<Value> {
        self.post_json(&format!("/api/cancel/{job_id}"), &json!({})).await
    }

    pub async fn retry_job(&self, job_id: &str) -> Result<ProcessStartResponse> {
        self.post_json(&format!("/api/retry/{job_id}"), &json!({})).await
    }

    pub async fn list_vault_projects(&self) -> Result<VaultProjectsResponse> {
        self.get_json("/api/vault/projects").await
    }

    pub async fn rename_project(&self, project_id: &str, new_name: &str) -> Result<Value> {
        self.patch_json(
            &format!("/api/vault/project/{project_id}/rename"),
            &json!({ "new_name": new_name }),
        )
        .await
    }

    pub async fn delete_project(&self, project_id: &str) -> Result<Value> {
        self.delete_json(&format!("/api/vault/project/{project_id}")).await
    }

    pub async fn delete_vault_item(&self, item_id: &str) -> Result<Value> {
        self.delete_json(&format!("/api/vault/{item_id}")).await
    }

    pub async fn rename_vault_item(
        &self,
        item_id: &str,
        new_name: &str,
        title_only: bool,
    ) -> Result<Value> {
        self.patch_json(
            &format!("/api/vault/item/{item_id}/rename"),
            &json!({ "new_name": new_name, "title_only": title_only }),
        )
        .await
    }

    pub async fn get_settings(&self) -> Result<AppSettings> {
        self.get_json("/api/settings").await
    }

    pub async fn save_settings(&self, req: &SettingsUpdateRequest) -> Result<Value> {
        self.post_json("/api/settings", req).await
    }

    pub async fn test_key(&self, provider: &str, api_key: Option<&str>, base_url: Option<&str>) -> Result<Value> {
        self.post_json(
            "/api/settings/test-key",
            &json!({
                "provider": provider,
                "api_key": api_key,
                "base_url": base_url,
            }),
        )
        .await
    }

    pub async fn upload_cookies(&self, content: &str) -> Result<Value> {
        self.post_json("/api/settings/upload-cookies", &json!({ "content": content }))
            .await
    }

    pub async fn check_system(&self) -> Result<Value> {
        self.post_json("/api/settings/check-system", &json!({})).await
    }

    pub async fn check_update(&self) -> Result<Value> {
        self.get_json("/api/system/check-update").await
    }

    pub async fn load_studio_project(&self, project_id: &str) -> Result<StudioProject> {
        self.get_json(&format!("/api/studio/{project_id}")).await
    }

    pub async fn save_studio_state(&self, project_id: &str, state: &Value) -> Result<Value> {
        self.post_json(&format!("/api/studio/{project_id}/save"), state)
            .await
    }

    pub async fn start_studio_export(
        &self,
        project_id: &str,
        clip_id: &str,
        payload: &Value,
    ) -> Result<StudioRenderJob> {
        self.post_json(&format!("/api/studio/{project_id}/jobs/{clip_id}"), payload)
            .await
    }

    pub async fn studio_job_status(&self, job_id: &str) -> Result<StudioRenderJob> {
        self.get_json(&format!("/api/studio/jobs/{job_id}")).await
    }

    pub async fn cancel_studio_job(&self, job_id: &str) -> Result<Value> {
        self.post_json(&format!("/api/studio/jobs/{job_id}/cancel"), &json!({}))
            .await
    }

    pub async fn detect_silence(&self, project_id: &str, clip_id: &str) -> Result<Value> {
        self.post_json(
            &format!("/api/studio/{project_id}/detect-silence/{clip_id}"),
            &json!({}),
        )
        .await
    }

    pub async fn upload_studio_music(
        &self,
        project_id: &str,
        clip_id: &str,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<Value> {
        let mut url = url::Url::parse(&self.absolute_url(&format!("/api/studio/{project_id}/music")))
            .context("invalid studio music upload URL")?;
        url.query_pairs_mut()
            .append_pair("clip_id", clip_id)
            .append_pair("filename", filename);
        let resp = self
            .http
            .post(url)
            .body(bytes)
            .send()
            .await
            .context("POST studio music upload")?;
        parse_response(resp).await
    }

    pub async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let full = self.absolute_url(url);
        let resp = self.http.get(&full).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("HTTP {} fetching {}", resp.status(), full));
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

async fn parse_response<T: DeserializeOwned>(resp: reqwest::Response) -> Result<T> {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let detail = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("detail").and_then(|d| d.as_str()).map(ToOwned::to_owned))
            .unwrap_or_else(|| {
                if text.trim().is_empty() {
                    status.to_string()
                } else {
                    text.clone()
                }
            });
        return Err(anyhow!("{detail}"));
    }
    serde_json::from_str(&text)
        .with_context(|| format!("Failed to parse JSON response ({status}): {text}"))
}
