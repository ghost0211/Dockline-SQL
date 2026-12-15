use crate::{
    preferences::{Accent, Fonts, Theme as ThemeSetting},
    profiles::Environment,
};
use eframe::egui::{self, *};
use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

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

const CUSTOM_FONTS_KEY: &str = "dockline_custom_fonts";
const FONT_GEN_KEY: &str = "dockline_font_generation";

pub fn font_generation(ctx: &Context) -> u64 {
    ctx.data(|d| d.get_temp::<u64>(Id::new(FONT_GEN_KEY)).unwrap_or(0))
}

fn named_code_font(ctx: &Context, slot: &'static str, size: f32) -> FontId {
    let custom = ctx.data(|d| {
        d.get_temp::<bool>(Id::new(CUSTOM_FONTS_KEY))
            .unwrap_or(false)
    });
    if custom {
        FontId::new(size, FontFamily::Name(Arc::from(slot)))
    } else {
        FontId::monospace(size)
    }
}

pub fn editor_font_id(ctx: &Context, size: f32) -> FontId {
    named_code_font(ctx, "editor", size)
}

pub fn console_font_id(ctx: &Context, size: f32) -> FontId {
    named_code_font(ctx, "console", size)
}

pub fn results_font_id(ctx: &Context, size: f32) -> FontId {
    named_code_font(ctx, "results", size)
}

#[derive(Clone, Debug)]
pub struct InstalledFont {
    pub label: String,
    pub path: PathBuf,
    pub is_cjk: bool,
    pub is_monospace: bool,
}

pub fn installed_fonts() -> &'static [InstalledFont] {
    static LIST: OnceLock<Vec<InstalledFont>> = OnceLock::new();
    LIST.get_or_init(scan_installed_fonts)
}

fn normalize_font_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn looks_like_variant(stem_lower: &str) -> bool {
    for suffix in [
        "bold",
        "italic",
        "oblique",
        "light",
        "thin",
        "black",
        "heavy",
        "medium",
        "semibold",
        "extralight",
        "xlight",
        "demi",
        "cond",
        "narrow",
    ] {
        if stem_lower.contains(suffix) {
            return true;
        }
    }
    matches!(
        stem_lower,
        "consolab"
            | "consolai"
            | "consolaz"
            | "courbd"
            | "couri"
            | "courbi"
            | "segoeuib"
            | "segoeuii"
            | "segoeuil"
            | "segoeuiz"
            | "seguisb"
            | "seguisbi"
            | "seguili"
            | "seguibl"
            | "msyhbd"
            | "msyhl"
            | "dengb"
            | "dengl"
    )
}

fn known_font_meta(file_lower: &str) -> Option<(&'static str, bool, bool)> {
    // Returns (display_name, is_cjk, is_monospace)
    Some(match file_lower {
        "sarasatermsc-regular.ttf" | "sarasa-term-sc-regular.ttf" => ("Sarasa Term SC", true, true),
        "sarasatermcl-regular.ttf" | "sarasa-term-cl-regular.ttf" => ("Sarasa Term CL", true, true),
        "sarasatermj-regular.ttf" | "sarasa-term-j-regular.ttf" => ("Sarasa Term J", true, true),
        "sarasatermtc-regular.ttf" | "sarasa-term-tc-regular.ttf" => ("Sarasa Term TC", true, true),
        "sarasamonosc-regular.ttf" | "sarasa-mono-sc-regular.ttf" => ("Sarasa Mono SC", true, true),
        "sarasagothicsc-regular.ttf" | "sarasa-gothic-sc-regular.ttf" => {
            ("Sarasa Gothic SC", true, false)
        }
        "cascadiamono.ttf" => ("Cascadia Mono", false, true),
        "cascadiacode.ttf" => ("Cascadia Code", false, true),
        "consola.ttf" => ("Consolas", false, true),
        "cour.ttf" => ("Courier New", false, true),
        "lucon.ttf" => ("Lucida Console", false, true),
        "jetbrainsmono-regular.ttf" | "jetbrainsmononl-regular.ttf" => {
            ("JetBrains Mono", false, true)
        }
        "firacode-regular.ttf" => ("Fira Code", false, true),
        "sourcecodepro-regular.ttf" => ("Source Code Pro", false, true),
        "hack-regular.ttf" => ("Hack", false, true),
        "iosevka-regular.ttf" => ("Iosevka", false, true),
        "segoeui.ttf" => ("Segoe UI", false, false),
        "msyh.ttc" | "msyh.ttf" => ("Microsoft YaHei", true, false),
        "simsun.ttc" => ("SimSun", true, false),
        "simhei.ttf" => ("SimHei", true, false),
        "deng.ttf" => ("DengXian", true, false),
        _ => return None,
    })
}

fn scan_installed_fonts() -> Vec<InstalledFont> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push((
                PathBuf::from(local)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
                true,
            ));
        }
        if let Some(windows) = std::env::var_os("WINDIR") {
            dirs.push((PathBuf::from(windows).join("Fonts"), false));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push((PathBuf::from(&home).join(".local/share/fonts"), true));
            dirs.push((PathBuf::from(home).join(".fonts"), true));
        }
        dirs.push((PathBuf::from("/usr/share/fonts"), false));
    }

    let mut seen = HashMap::<String, InstalledFont>::new();
    for (dir, is_user_dir) in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc") {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|f| f.to_str()) else {
                continue;
            };
            let file_lower = file_name.to_ascii_lowercase();
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(file_name);
            let stem_lower = stem.to_ascii_lowercase();

            let (label, is_cjk, is_monospace) =
                if let Some((name, cjk, mono)) = known_font_meta(&file_lower) {
                    (name.to_owned(), cjk, mono)
                } else if !looks_like_variant(&stem_lower)
                    && (is_user_dir
                        || stem_lower.contains("sarasa")
                        || stem_lower.contains("mono")
                        || stem_lower.contains("code")
                        || stem_lower.contains("term")
                        || stem_lower.contains("nerd"))
                {
                    let clean = stem
                        .trim_end_matches("-Regular")
                        .trim_end_matches("-regular")
                        .trim_end_matches("_Regular")
                        .replace(['-', '_'], " ");
                    let is_cjk = stem_lower.contains("sarasa")
                        || stem_lower.contains("cjk")
                        || stem_lower.contains("sc")
                        || stem_lower.contains("han")
                        || stem_lower.contains("yahei")
                        || stem_lower.contains("hei")
                        || stem_lower.contains("song")
                        || stem_lower.contains("kai");
                    let is_mono = stem_lower.contains("mono")
                        || stem_lower.contains("term")
                        || stem_lower.contains("code")
                        || stem_lower.contains("consol")
                        || stem_lower.contains("courier")
                        || stem_lower.contains("nerd");
                    (clean, is_cjk, is_mono)
                } else {
                    continue;
                };

            let key = normalize_font_key(&label);
            seen.entry(key).or_insert(InstalledFont {
                label,
                path,
                is_cjk,
                is_monospace,
            });
        }
    }

    let mut list: Vec<InstalledFont> = seen.into_values().collect();
    list.sort_by(|a, b| {
        let rank = |f: &InstalledFont| -> u8 {
            let k = normalize_font_key(&f.label);
            if k == "sarasatermsc" {
                0
            } else if k.starts_with("sarasaterm") {
                1
            } else if k.starts_with("sarasa") {
                2
            } else if f.is_monospace {
                3
            } else {
                4
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| {
            a.label
                .to_ascii_lowercase()
                .cmp(&b.label.to_ascii_lowercase())
        })
    });
    list
}

fn load_font_bytes(path: &Path) -> Option<&'static [u8]> {
    static BYTES_CACHE: OnceLock<Mutex<HashMap<PathBuf, &'static [u8]>>> = OnceLock::new();
    let cache = BYTES_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(&bytes) = guard.get(path)
    {
        return Some(bytes);
    }
    let raw = std::fs::read(path).ok()?;
    let leaked: &'static [u8] = Box::leak(raw.into_boxed_slice());
    if let Ok(mut guard) = cache.lock() {
        guard.insert(path.to_path_buf(), leaked);
    }
    Some(leaked)
}

fn resolve_font(choice: &str, code_font: bool) -> Option<(String, PathBuf, bool)> {
    let trimmed = choice.trim();
    if !trimmed.is_empty() {
        let as_path = Path::new(trimmed);
        if as_path.is_file() {
            let lower = trimmed.to_ascii_lowercase();
            let is_cjk = lower.contains("sarasa")
                || lower.contains("msyh")
                || lower.contains("yahei")
                || lower.contains("simsun")
                || lower.contains("simhei")
                || lower.contains("cjk")
                || lower.contains("han");
            return Some((trimmed.to_owned(), as_path.to_path_buf(), is_cjk));
        }
    }

    let fonts = installed_fonts();
    let find_by_name = |name: &str| -> Option<(String, PathBuf, bool)> {
        let target = normalize_font_key(name);
        if target.is_empty() {
            return None;
        }
        fonts
            .iter()
            .find(|f| normalize_font_key(&f.label) == target)
            .or_else(|| {
                fonts
                    .iter()
                    .find(|f| normalize_font_key(&f.label).starts_with(&target))
            })
            .or_else(|| {
                fonts
                    .iter()
                    .find(|f| normalize_font_key(&f.label).contains(&target))
            })
            .map(|f| (f.label.clone(), f.path.clone(), f.is_cjk))
    };

    if !trimmed.is_empty()
        && let Some(hit) = find_by_name(trimmed)
    {
        return Some(hit);
    }

    if code_font {
        for candidate in ["Sarasa Term SC", "Sarasa Term", "Consolas", "Cascadia Mono"] {
            if let Some(hit) = find_by_name(candidate) {
                return Some(hit);
            }
        }
    } else {
        for candidate in ["Segoe UI", "Microsoft YaHei"] {
            if let Some(hit) = find_by_name(candidate) {
                return Some(hit);
            }
        }
    }
    None
}

fn find_cjk_fallback() -> Option<&'static [u8]> {
    #[cfg(windows)]
    if let Some(windows) = std::env::var_os("WINDIR") {
        let folder = PathBuf::from(windows).join("Fonts");
        for file in ["msyh.ttc", "msyh.ttf", "simsun.ttc", "simhei.ttf"] {
            let path = folder.join(file);
            if let Some(bytes) = load_font_bytes(&path) {
                return Some(bytes);
            }
        }
    }
    None
}

#[allow(dead_code)]
pub fn setup(ctx: &Context) {
    apply_fonts(ctx, &Fonts::default());
}

pub fn apply_fonts(ctx: &Context, cfg: &Fonts) {
    let defs = build_fonts_for(cfg);
    ctx.set_fonts(defs);
    ctx.data_mut(|d| {
        d.insert_temp(Id::new(CUSTOM_FONTS_KEY), true);
        let version = d.get_temp::<u64>(Id::new(FONT_GEN_KEY)).unwrap_or(0);
        d.insert_temp(Id::new(FONT_GEN_KEY), version.wrapping_add(1));
    });
}

fn build_fonts_for(cfg: &Fonts) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let default_mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    let default_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let cjk_bytes = find_cjk_fallback();

    let mut configure_family = |family: FontFamily,
                                choice: &str,
                                code_font: bool,
                                base_fallbacks: &[String],
                                slot_tag: &str| {
        let mut chain = Vec::new();
        let mut primary_is_cjk = false;

        if let Some((label, path, is_cjk)) = resolve_font(choice, code_font)
            && let Some(bytes) = load_font_bytes(&path)
        {
            primary_is_cjk = is_cjk;
            let key = format!("primary::{slot_tag}::{label}");
            let mut data = FontData::from_static(bytes);
            if normalize_font_key(&label) == "consolas" {
                // epaint places Consolas's entire line_gap at the bottom of the row; nudging down
                // half the gap centers Latin glyphs in the line box and gives CJK headroom at top.
                data.tweak = egui::epaint::text::FontTweak {
                    scale: 1.0,
                    y_offset_factor: 0.07,
                    y_offset: 0.0,
                };
            }
            fonts.font_data.insert(key.clone(), data.into());
            chain.push(key);
        }

        let mut cjk_key = None;
        if let Some(shared) = cjk_bytes {
            let key = format!("cjk::{slot_tag}");
            fonts
                .font_data
                .insert(key.clone(), FontData::from_static(shared).into());
            chain.push(key.clone());
            cjk_key = Some(key);
        }

        for fallback in base_fallbacks {
            if !chain.contains(fallback) {
                chain.push(fallback.clone());
            }
        }
        fonts.families.insert(family.clone(), chain);

        #[cfg(windows)]
        if !primary_is_cjk
            && let Some(key) = cjk_key
            && let Some(tweak) = calibrate_cjk_tweak(&fonts, &key, family)
            && let Some(entry) = fonts.font_data.get_mut(&key)
        {
            Arc::make_mut(entry).tweak = tweak;
        }
        #[cfg(not(windows))]
        let _ = (primary_is_cjk, cjk_key);
    };

    configure_family(
        FontFamily::Proportional,
        &cfg.ui,
        false,
        &default_prop,
        "ui",
    );
    configure_family(
        FontFamily::Name(Arc::from("editor")),
        &cfg.editor,
        true,
        &default_mono,
        "editor",
    );
    configure_family(
        FontFamily::Name(Arc::from("console")),
        &cfg.console,
        true,
        &default_mono,
        "console",
    );
    configure_family(
        FontFamily::Name(Arc::from("results")),
        &cfg.results,
        true,
        &default_mono,
        "results",
    );
    if let Some(editor_chain) = fonts
        .families
        .get(&FontFamily::Name(Arc::from("editor")))
        .cloned()
    {
        fonts.families.insert(FontFamily::Monospace, editor_chain);
    }

    fonts
}

#[cfg(windows)]
type GlyphYBounds = (f32, Vec<(char, f32, f32)>);

#[cfg(windows)]
fn measure_glyph_y_bounds(
    defs: &FontDefinitions,
    family: FontFamily,
    size: f32,
    sample: &str,
) -> Option<GlyphYBounds> {
    let mut fonts = egui::epaint::text::Fonts::new(
        2048,
        egui::epaint::AlphaFromCoverage::default(),
        defs.clone(),
    );
    let galley = fonts.with_pixels_per_point(1.0).layout_no_wrap(
        sample.to_owned(),
        FontId::new(size, family),
        Color32::WHITE,
    );
    let row = galley.rows.first()?;
    let mut out = Vec::with_capacity(row.glyphs.len());
    for g in &row.glyphs {
        let top = g.pos.y + g.uv_rect.offset.y;
        let bottom = top + g.uv_rect.size.y;
        if g.uv_rect.size.y > 0.0 {
            out.push((g.chr, top, bottom));
        }
    }
    Some((row.size.y, out))
}

#[cfg(windows)]
fn calibrate_cjk_tweak(
    defs: &FontDefinitions,
    fallback_name: &str,
    family: FontFamily,
) -> Option<egui::epaint::text::FontTweak> {
    const SAMPLE_SIZE: f32 = 64.0;
    const SAMPLE: &str = "H0ae国测试【，";
    let (_, bounds) = measure_glyph_y_bounds(defs, family.clone(), SAMPLE_SIZE, SAMPLE)?;
    let avg_range = |chars: &[char], list: &[(char, f32, f32)]| -> Option<(f32, f32)> {
        let matched: Vec<_> = list.iter().filter(|(c, _, _)| chars.contains(c)).collect();
        if matched.is_empty() {
            return None;
        }
        let n = matched.len() as f32;
        let top = matched.iter().map(|(_, t, _)| *t).sum::<f32>() / n;
        let bottom = matched.iter().map(|(_, _, b)| *b).sum::<f32>() / n;
        Some((top, bottom))
    };
    let (cap_top, cap_bottom) = avg_range(&['H', '0'], &bounds)?;
    let (cjk_top, cjk_bottom) = avg_range(&['国', '测'], &bounds)?;
    let cap_h = (cap_bottom - cap_top).max(1.0);
    let cjk_h = (cjk_bottom - cjk_top).max(1.0);

    // Match CJK visual height harmoniously to Latin cap height so mixed lines read evenly.
    let scale = if cjk_h > cap_h * 1.28 {
        (cap_h * 1.26 / cjk_h).clamp(0.90, 1.0)
    } else {
        1.0
    };

    let mut scaled_defs = defs.clone();
    if let Some(entry) = scaled_defs.font_data.get_mut(fallback_name) {
        std::sync::Arc::make_mut(entry).tweak = egui::epaint::text::FontTweak {
            scale,
            y_offset_factor: 0.0,
            y_offset: 0.0,
        };
    }
    let (row_h, scaled_bounds) = measure_glyph_y_bounds(&scaled_defs, family, SAMPLE_SIZE, SAMPLE)?;
    let (latin_top, latin_bottom) = avg_range(&['H', '0', 'a', 'e'], &scaled_bounds)?;
    let (cjk_top, cjk_bottom) = avg_range(&['国', '测'], &scaled_bounds)?;
    let latin_center = 0.5 * (latin_top + latin_bottom);
    let cjk_center = 0.5 * (cjk_top + cjk_bottom);

    let cjk_min_top = scaled_bounds
        .iter()
        .filter(|(c, _, _)| !c.is_ascii())
        .map(|(_, t, _)| *t)
        .fold(f32::INFINITY, f32::min);
    let cjk_max_bottom = scaled_bounds
        .iter()
        .filter(|(c, _, _)| !c.is_ascii())
        .map(|(_, _, b)| *b)
        .fold(f32::NEG_INFINITY, f32::max);

    let margin = 6.0;
    let min_shift = (margin - cjk_min_top).min(0.0);
    let max_shift = (row_h - margin - cjk_max_bottom).max(0.0);
    let shift = (latin_center - cjk_center).clamp(min_shift, max_shift);

    Some(egui::epaint::text::FontTweak {
        scale,
        y_offset_factor: shift / (SAMPLE_SIZE * scale),
        y_offset: 0.0,
    })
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
    Danger,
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
        (ButtonKind::Danger, true, true) => (
            palette().error.linear_multiply(0.85),
            Color32::TRANSPARENT,
            Color32::WHITE,
        ),
        (ButtonKind::Danger, true, false) => {
            (palette().error, Color32::TRANSPARENT, Color32::WHITE)
        }
        (ButtonKind::Danger, false, _) => (palette().canvas, palette().border, palette().muted),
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
    Procedure,
    Function,
    Trigger,
    Event,
    Query,
    Users,
    Import,
    Pin,
    Sparkles,
    Trash,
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
    Uppercase,
    Lowercase,
    Terminal,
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
            Self::Trash => {
                path(&[(-5.2, -3.5), (5.2, -3.5)]);
                path(&[(-2.0, -3.5), (-2.0, -5.5), (2.0, -5.5), (2.0, -3.5)]);
                path(&[(-3.8, -3.5), (-3.2, 5.4), (3.2, 5.4), (3.8, -3.5)]);
                path(&[(-1.4, -1.2), (-1.2, 3.2)]);
                path(&[(1.4, -1.2), (1.2, 3.2)]);
            }
            Self::Uppercase => {
                painter.text(
                    point(-2.6, 0.4),
                    Align2::CENTER_CENTER,
                    "A",
                    FontId::proportional(size * 0.78),
                    color,
                );
                path(&[(4.2, 4.2), (4.2, -4.0)]);
                path(&[(2.1, -1.8), (4.2, -4.0), (6.3, -1.8)]);
            }
            Self::Lowercase => {
                painter.text(
                    point(-2.6, 0.2),
                    Align2::CENTER_CENTER,
                    "a",
                    FontId::proportional(size * 0.8),
                    color,
                );
                path(&[(4.2, -4.0), (4.2, 4.2)]);
                path(&[(2.1, 2.0), (4.2, 4.2), (6.3, 2.0)]);
            }
            Self::Terminal => {
                square(rect(-6.2, -5.0, 6.2, 5.0), 2);
                path(&[(-3.6, -2.0), (-1.0, 0.2), (-3.6, 2.4)]);
                path(&[(0.4, 2.4), (3.6, 2.4)]);
            }
            Self::Procedure => {
                // Distinct curly-brace + routine lines icon for stored procedures.
                path(&[
                    (-2.5, -5.8),
                    (-4.8, -5.0),
                    (-4.8, -1.2),
                    (-6.3, 0.0),
                    (-4.8, 1.2),
                    (-4.8, 5.0),
                    (-2.5, 5.8),
                ]);
                path(&[
                    (2.5, -5.8),
                    (4.8, -5.0),
                    (4.8, -1.2),
                    (6.3, 0.0),
                    (4.8, 1.2),
                    (4.8, 5.0),
                    (2.5, 5.8),
                ]);
                path(&[(-2.0, -2.2), (2.0, -2.2)]);
                path(&[(-2.0, 0.0), (2.0, 0.0)]);
                path(&[(-2.0, 2.2), (1.0, 2.2)]);
            }
            Self::Users => {
                painter.circle_stroke(point(-1.8, -2.6), size * 0.17, stroke);
                path(&[
                    (-6.2, 5.2),
                    (-5.2, 2.2),
                    (-1.8, 1.4),
                    (1.6, 2.2),
                    (2.6, 5.2),
                ]);
                painter.circle_stroke(point(3.4, -2.0), size * 0.13, stroke);
                path(&[(3.2, 1.6), (5.8, 2.5), (6.5, 5.2)]);
            }
            Self::Import => {
                path(&[(0.0, 4.6), (0.0, -3.4)]);
                path(&[(-3.2, -0.2), (0.0, -3.6), (3.2, -0.2)]);
                path(&[(-5.4, 1.4), (-5.4, 5.4), (5.4, 5.4), (5.4, 1.4)]);
            }
            Self::Pin => {
                path(&[(-3.4, -5.2), (3.4, -5.2)]);
                path(&[
                    (-2.2, -5.2),
                    (-2.2, -0.6),
                    (-4.2, 1.2),
                    (4.2, 1.2),
                    (2.2, -0.6),
                    (2.2, -5.2),
                ]);
                path(&[(0.0, 1.2), (0.0, 6.0)]);
            }
            Self::Sparkles => {
                // Four-point star + small accent star for AI assistant.
                path(&[
                    (0.0, -6.2),
                    (1.5, -1.5),
                    (6.2, 0.0),
                    (1.5, 1.5),
                    (0.0, 6.2),
                    (-1.5, 1.5),
                    (-6.2, 0.0),
                    (-1.5, -1.5),
                    (0.0, -6.2),
                ]);
                painter.circle_filled(point(4.8, -4.6), size / 12.0, color);
            }
        }
    }
}

pub fn object_icon(kind: crate::db::ObjectKind) -> Icon {
    use crate::db::ObjectKind::*;
    match kind {
        Table => Icon::Table,
        View => Icon::View,
        Procedure => Icon::Procedure,
        Function => Icon::Function,
        Trigger => Icon::Trigger,
        Event => Icon::Event,
    }
}

pub fn object_color(kind: crate::db::ObjectKind) -> Color32 {
    use crate::db::ObjectKind::*;
    let dark = palette().dark;
    match kind {
        Table => rgb(if dark { 0x2DD4BF } else { 0x0D7A66 }),
        View => rgb(if dark { 0x60A5FA } else { 0x2563EB }),
        Procedure => rgb(if dark { 0xC084FC } else { 0x7C3AED }),
        Function => rgb(if dark { 0x22D3EE } else { 0x0891B2 }),
        Trigger => rgb(if dark { 0xFBBF24 } else { 0xD97706 }),
        Event => rgb(if dark { 0xFB7185 } else { 0xE11D48 }),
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

#[cfg(all(test, windows))]
#[test]
fn cjk_and_latin_glyphs_align_vertically_without_clipping() {
    for cfg in [
        Fonts::default(),
        Fonts {
            ui: String::new(),
            editor: "Consolas".into(),
            console: "Consolas".into(),
            results: "Consolas".into(),
        },
    ] {
        let defs = build_fonts_for(&cfg);
        for family in [
            FontFamily::Name(Arc::from("editor")),
            FontFamily::Name(Arc::from("console")),
            FontFamily::Name(Arc::from("results")),
            FontFamily::Proportional,
        ] {
            for size in [12.0_f32, 15.0, 22.0] {
                let (row_h, bounds) = measure_glyph_y_bounds(
                    &defs,
                    family.clone(),
                    size,
                    "125 SELECT abc gyp_ 测试库 中文",
                )
                .expect("expected glyph bounds");
                let avg_center = |pred: fn(char) -> bool| -> f32 {
                    let items: Vec<f32> = bounds
                        .iter()
                        .filter(|(c, _, _)| pred(*c))
                        .map(|(_, t, b)| 0.5 * (t + b))
                        .collect();
                    assert!(!items.is_empty());
                    items.iter().sum::<f32>() / items.len() as f32
                };
                let latin_c =
                    avg_center(|c| c.is_ascii_alphanumeric() && !matches!(c, 'g' | 'y' | 'p'));
                let cjk_c = avg_center(|c| !c.is_ascii());
                let max_diff = (size * 0.08).max(1.2);
                assert!(
                    (latin_c - cjk_c).abs() <= max_diff,
                    "cfg={cfg:?} family={family:?} size={size}: latin_center={latin_c:.2} vs cjk_center={cjk_c:.2}, row_h={row_h:.2}"
                );
                for (c, top, bottom) in &bounds {
                    assert!(
                        *top >= -0.5 && *bottom <= row_h + 0.5,
                        "glyph {c:?} clipped at size={size}: [{top:.2}, {bottom:.2}] vs [0, {row_h:.2}]"
                    );
                }
            }
        }
    }
}
