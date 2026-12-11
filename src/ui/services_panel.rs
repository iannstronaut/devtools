use crate::config::{BinarySource, ServiceKind};
use crate::logger::LogLevel;
use crate::service::{DevService, ServiceStatus};
use crate::ui::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_PINK, ACCENT_PRIMARY, ACCENT_ROSE, ACCENT_TEAL, BG_INSET,
    BG_SURFACE_ELEVATED, BORDER_HAIRLINE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, card_frame,
    ghost_button, icon_button, pill, primary_button, status_color, tint,
};
use crate::ui::{ActiveTab, DevtoolsApp};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use egui_phosphor::regular as ic;

pub fn render(app: &mut DevtoolsApp, ui: &mut egui::Ui) {
    // Compact header + service filter chips
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Services")
                .size(16.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.label(
            RichText::new("PostgreSQL · Elasticsearch · Kibana")
                .size(12.0)
                .color(TEXT_MUTED),
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let filters: &[(Option<ServiceKind>, &str, Color32)] = &[
                (Some(ServiceKind::Kibana), "Kibana", ACCENT_PINK),
                (Some(ServiceKind::Elasticsearch), "Elasticsearch", ACCENT_TEAL),
                (Some(ServiceKind::Postgres), "PostgreSQL", ACCENT_PRIMARY),
                (None, "All", TEXT_PRIMARY),
            ];
            for (kind_opt, label, color) in filters {
                let active = app.services_filter == *kind_opt;
                let btn = egui::Button::new(
                    RichText::new(*label)
                        .size(11.0)
                        .strong()
                        .color(if active { *color } else { TEXT_MUTED }),
                )
                .fill(if active {
                    tint(*color, 24)
                } else {
                    BG_SURFACE_ELEVATED
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if active {
                        tint(*color, 90)
                    } else {
                        BORDER_HAIRLINE
                    },
                ))
                .corner_radius(CornerRadius::same(5));
                if ui.add(btn).clicked() {
                    app.services_filter = *kind_opt;
                }
            }
        });
    });

    ui.add_space(8.0);

    let dl_busy = app.downloader.state().is_busy();
    let filter = app.services_filter;

    egui::ScrollArea::vertical()
        .id_salt("services_scroll")
        .show(ui, |ui| {
            // 1. PostgreSQL Cards
            if filter.is_none() || filter == Some(ServiceKind::Postgres) {
                let pg_services = app.config.postgres_services.clone();
                for svc in &pg_services {
                    render_postgres_card(app, ui, svc, dl_busy);
                    ui.add_space(8.0);
                }
            }

            // 2. Elasticsearch Cards
            if filter.is_none() || filter == Some(ServiceKind::Elasticsearch) {
                let es_services = app.config.elasticsearch_services.clone();
                for svc in &es_services {
                    render_elasticsearch_card(app, ui, svc, dl_busy);
                    ui.add_space(8.0);
                }
            }

            // 3. Kibana Cards
            if filter.is_none() || filter == Some(ServiceKind::Kibana) {
                let kb_services = app.config.kibana_services.clone();
                for svc in &kb_services {
                    render_kibana_card(app, ui, svc, dl_busy);
                    ui.add_space(8.0);
                }
            }

            // Recent Activity Console Preview
            render_recent_activity(app, ui);
        });
}

fn render_service_tile(ui: &mut egui::Ui, icon: &str, status: &ServiceStatus, brand_accent: Color32) {
    let tile_accent = if status.is_running() {
        ACCENT_EMERALD
    } else if matches!(status, ServiceStatus::Error(_)) {
        ACCENT_ROSE
    } else {
        brand_accent
    };
    egui::Frame::new()
        .fill(tint(tile_accent, 24))
        .stroke(Stroke::new(1.0_f32, tint(tile_accent, 70)))
        .corner_radius(CornerRadius::same(7))
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(
                Vec2::splat(34.0),
                egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                |ui| {
                    ui.label(RichText::new(icon).size(18.0).color(tile_accent));
                },
            );
        });
}

fn render_postgres_card(
    app: &mut DevtoolsApp,
    ui: &mut egui::Ui,
    svc: &crate::config::PostgresServiceConfig,
    dl_busy: bool,
) {
    let Some(rt) = app.manager.get_postgres(&svc.id) else {
        return;
    };
    let inspection = rt.inspect();
    let status = inspection.status.clone();
    let s_color = status_color(&status);

    let border_col = if status.is_running() {
        tint(ACCENT_EMERALD, 95)
    } else if matches!(status, ServiceStatus::Error(_)) {
        tint(ACCENT_ROSE, 110)
    } else {
        BORDER_HAIRLINE
    };

    card_frame(border_col).show(ui, |ui| {
        ui.set_width(ui.available_width());

        ui.horizontal(|ui| {
            render_service_tile(ui, ic::DATABASE, &status, ACCENT_PRIMARY);
            ui.add_space(4.0);

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new(&svc.name)
                            .size(13.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    pill(ui, None, status.label(), s_color);
                    pill(ui, Some(ic::PLUG), &format!("{}", svc.port), ACCENT_PRIMARY);
                    if let ServiceStatus::Running { pid: Some(pid) } = status {
                        ui.label(
                            RichText::new(format!("PID {}", pid))
                                .size(11.0)
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    }
                });

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (bin_ic, bin_col, bin_label) =
                        binary_status_meta(&svc.binary_source, inspection.binary_ready, "PG");
                    ui.label(RichText::new(bin_ic).size(11.5).color(bin_col));
                    ui.label(RichText::new(bin_label).size(11.0).color(TEXT_SECONDARY));

                    if let Some(ver) = &inspection.version_text {
                        let short_ver = ver.replace("postgres (PostgreSQL) ", "v");
                        ui.label(RichText::new("·").size(11.0).color(TEXT_MUTED));
                        ui.label(RichText::new(short_ver).size(11.0).monospace().color(TEXT_MUTED));
                    }

                    ui.label(RichText::new("·").size(11.0).color(TEXT_MUTED));
                    ui.label(
                        RichText::new(if inspection.data_initialized {
                            "Cluster ready"
                        } else {
                            "Auto-init on start"
                        })
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;

                if icon_button(ui, ic::GEAR_SIX, "Configure service", TEXT_SECONDARY, true).clicked()
                {
                    app.select_service(&svc.id);
                    app.active_tab = ActiveTab::Settings;
                }
                if icon_button(ui, ic::SCROLL, "View live logs", TEXT_SECONDARY, true).clicked() {
                    app.log_service_filter = svc.id.clone();
                    app.active_tab = ActiveTab::Logs;
                }
                if icon_button(
                    ui,
                    ic::FOLDER_OPEN,
                    &format!("Open data folder ({})", svc.data_dir),
                    TEXT_SECONDARY,
                    true,
                )
                .clicked()
                {
                    let _ = std::fs::create_dir_all(&svc.data_dir);
                    let _ = open::that(&svc.data_dir);
                }
                if icon_button(
                    ui,
                    ic::TERMINAL,
                    "Open psql terminal",
                    ACCENT_PRIMARY,
                    status.is_running() && inspection.binary_ready,
                )
                .clicked()
                {
                    if let Err(e) = rt.open_psql_terminal() {
                        app.notify(format!("{:#}", e), true);
                    }
                }
                if icon_button(
                    ui,
                    ic::CODE,
                    "Open SQL Query workbench",
                    ACCENT_EMERALD,
                    status.is_running(),
                )
                .clicked()
                {
                    app.select_service(&svc.id);
                    app.query_database = svc.database.clone();
                    app.query_meta_loaded = false;
                    app.active_tab = ActiveTab::Query;
                }

                render_primary_service_controls(
                    app,
                    ui,
                    ServiceKind::Postgres,
                    &svc.id,
                    &svc.binary_source,
                    inspection.binary_ready,
                    !inspection.data_initialized,
                    &status,
                    dl_busy,
                    || rt.start(),
                    || rt.stop(),
                    || rt.restart(),
                );
            });
        });

        ui.add_space(7.0);

        // Connection URL bar
        egui::Frame::new()
            .fill(BG_INSET)
            .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(ic::LINK_SIMPLE).size(12.5).color(TEXT_MUTED));
                    let url_text = if app.show_password_in_cards {
                        svc.connection_url()
                    } else {
                        svc.masked_connection_url()
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(url_text)
                                .monospace()
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        )
                        .selectable(true),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if icon_button(ui, ic::COPY, "Copy connection URL", TEXT_SECONDARY, true)
                            .clicked()
                        {
                            ui.ctx().copy_text(svc.connection_url());
                            app.notify("Connection URL disalin ke clipboard.", false);
                        }
                        let eye_ic = if app.show_password_in_cards {
                            ic::EYE_SLASH
                        } else {
                            ic::EYE
                        };
                        if icon_button(
                            ui,
                            eye_ic,
                            if app.show_password_in_cards {
                                "Sembunyikan password"
                            } else {
                                "Tampilkan password"
                            },
                            TEXT_SECONDARY,
                            true,
                        )
                        .clicked()
                        {
                            app.show_password_in_cards = !app.show_password_in_cards;
                        }
                    });
                });
            });

        render_error_box(ui, &status);
    });
}

fn render_elasticsearch_card(
    app: &mut DevtoolsApp,
    ui: &mut egui::Ui,
    svc: &crate::config::ElasticsearchServiceConfig,
    dl_busy: bool,
) {
    let Some(rt) = app.manager.get_elasticsearch(&svc.id) else {
        return;
    };
    let inspection = rt.inspect();
    let status = inspection.status.clone();
    let s_color = status_color(&status);

    let border_col = if status.is_running() {
        tint(ACCENT_EMERALD, 95)
    } else if matches!(status, ServiceStatus::Error(_)) {
        tint(ACCENT_ROSE, 110)
    } else {
        BORDER_HAIRLINE
    };

    card_frame(border_col).show(ui, |ui| {
        ui.set_width(ui.available_width());

        ui.horizontal(|ui| {
            render_service_tile(ui, ic::MAGNIFYING_GLASS, &status, ACCENT_TEAL);
            ui.add_space(4.0);

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new(&svc.name)
                            .size(13.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    pill(ui, None, status.label(), s_color);
                    pill(
                        ui,
                        Some(ic::PLUG),
                        &format!("{}", svc.http_port),
                        ACCENT_TEAL,
                    );
                    if let ServiceStatus::Running { pid: Some(pid) } = status {
                        ui.label(
                            RichText::new(format!("PID {}", pid))
                                .size(11.0)
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    }
                });

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (bin_ic, bin_col, bin_label) =
                        binary_status_meta(&svc.binary_source, inspection.binary_ready, "ES");
                    ui.label(RichText::new(bin_ic).size(11.5).color(bin_col));
                    ui.label(RichText::new(bin_label).size(11.0).color(TEXT_SECONDARY));

                    if let Some(ver) = &inspection.version_text {
                        ui.label(RichText::new("·").size(11.0).color(TEXT_MUTED));
                        ui.label(RichText::new(ver).size(11.0).monospace().color(TEXT_MUTED));
                    }

                    ui.label(RichText::new("·").size(11.0).color(TEXT_MUTED));
                    ui.label(
                        RichText::new(format!(
                            "Heap {}MB · Security {}",
                            svc.heap_mb,
                            if svc.security_enabled { "ON" } else { "OFF" }
                        ))
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;

                if icon_button(ui, ic::GEAR_SIX, "Configure Elasticsearch", TEXT_SECONDARY, true)
                    .clicked()
                {
                    app.select_service(&svc.id);
                    app.active_tab = ActiveTab::Settings;
                }
                if icon_button(ui, ic::SCROLL, "View live logs", TEXT_SECONDARY, true).clicked() {
                    app.log_service_filter = svc.id.clone();
                    app.active_tab = ActiveTab::Logs;
                }
                if icon_button(
                    ui,
                    ic::FOLDER_OPEN,
                    &format!("Open data folder ({})", svc.data_dir),
                    TEXT_SECONDARY,
                    true,
                )
                .clicked()
                {
                    let _ = std::fs::create_dir_all(&svc.data_dir);
                    let _ = open::that(&svc.data_dir);
                }
                if icon_button(
                    ui,
                    ic::GLOBE,
                    &format!("Buka {} di browser", svc.endpoint_url()),
                    ACCENT_TEAL,
                    status.is_running(),
                )
                .clicked()
                {
                    let _ = open::that(svc.endpoint_url());
                }

                render_primary_service_controls(
                    app,
                    ui,
                    ServiceKind::Elasticsearch,
                    &svc.id,
                    &svc.binary_source,
                    inspection.binary_ready,
                    false,
                    &status,
                    dl_busy,
                    || rt.start(),
                    || rt.stop(),
                    || rt.restart(),
                );
            });
        });

        ui.add_space(7.0);

        let url = svc.endpoint_url();
        egui::Frame::new()
            .fill(BG_INSET)
            .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(ic::LINK_SIMPLE).size(12.5).color(TEXT_MUTED));
                    ui.add(
                        egui::Label::new(
                            RichText::new(&url)
                                .monospace()
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        )
                        .selectable(true),
                    );
                    ui.label(
                        RichText::new(format!("· cluster: {}", svc.cluster_name))
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, ic::COPY, "Copy Endpoint URL", TEXT_SECONDARY, true)
                            .clicked()
                        {
                            ui.ctx().copy_text(url.clone());
                            app.notify("Elasticsearch URL disalin ke clipboard.", false);
                        }
                    });
                });
            });

        render_error_box(ui, &status);
    });
}

fn render_kibana_card(
    app: &mut DevtoolsApp,
    ui: &mut egui::Ui,
    svc: &crate::config::KibanaServiceConfig,
    dl_busy: bool,
) {
    let Some(rt) = app.manager.get_kibana(&svc.id) else {
        return;
    };
    let inspection = rt.inspect();
    let status = inspection.status.clone();
    let s_color = status_color(&status);

    let border_col = if status.is_running() {
        tint(ACCENT_EMERALD, 95)
    } else if matches!(status, ServiceStatus::Error(_)) {
        tint(ACCENT_ROSE, 110)
    } else {
        BORDER_HAIRLINE
    };

    card_frame(border_col).show(ui, |ui| {
        ui.set_width(ui.available_width());

        ui.horizontal(|ui| {
            render_service_tile(ui, ic::CHART_BAR, &status, ACCENT_PINK);
            ui.add_space(4.0);

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new(&svc.name)
                            .size(13.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    pill(ui, None, status.label(), s_color);
                    pill(ui, Some(ic::PLUG), &format!("{}", svc.port), ACCENT_PINK);
                    if let ServiceStatus::Running { pid: Some(pid) } = status {
                        ui.label(
                            RichText::new(format!("PID {}", pid))
                                .size(11.0)
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    }
                });

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (bin_ic, bin_col, bin_label) =
                        binary_status_meta(&svc.binary_source, inspection.binary_ready, "Kibana");
                    ui.label(RichText::new(bin_ic).size(11.5).color(bin_col));
                    ui.label(RichText::new(bin_label).size(11.0).color(TEXT_SECONDARY));

                    if let Some(ver) = &inspection.version_text {
                        ui.label(RichText::new("·").size(11.0).color(TEXT_MUTED));
                        ui.label(RichText::new(ver).size(11.0).monospace().color(TEXT_MUTED));
                    }

                    ui.label(RichText::new("·").size(11.0).color(TEXT_MUTED));
                    let es_online = app.manager.is_es_endpoint_running(&svc.elasticsearch_url);
                    let (link_col, link_text) = if es_online {
                        (
                            ACCENT_EMERALD,
                            format!("ES Connected ({})", svc.elasticsearch_url),
                        )
                    } else {
                        (
                            TEXT_MUTED,
                            format!("ES Target: {} (auto-start)", svc.elasticsearch_url),
                        )
                    };
                    ui.label(RichText::new(link_text).size(11.0).monospace().color(link_col));
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;

                if icon_button(ui, ic::GEAR_SIX, "Configure Kibana", TEXT_SECONDARY, true).clicked()
                {
                    app.select_service(&svc.id);
                    app.active_tab = ActiveTab::Settings;
                }
                if icon_button(ui, ic::SCROLL, "View live logs", TEXT_SECONDARY, true).clicked() {
                    app.log_service_filter = svc.id.clone();
                    app.active_tab = ActiveTab::Logs;
                }
                if icon_button(
                    ui,
                    ic::FOLDER_OPEN,
                    &format!("Open data folder ({})", svc.data_dir),
                    TEXT_SECONDARY,
                    true,
                )
                .clicked()
                {
                    let _ = std::fs::create_dir_all(&svc.data_dir);
                    let _ = open::that(&svc.data_dir);
                }
                if icon_button(
                    ui,
                    ic::GLOBE,
                    &format!("Buka Kibana Dashboard ({})", svc.web_url()),
                    ACCENT_PINK,
                    status.is_running(),
                )
                .clicked()
                {
                    let _ = open::that(svc.web_url());
                }

                let kb_id = svc.id.clone();
                let mut start_kb_clicked = false;
                render_primary_service_controls(
                    app,
                    ui,
                    ServiceKind::Kibana,
                    &svc.id,
                    &svc.binary_source,
                    inspection.binary_ready,
                    false,
                    &status,
                    dl_busy,
                    || {
                        start_kb_clicked = true;
                        Ok(())
                    },
                    || rt.stop(),
                    || rt.restart(),
                );
                if start_kb_clicked {
                    if let Err(e) = app.manager.start_kibana_with_es(&kb_id) {
                        app.notify(format!("{:#}", e), true);
                    }
                }
            });
        });

        ui.add_space(7.0);

        let url = svc.web_url();
        egui::Frame::new()
            .fill(BG_INSET)
            .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(ic::GLOBE).size(12.5).color(TEXT_MUTED));
                    ui.add(
                        egui::Label::new(
                            RichText::new(&url)
                                .monospace()
                                .size(11.5)
                                .color(TEXT_SECONDARY),
                        )
                        .selectable(true),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if icon_button(ui, ic::COPY, "Copy Kibana URL", TEXT_SECONDARY, true)
                            .clicked()
                        {
                            ui.ctx().copy_text(url.clone());
                            app.notify("Kibana URL disalin ke clipboard.", false);
                        }
                    });
                });
            });

        render_error_box(ui, &status);
    });
}

#[allow(clippy::too_many_arguments)]
fn render_primary_service_controls<FS, FT, FR>(
    app: &mut DevtoolsApp,
    ui: &mut egui::Ui,
    kind: ServiceKind,
    service_id: &str,
    binary_source: &BinarySource,
    binary_ready: bool,
    needs_init_label: bool,
    status: &ServiceStatus,
    dl_busy: bool,
    on_start: FS,
    on_stop: FT,
    on_restart: FR,
) where
    FS: FnOnce() -> anyhow::Result<()>,
    FT: FnOnce() -> anyhow::Result<()>,
    FR: FnOnce() -> anyhow::Result<()>,
{
    if binary_ready {
        if status.is_running() {
            if icon_button(ui, ic::ARROWS_CLOCKWISE, "Restart service", ACCENT_AMBER, true)
                .clicked()
            {
                if let Err(e) = on_restart() {
                    app.notify(format!("{:#}", e), true);
                }
            }
            if primary_button(ui, ic::STOP, "Stop", ACCENT_ROSE, true).clicked() {
                if let Err(e) = on_stop() {
                    app.notify(format!("{:#}", e), true);
                }
            }
        } else {
            let label = if status.is_busy() {
                status.label()
            } else if needs_init_label {
                "Init & Start"
            } else {
                "Start"
            };
            if primary_button(ui, ic::PLAY, label, ACCENT_EMERALD, !status.is_busy()).clicked() {
                if let Err(e) = on_start() {
                    app.notify(format!("{:#}", e), true);
                }
            }
        }
    } else {
        match binary_source {
            BinarySource::Managed { version } => {
                if primary_button(
                    ui,
                    ic::DOWNLOAD_SIMPLE,
                    &format!("Download {}", version),
                    ACCENT_PRIMARY,
                    !dl_busy,
                )
                .clicked()
                {
                    app.trigger_download(kind, version);
                }
            }
            BinarySource::CustomPath { .. } => {
                if ghost_button(ui, ic::FOLDER_SIMPLE_USER, "Set Path", ACCENT_AMBER, true)
                    .clicked()
                {
                    app.select_service(service_id);
                    app.active_tab = ActiveTab::Settings;
                }
            }
        }
    }
}

fn binary_status_meta(
    source: &BinarySource,
    binary_ready: bool,
    short_name: &str,
) -> (&'static str, Color32, String) {
    match source {
        BinarySource::Managed { version } => {
            if binary_ready {
                (
                    ic::CHECK_CIRCLE,
                    ACCENT_EMERALD,
                    format!("Managed {} {}", short_name, version),
                )
            } else {
                (
                    ic::CLOUD_ARROW_DOWN,
                    ACCENT_AMBER,
                    format!("{} {} belum diunduh", short_name, version),
                )
            }
        }
        BinarySource::CustomPath { .. } => {
            if binary_ready {
                (ic::CHECK_CIRCLE, ACCENT_EMERALD, "Custom Binary".to_string())
            } else {
                (
                    ic::WARNING_CIRCLE,
                    ACCENT_AMBER,
                    "Custom path belum valid".to_string(),
                )
            }
        }
    }
}

fn render_error_box(ui: &mut egui::Ui, status: &ServiceStatus) {
    if let ServiceStatus::Error(err_msg) = status {
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(tint(ACCENT_ROSE, 22))
            .stroke(Stroke::new(1.0_f32, tint(ACCENT_ROSE, 80)))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(ic::WARNING_CIRCLE).size(13.0).color(ACCENT_ROSE));
                    ui.label(RichText::new(err_msg).size(11.5).color(ACCENT_ROSE));
                });
            });
    }
}

fn render_recent_activity(app: &mut DevtoolsApp, ui: &mut egui::Ui) {
    card_frame(BORDER_HAIRLINE).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(
                RichText::new(ic::TERMINAL_WINDOW)
                    .size(14.0)
                    .color(ACCENT_PRIMARY),
            );
            ui.label(
                RichText::new("Recent Activity")
                    .size(12.5)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ghost_button(ui, ic::ARROW_RIGHT, "Live Logs", TEXT_SECONDARY, true).clicked() {
                    app.active_tab = ActiveTab::Logs;
                }
            });
        });

        ui.add_space(6.0);

        let entries = app.logs.snapshot();
        let tail = entries.iter().rev().take(6).collect::<Vec<_>>();
        egui::Frame::new()
            .fill(BG_INSET)
            .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if tail.is_empty() {
                    ui.label(
                        RichText::new("Belum ada aktivitas log.")
                            .monospace()
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                } else {
                    for entry in tail.into_iter().rev() {
                        let lvl_color = match entry.level {
                            LogLevel::Error => ACCENT_ROSE,
                            LogLevel::Warn => ACCENT_AMBER,
                            LogLevel::Success => ACCENT_EMERALD,
                            LogLevel::Info => ACCENT_PRIMARY,
                            LogLevel::Debug => TEXT_MUTED,
                        };
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                RichText::new(&entry.timestamp)
                                    .monospace()
                                    .size(10.5)
                                    .color(TEXT_MUTED),
                            );
                            ui.label(
                                RichText::new(format!("{:<4}", entry.level.badge()))
                                    .monospace()
                                    .size(10.5)
                                    .strong()
                                    .color(lvl_color),
                            );
                            ui.label(
                                RichText::new(format!("[{}]", entry.service_name))
                                    .monospace()
                                    .size(10.5)
                                    .color(TEXT_MUTED),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&entry.message)
                                        .monospace()
                                        .size(11.0)
                                        .color(Color32::from_rgb(203, 213, 225)),
                                )
                                .truncate(),
                            );
                        });
                    }
                }
            });
    });
}
