use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ServiceKind {
    Postgres,
    Elasticsearch,
    Kibana,
}

impl ServiceKind {
    pub fn label(&self) -> &'static str {
        match self {
            ServiceKind::Postgres => "PostgreSQL",
            ServiceKind::Elasticsearch => "Elasticsearch",
            ServiceKind::Kibana => "Kibana",
        }
    }

    pub fn bin_subdir(&self) -> &'static str {
        match self {
            ServiceKind::Postgres => "postgresql",
            ServiceKind::Elasticsearch => "elasticsearch",
            ServiceKind::Kibana => "kibana",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum BinarySource {
    Managed { version: String },
    CustomPath { path: String },
}

#[derive(Debug, Clone)]
pub struct ServiceRelease {
    pub version: &'static str,
    pub label: &'static str,
    pub url: &'static str,
}

pub const POSTGRES_RELEASES: &[ServiceRelease] = &[
    ServiceRelease {
        version: "17.12-2",
        label: "PostgreSQL 17.12 (Recommended)",
        url: "https://get.enterprisedb.com/postgresql/postgresql-17.12-2-windows-x64-binaries.zip",
    },
    ServiceRelease {
        version: "18.7-2",
        label: "PostgreSQL 18.7 (Latest)",
        url: "https://get.enterprisedb.com/postgresql/postgresql-18.7-2-windows-x64-binaries.zip",
    },
    ServiceRelease {
        version: "16.16-2",
        label: "PostgreSQL 16.16 (LTS)",
        url: "https://get.enterprisedb.com/postgresql/postgresql-16.16-2-windows-x64-binaries.zip",
    },
    ServiceRelease {
        version: "15.20-2",
        label: "PostgreSQL 15.20",
        url: "https://get.enterprisedb.com/postgresql/postgresql-15.20-2-windows-x64-binaries.zip",
    },
];

pub const ELASTICSEARCH_RELEASES: &[ServiceRelease] = &[
    ServiceRelease {
        version: "8.18.2",
        label: "Elasticsearch 8.18.2 (Recommended)",
        url: "https://artifacts.elastic.co/downloads/elasticsearch/elasticsearch-8.18.2-windows-x86_64.zip",
    },
    ServiceRelease {
        version: "9.0.5",
        label: "Elasticsearch 9.0.5 (Latest)",
        url: "https://artifacts.elastic.co/downloads/elasticsearch/elasticsearch-9.0.5-windows-x86_64.zip",
    },
    ServiceRelease {
        version: "8.17.8",
        label: "Elasticsearch 8.17.8 (LTS)",
        url: "https://artifacts.elastic.co/downloads/elasticsearch/elasticsearch-8.17.8-windows-x86_64.zip",
    },
];

pub const KIBANA_RELEASES: &[ServiceRelease] = &[
    ServiceRelease {
        version: "8.18.2",
        label: "Kibana 8.18.2 (Recommended)",
        url: "https://artifacts.elastic.co/downloads/kibana/kibana-8.18.2-windows-x86_64.zip",
    },
    ServiceRelease {
        version: "9.0.5",
        label: "Kibana 9.0.5 (Latest)",
        url: "https://artifacts.elastic.co/downloads/kibana/kibana-9.0.5-windows-x86_64.zip",
    },
    ServiceRelease {
        version: "8.17.8",
        label: "Kibana 8.17.8 (LTS)",
        url: "https://artifacts.elastic.co/downloads/kibana/kibana-8.17.8-windows-x86_64.zip",
    },
];

pub fn find_release(kind: ServiceKind, version: &str) -> Option<&'static ServiceRelease> {
    let list = match kind {
        ServiceKind::Postgres => POSTGRES_RELEASES,
        ServiceKind::Elasticsearch => ELASTICSEARCH_RELEASES,
        ServiceKind::Kibana => KIBANA_RELEASES,
    };
    list.iter().find(|r| r.version == version)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PostgresServiceConfig {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub database: String,
    pub data_dir: String,
    pub binary_source: BinarySource,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub extra_args: String,
}

impl PostgresServiceConfig {
    pub fn default_instance(runtime_root: &Path) -> Self {
        let data_dir = runtime_root
            .join("data")
            .join("postgresql")
            .join("pg-default");
        Self {
            id: "pg-default".to_string(),
            name: "PostgreSQL 17".to_string(),
            host: "127.0.0.1".to_string(),
            port: 5432,
            username: "postgres".to_string(),
            password: "postgres".to_string(),
            database: "postgres".to_string(),
            data_dir: normalize_path_string(&data_dir),
            binary_source: BinarySource::Managed {
                version: "17.12-2".to_string(),
            },
            auto_start: false,
            extra_args: String::new(),
        }
    }

    pub fn new_instance(runtime_root: &Path, index: usize, port: u16, version: &str) -> Self {
        let id = format!("pg-{}", index);
        let major = version.split('.').next().unwrap_or(version);
        let data_dir = runtime_root.join("data").join("postgresql").join(&id);
        Self {
            id,
            name: format!("PostgreSQL {} (#{})", major, index),
            host: "127.0.0.1".to_string(),
            port,
            username: "postgres".to_string(),
            password: "postgres".to_string(),
            database: "postgres".to_string(),
            data_dir: normalize_path_string(&data_dir),
            binary_source: BinarySource::Managed {
                version: version.to_string(),
            },
            auto_start: false,
            extra_args: String::new(),
        }
    }

    pub fn connection_url(&self) -> String {
        format!(
            "postgresql://{}:{}@{}:{}/{}",
            self.username, self.password, self.host, self.port, self.database
        )
    }

    pub fn masked_connection_url(&self) -> String {
        let masked = if self.password.is_empty() {
            String::new()
        } else {
            "••••••".to_string()
        };
        format!(
            "postgresql://{}:{}@{}:{}/{}",
            self.username, masked, self.host, self.port, self.database
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ElasticsearchServiceConfig {
    pub id: String,
    pub name: String,
    pub host: String,
    pub http_port: u16,
    pub transport_port: u16,
    pub cluster_name: String,
    pub node_name: String,
    pub heap_mb: u32,
    #[serde(default)]
    pub security_enabled: bool,
    pub data_dir: String,
    pub binary_source: BinarySource,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub extra_yaml: String,
}

impl ElasticsearchServiceConfig {
    pub fn default_instance(runtime_root: &Path) -> Self {
        let data_dir = runtime_root
            .join("data")
            .join("elasticsearch")
            .join("es-default");
        Self {
            id: "es-default".to_string(),
            name: "Elasticsearch 8".to_string(),
            host: "127.0.0.1".to_string(),
            http_port: 9200,
            transport_port: 9300,
            cluster_name: "devtools-cluster".to_string(),
            node_name: "devtools-node-1".to_string(),
            heap_mb: 512,
            security_enabled: false,
            data_dir: normalize_path_string(&data_dir),
            binary_source: BinarySource::Managed {
                version: "8.18.2".to_string(),
            },
            auto_start: false,
            extra_yaml: String::new(),
        }
    }

    pub fn new_instance(
        runtime_root: &Path,
        index: usize,
        http_port: u16,
        transport_port: u16,
        version: &str,
    ) -> Self {
        let id = format!("es-{}", index);
        let major = version.split('.').next().unwrap_or(version);
        let data_dir = runtime_root.join("data").join("elasticsearch").join(&id);
        Self {
            id,
            name: format!("Elasticsearch {} (#{})", major, index),
            host: "127.0.0.1".to_string(),
            http_port,
            transport_port,
            cluster_name: format!("devtools-cluster-{}", index),
            node_name: format!("devtools-node-{}", index),
            heap_mb: 512,
            security_enabled: false,
            data_dir: normalize_path_string(&data_dir),
            binary_source: BinarySource::Managed {
                version: version.to_string(),
            },
            auto_start: false,
            extra_yaml: String::new(),
        }
    }

    pub fn endpoint_url(&self) -> String {
        let scheme = if self.security_enabled { "https" } else { "http" };
        let h = if self.host == "0.0.0.0" || self.host == "*" {
            "127.0.0.1"
        } else {
            &self.host
        };
        format!("{}://{}:{}", scheme, h, self.http_port)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KibanaServiceConfig {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub elasticsearch_url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    pub data_dir: String,
    pub binary_source: BinarySource,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub extra_yaml: String,
}

impl KibanaServiceConfig {
    pub fn default_instance(runtime_root: &Path) -> Self {
        let data_dir = runtime_root
            .join("data")
            .join("kibana")
            .join("kibana-default");
        Self {
            id: "kibana-default".to_string(),
            name: "Kibana 8".to_string(),
            host: "127.0.0.1".to_string(),
            port: 5601,
            elasticsearch_url: "http://127.0.0.1:9200".to_string(),
            username: String::new(),
            password: String::new(),
            data_dir: normalize_path_string(&data_dir),
            binary_source: BinarySource::Managed {
                version: "8.18.2".to_string(),
            },
            auto_start: false,
            extra_yaml: String::new(),
        }
    }

    pub fn new_instance(
        runtime_root: &Path,
        index: usize,
        port: u16,
        es_url: String,
        version: &str,
    ) -> Self {
        let id = format!("kibana-{}", index);
        let major = version.split('.').next().unwrap_or(version);
        let data_dir = runtime_root.join("data").join("kibana").join(&id);
        Self {
            id,
            name: format!("Kibana {} (#{})", major, index),
            host: "127.0.0.1".to_string(),
            port,
            elasticsearch_url: es_url,
            username: String::new(),
            password: String::new(),
            data_dir: normalize_path_string(&data_dir),
            binary_source: BinarySource::Managed {
                version: version.to_string(),
            },
            auto_start: false,
            extra_yaml: String::new(),
        }
    }

    pub fn web_url(&self) -> String {
        let h = if self.host == "0.0.0.0" || self.host == "*" {
            "127.0.0.1"
        } else {
            &self.host
        };
        format!("http://{}:{}", h, self.port)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub runtime_root: String,
    #[serde(default)]
    pub stop_services_on_exit: bool,
    #[serde(default)]
    pub postgres_services: Vec<PostgresServiceConfig>,
    #[serde(default)]
    pub elasticsearch_services: Vec<ElasticsearchServiceConfig>,
    #[serde(default)]
    pub kibana_services: Vec<KibanaServiceConfig>,
}

impl AppConfig {
    pub fn default_runtime_root() -> PathBuf {
        if let Ok(exe) = std::env::current_exe() {
            let exe_str = exe.to_string_lossy().to_lowercase();
            if !exe_str.contains("\\target\\debug\\") && !exe_str.contains("\\target\\release\\") {
                if let Some(parent) = exe.parent() {
                    let portable_runtime = parent.join("runtime");
                    if can_write_dir(&portable_runtime) {
                        return portable_runtime;
                    }
                    // Fallback to %LOCALAPPDATA%\Devtools\runtime if installed in read-only Program Files
                    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
                        return PathBuf::from(local_app_data)
                            .join("Devtools")
                            .join("runtime");
                    }
                    return portable_runtime;
                }
            }
        }
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("runtime")
    }

    pub fn config_file_path(runtime_root: &Path) -> PathBuf {
        runtime_root.join("devtools.toml")
    }

    pub fn load_or_create() -> Result<Self> {
        let root = Self::default_runtime_root();
        fs::create_dir_all(&root).with_context(|| {
            format!("Gagal membuat folder runtime: {}", root.display())
        })?;
        fs::create_dir_all(root.join("bin").join("postgresql"))?;
        fs::create_dir_all(root.join("bin").join("elasticsearch"))?;
        fs::create_dir_all(root.join("bin").join("kibana"))?;
        fs::create_dir_all(root.join("data").join("postgresql"))?;
        fs::create_dir_all(root.join("data").join("elasticsearch"))?;
        fs::create_dir_all(root.join("data").join("kibana"))?;
        fs::create_dir_all(root.join("logs"))?;

        let cfg_path = Self::config_file_path(&root);
        if cfg_path.exists() {
            let raw = fs::read_to_string(&cfg_path).with_context(|| {
                format!("Gagal membaca konfigurasi: {}", cfg_path.display())
            })?;
            let mut parsed: AppConfig = toml::from_str(&raw).with_context(|| {
                format!("Format TOML tidak valid pada {}", cfg_path.display())
            })?;
            let mut mutated = false;
            if parsed.runtime_root.is_empty() {
                parsed.runtime_root = normalize_path_string(&root);
                mutated = true;
            }
            let effective_root = PathBuf::from(&parsed.runtime_root);
            if parsed.postgres_services.is_empty() {
                parsed
                    .postgres_services
                    .push(PostgresServiceConfig::default_instance(&effective_root));
                mutated = true;
            }
            if parsed.elasticsearch_services.is_empty() {
                parsed
                    .elasticsearch_services
                    .push(ElasticsearchServiceConfig::default_instance(&effective_root));
                mutated = true;
            }
            if parsed.kibana_services.is_empty() {
                parsed
                    .kibana_services
                    .push(KibanaServiceConfig::default_instance(&effective_root));
                mutated = true;
            }
            if mutated {
                let _ = parsed.save();
            }
            Ok(parsed)
        } else {
            let cfg = Self {
                runtime_root: normalize_path_string(&root),
                stop_services_on_exit: true,
                postgres_services: vec![PostgresServiceConfig::default_instance(&root)],
                elasticsearch_services: vec![ElasticsearchServiceConfig::default_instance(&root)],
                kibana_services: vec![KibanaServiceConfig::default_instance(&root)],
            };
            cfg.save()?;
            Ok(cfg)
        }
    }

    pub fn save(&self) -> Result<()> {
        let root = PathBuf::from(&self.runtime_root);
        fs::create_dir_all(&root)?;
        let cfg_path = Self::config_file_path(&root);
        let content = toml::to_string_pretty(self)?;
        fs::write(&cfg_path, content).with_context(|| {
            format!("Gagal menyimpan konfigurasi: {}", cfg_path.display())
        })?;
        Ok(())
    }

    pub fn root_path(&self) -> PathBuf {
        PathBuf::from(&self.runtime_root)
    }

    pub fn managed_bin_dir(&self, kind: ServiceKind, version: &str) -> PathBuf {
        self.root_path()
            .join("bin")
            .join(kind.bin_subdir())
            .join(version)
    }

    pub fn next_available_pg_port(&self) -> u16 {
        let mut port = 5432u16;
        while self.postgres_services.iter().any(|s| s.port == port) {
            port = port.saturating_add(1);
        }
        port
    }

    pub fn next_available_es_ports(&self) -> (u16, u16) {
        let mut http = 9200u16;
        while self.elasticsearch_services.iter().any(|s| s.http_port == http) {
            http = http.saturating_add(1);
        }
        let mut transport = 9300u16;
        while self
            .elasticsearch_services
            .iter()
            .any(|s| s.transport_port == transport)
        {
            transport = transport.saturating_add(1);
        }
        (http, transport)
    }

    pub fn next_available_kibana_port(&self) -> u16 {
        let mut port = 5601u16;
        while self.kibana_services.iter().any(|s| s.port == port) {
            port = port.saturating_add(1);
        }
        port
    }
}

pub fn normalize_path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn can_write_dir(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".devtools-write-check");
    if fs::write(&probe, b"ok").is_ok() {
        let _ = fs::remove_file(&probe);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_connection_urls_and_next_port() {
        let root = PathBuf::from("D:/tmp/devtools-test");
        let pg = PostgresServiceConfig::default_instance(&root);
        assert_eq!(
            pg.connection_url(),
            "postgresql://postgres:postgres@127.0.0.1:5432/postgres"
        );
        assert!(pg.masked_connection_url().contains("••••••"));

        let es = ElasticsearchServiceConfig::default_instance(&root);
        assert_eq!(es.endpoint_url(), "http://127.0.0.1:9200");

        let kb = KibanaServiceConfig::default_instance(&root);
        assert_eq!(kb.web_url(), "http://127.0.0.1:5601");

        let cfg = AppConfig {
            runtime_root: normalize_path_string(&root),
            stop_services_on_exit: true,
            postgres_services: vec![pg],
            elasticsearch_services: vec![es],
            kibana_services: vec![kb],
        };
        assert_eq!(cfg.next_available_pg_port(), 5433);
        assert_eq!(cfg.next_available_es_ports(), (9201, 9301));
        assert_eq!(cfg.next_available_kibana_port(), 5602);
    }

    #[test]
    fn test_release_catalog_lookup() {
        let pg = find_release(ServiceKind::Postgres, "17.12-2").expect("PG release");
        assert!(pg.url.ends_with("-windows-x64-binaries.zip"));

        let es = find_release(ServiceKind::Elasticsearch, "8.18.2").expect("ES release");
        assert!(es.url.ends_with("-windows-x86_64.zip"));

        let kb = find_release(ServiceKind::Kibana, "8.18.2").expect("Kibana release");
        assert!(kb.url.ends_with("-windows-x86_64.zip"));
    }
}
