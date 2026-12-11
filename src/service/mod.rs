pub mod elasticsearch;
pub mod kibana;
pub mod postgres;

use crate::config::{
    AppConfig, ElasticsearchServiceConfig, KibanaServiceConfig, PostgresServiceConfig, ServiceKind,
};
use crate::logger::LogStore;
use anyhow::Result;
use elasticsearch::ElasticsearchRuntime;
use kibana::KibanaRuntime;
use postgres::PostgresRuntime;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceStatus {
    Stopped,
    Initializing,
    Starting,
    Running { pid: Option<u32> },
    Stopping,
    Error(String),
}

impl ServiceStatus {
    pub fn label(&self) -> &str {
        match self {
            ServiceStatus::Stopped => "Stopped",
            ServiceStatus::Initializing => "Initializing...",
            ServiceStatus::Starting => "Starting...",
            ServiceStatus::Running { .. } => "Running",
            ServiceStatus::Stopping => "Stopping...",
            ServiceStatus::Error(_) => "Error",
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self, ServiceStatus::Running { .. })
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            ServiceStatus::Initializing | ServiceStatus::Starting | ServiceStatus::Stopping
        )
    }
}

#[derive(Debug, Clone)]
pub struct ServiceInspection {
    pub status: ServiceStatus,
    #[allow(dead_code)]
    pub bin_dir: Option<PathBuf>,
    pub binary_ready: bool,
    pub data_initialized: bool,
    pub version_text: Option<String>,
}

#[allow(dead_code)]
pub trait DevService: Send + Sync {
    fn id(&self) -> String;
    fn name(&self) -> String;
    fn kind(&self) -> ServiceKind;
    fn port(&self) -> u16;
    fn status(&self) -> ServiceStatus;
    fn start(&self) -> Result<()>;
    fn stop(&self) -> Result<()>;
    fn restart(&self) -> Result<()>;
}

pub struct ServiceManager {
    postgres: HashMap<String, Arc<PostgresRuntime>>,
    elasticsearch: HashMap<String, Arc<ElasticsearchRuntime>>,
    kibana: HashMap<String, Arc<KibanaRuntime>>,
    logs: LogStore,
    repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl ServiceManager {
    pub fn new(config: &AppConfig, logs: LogStore) -> Self {
        let mut mgr = Self {
            postgres: HashMap::new(),
            elasticsearch: HashMap::new(),
            kibana: HashMap::new(),
            logs,
            repaint_cb: None,
        };
        mgr.sync_with_config(config);
        mgr
    }

    pub fn set_repaint_callback(&mut self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.repaint_cb = Some(cb.clone());
        for rt in self.postgres.values() {
            rt.set_repaint_callback(cb.clone());
        }
        for rt in self.elasticsearch.values() {
            rt.set_repaint_callback(cb.clone());
        }
        for rt in self.kibana.values() {
            rt.set_repaint_callback(cb.clone());
        }
    }

    pub fn sync_with_config(&mut self, config: &AppConfig) {
        let runtime_root = config.root_path();

        // PostgreSQL
        let pg_ids: Vec<String> = config
            .postgres_services
            .iter()
            .map(|s| s.id.clone())
            .collect();
        self.postgres.retain(|id, _| pg_ids.contains(id));
        for svc_cfg in &config.postgres_services {
            if let Some(existing) = self.postgres.get(&svc_cfg.id) {
                existing.update_config(svc_cfg.clone(), runtime_root.clone());
            } else {
                let rt = Arc::new(PostgresRuntime::new(
                    svc_cfg.clone(),
                    runtime_root.clone(),
                    self.logs.clone(),
                ));
                if let Some(cb) = &self.repaint_cb {
                    rt.set_repaint_callback(cb.clone());
                }
                rt.probe_existing_process();
                self.postgres.insert(svc_cfg.id.clone(), rt);
            }
        }

        // Elasticsearch
        let es_ids: Vec<String> = config
            .elasticsearch_services
            .iter()
            .map(|s| s.id.clone())
            .collect();
        self.elasticsearch.retain(|id, _| es_ids.contains(id));
        for svc_cfg in &config.elasticsearch_services {
            if let Some(existing) = self.elasticsearch.get(&svc_cfg.id) {
                existing.update_config(svc_cfg.clone(), runtime_root.clone());
            } else {
                let rt = Arc::new(ElasticsearchRuntime::new(
                    svc_cfg.clone(),
                    runtime_root.clone(),
                    self.logs.clone(),
                ));
                if let Some(cb) = &self.repaint_cb {
                    rt.set_repaint_callback(cb.clone());
                }
                self.elasticsearch.insert(svc_cfg.id.clone(), rt);
            }
        }

        // Kibana
        let kb_ids: Vec<String> = config
            .kibana_services
            .iter()
            .map(|s| s.id.clone())
            .collect();
        self.kibana.retain(|id, _| kb_ids.contains(id));
        for svc_cfg in &config.kibana_services {
            if let Some(existing) = self.kibana.get(&svc_cfg.id) {
                existing.update_config(svc_cfg.clone(), runtime_root.clone());
            } else {
                let rt = Arc::new(KibanaRuntime::new(
                    svc_cfg.clone(),
                    runtime_root.clone(),
                    self.logs.clone(),
                ));
                if let Some(cb) = &self.repaint_cb {
                    rt.set_repaint_callback(cb.clone());
                }
                self.kibana.insert(svc_cfg.id.clone(), rt);
            }
        }
    }

    pub fn get_postgres(&self, id: &str) -> Option<Arc<PostgresRuntime>> {
        self.postgres.get(id).cloned()
    }

    pub fn get_elasticsearch(&self, id: &str) -> Option<Arc<ElasticsearchRuntime>> {
        self.elasticsearch.get(id).cloned()
    }

    pub fn get_kibana(&self, id: &str) -> Option<Arc<KibanaRuntime>> {
        self.kibana.get(id).cloned()
    }

    /// Start Kibana and automatically start its paired local Elasticsearch instance if stopped.
    pub fn start_kibana_with_es(&self, kibana_id: &str) -> Result<()> {
        let Some(kb_rt) = self.kibana.get(kibana_id) else {
            return Ok(());
        };
        let kb_cfg = kb_rt.snapshot_config();
        let target_url = kb_cfg.elasticsearch_url.trim().trim_end_matches('/');

        for es_rt in self.elasticsearch.values() {
            let es_url = es_rt.endpoint_url();
            if es_url.trim_end_matches('/') == target_url
                && es_rt.inspect().binary_ready
                && !es_rt.status().is_running()
                && !es_rt.status().is_busy()
            {
                self.logs.push(
                    &kb_cfg.id,
                    &kb_cfg.name,
                    crate::logger::LogLevel::Info,
                    format!(
                        "Otomatis menyalakan {} ({}) karena terhubung dengan Kibana...",
                        es_rt.name(),
                        es_url
                    ),
                );
                let _ = es_rt.start();
                break;
            }
        }

        kb_rt.start()
    }

    pub fn is_es_endpoint_running(&self, es_url: &str) -> bool {
        let target = es_url.trim().trim_end_matches('/');
        self.elasticsearch.values().any(|es| {
            es.endpoint_url().trim_end_matches('/') == target && es.status().is_running()
        })
    }

    pub fn status_of(&self, id: &str) -> ServiceStatus {
        if let Some(rt) = self.postgres.get(id) {
            return rt.status();
        }
        if let Some(rt) = self.elasticsearch.get(id) {
            return rt.status();
        }
        if let Some(rt) = self.kibana.get(id) {
            return rt.status();
        }
        ServiceStatus::Stopped
    }

    pub fn start_all(&self) {
        for rt in self.postgres.values() {
            if rt.inspect().binary_ready && !rt.status().is_running() && !rt.status().is_busy() {
                if let Err(e) = rt.start() {
                    self.logs
                        .system_error(format!("Gagal menjalankan {}: {}", rt.name(), e));
                }
            }
        }
        for rt in self.elasticsearch.values() {
            if rt.inspect().binary_ready && !rt.status().is_running() && !rt.status().is_busy() {
                if let Err(e) = rt.start() {
                    self.logs
                        .system_error(format!("Gagal menjalankan {}: {}", rt.name(), e));
                }
            }
        }
        for rt in self.kibana.values() {
            if rt.inspect().binary_ready && !rt.status().is_running() && !rt.status().is_busy() {
                if let Err(e) = rt.start() {
                    self.logs
                        .system_error(format!("Gagal menjalankan {}: {}", rt.name(), e));
                }
            }
        }
    }

    pub fn stop_all_blocking(&self) {
        // Stop Kibana first, then Elasticsearch, then PostgreSQL
        for rt in self.kibana.values() {
            if rt.status().is_running() || matches!(rt.status(), ServiceStatus::Starting) {
                let _ = rt.stop_blocking();
            }
        }
        for rt in self.elasticsearch.values() {
            if rt.status().is_running() || matches!(rt.status(), ServiceStatus::Starting) {
                let _ = rt.stop_blocking();
            }
        }
        for rt in self.postgres.values() {
            if rt.status().is_running() || matches!(rt.status(), ServiceStatus::Starting) {
                let _ = rt.stop_blocking();
            }
        }
    }

    pub fn stop_all_async(&self) {
        for rt in self.kibana.values() {
            if rt.status().is_running() || matches!(rt.status(), ServiceStatus::Starting) {
                let _ = rt.stop();
            }
        }
        for rt in self.elasticsearch.values() {
            if rt.status().is_running() || matches!(rt.status(), ServiceStatus::Starting) {
                let _ = rt.stop();
            }
        }
        for rt in self.postgres.values() {
            if rt.status().is_running() || matches!(rt.status(), ServiceStatus::Starting) {
                let _ = rt.stop();
            }
        }
    }

    pub fn running_count(&self) -> usize {
        self.postgres
            .values()
            .filter(|rt| rt.status().is_running())
            .count()
            + self
                .elasticsearch
                .values()
                .filter(|rt| rt.status().is_running())
                .count()
            + self
                .kibana
                .values()
                .filter(|rt| rt.status().is_running())
                .count()
    }

    pub fn total_count(&self) -> usize {
        self.postgres.len() + self.elasticsearch.len() + self.kibana.len()
    }

    pub fn update_postgres_config(&self, cfg: PostgresServiceConfig, runtime_root: PathBuf) {
        if let Some(rt) = self.postgres.get(&cfg.id) {
            rt.update_config(cfg, runtime_root);
        }
    }

    pub fn update_elasticsearch_config(
        &self,
        cfg: ElasticsearchServiceConfig,
        runtime_root: PathBuf,
    ) {
        if let Some(rt) = self.elasticsearch.get(&cfg.id) {
            rt.update_config(cfg, runtime_root);
        }
    }

    pub fn update_kibana_config(&self, cfg: KibanaServiceConfig, runtime_root: PathBuf) {
        if let Some(rt) = self.kibana.get(&cfg.id) {
            rt.update_config(cfg, runtime_root);
        }
    }
}
