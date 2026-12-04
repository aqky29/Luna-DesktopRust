use std::sync::{Arc, Mutex};

use luna_bridge::{LunaApiClient, SidecarHandle};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendStatus {
    Starting,
    Connected { base_url: String, managed: bool },
    Error(String),
}

#[derive(Clone)]
pub struct SharedRuntime {
    pub tokio: tokio::runtime::Handle,
    pub client: Arc<Mutex<Option<LunaApiClient>>>,
    pub sidecar: Arc<Mutex<Option<SidecarHandle>>>,
    pub storage_root: Arc<Mutex<String>>,
}

impl SharedRuntime {
    pub fn new(tokio: tokio::runtime::Handle) -> Self {
        Self {
            tokio,
            client: Arc::new(Mutex::new(None)),
            sidecar: Arc::new(Mutex::new(None)),
            storage_root: Arc::new(Mutex::new(String::new())),
        }
    }

    pub fn api(&self) -> Option<LunaApiClient> {
        self.client.lock().ok().and_then(|g| g.clone())
    }

    pub fn set_connected(&self, handle: SidecarHandle, client: LunaApiClient) {
        if let Ok(mut guard) = self.client.lock() {
            *guard = Some(client);
        }
        if let Ok(mut guard) = self.sidecar.lock() {
            *guard = Some(handle);
        }
    }

    pub fn set_storage_root(&self, root: String) {
        if let Ok(mut guard) = self.storage_root.lock() {
            *guard = root;
        }
    }

    pub fn storage_root(&self) -> String {
        self.storage_root
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.sidecar.lock() {
            if let Some(mut handle) = guard.take() {
                handle.stop();
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveRoute {
    Home,
    Vault,
    Studio,
    Guide,
    Settings,
}

#[derive(Debug, Clone)]
pub enum ShellEvent {
    OpenStudio {
        project_id: String,
        clip_id: Option<String>,
    },
    OpenVaultDetail(String),
    Navigate(ActiveRoute),
    Toast { message: String, is_error: bool },
}
