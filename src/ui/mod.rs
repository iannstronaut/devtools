pub mod logs_panel;
pub mod query_panel;
pub mod services_panel;
pub mod settings_panel;
pub mod theme;

use crate::config::{
    AppConfig, ElasticsearchServiceConfig, KibanaServiceConfig, PostgresServiceConfig, ServiceKind,
};
use crate::downloader::{DownloadManager, DownloadPhase, format_bytes};
use crate::logger::LogStore;
use crate::service::ServiceManager;
use crate::service::elasticsearch::detect_system_elasticsearch_installations;
use crate::service::kibana::detect_system_kibana_installations;
use crate::service::postgres::detect_system_postgres_installations;
use crate::sql::SqlRunner;
use crate::ui::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_PINK, ACCENT_PRIMARY, ACCENT_ROSE, ACCENT_TEAL,
    BG_CANVAS, BG_CHROME, BG_SURFACE, BORDER_HAIRLINE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
    ghost_button, icon_button, install_fonts_and_theme, load_app_logo_texture, status_color,
    status_dot, tint,
};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use egui_phosphor::regular as ic;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Services,
    Query,
    Settings,
    Logs,
}

#[derive(Debug, Clone)]
pub enum ServiceEditDraft {
    Postgres(PostgresServiceConfig),
    Elasticsearch(ElasticsearchServiceConfig),
    Kibana(KibanaServiceConfig),
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub message: String,
    pub is_error: bool,
    pub created_at: Instant,
}

pub struct DevtoolsApp {
    pub config: AppConfig,
    pub manager: ServiceManager,
    pub logs: LogStore,
    pub downloader: DownloadManager,
    pub active_tab: ActiveTab,
    pub selected_service_id: String,
    pub selected_pg_id: String,
    pub services_filter: Option<ServiceKind>,

    // Settings editor draft
    pub edit_draft: Option<ServiceEditDraft>,
    pub saved_password_before_edit: String,
    pub show_password_in_settings: bool,
    pub show_password_in_cards: bool,
    pub detected_system_pg: Vec<PathBuf>,
    pub detected_system_es: Vec<PathBuf>,
    pub detected_system_kb: Vec<PathBuf>,
    pub confirm_reset_cluster: bool,
    pub confirm_delete_service: bool,

    // Logs panel state
    pub log_service_filter: String,
    pub log_level_filter: logs_panel::LogLevelFilter,
    pub log_search: String,
    pub log_auto_scroll: bool,
    pub last_seen_log_id: u64,

    // SQL Query panel state
    pub sql_runner: SqlRunner,
    pub query_sql: String,
    pub query_database: String,
    pub query_show_tables: bool,
    pub query_table_search: String,
    pub query_meta_loaded: bool,

    // App brand logo texture (`ic_app.png`)
    pub app_logo: Option<egui::TextureHandle>,

    // Toast feedback
    pub toast: Option<Toast>,
}

impl DevtoolsApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_fonts_and_theme(&cc.egui_ctx);
        let app_logo = load_app_logo_texture(&cc.egui_ctx);

        let config = AppConfig::load_or_create().unwrap_or_else(|e| {
            eprintln!("Config fallback error: {:#}", e);
            let root = AppConfig::default_runtime_root();
            AppConfig {
                runtime_root: crate::config::normalize_path_string(&root),
                stop_services_on_exit: true,
                postgres_services: vec![PostgresServiceConfig::default_instance(&root)],
                elasticsearch_services: vec![ElasticsearchServiceConfig::default_instance(&root)],
                kibana_services: vec![KibanaServiceConfig::default_instance(&root)],
            }
        });

        let logs = LogStore::new(config.root_path().join("logs"));
        logs.system_info(format!(
            "Devtools ready. Runtime root: {}",
            config.runtime_root
        ));

        let mut manager = ServiceManager::new(&config, logs.clone());
        let downloader = DownloadManager::new();
        let sql_runner = SqlRunner::new();

        let repaint_ctx = cc.egui_ctx.clone();
        let repaint_cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            repaint_ctx.request_repaint();
        });
        logs.set_repaint_callback(repaint_cb.clone());
        manager.set_repaint_callback(repaint_cb.clone());
        downloader.set_repaint_callback(repaint_cb.clone());
        sql_runner.set_repaint_callback(repaint_cb);

        // Auto-start flagged services
        for svc in &config.postgres_services {
            if svc.auto_start {
                if let Some(rt) = manager.get_postgres(&svc.id) {
                    let _ = crate::service::DevService::start(rt.as_ref());
                }
            }
        }
        for svc in &config.elasticsearch_services {
            if svc.auto_start {
                if let Some(rt) = manager.get_elasticsearch(&svc.id) {
                    let _ = crate::service::DevService::start(rt.as_ref());
                }
            }
        }
        for svc in &config.kibana_services {
            if svc.auto_start {
                if let Some(rt) = manager.get_kibana(&svc.id) {
                    let _ = crate::service::DevService::start(rt.as_ref());
                }
            }
        }

        let first_pg = config.postgres_services.first().cloned();
        let selected_service_id = first_pg
            .as_ref()
            .map(|s| s.id.clone())
            .or_else(|| config.elasticsearch_services.first().map(|s| s.id.clone()))
            .or_else(|| config.kibana_services.first().map(|s| s.id.clone()))
            .unwrap_or_default();
        let selected_pg_id = first_pg
            .as_ref()
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let edit_draft = first_pg.as_ref().map(|s| ServiceEditDraft::Postgres(s.clone()));
        let saved_password_before_edit = first_pg
            .as_ref()
            .map(|s| s.password.clone())
            .unwrap_or_default();
        let query_database = first_pg
            .as_ref()
            .map(|s| s.database.clone())
            .unwrap_or_else(|| "postgres".to_string());

        Self {
            config,
            manager,
            logs,
            downloader,
            active_tab: ActiveTab::Services,
            selected_service_id,
            selected_pg_id,
            services_filter: None,
            edit_draft,
            saved_password_before_edit,
            show_password_in_settings: false,
            show_password_in_cards: false,
            detected_system_pg: detect_system_postgres_installations(),
            detected_system_es: detect_system_elasticsearch_installations(),
            detected_system_kb: detect_system_kibana_installations(),
            confirm_reset_cluster: false,
            confirm_delete_service: false,
            log_service_filter: "all".to_string(),
            log_level_filter: logs_panel::LogLevelFilter::All,
            log_search: String::new(),
            log_auto_scroll: true,
            last_seen_log_id: 0,
            sql_runner,
            query_sql: "SELECT version();".to_string(),
            query_database,
            query_show_tables: false,
            query_table_search: String::new(),
            query_meta_loaded: false,
            app_logo,
            toast: None,
        }
    }

    pub fn notify(&mut self, msg: impl Into<String>, is_error: bool) {
        let message = msg.into();
        if is_error {
            self.logs.system_error(&message);
        } else {
            self.logs.system_info(&message);
        }
        self.toast = Some(Toast {
            message,
            is_error,
            created_at: Instant::now(),
        });
    }

    pub fn select_service(&mut self, id: &str) {
        let changed = self.selected_service_id != id;
        self.selected_service_id = id.to_string();

        if let Some(svc) = self.config.postgres_services.iter().find(|s| s.id == id) {
            self.edit_draft = Some(ServiceEditDraft::Postgres(svc.clone()));
            self.saved_password_before_edit = svc.password.clone();
            if self.selected_pg_id != id || changed {
                self.selected_pg_id = id.to_string();
                self.query_database = svc.database.clone();
                self.query_meta_loaded = false;
            }
        } else if let Some(svc) = self
            .config
            .elasticsearch_services
            .iter()
            .find(|s| s.id == id)
        {
            self.edit_draft = Some(ServiceEditDraft::Elasticsearch(svc.clone()));
            self.saved_password_before_edit.clear();
        } else if let Some(svc) = self.config.kibana_services.iter().find(|s| s.id == id) {
            self.edit_draft = Some(ServiceEditDraft::Kibana(svc.clone()));
            self.saved_password_before_edit = svc.password.clone();
        }

        self.confirm_reset_cluster = false;
        self.confirm_delete_service = false;
    }

    pub fn add_new_postgres_instance(&mut self) {
        let next_idx = self.config.postgres_services.len() + 1;
        let next_port = self.config.next_available_pg_port();
        let new_svc = PostgresServiceConfig::new_instance(
            &self.config.root_path(),
            next_idx,
            next_port,
            "17.12-2",
        );
        let new_id = new_svc.id.clone();
        self.config.postgres_services.push(new_svc);
        if let Err(e) = self.config.save() {
            self.notify(format!("Gagal menyimpan konfigurasi: {:#}", e), true);
            return;
        }
        self.manager.sync_with_config(&self.config);
        self.select_service(&new_id);
        self.active_tab = ActiveTab::Settings;
        self.notify(
            format!("Instance PostgreSQL baru dibuat pada port {}.", next_port),
            false,
        );
    }

    pub fn add_new_elasticsearch_instance(&mut self) {
        let next_idx = self.config.elasticsearch_services.len() + 1;
        let (http_port, transport_port) = self.config.next_available_es_ports();
        let new_svc = ElasticsearchServiceConfig::new_instance(
            &self.config.root_path(),
            next_idx,
            http_port,
            transport_port,
            "8.18.2",
        );
        let new_id = new_svc.id.clone();
        self.config.elasticsearch_services.push(new_svc);
        if let Err(e) = self.config.save() {
            self.notify(format!("Gagal menyimpan konfigurasi: {:#}", e), true);
            return;
        }
        self.manager.sync_with_config(&self.config);
        self.select_service(&new_id);
        self.active_tab = ActiveTab::Settings;
        self.notify(
            format!(
                "Instance Elasticsearch baru dibuat pada port {}.",
                http_port
            ),
            false,
        );
    }

    pub fn add_new_kibana_instance(&mut self) {
        let next_idx = self.config.kibana_services.len() + 1;
        let next_port = self.config.next_available_kibana_port();
        let es_url = self
            .config
            .elasticsearch_services
            .first()
            .map(|e| e.endpoint_url())
            .unwrap_or_else(|| "http://127.0.0.1:9200".to_string());
        let new_svc = KibanaServiceConfig::new_instance(
            &self.config.root_path(),
            next_idx,
            next_port,
            es_url,
            "8.18.2",
        );
        let new_id = new_svc.id.clone();
        self.config.kibana_services.push(new_svc);
        if let Err(e) = self.config.save() {
            self.notify(format!("Gagal menyimpan konfigurasi: {:#}", e), true);
            return;
        }
        self.manager.sync_with_config(&self.config);
        self.select_service(&new_id);
        self.active_tab = ActiveTab::Settings;
        self.notify(
            format!("Instance Kibana baru dibuat pada port {}.", next_port),
            false,
        );
    }

    pub fn trigger_download(&mut self, kind: ServiceKind, version: &str) {
        let target_dir = self.config.managed_bin_dir(kind, version);
        if let Err(e) = self.downloader.start_service_download(
            kind,
            version.to_string(),
            target_dir,
            self.logs.clone(),
        ) {
            self.notify(format!("{:#}", e), true);
        }
    }

    fn render_top_bar(&mut self, ctx: &egui::Context) {
        let mut add_kind: Option<ServiceKind> = None;

        egui::TopBottomPanel::top("devtools_top_bar")
            .frame(
                egui::Frame::new()
                    .fill(BG_CHROME)
                    .inner_margin(Margin::symmetric(14, 8))
                    .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    if let Some(ref tex) = self.app_logo {
                        ui.add(
                            egui::Image::new((tex.id(), egui::vec2(24.0, 24.0)))
                                .corner_radius(CornerRadius::same(5)),
                        );
                    }

                    ui.label(
                        RichText::new("Devtools")
                            .size(14.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );

                    egui::Frame::new()
                        .fill(BG_SURFACE)
                        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(5, 1))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("v0.2")
                                    .size(10.0)
                                    .monospace()
                                    .color(TEXT_MUTED),
                            );
                        });

                    ui.add_space(4.0);

                    let running = self.manager.running_count();
                    let total = self.manager.total_count();
                    let active_color = if running > 0 {
                        ACCENT_EMERALD
                    } else {
                        TEXT_MUTED
                    };

                    egui::Frame::new()
                        .fill(tint(active_color, 18))
                        .stroke(Stroke::new(1.0_f32, tint(active_color, 50)))
                        .corner_radius(CornerRadius::same(99))
                        .inner_margin(Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                status_dot(ui, active_color, running > 0);
                                ui.label(
                                    RichText::new(format!("{}/{} Running", running, total))
                                        .size(11.0)
                                        .strong()
                                        .color(active_color),
                                );
                            });
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;

                        if icon_button(
                            ui,
                            ic::FOLDER_OPEN,
                            &format!("Buka folder runtime ({})", self.config.runtime_root),
                            TEXT_SECONDARY,
                            true,
                        )
                        .clicked()
                        {
                            let _ = open::that(&self.config.runtime_root);
                        }

                        // Multi-service "+ New" dropdown menu
                        ui.menu_button(
                            RichText::new(format!("{}  New Service {}", ic::PLUS, ic::CARET_DOWN))
                                .size(12.0)
                                .strong()
                                .color(ACCENT_PRIMARY),
                            |ui| {
                                if ui
                                    .button(
                                        RichText::new(format!("{}  PostgreSQL", ic::DATABASE))
                                            .size(12.0)
                                            .color(ACCENT_PRIMARY),
                                    )
                                    .clicked()
                                {
                                    add_kind = Some(ServiceKind::Postgres);
                                    ui.close_menu();
                                }
                                if ui
                                    .button(
                                        RichText::new(format!(
                                            "{}  Elasticsearch",
                                            ic::MAGNIFYING_GLASS
                                        ))
                                        .size(12.0)
                                        .color(ACCENT_TEAL),
                                    )
                                    .clicked()
                                {
                                    add_kind = Some(ServiceKind::Elasticsearch);
                                    ui.close_menu();
                                }
                                if ui
                                    .button(
                                        RichText::new(format!("{}  Kibana", ic::CHART_BAR))
                                            .size(12.0)
                                            .color(ACCENT_PINK),
                                    )
                                    .clicked()
                                {
                                    add_kind = Some(ServiceKind::Kibana);
                                    ui.close_menu();
                                }
                            },
                        );

                        if ghost_button(ui, ic::STOP, "Stop All", ACCENT_ROSE, running > 0)
                            .clicked()
                        {
                            self.manager.stop_all_async();
                        }

                        if ghost_button(
                            ui,
                            ic::PLAY,
                            "Start All",
                            ACCENT_EMERALD,
                            running < total,
                        )
                        .clicked()
                        {
                            self.manager.start_all();
                        }
                    });
                });
            });

        match add_kind {
            Some(ServiceKind::Postgres) => self.add_new_postgres_instance(),
            Some(ServiceKind::Elasticsearch) => self.add_new_elasticsearch_instance(),
            Some(ServiceKind::Kibana) => self.add_new_kibana_instance(),
            None => {}
        }
    }

    fn render_download_banner(&mut self, ctx: &egui::Context) {
        let dl_state = self.downloader.state();
        if dl_state.phase == DownloadPhase::Idle {
            return;
        }

        let (icon, label, color) = match &dl_state.phase {
            DownloadPhase::Downloading => (ic::CLOUD_ARROW_DOWN, "DOWNLOADING", ACCENT_PRIMARY),
            DownloadPhase::Extracting => (ic::PACKAGE, "EXTRACTING", ACCENT_AMBER),
            DownloadPhase::Completed => (ic::CHECK_CIRCLE, "READY", ACCENT_EMERALD),
            DownloadPhase::Cancelled => (ic::PROHIBIT, "CANCELLED", TEXT_MUTED),
            DownloadPhase::Failed(_) => (ic::X_CIRCLE, "FAILED", ACCENT_ROSE),
            DownloadPhase::Idle => ("", "", TEXT_MUTED),
        };

        egui::TopBottomPanel::top("download_progress_banner")
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(16, 22, 34))
                    .inner_margin(Margin::symmetric(14, 7))
                    .stroke(Stroke::new(1.0_f32, tint(color, 120))),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(icon).size(14.0).color(color));
                    ui.label(RichText::new(label).size(11.0).strong().color(color));
                    ui.label(
                        RichText::new(&dl_state.message)
                            .size(12.0)
                            .color(TEXT_PRIMARY),
                    );

                    if dl_state.phase == DownloadPhase::Downloading && dl_state.speed_bps > 0.0 {
                        ui.label(
                            RichText::new(format!(
                                "{}/s",
                                format_bytes(dl_state.speed_bps as u64)
                            ))
                            .size(11.0)
                            .monospace()
                            .color(TEXT_MUTED),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if dl_state.is_busy() {
                            if ghost_button(ui, ic::X, "Cancel", ACCENT_ROSE, true).clicked() {
                                self.downloader.cancel();
                            }
                        } else if icon_button(ui, ic::X, "Dismiss", TEXT_SECONDARY, true).clicked()
                        {
                            self.downloader.reset_if_done();
                        }
                    });
                });

                if dl_state.is_busy() {
                    ui.add_space(5.0);
                    let bar = egui::ProgressBar::new(dl_state.progress_fraction())
                        .fill(color)
                        .show_percentage()
                        .animate(true)
                        .desired_height(10.0);
                    ui.add(bar);
                }
            });
    }

    fn render_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("devtools_sidebar")
            .resizable(false)
            .exact_width(204.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_CHROME)
                    .inner_margin(Margin::symmetric(10, 10))
                    .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("WORKSPACE")
                        .size(10.0)
                        .strong()
                        .color(TEXT_MUTED),
                );
                ui.add_space(4.0);

                let nav_items = [
                    (ActiveTab::Services, ic::STACK, "Services"),
                    (ActiveTab::Query, ic::CODE, "SQL Query"),
                    (ActiveTab::Settings, ic::SLIDERS_HORIZONTAL, "Settings"),
                    (ActiveTab::Logs, ic::TERMINAL_WINDOW, "Live Logs"),
                ];

                for (tab, icon, label) in nav_items {
                    let selected = self.active_tab == tab;
                    let fill = if selected {
                        tint(ACCENT_PRIMARY, 26)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let stroke = if selected {
                        Stroke::new(1.0_f32, tint(ACCENT_PRIMARY, 100))
                    } else {
                        Stroke::NONE
                    };
                    let icon_col = if selected { ACCENT_PRIMARY } else { TEXT_MUTED };
                    let text_col = if selected {
                        TEXT_PRIMARY
                    } else {
                        TEXT_SECONDARY
                    };

                    let frame_resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.label(RichText::new(icon).size(14.5).color(icon_col));
                                ui.label(
                                    RichText::new(label).size(12.5).strong().color(text_col),
                                );
                            });
                        })
                        .response
                        .interact(egui::Sense::click());

                    if frame_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if frame_resp.clicked() {
                        self.active_tab = tab;
                    }
                    ui.add_space(2.0);
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("INSTANCES")
                            .size(10.0)
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{}", self.manager.total_count()))
                                .size(10.0)
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    });
                });
                ui.add_space(4.0);

                // Collect all instances across Postgres, Elasticsearch, Kibana
                let mut instances: Vec<(String, String, u16, ServiceKind)> = Vec::new();
                for s in &self.config.postgres_services {
                    instances.push((s.id.clone(), s.name.clone(), s.port, ServiceKind::Postgres));
                }
                for s in &self.config.elasticsearch_services {
                    instances.push((
                        s.id.clone(),
                        s.name.clone(),
                        s.http_port,
                        ServiceKind::Elasticsearch,
                    ));
                }
                for s in &self.config.kibana_services {
                    instances.push((s.id.clone(), s.name.clone(), s.port, ServiceKind::Kibana));
                }

                let mut clicked_id: Option<String> = None;
                egui::ScrollArea::vertical()
                    .id_salt("sidebar_instances_scroll")
                    .max_height((ui.available_height() - 88.0).max(80.0))
                    .show(ui, |ui| {
                        for (id, name, port, kind) in &instances {
                            let status = self.manager.status_of(id);
                            let dot_color = status_color(&status);
                            let is_selected = self.selected_service_id == *id;
                            let (kind_ic, kind_col) = match kind {
                                ServiceKind::Postgres => (ic::DATABASE, ACCENT_PRIMARY),
                                ServiceKind::Elasticsearch => (ic::MAGNIFYING_GLASS, ACCENT_TEAL),
                                ServiceKind::Kibana => (ic::CHART_BAR, ACCENT_PINK),
                            };

                            let resp = egui::Frame::new()
                                .fill(if is_selected {
                                    BG_SURFACE
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .corner_radius(CornerRadius::same(6))
                                .stroke(if is_selected {
                                    Stroke::new(1.0_f32, BORDER_HAIRLINE)
                                } else {
                                    Stroke::NONE
                                })
                                .inner_margin(Margin::symmetric(7, 5))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        status_dot(ui, dot_color, status.is_running());
                                        ui.label(RichText::new(kind_ic).size(11.5).color(kind_col));
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(name)
                                                    .size(11.5)
                                                    .strong()
                                                    .color(if is_selected {
                                                        TEXT_PRIMARY
                                                    } else {
                                                        TEXT_SECONDARY
                                                    }),
                                            )
                                            .truncate(),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!(":{}", port))
                                                        .size(10.5)
                                                        .monospace()
                                                        .color(TEXT_MUTED),
                                                );
                                            },
                                        );
                                    });
                                })
                                .response
                                .interact(egui::Sense::click());

                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                clicked_id = Some(id.clone());
                            }
                            ui.add_space(2.0);
                        }
                    });

                if let Some(id) = clicked_id {
                    self.select_service(&id);
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(2.0);
                    let mut stop_on_exit = self.config.stop_services_on_exit;
                    if ui
                        .checkbox(
                            &mut stop_on_exit,
                            RichText::new("Stop on exit")
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        )
                        .changed()
                    {
                        self.config.stop_services_on_exit = stop_on_exit;
                        let _ = self.config.save();
                    }
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(BG_SURFACE)
                        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(RichText::new(ic::CPU).size(13.0).color(ACCENT_PRIMARY));
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    ui.label(
                                        RichText::new("Devtools Stack")
                                            .size(11.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.label(
                                        RichText::new("PG · Elastic · Kibana")
                                            .size(10.0)
                                            .color(TEXT_MUTED),
                                    );
                                });
                            });
                        });
                });
            });
    }

    fn render_toast(&mut self, ctx: &egui::Context) {
        if let Some(toast) = &self.toast {
            if toast.created_at.elapsed() > Duration::from_secs(4) {
                self.toast = None;
                return;
            }
            let (icon, color) = if toast.is_error {
                (ic::X_CIRCLE, ACCENT_ROSE)
            } else {
                (ic::CHECK_CIRCLE, ACCENT_EMERALD)
            };
            let msg = toast.message.clone();
            let mut dismiss = false;

            egui::TopBottomPanel::bottom("devtools_toast")
                .frame(
                    egui::Frame::new()
                        .fill(BG_SURFACE)
                        .inner_margin(Margin::symmetric(14, 6))
                        .stroke(Stroke::new(1.0_f32, tint(color, 110))),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(icon).size(14.0).color(color));
                        ui.label(RichText::new(msg).size(12.0).color(TEXT_PRIMARY));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(ui, ic::X, "Tutup", TEXT_MUTED, true).clicked() {
                                dismiss = true;
                            }
                        });
                    });
                });

            if dismiss {
                self.toast = None;
            }
        }
    }
}

impl eframe::App for DevtoolsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render_top_bar(ctx);
        self.render_download_banner(ctx);
        self.render_sidebar(ctx);
        self.render_toast(ctx);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::same(14)),
            )
            .show(ctx, |ui| match self.active_tab {
                ActiveTab::Services => services_panel::render(self, ui),
                ActiveTab::Query => query_panel::render(self, ui),
                ActiveTab::Settings => settings_panel::render(self, ui),
                ActiveTab::Logs => logs_panel::render(self, ui),
            });

        if self.toast.is_some()
            || self.downloader.state().is_busy()
            || self.sql_runner.snapshot().is_running
        {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.config.stop_services_on_exit {
            self.manager.stop_all_blocking();
        }
    }
}
