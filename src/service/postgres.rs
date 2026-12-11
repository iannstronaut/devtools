use crate::config::{BinarySource, PostgresServiceConfig, ServiceKind};
use crate::logger::{LogLevel, LogStore};
use crate::service::{DevService, ServiceInspection, ServiceStatus};
use anyhow::{Context, Result, bail};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hidden_command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Resolve the `bin` directory containing `postgres.exe`, `initdb.exe`, and `pg_ctl.exe`.
pub fn resolve_postgres_bin_dir(
    source: &BinarySource,
    runtime_root: &Path,
) -> Option<PathBuf> {
    let base = match source {
        BinarySource::Managed { version } => runtime_root
            .join("bin")
            .join("postgresql")
            .join(version),
        BinarySource::CustomPath { path } => {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                return None;
            }
            PathBuf::from(trimmed)
        }
    };

    let candidates = [
        base.clone(),
        base.join("bin"),
        base.join("pgsql").join("bin"),
    ];

    for dir in candidates {
        if dir.join("postgres.exe").is_file()
            && dir.join("initdb.exe").is_file()
            && dir.join("pg_ctl.exe").is_file()
        {
            return Some(dir);
        }
    }
    None
}

/// Auto-detect existing local PostgreSQL installations on Windows.
pub fn detect_system_postgres_installations() -> Vec<PathBuf> {
    let mut found = Vec::new();
    let roots = [
        PathBuf::from("C:/Program Files/PostgreSQL"),
        PathBuf::from("C:/Program Files (x86)/PostgreSQL"),
        PathBuf::from("C:/laragon/bin/postgresql"),
        PathBuf::from("D:/laragon/bin/postgresql"),
    ];

    for root in roots {
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                let bin = path.join("bin");
                if bin.join("postgres.exe").is_file() {
                    found.push(bin);
                } else {
                    let pgsql_bin = path.join("pgsql").join("bin");
                    if pgsql_bin.join("postgres.exe").is_file() {
                        found.push(pgsql_bin);
                    }
                }
            }
        }
    }

    // Check PATH
    if let Ok(path_env) = std::env::var("PATH") {
        for p in std::env::split_paths(&path_env) {
            if p.join("postgres.exe").is_file() && !found.contains(&p) {
                found.push(p);
            }
        }
    }

    found
}

pub fn is_data_dir_initialized(data_dir: &Path) -> bool {
    data_dir.join("PG_VERSION").is_file()
}

pub fn read_postgres_version(bin_dir: &Path) -> Option<String> {
    let output = hidden_command(&bin_dir.join("postgres.exe"))
        .arg("--version")
        .output()
        .ok()?;
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !text.is_empty() {
            return Some(text);
        }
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

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct PostgresInner {
    config: PostgresServiceConfig,
    runtime_root: PathBuf,
    status: ServiceStatus,
    child: Option<Child>,
    cached_version: Option<(PathBuf, String)>,
    repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub struct PostgresRuntime {
    inner: Arc<Mutex<PostgresInner>>,
    logs: LogStore,
}

impl PostgresRuntime {
    pub fn new(config: PostgresServiceConfig, runtime_root: PathBuf, logs: LogStore) -> Self {
        Self {
            inner: Arc::new(Mutex::new(PostgresInner {
                config,
                runtime_root,
                status: ServiceStatus::Stopped,
                child: None,
                cached_version: None,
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
        let cb = self
            .inner
            .lock()
            .ok()
            .and_then(|g| g.repaint_cb.clone());
        if let Some(cb) = cb {
            cb();
        }
    }

    pub fn update_config(&self, config: PostgresServiceConfig, runtime_root: PathBuf) {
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

    fn snapshot_cfg(&self) -> (PostgresServiceConfig, PathBuf) {
        let g = self.inner.lock().unwrap();
        (g.config.clone(), g.runtime_root.clone())
    }

    /// Check if an instance for this data directory was already running before Devtools launched.
    pub fn probe_existing_process(&self) {
        let (cfg, root) = self.snapshot_cfg();
        let data_dir = PathBuf::from(&cfg.data_dir);
        if !is_data_dir_initialized(&data_dir) {
            return;
        }
        let Some(bin_dir) = resolve_postgres_bin_dir(&cfg.binary_source, &root) else {
            return;
        };

        if let Ok(output) = hidden_command(&bin_dir.join("pg_ctl.exe"))
            .arg("status")
            .arg("-D")
            .arg(&data_dir)
            .output()
        {
            if output.status.success() {
                let pid = read_postmaster_pid(&data_dir);
                self.set_status(ServiceStatus::Running { pid });
                self.logs.push(
                    &cfg.id,
                    &cfg.name,
                    LogLevel::Info,
                    format!(
                        "Mendeteksi PostgreSQL yang sudah berjalan (PID: {:?}, port: {}).",
                        pid, cfg.port
                    ),
                );
            }
        }
    }

    pub fn inspect(&self) -> ServiceInspection {
        let mut g = self.inner.lock().unwrap();
        let bin_dir = resolve_postgres_bin_dir(&g.config.binary_source, &g.runtime_root);
        let binary_ready = bin_dir.is_some();
        let data_initialized = is_data_dir_initialized(Path::new(&g.config.data_dir));

        let version_text = if let Some(ref bdir) = bin_dir {
            match &g.cached_version {
                Some((cached_dir, ver)) if cached_dir == bdir => Some(ver.clone()),
                _ => {
                    let v = read_postgres_version(bdir);
                    if let Some(ref ver) = v {
                        g.cached_version = Some((bdir.clone(), ver.clone()));
                    }
                    v
                }
            }
        } else {
            None
        };

        ServiceInspection {
            status: g.status.clone(),
            bin_dir,
            binary_ready,
            data_initialized,
            version_text,
        }
    }

    pub fn initialize_cluster(&self) -> Result<()> {
        let status = self.status();
        if status.is_running() || status.is_busy() {
            bail!("Hentikan service terlebih dahulu sebelum inisialisasi cluster.");
        }

        let (cfg, root) = self.snapshot_cfg();
        let bin_dir = resolve_postgres_bin_dir(&cfg.binary_source, &root)
            .context("Binary PostgreSQL tidak ditemukan. Unduh dulu atau atur Custom Path.")?;

        self.set_status(ServiceStatus::Initializing);
        let inner_arc = self.inner.clone();
        let logs = self.logs.clone();

        std::thread::spawn(move || {
            let res = run_initdb(&bin_dir, &cfg, &logs);
            let repaint = {
                let mut g = inner_arc.lock().unwrap();
                match res {
                    Ok(()) => {
                        g.status = ServiceStatus::Stopped;
                        logs.push(
                            &cfg.id,
                            &cfg.name,
                            LogLevel::Success,
                            format!("Cluster PostgreSQL siap di {}", cfg.data_dir),
                        );
                    }
                    Err(e) => {
                        let msg = format!("{:#}", e);
                        g.status = ServiceStatus::Error(msg.clone());
                        logs.push(&cfg.id, &cfg.name, LogLevel::Error, msg);
                    }
                }
                g.repaint_cb.clone()
            };
            if let Some(cb) = repaint {
                cb();
            }
        });

        Ok(())
    }

    pub fn reset_cluster(&self) -> Result<()> {
        let status = self.status();
        if status.is_running() || status.is_busy() {
            bail!("Hentikan service terlebih dahulu sebelum reset data directory.");
        }
        let (cfg, _) = self.snapshot_cfg();
        let data_dir = PathBuf::from(&cfg.data_dir);
        if data_dir.exists() {
            fs::remove_dir_all(&data_dir).with_context(|| {
                format!("Gagal menghapus data directory {}", data_dir.display())
            })?;
        }
        self.logs.push(
            &cfg.id,
            &cfg.name,
            LogLevel::Warn,
            format!("Data directory dihapus: {}", data_dir.display()),
        );
        self.initialize_cluster()
    }

    pub fn apply_password_change(
        &self,
        current_password: String,
        new_password: String,
    ) -> Result<()> {
        let (cfg, root) = self.snapshot_cfg();
        let bin_dir = resolve_postgres_bin_dir(&cfg.binary_source, &root)
            .context("Binary PostgreSQL tidak ditemukan.")?;
        let data_dir = PathBuf::from(&cfg.data_dir);
        if !is_data_dir_initialized(&data_dir) {
            return Ok(());
        }

        if self.status().is_running() {
            if sync_password_online(&bin_dir, &cfg, &current_password, &new_password).is_ok() {
                self.logs.push(
                    &cfg.id,
                    &cfg.name,
                    LogLevel::Success,
                    format!("Password untuk user '{}' berhasil diperbarui via SQL.", cfg.username),
                );
                return Ok(());
            }
            if verify_password_online(&bin_dir, &cfg, &new_password) {
                self.logs.push(
                    &cfg.id,
                    &cfg.name,
                    LogLevel::Info,
                    format!("Password untuk user '{}' sudah sinkron.", cfg.username),
                );
                return Ok(());
            }

            // Password in cluster drifted out of sync with config; sync cleanly via restart + single-user mode.
            self.logs.push(
                &cfg.id,
                &cfg.name,
                LogLevel::Warn,
                "Password lama tidak cocok dengan cluster; menyinkronkan password melalui single-user mode...",
            );
            let runtime_clone = PostgresRuntime {
                inner: self.inner.clone(),
                logs: self.logs.clone(),
            };
            let new_pw_clone = new_password.clone();
            std::thread::spawn(move || {
                let _ = runtime_clone.stop_blocking();
                if let Err(e) = sync_password_offline(&bin_dir, &data_dir, &cfg.username, &new_pw_clone) {
                    runtime_clone.logs.push(
                        &cfg.id,
                        &cfg.name,
                        LogLevel::Error,
                        format!("Gagal menyinkronkan password offline: {:#}", e),
                    );
                } else {
                    runtime_clone.logs.push(
                        &cfg.id,
                        &cfg.name,
                        LogLevel::Success,
                        format!("Password untuk user '{}' berhasil disinkronkan.", cfg.username),
                    );
                }
                let _ = runtime_clone.start();
            });
            return Ok(());
        }

        // Stopped & initialized: update immediately in single-user mode
        sync_password_offline(&bin_dir, &data_dir, &cfg.username, &new_password)?;
        self.logs.push(
            &cfg.id,
            &cfg.name,
            LogLevel::Success,
            format!(
                "Password untuk user '{}' berhasil diperbarui pada cluster.",
                cfg.username
            ),
        );
        Ok(())
    }

    /// Apply saved configuration changes directly to PostgreSQL (postgresql.conf, password, DB, and restart if needed).
    pub fn apply_configuration_changes(
        &self,
        old_cfg: PostgresServiceConfig,
        new_cfg: PostgresServiceConfig,
        runtime_root: PathBuf,
    ) -> Result<String> {
        let was_running = self.status().is_running();
        let password_changed = old_cfg.password != new_cfg.password;
        let restart_needed = old_cfg.host != new_cfg.host
            || old_cfg.port != new_cfg.port
            || old_cfg.extra_args != new_cfg.extra_args
            || old_cfg.data_dir != new_cfg.data_dir
            || old_cfg.binary_source != new_cfg.binary_source;
        let db_changed = old_cfg.database != new_cfg.database;

        let new_data_dir = PathBuf::from(&new_cfg.data_dir);
        let new_bin_dir = resolve_postgres_bin_dir(&new_cfg.binary_source, &runtime_root);
        let old_bin_dir = resolve_postgres_bin_dir(&old_cfg.binary_source, &runtime_root);

        // Keep postgresql.conf in sync whenever cluster is initialized
        if is_data_dir_initialized(&new_data_dir) {
            if let Err(e) = sync_postgresql_conf(&new_data_dir, &new_cfg) {
                self.logs.push(
                    &new_cfg.id,
                    &new_cfg.name,
                    LogLevel::Warn,
                    format!("Gagal memperbarui postgresql.conf: {:#}", e),
                );
            }
        }

        // Update runtime config before any restart/new connections
        self.update_config(new_cfg.clone(), runtime_root);

        if !was_running {
            // If stopped and cluster is initialized, sync password offline right away
            if is_data_dir_initialized(&new_data_dir) {
                if let Some(ref bdir) = new_bin_dir {
                    if password_changed {
                        sync_password_offline(
                            bdir,
                            &new_data_dir,
                            &new_cfg.username,
                            &new_cfg.password,
                        )?;
                        self.logs.push(
                            &new_cfg.id,
                            &new_cfg.name,
                            LogLevel::Success,
                            format!(
                                "Password untuk user '{}' langsung diterapkan ke cluster.",
                                new_cfg.username
                            ),
                        );
                        return Ok(
                            "Konfigurasi & password baru berhasil diterapkan ke cluster PostgreSQL."
                                .to_string(),
                        );
                    }
                }
            }
            return Ok("Konfigurasi berhasil disimpan ke devtools.toml.".to_string());
        }

        // Service IS currently running
        let mut pw_applied_online = false;
        let mut need_offline_pw_sync = false;

        if password_changed {
            if let Some(ref bdir) = old_bin_dir {
                if sync_password_online(bdir, &old_cfg, &old_cfg.password, &new_cfg.password)
                    .is_ok()
                {
                    pw_applied_online = true;
                    self.logs.push(
                        &new_cfg.id,
                        &new_cfg.name,
                        LogLevel::Success,
                        format!(
                            "Password untuk user '{}' langsung diperbarui via SQL.",
                            new_cfg.username
                        ),
                    );
                } else if verify_password_online(bdir, &old_cfg, &new_cfg.password) {
                    pw_applied_online = true;
                } else {
                    need_offline_pw_sync = true;
                }
            }
        }

        if restart_needed || need_offline_pw_sync {
            let runtime_clone = PostgresRuntime {
                inner: self.inner.clone(),
                logs: self.logs.clone(),
            };
            let old_data_dir = PathBuf::from(&old_cfg.data_dir);
            let old_bin_for_stop = old_bin_dir.clone();
            let bdir_for_sync = new_bin_dir.clone();
            let cfg_for_sync = new_cfg.clone();

            self.logs.push(
                &new_cfg.id,
                &new_cfg.name,
                LogLevel::Info,
                "Merestart PostgreSQL agar perubahan konfigurasi langsung berlaku...",
            );

            std::thread::spawn(move || {
                // Stop using old data_dir if data_dir itself changed
                if old_data_dir != PathBuf::from(&cfg_for_sync.data_dir) {
                    if let Some(ref obin) = old_bin_for_stop {
                        let pg_ctl = obin.join("pg_ctl.exe");
                        if pg_ctl.is_file() && is_data_dir_initialized(&old_data_dir) {
                            let _ = hidden_command(&pg_ctl)
                                .args(["stop", "-D"])
                                .arg(&old_data_dir)
                                .args(["-m", "fast", "-t", "15"])
                                .output();
                        }
                    }
                }
                let _ = runtime_clone.stop_blocking();

                if need_offline_pw_sync {
                    let target_data = PathBuf::from(&cfg_for_sync.data_dir);
                    if let Some(ref bdir) = bdir_for_sync {
                        if is_data_dir_initialized(&target_data) {
                            let _ = sync_password_offline(
                                bdir,
                                &target_data,
                                &cfg_for_sync.username,
                                &cfg_for_sync.password,
                            );
                        }
                    }
                }

                std::thread::sleep(Duration::from_millis(250));
                if let Err(e) = runtime_clone.start() {
                    runtime_clone.logs.push(
                        &cfg_for_sync.id,
                        &cfg_for_sync.name,
                        LogLevel::Error,
                        format!("Gagal restart setelah simpan konfigurasi: {:#}", e),
                    );
                }
            });

            return Ok(format!(
                "Konfigurasi disimpan & PostgreSQL sedang direstart ({}:{}).",
                new_cfg.host, new_cfg.port
            ));
        }

        if db_changed && !new_cfg.database.trim().is_empty() && new_cfg.database != "postgres" {
            if let Some(ref bdir) = new_bin_dir {
                ensure_database_exists(bdir, &new_cfg, &self.logs);
            }
        }

        if pw_applied_online {
            return Ok(
                "Password berhasil diperbarui langsung di PostgreSQL (reconnect DBeaver/client untuk menguji)."
                    .to_string(),
            );
        }

        Ok("Konfigurasi berhasil disimpan & diterapkan.".to_string())
    }

    pub fn open_psql_terminal(&self) -> Result<()> {
        let (cfg, root) = self.snapshot_cfg();
        let bin_dir = resolve_postgres_bin_dir(&cfg.binary_source, &root)
            .context("Binary PostgreSQL tidak ditemukan.")?;
        let psql_exe = bin_dir.join("psql.exe");
        if !psql_exe.is_file() {
            bail!("psql.exe tidak ditemukan.");
        }

        let connect_host = if cfg.host == "*" || cfg.host == "0.0.0.0" {
            "127.0.0.1"
        } else {
            &cfg.host
        };

        let title = format!("Devtools psql - {} (port {})", cfg.name, cfg.port);
        let cmd_str = format!(
            "title {} & set PGPASSWORD={} & \"{}\" -h {} -p {} -U {} -d {}",
            title,
            cfg.password,
            psql_exe.display(),
            connect_host,
            cfg.port,
            cfg.username,
            cfg.database
        );

        #[cfg(windows)]
        {
            Command::new("cmd")
                .args(["/C", "start", "cmd", "/K", &cmd_str])
                .spawn()
                .context("Gagal membuka terminal psql")?;
        }
        Ok(())
    }

    pub fn stop_blocking(&self) -> Result<()> {
        let (cfg, root) = self.snapshot_cfg();
        self.set_status(ServiceStatus::Stopping);
        self.logs.push(
            &cfg.id,
            &cfg.name,
            LogLevel::Info,
            "Menghentikan PostgreSQL secara graceful (pg_ctl stop -m fast)...",
        );

        let data_dir = PathBuf::from(&cfg.data_dir);
        if let Some(bin_dir) = resolve_postgres_bin_dir(&cfg.binary_source, &root) {
            let pg_ctl = bin_dir.join("pg_ctl.exe");
            if pg_ctl.is_file() && is_data_dir_initialized(&data_dir) {
                let output = hidden_command(&pg_ctl)
                    .arg("stop")
                    .arg("-D")
                    .arg(&data_dir)
                    .arg("-m")
                    .arg("fast")
                    .arg("-t")
                    .arg("15")
                    .output();

                if let Ok(out) = output {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    for line in stdout.lines().chain(stderr.lines()) {
                        let t = line.trim();
                        if !t.is_empty() {
                            self.logs.push(&cfg.id, &cfg.name, LogLevel::Info, t);
                        }
                    }
                }
            }
        }

        // Wait briefly for child process handle to finish, then kill if stubborn
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let still_alive = {
                let mut g = self.inner.lock().unwrap();
                if let Some(ref mut child) = g.child {
                    match child.try_wait() {
                        Ok(Some(_)) => {
                            g.child = None;
                            false
                        }
                        Ok(None) => true,
                        Err(_) => {
                            g.child = None;
                            false
                        }
                    }
                } else {
                    false
                }
            };

            if !still_alive {
                break;
            }
            if Instant::now() >= deadline {
                let mut g = self.inner.lock().unwrap();
                if let Some(ref mut child) = g.child {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                g.child = None;
                self.logs.push(
                    &cfg.id,
                    &cfg.name,
                    LogLevel::Warn,
                    "Proses PostgreSQL dihentikan paksa setelah timeout.",
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(120));
        }

        self.set_status(ServiceStatus::Stopped);
        self.logs.push(
            &cfg.id,
            &cfg.name,
            LogLevel::Info,
            "PostgreSQL berhasil dihentikan.",
        );
        Ok(())
    }
}

impl DevService for PostgresRuntime {
    fn id(&self) -> String {
        self.inner.lock().unwrap().config.id.clone()
    }

    fn name(&self) -> String {
        self.inner.lock().unwrap().config.name.clone()
    }

    fn kind(&self) -> ServiceKind {
        ServiceKind::Postgres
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
        let bin_dir = resolve_postgres_bin_dir(&cfg.binary_source, &root).with_context(|| {
            format!(
                "Binary PostgreSQL untuk '{}' tidak ditemukan. Klik 'Download' atau pilih Custom Path di Settings.",
                cfg.name
            )
        })?;

        self.set_status(ServiceStatus::Starting);
        let inner_arc = self.inner.clone();
        let logs = self.logs.clone();

        std::thread::spawn(move || {
            let start_result = start_postgres_worker(&inner_arc, &bin_dir, &cfg, &logs);
            if let Err(err) = start_result {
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

        let runtime_clone = PostgresRuntime {
            inner: self.inner.clone(),
            logs: self.logs.clone(),
        };
        std::thread::spawn(move || {
            let _ = runtime_clone.stop_blocking();
        });
        Ok(())
    }

    fn restart(&self) -> Result<()> {
        let runtime_clone = PostgresRuntime {
            inner: self.inner.clone(),
            logs: self.logs.clone(),
        };
        std::thread::spawn(move || {
            let _ = runtime_clone.stop_blocking();
            std::thread::sleep(Duration::from_millis(300));
            if let Err(e) = runtime_clone.start() {
                let (cfg, _) = runtime_clone.snapshot_cfg();
                runtime_clone.logs.push(
                    &cfg.id,
                    &cfg.name,
                    LogLevel::Error,
                    format!("Gagal restart: {:#}", e),
                );
            }
        });
        Ok(())
    }
}

fn run_initdb(bin_dir: &Path, cfg: &PostgresServiceConfig, logs: &LogStore) -> Result<()> {
    let data_dir = PathBuf::from(&cfg.data_dir);
    if is_data_dir_initialized(&data_dir) {
        return Ok(());
    }

    fs::create_dir_all(&data_dir)
        .with_context(|| format!("Gagal membuat folder data {}", data_dir.display()))?;

    // Check if directory is non-empty without PG_VERSION
    let has_files = fs::read_dir(&data_dir)
        .map(|mut rd| rd.next().is_some())
        .unwrap_or(false);
    if has_files {
        bail!(
            "Folder data '{}' tidak kosong dan bukan cluster PostgreSQL yang valid. Pilih folder kosong atau klik Reset Cluster.",
            data_dir.display()
        );
    }

    logs.push(
        &cfg.id,
        &cfg.name,
        LogLevel::Info,
        format!(
            "Menjalankan initdb di {} (superuser: '{}', encoding: UTF8)...",
            data_dir.display(),
            cfg.username
        ),
    );

    let pw_path = data_dir
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".devtools-pw-{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&pw_path, format!("{}\n", cfg.password))
        .context("Gagal membuat file password sementara untuk initdb")?;
    let _guard = TempFileGuard(pw_path.clone());

    let mut cmd = hidden_command(&bin_dir.join("initdb.exe"));
    cmd.arg("-D")
        .arg(&data_dir)
        .arg("-U")
        .arg(&cfg.username)
        .arg("--pwfile")
        .arg(&pw_path)
        .arg("-E")
        .arg("UTF8")
        .arg("--locale=C")
        .arg("--auth=scram-sha-256")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().context("Gagal menjalankan initdb.exe")?;

    let out_logs = logs.clone();
    let sid1 = cfg.id.clone();
    let sname1 = cfg.name.clone();
    let stdout_handle = child.stdout.take().map(|stdout| {
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                out_logs.push_postgres_line(&sid1, &sname1, &line);
            }
        })
    });

    let err_logs = logs.clone();
    let sid2 = cfg.id.clone();
    let sname2 = cfg.name.clone();
    let stderr_handle = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                err_logs.push_postgres_line(&sid2, &sname2, &line);
            }
        })
    });

    let exit = child.wait().context("Gagal menunggu initdb.exe")?;
    if let Some(h) = stdout_handle {
        let _ = h.join();
    }
    if let Some(h) = stderr_handle {
        let _ = h.join();
    }

    if !exit.success() {
        bail!("initdb.exe gagal dengan kode keluar {:?}", exit.code());
    }

    sync_postgresql_conf(&data_dir, cfg)?;
    Ok(())
}

const DEVTOOLS_CONF_MARKER: &str = "# --- Managed by Devtools ---";

pub fn sync_postgresql_conf(data_dir: &Path, cfg: &PostgresServiceConfig) -> Result<()> {
    let conf_path = data_dir.join("postgresql.conf");
    if !conf_path.is_file() {
        return Ok(());
    }
    let existing = fs::read_to_string(&conf_path)
        .with_context(|| format!("Gagal membaca {}", conf_path.display()))?;
    let base = match existing.find(DEVTOOLS_CONF_MARKER) {
        Some(idx) => existing[..idx].trim_end(),
        None => existing.trim_end(),
    };
    let updated = format!(
        "{}\n\n{}\nlisten_addresses = '{}'\nport = {}\nlogging_collector = off\n",
        base,
        DEVTOOLS_CONF_MARKER,
        cfg.host.replace('\'', "''"),
        cfg.port
    );
    fs::write(&conf_path, updated)
        .with_context(|| format!("Gagal menulis {}", conf_path.display()))?;
    Ok(())
}

fn build_alter_password_sql(username: &str, new_password: &str) -> String {
    let escaped_user = username.replace('"', "\"\"");
    if new_password.is_empty() {
        format!("ALTER USER \"{}\" WITH PASSWORD NULL;", escaped_user)
    } else {
        let escaped_pw = new_password.replace('\'', "''");
        format!(
            "ALTER USER \"{}\" WITH PASSWORD '{}';",
            escaped_user, escaped_pw
        )
    }
}

pub fn sync_password_offline(
    bin_dir: &Path,
    data_dir: &Path,
    username: &str,
    new_password: &str,
) -> Result<()> {
    let postgres_exe = bin_dir.join("postgres.exe");
    if !postgres_exe.is_file() {
        bail!("postgres.exe tidak ditemukan di {}", bin_dir.display());
    }

    let sql = build_alter_password_sql(username, new_password);
    let mut child = hidden_command(&postgres_exe)
        .arg("--single")
        .arg("-D")
        .arg(data_dir)
        .arg("-c")
        .arg("password_encryption=scram-sha-256")
        .arg("postgres")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Gagal menjalankan postgres.exe --single")?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(format!("{}\n", sql).as_bytes())
            .context("Gagal mengirim perintah ALTER USER ke postgres --single")?;
        stdin.flush()?;
    }

    let output = child
        .wait_with_output()
        .context("Gagal menunggu postgres.exe --single")?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success()
        || stderr.contains("ERROR:")
        || stderr.contains("FATAL:")
    {
        bail!(
            "Gagal menyinkronkan password offline (exit {:?}): {}",
            output.status.code(),
            stderr.trim()
        );
    }

    Ok(())
}

fn sync_password_online(
    bin_dir: &Path,
    cfg: &PostgresServiceConfig,
    auth_password: &str,
    new_password: &str,
) -> Result<()> {
    let psql_exe = bin_dir.join("psql.exe");
    if !psql_exe.is_file() {
        bail!("psql.exe tidak ditemukan di {}", bin_dir.display());
    }
    let connect_host = if cfg.host == "*" || cfg.host == "0.0.0.0" {
        "127.0.0.1"
    } else {
        &cfg.host
    };
    let sql = build_alter_password_sql(&cfg.username, new_password);

    let output = hidden_command(&psql_exe)
        .env("PGPASSWORD", auth_password)
        .args([
            "-h",
            connect_host,
            "-p",
            &cfg.port.to_string(),
            "-U",
            &cfg.username,
            "-d",
            "postgres",
            "-v",
            "ON_ERROR_STOP=1",
            "-c",
            &sql,
        ])
        .output()
        .context("Gagal menjalankan psql.exe")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("Gagal mengubah password via SQL: {}", stderr.trim());
    }
    Ok(())
}

fn verify_password_online(
    bin_dir: &Path,
    cfg: &PostgresServiceConfig,
    password: &str,
) -> bool {
    let psql_exe = bin_dir.join("psql.exe");
    if !psql_exe.is_file() {
        return false;
    }
    let connect_host = if cfg.host == "*" || cfg.host == "0.0.0.0" {
        "127.0.0.1"
    } else {
        &cfg.host
    };
    hidden_command(&psql_exe)
        .env("PGPASSWORD", password)
        .args([
            "-h",
            connect_host,
            "-p",
            &cfg.port.to_string(),
            "-U",
            &cfg.username,
            "-d",
            "postgres",
            "-tAc",
            "SELECT 1",
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn start_postgres_worker(
    inner_arc: &Arc<Mutex<PostgresInner>>,
    bin_dir: &Path,
    cfg: &PostgresServiceConfig,
    logs: &LogStore,
) -> Result<()> {
    let data_dir = PathBuf::from(&cfg.data_dir);
    let mut freshly_initialized = false;

    // 1. Auto-initialize cluster if needed
    if !is_data_dir_initialized(&data_dir) {
        {
            let mut g = inner_arc.lock().unwrap();
            g.status = ServiceStatus::Initializing;
            if let Some(cb) = &g.repaint_cb {
                cb();
            }
        }
        run_initdb(bin_dir, cfg, logs)?;
        freshly_initialized = true;
        {
            let mut g = inner_arc.lock().unwrap();
            g.status = ServiceStatus::Starting;
            if let Some(cb) = &g.repaint_cb {
                cb();
            }
        }
    }

    // 2. Check if already running externally via pg_ctl status
    if let Ok(out) = hidden_command(&bin_dir.join("pg_ctl.exe"))
        .arg("status")
        .arg("-D")
        .arg(&data_dir)
        .output()
    {
        if out.status.success() {
            let pid = read_postmaster_pid(&data_dir);
            let repaint = {
                let mut g = inner_arc.lock().unwrap();
                g.status = ServiceStatus::Running { pid };
                g.repaint_cb.clone()
            };
            logs.push(
                &cfg.id,
                &cfg.name,
                LogLevel::Success,
                format!("PostgreSQL sudah berjalan (PID: {:?}).", pid),
            );
            if let Some(cb) = repaint {
                cb();
            }
            return Ok(());
        }
    }

    // 3. Remove stale postmaster.pid if process isn't running
    let pid_file = data_dir.join("postmaster.pid");
    if pid_file.exists() {
        logs.push(
            &cfg.id,
            &cfg.name,
            LogLevel::Warn,
            "Ditemukan postmaster.pid lama yang sudah tidak aktif; membersihkan...",
        );
        let _ = fs::remove_file(&pid_file);
    }

    // 3b. Sync postgresql.conf & superuser password before launching so config is ALWAYS authoritative
    if let Err(e) = sync_postgresql_conf(&data_dir, cfg) {
        logs.push(
            &cfg.id,
            &cfg.name,
            LogLevel::Warn,
            format!("Gagal memperbarui postgresql.conf: {:#}", e),
        );
    }
    if !freshly_initialized {
        if let Err(e) = sync_password_offline(bin_dir, &data_dir, &cfg.username, &cfg.password) {
            logs.push(
                &cfg.id,
                &cfg.name,
                LogLevel::Warn,
                format!("Sinkronisasi password sebelum start dilewati: {:#}", e),
            );
        }
    }

    // 4. Verify port availability
    if is_port_in_use(&cfg.host, cfg.port) {
        bail!(
            "Port {} pada {} sudah digunakan oleh aplikasi lain. Ubah port di tab Settings.",
            cfg.port,
            cfg.host
        );
    }

    // 5. Launch postgres.exe directly so stdout/stderr stream live into Devtools
    let postgres_exe = bin_dir.join("postgres.exe");
    logs.push(
        &cfg.id,
        &cfg.name,
        LogLevel::Info,
        format!(
            "Menjalankan PostgreSQL pada {}:{} (data: {})...",
            cfg.host, cfg.port, cfg.data_dir
        ),
    );

    let mut cmd = hidden_command(&postgres_exe);
    cmd.arg("-D")
        .arg(&data_dir)
        .arg("-h")
        .arg(&cfg.host)
        .arg("-p")
        .arg(cfg.port.to_string())
        .arg("-c")
        .arg("logging_collector=off")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if !cfg.extra_args.trim().is_empty() {
        for arg in cfg.extra_args.split_whitespace() {
            cmd.arg(arg);
        }
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("Gagal menjalankan {}", postgres_exe.display()))?;

    let pid = child.id();

    if let Some(stdout) = child.stdout.take() {
        let l = logs.clone();
        let sid = cfg.id.clone();
        let sname = cfg.name.clone();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                l.push_postgres_line(&sid, &sname, &line);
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
                l.push_postgres_line(&sid, &sname, &line);
            }
        });
    }

    {
        let mut g = inner_arc.lock().unwrap();
        g.child = Some(child);
    }

    // 6. Wait for PostgreSQL to accept TCP connections (up to 15s)
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut ready = false;
    while Instant::now() < deadline {
        // Check if process exited prematurely
        {
            let mut g = inner_arc.lock().unwrap();
            if let Some(ref mut ch) = g.child {
                if let Ok(Some(exit_status)) = ch.try_wait() {
                    g.child = None;
                    bail!(
                        "PostgreSQL berhenti terlalu cepat dengan kode {:?}. Cek Live Logs untuk detailnya.",
                        exit_status.code()
                    );
                }
            } else {
                bail!("Proses PostgreSQL dihentikan.");
            }
        }

        if can_connect_tcp(&cfg.host, cfg.port) {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    if !ready {
        bail!(
            "Timeout menunggu PostgreSQL siap pada {}:{} (15 detik). Cek Live Logs.",
            cfg.host,
            cfg.port
        );
    }

    // Mark Running
    let repaint = {
        let mut g = inner_arc.lock().unwrap();
        g.status = ServiceStatus::Running { pid: Some(pid) };
        g.repaint_cb.clone()
    };
    logs.push(
        &cfg.id,
        &cfg.name,
        LogLevel::Success,
        format!(
            "PostgreSQL aktif! PID {} | {}:{}",
            pid, cfg.host, cfg.port
        ),
    );
    if let Some(cb) = repaint {
        cb();
    }

    // Ensure custom database exists if user specified a non-default database name
    if !cfg.database.trim().is_empty() && cfg.database != "postgres" {
        ensure_database_exists(bin_dir, cfg, logs);
    }

    // Spawn watcher thread to detect unexpected exit
    let watcher_inner = inner_arc.clone();
    let watcher_logs = logs.clone();
    let sid = cfg.id.clone();
    let sname = cfg.name.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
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
                    "Proses PostgreSQL berhenti (exit code: {:?}).",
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

fn ensure_database_exists(bin_dir: &Path, cfg: &PostgresServiceConfig, logs: &LogStore) {
    let psql = bin_dir.join("psql.exe");
    if !psql.is_file() {
        return;
    }
    let connect_host = if cfg.host == "*" || cfg.host == "0.0.0.0" {
        "127.0.0.1"
    } else {
        &cfg.host
    };
    let check_sql = format!(
        "SELECT 1 FROM pg_database WHERE datname = '{}';",
        cfg.database.replace('\'', "''")
    );
    if let Ok(out) = hidden_command(&psql)
        .env("PGPASSWORD", &cfg.password)
        .args([
            "-h",
            connect_host,
            "-p",
            &cfg.port.to_string(),
            "-U",
            &cfg.username,
            "-d",
            "postgres",
            "-tAc",
            &check_sql,
        ])
        .output()
    {
        if out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "1" {
            return;
        }
    }

    let create_sql = format!(
        "CREATE DATABASE \"{}\";",
        cfg.database.replace('"', "\"\"")
    );
    if let Ok(out) = hidden_command(&psql)
        .env("PGPASSWORD", &cfg.password)
        .args([
            "-h",
            connect_host,
            "-p",
            &cfg.port.to_string(),
            "-U",
            &cfg.username,
            "-d",
            "postgres",
            "-c",
            &create_sql,
        ])
        .output()
    {
        if out.status.success() {
            logs.push(
                &cfg.id,
                &cfg.name,
                LogLevel::Success,
                format!("Database '{}' berhasil dibuat otomatis.", cfg.database),
            );
        }
    }
}

fn read_postmaster_pid(data_dir: &Path) -> Option<u32> {
    let content = fs::read_to_string(data_dir.join("postmaster.pid")).ok()?;
    content.lines().next()?.trim().parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_postgres_bin_dir_layouts() {
        let base = std::env::temp_dir().join(format!("devtools-pg-test-{}", uuid::Uuid::new_v4()));
        let pgsql_bin = base.join("bin").join("postgresql").join("17.12-2").join("pgsql").join("bin");
        fs::create_dir_all(&pgsql_bin).unwrap();
        fs::write(pgsql_bin.join("postgres.exe"), b"").unwrap();
        fs::write(pgsql_bin.join("initdb.exe"), b"").unwrap();
        fs::write(pgsql_bin.join("pg_ctl.exe"), b"").unwrap();

        let managed = BinarySource::Managed {
            version: "17.12-2".to_string(),
        };
        let resolved = resolve_postgres_bin_dir(&managed, &base);
        assert_eq!(resolved, Some(pgsql_bin.clone()));

        let custom = BinarySource::CustomPath {
            path: pgsql_bin.to_string_lossy().to_string(),
        };
        assert_eq!(resolve_postgres_bin_dir(&custom, &base), Some(pgsql_bin));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_sync_postgresql_conf_replaces_block_without_duplication() {
        let dir = std::env::temp_dir().join(format!("devtools-conf-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("postgresql.conf"), "# original\nmax_connections = 100\n").unwrap();

        let mut cfg = PostgresServiceConfig::default_instance(&dir);
        cfg.port = 5439;
        cfg.host = "127.0.0.1".to_string();
        sync_postgresql_conf(&dir, &cfg).unwrap();

        cfg.port = 5440;
        sync_postgresql_conf(&dir, &cfg).unwrap();

        let text = fs::read_to_string(dir.join("postgresql.conf")).unwrap();
        assert_eq!(text.matches(DEVTOOLS_CONF_MARKER).count(), 1);
        assert!(text.contains("port = 5440"));
        assert!(!text.contains("port = 5439"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_end_to_end_password_sync_offline_and_online() {
        let bin_dir = PathBuf::from(
            "D:/Project/Learn/devtools/target/debug/runtime/bin/postgresql/17.12-2/pgsql/bin",
        );
        if !bin_dir.join("postgres.exe").is_file() {
            // Skip cleanly if portable PG binary hasn't been downloaded yet
            return;
        }

        let tmp_root =
            std::env::temp_dir().join(format!("devtools-e2e-pg-{}", uuid::Uuid::new_v4()));
        let data_dir = tmp_root.join("data");
        let logs = LogStore::new(tmp_root.join("logs"));

        let mut cfg = PostgresServiceConfig::default_instance(&tmp_root);
        cfg.port = 55498;
        cfg.host = "127.0.0.1".to_string();
        cfg.username = "postgres".to_string();
        cfg.password = "postgres".to_string();
        cfg.data_dir = data_dir.to_string_lossy().to_string();

        // 1. Initialize cluster with password "postgres"
        run_initdb(&bin_dir, &cfg, &logs).expect("initdb should succeed");

        // 2. Offline password sync to "postgress" while stopped
        sync_password_offline(&bin_dir, &data_dir, &cfg.username, "postgress")
            .expect("offline password sync should succeed");

        // 3. Start PostgreSQL (null stdio so child daemon doesn't hold test pipe open)
        let pg_ctl = bin_dir.join("pg_ctl.exe");
        let start_status = hidden_command(&pg_ctl)
            .args(["start", "-D"])
            .arg(&data_dir)
            .args(["-o", "-p 55498 -h 127.0.0.1", "-l"])
            .arg(tmp_root.join("pg.log"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("pg_ctl start");
        assert!(start_status.success(), "pg_ctl start failed");

        // Verify old password "postgres" is REJECTED and new password "postgress" is ACCEPTED
        assert!(
            !verify_password_online(&bin_dir, &cfg, "postgres"),
            "Old password must be rejected after offline sync"
        );
        assert!(
            verify_password_online(&bin_dir, &cfg, "postgress"),
            "New password must be accepted after offline sync"
        );

        // 4. Online password sync to "supersecret99" while running
        sync_password_online(&bin_dir, &cfg, "postgress", "supersecret99")
            .expect("online password sync should succeed");

        assert!(
            !verify_password_online(&bin_dir, &cfg, "postgress"),
            "Previous password must be rejected after online sync"
        );
        assert!(
            verify_password_online(&bin_dir, &cfg, "supersecret99"),
            "Updated password must be accepted after online sync"
        );

        // 5. Stop and clean up
        let _ = hidden_command(&pg_ctl)
            .args(["stop", "-D"])
            .arg(&data_dir)
            .args(["-m", "fast"])
            .output();
        let _ = fs::remove_dir_all(&tmp_root);
    }
}
