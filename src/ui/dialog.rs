use super::locale::{msg, tr};
use super::{App, Dialog, style::*};
use crate::{
    db,
    preferences::{Accent, Language, Preferences, Theme as ThemeSetting},
    profiles::{self, Profile, TlsMode},
};
use eframe::egui::*;
use std::{
    sync::mpsc::{self, Receiver},
    thread,
};

pub struct Connection {
    profile: Profile,
    password: String,
    port: String,
    connect_only: bool,
    remember: bool,
    password_edited: bool,
    saved_password_unavailable: bool,
    feedback: Option<(String, bool)>,
    testing: Option<Receiver<Result<db::SessionInfo, db::Failure>>>,
}

impl Connection {
    pub fn new(profile: Profile, connect_only: bool, remember_by_default: bool) -> Self {
        let remember = cfg!(windows) && (profile.credential_id.is_some() || remember_by_default);
        let saved_password = profile
            .credential_id
            .as_deref()
            .map(profiles::password)
            .transpose();
        let saved_password_unavailable = saved_password.is_err();
        let password = saved_password.ok().flatten().unwrap_or_default();
        Self {
            port: profile.port.to_string(),
            profile,
            password,
            connect_only,
            remember,
            password_edited: false,
            saved_password_unavailable,
            feedback: None,
            testing: None,
        }
    }

    fn validated(&self) -> Result<Profile, String> {
        let mut profile = self.profile.clone();
        profile.name = profile.name.trim().into();
        profile.host = profile.host.trim().into();
        profile.user = profile.user.trim().into();
        profile.database = profile.database.trim().into();
        profile.port = self
            .port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or_else(|| tr("Enter a port between 1 and 65535.").to_owned())?;
        if profile.host.is_empty() || profile.user.is_empty() {
            return Err(tr("Host and username are required.").into());
        }
        if profile.name.is_empty() {
            profile.name = format!("{} @ {}", profile.user, profile.host);
        }
        Ok(profile)
    }

    fn test(&mut self, ctx: &Context, profile: Profile) {
        let (sender, receiver) = mpsc::channel();
        let password = self.password.clone();
        let ctx = ctx.clone();
        self.feedback = None;
        self.testing = Some(receiver);
        thread::spawn(move || {
            let _ = sender.send(db::test_connection(&profile, password));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        let Some(receiver) = &self.testing else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(db::Failure {
                message: tr("The connection test ended unexpectedly.").into(),
                disconnected: true,
            }),
        };
        self.testing = None;
        self.feedback = Some(match result {
            Ok(info) => (
                msg!(
                    "Connection successful · MySQL {}",
                    "连接成功 · MySQL {}",
                    info.version
                ),
                false,
            ),
            Err(error) => (error.message, true),
        });
    }
}

enum Submit {
    None,
    Dismiss,
    Test,
    Save,
    Connect,
}

pub fn show(ctx: &Context, app: &mut App) {
    let Some(mut dialog) = app.dialog.take() else {
        return;
    };
    let keep = match &mut dialog {
        Dialog::Settings { draft, error, page } => settings(ctx, app, draft, error, page),
        Dialog::Find {
            term,
            match_case,
            missed,
            focus,
        } => find(ctx, app, term, match_case, missed, std::mem::take(focus)),
        Dialog::Shortcuts => shortcuts(ctx),
        Dialog::Connection(form) => connection(ctx, app, form),
        Dialog::Remove(id) => {
            let name = app
                .get_profile(id)
                .map_or(tr("this connection"), |profile| profile.name.as_str());
            match confirm(
                ctx,
                tr("Remove saved connection?"),
                &msg!(
                    "Remove {name} and its saved password from Dockline SQL.",
                    "从 Dockline SQL 中删除 {name} 及其保存的密码。"
                ),
                tr("Remove connection"),
            ) {
                Choice::Yes => {
                    app.remove_profile(id);
                    false
                }
                Choice::No => false,
                Choice::Pending => true,
            }
        }
        Dialog::Close(id) => {
            match confirm(
                ctx,
                tr("Close unsaved query?"),
                tr("Save the SQL before closing to keep your edits."),
                tr("Discard edits"),
            ) {
                Choice::Yes => {
                    app.close_tab(*id);
                    false
                }
                Choice::No => false,
                Choice::Pending => true,
            }
        }
        Dialog::Exit => {
            match confirm(
                ctx,
                tr("Exit Dockline SQL?"),
                tr("Unsaved edits will be discarded and open sessions will close."),
                tr("Exit"),
            ) {
                Choice::Yes => {
                    app.allow_exit = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                    false
                }
                Choice::No => false,
                Choice::Pending => true,
            }
        }
        Dialog::Cell { label, value } => {
            let response = modal("cell detail").show(ctx, |ui| {
                ui.set_width(530.0);
                ui.add(Label::new(text(label.as_str(), 20.0, palette().ink).strong()).truncate());
                let mut read_only = value.as_str();
                ScrollArea::vertical().max_height(330.0).show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut read_only)
                            .font(TextStyle::Monospace)
                            .desired_width(520.0),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let close = button(ui, None, tr("Close"), ButtonKind::Outline).clicked();
                    if button(ui, Some(Icon::Copy), tr("Copy value"), ButtonKind::Ghost).clicked() {
                        ctx.copy_text(value.clone());
                    }
                    close
                })
                .inner
            });
            !(response.inner || response.should_close())
        }
        Dialog::ChooseObject {
            profile,
            name,
            objects,
        } => {
            let response = modal("choose source object").show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(
                    text(
                        msg!("Open source · {name}", "打开源码 · {name}"),
                        20.0,
                        palette().ink,
                    )
                    .strong(),
                );
                ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for object in objects.iter() {
                            if button(
                                ui,
                                Some(object_icon(object.kind)),
                                &format!("{} {}", tr(object.kind.keyword()), object.qualified()),
                                ButtonKind::Ghost,
                            )
                            .clicked()
                            {
                                return Some(object.clone());
                            }
                        }
                        None
                    })
                    .inner
            });
            if let Some(object) = response.inner {
                app.open_object(profile.clone(), object, true);
                false
            } else {
                !response.should_close()
            }
        }
    };
    if keep {
        app.dialog = Some(dialog);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum SettingsPage {
    Appearance,
    Editor,
    Results,
    Connections,
    Export,
}

impl SettingsPage {
    const ALL: [Self; 5] = [
        Self::Appearance,
        Self::Editor,
        Self::Results,
        Self::Connections,
        Self::Export,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Appearance => tr("Appearance"),
            Self::Editor => tr("SQL editor"),
            Self::Results => tr("Results"),
            Self::Connections => tr("Connections"),
            Self::Export => tr("CSV export"),
        }
    }
}

fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &'static str,
    label: &str,
    value: &mut T,
    options: &[T],
    name: impl Fn(T) -> &'static str,
) {
    ComboBox::new(id, label)
        .width(155.0)
        .selected_text(tr(name(*value)))
        .show_ui(ui, |ui| {
            for &option in options {
                ui.selectable_value(value, option, tr(name(option)));
            }
        });
}

fn settings(
    ctx: &Context,
    app: &mut App,
    draft: &mut Preferences,
    error: &mut Option<String>,
    page: &mut SettingsPage,
) -> bool {
    let response = modal("application settings").show(ctx, |ui| {
        ui.set_width((ctx.content_rect().width() - 76.0).clamp(300.0, 510.0));
        ui.label(text(tr("Settings"), 23.0, palette().ink).strong());
        ui.horizontal_wrapped(|ui| {
            for option in SettingsPage::ALL {
                ui.selectable_value(page, option, option.label());
            }
        });
        ui.separator();
        let max_height = (ctx.content_rect().height() - 180.0).clamp(125.0, 410.0);
        ScrollArea::vertical()
            .id_salt(("settings page", *page as u8))
            .max_height(max_height)
            .show(ui, |ui| match page {
                SettingsPage::Appearance => {
                    choice(
                        ui,
                        "language",
                        tr("Language"),
                        &mut draft.language,
                        &Language::ALL,
                        Language::label,
                    );
                    choice(
                        ui,
                        "theme",
                        tr("Theme"),
                        &mut draft.theme,
                        &ThemeSetting::ALL,
                        ThemeSetting::label,
                    );
                    choice(
                        ui,
                        "accent",
                        tr("Accent color"),
                        &mut draft.accent,
                        &Accent::ALL,
                        Accent::label,
                    );
                    ui.add(
                        Slider::new(&mut draft.zoom, 75..=175)
                            .suffix("%")
                            .text(tr("Interface zoom")),
                    );
                    ui.checkbox(&mut draft.sidebar, tr("Show connections sidebar"));
                    ui.checkbox(&mut draft.status_bar, tr("Show status bar"));
                }
                SettingsPage::Editor => {
                    ui.add(Slider::new(&mut draft.editor.font_size, 10..=28).text(tr("Font size")));
                    ui.checkbox(&mut draft.editor.line_numbers, tr("Show line numbers"));
                    ui.checkbox(&mut draft.editor.wrap, tr("Soft wrap long lines"));
                    ui.checkbox(&mut draft.editor.syntax_colors, tr("Highlight SQL syntax"));
                    ui.checkbox(
                        &mut draft.editor.completion,
                        tr("Show suggestions while typing"),
                    );
                    ui.checkbox(
                        &mut draft.editor.syntax_check,
                        tr("Check SQL syntax while editing"),
                    );
                }
                SettingsPage::Results => {
                    Grid::new("result limits")
                        .num_columns(2)
                        .spacing(vec2(14.0, 5.0))
                        .show(ui, |ui| {
                            for (label, value, range) in [
                                (
                                    tr("Maximum rows retained per result"),
                                    &mut draft.results.query_rows,
                                    1..=10_000,
                                ),
                                (
                                    tr("Data preview rows"),
                                    &mut draft.results.preview_rows,
                                    1..=5_000,
                                ),
                                (
                                    tr("Query history entries (0 disables history)"),
                                    &mut draft.history_limit,
                                    0..=500,
                                ),
                            ] {
                                ui.label(label);
                                ui.add(DragValue::new(value).range(range));
                                ui.end_row();
                            }
                        });
                    ui.add(
                        Slider::new(&mut draft.results.default_height, 25..=75)
                            .suffix("%")
                            .text(tr("Default result pane height")),
                    );
                    ui.add(
                        Slider::new(&mut draft.results.font_size, 10..=24)
                            .text(tr("Result font size")),
                    );
                    let minimum = 22.max(draft.results.font_size + 7);
                    ui.add(
                        Slider::new(&mut draft.results.row_height, minimum..=48)
                            .text(tr("Result row height")),
                    );
                    ui.checkbox(&mut draft.results.stripes, tr("Shade alternating rows"));
                    ui.checkbox(
                        &mut draft.results.column_lines,
                        tr("Show vertical grid lines"),
                    );
                    ui.checkbox(
                        &mut draft.results.copy_headers,
                        tr("Include column names when copying cells"),
                    );
                }
                SettingsPage::Connections => {
                    choice(
                        ui,
                        "default tls",
                        tr("TLS for new connections"),
                        &mut draft.default_tls,
                        &TlsMode::ALL,
                        TlsMode::label,
                    );
                    ui.checkbox(
                        &mut draft.system_schemas,
                        tr("Show system schemas in the sidebar"),
                    );
                    if cfg!(windows) {
                        ui.checkbox(
                            &mut draft.remember_password,
                            tr("Remember passwords by default for new connections"),
                        );
                    }
                }
                SettingsPage::Export => {
                    ui.checkbox(
                        &mut draft.results.csv_bom,
                        tr("Write a UTF-8 BOM for Excel"),
                    );
                    ui.checkbox(
                        &mut draft.results.csv_null_literal,
                        tr("Write SQL NULL as NULL text"),
                    );
                }
            });
        if let Some(error) = error.as_ref() {
            ui.label(text(error, 13.0, palette().error));
        }
        ui.separator();
        ui.horizontal(|ui| {
            if button(ui, None, tr("Restore defaults"), ButtonKind::Ghost).clicked() {
                *draft = Preferences::default();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, None, tr("Save"), ButtonKind::Primary).clicked() {
                    Submit::Save
                } else if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                    Submit::Dismiss
                } else {
                    Submit::None
                }
            })
            .inner
        })
        .inner
    });
    if response.should_close() || matches!(response.inner, Submit::Dismiss) {
        return false;
    }
    if matches!(response.inner, Submit::Save) {
        match app.save_settings(ctx, draft.clone()) {
            Ok(()) => {
                app.notice(tr("Settings saved"), false);
                return false;
            }
            Err(message) => {
                *error = Some(msg!(
                    "Could not save settings: {message}",
                    "无法保存设置：{message}"
                ))
            }
        }
    }
    true
}

fn find(
    ctx: &Context,
    app: &mut App,
    term: &mut String,
    match_case: &mut bool,
    missed: &mut bool,
    focus: bool,
) -> bool {
    let response = modal("find in query").show(ctx, |ui| {
        ui.set_width(390.0);
        ui.label(text(tr("Find in SQL"), 20.0, palette().ink).strong());
        let input = ui.add(
            TextEdit::singleline(term)
                .hint_text(tr("Search text"))
                .desired_width(f32::INFINITY),
        );
        if focus {
            input.request_focus();
        }
        let case_changed = ui.checkbox(match_case, tr("Match case")).changed();
        if input.changed() || case_changed {
            *missed = false;
        }
        if *missed {
            ui.label(text(tr("No matches"), 13.0, palette().error));
        }
        let enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_enabled_ui(!term.is_empty(), |ui| {
                    button(ui, None, tr("Find next"), ButtonKind::Primary)
                })
                .inner
                .clicked()
                || (enter && !term.is_empty())
            {
                Submit::Save
            } else if button(ui, None, tr("Close"), ButtonKind::Ghost).clicked() {
                Submit::Dismiss
            } else {
                Submit::None
            }
        })
        .inner
    });
    if response.should_close() || matches!(response.inner, Submit::Dismiss) {
        return false;
    }
    if matches!(response.inner, Submit::Save) {
        app.last_find = term.clone();
        app.find_match_case = *match_case;
        let tab = app.active;
        *missed = !app
            .active_query()
            .is_some_and(|query| super::editor::find(ctx, tab, query, term, *match_case));
        return *missed;
    }
    true
}

fn shortcuts(ctx: &Context) -> bool {
    let response = modal("keyboard shortcuts").show(ctx, |ui| {
        ui.set_width(405.0);
        ui.label(text(tr("Keyboard shortcuts"), 21.0, palette().ink).strong());
        Grid::new("shortcut list")
            .num_columns(2)
            .striped(true)
            .spacing(vec2(24.0, 5.0))
            .show(ui, |ui| {
                for (label, key) in [
                    (tr("New query"), "Ctrl+T"),
                    (tr("Open SQL"), "Ctrl+O"),
                    (tr("Save SQL"), "Ctrl+S"),
                    (tr("Run SQL"), "Ctrl+Enter"),
                    (tr("Format SQL"), "Ctrl+Shift+F"),
                    (tr("Complete SQL"), "Ctrl+Space"),
                    (tr("Find in SQL"), "Ctrl+F"),
                    (tr("View object source"), tr("Ctrl+Click")),
                    (tr("Copy selection"), "Ctrl+C"),
                    (tr("Settings"), "Ctrl+,"),
                ] {
                    ui.label(label);
                    ui.label(text(key, 12.0, palette().muted).monospace());
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            button(ui, None, tr("Close"), ButtonKind::Outline).clicked()
        })
        .inner
    });
    !(response.inner || response.should_close())
}

fn connection(ctx: &Context, app: &mut App, form: &mut Connection) -> bool {
    form.poll();
    let existing = app.get_profile(&form.profile.id).is_some();
    let active = app.sessions.contains_key(&form.profile.id);
    let response = modal("connection form").show(ctx, |ui| {
        ui.set_width(460.0);
        ui.horizontal(|ui| {
            icon(ui, Icon::Database, 23.0, palette().accent);
            let title = if form.connect_only {
                tr("Connect to MySQL")
            } else if existing {
                tr("Edit connection")
            } else {
                tr("New MySQL connection")
            };
            ui.label(text(title, 23.0, palette().ink).strong());
        });
        ui.add_space(4.0);
        if active {
            ui.label(text(tr("Saved changes take effect on the next connection."), 13.0, palette().muted));
        }
        if form.connect_only {
            ui.label(text(
                format!(
                    "{} · {}@{}:{}",
                    form.profile.name, form.profile.user, form.profile.host, form.profile.port
                ),
                13.0,
                palette().muted,
            ));
            ui.add_space(7.0);
        }
        let changed = ui
            .add_enabled_ui(form.testing.is_none(), |ui| {
                let mut changed = false;
                Grid::new("connection fields")
                    .num_columns(2)
                    .spacing(vec2(18.0, 8.0))
                    .show(ui, |ui| {
                        if !form.connect_only {
                            changed |= field(
                                ui,
                                tr("Name"),
                                &mut form.profile.name,
                                tr("e.g. Local MySQL"),
                                false,
                            );
                            ui.end_row();
                            changed |=
                                field(ui, tr("Host"), &mut form.profile.host, tr("Hostname or IP"), false);
                            ui.end_row();
                            changed |= field(ui, tr("Port"), &mut form.port, "3306", false);
                            ui.end_row();
                            changed |=
                                field(ui, tr("Username"), &mut form.profile.user, tr("MySQL user"), false);
                            ui.end_row();
                        }
                        let password_changed = field(ui, tr("Password"), &mut form.password, tr("Enter password"), true);
                        form.password_edited |= password_changed;
                        changed |= password_changed;
                        ui.end_row();
                        if cfg!(windows) {
                            ui.label("");
                            changed |= ui.checkbox(&mut form.remember, tr("Remember password"))
                                .on_hover_text(tr("Stored in Windows Credential Manager or encrypted for this Windows account.")).changed();
                            ui.end_row();
                        }
                        if !form.connect_only {
                            changed |= field(
                                ui,
                                tr("Default schema"),
                                &mut form.profile.database,
                                tr("Optional"),
                                false,
                            );
                            ui.end_row();
                            ui.label(text(tr("Encryption"), 13.0, palette().ink));
                            let mut tls_mode = form.profile.tls_mode();
                            ComboBox::from_id_salt("TLS mode")
                                .width(183.0)
                                .selected_text(tr(tls_mode.label()))
                                .show_ui(ui, |ui| {
                                    for mode in TlsMode::ALL {
                                        if ui
                                            .selectable_value(&mut tls_mode, mode, tr(mode.label()))
                                            .changed()
                                        {
                                            form.profile.set_tls_mode(mode);
                                            changed = true;
                                        }
                                    }
                                });
                            ui.end_row();
                            if tls_mode == TlsMode::Required {
                                ui.label("");
                                ui.label(text(
                                    tr("Encrypted connection with an unverified server certificate."),
                                    12.0,
                                    palette().muted,
                                ));
                                ui.end_row();
                            }
                            if tls_mode.verifies_certificate() {
                                ui.label(text(tr("CA certificate"), 13.0, palette().ink));
                                ui.horizontal(|ui| {
                                    if button(
                                        ui,
                                        Some(Icon::Open),
                                        tr("Choose PEM…"),
                                        ButtonKind::Outline,
                                    )
                                    .clicked()
                                        && let Some(path) = rfd::FileDialog::new()
                                            .add_filter(tr("Certificate"), &["pem", "crt", "cer"])
                                            .pick_file()
                                    {
                                        form.profile.ca_file = Some(path);
                                        changed = true;
                                    }
                                    if let Some(path) = &form.profile.ca_file {
                                        ui.add_sized(
                                            [130.0, 28.0],
                                            Label::new(text(
                                                path.file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy(),
                                                12.0,
                                                palette().muted,
                                            ))
                                            .truncate(),
                                        )
                                        .on_hover_text(path.display().to_string());
                                        if button(ui, Some(Icon::Close), "", ButtonKind::Ghost)
                                            .on_hover_text(tr("Use built-in public CAs"))
                                            .clicked()
                                        {
                                            form.profile.ca_file = None;
                                            changed = true;
                                        }
                                    } else {
                                        ui.label(text(tr("Built-in public CAs"), 12.0, palette().muted));
                                    }
                                });
                                ui.end_row();
                            }
                        }
                    });
                changed
            })
            .inner;
        if changed {
            form.feedback = None;
        }
        if form.saved_password_unavailable && !form.password_edited {
            ui.label(text(tr("Windows could not read the saved password. Enter it again to reconnect."), 12.0, palette().error));
        }
        ui.add_space(6.0);
        if let Some((message, error)) = &form.feedback {
            frame(
                if *error {
                    palette().error_bg
                } else {
                    palette().soft
                },
                10,
                6,
            )
            .corner_radius(5)
            .show(ui, |ui| {
                ui.set_max_width(425.0);
                ui.add(
                    Label::new(text(
                        message.as_str(),
                        13.0,
                        if *error { palette().error } else { palette().accent },
                    ))
                    .wrap(),
                );
            });
            ui.add_space(6.0);
        }
        ui.horizontal(|ui| {
            let mut submit = Submit::None;
            if form.testing.is_some() {
                ui.spinner();
                ui.label(text(tr("Testing…"), 13.0, palette().muted));
            } else if button(ui, Some(Icon::Link), tr("Test connection"), ButtonKind::Outline).clicked()
            {
                submit = Submit::Test;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(form.testing.is_none(), |ui| {
                    if active {
                        if button(ui, None, tr("Save changes"), ButtonKind::Primary).clicked() {
                            submit = Submit::Save;
                        }
                    } else {
                        let label = if form.connect_only { tr("Connect") } else { tr("Save & connect") };
                        if button(ui, None, label, ButtonKind::Primary).clicked() {
                            submit = Submit::Connect;
                        }
                        if !form.connect_only && button(ui, None, tr("Save"), ButtonKind::Outline).clicked() {
                            submit = Submit::Save;
                        }
                    }
                });
                if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                    submit = Submit::Dismiss;
                }
            });
            submit
        })
        .inner
    });
    if matches!(response.inner, Submit::Dismiss) || response.should_close() {
        return false;
    }
    if matches!(response.inner, Submit::None) {
        return true;
    }
    match form.validated() {
        Err(error) => form.feedback = Some((error, true)),
        Ok(_)
            if form.saved_password_unavailable
                && !form.password_edited
                && !matches!(response.inner, Submit::Save) =>
        {
            form.feedback = Some((tr("Enter the password to continue.").into(), true));
        }
        Ok(profile) => match response.inner {
            Submit::Test => form.test(ctx, profile),
            Submit::Connect | Submit::Save => {
                let saved =
                    if form.connect_only && !form.remember && profile.credential_id.is_none() {
                        Ok(profile)
                    } else {
                        let password = (form.password_edited || profile.credential_id.is_none())
                            .then_some(form.password.as_str());
                        app.save_profile(profile, password, form.remember)
                    };
                match saved {
                    Ok(profile) => {
                        if matches!(response.inner, Submit::Connect) {
                            app.connect(ctx, profile, std::mem::take(&mut form.password));
                        } else {
                            let saved = if profile.credential_id.is_some() {
                                tr("Connection and password saved")
                            } else {
                                tr("Connection saved")
                            };
                            app.notice(format!("{saved} · {}", profile.name), false);
                        }
                        return false;
                    }
                    Err(error) => {
                        form.feedback = Some((
                            msg!(
                                "Could not save connection: {error}",
                                "无法保存连接：{error}"
                            ),
                            true,
                        ))
                    }
                }
            }
            _ => {}
        },
    }
    true
}

fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, password: bool) -> bool {
    let label = ui.label(text(label, 13.0, palette().ink));
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .password(password)
            .desired_width(310.0),
    )
    .labelled_by(label.id)
    .changed()
}

enum Choice {
    Pending,
    Yes,
    No,
}

fn confirm(ctx: &Context, title: &str, description: &str, verb: &str) -> Choice {
    let response = modal("confirmation").show(ctx, |ui| {
        ui.set_width(400.0);
        ui.label(text(title, 22.0, palette().ink).strong());
        ui.label(text(description, 14.0, palette().muted));
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, None, verb, ButtonKind::Primary).clicked() {
                Choice::Yes
            } else if button(ui, None, tr("Cancel"), ButtonKind::Outline).clicked() {
                Choice::No
            } else {
                Choice::Pending
            }
        })
        .inner
    });
    if response.should_close() {
        Choice::No
    } else {
        response.inner
    }
}
