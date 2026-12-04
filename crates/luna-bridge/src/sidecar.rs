use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use luna_core::{resolve_backend_dir, resolve_python_executable};
use tracing::{info, warn};

#[cfg(windows)]
mod win_job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    pub struct JobGuard(HANDLE);

    // SAFETY: HANDLE is an opaque OS kernel handle safe to move between threads
    // and only closed on Drop.
    unsafe impl Send for JobGuard {}
    unsafe impl Sync for JobGuard {}

    impl JobGuard {
        pub fn attach(child: &Child) -> Option<Self> {
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    CloseHandle(job);
                    return None;
                }
                let proc_handle = child.as_raw_handle() as HANDLE;
                if AssignProcessToJobObject(job, proc_handle) == 0 {
                    CloseHandle(job);
                    return None;
                }
                Some(Self(job))
            }
        }
    }

    impl Drop for JobGuard {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

pub struct SidecarHandle {
    base_url: String,
    child: Option<Child>,
    #[cfg(windows)]
    _job_guard: Option<win_job::JobGuard>,
    backend_dir: Option<PathBuf>,
}

impl SidecarHandle {
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn backend_dir(&self) -> Option<&PathBuf> {
        self.backend_dir.as_ref()
    }

    pub fn is_managed(&self) -> bool {
        self.child.is_some()
    }

    /// Connect to an existing `LUNA_URL` if provided, or spawn a managed local
    /// Python sidecar bound to an ephemeral loopback port.
    pub async fn start_or_connect() -> Result<Self> {
        if let Ok(existing) = std::env::var("LUNA_URL") {
            let trimmed = existing.trim().trim_end_matches('/').to_string();
            if !trimmed.is_empty() {
                info!("Connecting to external Luna backend at {trimmed}");
                let handle = Self {
                    base_url: trimmed,
                    child: None,
                    #[cfg(windows)]
                    _job_guard: None,
                    backend_dir: resolve_backend_dir(),
                };
                handle.wait_until_ready(Duration::from_secs(10)).await?;
                return Ok(handle);
            }
        }

        let backend_dir = resolve_backend_dir().ok_or_else(|| {
            anyhow!(
                "Could not locate Luna Python backend (luna/app.py). Set LUNA_BACKEND_DIR to your Luna folder."
            )
        })?;
        let python = resolve_python_executable(&backend_dir);
        let port = pick_free_port()?;
        let base_url = format!("http://127.0.0.1:{port}");

        info!(
            "Starting managed Luna sidecar at {base_url} using {:?} in {:?}",
            python, backend_dir
        );

        let mut cmd = Command::new(&python);
        cmd.current_dir(&backend_dir)
            .args([
                "-m",
                "uvicorn",
                "luna.app:app",
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--log-level",
                "warning",
            ])
            .env("LUNA_HOST", "127.0.0.1")
            .env("LUNA_PORT", port.to_string())
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child = cmd.spawn().with_context(|| {
            format!(
                "Failed to spawn Luna sidecar with {:?} in {:?}",
                python, backend_dir
            )
        })?;

        #[cfg(windows)]
        let job_guard = win_job::JobGuard::attach(&child);

        let mut handle = Self {
            base_url,
            child: Some(child),
            #[cfg(windows)]
            _job_guard: job_guard,
            backend_dir: Some(backend_dir),
        };

        if let Err(err) = handle.wait_until_ready(Duration::from_secs(30)).await {
            handle.stop();
            return Err(err);
        }

        Ok(handle)
    }

    async fn wait_until_ready(&self, timeout: Duration) -> Result<()> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()?;
        let deadline = Instant::now() + timeout;
        let health_url = format!("{}/api/health", self.base_url);
        let fallback_url = format!("{}/api/settings", self.base_url);

        while Instant::now() < deadline {
            if let Ok(resp) = client.get(&health_url).send().await {
                if resp.status().is_success() {
                    return Ok(());
                }
            }
            if let Ok(resp) = client.get(&fallback_url).send().await {
                if resp.status().is_success() {
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        Err(anyhow!(
            "Luna backend at {} did not respond within {}s",
            self.base_url,
            timeout.as_secs()
        ))
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            if let Err(err) = child.kill() {
                warn!("Failed to kill Luna sidecar process: {err}");
            }
            let _ = child.wait();
        }
    }
}

impl Drop for SidecarHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn pick_free_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").context("Unable to bind ephemeral port")?;
    Ok(listener.local_addr()?.port())
}
