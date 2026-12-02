use super::locale::{msg, tr};
use super::{Action, Load, Session, style::*};
use crate::{db, profiles::Profile};
use eframe::egui::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum AccountFilter {
    #[default]
    All,
    Users,
    Roles,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum PrivilegeScope {
    #[default]
    Global,
    Schema,
    Table,
}

#[derive(Clone, Debug)]
enum CreateDraft {
    User {
        user: String,
        host: String,
        password: String,
        plugin: String,
        locked: bool,
    },
    Role {
        name: String,
        host: String,
    },
}

const PRIVILEGES: &[&str] = &[
    "ALL PRIVILEGES",
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "CREATE",
    "ALTER",
    "DROP",
    "INDEX",
    "REFERENCES",
    "CREATE VIEW",
    "SHOW VIEW",
    "CREATE ROUTINE",
    "ALTER ROUTINE",
    "EXECUTE",
    "TRIGGER",
    "EVENT",
    "LOCK TABLES",
    "CREATE TEMPORARY TABLES",
];

const AUTH_PLUGINS: &[(&str, &str)] = &[
    ("", "Server default"),
    ("caching_sha2_password", "caching_sha2_password"),
    ("mysql_native_password", "mysql_native_password"),
];

pub(super) struct UsersView {
    pub data: Load<db::UsersSnapshot>,
    pub loading: bool,
    filter_kind: AccountFilter,
    search: String,
    pub selected: Option<(String, String)>,
    pub grants: Option<Load<Vec<String>>>,
    create_draft: Option<CreateDraft>,
    change_password: Option<(String, String)>, // (new_password, plugin)
    confirm_drop: Option<(String, String, bool)>,
    priv_scope: PrivilegeScope,
    priv_schema: String,
    priv_table: String,
    priv_selected: BTreeSet<&'static str>,
    priv_grant_option: bool,
    role_pick: Option<(String, String)>,
    role_with_admin: bool,
}

impl UsersView {
    pub(super) fn new() -> Self {
        let mut priv_selected = BTreeSet::new();
        priv_selected.insert("SELECT");
        Self {
            data: Load::Loading,
            loading: true,
            filter_kind: AccountFilter::All,
            search: String::new(),
            selected: None,
            grants: None,
            create_draft: None,
            change_password: None,
            confirm_drop: None,
            priv_scope: PrivilegeScope::Schema,
            priv_schema: String::new(),
            priv_table: String::new(),
            priv_selected,
            priv_grant_option: false,
            role_pick: None,
            role_with_admin: false,
        }
    }

    pub(super) fn apply_users(&mut self, result: Result<db::UsersSnapshot, db::Failure>) {
        self.loading = false;
        if let Ok(snap) = &result
            && let Some(sel) = &self.selected
            && !snap
                .accounts
                .iter()
                .any(|a| a.user == sel.0 && a.host == sel.1)
        {
            self.selected = None;
            self.grants = None;
        }
        self.data = result.into();
    }

    pub(super) fn apply_grants(
        &mut self,
        user: &str,
        host: &str,
        result: Result<Vec<String>, db::Failure>,
    ) {
        if self
            .selected
            .as_ref()
            .is_some_and(|(u, h)| u == user && h == host)
        {
            self.grants = Some(result.into());
        }
    }
}

pub(super) fn show(
    ui: &mut Ui,
    tab_id: u64,
    view: &mut UsersView,
    profile: Option<&Profile>,
    session: Option<&Session>,
    actions: &mut Vec<Action>,
) {
    let online = session.is_some_and(|s| s.info.is_some());
    let read_only = profile.is_some_and(|p| p.read_only);
    let supports_roles = matches!(&view.data, Load::Ready(s) if s.supports_roles);
    let schemas: Vec<String> = session
        .and_then(|s| match &s.schemas {
            Load::Ready(list) => Some(list.clone()),
            _ => None,
        })
        .unwrap_or_default();

    // Header bar.
    let header_rect = ui.allocate_space(vec2(ui.available_width(), 40.0)).1;
    let painter = ui.painter_at(header_rect);
    painter.rect_filled(header_rect, 0, palette().canvas);
    painter.hline(
        header_rect.x_range(),
        header_rect.bottom() - 0.5,
        Stroke::new(1.0_f32, palette().border),
    );
    let mut header_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("users header", tab_id))
            .max_rect(header_rect.shrink2(vec2(12.0, 4.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    header_ui.spacing_mut().item_spacing.x = 8.0;
    icon(&mut header_ui, Icon::Users, 16.0, palette().accent);
    header_ui.label(text(tr("Users & roles"), 14.0, palette().ink).strong());
    if let Some(profile) = profile {
        let env_col = env_color(profile.environment).unwrap_or(palette().accent);
        dot(
            &mut header_ui,
            if online { env_col } else { palette().muted },
        );
        header_ui.label(text(&profile.name, 12.5, palette().muted));
        if profile.read_only {
            pill(
                &mut header_ui,
                tr("Read-only"),
                palette().soft,
                palette().muted,
            );
        }
    }

    header_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui
            .add_enabled_ui(online && !view.loading, |ui| {
                button(ui, Some(Icon::Refresh), tr("Refresh"), ButtonKind::Outline)
            })
            .inner
            .clicked()
        {
            view.loading = true;
            actions.push(Action::RefreshUsers(tab_id));
        }
        if supports_roles
            && ui
                .add_enabled_ui(online && !read_only, |ui| {
                    button(ui, Some(Icon::Plus), tr("New role"), ButtonKind::Outline)
                })
                .inner
                .clicked()
        {
            view.create_draft = Some(CreateDraft::Role {
                name: String::new(),
                host: "%".into(),
            });
        }
        if ui
            .add_enabled_ui(online && !read_only, |ui| {
                button(ui, Some(Icon::Plus), tr("New user"), ButtonKind::Primary)
            })
            .inner
            .clicked()
        {
            view.create_draft = Some(CreateDraft::User {
                user: String::new(),
                host: "%".into(),
                password: String::new(),
                plugin: String::new(),
                locked: false,
            });
        }
        if view.loading {
            ui.add(Spinner::new().size(13.0).color(palette().accent));
        }
    });

    if !online {
        empty(
            ui,
            Icon::Users,
            tr("Connection is offline"),
            tr("Reconnect to this server to manage users and roles."),
        );
        return;
    }

    let snapshot = match &view.data {
        Load::Loading => {
            ui.centered_and_justified(|ui| {
                ui.horizontal(|ui| {
                    ui.add(Spinner::new().size(16.0).color(palette().accent));
                    ui.label(text(tr("Loading users and roles…"), 13.0, palette().muted));
                });
            });
            return;
        }
        Load::Error(err) => {
            empty(ui, Icon::Users, tr("Could not load MySQL accounts"), err);
            return;
        }
        Load::Ready(snap) => snap.clone(),
    };

    // Split into left account directory and right management workspace.
    let total_rect = ui.available_rect_before_wrap();
    let left_w = (total_rect.width() * 0.30).clamp(230.0, 320.0);
    let left_rect = Rect::from_min_size(total_rect.min, vec2(left_w, total_rect.height()));
    let right_rect = Rect::from_min_max(
        pos2(left_rect.right() + 1.0, total_rect.top()),
        total_rect.max,
    );
    ui.painter().vline(
        left_rect.right() + 0.5,
        total_rect.y_range(),
        Stroke::new(1.0_f32, palette().border),
    );
    ui.allocate_space(total_rect.size());

    // Left panel: filter + account list.
    let mut left_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("users left", tab_id))
            .max_rect(left_rect),
    );
    left_ui.set_clip_rect(left_ui.clip_rect().intersect(left_rect));
    let total_users = snapshot.accounts.iter().filter(|a| !a.is_role).count();
    let total_roles = snapshot.accounts.iter().filter(|a| a.is_role).count();

    frame(palette().canvas, 10, 8).show(&mut left_ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.selectable_value(
                &mut view.filter_kind,
                AccountFilter::All,
                msg!("All ({})", "全部 ({})", snapshot.accounts.len()),
            );
            ui.selectable_value(
                &mut view.filter_kind,
                AccountFilter::Users,
                msg!("Users ({total_users})", "用户 ({total_users})"),
            );
            if snapshot.supports_roles {
                ui.selectable_value(
                    &mut view.filter_kind,
                    AccountFilter::Roles,
                    msg!("Roles ({total_roles})", "角色 ({total_roles})"),
                );
            }
        });
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut view.search)
                    .hint_text(tr("Search user or host…"))
                    .desired_width((left_w - 46.0).max(120.0)),
            );
            if !view.search.is_empty()
                && button(ui, Some(Icon::Close), "", ButtonKind::Ghost).clicked()
            {
                view.search.clear();
            }
        });
    });

    let needle = view.search.trim().to_ascii_lowercase();
    ScrollArea::vertical()
        .id_salt(("users list", tab_id))
        .auto_shrink([false, false])
        .show(&mut left_ui, |ui| {
            frame(palette().surface, 6, 4).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for acc in &snapshot.accounts {
                    match view.filter_kind {
                        AccountFilter::All => {}
                        AccountFilter::Users if acc.is_role => continue,
                        AccountFilter::Roles if !acc.is_role => continue,
                        _ => {}
                    }
                    let label = format!("{}@{}", acc.user, acc.host);
                    if !needle.is_empty()
                        && !label.to_ascii_lowercase().contains(&needle)
                        && !acc.plugin.to_ascii_lowercase().contains(&needle)
                    {
                        continue;
                    }
                    let selected = view
                        .selected
                        .as_ref()
                        .is_some_and(|(u, h)| u == &acc.user && h == &acc.host);
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                    let fill = if selected {
                        palette().selection
                    } else if resp.hovered() {
                        palette().soft
                    } else {
                        Color32::TRANSPARENT
                    };
                    let p = ui.painter_at(rect);
                    if fill != Color32::TRANSPARENT {
                        p.rect_filled(rect, 5, fill);
                    }
                    if selected {
                        p.rect_filled(
                            Rect::from_min_size(
                                rect.min + vec2(0.0, 6.0),
                                vec2(3.0, rect.height() - 12.0),
                            ),
                            1,
                            palette().accent,
                        );
                    }
                    let badge_col = if acc.is_role {
                        rgb(0x7C3AED)
                    } else if acc.locked {
                        palette().muted
                    } else {
                        palette().accent
                    };
                    Icon::Users.paint(
                        &p,
                        pos2(rect.left() + 18.0, rect.center().y),
                        13.5,
                        badge_col,
                    );

                    let clip = Rect::from_min_max(
                        pos2(rect.left() + 32.0, rect.top()),
                        pos2(rect.right() - 8.0, rect.bottom()),
                    );
                    let cp = p.with_clip_rect(clip.intersect(ui.clip_rect()));
                    cp.text(
                        pos2(rect.left() + 32.0, rect.top() + 7.0),
                        Align2::LEFT_TOP,
                        &label,
                        FontId::monospace(12.5),
                        palette().ink,
                    );
                    let tag = if acc.is_role {
                        tr("Role")
                    } else if acc.locked {
                        tr("Locked")
                    } else if !acc.plugin.is_empty() {
                        acc.plugin.as_str()
                    } else {
                        tr("User")
                    };
                    cp.text(
                        pos2(rect.left() + 32.0, rect.top() + 23.0),
                        Align2::LEFT_TOP,
                        tag,
                        FontId::proportional(11.0),
                        if acc.is_role {
                            rgb(0x7C3AED)
                        } else {
                            palette().muted
                        },
                    );
                    if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        view.selected = Some((acc.user.clone(), acc.host.clone()));
                        view.grants = Some(Load::Loading);
                        view.change_password = None;
                        view.confirm_drop = None;
                        view.create_draft = None;
                        actions.push(Action::LoadAccountGrants {
                            tab: tab_id,
                            user: acc.user.clone(),
                            host: acc.host.clone(),
                        });
                    }
                }
            });
        });

    // Right panel: create form OR selected account details & privilege editor.
    let mut right_ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("users right", tab_id))
            .max_rect(right_rect),
    );
    right_ui.set_clip_rect(right_ui.clip_rect().intersect(right_rect));

    ScrollArea::vertical()
        .id_salt(("users detail scroll", tab_id))
        .auto_shrink([false, false])
        .show(&mut right_ui, |ui| {
            frame(palette().surface, 16, 14).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;

                // Creation panel (if open).
                if let Some(mut draft) = view.create_draft.clone() {
                    let mut keep = true;
                    user_card(
                        ui,
                        match &draft {
                            CreateDraft::User { .. } => tr("Create new MySQL user"),
                            CreateDraft::Role { .. } => tr("Create new MySQL role"),
                        },
                        |ui| {
                            match &mut draft {
                                CreateDraft::User {
                                    user,
                                    host,
                                    password,
                                    plugin,
                                    locked,
                                } => {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(text(tr("Username"), 12.0, palette().muted));
                                        ui.add(
                                            TextEdit::singleline(user)
                                                .hint_text("app_user")
                                                .desired_width(150.0),
                                        );
                                        ui.label(text(tr("Host"), 12.0, palette().muted));
                                        ui.add(
                                            TextEdit::singleline(host)
                                                .hint_text("%")
                                                .desired_width(120.0),
                                        );
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(text(tr("Password"), 12.0, palette().muted));
                                        ui.add(
                                            TextEdit::singleline(password)
                                                .password(true)
                                                .desired_width(180.0),
                                        );
                                        ui.label(text(tr("Auth plugin"), 12.0, palette().muted));
                                        let plugin_label = AUTH_PLUGINS
                                            .iter()
                                            .find(|(id, _)| id == plugin)
                                            .map_or(plugin.as_str(), |(_, lbl)| tr(lbl));
                                        ComboBox::from_id_salt(("create_user_plugin", tab_id))
                                            .width(170.0)
                                            .selected_text(plugin_label)
                                            .show_ui(ui, |ui| {
                                                for &(id, lbl) in AUTH_PLUGINS {
                                                    ui.selectable_value(
                                                        plugin,
                                                        id.to_owned(),
                                                        tr(lbl),
                                                    );
                                                }
                                            });
                                        ui.checkbox(locked, tr("Create locked"));
                                    });
                                    let preview = db::build_create_user_sql(
                                        user,
                                        host,
                                        if password.is_empty() { "" } else { "••••••" },
                                        plugin,
                                        *locked,
                                    );
                                    if let Ok(p) = preview {
                                        ui.label(
                                            RichText::new(format!("{p};"))
                                                .font(results_font_id(ui.ctx(), 11.5))
                                                .color(palette().muted),
                                        );
                                    }
                                    ui.horizontal(|ui| {
                                        let ready = !user.trim().is_empty() && !read_only;
                                        if ui
                                            .add_enabled_ui(ready, |ui| {
                                                button(ui, None, tr("Create user"), ButtonKind::Primary)
                                            })
                                            .inner
                                            .clicked()
                                            && let Ok(sql) = db::build_create_user_sql(
                                                user, host, password, plugin, *locked,
                                            )
                                        {
                                            let target_host = if host.trim().is_empty() {
                                                "%".to_owned()
                                            } else {
                                                host.trim().to_owned()
                                            };
                                            let u_name = user.trim().to_owned();
                                            actions.push(Action::RunAccountSql {
                                                tab: tab_id,
                                                sql,
                                                summary: msg!(
                                                    "Created user '{u_name}'@'{target_host}'",
                                                    "已创建用户 '{u_name}'@'{target_host}'"
                                                ),
                                                reload_users: true,
                                                reload_grants_for: Some((u_name.clone(), target_host.clone())),
                                            });
                                            view.selected = Some((u_name, target_host));
                                            keep = false;
                                        }
                                        if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                                            keep = false;
                                        }
                                    });
                                }
                                CreateDraft::Role { name, host } => {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(text(tr("Role name"), 12.0, palette().muted));
                                        ui.add(
                                            TextEdit::singleline(name)
                                                .hint_text("app_readonly")
                                                .desired_width(170.0),
                                        );
                                        ui.label(text(tr("Host"), 12.0, palette().muted));
                                        ui.add(
                                            TextEdit::singleline(host)
                                                .hint_text("%")
                                                .desired_width(120.0),
                                        );
                                    });
                                    if let Ok(p) = db::build_create_role_sql(name, host) {
                                        ui.label(
                                            RichText::new(format!("{p};"))
                                                .font(results_font_id(ui.ctx(), 11.5))
                                                .color(palette().muted),
                                        );
                                    }
                                    ui.horizontal(|ui| {
                                        let ready = !name.trim().is_empty() && !read_only;
                                        if ui
                                            .add_enabled_ui(ready, |ui| {
                                                button(ui, None, tr("Create role"), ButtonKind::Primary)
                                            })
                                            .inner
                                            .clicked()
                                            && let Ok(sql) = db::build_create_role_sql(name, host)
                                        {
                                            let target_host = if host.trim().is_empty() {
                                                "%".to_owned()
                                            } else {
                                                host.trim().to_owned()
                                            };
                                            let r_name = name.trim().to_owned();
                                            actions.push(Action::RunAccountSql {
                                                tab: tab_id,
                                                sql,
                                                summary: msg!(
                                                    "Created role '{r_name}'@'{target_host}'",
                                                    "已创建角色 '{r_name}'@'{target_host}'"
                                                ),
                                                reload_users: true,
                                                reload_grants_for: Some((r_name.clone(), target_host.clone())),
                                            });
                                            view.selected = Some((r_name, target_host));
                                            keep = false;
                                        }
                                        if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                                            keep = false;
                                        }
                                    });
                                }
                            }
                        },
                    );
                    view.create_draft = keep.then_some(draft);
                }

                let Some((sel_user, sel_host)) = view.selected.clone() else {
                    if view.create_draft.is_none() {
                        empty(
                            ui,
                            Icon::Users,
                            tr("Select a user or role"),
                            tr("Choose an account on the left to inspect grants, manage roles, or modify privileges."),
                        );
                    }
                    return;
                };

                let Some(acc) = snapshot
                    .accounts
                    .iter()
                    .find(|a| a.user == sel_user && a.host == sel_host)
                    .cloned()
                else {
                    return;
                };

                // 1. Account Overview & Management Card.
                user_card(ui, &format!("'{}'@'{}'", acc.user, acc.host), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        pill(
                            ui,
                            if acc.is_role { tr("Role") } else { tr("User") },
                            palette().soft,
                            if acc.is_role {
                                rgb(0x7C3AED)
                            } else {
                                palette().accent
                            },
                        );
                        pill(
                            ui,
                            if acc.locked { tr("Locked") } else { tr("Active") },
                            if acc.locked {
                                palette().error_bg
                            } else {
                                palette().canvas
                            },
                            if acc.locked {
                                palette().error
                            } else {
                                palette().success
                            },
                        );
                        if !acc.plugin.is_empty() {
                            pill(ui, &acc.plugin, palette().canvas, palette().muted);
                        }
                        if acc.password_expired {
                            pill(ui, tr("Password expired"), palette().warn_bg, rgb(0xB45309));
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if !acc.is_role
                            && ui
                                .add_enabled_ui(!read_only, |ui| {
                                    button(ui, None, tr("Change password…"), ButtonKind::Outline)
                                })
                                .inner
                                .clicked()
                        {
                            view.change_password = Some((String::new(), acc.plugin.clone()));
                        }
                        let lock_label = if acc.locked {
                            tr("Unlock account")
                        } else {
                            tr("Lock account")
                        };
                        if !acc.is_role
                            && ui
                                .add_enabled_ui(!read_only, |ui| {
                                    button(ui, None, lock_label, ButtonKind::Outline)
                                })
                                .inner
                                .clicked()
                        {
                            let sql = db::build_alter_user_lock_sql(&acc.user, &acc.host, !acc.locked);
                            actions.push(Action::RunAccountSql {
                                tab: tab_id,
                                sql,
                                summary: if acc.locked {
                                    msg!("Unlocked '{}'@'{}'", "已解锁 '{}'@'{}'", acc.user, acc.host)
                                } else {
                                    msg!("Locked '{}'@'{}'", "已锁定 '{}'@'{}'", acc.user, acc.host)
                                },
                                reload_users: true,
                                reload_grants_for: None,
                            });
                        }
                        if ui
                            .add_enabled_ui(!read_only, |ui| {
                                button(
                                    ui,
                                    Some(Icon::Close),
                                    if acc.is_role {
                                        tr("Drop role")
                                    } else {
                                        tr("Drop user")
                                    },
                                    ButtonKind::Outline,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            view.confirm_drop =
                                Some((acc.user.clone(), acc.host.clone(), acc.is_role));
                        }
                    });

                    // Inline password change form.
                    if let Some((mut pwd, mut plug)) = view.change_password.clone() {
                        let mut keep_pwd = true;
                        ui.add_space(6.0);
                        frame(palette().surface, 10, 8)
                            .corner_radius(6)
                            .stroke(Stroke::new(1.0_f32, palette().border))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(text(tr("New password"), 12.0, palette().muted));
                                    ui.add(
                                        TextEdit::singleline(&mut pwd)
                                            .password(true)
                                            .desired_width(180.0),
                                    );
                                    let plug_label = AUTH_PLUGINS
                                        .iter()
                                        .find(|(id, _)| id == &plug)
                                        .map_or(plug.as_str(), |(_, lbl)| tr(lbl));
                                    ComboBox::from_id_salt(("alter_pwd_plugin", tab_id))
                                        .width(170.0)
                                        .selected_text(plug_label)
                                        .show_ui(ui, |ui| {
                                            for &(id, lbl) in AUTH_PLUGINS {
                                                ui.selectable_value(
                                                    &mut plug,
                                                    id.to_owned(),
                                                    tr(lbl),
                                                );
                                            }
                                        });
                                    if button(ui, None, tr("Apply"), ButtonKind::Primary).clicked()
                                        && let Ok(sql) = db::build_alter_user_password_sql(
                                            &acc.user, &acc.host, &pwd, &plug,
                                        )
                                    {
                                        actions.push(Action::RunAccountSql {
                                            tab: tab_id,
                                            sql,
                                            summary: msg!(
                                                "Updated password for '{}'@'{}'",
                                                "已更新 '{}'@'{}' 的密码",
                                                acc.user,
                                                acc.host
                                            ),
                                            reload_users: true,
                                            reload_grants_for: None,
                                        });
                                        keep_pwd = false;
                                    }
                                    if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                                        keep_pwd = false;
                                    }
                                });
                            });
                        view.change_password = keep_pwd.then_some((pwd, plug));
                    }

                    // Inline drop confirmation.
                    if let Some((du, dh, dr)) = view.confirm_drop.clone()
                        && du == acc.user
                        && dh == acc.host
                    {
                        ui.add_space(6.0);
                        frame(palette().error_bg, 10, 8)
                            .corner_radius(6)
                            .stroke(Stroke::new(1.0_f32, palette().error.linear_multiply(0.4)))
                            .show(ui, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    let sql = db::build_drop_account_sql(&du, &dh, dr);
                                    ui.label(
                                        text(
                                            msg!("Confirm {sql}?", "确认执行 {sql}？"),
                                            12.5,
                                            palette().error,
                                        )
                                        .strong(),
                                    );
                                    if button(ui, None, tr("Confirm"), ButtonKind::Primary).clicked()
                                    {
                                        actions.push(Action::RunAccountSql {
                                            tab: tab_id,
                                            sql,
                                            summary: msg!(
                                                "Dropped '{du}'@'{dh}'",
                                                "已删除 '{du}'@'{dh}'"
                                            ),
                                            reload_users: true,
                                            reload_grants_for: None,
                                        });
                                        view.confirm_drop = None;
                                    }
                                    if button(ui, None, tr("Cancel"), ButtonKind::Ghost).clicked() {
                                        view.confirm_drop = None;
                                    }
                                });
                            });
                    }
                });

                // 2. Role Assignments Card (MySQL 8.0+).
                if snapshot.supports_roles {
                    let granted_roles: Vec<&db::RoleEdge> = snapshot
                        .role_edges
                        .iter()
                        .filter(|e| e.to_user == acc.user && e.to_host == acc.host)
                        .collect();
                    let role_members: Vec<&db::RoleEdge> = snapshot
                        .role_edges
                        .iter()
                        .filter(|e| e.from_user == acc.user && e.from_host == acc.host)
                        .collect();

                    user_card(ui, tr("Role assignments"), |ui| {
                        if acc.is_role {
                            ui.label(text(tr("Members with this role"), 12.0, palette().muted));
                            if role_members.is_empty() {
                                ui.label(text(tr("No users currently assigned to this role."), 12.0, palette().muted));
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    for edge in &role_members {
                                        let chip = format!(
                                            "{}@{} ×",
                                            edge.to_user, edge.to_host
                                        );
                                        if ui
                                            .add_enabled(
                                                !read_only,
                                                Button::new(text(chip, 11.5, palette().ink))
                                                    .fill(palette().surface),
                                            )
                                            .on_hover_text(tr("Click to revoke role from user"))
                                            .clicked()
                                        {
                                            let sql = db::build_role_assignment_sql(
                                                false,
                                                &acc.user,
                                                &acc.host,
                                                &edge.to_user,
                                                &edge.to_host,
                                                false,
                                            );
                                            actions.push(Action::RunAccountSql {
                                                tab: tab_id,
                                                sql,
                                                summary: msg!(
                                                    "Revoked role from '{}'@'{}'",
                                                    "已从 '{}'@'{}' 撤销该角色",
                                                    edge.to_user,
                                                    edge.to_host
                                                ),
                                                reload_users: true,
                                                reload_grants_for: Some((acc.user.clone(), acc.host.clone())),
                                            });
                                        }
                                    }
                                });
                            }
                        } else {
                            if granted_roles.is_empty() {
                                ui.label(text(tr("No roles assigned to this user."), 12.0, palette().muted));
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    for edge in &granted_roles {
                                        let suffix = if edge.with_admin { " [ADMIN]" } else { "" };
                                        let chip = format!(
                                            "{}@{}{suffix} ×",
                                            edge.from_user, edge.from_host
                                        );
                                        if ui
                                            .add_enabled(
                                                !read_only,
                                                Button::new(text(chip, 11.5, rgb(0x7C3AED)))
                                                    .fill(palette().surface),
                                            )
                                            .on_hover_text(tr("Click to revoke this role"))
                                            .clicked()
                                        {
                                            let sql = db::build_role_assignment_sql(
                                                false,
                                                &edge.from_user,
                                                &edge.from_host,
                                                &acc.user,
                                                &acc.host,
                                                false,
                                            );
                                            actions.push(Action::RunAccountSql {
                                                tab: tab_id,
                                                sql,
                                                summary: msg!(
                                                    "Revoked role '{}'@'{}'",
                                                    "已撤销角色 '{}'@'{}'",
                                                    edge.from_user,
                                                    edge.from_host
                                                ),
                                                reload_users: true,
                                                reload_grants_for: Some((acc.user.clone(), acc.host.clone())),
                                            });
                                        }
                                    }
                                });
                            }

                            let candidate_roles: Vec<(String, String)> = snapshot
                                .accounts
                                .iter()
                                .filter(|a| !(a.user == acc.user && a.host == acc.host))
                                .filter(|a| a.is_role)
                                .map(|a| (a.user.clone(), a.host.clone()))
                                .collect();
                            if !candidate_roles.is_empty() {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    let sel_text = view
                                        .role_pick
                                        .as_ref()
                                        .map_or_else(|| tr("Select role…").to_owned(), |(u, h)| format!("{u}@{h}"));
                                    ComboBox::from_id_salt(("grant_role_pick", tab_id))
                                        .width(180.0)
                                        .selected_text(sel_text)
                                        .show_ui(ui, |ui| {
                                            for (ru, rh) in &candidate_roles {
                                                ui.selectable_value(
                                                    &mut view.role_pick,
                                                    Some((ru.clone(), rh.clone())),
                                                    format!("{ru}@{rh}"),
                                                );
                                            }
                                        });
                                    ui.checkbox(&mut view.role_with_admin, "WITH ADMIN");
                                    let can_grant = !read_only && view.role_pick.is_some();
                                    if ui
                                        .add_enabled_ui(can_grant, |ui| {
                                            button(ui, None, tr("Assign role"), ButtonKind::Outline)
                                        })
                                        .inner
                                        .clicked()
                                        && let Some((ru, rh)) = view.role_pick.clone()
                                    {
                                        let sql = db::build_role_assignment_sql(
                                            true,
                                            &ru,
                                            &rh,
                                            &acc.user,
                                            &acc.host,
                                            view.role_with_admin,
                                        );
                                        actions.push(Action::RunAccountSql {
                                            tab: tab_id,
                                            sql,
                                            summary: msg!(
                                                "Granted role '{ru}'@'{rh}' to '{}'@'{}'",
                                                "已将角色 '{ru}'@'{rh}' 分配给 '{}'@'{}'",
                                                acc.user,
                                                acc.host
                                            ),
                                            reload_users: true,
                                            reload_grants_for: Some((acc.user.clone(), acc.host.clone())),
                                        });
                                    }
                                    if !granted_roles.is_empty()
                                        && ui
                                            .add_enabled_ui(!read_only, |ui| {
                                                button(
                                                    ui,
                                                    None,
                                                    tr("Set default roles = ALL"),
                                                    ButtonKind::Ghost,
                                                )
                                            })
                                            .inner
                                            .clicked()
                                    {
                                        let sql = db::build_default_role_all_sql(&acc.user, &acc.host);
                                        actions.push(Action::RunAccountSql {
                                            tab: tab_id,
                                            sql,
                                            summary: msg!(
                                                "Enabled default roles for '{}'@'{}'",
                                                "已启用 '{}'@'{}' 的默认激活角色",
                                                acc.user,
                                                acc.host
                                            ),
                                            reload_users: false,
                                            reload_grants_for: Some((acc.user.clone(), acc.host.clone())),
                                        });
                                    }
                                });
                            }
                        }
                    });
                }

                // 3. Current SHOW GRANTS Card.
                user_card(ui, tr("Current grants (SHOW GRANTS)"), |ui| {
                    match &view.grants {
                        None | Some(Load::Loading) => {
                            ui.horizontal(|ui| {
                                ui.add(Spinner::new().size(13.0).color(palette().accent));
                                ui.label(text(tr("Loading grants…"), 12.0, palette().muted));
                            });
                        }
                        Some(Load::Error(err)) => {
                            ui.label(text(err, 12.0, palette().error));
                        }
                        Some(Load::Ready(grants)) => {
                            let all_text = grants.join(";\n") + if grants.is_empty() { "" } else { ";" };
                            for line in grants {
                                ui.add(
                                    Label::new(
                                        RichText::new(format!("{line};"))
                                            .font(results_font_id(ui.ctx(), 12.0))
                                            .color(palette().ink),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            }
                            if !grants.is_empty() {
                                ui.add_space(4.0);
                                if button(ui, Some(Icon::Copy), tr("Copy grants"), ButtonKind::Ghost)
                                    .clicked()
                                {
                                    ui.ctx().copy_text(all_text);
                                }
                            }
                        }
                    }
                });

                // 4. Interactive Grant / Revoke Privileges Card.
                user_card(ui, tr("Grant or revoke privileges"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(text(tr("Target scope"), 12.0, palette().muted));
                        ui.selectable_value(&mut view.priv_scope, PrivilegeScope::Global, tr("Global (*.*)"));
                        ui.selectable_value(&mut view.priv_scope, PrivilegeScope::Schema, tr("Database (`db`.*)"));
                        ui.selectable_value(&mut view.priv_scope, PrivilegeScope::Table, tr("Table (`db`.`tbl`)"));
                    });

                    if view.priv_scope != PrivilegeScope::Global {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(text(tr("Database"), 12.0, palette().muted));
                            if !schemas.is_empty() {
                                if view.priv_schema.is_empty() {
                                    view.priv_schema = schemas[0].clone();
                                }
                                ComboBox::from_id_salt(("priv_schema_pick", tab_id))
                                    .width(170.0)
                                    .selected_text(&view.priv_schema)
                                    .show_ui(ui, |ui| {
                                        for s in &schemas {
                                            ui.selectable_value(&mut view.priv_schema, s.clone(), s);
                                        }
                                    });
                            } else {
                                ui.add(
                                    TextEdit::singleline(&mut view.priv_schema)
                                        .hint_text("schema_name")
                                        .desired_width(160.0),
                                );
                            }
                            if view.priv_scope == PrivilegeScope::Table {
                                ui.label(text(tr("Table"), 12.0, palette().muted));
                                ui.add(
                                    TextEdit::singleline(&mut view.priv_table)
                                        .hint_text("table_name")
                                        .desired_width(160.0),
                                );
                            }
                        });
                    }

                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                        for &priv_name in PRIVILEGES {
                            let mut checked = view.priv_selected.contains(priv_name);
                            if ui.checkbox(&mut checked, priv_name).changed() {
                                if checked {
                                    if priv_name == "ALL PRIVILEGES" {
                                        view.priv_selected.clear();
                                    } else {
                                        view.priv_selected.remove("ALL PRIVILEGES");
                                    }
                                    view.priv_selected.insert(priv_name);
                                } else {
                                    view.priv_selected.remove(priv_name);
                                }
                            }
                        }
                    });
                    ui.checkbox(&mut view.priv_grant_option, "WITH GRANT OPTION");

                    let (schema_arg, table_arg) = match view.priv_scope {
                        PrivilegeScope::Global => ("*", "*"),
                        PrivilegeScope::Schema => (view.priv_schema.as_str(), "*"),
                        PrivilegeScope::Table => (view.priv_schema.as_str(), view.priv_table.as_str()),
                    };
                    let selected_list: Vec<&str> = view.priv_selected.iter().copied().collect();
                    let scope_valid = match view.priv_scope {
                        PrivilegeScope::Global => true,
                        PrivilegeScope::Schema => !schema_arg.trim().is_empty(),
                        PrivilegeScope::Table => {
                            !schema_arg.trim().is_empty() && !table_arg.trim().is_empty()
                        }
                    };
                    if scope_valid
                        && let Ok(preview) = db::build_privilege_sql(
                            true,
                            &selected_list,
                            schema_arg,
                            table_arg,
                            &acc.user,
                            &acc.host,
                            view.priv_grant_option,
                        )
                    {
                        ui.label(
                            RichText::new(format!("{preview};"))
                                .font(results_font_id(ui.ctx(), 11.5))
                                .color(palette().muted),
                        );
                    }

                    ui.horizontal(|ui| {
                        let ready = !read_only && scope_valid && !selected_list.is_empty();
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                button(ui, None, tr("Grant privileges"), ButtonKind::Primary)
                            })
                            .inner
                            .clicked()
                            && let Ok(sql) = db::build_privilege_sql(
                                true,
                                &selected_list,
                                schema_arg,
                                table_arg,
                                &acc.user,
                                &acc.host,
                                view.priv_grant_option,
                            )
                        {
                            actions.push(Action::RunAccountSql {
                                tab: tab_id,
                                sql,
                                summary: msg!(
                                    "Granted privileges to '{}'@'{}'",
                                    "已向 '{}'@'{}' 授予权限",
                                    acc.user,
                                    acc.host
                                ),
                                reload_users: false,
                                reload_grants_for: Some((acc.user.clone(), acc.host.clone())),
                            });
                        }
                        if ui
                            .add_enabled_ui(ready, |ui| {
                                button(ui, None, tr("Revoke privileges"), ButtonKind::Outline)
                            })
                            .inner
                            .clicked()
                            && let Ok(sql) = db::build_privilege_sql(
                                false,
                                &selected_list,
                                schema_arg,
                                table_arg,
                                &acc.user,
                                &acc.host,
                                false,
                            )
                        {
                            actions.push(Action::RunAccountSql {
                                tab: tab_id,
                                sql,
                                summary: msg!(
                                    "Revoked privileges from '{}'@'{}'",
                                    "已从 '{}'@'{}' 撤销权限",
                                    acc.user,
                                    acc.host
                                ),
                                reload_users: false,
                                reload_grants_for: Some((acc.user.clone(), acc.host.clone())),
                            });
                        }
                    });
                });
            });
        });
}

fn user_card(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    frame(palette().canvas, 12, 10)
        .corner_radius(8)
        .stroke(Stroke::new(1.0_f32, palette().border))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(text(title, 13.0, palette().ink).strong());
            body(ui);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_safe_mysql_user_role_and_privilege_sql() {
        assert_eq!(
            db::build_create_user_sql("dev", "%", "s'ecret", "caching_sha2_password", false)
                .unwrap(),
            "CREATE USER 'dev'@'%' IDENTIFIED WITH caching_sha2_password BY 's''ecret'"
        );
        assert_eq!(
            db::build_create_role_sql("readonly_role", "%").unwrap(),
            "CREATE ROLE 'readonly_role'@'%'"
        );
        assert_eq!(
            db::build_privilege_sql(
                true,
                &["SELECT", "INSERT"],
                "erow_biz",
                "*",
                "dev",
                "%",
                true
            )
            .unwrap(),
            "GRANT SELECT, INSERT ON `erow_biz`.* TO 'dev'@'%' WITH GRANT OPTION"
        );
        assert_eq!(
            db::build_privilege_sql(
                false,
                &["DELETE"],
                "app",
                "users",
                "dev",
                "localhost",
                false
            )
            .unwrap(),
            "REVOKE DELETE ON `app`.`users` FROM 'dev'@'localhost'"
        );
        assert_eq!(
            db::build_role_assignment_sql(true, "readonly_role", "%", "dev", "%", true),
            "GRANT 'readonly_role'@'%' TO 'dev'@'%' WITH ADMIN OPTION"
        );
        assert!(db::build_create_user_sql("u", "%", "p", "bad; DROP", false).is_err());
    }
}
