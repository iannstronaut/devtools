use crate::config::{
    BinarySource, ELASTICSEARCH_RELEASES, ElasticsearchServiceConfig, KIBANA_RELEASES,
    KibanaServiceConfig, POSTGRES_RELEASES, PostgresServiceConfig, ServiceKind, ServiceRelease,
    normalize_path_string,
};
use crate::service::DevService;
use crate::service::elasticsearch::{
    detect_system_elasticsearch_installations, resolve_elasticsearch_home,
};
use crate::service::kibana::{detect_system_kibana_installations, resolve_kibana_home};
use crate::service::postgres::{
    detect_system_postgres_installations, is_data_dir_initialized, resolve_postgres_bin_dir,
};
use crate::ui::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_PINK, ACCENT_PRIMARY, ACCENT_ROSE, ACCENT_TEAL,
    BG_SURFACE, BG_SURFACE_ELEVATED, BORDER_HAIRLINE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
    card_frame, ghost_button, icon_button, primary_button, section_header, status_color,
    status_dot, tint,
};
use crate::ui::{DevtoolsApp, ServiceEditDraft};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use egui_phosphor::regular as ic;
use std::path::{Path, PathBuf};

pub fn render(app: &mut DevtoolsApp, ui: &mut egui::Ui) {
    if app.edit_draft.is_none() {
        let fallback_id = app
            .config
            .postgres_services
            .first()
            .map(|s| s.id.clone())
            .or_else(|| {
                app.config
                    .elasticsearch_services
                    .first()
                    .map(|s| s.id.clone())
            })
            .or_else(|| app.config.kibana_services.first().map(|s| s.id.clone()));
        if let Some(id) = fallback_id {
            app.select_service(&id);
        } else {
            ui.label("Tidak ada service untuk dikonfigurasi.");
            return;
        }
    }

    // Prominent Service Switcher Strip directly inside Settings (PostgreSQL · Elasticsearch · Kibana)
    render_settings_service_switcher(app, ui);
    ui.add_space(8.0);

    let Some(draft_enum) = app.edit_draft.clone() else {
        return;
    };

    match draft_enum {
        ServiceEditDraft::Postgres(draft) => render_postgres_settings(app, ui, draft),
        ServiceEditDraft::Elasticsearch(draft) => render_elasticsearch_settings(app, ui, draft),
        ServiceEditDraft::Kibana(draft) => render_kibana_settings(app, ui, draft),
    }
}

fn render_settings_service_switcher(app: &mut DevtoolsApp, ui: &mut egui::Ui) {
    let mut items: Vec<(String, String, u16, ServiceKind)> = Vec::new();
    for s in &app.config.postgres_services {
        items.push((s.id.clone(), s.name.clone(), s.port, ServiceKind::Postgres));
    }
    for s in &app.config.elasticsearch_services {
        items.push((
            s.id.clone(),
            s.name.clone(),
            s.http_port,
            ServiceKind::Elasticsearch,
        ));
    }
    for s in &app.config.kibana_services {
        items.push((s.id.clone(), s.name.clone(), s.port, ServiceKind::Kibana));
    }

    let mut switch_to: Option<String> = None;

    egui::Frame::new()
        .fill(BG_SURFACE)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                for (id, name, port, kind) in &items {
                    let selected = app.selected_service_id == *id;
                    let status = app.manager.status_of(id);
                    let (icon, accent) = match kind {
                        ServiceKind::Postgres => (ic::DATABASE, ACCENT_PRIMARY),
                        ServiceKind::Elasticsearch => (ic::MAGNIFYING_GLASS, ACCENT_TEAL),
                        ServiceKind::Kibana => (ic::CHART_BAR, ACCENT_PINK),
                    };

                    let fill = if selected {
                        tint(accent, 30)
                    } else {
                        BG_SURFACE_ELEVATED
                    };
                    let stroke = if selected {
                        Stroke::new(1.0_f32, accent)
                    } else {
                        Stroke::new(1.0_f32, BORDER_HAIRLINE)
                    };

                    let resp = egui::Frame::new()
                        .fill(fill)
                        .stroke(stroke)
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(9, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                status_dot(ui, status_color(&status), status.is_running());
                                ui.label(RichText::new(icon).size(13.0).color(accent));
                                ui.label(
                                    RichText::new(name).size(12.0).strong().color(if selected {
                                        Color32::WHITE
                                    } else {
                                        TEXT_SECONDARY
                                    }),
                                );
                                ui.label(
                                    RichText::new(format!(":{}", port))
                                        .size(11.0)
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );
                            });
                        })
                        .response
                        .interact(egui::Sense::click());

                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() && !selected {
                        switch_to = Some(id.clone());
                    }
                }
            });
        });

    if let Some(id) = switch_to {
        app.select_service(&id);
    }
}

// ============================================================================
// POSTGRESQL SETTINGS
// ============================================================================

fn render_postgres_settings(
    app: &mut DevtoolsApp,
    ui: &mut egui::Ui,
    mut draft: PostgresServiceConfig,
) {
    let rt = app.manager.get_postgres(&draft.id);
    let is_running = rt.as_ref().map(|r| r.status().is_running()).unwrap_or(false);
    let is_busy = rt.as_ref().map(|r| r.status().is_busy()).unwrap_or(false);
    let runtime_root = app.config.root_path();
    let resolved_bin = resolve_postgres_bin_dir(&draft.binary_source, &runtime_root);
    let data_initialized = is_data_dir_initialized(Path::new(&draft.data_dir));
    let dl_busy = app.downloader.state().is_busy();

    let saved_cfg = app
        .config
        .postgres_services
        .iter()
        .find(|s| s.id == draft.id)
        .cloned();
    let has_unsaved = saved_cfg.as_ref().map(|s| s != &draft).unwrap_or(false);

    let mut trigger_save = false;
    let mut trigger_download: Option<String> = None;
    let mut trigger_init = false;
    let mut trigger_reset = false;
    let mut trigger_apply_pw = false;
    let mut trigger_delete = false;

    render_settings_header(
        ui,
        &draft.name,
        ACCENT_PRIMARY,
        has_unsaved,
        is_busy,
        &mut trigger_save,
    );
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt("settings_pg_scroll")
        .show(ui, |ui| {
            // SECTION 1: Connection & Credentials
            card_frame(BORDER_HAIRLINE).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_header(ui, ic::PLUG, "Connection & Credentials");
                ui.add_space(8.0);

                egui::Grid::new("pg_conn_compact_grid")
                    .num_columns(4)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        field_label(ui, "Display Name");
                        ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(200.0));

                        field_label(ui, "Host");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.host)
                                .hint_text("127.0.0.1")
                                .desired_width(165.0),
                        );
                        ui.end_row();

                        field_label(ui, "Port");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::DragValue::new(&mut draft.port)
                                    .range(1024..=65535)
                                    .speed(1),
                            );
                            if is_running {
                                ui.label(RichText::new(ic::INFO).size(13.0).color(ACCENT_AMBER))
                                    .on_hover_text("Otomatis restart saat Save & Apply jika port berubah");
                            }
                        });

                        field_label(ui, "Default DB");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.database)
                                .hint_text("postgres")
                                .desired_width(165.0),
                        );
                        ui.end_row();

                        field_label(ui, "Superuser");
                        ui.horizontal(|ui| {
                            ui.add_enabled(
                                !data_initialized,
                                egui::TextEdit::singleline(&mut draft.username)
                                    .desired_width(175.0),
                            );
                            if data_initialized {
                                ui.label(
                                    RichText::new(ic::LOCK_SIMPLE).size(12.5).color(TEXT_MUTED),
                                )
                                .on_hover_text(
                                    "Username terkunci setelah initdb; reset cluster untuk mengubah.",
                                );
                            }
                        });

                        field_label(ui, "Password");
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.password)
                                    .password(!app.show_password_in_settings)
                                    .desired_width(135.0),
                            );
                            let eye_ic = if app.show_password_in_settings {
                                ic::EYE_SLASH
                            } else {
                                ic::EYE
                            };
                            if icon_button(
                                ui,
                                eye_ic,
                                "Tampilkan / sembunyikan password",
                                TEXT_SECONDARY,
                                true,
                            )
                            .clicked()
                            {
                                app.show_password_in_settings = !app.show_password_in_settings;
                            }
                            if is_running && draft.password != app.saved_password_before_edit {
                                if icon_button(
                                    ui,
                                    ic::KEY,
                                    "Apply password baru langsung via SQL (ALTER USER)",
                                    ACCENT_EMERALD,
                                    true,
                                )
                                .clicked()
                                {
                                    trigger_apply_pw = true;
                                }
                            }
                        });
                        ui.end_row();

                        field_label(ui, "Extra Args");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.extra_args)
                                .hint_text("-c max_connections=200")
                                .desired_width(200.0),
                        );

                        field_label(ui, "Startup");
                        ui.checkbox(
                            &mut draft.auto_start,
                            RichText::new("Auto-start on launch")
                                .size(12.0)
                                .color(TEXT_SECONDARY),
                        );
                        ui.end_row();
                    });
            });

            ui.add_space(8.0);

            // SECTION 2: Binary Source
            render_binary_source_card(
                ui,
                ServiceKind::Postgres,
                POSTGRES_RELEASES,
                &mut draft.binary_source,
                &resolved_bin,
                &app.config.root_path(),
                &mut app.detected_system_pg,
                detect_system_postgres_installations,
                dl_busy,
                "C:/Program Files/PostgreSQL/17/bin",
                "postgres.exe / initdb.exe / pg_ctl.exe",
                &mut trigger_download,
            );

            ui.add_space(8.0);

            // SECTION 3: Data Directory & Cluster
            card_frame(BORDER_HAIRLINE).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_header(ui, ic::DATABASE, "Data Directory & Cluster");
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    field_label(ui, "PGDATA");
                    ui.add_enabled(
                        !is_running,
                        egui::TextEdit::singleline(&mut draft.data_dir).desired_width(350.0),
                    );
                    if icon_button(
                        ui,
                        ic::FOLDER_OPEN,
                        "Pilih folder Data Directory",
                        TEXT_SECONDARY,
                        !is_running,
                    )
                    .clicked()
                    {
                        if let Some(folder) = rfd::FileDialog::new()
                            .set_title("Pilih folder Data Directory (PGDATA)")
                            .pick_folder()
                        {
                            draft.data_dir = normalize_path_string(&folder);
                        }
                    }
                    if icon_button(
                        ui,
                        ic::ARROW_SQUARE_OUT,
                        "Buka folder di Explorer",
                        TEXT_SECONDARY,
                        true,
                    )
                    .clicked()
                    {
                        let _ = std::fs::create_dir_all(&draft.data_dir);
                        let _ = open::that(&draft.data_dir);
                    }
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if data_initialized {
                        ui.label(
                            RichText::new(ic::CHECK_CIRCLE)
                                .size(13.0)
                                .color(ACCENT_EMERALD),
                        );
                        ui.label(
                            RichText::new("Cluster sudah diinisialisasi")
                                .size(11.5)
                                .color(ACCENT_EMERALD),
                        );
                    } else {
                        ui.label(
                            RichText::new(ic::WARNING_CIRCLE)
                                .size(13.0)
                                .color(ACCENT_AMBER),
                        );
                        ui.label(
                            RichText::new("Cluster belum diinisialisasi")
                                .size(11.5)
                                .color(ACCENT_AMBER),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !data_initialized {
                            if ghost_button(
                                ui,
                                ic::WRENCH,
                                "Initialize Cluster",
                                ACCENT_PRIMARY,
                                resolved_bin.is_some() && !is_running && !is_busy,
                            )
                            .clicked()
                            {
                                trigger_init = true;
                            }
                        } else if !app.confirm_reset_cluster {
                            if ghost_button(
                                ui,
                                ic::TRASH,
                                "Reset Cluster",
                                ACCENT_ROSE,
                                !is_running && !is_busy,
                            )
                            .clicked()
                            {
                                app.confirm_reset_cluster = true;
                            }
                        } else {
                            if ghost_button(ui, ic::X, "Batal", TEXT_SECONDARY, true).clicked() {
                                app.confirm_reset_cluster = false;
                            }
                            if primary_button(
                                ui,
                                ic::TRASH,
                                "Hapus & Re-init",
                                ACCENT_ROSE,
                                true,
                            )
                            .clicked()
                            {
                                app.confirm_reset_cluster = false;
                                trigger_reset = true;
                            }
                            ui.label(
                                RichText::new("Hapus semua database?")
                                    .size(11.5)
                                    .color(ACCENT_ROSE),
                            );
                        }
                    });
                });
            });

            if app.config.postgres_services.len() > 1 {
                ui.add_space(8.0);
                render_delete_instance_row(
                    ui,
                    &mut app.confirm_delete_service,
                    is_running,
                    is_busy,
                    &mut trigger_delete,
                );
            }
        });

    app.edit_draft = Some(ServiceEditDraft::Postgres(draft.clone()));

    if trigger_save {
        save_postgres_draft(app, &draft);
    }
    if let Some(ver) = trigger_download {
        save_postgres_draft(app, &draft);
        app.trigger_download(ServiceKind::Postgres, &ver);
    }
    if trigger_init {
        save_postgres_draft(app, &draft);
        if let Some(rt) = app.manager.get_postgres(&draft.id) {
            if let Err(e) = rt.initialize_cluster() {
                app.notify(format!("{:#}", e), true);
            }
        }
    }
    if trigger_reset {
        save_postgres_draft(app, &draft);
        if let Some(rt) = app.manager.get_postgres(&draft.id) {
            if let Err(e) = rt.reset_cluster() {
                app.notify(format!("{:#}", e), true);
            }
        }
    }
    if trigger_apply_pw {
        let old_pw = app.saved_password_before_edit.clone();
        let new_pw = draft.password.clone();
        if let Some(rt) = app.manager.get_postgres(&draft.id) {
            match rt.apply_password_change(old_pw, new_pw) {
                Ok(()) => save_postgres_draft(app, &draft),
                Err(e) => app.notify(format!("{:#}", e), true),
            }
        }
    }
    if trigger_delete {
        app.config.postgres_services.retain(|s| s.id != draft.id);
        let _ = app.config.save();
        app.manager.sync_with_config(&app.config);
        select_first_available_service(app);
        app.notify("Instance PostgreSQL berhasil dihapus.", false);
    }
}

// ============================================================================
// ELASTICSEARCH SETTINGS
// ============================================================================

fn render_elasticsearch_settings(
    app: &mut DevtoolsApp,
    ui: &mut egui::Ui,
    mut draft: ElasticsearchServiceConfig,
) {
    let rt = app.manager.get_elasticsearch(&draft.id);
    let is_running = rt.as_ref().map(|r| r.status().is_running()).unwrap_or(false);
    let is_busy = rt.as_ref().map(|r| r.status().is_busy()).unwrap_or(false);
    let runtime_root = app.config.root_path();
    let resolved_home = resolve_elasticsearch_home(&draft.binary_source, &runtime_root);
    let dl_busy = app.downloader.state().is_busy();

    let saved_cfg = app
        .config
        .elasticsearch_services
        .iter()
        .find(|s| s.id == draft.id)
        .cloned();
    let has_unsaved = saved_cfg.as_ref().map(|s| s != &draft).unwrap_or(false);

    let mut trigger_save = false;
    let mut trigger_download: Option<String> = None;
    let mut trigger_delete = false;

    render_settings_header(
        ui,
        &draft.name,
        ACCENT_TEAL,
        has_unsaved,
        is_busy,
        &mut trigger_save,
    );
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt("settings_es_scroll")
        .show(ui, |ui| {
            // SECTION 1: Cluster & Network
            card_frame(BORDER_HAIRLINE).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_header(ui, ic::MAGNIFYING_GLASS, "Cluster, Network & JVM");
                ui.add_space(8.0);

                egui::Grid::new("es_conn_grid")
                    .num_columns(4)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        field_label(ui, "Display Name");
                        ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(200.0));

                        field_label(ui, "Network Host");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.host)
                                .hint_text("127.0.0.1")
                                .desired_width(165.0),
                        );
                        ui.end_row();

                        field_label(ui, "HTTP Port");
                        ui.add(
                            egui::DragValue::new(&mut draft.http_port)
                                .range(1024..=65535)
                                .speed(1),
                        );

                        field_label(ui, "Transport Port");
                        ui.add(
                            egui::DragValue::new(&mut draft.transport_port)
                                .range(1024..=65535)
                                .speed(1),
                        );
                        ui.end_row();

                        field_label(ui, "Cluster Name");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.cluster_name)
                                .desired_width(200.0),
                        );

                        field_label(ui, "Node Name");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.node_name).desired_width(165.0),
                        );
                        ui.end_row();

                        field_label(ui, "JVM Heap (MB)");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::DragValue::new(&mut draft.heap_mb)
                                    .range(256..=16384)
                                    .speed(64)
                                    .suffix(" MB"),
                            );
                            for preset in [512u32, 1024, 2048] {
                                if ui.small_button(format!("{}M", preset)).clicked() {
                                    draft.heap_mb = preset;
                                }
                            }
                        });

                        field_label(ui, "Startup");
                        ui.checkbox(
                            &mut draft.auto_start,
                            RichText::new("Auto-start on launch")
                                .size(12.0)
                                .color(TEXT_SECONDARY),
                        );
                        ui.end_row();
                    });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.checkbox(
                        &mut draft.security_enabled,
                        RichText::new("Enable X-Pack Security & HTTPS (xpack.security.enabled)")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.label(
                        RichText::new("(OFF direkomendasikan untuk local dev tanpa sertifikat)")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                });

                ui.add_space(6.0);
                field_label(ui, "Extra elasticsearch.yml (opsional)");
                ui.add(
                    egui::TextEdit::multiline(&mut draft.extra_yaml)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text("Contoh:\nhttp.cors.enabled: true\nhttp.cors.allow-origin: \"*\""),
                );
            });

            ui.add_space(8.0);

            // SECTION 2: Binary Source
            render_binary_source_card(
                ui,
                ServiceKind::Elasticsearch,
                ELASTICSEARCH_RELEASES,
                &mut draft.binary_source,
                &resolved_home,
                &app.config.root_path(),
                &mut app.detected_system_es,
                detect_system_elasticsearch_installations,
                dl_busy,
                "C:/elasticsearch-8.18.2",
                "bin/elasticsearch.bat",
                &mut trigger_download,
            );

            ui.add_space(8.0);

            // SECTION 3: Data Directory
            card_frame(BORDER_HAIRLINE).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_header(ui, ic::HARD_DRIVES, "Data & Config Directory");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    field_label(ui, "Data Dir");
                    ui.add_enabled(
                        !is_running,
                        egui::TextEdit::singleline(&mut draft.data_dir).desired_width(360.0),
                    );
                    if icon_button(
                        ui,
                        ic::FOLDER_OPEN,
                        "Pilih folder data Elasticsearch",
                        TEXT_SECONDARY,
                        !is_running,
                    )
                    .clicked()
                    {
                        if let Some(folder) = rfd::FileDialog::new()
                            .set_title("Pilih folder data Elasticsearch")
                            .pick_folder()
                        {
                            draft.data_dir = normalize_path_string(&folder);
                        }
                    }
                    if icon_button(
                        ui,
                        ic::ARROW_SQUARE_OUT,
                        "Buka folder di Explorer",
                        TEXT_SECONDARY,
                        true,
                    )
                    .clicked()
                    {
                        let _ = std::fs::create_dir_all(&draft.data_dir);
                        let _ = open::that(&draft.data_dir);
                    }
                });
            });

            if app.config.elasticsearch_services.len() > 1 {
                ui.add_space(8.0);
                render_delete_instance_row(
                    ui,
                    &mut app.confirm_delete_service,
                    is_running,
                    is_busy,
                    &mut trigger_delete,
                );
            }
        });

    app.edit_draft = Some(ServiceEditDraft::Elasticsearch(draft.clone()));

    if trigger_save {
        save_elasticsearch_draft(app, &draft);
    }
    if let Some(ver) = trigger_download {
        save_elasticsearch_draft(app, &draft);
        app.trigger_download(ServiceKind::Elasticsearch, &ver);
    }
    if trigger_delete {
        app.config
            .elasticsearch_services
            .retain(|s| s.id != draft.id);
        let _ = app.config.save();
        app.manager.sync_with_config(&app.config);
        select_first_available_service(app);
        app.notify("Instance Elasticsearch berhasil dihapus.", false);
    }
}

// ============================================================================
// KIBANA SETTINGS
// ============================================================================

fn render_kibana_settings(
    app: &mut DevtoolsApp,
    ui: &mut egui::Ui,
    mut draft: KibanaServiceConfig,
) {
    let rt = app.manager.get_kibana(&draft.id);
    let is_running = rt.as_ref().map(|r| r.status().is_running()).unwrap_or(false);
    let is_busy = rt.as_ref().map(|r| r.status().is_busy()).unwrap_or(false);
    let runtime_root = app.config.root_path();
    let resolved_home = resolve_kibana_home(&draft.binary_source, &runtime_root);
    let dl_busy = app.downloader.state().is_busy();

    let saved_cfg = app
        .config
        .kibana_services
        .iter()
        .find(|s| s.id == draft.id)
        .cloned();
    let has_unsaved = saved_cfg.as_ref().map(|s| s != &draft).unwrap_or(false);

    let es_presets: Vec<(String, String)> = app
        .config
        .elasticsearch_services
        .iter()
        .map(|e| (e.name.clone(), e.endpoint_url()))
        .collect();

    let mut trigger_save = false;
    let mut trigger_download: Option<String> = None;
    let mut trigger_delete = false;

    render_settings_header(
        ui,
        &draft.name,
        ACCENT_PINK,
        has_unsaved,
        is_busy,
        &mut trigger_save,
    );
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt("settings_kb_scroll")
        .show(ui, |ui| {
            // SECTION 1: Server & Elasticsearch Connection
            card_frame(BORDER_HAIRLINE).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_header(ui, ic::CHART_BAR, "Kibana Server & Elasticsearch Target");
                ui.add_space(8.0);

                egui::Grid::new("kb_conn_grid")
                    .num_columns(4)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        field_label(ui, "Display Name");
                        ui.add(egui::TextEdit::singleline(&mut draft.name).desired_width(200.0));

                        field_label(ui, "Server Host");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.host)
                                .hint_text("127.0.0.1")
                                .desired_width(165.0),
                        );
                        ui.end_row();

                        field_label(ui, "Server Port");
                        ui.add(
                            egui::DragValue::new(&mut draft.port)
                                .range(1024..=65535)
                                .speed(1),
                        );

                        field_label(ui, "Startup");
                        ui.checkbox(
                            &mut draft.auto_start,
                            RichText::new("Auto-start on launch")
                                .size(12.0)
                                .color(TEXT_SECONDARY),
                        );
                        ui.end_row();

                        field_label(ui, "ES Username");
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.username)
                                .hint_text("(kosongkan jika dev mode)")
                                .desired_width(200.0),
                        );

                        field_label(ui, "ES Password");
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.password)
                                    .password(!app.show_password_in_settings)
                                    .hint_text("(opsional)")
                                    .desired_width(135.0),
                            );
                            let eye_ic = if app.show_password_in_settings {
                                ic::EYE_SLASH
                            } else {
                                ic::EYE
                            };
                            if icon_button(
                                ui,
                                eye_ic,
                                "Tampilkan / sembunyikan password",
                                TEXT_SECONDARY,
                                true,
                            )
                            .clicked()
                            {
                                app.show_password_in_settings = !app.show_password_in_settings;
                            }
                        });
                        ui.end_row();
                    });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    field_label(ui, "Elasticsearch URL");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.elasticsearch_url)
                            .hint_text("http://127.0.0.1:9200")
                            .desired_width(260.0),
                    );
                    for (es_name, es_url) in &es_presets {
                        if ui
                            .small_button(
                                RichText::new(format!("{} {}", ic::LINK_SIMPLE, es_name))
                                    .size(11.0)
                                    .color(ACCENT_TEAL),
                            )
                            .on_hover_text(es_url)
                            .clicked()
                        {
                            draft.elasticsearch_url = es_url.clone();
                        }
                    }
                });

                ui.add_space(6.0);
                field_label(ui, "Extra kibana.yml (opsional)");
                ui.add(
                    egui::TextEdit::multiline(&mut draft.extra_yaml)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text("Contoh:\nlogging.root.level: info"),
                );
            });

            ui.add_space(8.0);

            // SECTION 2: Binary Source
            render_binary_source_card(
                ui,
                ServiceKind::Kibana,
                KIBANA_RELEASES,
                &mut draft.binary_source,
                &resolved_home,
                &app.config.root_path(),
                &mut app.detected_system_kb,
                detect_system_kibana_installations,
                dl_busy,
                "C:/kibana-8.18.2",
                "bin/kibana.bat",
                &mut trigger_download,
            );

            ui.add_space(8.0);

            // SECTION 3: Data Directory
            card_frame(BORDER_HAIRLINE).show(ui, |ui| {
                ui.set_width(ui.available_width());
                section_header(ui, ic::HARD_DRIVES, "Data & Config Directory");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    field_label(ui, "Data Dir");
                    ui.add_enabled(
                        !is_running,
                        egui::TextEdit::singleline(&mut draft.data_dir).desired_width(360.0),
                    );
                    if icon_button(
                        ui,
                        ic::FOLDER_OPEN,
                        "Pilih folder data Kibana",
                        TEXT_SECONDARY,
                        !is_running,
                    )
                    .clicked()
                    {
                        if let Some(folder) = rfd::FileDialog::new()
                            .set_title("Pilih folder data Kibana")
                            .pick_folder()
                        {
                            draft.data_dir = normalize_path_string(&folder);
                        }
                    }
                    if icon_button(
                        ui,
                        ic::ARROW_SQUARE_OUT,
                        "Buka folder di Explorer",
                        TEXT_SECONDARY,
                        true,
                    )
                    .clicked()
                    {
                        let _ = std::fs::create_dir_all(&draft.data_dir);
                        let _ = open::that(&draft.data_dir);
                    }
                });
            });

            if app.config.kibana_services.len() > 1 {
                ui.add_space(8.0);
                render_delete_instance_row(
                    ui,
                    &mut app.confirm_delete_service,
                    is_running,
                    is_busy,
                    &mut trigger_delete,
                );
            }
        });

    app.edit_draft = Some(ServiceEditDraft::Kibana(draft.clone()));

    if trigger_save {
        save_kibana_draft(app, &draft);
    }
    if let Some(ver) = trigger_download {
        save_kibana_draft(app, &draft);
        app.trigger_download(ServiceKind::Kibana, &ver);
    }
    if trigger_delete {
        app.config.kibana_services.retain(|s| s.id != draft.id);
        let _ = app.config.save();
        app.manager.sync_with_config(&app.config);
        select_first_available_service(app);
        app.notify("Instance Kibana berhasil dihapus.", false);
    }
}

// ============================================================================
// SHARED HELPERS
// ============================================================================

fn render_settings_header(
    ui: &mut egui::Ui,
    name: &str,
    accent: Color32,
    has_unsaved: bool,
    is_busy: bool,
    trigger_save: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(
            RichText::new("Settings")
                .size(16.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.label(RichText::new("/").size(14.0).color(TEXT_MUTED));
        ui.label(RichText::new(name).size(13.5).color(accent));
        if has_unsaved {
            ui.label(
                RichText::new("· Unsaved changes")
                    .size(11.5)
                    .color(ACCENT_AMBER),
            );
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let save_label = if has_unsaved {
                "Save & Apply"
            } else {
                "Save Changes"
            };
            let save_color = if has_unsaved {
                ACCENT_EMERALD
            } else {
                ACCENT_PRIMARY
            };
            if primary_button(ui, ic::FLOPPY_DISK, save_label, save_color, !is_busy).clicked() {
                *trigger_save = true;
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn render_binary_source_card<F>(
    ui: &mut egui::Ui,
    kind: ServiceKind,
    releases: &[ServiceRelease],
    binary_source: &mut BinarySource,
    resolved_path: &Option<PathBuf>,
    runtime_root: &Path,
    detected_list: &mut Vec<PathBuf>,
    detect_fn: F,
    dl_busy: bool,
    path_hint: &str,
    expected_files: &str,
    trigger_download: &mut Option<String>,
) where
    F: FnOnce() -> Vec<PathBuf>,
{
    card_frame(BORDER_HAIRLINE).show(ui, |ui| {
        ui.set_width(ui.available_width());
        section_header(
            ui,
            ic::HARD_DRIVES,
            &format!("{} Binary Source", kind.label()),
        );
        ui.add_space(8.0);

        let is_managed = matches!(binary_source, BinarySource::Managed { .. });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if mode_chip(ui, ic::CLOUD_ARROW_DOWN, "Auto-Download Portable", is_managed).clicked()
                && !is_managed
            {
                *binary_source = BinarySource::Managed {
                    version: releases[0].version.to_string(),
                };
            }
            if mode_chip(ui, ic::FOLDER_SIMPLE_USER, "Custom Local Path", !is_managed).clicked()
                && is_managed
            {
                let initial = detected_list
                    .first()
                    .map(|p| normalize_path_string(p))
                    .unwrap_or_default();
                *binary_source = BinarySource::CustomPath { path: initial };
            }
        });

        ui.add_space(8.0);

        match binary_source {
            BinarySource::Managed { version } => {
                ui.horizontal(|ui| {
                    field_label(ui, "Release");
                    let current_label = releases
                        .iter()
                        .find(|r| r.version == version.as_str())
                        .map(|r| r.label)
                        .unwrap_or(version.as_str());

                    egui::ComboBox::from_id_salt(format!("{}_version_combo", kind.bin_subdir()))
                        .selected_text(current_label)
                        .width(250.0)
                        .show_ui(ui, |ui| {
                            for rel in releases {
                                ui.selectable_value(version, rel.version.to_string(), rel.label);
                            }
                        });

                    if resolved_path.is_some() {
                        ui.label(
                            RichText::new(ic::CHECK_CIRCLE)
                                .size(14.0)
                                .color(ACCENT_EMERALD),
                        );
                        ui.label(
                            RichText::new("Terpasang")
                                .size(12.0)
                                .strong()
                                .color(ACCENT_EMERALD),
                        );
                    } else if primary_button(
                        ui,
                        ic::DOWNLOAD_SIMPLE,
                        "Download & Extract",
                        ACCENT_PRIMARY,
                        !dl_busy,
                    )
                    .clicked()
                    {
                        *trigger_download = Some(version.clone());
                    }
                });

                ui.add_space(4.0);
                let target_path = runtime_root
                    .join("bin")
                    .join(kind.bin_subdir())
                    .join(version.as_str());
                ui.label(
                    RichText::new(format!("Target: {}", normalize_path_string(&target_path)))
                        .size(11.0)
                        .monospace()
                        .color(TEXT_MUTED),
                );
            }
            BinarySource::CustomPath { path } => {
                ui.horizontal(|ui| {
                    field_label(ui, "Binary Dir");
                    ui.add(
                        egui::TextEdit::singleline(path)
                            .hint_text(path_hint)
                            .desired_width(330.0),
                    );
                    if icon_button(
                        ui,
                        ic::FOLDER_OPEN,
                        &format!("Pilih folder {}", kind.label()),
                        TEXT_SECONDARY,
                        true,
                    )
                    .clicked()
                    {
                        if let Some(folder) = rfd::FileDialog::new()
                            .set_title(format!("Pilih folder {}", kind.label()))
                            .pick_folder()
                        {
                            *path = normalize_path_string(&folder);
                        }
                    }
                    if ghost_button(
                        ui,
                        ic::MAGNIFYING_GLASS,
                        "Auto-Detect",
                        ACCENT_PRIMARY,
                        true,
                    )
                    .clicked()
                    {
                        *detected_list = detect_fn();
                        if let Some(first) = detected_list.first() {
                            *path = normalize_path_string(first);
                        }
                    }
                });

                if !detected_list.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Terdeteksi:").size(11.0).color(TEXT_MUTED));
                        for p in detected_list.iter() {
                            let p_str = normalize_path_string(p);
                            if ui
                                .small_button(RichText::new(&p_str).size(11.0).monospace())
                                .clicked()
                            {
                                *path = p_str;
                            }
                        }
                    });
                }

                ui.add_space(4.0);
                if let Some(bdir) = resolved_path {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(ic::CHECK_CIRCLE)
                                .size(13.0)
                                .color(ACCENT_EMERALD),
                        );
                        ui.label(
                            RichText::new(format!("Valid: {}", normalize_path_string(bdir)))
                                .size(11.0)
                                .monospace()
                                .color(ACCENT_EMERALD),
                        );
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(ic::WARNING_CIRCLE)
                                .size(13.0)
                                .color(ACCENT_AMBER),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} belum ditemukan di path tersebut.",
                                expected_files
                            ))
                            .size(11.0)
                            .color(ACCENT_AMBER),
                        );
                    });
                }
            }
        }
    });
}

fn render_delete_instance_row(
    ui: &mut egui::Ui,
    confirm_delete: &mut bool,
    is_running: bool,
    is_busy: bool,
    trigger_delete: &mut bool,
) {
    ui.horizontal(|ui| {
        if !*confirm_delete {
            if ghost_button(
                ui,
                ic::TRASH_SIMPLE,
                "Delete Instance",
                ACCENT_ROSE,
                !is_running && !is_busy,
            )
            .clicked()
            {
                *confirm_delete = true;
            }
        } else {
            ui.label(
                RichText::new("Hapus instance dari daftar? (Data di disk tetap aman)")
                    .size(11.5)
                    .color(ACCENT_ROSE),
            );
            if primary_button(ui, ic::TRASH_SIMPLE, "Confirm Delete", ACCENT_ROSE, true).clicked() {
                *confirm_delete = false;
                *trigger_delete = true;
            }
            if ghost_button(ui, ic::X, "Batal", TEXT_SECONDARY, true).clicked() {
                *confirm_delete = false;
            }
        }
    });
}

fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(TEXT_MUTED));
}

fn mode_chip(ui: &mut egui::Ui, icon: &str, label: &str, active: bool) -> egui::Response {
    let fill = if active {
        tint(ACCENT_PRIMARY, 28)
    } else {
        BG_SURFACE_ELEVATED
    };
    let stroke = if active {
        Stroke::new(1.0_f32, ACCENT_PRIMARY)
    } else {
        Stroke::new(1.0_f32, BORDER_HAIRLINE)
    };
    let text_col = if active {
        Color32::WHITE
    } else {
        TEXT_SECONDARY
    };
    let ic_col = if active { ACCENT_PRIMARY } else { TEXT_MUTED };

    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(icon).size(13.5).color(ic_col));
                ui.label(RichText::new(label).size(12.0).strong().color(text_col));
            });
        })
        .response
        .interact(egui::Sense::click());

    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn select_first_available_service(app: &mut DevtoolsApp) {
    let next_id = app
        .config
        .postgres_services
        .first()
        .map(|s| s.id.clone())
        .or_else(|| {
            app.config
                .elasticsearch_services
                .first()
                .map(|s| s.id.clone())
        })
        .or_else(|| app.config.kibana_services.first().map(|s| s.id.clone()));
    if let Some(id) = next_id {
        app.select_service(&id);
    }
}

fn save_postgres_draft(app: &mut DevtoolsApp, draft: &PostgresServiceConfig) {
    if draft.name.trim().is_empty() || draft.username.trim().is_empty() {
        app.notify("Display Name dan Username tidak boleh kosong.", true);
        return;
    }

    let dup_port = app
        .config
        .postgres_services
        .iter()
        .any(|s| s.id != draft.id && s.port == draft.port);
    if dup_port {
        app.notify(
            format!("Port {} sudah dipakai instance PostgreSQL lain.", draft.port),
            true,
        );
        return;
    }

    let old_cfg = app
        .config
        .postgres_services
        .iter()
        .find(|s| s.id == draft.id)
        .cloned()
        .unwrap_or_else(|| draft.clone());

    if let Some(existing) = app
        .config
        .postgres_services
        .iter_mut()
        .find(|s| s.id == draft.id)
    {
        *existing = draft.clone();
    }

    if let Err(e) = app.config.save() {
        app.notify(format!("Gagal menyimpan konfigurasi: {:#}", e), true);
        return;
    }

    let root = app.config.root_path();
    if let Some(rt) = app.manager.get_postgres(&draft.id) {
        match rt.apply_configuration_changes(old_cfg, draft.clone(), root) {
            Ok(msg) => {
                app.saved_password_before_edit = draft.password.clone();
                app.notify(msg, false);
            }
            Err(e) => {
                app.notify(
                    format!(
                        "Konfigurasi tersimpan, namun gagal menerapkan ke PostgreSQL: {:#}",
                        e
                    ),
                    true,
                );
            }
        }
    } else {
        app.manager.update_postgres_config(draft.clone(), root);
        app.saved_password_before_edit = draft.password.clone();
        app.notify("Konfigurasi berhasil disimpan.", false);
    }
}

fn save_elasticsearch_draft(app: &mut DevtoolsApp, draft: &ElasticsearchServiceConfig) {
    if draft.name.trim().is_empty() || draft.cluster_name.trim().is_empty() {
        app.notify("Display Name dan Cluster Name tidak boleh kosong.", true);
        return;
    }

    let dup_port = app
        .config
        .elasticsearch_services
        .iter()
        .any(|s| s.id != draft.id && s.http_port == draft.http_port);
    if dup_port {
        app.notify(
            format!(
                "HTTP Port {} sudah dipakai instance Elasticsearch lain.",
                draft.http_port
            ),
            true,
        );
        return;
    }

    let old_cfg = app
        .config
        .elasticsearch_services
        .iter()
        .find(|s| s.id == draft.id)
        .cloned()
        .unwrap_or_else(|| draft.clone());

    if let Some(existing) = app
        .config
        .elasticsearch_services
        .iter_mut()
        .find(|s| s.id == draft.id)
    {
        *existing = draft.clone();
    }

    let old_es_url = old_cfg.endpoint_url();
    let new_es_url = draft.endpoint_url();
    let mut synced_kibanas: Vec<(KibanaServiceConfig, KibanaServiceConfig)> = Vec::new();

    // Auto-sync any Kibana instance connected to this Elasticsearch URL!
    if old_es_url != new_es_url {
        for kb in &mut app.config.kibana_services {
            if kb.elasticsearch_url.trim().trim_end_matches('/')
                == old_es_url.trim_end_matches('/')
            {
                let old_kb = kb.clone();
                kb.elasticsearch_url = new_es_url.clone();
                synced_kibanas.push((old_kb, kb.clone()));
            }
        }
    }

    if let Err(e) = app.config.save() {
        app.notify(format!("Gagal menyimpan konfigurasi: {:#}", e), true);
        return;
    }

    let root = app.config.root_path();
    for (old_kb, new_kb) in &synced_kibanas {
        if let Some(kb_rt) = app.manager.get_kibana(&new_kb.id) {
            let _ = kb_rt.apply_configuration_changes(old_kb.clone(), new_kb.clone(), root.clone());
        }
    }

    if let Some(rt) = app.manager.get_elasticsearch(&draft.id) {
        match rt.apply_configuration_changes(old_cfg, draft.clone(), root) {
            Ok(mut msg) => {
                if !synced_kibanas.is_empty() {
                    msg.push_str(&format!(
                        " ({} Kibana otomatis disinkronkan ke {}.)",
                        synced_kibanas.len(),
                        new_es_url
                    ));
                }
                app.notify(msg, false);
            }
            Err(e) => app.notify(format!("Gagal menerapkan konfigurasi ES: {:#}", e), true),
        }
    } else {
        app.manager.update_elasticsearch_config(draft.clone(), root);
        app.notify("Konfigurasi Elasticsearch berhasil disimpan.", false);
    }
}

fn save_kibana_draft(app: &mut DevtoolsApp, draft: &KibanaServiceConfig) {
    if draft.name.trim().is_empty() || draft.elasticsearch_url.trim().is_empty() {
        app.notify("Display Name dan Elasticsearch URL tidak boleh kosong.", true);
        return;
    }

    let dup_port = app
        .config
        .kibana_services
        .iter()
        .any(|s| s.id != draft.id && s.port == draft.port);
    if dup_port {
        app.notify(
            format!("Port {} sudah dipakai instance Kibana lain.", draft.port),
            true,
        );
        return;
    }

    let old_cfg = app
        .config
        .kibana_services
        .iter()
        .find(|s| s.id == draft.id)
        .cloned()
        .unwrap_or_else(|| draft.clone());

    if let Some(existing) = app
        .config
        .kibana_services
        .iter_mut()
        .find(|s| s.id == draft.id)
    {
        *existing = draft.clone();
    }

    if let Err(e) = app.config.save() {
        app.notify(format!("Gagal menyimpan konfigurasi: {:#}", e), true);
        return;
    }

    let root = app.config.root_path();
    if let Some(rt) = app.manager.get_kibana(&draft.id) {
        match rt.apply_configuration_changes(old_cfg, draft.clone(), root) {
            Ok(msg) => app.notify(msg, false),
            Err(e) => app.notify(format!("Gagal menerapkan konfigurasi Kibana: {:#}", e), true),
        }
    } else {
        app.manager.update_kibana_config(draft.clone(), root);
        app.notify("Konfigurasi Kibana berhasil disimpan.", false);
    }
}
