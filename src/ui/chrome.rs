use super::{
    Action,
    locale::tr,
    menu::View,
    style::{palette, rgb},
};
use eframe::egui::*;

#[derive(Clone, Copy)]
enum Glyph {
    Sidebar,
    Minimize,
    Maximize,
    Restore,
    Close,
}

fn window_border_color(dark: bool, focused: bool) -> Color32 {
    match (dark, focused) {
        (false, true) => rgb(0x738494),
        (false, false) => rgb(0x99A7B4),
        (true, true) => rgb(0x526477),
        (true, false) => rgb(0x3A4959),
    }
}

fn window_corner_radius(ctx: &Context) -> u8 {
    (8.0 / ctx.zoom_factor()).round().clamp(4.0, 14.0) as u8
}

#[cfg(windows)]
pub(super) fn sync_native_frame(ctx: &Context) {
    use std::cell::Cell;
    use windows_sys::{
        Win32::{
            Foundation::{HWND, LPARAM},
            Graphics::Dwm::{
                DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_USE_IMMERSIVE_DARK_MODE,
                DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND,
                DwmSetWindowAttribute,
            },
            System::Threading::GetCurrentThreadId,
            UI::WindowsAndMessaging::{EnumThreadWindows, GW_OWNER, GetWindow, IsWindowVisible},
        },
        core::BOOL,
    };

    #[derive(Clone, Copy, Eq, PartialEq)]
    struct FrameState {
        hwnd: usize,
        dark: bool,
        focused: bool,
        enlarged: bool,
    }

    unsafe extern "system" fn find_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
                *(lparam as *mut HWND) = hwnd;
                return 0;
            }
            1
        }
    }

    thread_local! {
        static CACHED_HWND: Cell<usize> = const { Cell::new(0) };
    }
    let mut hwnd: HWND = CACHED_HWND.get() as HWND;
    if hwnd.is_null() || unsafe { IsWindowVisible(hwnd) == 0 } {
        hwnd = std::ptr::null_mut();
        unsafe {
            EnumThreadWindows(
                GetCurrentThreadId(),
                Some(find_window),
                (&mut hwnd as *mut HWND) as LPARAM,
            );
        }
        if !hwnd.is_null() {
            CACHED_HWND.set(hwnd as usize);
        }
    }
    if hwnd.is_null() {
        return;
    }

    let (maximized, fullscreen, focused) = ctx.input(|input| {
        let viewport = input.viewport();
        (
            viewport.maximized.unwrap_or(false),
            viewport.fullscreen.unwrap_or(false),
            input.focused,
        )
    });
    let state = FrameState {
        hwnd: hwnd as usize,
        dark: palette().dark,
        focused,
        enlarged: maximized || fullscreen,
    };

    thread_local! {
        static LAST_FRAME_STATE: Cell<Option<FrameState>> = const { Cell::new(None) };
    }
    if LAST_FRAME_STATE.get() == Some(state) {
        return;
    }
    LAST_FRAME_STATE.set(Some(state));

    let corner_pref = if state.enlarged {
        DWMWCP_DONOTROUND
    } else {
        DWMWCP_ROUND
    };
    let border_color: u32 = if state.enlarged {
        DWMWA_COLOR_NONE
    } else {
        let c = window_border_color(state.dark, state.focused);
        u32::from(c.r()) | (u32::from(c.g()) << 8) | (u32::from(c.b()) << 16)
    };
    let dark_mode: i32 = i32::from(state.dark);

    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner_pref as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&border_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark_mode as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

pub(super) fn paint_window_border(ctx: &Context) {
    let (maximized, fullscreen, focused) = ctx.input(|input| {
        let viewport = input.viewport();
        (
            viewport.maximized.unwrap_or(false),
            viewport.fullscreen.unwrap_or(false),
            input.focused,
        )
    });
    if maximized || fullscreen {
        return;
    }
    let rect = ctx.content_rect();
    if !rect.is_positive() {
        return;
    }
    let color = window_border_color(palette().dark, focused);
    let radius = window_corner_radius(ctx);
    let painter = ctx.layer_painter(LayerId::new(
        Order::Foreground,
        Id::new("window chrome border"),
    ));
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius),
        Stroke::new(1.5_f32, color),
        StrokeKind::Inside,
    );
}

pub(super) fn resize_handles(ctx: &Context) {
    let (maximized, fullscreen) = ctx.input(|input| {
        let viewport = input.viewport();
        (
            viewport.maximized.unwrap_or(false),
            viewport.fullscreen.unwrap_or(false),
        )
    });
    if maximized || fullscreen || ctx.is_using_pointer() {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let rect = ctx.content_rect();
    let edge = 5.0;
    let corner = 12.0;
    let left = pos.x <= rect.left() + edge;
    let right = pos.x >= rect.right() - edge;
    let top = pos.y <= rect.top() + 4.0;
    let bottom = pos.y >= rect.bottom() - edge;
    let near_left = pos.x <= rect.left() + corner;
    let near_right = pos.x >= rect.right() - corner;
    let near_top = pos.y <= rect.top() + corner;
    let near_bottom = pos.y >= rect.bottom() - corner;

    let direction = if (top && near_left) || (left && near_top) {
        Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe))
    } else if (top && near_right) || (right && near_top) {
        Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw))
    } else if (bottom && near_left) || (left && near_bottom) {
        Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw))
    } else if (bottom && near_right) || (right && near_bottom) {
        Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe))
    } else if top {
        Some((ResizeDirection::North, CursorIcon::ResizeVertical))
    } else if bottom {
        Some((ResizeDirection::South, CursorIcon::ResizeVertical))
    } else if left {
        Some((ResizeDirection::West, CursorIcon::ResizeHorizontal))
    } else if right {
        Some((ResizeDirection::East, CursorIcon::ResizeHorizontal))
    } else {
        None
    };

    if let Some((dir, cursor)) = direction {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

pub(super) fn layout(ui: &mut Ui, sidebar: bool, actions: &mut Vec<Action>) -> (Ui, bool) {
    let bounds = ui.available_rect_before_wrap();
    ui.set_min_size(bounds.size());
    let compact = bounds.width() < 620.0;
    let button_width = if compact { 36.0 } else { 45.0 };
    let control_left = bounds.right() - button_width * 3.0;
    let (maximized, fullscreen) = ui.input(|input| {
        let viewport = input.viewport();
        (
            viewport.maximized.unwrap_or(false),
            viewport.fullscreen.unwrap_or(false),
        )
    });
    let enlarged = maximized || fullscreen;
    for (index, (glyph, label)) in [
        (Glyph::Minimize, tr("Minimize window")),
        if enlarged {
            (Glyph::Restore, tr("Restore window"))
        } else {
            (Glyph::Maximize, tr("Maximize window"))
        },
        (Glyph::Close, tr("Close window")),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = Rect::from_min_size(
            pos2(control_left + button_width * index as f32, bounds.top()),
            vec2(button_width, bounds.height()),
        );
        if control(
            ui,
            ui.id().with(("window control", index)),
            rect,
            glyph,
            label,
            enlarged,
        )
        .clicked()
        {
            match glyph {
                Glyph::Minimize => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
                Glyph::Restore if fullscreen => ui
                    .ctx()
                    .send_viewport_cmd(ViewportCommand::Fullscreen(false)),
                Glyph::Maximize | Glyph::Restore => ui
                    .ctx()
                    .send_viewport_cmd(ViewportCommand::Maximized(!maximized)),
                Glyph::Close => actions.push(Action::Exit),
                Glyph::Sidebar => unreachable!(),
            }
        }
    }

    let sidebar_rect = Rect::from_min_size(
        bounds.min + vec2(2.0, 2.0),
        vec2(button_width - 4.0, bounds.height() - 4.0),
    );
    let label = if sidebar {
        tr("Hide connections sidebar")
    } else {
        tr("Show connections sidebar")
    };
    if control(
        ui,
        ui.id().with("sidebar toggle"),
        sidebar_rect,
        Glyph::Sidebar,
        label,
        enlarged,
    )
    .clicked()
    {
        actions.push(Action::View(View::Sidebar));
    }

    let left = Rect::from_min_max(
        pos2(bounds.left() + button_width + 3.0, bounds.top()),
        pos2(control_left, bounds.bottom()),
    );
    let mut menu = ui.new_child(UiBuilder::new().id_salt("title menus").max_rect(left));
    menu.set_clip_rect(menu.clip_rect().intersect(left));
    (menu, compact)
}

pub(super) fn drag_area(ui: &mut Ui, title: &str) {
    let area = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    if !area.is_positive() {
        return;
    }
    if area.width() > 140.0 && !title.is_empty() {
        ui.painter_at(area).text(
            pos2(area.right() - 12.0, area.center().y),
            Align2::RIGHT_CENTER,
            title,
            FontId::proportional(11.5),
            palette().muted,
        );
    }
    let (fullscreen, maximized) = ui.input(|input| {
        let viewport = input.viewport();
        (
            viewport.fullscreen.unwrap_or(false),
            viewport.maximized.unwrap_or(false),
        )
    });
    if fullscreen {
        return;
    }
    let response = ui.interact(area, ui.id().with("title drag"), Sense::click_and_drag());
    let click_id = response.id.with("last click");
    if response.drag_started_by(PointerButton::Primary) {
        ui.data_mut(|data| data.remove::<(f64, Pos2)>(click_id));
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    } else if response.clicked_by(PointerButton::Primary)
        && let Some(pos) = response.interact_pointer_pos()
    {
        let time = ui.input(|input| input.time);
        let double_clicked = ui.data_mut(|data| {
            let previous = data.remove_temp::<(f64, Pos2)>(click_id);
            if previous.is_some_and(|(last, point)| time - last < 0.3 && pos.distance(point) < 6.0)
            {
                true
            } else {
                data.insert_temp(click_id, (time, pos));
                false
            }
        });
        if double_clicked {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
    }
}

fn control(ui: &Ui, id: Id, rect: Rect, glyph: Glyph, label: &str, enlarged: bool) -> Response {
    let response = ui.interact(rect, id, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let painter = ui.painter();
    let colors = palette();
    let pressed = response.is_pointer_button_down_on();
    let window_close = matches!(glyph, Glyph::Close);
    let mut foreground = if ui.input(|input| input.focused) {
        colors.ink
    } else {
        colors.muted
    };
    if response.hovered() || pressed {
        let background = if window_close {
            foreground = Color32::WHITE;
            rgb(if pressed { 0xA71B27 } else { 0xC42632 })
        } else if pressed {
            colors.selection
        } else {
            colors.soft
        };
        let (fill_rect, corner) = if matches!(glyph, Glyph::Sidebar) {
            (rect, CornerRadius::same(5))
        } else if window_close && !enlarged {
            let r = window_corner_radius(ui.ctx()).saturating_sub(1);
            (
                Rect::from_min_max(
                    pos2(rect.left(), rect.top() + 1.0),
                    pos2(rect.right() - 1.0, rect.bottom()),
                ),
                CornerRadius {
                    ne: r,
                    ..CornerRadius::ZERO
                },
            )
        } else {
            (rect, CornerRadius::ZERO)
        };
        painter.rect_filled(fill_rect, corner, background);
    }
    if response.has_focus() && !pressed {
        painter.rect_stroke(
            rect.shrink(3.0),
            4,
            Stroke::new(1.0_f32, colors.accent),
            StrokeKind::Inside,
        );
    }
    paint_glyph(painter, rect.center(), glyph, foreground);
    response.on_hover_text(label)
}

fn paint_glyph(painter: &Painter, center: Pos2, glyph: Glyph, color: Color32) {
    let stroke = Stroke::new(1.25_f32, color);
    let p = |x, y| center + vec2(x, y);
    match glyph {
        Glyph::Sidebar => {
            painter.rect_stroke(
                Rect::from_center_size(center, vec2(13.0, 10.5)),
                2,
                stroke,
                StrokeKind::Middle,
            );
            painter.line_segment([p(-2.1, -5.0), p(-2.1, 5.0)], stroke);
        }
        Glyph::Minimize => {
            painter.line_segment([p(-4.8, 0.0), p(4.8, 0.0)], stroke);
        }
        Glyph::Maximize => {
            painter.rect_stroke(
                Rect::from_center_size(center, vec2(9.5, 9.5)),
                1,
                stroke,
                StrokeKind::Middle,
            );
        }
        Glyph::Restore => {
            painter.add(Shape::line(
                vec![
                    p(-2.8, -2.7),
                    p(-2.8, -4.8),
                    p(4.8, -4.8),
                    p(4.8, 2.7),
                    p(2.7, 2.7),
                ],
                stroke,
            ));
            painter.rect_stroke(
                Rect::from_min_max(p(-4.8, -2.7), p(2.7, 4.8)),
                1,
                stroke,
                StrokeKind::Middle,
            );
        }
        Glyph::Close => {
            painter.line_segment([p(-4.5, -4.5), p(4.5, 4.5)], stroke);
            painter.line_segment([p(-4.5, 4.5), p(4.5, -4.5)], stroke);
        }
    }
}

#[cfg(test)]
#[test]
fn title_buttons_and_blank_space_route_to_window_actions() {
    let ctx = Context::default();
    let mut time = 0.0;
    let mut render = |events, maximized: bool, fullscreen: bool| {
        time += 0.08;
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 460.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let viewport = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
        viewport.maximized = Some(maximized);
        viewport.fullscreen = Some(fullscreen);
        let mut actions = Vec::new();
        let output = ctx.run(input, |ctx| {
            TopBottomPanel::top("chrome test")
                .exact_height(36.0)
                .frame(Frame::NONE)
                .show(ctx, |ui| {
                    let (mut menu, _) = layout(ui, true, &mut actions);
                    menu.spacing_mut().interact_size.y = 36.0;
                    MenuBar::new().ui(&mut menu, |ui| {
                        ui.menu_button("File", |_| ());
                        drag_area(ui, "Dockline SQL");
                    });
                });
        });
        (
            output.viewport_output[&ViewportId::ROOT].commands.clone(),
            actions,
        )
    };
    let event = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    render(vec![], false, false);
    for (x, maximized, fullscreen, command) in [
        (687.5, false, false, ViewportCommand::Minimized(true)),
        (732.5, false, false, ViewportCommand::Maximized(true)),
        (732.5, true, false, ViewportCommand::Maximized(false)),
        (732.5, true, true, ViewportCommand::Fullscreen(false)),
    ] {
        let pos = pos2(x, 18.0);
        render(
            vec![Event::PointerMoved(pos), event(pos, true)],
            maximized,
            fullscreen,
        );
        let (commands, _) = render(vec![event(pos, false)], maximized, fullscreen);
        assert!(commands.contains(&command), "{commands:?}");
    }
    let close = pos2(777.5, 18.0);
    render(
        vec![Event::PointerMoved(close), event(close, true)],
        false,
        false,
    );
    let (_, actions) = render(vec![event(close, false)], false, false);
    assert!(matches!(actions.as_slice(), [Action::Exit]));

    let blank = pos2(460.0, 18.0);
    render(
        vec![Event::PointerMoved(blank), event(blank, true)],
        false,
        false,
    );
    render(vec![event(blank, false)], false, false);
    render(vec![event(blank, true)], false, false);
    let (commands, _) = render(vec![event(blank, false)], false, false);
    assert!(commands.contains(&ViewportCommand::Maximized(true)));

    render(vec![event(blank, true)], false, false);
    let (commands, _) = render(
        vec![Event::PointerMoved(blank + vec2(32.0, 0.0))],
        false,
        false,
    );
    assert!(commands.contains(&ViewportCommand::StartDrag));
    render(vec![event(blank + vec2(32.0, 0.0), false)], false, false);

    let corner = pos2(798.0, 458.0);
    let mut resize_input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 460.0))),
        focused: true,
        events: vec![Event::PointerMoved(corner), event(corner, true)],
        ..Default::default()
    };
    let viewport = resize_input.viewports.get_mut(&ViewportId::ROOT).unwrap();
    viewport.maximized = Some(false);
    viewport.fullscreen = Some(false);
    let output = ctx.run(resize_input, |ctx| {
        resize_handles(ctx);
    });
    assert!(
        output.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::BeginResize(ResizeDirection::SouthEast))
    );
}

#[cfg(test)]
#[test]
fn window_border_renders_rounded_only_when_restored() {
    let ctx = Context::default();
    let run = |maximized: bool, fullscreen: bool| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 500.0))),
            focused: true,
            ..Default::default()
        };
        let viewport = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
        viewport.maximized = Some(maximized);
        viewport.fullscreen = Some(fullscreen);
        ctx.run(input, |ctx| {
            paint_window_border(ctx);
        })
    };

    let restored = run(false, false);
    let has_rounded_border = restored.shapes.iter().any(|s| match &s.shape {
        Shape::Rect(r) => {
            r.rect == Rect::from_min_size(Pos2::ZERO, vec2(800.0, 500.0))
                && r.corner_radius == CornerRadius::same(8)
                && r.stroke.width >= 1.5
                && r.stroke.color == window_border_color(palette().dark, true)
        }
        _ => false,
    });
    assert!(has_rounded_border, "expected rounded border when restored");

    assert!(run(true, false).shapes.is_empty());
    assert!(run(false, true).shapes.is_empty());
}
