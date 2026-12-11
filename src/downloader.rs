use crate::config::{ServiceKind, find_release};
use crate::logger::{LogLevel, LogStore};
use anyhow::{Context, Result, bail};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadPhase {
    Idle,
    Downloading,
    Extracting,
    Completed,
    Cancelled,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct DownloadState {
    pub phase: DownloadPhase,
    #[allow(dead_code)]
    pub service_label: String,
    #[allow(dead_code)]
    pub version: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bps: f64,
    pub extract_done: usize,
    pub extract_total: usize,
    pub message: String,
}

impl Default for DownloadState {
    fn default() -> Self {
        Self {
            phase: DownloadPhase::Idle,
            service_label: String::new(),
            version: String::new(),
            downloaded_bytes: 0,
            total_bytes: None,
            speed_bps: 0.0,
            extract_done: 0,
            extract_total: 0,
            message: String::new(),
        }
    }
}

impl DownloadState {
    pub fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            DownloadPhase::Downloading | DownloadPhase::Extracting
        )
    }

    pub fn progress_fraction(&self) -> f32 {
        match self.phase {
            DownloadPhase::Downloading => match self.total_bytes {
                Some(total) if total > 0 => {
                    (self.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32
                }
                _ => 0.0,
            },
            DownloadPhase::Extracting => {
                if self.extract_total > 0 {
                    (self.extract_done as f32 / self.extract_total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
            DownloadPhase::Completed => 1.0,
            _ => 0.0,
        }
    }
}

#[derive(Clone)]
pub struct DownloadManager {
    state: Arc<Mutex<DownloadState>>,
    cancel_flag: Arc<AtomicBool>,
    repaint_cb: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
}

impl DownloadManager {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(DownloadState::default())),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            repaint_cb: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_repaint_callback(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut guard) = self.repaint_cb.lock() {
            *guard = Some(cb);
        }
    }

    fn request_repaint(&self) {
        if let Ok(guard) = self.repaint_cb.lock() {
            if let Some(cb) = guard.as_ref() {
                cb();
            }
        }
    }

    pub fn state(&self) -> DownloadState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn reset_if_done(&self) {
        if let Ok(mut g) = self.state.lock() {
            if !g.is_busy() {
                *g = DownloadState::default();
            }
        }
        self.request_repaint();
    }

    pub fn start_service_download(
        &self,
        kind: ServiceKind,
        version: String,
        target_dir: PathBuf,
        logs: LogStore,
    ) -> Result<()> {
        {
            let guard = self.state.lock().unwrap();
            if guard.is_busy() {
                bail!("Sedang ada proses download/ekstraksi yang berjalan.");
            }
        }

        let release = find_release(kind, &version).with_context(|| {
            format!(
                "Versi {} '{}' tidak ditemukan di katalog.",
                kind.label(),
                version
            )
        })?;
        let url = release.url.to_string();
        let svc_label = kind.label().to_string();

        self.cancel_flag.store(false, Ordering::SeqCst);
        {
            let mut g = self.state.lock().unwrap();
            *g = DownloadState {
                phase: DownloadPhase::Downloading,
                service_label: svc_label.clone(),
                version: version.clone(),
                downloaded_bytes: 0,
                total_bytes: None,
                speed_bps: 0.0,
                extract_done: 0,
                extract_total: 0,
                message: format!("Menghubungi server untuk {} {}...", svc_label, version),
            };
        }
        self.request_repaint();

        let state_arc = self.state.clone();
        let cancel_arc = self.cancel_flag.clone();
        let manager_clone = self.clone();

        std::thread::spawn(move || {
            logs.push(
                "system",
                "Downloader",
                LogLevel::Info,
                format!("Mulai mengunduh {} {} dari {}", svc_label, version, url),
            );

            let res = run_download_and_extract(
                &url,
                &svc_label,
                &version,
                &target_dir,
                &state_arc,
                &cancel_arc,
                &manager_clone,
                &logs,
            );

            match res {
                Ok(()) => {
                    if let Ok(mut g) = state_arc.lock() {
                        g.phase = DownloadPhase::Completed;
                        g.message = format!(
                            "{} {} siap digunakan di {}",
                            svc_label,
                            version,
                            target_dir.display()
                        );
                    }
                    logs.push(
                        "system",
                        "Downloader",
                        LogLevel::Success,
                        format!(
                            "{} {} berhasil diunduh & diekstrak ke {}",
                            svc_label,
                            version,
                            target_dir.display()
                        ),
                    );
                }
                Err(err) => {
                    let cancelled = cancel_arc.load(Ordering::SeqCst);
                    if cancelled {
                        if let Ok(mut g) = state_arc.lock() {
                            g.phase = DownloadPhase::Cancelled;
                            g.message = "Download dibatalkan oleh pengguna.".to_string();
                        }
                        logs.push(
                            "system",
                            "Downloader",
                            LogLevel::Warn,
                            format!("Download {} {} dibatalkan.", svc_label, version),
                        );
                    } else {
                        let msg = format!("{:#}", err);
                        if let Ok(mut g) = state_arc.lock() {
                            g.phase = DownloadPhase::Failed(msg.clone());
                            g.message = format!("Gagal: {}", msg);
                        }
                        logs.push(
                            "system",
                            "Downloader",
                            LogLevel::Error,
                            format!("Gagal mengunduh {} {}: {}", svc_label, version, msg),
                        );
                    }
                }
            }
            manager_clone.request_repaint();
        });

        Ok(())
    }
}

/// Apply Windows extended-length path prefix (`\\?\`) when needed so deeply nested archives
/// (like Kibana's node_modules) never fail with MAX_PATH (260 char) errors.
fn to_long_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(path)
        };
        let normalized = abs.to_string_lossy().replace('/', "\\");
        if normalized.starts_with(r"\\?\") {
            PathBuf::from(normalized)
        } else if normalized.len() >= 200 {
            PathBuf::from(format!(r"\\?\{}", normalized))
        } else {
            PathBuf::from(normalized)
        }
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

#[allow(clippy::too_many_arguments)]
fn run_download_and_extract(
    url: &str,
    svc_label: &str,
    version: &str,
    target_dir: &Path,
    state_arc: &Arc<Mutex<DownloadState>>,
    cancel_arc: &Arc<AtomicBool>,
    manager: &DownloadManager,
    logs: &LogStore,
) -> Result<()> {
    fs::create_dir_all(target_dir)
        .with_context(|| format!("Gagal membuat folder target {}", target_dir.display()))?;

    let safe_prefix = svc_label.to_lowercase().replace(' ', "-");
    let temp_zip = target_dir.join(format!("{}-{}.zip.part", safe_prefix, version));
    if temp_zip.exists() {
        let _ = fs::remove_file(&temp_zip);
    }

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(None)
        .user_agent("Devtools/0.1 (Windows; Rust)")
        .build()
        .context("Gagal menginisialisasi HTTP client")?;

    let mut response = client
        .get(url)
        .send()
        .with_context(|| format!("Gagal terhubung ke {}", url))?;

    if !response.status().is_success() {
        bail!("Server mengembalikan status HTTP {}", response.status());
    }

    let total_bytes = response.content_length();
    if let Ok(mut g) = state_arc.lock() {
        g.total_bytes = total_bytes;
        g.message = format!("Mengunduh {} {}...", svc_label, version);
    }
    manager.request_repaint();

    let mut out_file = File::create(&temp_zip)
        .with_context(|| format!("Gagal membuat file sementara {}", temp_zip.display()))?;

    let mut buf = [0u8; 64 * 1024];
    let mut downloaded: u64 = 0;
    let started = Instant::now();
    let mut last_ui_update = Instant::now();

    loop {
        if cancel_arc.load(Ordering::SeqCst) {
            drop(out_file);
            let _ = fs::remove_file(&temp_zip);
            bail!("Dibatalkan");
        }

        let n = response
            .read(&mut buf)
            .context("Gagal membaca stream download")?;
        if n == 0 {
            break;
        }
        out_file
            .write_all(&buf[..n])
            .context("Gagal menulis file download")?;
        downloaded += n as u64;

        if last_ui_update.elapsed() >= Duration::from_millis(100) {
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let speed = downloaded as f64 / elapsed;
            if let Ok(mut g) = state_arc.lock() {
                g.downloaded_bytes = downloaded;
                g.speed_bps = speed;
                g.message = format!(
                    "Mengunduh {} {} ({} / {})",
                    svc_label,
                    version,
                    format_bytes(downloaded),
                    total_bytes
                        .map(format_bytes)
                        .unwrap_or_else(|| "?".to_string())
                );
            }
            manager.request_repaint();
            last_ui_update = Instant::now();
        }
    }

    out_file.flush()?;
    drop(out_file);

    logs.push(
        "system",
        "Downloader",
        LogLevel::Info,
        format!(
            "Unduhan {} {} selesai ({}). Memulai ekstraksi arsip ZIP...",
            svc_label,
            version,
            format_bytes(downloaded)
        ),
    );

    let zip_file = File::open(&temp_zip).context("Gagal membuka arsip ZIP")?;
    let mut archive = zip::ZipArchive::new(zip_file).context("Arsip ZIP rusak atau tidak valid")?;
    let total_entries = archive.len();

    if let Ok(mut g) = state_arc.lock() {
        g.phase = DownloadPhase::Extracting;
        g.downloaded_bytes = downloaded;
        g.extract_done = 0;
        g.extract_total = total_entries;
        g.message = format!("Mengekstrak {} {} ({} file)...", svc_label, version, total_entries);
    }
    manager.request_repaint();

    let mut last_extract_update = Instant::now();

    for i in 0..total_entries {
        if cancel_arc.load(Ordering::SeqCst) {
            let _ = fs::remove_file(&temp_zip);
            bail!("Dibatalkan saat ekstraksi");
        }

        let mut file = archive.by_index(i)?;
        let Some(rel_path) = file.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };

        let out_path = to_long_path(&target_dir.join(rel_path));
        if file.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                if !parent.exists() {
                    fs::create_dir_all(parent)?;
                }
            }
            let mut outfile = File::create(&out_path)
                .with_context(|| format!("Gagal membuat file {}", out_path.display()))?;
            io::copy(&mut file, &mut outfile)?;
        }

        if last_extract_update.elapsed() >= Duration::from_millis(80) || i + 1 == total_entries {
            if let Ok(mut g) = state_arc.lock() {
                g.extract_done = i + 1;
                g.message = format!(
                    "Mengekstrak {} {} ({}/{} file)...",
                    svc_label,
                    version,
                    i + 1,
                    total_entries
                );
            }
            manager.request_repaint();
            last_extract_update = Instant::now();
        }
    }

    drop(archive);
    let _ = fs::remove_file(&temp_zip);
    Ok(())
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
        format!("{:.1} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}
