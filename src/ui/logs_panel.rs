use crate::logger::LogLevel;
use crate::ui::DevtoolsApp;
use crate::ui::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_PRIMARY, ACCENT_ROSE, BG_INSET, BG_SURFACE,
    BG_SURFACE_ELEVATED, BORDER_HAIRLINE, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, icon_button,
    tint,
};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use egui_phosphor::regular as ic;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevelFilter {
    All,
    Info,
    Success,
    Warn,
    Error,
}

impl LogLevelFilter {
    pub fn label(&self) -> &'static str {
        match self {
            LogLevelFilter::All => "All",
            LogLevelFilter::Info => "Info",
            LogLevelFilter::Success => "OK",
            LogLevelFilter::Warn => "Warn",
            LogLevelFilter::Error => "Err",
        }
    }

    pub fn color(&self) -> Color32 {
        match self {
            LogLevelFilter::All => TEXT_PRIMARY,
            LogLevelFilter::Info => ACCENT_PRIMARY,
            LogLevelFilter::Success => ACCENT_EMERALD,
            LogLevelFilter::Warn => ACCENT_AMBER,
            LogLevelFilter::Error => ACCENT_ROSE,
        }
    }

    pub fn matches(&self, level: LogLevel) -> bool {
        match self {
            LogLevelFilter::All => true,
            LogLevelFilter::Info => level == LogLevel::Info || level == LogLevel::Debug,
            LogLevelFilter::Success => level == LogLevel::Success,
            LogLevelFilter::Warn => level == LogLevel::Warn,
            LogLevelFilter::Error => level == LogLevel::Error,
        }
    }
}

pub fn render(app: &mut DevtoolsApp, ui: &mut egui::Ui) {
    let entries = app.logs.snapshot();
    let search_lower = app.log_search.trim().to_lowercase();
    let filtered: Vec<_> = entries
        .into_iter()
        .filter(|e| {
            let svc_ok = app.log_service_filter == "all" || e.service_id == app.log_service_filter;
            let lvl_ok = app.log_level_filter.matches(e.level);
            let search_ok = search_lower.is_empty()
                || e.message.to_lowercase().contains(&search_lower)
                || e.service_name.to_lowercase().contains(&search_lower);
            svc_ok && lvl_ok && search_ok
        })
        .collect();

    // Compact header
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Live Logs")
                .size(16.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.label(
            RichText::new(format!("{} entries", filtered.len()))
                .size(11.5)
                .monospace()
                .color(TEXT_MUTED),
        );
    });

    ui.add_space(8.0);

    // Compact filter toolbar
    egui::Frame::new()
        .fill(BG_SURFACE)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                ui.label(RichText::new(ic::FUNNEL).size(13.0).color(TEXT_MUTED));

                let selected_svc_label = if app.log_service_filter == "all" {
                    "All Sources".to_string()
                } else if app.log_service_filter == "system" {
                    "Devtools System".to_string()
                } else {
                    app.config
                        .postgres_services
                        .iter()
                        .find(|s| s.id == app.log_service_filter)
                        .map(|s| s.name.clone())
                        .or_else(|| {
                            app.config
                                .elasticsearch_services
                                .iter()
                                .find(|s| s.id == app.log_service_filter)
                                .map(|s| s.name.clone())
                        })
                        .or_else(|| {
                            app.config
                                .kibana_services
                                .iter()
                                .find(|s| s.id == app.log_service_filter)
                                .map(|s| s.name.clone())
                        })
                        .unwrap_or_else(|| app.log_service_filter.clone())
                };

                egui::ComboBox::from_id_salt("log_svc_filter")
                    .selected_text(selected_svc_label)
                    .width(138.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut app.log_service_filter,
                            "all".to_string(),
                            "All Sources",
                        );
                        ui.selectable_value(
                            &mut app.log_service_filter,
                            "system".to_string(),
                            "Devtools System",
                        );
                        for svc in &app.config.postgres_services {
                            ui.selectable_value(
                                &mut app.log_service_filter,
                                svc.id.clone(),
                                &svc.name,
                            );
                        }
                        for svc in &app.config.elasticsearch_services {
                            ui.selectable_value(
                                &mut app.log_service_filter,
                                svc.id.clone(),
                                &svc.name,
                            );
                        }
                        for svc in &app.config.kibana_services {
                            ui.selectable_value(
                                &mut app.log_service_filter,
                                svc.id.clone(),
                                &svc.name,
                            );
                        }
                    });

                // Level segmented chips
                for lvl in [
                    LogLevelFilter::All,
                    LogLevelFilter::Info,
                    LogLevelFilter::Success,
                    LogLevelFilter::Warn,
                    LogLevelFilter::Error,
                ] {
                    let active = app.log_level_filter == lvl;
                    let col = lvl.color();
                    let btn = egui::Button::new(
                        RichText::new(lvl.label())
                            .size(11.0)
                            .strong()
                            .color(if active { col } else { TEXT_MUTED }),
                    )
                    .fill(if active {
                        tint(col, 24)
                    } else {
                        BG_SURFACE_ELEVATED
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if active {
                            tint(col, 90)
                        } else {
                            BORDER_HAIRLINE
                        },
                    ))
                    .corner_radius(CornerRadius::same(5));

                    if ui.add(btn).clicked() {
                        app.log_level_filter = lvl;
                    }
                }

                // Inline search with icon
                ui.label(
                    RichText::new(ic::MAGNIFYING_GLASS)
                        .size(13.0)
                        .color(TEXT_MUTED),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut app.log_search)
                        .hint_text("Search...")
                        .desired_width(140.0),
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;

                    if icon_button(
                        ui,
                        ic::FOLDER_OPEN,
                        "Buka folder logs di Explorer",
                        TEXT_SECONDARY,
                        true,
                    )
                    .clicked()
                    {
                        let logs_dir = app.config.root_path().join("logs");
                        let _ = std::fs::create_dir_all(&logs_dir);
                        let _ = open::that(&logs_dir);
                    }

                    if icon_button(ui, ic::BROOM, "Bersihkan log saat ini", ACCENT_AMBER, true)
                        .clicked()
                    {
                        let filter = if app.log_service_filter == "all" {
                            None
                        } else {
                            Some(app.log_service_filter.as_str())
                        };
                        app.logs.clear(filter);
                    }

                    if icon_button(ui, ic::COPY, "Salin log terfilter", TEXT_SECONDARY, true)
                        .clicked()
                    {
                        let text = collect_filtered_text(&filtered);
                        ui.ctx().copy_text(text);
                        app.notify("Log berhasil disalin ke clipboard.", false);
                    }

                    let auto_col = if app.log_auto_scroll {
                        ACCENT_EMERALD
                    } else {
                        TEXT_MUTED
                    };
                    if icon_button(
                        ui,
                        ic::ARROW_LINE_DOWN,
                        if app.log_auto_scroll {
                            "Auto-scroll: ON"
                        } else {
                            "Auto-scroll: OFF"
                        },
                        auto_col,
                        true,
                    )
                    .clicked()
                    {
                        app.log_auto_scroll = !app.log_auto_scroll;
                    }
                });
            });
        });

    ui.add_space(8.0);

    let latest_id = app.logs.latest_id();
    let has_new_logs = latest_id != app.last_seen_log_id;
    app.last_seen_log_id = latest_id;

    // Dark Developer Console
    egui::Frame::new()
        .fill(BG_INSET)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            egui::ScrollArea::both()
                .id_salt("live_logs_console")
                .stick_to_bottom(app.log_auto_scroll)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    if filtered.is_empty() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(ic::INFO).size(13.0).color(TEXT_MUTED));
                            ui.label(
                                RichText::new("Tidak ada log yang cocok dengan filter.")
                                    .monospace()
                                    .size(11.5)
                                    .color(TEXT_MUTED),
                            );
                        });
                    } else {
                        for entry in &filtered {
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
                                        .size(11.0)
                                        .color(TEXT_MUTED),
                                );
                                egui::Frame::new()
                                    .fill(tint(lvl_color, 22))
                                    .corner_radius(CornerRadius::same(3))
                                    .inner_margin(Margin::symmetric(4, 0))
                                    .show(ui, |ui| {
                                        ui.label(
                                            RichText::new(format!("{:<4}", entry.level.badge()))
                                                .monospace()
                                                .size(10.0)
                                                .strong()
                                                .color(lvl_color),
                                        );
                                    });
                                ui.label(
                                    RichText::new(format!("[{}]", entry.service_name))
                                        .monospace()
                                        .size(11.0)
                                        .color(TEXT_MUTED),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&entry.message)
                                            .monospace()
                                            .size(11.5)
                                            .color(Color32::from_rgb(214, 222, 235)),
                                    )
                                    .selectable(true),
                                );
                            });
                        }

                        if app.log_auto_scroll && has_new_logs {
                            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                        }
                    }
                });
        });
}

fn collect_filtered_text(entries: &[crate::logger::LogEntry]) -> String {
    let mut out = String::new();
    for e in entries {
        out.push_str(&format!(
            "[{}] [{}] [{}] {}\n",
            e.timestamp,
            e.level.badge(),
            e.service_name,
            e.message
        ));
    }
    out
}
