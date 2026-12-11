use chrono::Local;
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const MAX_LOG_ENTRIES: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Success,
    Warn,
    Error,
    Debug,
}

impl LogLevel {
    pub fn badge(&self) -> &'static str {
        match self {
            LogLevel::Info => "INFO",
            LogLevel::Success => "OK",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERR",
            LogLevel::Debug => "DBG",
        }
    }
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    #[allow(dead_code)]
    pub id: u64,
    pub timestamp: String,
    pub service_id: String,
    pub service_name: String,
    pub level: LogLevel,
    pub message: String,
}

struct LogStoreInner {
    entries: VecDeque<LogEntry>,
    next_id: u64,
    logs_dir: PathBuf,
    repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
}

#[derive(Clone)]
pub struct LogStore {
    inner: Arc<Mutex<LogStoreInner>>,
}

impl LogStore {
    pub fn new(logs_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&logs_dir);
        Self {
            inner: Arc::new(Mutex::new(LogStoreInner {
                entries: VecDeque::with_capacity(512),
                next_id: 1,
                logs_dir,
                repaint_cb: None,
            })),
        }
    }

    pub fn set_repaint_callback(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.repaint_cb = Some(cb);
        }
    }

    pub fn push(
        &self,
        service_id: impl Into<String>,
        service_name: impl Into<String>,
        level: LogLevel,
        message: impl Into<String>,
    ) {
        let service_id = service_id.into();
        let service_name = service_name.into();
        let message = message.into();
        let timestamp = Local::now().format("%H:%M:%S%.3f").to_string();

        let repaint = {
            let mut guard = match self.inner.lock() {
                Ok(g) => g,
                Err(_) => return,
            };

            let id = guard.next_id;
            guard.next_id += 1;

            let entry = LogEntry {
                id,
                timestamp: timestamp.clone(),
                service_id: service_id.clone(),
                service_name: service_name.clone(),
                level,
                message: message.clone(),
            };

            if guard.entries.len() >= MAX_LOG_ENTRIES {
                guard.entries.pop_front();
            }
            guard.entries.push_back(entry);

            // Persist to per-service log file on disk
            let file_path = guard.logs_dir.join(format!("{}.log", service_id));
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(file_path) {
                let _ = writeln!(
                    f,
                    "[{}] [{}] [{}] {}",
                    timestamp,
                    level.badge(),
                    service_name,
                    message
                );
            }

            guard.repaint_cb.clone()
        };

        if let Some(cb) = repaint {
            cb();
        }
    }

    pub fn system_info(&self, msg: impl Into<String>) {
        self.push("system", "Devtools", LogLevel::Info, msg);
    }

    #[allow(dead_code)]
    pub fn system_success(&self, msg: impl Into<String>) {
        self.push("system", "Devtools", LogLevel::Success, msg);
    }

    #[allow(dead_code)]
    pub fn system_warn(&self, msg: impl Into<String>) {
        self.push("system", "Devtools", LogLevel::Warn, msg);
    }

    pub fn system_error(&self, msg: impl Into<String>) {
        self.push("system", "Devtools", LogLevel::Error, msg);
    }

    pub fn push_postgres_line(
        &self,
        service_id: &str,
        service_name: &str,
        line: &str,
    ) {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            return;
        }
        let upper = trimmed.to_uppercase();
        let level = if upper.contains("FATAL:")
            || upper.contains("PANIC:")
            || upper.contains("ERROR:")
        {
            LogLevel::Error
        } else if upper.contains("WARNING:") || upper.contains("HINT:") {
            LogLevel::Warn
        } else if upper.contains("DATABASE SYSTEM IS READY TO ACCEPT CONNECTIONS") {
            LogLevel::Success
        } else {
            LogLevel::Info
        };
        self.push(service_id, service_name, level, trimmed);
    }

    pub fn push_service_line(&self, service_id: &str, service_name: &str, line: &str) {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            return;
        }
        let upper = trimmed.to_uppercase();
        let level = if upper.contains("[ERROR]")
            || upper.contains("FATAL")
            || upper.contains("EXCEPTION")
            || upper.contains("ERROR:")
        {
            LogLevel::Error
        } else if upper.contains("[WARN") || upper.contains("WARNING") {
            LogLevel::Warn
        } else if upper.contains("STARTED")
            || upper.contains("KIBANA IS NOW AVAILABLE")
            || upper.contains("HTTP SERVER RUNNING AT")
        {
            LogLevel::Success
        } else {
            LogLevel::Info
        };
        self.push(service_id, service_name, level, trimmed);
    }

    pub fn snapshot(&self) -> Vec<LogEntry> {
        match self.inner.lock() {
            Ok(g) => g.entries.iter().cloned().collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn clear(&self, service_filter: Option<&str>) {
        let repaint = {
            let mut guard = match self.inner.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            match service_filter {
                None => guard.entries.clear(),
                Some(sid) => guard.entries.retain(|e| e.service_id != sid),
            }
            guard.repaint_cb.clone()
        };
        if let Some(cb) = repaint {
            cb();
        }
    }

    pub fn latest_id(&self) -> u64 {
        match self.inner.lock() {
            Ok(g) => g.next_id.saturating_sub(1),
            Err(_) => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_postgres_log_classification_and_clear() {
        let dir = std::env::temp_dir().join(format!("devtools-log-test-{}", uuid::Uuid::new_v4()));
        let store = LogStore::new(dir.clone());
        store.push_postgres_line("pg-1", "PostgreSQL 17", "FATAL: role does not exist");
        store.push_postgres_line("pg-1", "PostgreSQL 17", "WARNING: check config");
        store.push_postgres_line(
            "pg-1",
            "PostgreSQL 17",
            "LOG: database system is ready to accept connections",
        );

        let snap = store.snapshot();
        assert_eq!(snap.len(), 3);
        assert_eq!(snap[0].level, LogLevel::Error);
        assert_eq!(snap[1].level, LogLevel::Warn);
        assert_eq!(snap[2].level, LogLevel::Success);

        store.clear(Some("pg-1"));
        assert!(store.snapshot().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
