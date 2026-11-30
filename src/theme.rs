//! Visual theme: colors, typography and spacing, customizable by the user
//! (mode, color theme, accent, text size and code colors).

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow,
    Stroke, TextStyle, Theme, ThemePreference, Visuals,
};

/// Semantic colors for one theme. Read with [`palette`] while drawing.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub surface: Color32,
    pub surface_alt: Color32,
    pub editor: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_strong: Color32,
    pub text_weak: Color32,
    pub inline_code: Color32,
    pub inline_code_bg: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub on_accent: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Surface and text colors of one theme in one mode; the accent is added
/// separately so any accent works with any theme.
struct Base {
    bg: u32,
    surface: u32,
    surface_alt: u32,
    editor: u32,
    border: u32,
    border_strong: u32,
    text: u32,
    text_strong: u32,
    text_weak: u32,
    inline_code: u32,
    inline_code_bg: u32,
}

// ── Themes ───────────────────────────────────────────────────────────────

/// A color theme, available in a light and a dark version.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Preset {
    Slate,
    Graphite,
    Midnight,
    Warm,
    Contrast,
}

impl Preset {
    pub const ALL: [Preset; 5] = [
        Preset::Slate,
        Preset::Graphite,
        Preset::Midnight,
        Preset::Warm,
        Preset::Contrast,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Slate => "Slate",
            Preset::Graphite => "Graphite",
            Preset::Midnight => "Midnight",
            Preset::Warm => "Warm",
            Preset::Contrast => "High contrast",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Preset::Slate => "slate",
            Preset::Graphite => "graphite",
            Preset::Midnight => "midnight",
            Preset::Warm => "warm",
            Preset::Contrast => "contrast",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    fn base(self, dark: bool) -> Base {
        #[rustfmt::skip]
        let b = match (self, dark) {
            (Preset::Slate, true) => [0x14161B, 0x1B1E25, 0x22262F, 0x0F1115, 0x2A2F3A, 0x3A4150, 0xD5D9E0, 0xF4F6F9, 0x8B93A1, 0xE8B48A, 0x2A2E38],
            (Preset::Slate, false) => [0xF5F6F8, 0xFFFFFF, 0xEEF0F3, 0xFBFBFC, 0xDDE1E7, 0xC4CAD4, 0x2B313C, 0x111620, 0x646E7E, 0xB43C5A, 0xF0F1F4],
            (Preset::Graphite, true) => [0x151515, 0x1C1C1C, 0x252525, 0x101010, 0x2C2C2C, 0x3A3A3A, 0xD6D6D6, 0xF5F5F5, 0x8E8E8E, 0xE8B48A, 0x2A2A2A],
            (Preset::Graphite, false) => [0xF4F4F4, 0xFFFFFF, 0xECECEC, 0xFAFAFA, 0xDCDCDC, 0xC2C2C2, 0x2A2A2A, 0x111111, 0x6B6B6B, 0xB43C5A, 0xEFEFEF],
            (Preset::Midnight, true) => [0x0D1321, 0x121A2B, 0x192338, 0x0A0F1A, 0x223050, 0x30406A, 0xD2DBEA, 0xF2F6FC, 0x8794AD, 0xF0B67F, 0x1D2840],
            (Preset::Midnight, false) => [0xEEF2F9, 0xFFFFFF, 0xE3E9F4, 0xF7F9FD, 0xD3DCEB, 0xB7C4DB, 0x26324A, 0x0E1729, 0x5E6C86, 0xB03A6A, 0xE7ECF6],
            (Preset::Warm, true) => [0x1A1714, 0x221E1A, 0x2B2621, 0x15120F, 0x37302A, 0x4A4139, 0xE4DCD0, 0xFBF6EE, 0x9C9184, 0xE9B07C, 0x302A24],
            (Preset::Warm, false) => [0xF6F2EB, 0xFFFDF8, 0xEEE8DD, 0xFBF8F2, 0xE2D9CA, 0xCBBFAC, 0x3A332A, 0x1E1912, 0x7A6F60, 0xA2402B, 0xF0E9DD],
            (Preset::Contrast, true) => [0x000000, 0x0B0B0B, 0x161616, 0x000000, 0x5A5A5A, 0x8A8A8A, 0xF2F2F2, 0xFFFFFF, 0xBDBDBD, 0xFFC27A, 0x1E1E1E],
            (Preset::Contrast, false) => [0xFFFFFF, 0xFFFFFF, 0xF0F0F0, 0xFFFFFF, 0x767676, 0x4A4A4A, 0x111111, 0x000000, 0x3F3F3F, 0x9B1C3C, 0xEDEDED],
        };
        Base {
            bg: b[0],
            surface: b[1],
            surface_alt: b[2],
            editor: b[3],
            border: b[4],
            border_strong: b[5],
            text: b[6],
            text_strong: b[7],
            text_weak: b[8],
            inline_code: b[9],
            inline_code_bg: b[10],
        }
    }

    /// Small preview colors for the theme picker: background, card, text.
    pub fn swatch(self, dark: bool) -> (Color32, Color32, Color32) {
        let b = self.base(dark);
        (rgb(b.bg), rgb(b.surface), rgb(b.text_weak))
    }
}

// ── Accent colors ────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Accent {
    Blue,
    Indigo,
    Violet,
    Teal,
    Green,
    Orange,
    Rose,
    Custom(Color32),
}

impl Accent {
    pub const PRESETS: [Accent; 7] = [
        Accent::Blue,
        Accent::Indigo,
        Accent::Violet,
        Accent::Teal,
        Accent::Green,
        Accent::Orange,
        Accent::Rose,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Accent::Blue => "Blue",
            Accent::Indigo => "Indigo",
            Accent::Violet => "Violet",
            Accent::Teal => "Teal",
            Accent::Green => "Green",
            Accent::Orange => "Orange",
            Accent::Rose => "Rose",
            Accent::Custom(_) => "Custom",
        }
    }

    /// Presets come in a brighter shade for dark mode and a deeper one for light.
    pub fn color(self, dark: bool) -> Color32 {
        let (d, l) = match self {
            Accent::Blue => (0x5B7CFA, 0x3455D6),
            Accent::Indigo => (0x8188FF, 0x4F46E5),
            Accent::Violet => (0xA78BFA, 0x7C3AED),
            Accent::Teal => (0x2EC4B6, 0x0F7F75),
            Accent::Green => (0x4CC38A, 0x1E8A4C),
            Accent::Orange => (0xF5A05B, 0xC2570C),
            Accent::Rose => (0xF77B98, 0xD1264F),
            Accent::Custom(c) => return c,
        };
        rgb(if dark { d } else { l })
    }

    fn id(self) -> String {
        match self {
            Accent::Custom(c) => format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()),
            other => other.label().to_ascii_lowercase(),
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        if let Some(hex) = id.strip_prefix('#') {
            return u32::from_str_radix(hex, 16)
                .ok()
                .map(|v| Accent::Custom(rgb(v)));
        }
        Self::PRESETS
            .into_iter()
            .find(|a| a.label().eq_ignore_ascii_case(id))
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// White or near-black text, whichever reads better on `bg`.
fn readable_on(bg: Color32) -> Color32 {
    let lum = 0.2126 * bg.r() as f32 + 0.7152 * bg.g() as f32 + 0.0722 * bg.b() as f32;
    if lum > 150.0 {
        rgb(0x111318)
    } else {
        Color32::WHITE
    }
}

// ── Code color schemes (syntect theme names) ─────────────────────────────

pub const CODE_THEMES_DARK: &[(&str, &str)] = &[
    ("base16-ocean.dark", "Ocean"),
    ("base16-eighties.dark", "Eighties"),
    ("base16-mocha.dark", "Mocha"),
    ("Solarized (dark)", "Solarized"),
];

pub const CODE_THEMES_LIGHT: &[(&str, &str)] = &[
    ("InspiredGitHub", "GitHub"),
    ("Solarized (light)", "Solarized"),
    ("base16-ocean.light", "Ocean"),
];

fn code_theme(list: &[(&'static str, &'static str)], id: Option<String>) -> &'static str {
    id.and_then(|id| list.iter().find(|(k, _)| *k == id).map(|(k, _)| *k))
        .unwrap_or(list[0].0)
}

// ── Appearance: everything the user can customize ────────────────────────

pub const TEXT_SCALES: [(f32, &str); 4] = [
    (0.9, "Small"),
    (1.0, "Default"),
    (1.1, "Large"),
    (1.25, "Larger"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Appearance {
    pub mode: ThemePreference,
    pub preset: Preset,
    pub accent: Accent,
    pub text_scale: f32,
    pub code_dark: &'static str,
    pub code_light: &'static str,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: ThemePreference::System,
            preset: Preset::Midnight,
            accent: Accent::Blue,
            text_scale: 1.0,
            code_dark: CODE_THEMES_DARK[0].0,
            code_light: CODE_THEMES_LIGHT[0].0,
        }
    }
}

impl Appearance {
    pub fn palette(&self, dark: bool) -> Palette {
        let b = self.preset.base(dark);
        let accent = self.accent.color(dark);
        let accent_hover = if dark {
            mix(accent, Color32::WHITE, 0.15)
        } else {
            mix(accent, Color32::BLACK, 0.12)
        };
        Palette {
            bg: rgb(b.bg),
            surface: rgb(b.surface),
            surface_alt: rgb(b.surface_alt),
            editor: rgb(b.editor),
            border: rgb(b.border),
            border_strong: rgb(b.border_strong),
            text: rgb(b.text),
            text_strong: rgb(b.text_strong),
            text_weak: rgb(b.text_weak),
            inline_code: rgb(b.inline_code),
            inline_code_bg: rgb(b.inline_code_bg),
            accent,
            accent_hover,
            on_accent: readable_on(accent),
            success: rgb(if dark { 0x3FB982 } else { 0x1E8E5A }),
            warning: rgb(if dark { 0xE0A43A } else { 0xB4740B }),
            danger: rgb(if dark { 0xF06A6A } else { 0xC63B3B }),
        }
    }

    pub fn code_theme(&self, dark: bool) -> &'static str {
        if dark {
            self.code_dark
        } else {
            self.code_light
        }
    }

    /// Read saved settings; anything missing or unknown keeps its default.
    pub fn load(get: impl Fn(&str) -> Option<String>) -> Self {
        let d = Self::default();
        Self {
            mode: match get("appearance.mode").as_deref() {
                Some("light") => ThemePreference::Light,
                Some("dark") => ThemePreference::Dark,
                _ => d.mode,
            },
            preset: get("appearance.theme_v2")
                .and_then(|v| Preset::from_id(&v))
                .unwrap_or(d.preset),
            accent: get("appearance.accent")
                .and_then(|v| Accent::from_id(&v))
                .unwrap_or(d.accent),
            text_scale: get("appearance.text_scale")
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| (0.75..=1.5).contains(v))
                .unwrap_or(d.text_scale),
            code_dark: code_theme(CODE_THEMES_DARK, get("appearance.code_dark")),
            code_light: code_theme(CODE_THEMES_LIGHT, get("appearance.code_light")),
        }
    }

    pub fn save(&self, mut set: impl FnMut(&str, String)) {
        let mode = match self.mode {
            ThemePreference::Light => "light",
            ThemePreference::Dark => "dark",
            ThemePreference::System => "system",
        };
        set("appearance.mode", mode.to_owned());
        set("appearance.theme_v2", self.preset.id().to_owned());
        set("appearance.accent", self.accent.id());
        set("appearance.text_scale", self.text_scale.to_string());
        set("appearance.code_dark", self.code_dark.to_owned());
        set("appearance.code_light", self.code_light.to_owned());
    }
}

fn appearance_id() -> egui::Id {
    egui::Id::new("app_appearance")
}

/// The appearance currently applied to `ctx`.
pub fn current(ctx: &egui::Context) -> Appearance {
    ctx.data(|d| d.get_temp(appearance_id()))
        .unwrap_or_default()
}

/// Colors for the mode (light or dark) currently showing.
pub fn palette(ctx: &egui::Context) -> Palette {
    current(ctx).palette(ctx.style().visuals.dark_mode)
}

/// Semibold face for headings, titles and strong text.
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Italic face for emphasis.
pub fn italic() -> FontFamily {
    FontFamily::Name("italic".into())
}

/// One-time setup: fonts, text sizes and spacing.
pub fn init(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(17.0, bold())),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Monospace, FontId::monospace(13.5)),
        ]
        .into();
        let s = &mut style.spacing;
        s.item_spacing = egui::vec2(8.0, 8.0);
        s.button_padding = egui::vec2(12.0, 6.0);
        s.interact_size.y = 30.0;
        s.window_margin = Margin::same(16);
        s.menu_margin = Margin::same(6);
        s.combo_width = 160.0;
        s.text_edit_width = 280.0;
    });
}

/// Apply (or re-apply after a change) the user's appearance settings.
pub fn set_appearance(ctx: &egui::Context, a: &Appearance) {
    ctx.set_visuals_of(Theme::Dark, visuals(&a.palette(true), Visuals::dark()));
    ctx.set_visuals_of(Theme::Light, visuals(&a.palette(false), Visuals::light()));
    ctx.set_theme(a.mode);
    if (ctx.zoom_factor() - a.text_scale).abs() > f32::EPSILON {
        ctx.set_zoom_factor(a.text_scale);
    }
    ctx.data_mut(|d| d.insert_temp(appearance_id(), *a));
}

fn visuals(p: &Palette, mut v: Visuals) -> Visuals {
    let radius = CornerRadius::same(6);
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.editor;
    v.faint_bg_color = p.surface_alt;
    v.code_bg_color = p.surface_alt;
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(if v.dark_mode { 120 } else { 40 }),
    };
    v.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(if v.dark_mode { 100 } else { 30 }),
    };
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0_f32, p.accent);
    v.text_cursor.stroke = Stroke::new(2.0_f32, p.accent);
    v.indent_has_left_vline = false;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = p.surface_alt;
    w.inactive.weak_bg_fill = p.surface_alt;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, p.border);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.inactive.corner_radius = radius;

    w.hovered.bg_fill = p.surface_alt;
    w.hovered.weak_bg_fill = p.surface_alt;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
    w.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.border;
    w.active.weak_bg_fill = p.border;
    w.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    w.active.fg_stroke = Stroke::new(1.0_f32, p.text);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open = w.hovered;
    v
}

/// Bundle Inter (UI and prose) and JetBrains Mono (code) so the app looks the
/// same on every system, plus Phosphor icons. egui's built-in fonts stay as
/// fallbacks for symbols and emoji the bundled fonts don't cover.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add(
        &mut fonts,
        "inter",
        include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    );
    add(
        &mut fonts,
        "inter-semibold",
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    );
    add(
        &mut fonts,
        "inter-italic",
        include_bytes!("../assets/fonts/Inter-Italic.ttf"),
    );
    add(
        &mut fonts,
        "jetbrains-mono",
        include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    );
    fonts.font_data.insert(
        "phosphor".into(),
        Arc::new(egui_phosphor::Variant::Regular.font_data()),
    );

    let fallbacks = fonts.families[&FontFamily::Proportional].clone();
    let family = |main: &str| {
        let mut list = vec![main.to_owned(), "phosphor".to_owned()];
        list.extend(fallbacks.iter().cloned());
        list
    };
    fonts
        .families
        .insert(FontFamily::Proportional, family("inter"));
    fonts.families.insert(bold(), family("inter-semibold"));
    fonts.families.insert(italic(), family("inter-italic"));

    let mut mono = vec!["jetbrains-mono".to_owned()];
    mono.extend(fonts.families[&FontFamily::Monospace].iter().cloned());
    mono.push("phosphor".to_owned());
    fonts.families.insert(FontFamily::Monospace, mono);

    ctx.set_fonts(fonts);
}
