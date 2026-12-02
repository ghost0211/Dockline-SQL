use crate::{
    preferences::{Accent, Theme as ThemeSetting},
    profiles::Environment,
};
use eframe::egui::{self, *};
use std::cell::Cell;

pub(super) const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub struct Palette {
    pub dark: bool,
    pub ink: Color32,
    pub muted: Color32,
    pub border: Color32,
    pub surface: Color32,
    pub canvas: Color32,
    pub stripe: Color32,
    pub selection: Color32,
    pub soft: Color32,
    pub accent: Color32,
    pub primary: Color32,
    pub primary_hover: Color32,
    pub nav: Color32,
    pub nav_panel: Color32,
    pub nav_line: Color32,
    pub nav_text: Color32,
    pub nav_muted: Color32,
    pub error: Color32,
    pub error_bg: Color32,
    pub warn: Color32,
    pub warn_bg: Color32,
    pub success: Color32,
}

impl Palette {
    const fn new(dark: bool, accent: Accent) -> Self {
        let (primary, primary_hover, bright, tint, light_selection, dark_selection) = match accent {
            Accent::Teal => (0x0D7A66, 0x095E4E, 0x5EEAD4, 0xE6F4F1, 0xCFECE6, 0x1F433D),
            Accent::Blue => (0x2563EB, 0x1D4ED8, 0x93C5FD, 0xEAF1FE, 0xD7E6FD, 0x223A5E),
            Accent::Purple => (0x7C3AED, 0x6D28D9, 0xC4B5FD, 0xF2EEFE, 0xE5DBFD, 0x3D2E5C),
            Accent::Amber => (0xB45309, 0x92400E, 0xFCD34D, 0xFEF3E2, 0xFBE4C2, 0x4D3620),
        };
        Self {
            dark,
            ink: rgb(if dark { 0xE6EDF3 } else { 0x18262E }),
            muted: rgb(if dark { 0x8B9AA8 } else { 0x5B6E78 }),
            border: rgb(if dark { 0x2B3644 } else { 0xDDE4E8 }),
            surface: rgb(if dark { 0x1B222C } else { 0xFFFFFF }),
            canvas: rgb(if dark { 0x141A22 } else { 0xF5F7F9 }),
            stripe: rgb(if dark { 0x202935 } else { 0xF9FBFC }),
            selection: rgb(if dark {
                dark_selection
            } else {
                light_selection
            }),
            soft: rgb(if dark { dark_selection } else { tint }),
            accent: rgb(if dark { bright } else { primary }),
            primary: rgb(primary),
            primary_hover: rgb(primary_hover),
            nav: rgb(if dark { 0x131820 } else { 0xF2F5F7 }),
            nav_panel: rgb(if dark { 0x1E2733 } else { 0xE5ECEF }),
            nav_line: rgb(if dark { 0x2C3746 } else { 0xD3DDE2 }),
            nav_text: rgb(if dark { 0xE6EDF3 } else { 0x18262E }),
            nav_muted: rgb(if dark { 0x8B9AA8 } else { 0x5B6E78 }),
            error: rgb(if dark { 0xFCA5A5 } else { 0xC62828 }),
            error_bg: rgb(if dark { 0x3B2226 } else { 0xFDEEEE }),
            warn: rgb(if dark { 0xFBBF24 } else { 0xB45309 }),
            warn_bg: rgb(if dark { 0x3B2F1D } else { 0xFEF6E7 }),
            success: rgb(if dark { 0x4ADE80 } else { 0x15803D }),
        }
    }
}

pub fn env_color(env: Environment) -> Option<Color32> {
    let dark = palette().dark;
    match env {
        Environment::Default => None,
        Environment::Development => Some(rgb(if dark { 0x4ADE80 } else { 0x16A34A })),
        Environment::Staging => Some(rgb(if dark { 0xFBBF24 } else { 0xD97706 })),
        Environment::Production => Some(rgb(if dark { 0xF87171 } else { 0xDC2626 })),
    }
}

const PALETTES: [[Palette; 4]; 2] = [
    [
        Palette::new(false, Accent::Teal),
        Palette::new(false, Accent::Blue),
        Palette::new(false, Accent::Purple),
        Palette::new(false, Accent::Amber),
    ],
    [
        Palette::new(true, Accent::Teal),
        Palette::new(true, Accent::Blue),
        Palette::new(true, Accent::Purple),
        Palette::new(true, Accent::Amber),
    ],
];

thread_local! {
    static APPEARANCE: Cell<(bool, Accent)> = const { Cell::new((false, Accent::Teal)) };
}

pub fn palette() -> &'static Palette {
    let (dark, accent) = APPEARANCE.get();
    &PALETTES[usize::from(dark)][accent as usize]
}

pub fn apply(ctx: &Context, mode: ThemeSetting, accent: Accent) {
    ctx.set_theme(match mode {
        ThemeSetting::Light => ThemePreference::Light,
        ThemeSetting::Dark => ThemePreference::Dark,
        ThemeSetting::System => ThemePreference::System,
    });

    for (dark, theme) in [(false, Theme::Light), (true, Theme::Dark)] {
        let colors = &PALETTES[usize::from(dark)][accent as usize];
        let mut style = Style::default();
        style.spacing.item_spacing = vec2(6.0, 5.0);
        style.spacing.interact_size = vec2(28.0, 26.0);
        style.spacing.button_padding = vec2(8.0, 4.0);
        style.spacing.window_margin = Margin::same(18);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(13.5));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(12.5));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(14.0));
        style.visuals = if dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        let visuals = &mut style.visuals;
        visuals.override_text_color = Some(colors.ink);
        visuals.panel_fill = colors.canvas;
        visuals.window_fill = colors.surface;
        visuals.extreme_bg_color = colors.surface;
        visuals.selection.bg_fill = colors.selection;
        visuals.selection.stroke = Stroke::new(1.0_f32, colors.ink);
        visuals.hyperlink_color = colors.accent;
        visuals.widgets.inactive.bg_fill = colors.canvas;
        visuals.widgets.inactive.weak_bg_fill = colors.canvas;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, colors.border);
        visuals.widgets.hovered.bg_fill = colors.soft;
        visuals.widgets.hovered.weak_bg_fill = colors.soft;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, colors.accent);
        visuals.widgets.active.bg_fill = colors.soft;
        visuals.widgets.active.weak_bg_fill = colors.soft;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, colors.accent);
        ctx.set_style_of(theme, style);
    }
    sync(ctx, accent);
}

pub fn sync(ctx: &Context, accent: Accent) {
    APPEARANCE.set((ctx.theme() == Theme::Dark, accent));
}

pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    #[cfg(windows)]
    if let Some(windows) = std::env::var_os("WINDIR") {
        let folder = std::path::PathBuf::from(windows).join("Fonts");
        for (name, file, family) in [
            ("Segoe UI", "segoeui.ttf", FontFamily::Proportional),
            ("Consolas", "consola.ttf", FontFamily::Monospace),
        ] {
            if let Ok(bytes) = std::fs::read(folder.join(file)) {
                fonts
                    .font_data
                    .insert(name.into(), FontData::from_owned(bytes).into());
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .insert(0, name.into());
            }
        }
        if let Some(bytes) = ["msyh.ttc", "msyh.ttf", "simsun.ttc", "simhei.ttf"]
            .into_iter()
            .find_map(|file| std::fs::read(folder.join(file)).ok())
        {
            fonts.font_data.insert(
                "Chinese fallback".into(),
                FontData::from_owned(bytes).into(),
            );
            for names in fonts.families.values_mut() {
                names.insert(1, "Chinese fallback".into());
            }
        }
    }
    ctx.set_fonts(fonts);
}

pub fn frame(fill: Color32, x: i8, y: i8) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(x, y))
}

pub fn modal(id: impl std::hash::Hash) -> Modal {
    Modal::new(Id::new(id)).frame(
        frame(palette().surface, 26, 23)
            .corner_radius(12)
            .stroke(Stroke::new(1.0_f32, palette().border))
            .shadow(egui::epaint::Shadow {
                offset: [0, 12],
                blur: 28,
                spread: 0,
                color: Color32::from_black_alpha(44),
            }),
    )
}

fn popup_menu_style(style: &mut Style) {
    containers::menu::menu_style(style);
    style.wrap_mode = Some(TextWrapMode::Extend);
    style.spacing.button_padding = vec2(8.0, 4.0);
    style.spacing.item_spacing = vec2(6.0, 2.0);
}

pub fn context_menu(response: &Response, add_contents: impl FnOnce(&mut Ui)) {
    Popup::context_menu(response)
        .style(popup_menu_style)
        .width(260.0)
        .show(|ui| {
            ui.set_min_width(176.0);
            add_contents(ui);
        });
}

pub fn popup_menu(button_response: &Response, add_contents: impl FnOnce(&mut Ui)) {
    Popup::menu(button_response)
        .style(popup_menu_style)
        .width(260.0)
        .show(|ui| {
            ui.set_min_width(176.0);
            add_contents(ui);
        });
}

pub fn text(value: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(value).size(size).color(color)
}

pub fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 13.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.4, color);
}

#[derive(Clone, Copy)]
pub enum ButtonKind {
    Primary,
    Outline,
    Ghost,
    Nav,
}

pub const ICON_BUTTON_WIDTH: f32 = 26.0;

pub fn button(ui: &mut Ui, icon: Option<Icon>, label: &str, kind: ButtonKind) -> Response {
    let enabled = ui.is_enabled();
    let font = FontId::proportional(12.5);
    let icon_only = label.is_empty();
    let label = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, palette().ink);
    let gap = if icon.is_some() && !icon_only {
        5.0
    } else {
        0.0
    };
    let padding = if icon_only { 6.0 } else { 9.0 };
    let width = if icon_only {
        ICON_BUTTON_WIDTH
    } else {
        padding * 2.0 + label.size().x + gap + icon.map_or(0.0, |_| 14.0)
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 26.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label.text()));
    let hot = response.hovered() || response.has_focus();
    let (fill, stroke, color) = match (kind, enabled, hot) {
        (ButtonKind::Primary, true, true) => (
            palette().primary_hover,
            Color32::TRANSPARENT,
            Color32::WHITE,
        ),
        (ButtonKind::Primary, true, false) => {
            (palette().primary, Color32::TRANSPARENT, Color32::WHITE)
        }
        (ButtonKind::Primary, false, _) => (palette().canvas, palette().border, palette().muted),
        (ButtonKind::Outline, true, true) => (palette().soft, palette().accent, palette().accent),
        (ButtonKind::Outline, true, false) => (palette().surface, palette().border, palette().ink),
        (ButtonKind::Outline, false, _) => {
            (Color32::TRANSPARENT, palette().border, palette().muted)
        }
        (ButtonKind::Ghost, true, true) => (palette().soft, Color32::TRANSPARENT, palette().accent),
        (ButtonKind::Ghost, true, false) => {
            (Color32::TRANSPARENT, Color32::TRANSPARENT, palette().muted)
        }
        (ButtonKind::Ghost, false, _) => {
            (Color32::TRANSPARENT, Color32::TRANSPARENT, palette().muted)
        }
        (ButtonKind::Nav, _, true) => (palette().nav_panel, palette().nav_line, palette().ink),
        (ButtonKind::Nav, _, false) => (
            Color32::TRANSPARENT,
            Color32::TRANSPARENT,
            palette().nav_muted,
        ),
    };
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            5,
            fill,
            Stroke::new(1.0_f32, stroke),
            StrokeKind::Inside,
        );
        if let Some(icon) = icon {
            icon.paint(
                painter,
                pos2(rect.left() + padding + 7.0, rect.center().y),
                14.0,
                color,
            );
        }
        let start_x = rect.left() + padding + icon.map_or(0.0, |_| 14.0) + gap;
        if !icon_only {
            painter.galley_with_override_text_color(
                pos2(start_x, rect.center().y - label.size().y * 0.5),
                label,
                color,
            );
        }
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn pill(ui: &mut Ui, label: &str, fill: Color32, fg: Color32) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(11.5), fg);
    let size = vec2(galley.size().x + 12.0, 20.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            4,
            fill,
            Stroke::new(1.0_f32, palette().border),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            fg,
        );
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

#[derive(Clone, Copy)]
pub enum Icon {
    Plus,
    Open,
    Folder,
    Save,
    Export,
    Database,
    Server,
    Table,
    View,
    Function,
    Trigger,
    Event,
    Query,
    Play,
    Stop,
    Refresh,
    Close,
    Chevron,
    Down,
    More,
    Search,
    Link,
    Copy,
    Column,
    Format,
    CollapseAll,
    Shield,
    Sliders,
    Download,
}

impl Icon {
    pub fn paint(self, painter: &Painter, center: Pos2, size: f32, color: Color32) {
        let point = |x: f32, y: f32| center + vec2(x, y) * (size / 16.0);
        let stroke = Stroke::new((size / 11.0).max(1.2), color);
        let path = |points: &[(f32, f32)]| {
            painter.add(Shape::line(
                points.iter().map(|&(x, y)| point(x, y)).collect(),
                stroke,
            ));
        };
        let rect = |x1, y1, x2, y2| Rect::from_min_max(point(x1, y1), point(x2, y2));
        let square = |r: Rect, radius| painter.rect_stroke(r, radius, stroke, StrokeKind::Middle);
        match self {
            Self::Plus => {
                path(&[(-5.0, 0.0), (5.0, 0.0)]);
                path(&[(0.0, -5.0), (0.0, 5.0)]);
            }
            Self::Close => {
                path(&[(-4.0, -4.0), (4.0, 4.0)]);
                path(&[(4.0, -4.0), (-4.0, 4.0)]);
            }
            Self::Chevron => path(&[(-2.0, -4.0), (2.0, 0.0), (-2.0, 4.0)]),
            Self::Down => path(&[(-4.0, -2.0), (0.0, 2.0), (4.0, -2.0)]),
            Self::More => {
                for x in [-4.5, 0.0, 4.5] {
                    painter.circle_filled(point(x, 0.0), size / 11.0, color);
                }
            }
            Self::Database => {
                painter.add(Shape::ellipse_stroke(
                    point(0.0, -4.0),
                    vec2(5.7, 2.35) * (size / 16.0),
                    stroke,
                ));
                path(&[
                    (-5.7, -4.0),
                    (-5.7, 4.0),
                    (-4.0, 5.5),
                    (0.0, 6.5),
                    (4.0, 5.5),
                    (5.7, 4.0),
                    (5.7, -4.0),
                ]);
                path(&[(-5.5, 0.0), (-3.5, 1.6), (0.0, 2.1), (3.5, 1.6), (5.5, 0.0)]);
            }
            Self::Server => {
                square(rect(-6.0, -5.5, 6.0, 5.5), 2);
                path(&[(-6.0, 0.0), (6.0, 0.0)]);
                for y in [-2.7, 2.7] {
                    painter.circle_filled(point(-3.5, y), size / 17.0, color);
                }
            }
            Self::Table => {
                square(rect(-6.2, -5.5, 6.2, 5.5), 1);
                path(&[(-6.0, -1.5), (6.0, -1.5)]);
                path(&[(-6.0, 2.0), (6.0, 2.0)]);
                path(&[(-1.0, -1.5), (-1.0, 5.0)]);
            }
            Self::View => {
                path(&[
                    (-7.0, 0.0),
                    (-4.0, -3.5),
                    (0.0, -4.5),
                    (4.0, -3.5),
                    (7.0, 0.0),
                    (4.0, 3.5),
                    (0.0, 4.5),
                    (-4.0, 3.5),
                    (-7.0, 0.0),
                ]);
                painter.circle_stroke(center, size / 8.0, stroke);
            }
            Self::Function => {
                path(&[
                    (0.5, -5.0),
                    (-1.7, -5.0),
                    (-3.0, -3.2),
                    (-4.5, 4.3),
                    (-6.0, 5.4),
                ]);
                path(&[(-5.6, -0.7), (-0.8, -0.7)]);
                path(&[(1.3, 0.5), (5.7, 5.0)]);
                path(&[(5.7, 0.5), (1.3, 5.0)]);
            }
            Self::Trigger => path(&[
                (1.0, -6.0),
                (-4.7, 0.8),
                (0.3, 0.8),
                (-0.8, 6.0),
                (5.0, -0.8),
                (0.3, -0.8),
                (1.0, -6.0),
            ]),
            Self::Event => {
                painter.circle_stroke(center, size * 0.36, stroke);
                path(&[(0.0, -3.6), (0.0, 0.2), (2.7, 1.8)]);
            }
            Self::Query => {
                path(&[(-5.0, -3.5), (-1.5, 0.0), (-5.0, 3.5)]);
                path(&[(1.0, 3.5), (5.5, 3.5)]);
            }
            Self::Play => {
                painter.add(Shape::convex_polygon(
                    vec![point(-3.5, -5.5), point(5.5, 0.0), point(-3.5, 5.5)],
                    color,
                    Stroke::NONE,
                ));
            }
            Self::Stop => {
                painter.rect_filled(rect(-4.3, -4.3, 4.3, 4.3), 1, color);
            }
            Self::Refresh => {
                path(&[
                    (5.0, -2.0),
                    (3.0, -5.0),
                    (-1.0, -5.8),
                    (-4.5, -4.0),
                    (-5.8, -0.3),
                    (-4.6, 3.5),
                    (-1.1, 5.6),
                    (3.0, 4.3),
                    (5.0, 1.7),
                ]);
                path(&[(5.6, -5.5), (5.6, -1.6), (1.7, -1.6)]);
            }
            Self::Search => {
                painter.circle_stroke(point(-1.4, -1.4), size * 0.23, stroke);
                path(&[(1.6, 1.6), (5.7, 5.7)]);
            }
            Self::Open => path(&[
                (-6.0, 5.0),
                (-6.0, -4.8),
                (-1.7, -4.8),
                (0.0, -2.8),
                (5.7, -2.8),
                (5.7, -0.5),
                (7.0, -0.5),
                (5.0, 5.0),
                (-6.0, 5.0),
                (-4.1, -0.5),
                (5.7, -0.5),
            ]),
            Self::Folder => path(&[
                (-6.1, 4.9),
                (-6.1, -4.6),
                (-1.7, -4.6),
                (0.0, -2.7),
                (6.1, -2.7),
                (6.1, 4.9),
                (-6.1, 4.9),
            ]),
            Self::Save => {
                path(&[
                    (-5.8, 6.0),
                    (-5.8, -6.0),
                    (2.5, -6.0),
                    (5.8, -2.7),
                    (5.8, 6.0),
                    (-5.8, 6.0),
                ]);
                path(&[(-2.5, -5.5), (-2.5, -1.5), (2.5, -1.5), (2.5, -5.5)]);
                path(&[(-3.0, 5.9), (-3.0, 1.1), (3.0, 1.1), (3.0, 5.9)]);
            }
            Self::Export => {
                path(&[(0.0, -6.0), (0.0, 2.3)]);
                path(&[(-3.2, -0.7), (0.0, 2.4), (3.2, -0.7)]);
                path(&[(-5.5, 2.5), (-5.5, 5.7), (5.5, 5.7), (5.5, 2.5)]);
            }
            Self::Link => {
                path(&[
                    (-1.1, 2.7),
                    (-3.5, 5.0),
                    (-5.2, 4.8),
                    (-6.0, 3.6),
                    (-6.0, 2.0),
                    (-3.6, -0.5),
                    (-1.7, -0.6),
                ]);
                path(&[
                    (1.1, -2.7),
                    (3.5, -5.0),
                    (5.2, -4.8),
                    (6.0, -3.6),
                    (6.0, -2.0),
                    (3.6, 0.5),
                    (1.7, 0.6),
                ]);
                path(&[(-2.2, 2.2), (2.2, -2.2)]);
            }
            Self::Copy => {
                square(rect(-2.5, -2.5, 6.0, 6.0), 1);
                path(&[
                    (-3.8, 2.7),
                    (-6.0, 2.7),
                    (-6.0, -6.0),
                    (2.7, -6.0),
                    (2.7, -3.8),
                ]);
            }
            Self::Column => {
                square(rect(-5.5, -5.5, 5.5, 5.5), 1);
                path(&[(-1.5, -5.5), (-1.5, 5.5)]);
                path(&[(2.0, -5.5), (2.0, 5.5)]);
            }
            Self::Format => {
                path(&[(-5.5, -4.5), (5.5, -4.5)]);
                path(&[(-2.5, -1.5), (5.5, -1.5)]);
                path(&[(-2.5, 1.5), (5.5, 1.5)]);
                path(&[(-5.5, 4.5), (3.0, 4.5)]);
            }
            Self::CollapseAll => {
                path(&[(-4.2, -1.2), (0.0, -4.8), (4.2, -1.2)]);
                path(&[(-4.2, 4.2), (0.0, 0.6), (4.2, 4.2)]);
            }
            Self::Shield => {
                path(&[
                    (0.0, -6.0),
                    (5.2, -3.6),
                    (5.2, 0.6),
                    (3.4, 4.2),
                    (0.0, 6.2),
                    (-3.4, 4.2),
                    (-5.2, 0.6),
                    (-5.2, -3.6),
                    (0.0, -6.0),
                ]);
            }
            Self::Sliders => {
                path(&[(-5.5, -3.6), (5.5, -3.6)]);
                path(&[(-5.5, 0.0), (5.5, 0.0)]);
                path(&[(-5.5, 3.6), (5.5, 3.6)]);
                painter.circle_filled(point(-2.0, -3.6), size / 9.0, color);
                painter.circle_filled(point(2.2, 0.0), size / 9.0, color);
                painter.circle_filled(point(-1.0, 3.6), size / 9.0, color);
            }
            Self::Download => {
                path(&[(0.0, -5.6), (0.0, 2.2)]);
                path(&[(-3.2, -0.8), (0.0, 2.4), (3.2, -0.8)]);
                path(&[(-5.2, 5.2), (5.2, 5.2)]);
            }
        }
    }
}

pub fn object_icon(kind: crate::db::ObjectKind) -> Icon {
    use crate::db::ObjectKind::*;
    match kind {
        Table => Icon::Table,
        View => Icon::View,
        Procedure => Icon::Query,
        Function => Icon::Function,
        Trigger => Icon::Trigger,
        Event => Icon::Event,
    }
}

pub fn icon(ui: &mut Ui, symbol: Icon, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    symbol.paint(ui.painter(), rect.center(), size, color);
}

pub fn empty(ui: &mut Ui, icon: Icon, title: &str, subtitle: &str) {
    let rect = ui.available_rect_before_wrap();
    let compact = rect.height() < 120.0;
    let max_text_width = (rect.width() - 32.0).max(120.0);
    let title_galley = ui.painter().layout(
        title.to_owned(),
        FontId::proportional(if compact { 14.0 } else { 16.0 }),
        palette().ink,
        max_text_width,
    );
    let subtitle_galley = ui.painter().layout(
        subtitle.to_owned(),
        FontId::proportional(12.5),
        palette().muted,
        max_text_width,
    );
    let badge_h = if compact { 0.0 } else { 40.0 + 12.0 };
    let total_h = badge_h + title_galley.size().y + 6.0 + subtitle_galley.size().y;
    let mut y = (rect.center().y - total_h * 0.5).max(rect.top() + 8.0);
    let painter = ui.painter_at(rect);
    if !compact {
        let badge_center = pos2(rect.center().x, y + 20.0);
        let badge = Rect::from_center_size(badge_center, vec2(40.0, 40.0));
        painter.rect(
            badge,
            10,
            palette().soft,
            Stroke::new(1.0_f32, palette().border),
            StrokeKind::Inside,
        );
        icon.paint(&painter, badge_center, 20.0, palette().accent);
        y += 52.0;
    }
    let title_w = title_galley.size().x;
    let title_h = title_galley.size().y;
    painter.galley(
        pos2(rect.center().x - title_w * 0.5, y),
        title_galley,
        palette().ink,
    );
    y += title_h + 6.0;
    let sub_w = subtitle_galley.size().x;
    painter.galley(
        pos2(rect.center().x - sub_w * 0.5, y),
        subtitle_galley,
        palette().muted,
    );
    ui.allocate_space(rect.size());
}
