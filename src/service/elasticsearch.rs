use crate::config::{BinarySource, ElasticsearchServiceConfig, ServiceKind, normalize_path_string};
use crate::logger::{LogLevel, LogStore};
use crate::service::{DevService, ServiceInspection, ServiceStatus};
use anyhow::{Context, Result, bail};
use std::fs;
use std::io::{BufRead, BufReader};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hidden_cmd() -> Command {
    let mut cmd = Command::new("cmd");
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Resolve the Elasticsearch root folder (the directory containing `bin/elasticsearch.bat`).
pub fn resolve_elasticsearch_home(source: &BinarySource, runtime_root: &Path) -> Option<PathBuf> {
    let base = match source {
        BinarySource::Managed { version } => runtime_root
            .join("bin")
            .join("elasticsearch")
            .join(version),
        BinarySource::CustomPath { path } => {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                return None;
            }
            PathBuf::from(trimmed)
        }
    };

    if base.join("bin").join("elasticsearch.bat").is_file() {
        return Some(base);
    }
    if base.join("elasticsearch.bat").is_file() {
        return base.parent().map(|p| p.to_path_buf());
    }
    if let Ok(entries) = fs::read_dir(&base) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && p.join("bin").join("elasticsearch.bat").is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn detect_system_elasticsearch_installations() -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Ok(es_home) = std::env::var("ES_HOME") {
        let p = PathBuf::from(es_home);
        if p.join("bin").join("elasticsearch.bat").is_file() {
            found.push(p);
        }
    }
    for root in ["C:/", "C:/Program Files", "C:/laragon/bin/elasticsearch", "D:/"] {
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if name.to_lowercase().starts_with("elasticsearch")
                        && p.join("bin").join("elasticsearch.bat").is_file()
                        && !found.contains(&p)
                    {
                        found.push(p);
                    }
                }
            }
        }
    }
    found
}

fn detect_es_version_from_dir(es_home: &Path) -> Option<String> {
    let name = es_home.file_name()?.to_str()?;
    if let Some(rest) = name.strip_prefix("elasticsearch-") {
        return Some(format!("v{}", rest));
    }
    None
}

fn is_port_in_use(host: &str, port: u16) -> bool {
    let bind_host = if host == "*" || host == "0.0.0.0" {
        "127.0.0.1"
    } else {
        host
    };
    let addr = format!("{}:{}", bind_host, port);
    if let Ok(sock_addr) = addr.parse::<SocketAddr>() {
        if TcpStream::connect_timeout(&sock_addr, Duration::from_millis(200)).is_ok() {
            return true;
        }
    }
    TcpListener::bind((bind_host, port)).is_err()
}

fn can_connect_tcp(host: &str, port: u16) -> bool {
    let connect_host = if host == "*" || host == "0.0.0.0" {
        "127.0.0.1"
    } else {
        host
    };
    let addr = format!("{}:{}", connect_host, port);
    if let Ok(sock_addr) = addr.parse::<SocketAddr>() {
        return TcpStream::connect_timeout(&sock_addr, Duration::from_millis(250)).is_ok();
    }
    false
}

fn copy_dir_if_missing(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    let _ = fs::create_dir_all(dst);
    if let Ok(entries) = fs::read_dir(src) {
        for entry in entries.flatten() {
            let s = entry.path();
            let d = dst.join(entry.file_name());
            if s.is_dir() {
                copy_dir_if_missing(&s, &d);
            } else if !d.exists() {
                let _ = fs::copy(&s, &d);
            }
        }
    }
}

pub fn prepare_elasticsearch_config(
    es_home: &Path,
    cfg: &ElasticsearchServiceConfig,
    runtime_root: &Path,
) -> Result<PathBuf> {
    let data_root = PathBuf::from(&cfg.data_dir);
    let conf_dir = data_root.join("config");
    let nodes_dir = data_root.join("nodes");
    let logs_dir = runtime_root.join("logs").join(&cfg.id);

    fs::create_dir_all(&conf_dir)?;
    fs::create_dir_all(&nodes_dir)?;
    fs::create_dir_all(&logs_dir)?;

    // Copy helper config files (log4j2.properties, jvm.options, etc.) once if missing
    let src_conf = es_home.join("config");
    if src_conf.is_dir() {
        if let Ok(entries) = fs::read_dir(&src_conf) {
            for entry in entries.flatten() {
                let fname = entry.file_name();
                if fname.to_string_lossy().eq_ignore_ascii_case("elasticsearch.yml") {
                    continue;
                }
                let src_path = entry.path();
                let dst_path = conf_dir.join(&fname);
                if src_path.is_dir() {
                    copy_dir_if_missing(&src_path, &dst_path);
                } else if !dst_path.exists() {
                    let _ = fs::copy(&src_path, &dst_path);
                }
            }
        }
    }

    let sec = if cfg.security_enabled { "true" } else { "false" };
    let mut yaml = format!(
        "# --- Managed by Devtools ---\n\
         cluster.name: \"{}\"\n\
         node.name: \"{}\"\n\
         discovery.type: single-node\n\
         network.host: \"{}\"\n\
         http.port: {}\n\
         transport.port: {}\n\
         path.data: \"{}\"\n\
         path.logs: \"{}\"\n\
         xpack.security.enabled: {}\n\
         xpack.security.http.ssl.enabled: {}\n\
         xpack.security.transport.ssl.enabled: {}\n",
        cfg.cluster_name.replace('"', "\\\""),
        cfg.node_name.replace('"', "\\\""),
        cfg.host.replace('"', "\\\""),
        cfg.http_port,
        cfg.transport_port,
        normalize_path_string(&nodes_dir),
        normalize_path_string(&logs_dir),
        sec,
        sec,
        sec
    );

    if !cfg.extra_yaml.trim().is_empty() {
        yaml.push_str("\n# Custom settings\n");
        yaml.push_str(cfg.extra_yaml.trim());
        yaml.push('\n');
    }

    let yml_path = conf_dir.join("elasticsearch.yml");
    fs::write(&yml_path, yaml)
        .with_context(|| format!("Gagal menulis {}", yml_path.display()))?;
    Ok(conf_dir)
}

fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = cmd
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

struct ElasticsearchInner {
    config: ElasticsearchServiceConfig,
    runtime_root: PathBuf,
    status: ServiceStatus,
    child: Option<Child>,
    repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub struct ElasticsearchRuntime {
    inner: Arc<Mutex<ElasticsearchInner>>,
    logs: LogStore,
}

impl ElasticsearchRuntime {
    pub fn new(config: ElasticsearchServiceConfig, runtime_root: PathBuf, logs: LogStore) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ElasticsearchInner {
                config,
                runtime_root,
                status: ServiceStatus::Stopped,
                child: None,
                repaint_cb: None,
            })),
            logs,
        }
    }

    pub fn set_repaint_callback(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut g) = self.inner.lock() {
            g.repaint_cb = Some(cb);
        }
    }

    fn request_repaint(&self) {
        let cb = self.inner.lock().ok().and_then(|g| g.repaint_cb.clone());
        if let Some(cb) = cb {
            cb();
        }
    }

    pub fn update_config(&self, config: ElasticsearchServiceConfig, runtime_root: PathBuf) {
        if let Ok(mut g) = self.inner.lock() {
            g.config = config;
            g.runtime_root = runtime_root;
        }
        self.request_repaint();
    }

    fn set_status(&self, status: ServiceStatus) {
        if let Ok(mut g) = self.inner.lock() {
            g.status = status;
        }
        self.request_repaint();
    }

    pub fn endpoint_url(&self) -> String {
        self.inner.lock().unwrap().config.endpoint_url()
    }

    fn snapshot_cfg(&self) -> (ElasticsearchServiceConfig, PathBuf) {
        let g = self.inner.lock().unwrap();
        (g.config.clone(), g.runtime_root.clone())
    }

    pub fn inspect(&self) -> ServiceInspection {
        let g = self.inner.lock().unwrap();
        let es_home = resolve_elasticsearch_home(&g.config.binary_source, &g.runtime_root);
        let binary_ready = es_home.is_some();
        let version_text = es_home.as_deref().and_then(detect_es_version_from_dir);
        let data_initialized = Path::new(&g.config.data_dir)
            .join("config")
            .join("elasticsearch.yml")
            .is_file();

        ServiceInspection {
            status: g.status.clone(),
            bin_dir: es_home,
            binary_ready,
            data_initialized,
            version_text,
        }
    }

    pub fn apply_configuration_changes(
        &self,
        old_cfg: ElasticsearchServiceConfig,
        new_cfg: ElasticsearchServiceConfig,
        runtime_root: PathBuf,
    ) -> Result<String> {
        let was_running = self.status().is_running();
        let restart_needed = old_cfg.host != new_cfg.host
            || old_cfg.http_port != new_cfg.http_port
            || old_cfg.transport_port != new_cfg.transport_port
            || old_cfg.cluster_name != new_cfg.cluster_name
            || old_cfg.node_name != new_cfg.node_name
            || old_cfg.heap_mb != new_cfg.heap_mb
            || old_cfg.security_enabled != new_cfg.security_enabled
            || old_cfg.data_dir != new_cfg.data_dir
            || old_cfg.binary_source != new_cfg.binary_source
            || old_cfg.extra_yaml != new_cfg.extra_yaml;

        if let Some(es_home) = resolve_elasticsearch_home(&new_cfg.binary_source, &runtime_root) {
            let _ = prepare_elasticsearch_config(&es_home, &new_cfg, &runtime_root);
        }

        self.update_config(new_cfg.clone(), runtime_root);

        if was_running && restart_needed {
            let _ = self.restart();
            return Ok(format!(
                "Konfigurasi disimpan & Elasticsearch sedang direstart ({}:{}).",
                new_cfg.host, new_cfg.http_port
            ));
        }

        Ok("Konfigurasi Elasticsearch berhasil disimpan.".to_string())
    }

    pub fn stop_blocking(&self) -> Result<()> {
        let (cfg, _) = self.snapshot_cfg();
        self.set_status(ServiceStatus::Stopping);
        self.logs.push(
            &cfg.id,
            &cfg.name,
            LogLevel::Info,
            "Menghentikan Elasticsearch...",
        );

        let pid_opt = {
            let g = self.inner.lock().unwrap();
            g.child.as_ref().map(|c| c.id())
        };

        if let Some(pid) = pid_opt {
            kill_process_tree(pid);
        }

        {
            let mut g = self.inner.lock().unwrap();
            if let Some(ref mut ch) = g.child {
                let _ = ch.kill();
                let _ = ch.wait();
            }
            g.child = None;
        }

        self.set_status(ServiceStatus::Stopped);
        self.logs.push(
            &cfg.id,
            &cfg.name,
            LogLevel::Info,
            "Elasticsearch berhasil dihentikan.",
        );
        Ok(())
    }
}

impl DevService for ElasticsearchRuntime {
    fn id(&self) -> String {
        self.inner.lock().unwrap().config.id.clone()
    }

    fn name(&self) -> String {
        self.inner.lock().unwrap().config.name.clone()
    }

    fn kind(&self) -> ServiceKind {
        ServiceKind::Elasticsearch
    }

    fn port(&self) -> u16 {
        self.inner.lock().unwrap().config.http_port
    }

    fn status(&self) -> ServiceStatus {
        self.inner.lock().unwrap().status.clone()
    }

    fn start(&self) -> Result<()> {
        let cur = self.status();
        if cur.is_running() || cur.is_busy() {
            return Ok(());
        }

        let (cfg, root) = self.snapshot_cfg();
        let es_home = resolve_elasticsearch_home(&cfg.binary_source, &root).with_context(|| {
            format!(
                "Binary Elasticsearch untuk '{}' tidak ditemukan. Klik 'Download' atau atur Custom Path di Settings.",
                cfg.name
            )
        })?;

        self.set_status(ServiceStatus::Starting);
        let inner_arc = self.inner.clone();
        let logs = self.logs.clone();

        std::thread::spawn(move || {
            let res = start_elasticsearch_worker(&inner_arc, &es_home, &cfg, &root, &logs);
            if let Err(err) = res {
                let msg = format!("{:#}", err);
                logs.push(&cfg.id, &cfg.name, LogLevel::Error, &msg);
                let repaint = {
                    let mut g = inner_arc.lock().unwrap();
                    g.status = ServiceStatus::Error(msg);
                    g.repaint_cb.clone()
                };
                if let Some(cb) = repaint {
                    cb();
                }
            }
        });

        Ok(())
    }

    fn stop(&self) -> Result<()> {
        let cur = self.status();
        if !cur.is_running() && !matches!(cur, ServiceStatus::Starting) {
            return Ok(());
        }
        let clone = ElasticsearchRuntime {
            inner: self.inner.clone(),
            logs: self.logs.clone(),
        };
        std::thread::spawn(move || {
            let _ = clone.stop_blocking();
        });
        Ok(())
    }

    fn restart(&self) -> Result<()> {
        let clone = ElasticsearchRuntime {
            inner: self.inner.clone(),
            logs: self.logs.clone(),
        };
        std::thread::spawn(move || {
            let _ = clone.stop_blocking();
            std::thread::sleep(Duration::from_millis(400));
            if let Err(e) = clone.start() {
                let (cfg, _) = clone.snapshot_cfg();
                clone.logs.push(
                    &cfg.id,
                    &cfg.name,
                    LogLevel::Error,
                    format!("Gagal restart Elasticsearch: {:#}", e),
                );
            }
        });
        Ok(())
    }
}

fn start_elasticsearch_worker(
    inner_arc: &Arc<Mutex<ElasticsearchInner>>,
    es_home: &Path,
    cfg: &ElasticsearchServiceConfig,
    runtime_root: &Path,
    logs: &LogStore,
) -> Result<()> {
    if is_port_in_use(&cfg.host, cfg.http_port) {
        bail!(
            "Port {} pada {} sudah digunakan oleh aplikasi lain.",
            cfg.http_port,
            cfg.host
        );
    }

    let conf_dir = prepare_elasticsearch_config(es_home, cfg, runtime_root)?;
    let bat_path = es_home.join("bin").join("elasticsearch.bat");
    let heap = cfg.heap_mb.clamp(256, 32768);
    let java_opts = format!("-Xms{}m -Xmx{}m", heap, heap);

    logs.push(
        &cfg.id,
        &cfg.name,
        LogLevel::Info,
        format!(
            "Menjalankan Elasticsearch pada {} (Heap: {} MB, Security: {})...",
            cfg.endpoint_url(),
            heap,
            if cfg.security_enabled { "ON" } else { "OFF (Dev Mode)" }
        ),
    );

    let mut cmd = hidden_cmd();
    cmd.args(["/C", &bat_path.to_string_lossy()])
        .current_dir(es_home)
        .env("ES_PATH_CONF", &conf_dir)
        .env("ES_JAVA_OPTS", &java_opts)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .with_context(|| format!("Gagal menjalankan {}", bat_path.display()))?;
    let pid = child.id();

    if let Some(stdout) = child.stdout.take() {
        let l = logs.clone();
        let sid = cfg.id.clone();
        let sname = cfg.name.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                l.push_service_line(&sid, &sname, &line);
            }
        });
    }

    if let Some(stderr) = child.stderr.take() {
        let l = logs.clone();
        let sid = cfg.id.clone();
        let sname = cfg.name.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                l.push_service_line(&sid, &sname, &line);
            }
        });
    }

    {
        let mut g = inner_arc.lock().unwrap();
        g.child = Some(child);
    }

    // Wait up to 90s for Elasticsearch HTTP port to accept connections
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut ready = false;
    while Instant::now() < deadline {
        {
            let mut g = inner_arc.lock().unwrap();
            if let Some(ref mut ch) = g.child {
                if let Ok(Some(exit_status)) = ch.try_wait() {
                    g.child = None;
                    bail!(
                        "Elasticsearch berhenti dengan kode {:?}. Cek Live Logs untuk detailnya.",
                        exit_status.code()
                    );
                }
            } else {
                bail!("Proses Elasticsearch dihentikan.");
            }
        }

        if can_connect_tcp(&cfg.host, cfg.http_port) {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(350));
    }

    if !ready {
        bail!(
            "Timeout menunggu Elasticsearch siap pada {}:{} (90 detik). Cek Live Logs.",
            cfg.host,
            cfg.http_port
        );
    }

    let repaint = {
        let mut g = inner_arc.lock().unwrap();
        g.status = ServiceStatus::Running { pid: Some(pid) };
        g.repaint_cb.clone()
    };
    logs.push(
        &cfg.id,
        &cfg.name,
        LogLevel::Success,
        format!("Elasticsearch aktif! PID {} | {}", pid, cfg.endpoint_url()),
    );
    if let Some(cb) = repaint {
        cb();
    }

    // Watcher thread
    let watcher_inner = inner_arc.clone();
    let watcher_logs = logs.clone();
    let sid = cfg.id.clone();
    let sname = cfg.name.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(600));
        let exited = {
            let mut g = watcher_inner.lock().unwrap();
            if let Some(ref mut ch) = g.child {
                match ch.try_wait() {
                    Ok(Some(st)) => {
                        g.child = None;
                        Some((st, g.status.clone(), g.repaint_cb.clone()))
                    }
                    Ok(None) => None,
                    Err(_) => {
                        g.child = None;
                        None
                    }
                }
            } else {
                break;
            }
        };

        if let Some((exit_status, prev_status, repaint)) = exited {
            if !matches!(prev_status, ServiceStatus::Stopping | ServiceStatus::Stopped) {
                let msg = format!(
                    "Proses Elasticsearch berhenti (exit code: {:?}).",
                    exit_status.code()
                );
                let new_status = if exit_status.success() {
                    watcher_logs.push(&sid, &sname, LogLevel::Info, msg);
                    ServiceStatus::Stopped
                } else {
                    watcher_logs.push(&sid, &sname, LogLevel::Error, &msg);
                    ServiceStatus::Error(msg)
                };
                if let Ok(mut g) = watcher_inner.lock() {
                    g.status = new_status;
                }
                if let Some(cb) = repaint {
                    cb();
                }
            }
            break;
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_elasticsearch_home_and_config() {
        let base = std::env::temp_dir().join(format!("devtools-es-test-{}", uuid::Uuid::new_v4()));
        let es_home = base
            .join("bin")
            .join("elasticsearch")
            .join("8.18.2")
            .join("elasticsearch-8.18.2");
        fs::create_dir_all(es_home.join("bin")).unwrap();
        fs::write(es_home.join("bin").join("elasticsearch.bat"), b"@echo off").unwrap();

        let managed = BinarySource::Managed {
            version: "8.18.2".to_string(),
        };
        assert_eq!(resolve_elasticsearch_home(&managed, &base), Some(es_home.clone()));

        let cfg = ElasticsearchServiceConfig::default_instance(&base);
        let conf_dir = prepare_elasticsearch_config(&es_home, &cfg, &base).unwrap();
        let yml = fs::read_to_string(conf_dir.join("elasticsearch.yml")).unwrap();
        assert!(yml.contains("http.port: 9200"));
        assert!(yml.contains("xpack.security.enabled: false"));

        let _ = fs::remove_dir_all(&base);
    }
}
