use crate::config::PostgresServiceConfig;
use crate::logger::{LogLevel, LogStore};
use chrono::Local;
use postgres::{Client, Config, NoTls, SimpleQueryMessage};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_RESULT_ROWS: usize = 2000;
const MAX_HISTORY_ITEMS: usize = 30;

#[derive(Debug, Clone)]
pub struct QueryResultSet {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub rows_affected: Option<u64>,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
pub struct QueryExecution {
    pub database: String,
    pub elapsed_ms: f64,
    pub result_sets: Vec<QueryResultSet>,
    pub error: Option<String>,
    pub executed_at: String,
}

#[derive(Debug, Clone)]
pub struct DbTableInfo {
    pub schema: String,
    pub name: String,
    pub is_view: bool,
}

#[derive(Debug, Clone)]
pub struct QueryHistoryItem {
    pub timestamp: String,
    pub database: String,
    pub sql: String,
    pub ok: bool,
    pub elapsed_ms: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SqlRunnerState {
    pub is_running: bool,
    pub is_loading_meta: bool,
    pub last_execution: Option<QueryExecution>,
    pub databases: Vec<String>,
    pub tables: Vec<DbTableInfo>,
    pub meta_error: Option<String>,
    pub history: Vec<QueryHistoryItem>,
    pub active_result_index: usize,
}

#[derive(Clone)]
pub struct SqlRunner {
    state: Arc<Mutex<SqlRunnerState>>,
    repaint_cb: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
}

impl SqlRunner {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(SqlRunnerState::default())),
            repaint_cb: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_repaint_callback(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut g) = self.repaint_cb.lock() {
            *g = Some(cb);
        }
    }

    fn request_repaint(&self) {
        if let Ok(g) = self.repaint_cb.lock() {
            if let Some(cb) = g.as_ref() {
                cb();
            }
        }
    }

    pub fn snapshot(&self) -> SqlRunnerState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn set_active_result_index(&self, idx: usize) {
        if let Ok(mut g) = self.state.lock() {
            g.active_result_index = idx;
        }
    }

    pub fn clear_results(&self) {
        if let Ok(mut g) = self.state.lock() {
            g.last_execution = None;
            g.active_result_index = 0;
        }
        self.request_repaint();
    }

    pub fn fetch_metadata(&self, cfg: PostgresServiceConfig, database: String) {
        {
            let mut g = self.state.lock().unwrap();
            if g.is_loading_meta {
                return;
            }
            g.is_loading_meta = true;
            g.meta_error = None;
        }
        self.request_repaint();

        let state_arc = self.state.clone();
        let runner = self.clone();

        std::thread::spawn(move || {
            let result = load_metadata_blocking(&cfg, &database);
            if let Ok(mut g) = state_arc.lock() {
                g.is_loading_meta = false;
                match result {
                    Ok((dbs, tables)) => {
                        g.databases = dbs;
                        g.tables = tables;
                        g.meta_error = None;
                    }
                    Err(e) => {
                        g.meta_error = Some(e);
                    }
                }
            }
            runner.request_repaint();
        });
    }

    pub fn execute_query(
        &self,
        cfg: PostgresServiceConfig,
        database: String,
        sql: String,
        logs: LogStore,
    ) {
        let trimmed = sql.trim().to_string();
        if trimmed.is_empty() {
            return;
        }

        {
            let mut g = self.state.lock().unwrap();
            if g.is_running {
                return;
            }
            g.is_running = true;
        }
        self.request_repaint();

        let state_arc = self.state.clone();
        let runner = self.clone();
        let should_refresh_meta = {
            let upper = trimmed.to_uppercase();
            upper.contains("CREATE ")
                || upper.contains("DROP ")
                || upper.contains("ALTER TABLE")
                || upper.contains("ALTER SCHEMA")
        };

        std::thread::spawn(move || {
            let started = Instant::now();
            let outcome = run_simple_query_blocking(&cfg, &database, &trimmed);
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            let timestamp = Local::now().format("%H:%M:%S").to_string();

            let (execution, ok) = match outcome {
                Ok(result_sets) => {
                    logs.push(
                        &cfg.id,
                        &cfg.name,
                        LogLevel::Info,
                        format!(
                            "SQL executed on '{}' ({:.1} ms, {} result set)",
                            database,
                            elapsed_ms,
                            result_sets.len()
                        ),
                    );
                    (
                        QueryExecution {
                            database: database.clone(),
                            elapsed_ms,
                            result_sets,
                            error: None,
                            executed_at: timestamp.clone(),
                        },
                        true,
                    )
                }
                Err(err_msg) => {
                    logs.push(
                        &cfg.id,
                        &cfg.name,
                        LogLevel::Error,
                        format!("SQL error on '{}': {}", database, err_msg),
                    );
                    (
                        QueryExecution {
                            database: database.clone(),
                            elapsed_ms,
                            result_sets: Vec::new(),
                            error: Some(err_msg),
                            executed_at: timestamp.clone(),
                        },
                        false,
                    )
                }
            };

            if let Ok(mut g) = state_arc.lock() {
                g.is_running = false;
                g.active_result_index = 0;
                g.last_execution = Some(execution);

                g.history.insert(
                    0,
                    QueryHistoryItem {
                        timestamp,
                        database: database.clone(),
                        sql: trimmed,
                        ok,
                        elapsed_ms,
                    },
                );
                if g.history.len() > MAX_HISTORY_ITEMS {
                    g.history.truncate(MAX_HISTORY_ITEMS);
                }
            }
            runner.request_repaint();

            if ok && should_refresh_meta {
                runner.fetch_metadata(cfg, database);
            }
        });
    }
}

fn connect_client(cfg: &PostgresServiceConfig, database: &str) -> Result<Client, String> {
    let host = if cfg.host == "*" || cfg.host == "0.0.0.0" {
        "127.0.0.1"
    } else {
        cfg.host.as_str()
    };

    let mut pg_cfg = Config::new();
    pg_cfg
        .host(host)
        .port(cfg.port)
        .user(&cfg.username)
        .password(&cfg.password)
        .dbname(database)
        .connect_timeout(Duration::from_secs(5));

    pg_cfg.connect(NoTls).map_err(format_pg_error)
}

pub fn run_simple_query_blocking(
    cfg: &PostgresServiceConfig,
    database: &str,
    sql: &str,
) -> Result<Vec<QueryResultSet>, String> {
    let mut client = connect_client(cfg, database)?;
    let messages = client.simple_query(sql).map_err(format_pg_error)?;

    let mut result_sets: Vec<QueryResultSet> = Vec::new();
    let mut current: Option<QueryResultSet> = None;

    for msg in messages {
        match msg {
            SimpleQueryMessage::RowDescription(desc) => {
                if let Some(prev) = current.take() {
                    result_sets.push(prev);
                }
                let columns = desc.iter().map(|c| c.name().to_string()).collect();
                current = Some(QueryResultSet {
                    columns,
                    rows: Vec::new(),
                    rows_affected: None,
                    truncated: false,
                });
            }
            SimpleQueryMessage::Row(row) => {
                let target = current.get_or_insert_with(|| QueryResultSet {
                    columns: (0..row.len()).map(|i| format!("col_{}", i + 1)).collect(),
                    rows: Vec::new(),
                    rows_affected: None,
                    truncated: false,
                });
                if target.rows.len() < MAX_RESULT_ROWS {
                    let values: Vec<Option<String>> =
                        (0..row.len()).map(|i| row.get(i).map(|s| s.to_string())).collect();
                    target.rows.push(values);
                } else {
                    target.truncated = true;
                }
            }
            SimpleQueryMessage::CommandComplete(count) => {
                if let Some(mut cur) = current.take() {
                    cur.rows_affected = Some(count);
                    result_sets.push(cur);
                } else {
                    result_sets.push(QueryResultSet {
                        columns: Vec::new(),
                        rows: Vec::new(),
                        rows_affected: Some(count),
                        truncated: false,
                    });
                }
            }
            _ => {}
        }
    }

    if let Some(last) = current.take() {
        result_sets.push(last);
    }

    Ok(result_sets)
}

fn load_metadata_blocking(
    cfg: &PostgresServiceConfig,
    database: &str,
) -> Result<(Vec<String>, Vec<DbTableInfo>), String> {
    let mut client = connect_client(cfg, database)?;

    let db_rows = client
        .query(
            "SELECT datname FROM pg_database WHERE datistemplate = false ORDER BY datname",
            &[],
        )
        .map_err(format_pg_error)?;
    let databases: Vec<String> = db_rows.iter().map(|r| r.get::<_, String>(0)).collect();

    let table_rows = client
        .query(
            "SELECT table_schema, table_name, table_type \
             FROM information_schema.tables \
             WHERE table_schema NOT IN ('pg_catalog', 'information_schema') \
             ORDER BY table_schema, table_name",
            &[],
        )
        .map_err(format_pg_error)?;

    let tables: Vec<DbTableInfo> = table_rows
        .iter()
        .map(|r| {
            let schema: String = r.get(0);
            let name: String = r.get(1);
            let ttype: String = r.get(2);
            DbTableInfo {
                schema,
                name,
                is_view: ttype.eq_ignore_ascii_case("VIEW"),
            }
        })
        .collect();

    Ok((databases, tables))
}

fn format_pg_error(err: postgres::Error) -> String {
    if let Some(db_err) = err.as_db_error() {
        let mut msg = format!(
            "{} [{}]: {}",
            db_err.severity(),
            db_err.code().code(),
            db_err.message()
        );
        if let Some(detail) = db_err.detail() {
            msg.push_str(&format!("\nDetail: {}", detail));
        }
        if let Some(hint) = db_err.hint() {
            msg.push_str(&format!("\nHint: {}", hint));
        }
        msg
    } else {
        err.to_string()
    }
}

pub fn result_set_to_csv(rs: &QueryResultSet) -> String {
    let mut out = String::new();
    if !rs.columns.is_empty() {
        let header: Vec<String> = rs.columns.iter().map(|c| csv_escape(c)).collect();
        out.push_str(&header.join(","));
        out.push('\n');
    }
    for row in &rs.rows {
        let cols: Vec<String> = row
            .iter()
            .map(|cell| match cell {
                Some(v) => csv_escape(v),
                None => String::new(),
            })
            .collect();
        out.push_str(&cols.join(","));
        out.push('\n');
    }
    out
}

fn csv_escape(value: &str) -> String {
    if value.contains(',') || value.contains('"') || value.contains('\n') || value.contains('\r') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_result_set_to_csv_escaping() {
        let rs = QueryResultSet {
            columns: vec!["id".into(), "name".into(), "note".into()],
            rows: vec![
                vec![Some("1".into()), Some("Alice, Jr.".into()), None],
                vec![Some("2".into()), Some("Bob \"B\"".into()), Some("ok".into())],
            ],
            rows_affected: Some(2),
            truncated: false,
        };
        let csv = result_set_to_csv(&rs);
        assert_eq!(
            csv,
            "id,name,note\n1,\"Alice, Jr.\",\n2,\"Bob \"\"B\"\"\",ok\n"
        );
    }
}
