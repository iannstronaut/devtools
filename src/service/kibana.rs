use crate::config::{BinarySource, KibanaServiceConfig, ServiceKind, normalize_path_string};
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

/// Resolve the Kibana root folder (the directory containing `bin/kibana.bat`).
pub fn resolve_kibana_home(source: &BinarySource, runtime_root: &Path) -> Option<PathBuf> {
    let base = match source {
        BinarySource::Managed { version } => runtime_root.join("bin").join("kibana").join(version),
        BinarySource::CustomPath { path } => {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                return None;
            }
            PathBuf::from(trimmed)
        }
    };

    if base.join("bin").join("kibana.bat").is_file() {
        return Some(base);
    }
    if base.join("kibana.bat").is_file() {
        return base.parent().map(|p| p.to_path_buf());
    }
    if let Ok(entries) = fs::read_dir(&base) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && p.join("bin").join("kibana.bat").is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn detect_system_kibana_installations() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in ["C:/", "C:/Program Files", "C:/laragon/bin/kibana", "D:/"] {
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if name.to_lowercase().starts_with("kibana")
                        && p.join("bin").join("kibana.bat").is_file()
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

fn detect_kibana_version_from_dir(kibana_home: &Path) -> Option<String> {
    let name = kibana_home.file_name()?.to_str()?;
    if let Some(rest) = name.strip_prefix("kibana-") {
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

fn load_or_create_encryption_key(data_root: &Path) -> String {
    let key_file = data_root.join(".encryption_key");
    if let Ok(existing) = fs::read_to_string(&key_file) {
        let trimmed = existing.trim();
        if trimmed.len() >= 32 {
            return trimmed.to_string();
        }
    }
    let key = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let _ = fs::write(&key_file, &key);
    key
}

/// Extract `(host, port)` from an Elasticsearch URL like `http://127.0.0.1:9200`.
pub fn parse_url_host_port(url: &str) -> Option<(String, u16)> {
    let trimmed = url.trim();
    let (default_port, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (443u16, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (80u16, r)
    } else {
        (9200u16, trimmed)
    };
    let authority = rest.split('/').next()?;
    let host_port = authority.rsplit('@').next()?;
    if let Some((h, p)) = host_port.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return Some((h.to_string(), port));
        }
    }
    if !host_port.is_empty() {
        return Some((host_port.to_string(), default_port));
    }
    None
}

pub fn prepare_kibana_config(cfg: &KibanaServiceConfig) -> Result<PathBuf> {
    let data_root = PathBuf::from(&cfg.data_dir);
    let data_sub = data_root.join("data");
    fs::create_dir_all(&data_sub)?;

    let enc_key = load_or_create_encryption_key(&data_root);
    let es_url = cfg.elasticsearch_url.trim();

    let mut yaml = format!(
        "# --- Managed by Devtools ---\n\
         server.host: \"{}\"\n\
         server.port: {}\n\
         elasticsearch.hosts: [\"{}\"]\n\
         path.data: \"{}\"\n\
         xpack.encryptedSavedObjects.encryptionKey: \"{}\"\n\
         xpack.reporting.encryptionKey: \"{}\"\n\
         xpack.security.encryptionKey: \"{}\"\n",
        cfg.host.replace('"', "\\\""),
        cfg.port,
        es_url.replace('"', "\\\""),
        normalize_path_string(&data_sub),
        enc_key,
        enc_key,
        enc_key
    );

    if es_url.starts_with("https://") {
        yaml.push_str("elasticsearch.ssl.verificationMode: none\n");
    }

    if !cfg.username.trim().is_empty() {
        yaml.push_str(&format!(
            "elasticsearch.username: \"{}\"\n",
            cfg.username.trim().replace('"', "\\\"")
        ));
    }
    if !cfg.password.is_empty() {
        yaml.push_str(&format!(
            "elasticsearch.password: \"{}\"\n",
            cfg.password.replace('"', "\\\"")
        ));
    }

    if !cfg.extra_yaml.trim().is_empty() {
        yaml.push_str("\n# Custom settings\n");
        yaml.push_str(cfg.extra_yaml.trim());
        yaml.push('\n');
    }

    let yml_path = data_root.join("kibana.yml");
    fs::write(&yml_path, yaml)
        .with_context(|| format!("Gagal menulis {}", yml_path.display()))?;
    Ok(yml_path)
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

struct KibanaInner {
    config: KibanaServiceConfig,
    runtime_root: PathBuf,
    status: ServiceStatus,
    child: Option<Child>,
    repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub struct KibanaRuntime {
    inner: Arc<Mutex<KibanaInner>>,
    logs: LogStore,
}

impl KibanaRuntime {
    pub fn new(config: KibanaServiceConfig, runtime_root: PathBuf, logs: LogStore) -> Self {
        Self {
            inner: Arc::new(Mutex::new(KibanaInner {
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

    pub fn update_config(&self, config: KibanaServiceConfig, runtime_root: PathBuf) {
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

    pub fn snapshot_config(&self) -> KibanaServiceConfig {
        self.inner.lock().unwrap().config.clone()
    }

    fn snapshot_cfg(&self) -> (KibanaServiceConfig, PathBuf) {
        let g = self.inner.lock().unwrap();
        (g.config.clone(), g.runtime_root.clone())
    }

    pub fn inspect(&self) -> ServiceInspection {
        let g = self.inner.lock().unwrap();
        let kb_home = resolve_kibana_home(&g.config.binary_source, &g.runtime_root);
        let binary_ready = kb_home.is_some();
        let version_text = kb_home.as_deref().and_then(detect_kibana_version_from_dir);
        let data_initialized = Path::new(&g.config.data_dir).join("kibana.yml").is_file();

        ServiceInspection {
            status: g.status.clone(),
            bin_dir: kb_home,
            binary_ready,
            data_initialized,
            version_text,
        }
    }

    pub fn apply_configuration_changes(
        &self,
        old_cfg: KibanaServiceConfig,
        new_cfg: KibanaServiceConfig,
        runtime_root: PathBuf,
    ) -> Result<String> {
        let was_running = self.status().is_running();
        let restart_needed = old_cfg.host != new_cfg.host
            || old_cfg.port != new_cfg.port
            || old_cfg.elasticsearch_url != new_cfg.elasticsearch_url
            || old_cfg.username != new_cfg.username
            || old_cfg.password != new_cfg.password
            || old_cfg.data_dir != new_cfg.data_dir
            || old_cfg.binary_source != new_cfg.binary_source
            || old_cfg.extra_yaml != new_cfg.extra_yaml;

        let _ = prepare_kibana_config(&new_cfg);
        self.update_config(new_cfg.clone(), runtime_root);

        if was_running && restart_needed {
            let _ = self.restart();
            return Ok(format!(
                "Konfigurasi disimpan & Kibana sedang direstart ({}:{}).",
                new_cfg.host, new_cfg.port
            ));
        }

        Ok("Konfigurasi Kibana berhasil disimpan.".to_string())
    }

    pub fn stop_blocking(&self) -> Result<()> {
        let (cfg, _) = self.snapshot_cfg();
        self.set_status(ServiceStatus::Stopping);
        self.logs.push(&cfg.id, &cfg.name, LogLevel::Info, "Menghentikan Kibana...");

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
            "Kibana berhasil dihentikan.",
        );
        Ok(())
    }
}

impl DevService for KibanaRuntime {
    fn id(&self) -> String {
        self.inner.lock().unwrap().config.id.clone()
    }

    fn name(&self) -> String {
        self.inner.lock().unwrap().config.name.clone()
    }

    fn kind(&self) -> ServiceKind {
        ServiceKind::Kibana
    }

    fn port(&self) -> u16 {
        self.inner.lock().unwrap().config.port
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
        let kb_home = resolve_kibana_home(&cfg.binary_source, &root).with_context(|| {
            format!(
                "Binary Kibana untuk '{}' tidak ditemukan. Klik 'Download' atau atur Custom Path di Settings.",
                cfg.name
            )
        })?;

        self.set_status(ServiceStatus::Starting);
        let inner_arc = self.inner.clone();
        let logs = self.logs.clone();

        std::thread::spawn(move || {
            let res = start_kibana_worker(&inner_arc, &kb_home, &cfg, &logs);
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
        let clone = KibanaRuntime {
            inner: self.inner.clone(),
            logs: self.logs.clone(),
        };
        std::thread::spawn(move || {
            let _ = clone.stop_blocking();
        });
        Ok(())
    }

    fn restart(&self) -> Result<()> {
        let clone = KibanaRuntime {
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
                    format!("Gagal restart Kibana: {:#}", e),
                );
            }
        });
        Ok(())
    }
}

fn start_kibana_worker(
    inner_arc: &Arc<Mutex<KibanaInner>>,
    kb_home: &Path,
    cfg: &KibanaServiceConfig,
    logs: &LogStore,
) -> Result<()> {
    if is_port_in_use(&cfg.host, cfg.port) {
        bail!(
            "Port {} pada {} sudah digunakan oleh aplikasi lain.",
            cfg.port,
            cfg.host
        );
    }

    let yml_path = prepare_kibana_config(cfg)?;
    let bat_path = kb_home.join("bin").join("kibana.bat");

    // Wait briefly for linked Elasticsearch to accept connections so Kibana connects cleanly on boot
    if let Some((es_host, es_port)) = parse_url_host_port(&cfg.elasticsearch_url) {
        if !can_connect_tcp(&es_host, es_port) {
            logs.push(
                &cfg.id,
                &cfg.name,
                LogLevel::Info,
                format!(
                    "Menunggu Elasticsearch siap di {} sebelum menyalakan Kibana...",
                    cfg.elasticsearch_url
                ),
            );
            let es_deadline = Instant::now() + Duration::from_secs(60);
            while Instant::now() < es_deadline {
                // Abort waiting if user clicked Stop
                {
                    let g = inner_arc.lock().unwrap();
                    if matches!(g.status, ServiceStatus::Stopping | ServiceStatus::Stopped) {
                        return Ok(());
                    }
                }
                if can_connect_tcp(&es_host, es_port) {
                    logs.push(
                        &cfg.id,
                        &cfg.name,
                        LogLevel::Success,
                        format!("Elasticsearch aktif di {}. Melanjutkan start Kibana...", cfg.elasticsearch_url),
                    );
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }

    logs.push(
        &cfg.id,
        &cfg.name,
        LogLevel::Info,
        format!(
            "Menjalankan Kibana pada {} (Elasticsearch: {})...",
            cfg.web_url(),
            cfg.elasticsearch_url
        ),
    );

    let mut cmd = hidden_cmd();
    cmd.arg("/C")
        .arg(&bat_path)
        .arg("--config")
        .arg(&yml_path)
        .current_dir(kb_home)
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

    // Wait up to 120s for Kibana HTTP port to become ready
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut ready = false;
    while Instant::now() < deadline {
        {
            let mut g = inner_arc.lock().unwrap();
            if let Some(ref mut ch) = g.child {
                if let Ok(Some(exit_status)) = ch.try_wait() {
                    g.child = None;
                    bail!(
                        "Kibana berhenti dengan kode {:?}. Pastikan Elasticsearch sudah aktif & cek Live Logs.",
                        exit_status.code()
                    );
                }
            } else {
                bail!("Proses Kibana dihentikan.");
            }
        }

        if can_connect_tcp(&cfg.host, cfg.port) {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(400));
    }

    if !ready {
        bail!(
            "Timeout menunggu Kibana siap pada {}:{} (120 detik). Cek Live Logs.",
            cfg.host,
            cfg.port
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
        format!("Kibana aktif! PID {} | {}", pid, cfg.web_url()),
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
                    "Proses Kibana berhenti (exit code: {:?}).",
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
    fn test_resolve_kibana_home_and_config() {
        let base = std::env::temp_dir().join(format!("devtools-kb-test-{}", uuid::Uuid::new_v4()));
        let kb_home = base.join("bin").join("kibana").join("8.18.2").join("kibana-8.18.2");
        fs::create_dir_all(kb_home.join("bin")).unwrap();
        fs::write(kb_home.join("bin").join("kibana.bat"), b"@echo off").unwrap();

        let managed = BinarySource::Managed {
            version: "8.18.2".to_string(),
        };
        assert_eq!(resolve_kibana_home(&managed, &base), Some(kb_home));

        let cfg = KibanaServiceConfig::default_instance(&base);
        let yml_path = prepare_kibana_config(&cfg).unwrap();
        let yml = fs::read_to_string(yml_path).unwrap();
        assert!(yml.contains("server.port: 5601"));
        assert!(yml.contains("http://127.0.0.1:9200"));
        assert!(yml.contains("xpack.encryptedSavedObjects.encryptionKey:"));
        assert_eq!(
            parse_url_host_port("http://127.0.0.1:9200"),
            Some(("127.0.0.1".to_string(), 9200))
        );
        assert_eq!(
            parse_url_host_port("https://localhost:9205/"),
            Some(("localhost".to_string(), 9205))
        );

        let _ = fs::remove_dir_all(&base);
    }
}
