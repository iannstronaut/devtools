use crate::service::DevService;
use crate::sql::{DbTableInfo, QueryResultSet, SqlRunnerState, result_set_to_csv};
use crate::ui::DevtoolsApp;
use crate::ui::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_PRIMARY, ACCENT_ROSE, BG_CANVAS, BG_INSET, BG_SURFACE,
    BG_SURFACE_ELEVATED, BORDER_HAIRLINE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, ghost_button,
    icon_button, pill, primary_button, status_color, status_dot, tint,
};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use egui_phosphor::regular as ic;

const SQL_SNIPPETS: &[(&str, &str)] = &[
    ("PostgreSQL Version", "SELECT version();"),
    (
        "List Databases",
        "SELECT datname AS database, pg_size_pretty(pg_database_size(datname)) AS size\nFROM pg_database\nWHERE datistemplate = false\nORDER BY datname;",
    ),
    (
        "List Tables",
        "SELECT table_schema, table_name, table_type\nFROM information_schema.tables\nWHERE table_schema NOT IN ('pg_catalog', 'information_schema')\nORDER BY table_schema, table_name;",
    ),
    (
        "Active Connections",
        "SELECT pid, usename, datname, client_addr, state, left(query, 80) AS query\nFROM pg_stat_activity\nORDER BY backend_start DESC;",
    ),
    (
        "Create Sample Table",
        "CREATE TABLE IF NOT EXISTS users (\n    id SERIAL PRIMARY KEY,\n    name VARCHAR(100) NOT NULL,\n    email VARCHAR(150) UNIQUE NOT NULL,\n    created_at TIMESTAMP DEFAULT NOW()\n);\n\nINSERT INTO users (name, email)\nVALUES ('Alice', 'alice@example.com'), ('Bob', 'bob@example.com')\nON CONFLICT (email) DO NOTHING;\n\nSELECT * FROM users;",
    ),
];

enum TableAction {
    SelectRows(DbTableInfo),
    InsertName(DbTableInfo),
}

pub fn render(app: &mut DevtoolsApp, ui: &mut egui::Ui) {
    let Some(svc) = app
        .config
        .postgres_services
        .iter()
        .find(|s| s.id == app.selected_pg_id)
        .or_else(|| app.config.postgres_services.first())
        .cloned()
    else {
        ui.label("Belum ada instance PostgreSQL yang dikonfigurasi.");
        return;
    };

    if app.query_database.is_empty() {
        app.query_database = svc.database.clone();
    }

    let rt = app.manager.get_postgres(&svc.id);
    let status = rt
        .as_ref()
        .map(|r| r.status())
        .unwrap_or(crate::service::ServiceStatus::Stopped);
    let is_running = status.is_running();

    let sql_state = app.sql_runner.snapshot();

    // Auto-load metadata once when service is running
    if is_running && !app.query_meta_loaded && !sql_state.is_loading_meta {
        app.query_meta_loaded = true;
        app.sql_runner
            .fetch_metadata(svc.clone(), app.query_database.clone());
    }

    // Detect Ctrl+Enter to execute SQL
    let ctrl_enter = ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));

    let mut trigger_run = false;
    let mut trigger_refresh_meta = false;
    let mut table_action: Option<TableAction> = None;

    // 1. Compact Header
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(
            RichText::new("SQL Query")
                .size(16.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        status_dot(ui, status_color(&status), is_running);
        ui.label(
            RichText::new(format!("{} (:{})", svc.name, svc.port))
                .size(12.0)
                .color(TEXT_MUTED),
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 5.0;

            if sql_state.is_running {
                ui.spinner();
                ui.label(
                    RichText::new("Running...")
                        .size(11.5)
                        .color(ACCENT_AMBER),
                );
            } else if primary_button(
                ui,
                ic::PLAY,
                "Run (Ctrl+Enter)",
                ACCENT_EMERALD,
                is_running && !app.query_sql.trim().is_empty(),
            )
            .clicked()
            {
                trigger_run = true;
            }

            if icon_button(
                ui,
                ic::BROOM,
                "Bersihkan editor SQL",
                TEXT_SECONDARY,
                !app.query_sql.is_empty(),
            )
            .clicked()
            {
                app.query_sql.clear();
            }

            // History menu
            ui.menu_button(
                RichText::new(format!("{}  History", ic::CLOCK_COUNTER_CLOCKWISE))
                    .size(11.5)
                    .color(TEXT_SECONDARY),
                |ui| {
                    ui.set_min_width(300.0);
                    if sql_state.history.is_empty() {
                        ui.label(
                            RichText::new("Belum ada riwayat query.")
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                for item in &sql_state.history {
                                    let preview = item
                                        .sql
                                        .lines()
                                        .next()
                                        .unwrap_or("")
                                        .chars()
                                        .take(44)
                                        .collect::<String>();
                                    let col = if item.ok { ACCENT_EMERALD } else { ACCENT_ROSE };
                                    let label = format!(
                                        "{} {} [{}] {} ({:.0}ms)",
                                        if item.ok { ic::CHECK_CIRCLE } else { ic::X_CIRCLE },
                                        item.timestamp,
                                        item.database,
                                        preview,
                                        item.elapsed_ms
                                    );
                                    if ui
                                        .button(
                                            RichText::new(label).size(11.0).monospace().color(col),
                                        )
                                        .clicked()
                                    {
                                        app.query_sql = item.sql.clone();
                                        app.query_database = item.database.clone();
                                        ui.close_menu();
                                    }
                                }
                            });
                    }
                },
            );

            // Snippets menu
            ui.menu_button(
                RichText::new(format!("{}  Snippets", ic::LIGHTNING))
                    .size(11.5)
                    .color(ACCENT_PRIMARY),
                |ui| {
                    for (title, snippet) in SQL_SNIPPETS {
                        if ui.button(RichText::new(*title).size(12.0)).clicked() {
                            app.query_sql = (*snippet).to_string();
                            ui.close_menu();
                        }
                    }
                },
            );
        });
    });

    ui.add_space(6.0);

    // 2. Compact Connection, Database & Tables Popover Toolbar
    egui::Frame::new()
        .fill(BG_SURFACE)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                // Instance picker (if > 1)
                if app.config.postgres_services.len() > 1 {
                    ui.label(RichText::new(ic::HARD_DRIVES).size(12.5).color(TEXT_MUTED));
                    let all_svcs: Vec<(String, String, u16)> = app
                        .config
                        .postgres_services
                        .iter()
                        .map(|s| (s.id.clone(), s.name.clone(), s.port))
                        .collect();
                    let mut chosen_id = svc.id.clone();
                    egui::ComboBox::from_id_salt("query_instance_combo")
                        .selected_text(format!("{} (:{})", svc.name, svc.port))
                        .width(145.0)
                        .show_ui(ui, |ui| {
                            for (id, name, port) in &all_svcs {
                                ui.selectable_value(
                                    &mut chosen_id,
                                    id.clone(),
                                    format!("{} (:{})", name, port),
                                );
                            }
                        });
                    if chosen_id != svc.id {
                        app.select_service(&chosen_id);
                        if let Some(new_svc) = app
                            .config
                            .postgres_services
                            .iter()
                            .find(|s| s.id == chosen_id)
                        {
                            app.query_database = new_svc.database.clone();
                        }
                        app.query_meta_loaded = false;
                        app.sql_runner.clear_results();
                    }
                }

                // Database selector
                ui.label(RichText::new(ic::DATABASE).size(13.0).color(ACCENT_PRIMARY));
                let mut db_list = sql_state.databases.clone();
                if !db_list.contains(&app.query_database) {
                    db_list.insert(0, app.query_database.clone());
                }
                let prev_db = app.query_database.clone();
                egui::ComboBox::from_id_salt("query_db_combo")
                    .selected_text(&app.query_database)
                    .width(140.0)
                    .show_ui(ui, |ui| {
                        for db in &db_list {
                            ui.selectable_value(&mut app.query_database, db.clone(), db);
                        }
                    });
                if app.query_database != prev_db && is_running {
                    trigger_refresh_meta = true;
                }

                // Searchable Tables & Views Popover (non-intrusive, zero wasted width!)
                let tables_btn_label = format!(
                    "{}  Tables ({}) {}",
                    ic::TABLE,
                    sql_state.tables.len(),
                    ic::CARET_DOWN
                );
                ui.menu_button(
                    RichText::new(tables_btn_label)
                        .size(11.5)
                        .color(TEXT_PRIMARY),
                    |ui| {
                        ui.set_min_width(270.0);
                        ui.set_max_width(320.0);

                        render_tables_search_box(ui, &mut app.query_table_search);
                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(4.0);

                        if let Some(act) = render_tables_list(
                            ui,
                            &sql_state,
                            &app.query_table_search,
                            260.0,
                            "popover_tables_scroll",
                        ) {
                            table_action = Some(act);
                            ui.close_menu();
                        }
                    },
                );

                if icon_button(
                    ui,
                    ic::ARROWS_CLOCKWISE,
                    "Refresh daftar database & tabel",
                    TEXT_SECONDARY,
                    is_running && !sql_state.is_loading_meta,
                )
                .clicked()
                {
                    trigger_refresh_meta = true;
                }

                if !is_running {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(ic::WARNING_CIRCLE)
                            .size(13.0)
                            .color(ACCENT_AMBER),
                    );
                    ui.label(
                        RichText::new("PostgreSQL belum berjalan")
                            .size(11.5)
                            .color(ACCENT_AMBER),
                    );
                    if let Some(ref runtime) = rt {
                        if ghost_button(
                            ui,
                            ic::PLAY,
                            "Start",
                            ACCENT_EMERALD,
                            !status.is_busy(),
                        )
                        .clicked()
                        {
                            if let Err(e) = runtime.start() {
                                app.notify(format!("{:#}", e), true);
                            }
                        }
                    }
                } else {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;

                        // Optional pinned side drawer toggle (OFF by default)
                        let pin_btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                ic::SIDEBAR_SIMPLE,
                                if app.query_show_tables {
                                    "Hide Panel"
                                } else {
                                    "Tables Panel"
                                }
                            ))
                            .size(11.0)
                            .color(if app.query_show_tables {
                                ACCENT_PRIMARY
                            } else {
                                TEXT_SECONDARY
                            }),
                        )
                        .fill(if app.query_show_tables {
                            tint(ACCENT_PRIMARY, 24)
                        } else {
                            BG_SURFACE_ELEVATED
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if app.query_show_tables {
                                tint(ACCENT_PRIMARY, 95)
                            } else {
                                BORDER_HAIRLINE
                            },
                        ))
                        .corner_radius(CornerRadius::same(6));

                        if ui
                            .add(pin_btn)
                            .on_hover_text("Tampilkan/sembunyikan panel samping Tables & Views")
                            .clicked()
                        {
                            app.query_show_tables = !app.query_show_tables;
                        }

                        ui.label(
                            RichText::new(&svc.username)
                                .size(11.0)
                                .monospace()
                                .color(TEXT_MUTED),
                        );
                    });
                }
            });
        });

    ui.add_space(6.0);

    // 3. Strictly-bounded nested workspace panels (ZERO overlap / ZERO horizontal squeeze!)
    // Optional Pinned Tables & Views Side Drawer on the RIGHT (resizable, off by default)
    if app.query_show_tables {
        let mut close_drawer = false;
        egui::SidePanel::right("sql_tables_right_drawer")
            .resizable(true)
            .default_width(210.0)
            .min_width(170.0)
            .max_width(340.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_SURFACE)
                    .corner_radius(CornerRadius::same(8))
                    .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                    .inner_margin(Margin::same(8))
                    .outer_margin(Margin {
                        left: 8,
                        right: 0,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.label(RichText::new(ic::TABLE).size(13.0).color(ACCENT_PRIMARY));
                    ui.label(
                        RichText::new("Tables & Views")
                            .size(12.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(format!("({})", sql_state.tables.len()))
                            .size(11.0)
                            .monospace()
                            .color(TEXT_MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, ic::X, "Tutup panel", TEXT_MUTED, true).clicked() {
                            close_drawer = true;
                        }
                    });
                });

                ui.add_space(5.0);
                render_tables_search_box(ui, &mut app.query_table_search);
                ui.add_space(5.0);
                ui.separator();
                ui.add_space(4.0);

                let list_h = (ui.available_height() - 4.0).max(120.0);
                if let Some(act) = render_tables_list(
                    ui,
                    &sql_state,
                    &app.query_table_search,
                    list_h,
                    "drawer_tables_scroll",
                ) {
                    table_action = Some(act);
                }
            });

        if close_drawer {
            app.query_show_tables = false;
        }
    }

    // Resizable Top SQL Editor Pane (drag bottom edge to adjust editor vs results height!)
    egui::TopBottomPanel::top("sql_editor_resizable_pane")
        .resizable(true)
        .default_height(122.0)
        .min_height(68.0)
        .max_height(320.0)
        .frame(
            egui::Frame::new()
                .fill(BG_INSET)
                .corner_radius(CornerRadius::same(8))
                .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                .inner_margin(Margin::same(8))
                .outer_margin(Margin {
                    left: 0,
                    right: 0,
                    top: 0,
                    bottom: 6,
                }),
        )
        .show_inside(ui, |ui| {
            let editor_h = ui.available_height().max(52.0);
            egui::ScrollArea::vertical()
                .id_salt("sql_editor_scroll")
                .auto_shrink([false, false])
                .max_height(editor_h)
                .show(ui, |ui| {
                    let editor = egui::TextEdit::multiline(&mut app.query_sql)
                        .font(egui::TextStyle::Monospace)
                        .code_editor()
                        .desired_rows(5)
                        .desired_width(f32::INFINITY)
                        .frame(false)
                        .hint_text(
                            "-- Ketik SQL query di sini (Ctrl+Enter untuk menjalankan)\nSELECT version();",
                        );
                    ui.add(editor);
                });
        });

    // Bottom Full-Width Query Results Pane (100% of remaining height & width!)
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(BG_CANVAS).inner_margin(Margin::ZERO))
        .show_inside(ui, |ui| {
            render_results_area(app, ui, &sql_state);
        });

    // Handle triggered actions
    if ctrl_enter && is_running && !sql_state.is_running && !app.query_sql.trim().is_empty() {
        trigger_run = true;
    }

    if trigger_refresh_meta {
        app.sql_runner
            .fetch_metadata(svc.clone(), app.query_database.clone());
    }

    match table_action {
        Some(TableAction::SelectRows(tbl)) => {
            let q = format!(
                "SELECT * FROM \"{}\".\"{}\" LIMIT 100;",
                tbl.schema.replace('"', "\"\""),
                tbl.name.replace('"', "\"\"")
            );
            app.query_sql = q.clone();
            if is_running {
                app.sql_runner
                    .execute_query(svc, app.query_database.clone(), q, app.logs.clone());
            }
        }
        Some(TableAction::InsertName(tbl)) => {
            let qualified = if tbl.schema == "public" {
                format!("\"{}\"", tbl.name.replace('"', "\"\""))
            } else {
                format!(
                    "\"{}\".\"{}\"",
                    tbl.schema.replace('"', "\"\""),
                    tbl.name.replace('"', "\"\"")
                )
            };
            if !app.query_sql.is_empty() && !app.query_sql.ends_with([' ', '\n', '\t']) {
                app.query_sql.push(' ');
            }
            app.query_sql.push_str(&qualified);
        }
        None => {
            if trigger_run {
                app.sql_runner.execute_query(
                    svc,
                    app.query_database.clone(),
                    app.query_sql.clone(),
                    app.logs.clone(),
                );
            }
        }
    }
}

fn render_tables_search_box(ui: &mut egui::Ui, search: &mut String) {
    egui::Frame::new()
        .fill(BG_INSET)
        .corner_radius(CornerRadius::same(6))
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .inner_margin(Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(
                    RichText::new(ic::MAGNIFYING_GLASS)
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
                ui.add(
                    egui::TextEdit::singleline(search)
                        .hint_text("Cari tabel...")
                        .frame(false)
                        .desired_width(ui.available_width() - 18.0),
                );
                if !search.is_empty()
                    && ui
                        .add(
                            egui::Button::new(RichText::new(ic::X).size(11.0).color(TEXT_MUTED))
                                .frame(false),
                        )
                        .clicked()
                {
                    search.clear();
                }
            });
        });
}

fn render_tables_list(
    ui: &mut egui::Ui,
    sql_state: &SqlRunnerState,
    search: &str,
    max_height: f32,
    scroll_id: &str,
) -> Option<TableAction> {
    if sql_state.is_loading_meta {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Memuat daftar tabel...").size(11.5).color(TEXT_MUTED));
        });
        return None;
    }

    if let Some(ref err) = sql_state.meta_error {
        ui.label(RichText::new(err).size(11.0).color(ACCENT_ROSE));
        return None;
    }

    if sql_state.tables.is_empty() {
        ui.label(
            RichText::new("Belum ada tabel di database ini.")
                .size(11.5)
                .color(TEXT_MUTED),
        );
        return None;
    }

    let q = search.trim().to_lowercase();
    let filtered: Vec<&DbTableInfo> = sql_state
        .tables
        .iter()
        .filter(|t| {
            q.is_empty()
                || t.name.to_lowercase().contains(&q)
                || t.schema.to_lowercase().contains(&q)
        })
        .collect();

    if filtered.is_empty() {
        ui.label(
            RichText::new("Tidak ada tabel yang cocok.")
                .size(11.5)
                .color(TEXT_MUTED),
        );
        return None;
    }

    let mut chosen: Option<TableAction> = None;

    egui::ScrollArea::vertical()
        .id_salt(scroll_id)
        .max_height(max_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for tbl in filtered {
                let tbl_icon = if tbl.is_view { ic::EYE } else { ic::TABLE };
                let icon_col = if tbl.is_view {
                    ACCENT_AMBER
                } else {
                    ACCENT_PRIMARY
                };

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let row_w = (ui.available_width() - 26.0).max(90.0);

                    let display = if tbl.schema == "public" {
                        format!("{}  {}", tbl_icon, tbl.name)
                    } else {
                        format!("{}  {}.{}", tbl_icon, tbl.schema, tbl.name)
                    };

                    let row_btn = egui::Button::new(
                        RichText::new(display).size(11.5).color(TEXT_PRIMARY),
                    )
                    .min_size(Vec2::new(row_w, 24.0))
                    .fill(BG_SURFACE_ELEVATED)
                    .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                    .corner_radius(CornerRadius::same(5))
                    .truncate();

                    if ui
                        .add(row_btn)
                        .on_hover_text(format!(
                            "Preview 100 baris pertama dari {}.{}",
                            tbl.schema, tbl.name
                        ))
                        .clicked()
                    {
                        chosen = Some(TableAction::SelectRows(tbl.clone()));
                    }

                    let insert_btn = egui::Button::new(
                        RichText::new(ic::PLUS).size(11.5).color(icon_col),
                    )
                    .min_size(Vec2::new(22.0, 24.0))
                    .fill(BG_INSET)
                    .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                    .corner_radius(CornerRadius::same(5));

                    if ui
                        .add(insert_btn)
                        .on_hover_text("Sisipkan nama tabel ke editor SQL")
                        .clicked()
                    {
                        chosen = Some(TableAction::InsertName(tbl.clone()));
                    }
                });
            }
        });

    chosen
}

fn render_results_area(app: &mut DevtoolsApp, ui: &mut egui::Ui, sql_state: &SqlRunnerState) {
    let avail = ui.available_size();

    egui::Frame::new()
        .fill(BG_SURFACE)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width((avail.x - 20.0).max(100.0));
            ui.set_min_height((avail.y - 20.0).max(120.0));

            let Some(ref exec) = sql_state.last_execution else {
                ui.vertical_centered(|ui| {
                    ui.add_space(((avail.y - 120.0) * 0.35).max(20.0));
                    ui.label(RichText::new(ic::CODE).size(26.0).color(TEXT_MUTED));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Siap menjalankan SQL Query")
                            .size(13.0)
                            .strong()
                            .color(TEXT_SECONDARY),
                    );
                    ui.label(
                        RichText::new(
                            "Tekan Ctrl+Enter, klik Run, atau pilih tabel dari menu Tables di atas.",
                        )
                        .size(11.5)
                        .color(TEXT_MUTED),
                    );
                });
                return;
            };

            // Result Header Bar
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                if exec.error.is_some() {
                    pill(ui, Some(ic::X_CIRCLE), "Error", ACCENT_ROSE);
                } else {
                    pill(ui, Some(ic::CHECK_CIRCLE), "Success", ACCENT_EMERALD);
                }

                ui.label(
                    RichText::new(format!("{:.1} ms", exec.elapsed_ms))
                        .size(11.0)
                        .monospace()
                        .color(TEXT_MUTED),
                );
                ui.label(RichText::new("·").size(11.0).color(TEXT_MUTED));
                ui.label(
                    RichText::new(format!("{} @ {}", exec.database, exec.executed_at))
                        .size(11.0)
                        .monospace()
                        .color(TEXT_MUTED),
                );

                if exec.result_sets.len() > 1 {
                    ui.add_space(6.0);
                    for idx in 0..exec.result_sets.len() {
                        let active = sql_state.active_result_index == idx;
                        let btn = egui::Button::new(
                            RichText::new(format!("Result {}", idx + 1))
                                .size(11.0)
                                .color(if active {
                                    Color32::WHITE
                                } else {
                                    TEXT_MUTED
                                }),
                        )
                        .fill(if active {
                            tint(ACCENT_PRIMARY, 36)
                        } else {
                            BG_SURFACE_ELEVATED
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if active {
                                ACCENT_PRIMARY
                            } else {
                                BORDER_HAIRLINE
                            },
                        ))
                        .corner_radius(CornerRadius::same(5));
                        if ui.add(btn).clicked() {
                            app.sql_runner.set_active_result_index(idx);
                        }
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if icon_button(ui, ic::X, "Tutup hasil", TEXT_MUTED, true).clicked() {
                        app.sql_runner.clear_results();
                    }

                    if let Some(rs) = exec
                        .result_sets
                        .get(sql_state.active_result_index)
                        .or_else(|| exec.result_sets.first())
                    {
                        if !rs.columns.is_empty() {
                            if icon_button(
                                ui,
                                ic::COPY,
                                "Salin hasil sebagai CSV",
                                TEXT_SECONDARY,
                                true,
                            )
                            .clicked()
                            {
                                ui.ctx().copy_text(result_set_to_csv(rs));
                                app.notify("Hasil query (CSV) disalin ke clipboard.", false);
                            }

                            let row_info = if rs.truncated {
                                format!("{} rows (truncated)", rs.rows.len())
                            } else {
                                format!("{} rows", rs.rows.len())
                            };
                            ui.label(
                                RichText::new(row_info)
                                    .size(11.0)
                                    .monospace()
                                    .color(TEXT_SECONDARY),
                            );
                        }
                    }
                });
            });

            ui.add_space(6.0);

            if let Some(ref err_msg) = exec.error {
                egui::Frame::new()
                    .fill(tint(ACCENT_ROSE, 20))
                    .stroke(Stroke::new(1.0_f32, tint(ACCENT_ROSE, 85)))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(
                                RichText::new(err_msg)
                                    .monospace()
                                    .size(11.5)
                                    .color(ACCENT_ROSE),
                            )
                            .selectable(true),
                        );
                    });
                return;
            }

            let Some(rs) = exec
                .result_sets
                .get(sql_state.active_result_index)
                .or_else(|| exec.result_sets.first())
            else {
                ui.label(
                    RichText::new("Query berhasil dieksekusi (tidak ada output baris).")
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                );
                return;
            };

            if rs.columns.is_empty() {
                egui::Frame::new()
                    .fill(tint(ACCENT_EMERALD, 18))
                    .stroke(Stroke::new(1.0_f32, tint(ACCENT_EMERALD, 75)))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(ic::CHECK_CIRCLE)
                                    .size(14.0)
                                    .color(ACCENT_EMERALD),
                            );
                            let affected = rs.rows_affected.unwrap_or(0);
                            ui.label(
                                RichText::new(format!(
                                    "Perintah berhasil dijalankan ({} baris terpengaruh).",
                                    affected
                                ))
                                .size(12.0)
                                .color(TEXT_PRIMARY),
                            );
                        });
                    });
                return;
            }

            render_result_table(app, ui, rs);
        });
}

fn render_result_table(app: &mut DevtoolsApp, ui: &mut egui::Ui, rs: &QueryResultSet) {
    let mut copied_cell: Option<String> = None;
    let table_avail = ui.available_size();

    egui::Frame::new()
        .fill(BG_INSET)
        .corner_radius(CornerRadius::same(6))
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            let inner_w = (table_avail.x - 14.0).max(100.0);
            let inner_h = (table_avail.y - 14.0).max(80.0);
            ui.set_width(inner_w);
            ui.set_min_height(inner_h);

            egui::ScrollArea::both()
                .id_salt("sql_results_grid_scroll")
                .max_width(inner_w)
                .max_height(inner_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Grid::new("sql_results_grid")
                        .striped(true)
                        .min_col_width(64.0)
                        .spacing([16.0, 6.0])
                        .show(ui, |ui| {
                            // Column Header Row
                            ui.label(
                                RichText::new("#")
                                    .size(11.0)
                                    .monospace()
                                    .strong()
                                    .color(TEXT_MUTED),
                            );
                            for col in &rs.columns {
                                ui.label(
                                    RichText::new(col)
                                        .size(11.5)
                                        .strong()
                                        .color(ACCENT_PRIMARY),
                                );
                            }
                            ui.end_row();

                            // Data Rows
                            for (row_idx, row) in rs.rows.iter().enumerate() {
                                ui.label(
                                    RichText::new(format!("{}", row_idx + 1))
                                        .size(10.5)
                                        .monospace()
                                        .color(TEXT_MUTED),
                                );
                                for cell in row {
                                    match cell {
                                        Some(val) => {
                                            let display = if val.chars().count() > 140 {
                                                format!(
                                                    "{}...",
                                                    val.chars().take(140).collect::<String>()
                                                )
                                            } else {
                                                val.clone()
                                            };
                                            let resp = ui
                                                .add(
                                                    egui::Label::new(
                                                        RichText::new(display)
                                                            .monospace()
                                                            .size(11.5)
                                                            .color(TEXT_PRIMARY),
                                                    )
                                                    .sense(egui::Sense::click()),
                                                )
                                                .on_hover_text("Klik untuk menyalin nilai");
                                            if resp.clicked() {
                                                copied_cell = Some(val.clone());
                                            }
                                        }
                                        None => {
                                            ui.label(
                                                RichText::new("NULL")
                                                    .monospace()
                                                    .italics()
                                                    .size(11.0)
                                                    .color(TEXT_MUTED),
                                            );
                                        }
                                    }
                                }
                                ui.end_row();
                            }
                        });
                });
        });

    if let Some(val) = copied_cell {
        ui.ctx().copy_text(val);
        app.notify("Nilai sel disalin ke clipboard.", false);
    }
}
