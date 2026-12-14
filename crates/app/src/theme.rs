//! Themes are data files: colours, font, sizes and effects. A new theme needs no code.
use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug, Deserialize)]
pub struct Effects {
    pub scanlines: f32,
    pub mesh: f32,
    pub glow: f32,
    pub band: f32,
    pub tube: f32,
    /// The rest is drawn over everything.
    #[serde(default)]
    pub grain: f32,
    #[serde(default)]
    pub sweep: f32,
    #[serde(default)]
    pub vignette: f32,
    #[serde(default)]
    pub fine_scan: f32,
    #[serde(default)]
    pub flicker: f32,
    /// Glow rising from the bottom edge.
    #[serde(default)]
    pub floor: f32,
}

impl Effects {
    pub fn any(&self) -> bool {
        self.scanlines + self.mesh + self.glow + self.band + self.tube + self.floor > 0.0
            || self.over()
    }
    /// Needs the overlay pass.
    pub fn over(&self) -> bool {
        self.grain + self.sweep + self.vignette + self.fine_scan + self.flicker > 0.0
    }
}

/// Colours are `#rrggbb` or `#rrggbbaa`.
#[derive(Clone, Debug, Deserialize)]
pub struct Theme {
    pub name: String,
    pub dark: bool,
    /// Font file names to look for on this PC, best first. VT323 is bundled.
    pub fonts: Vec<String>,
    pub text_size: f32,
    pub heading_size: f32,
    pub radius: u8,
    pub background: String,
    pub phosphor: String,
    /// Card fill from top to bottom.
    pub card: [String; 3],
    pub card_edge: String,
    pub card_glow: String,
    pub text: String,
    pub text_dim: String,
    pub heading: String,
    pub accent: String,
    pub on_accent: String,
    pub widget: String,
    pub widget_hover: String,
    pub success: String,
    pub warning: String,
    pub danger: String,
    pub info: String,
    /// Result colours from low to high.
    pub ramp: [String; 4],
    pub effects: Effects,
    /// Fonts for card titles; the body font when empty.
    #[serde(default)]
    pub heading_fonts: Vec<String>,
    /// Live values; the text colour when absent.
    #[serde(default)]
    pub data: Option<String>,
    /// Scale axes in the 3D view.
    #[serde(default)]
    pub geometry: Option<String>,
    /// Rings on the floor of the 3D view.
    #[serde(default)]
    pub ring: Option<String>,
    /// Black bodies with glowing lines, instead of lit solids.
    #[serde(default)]
    pub neon: Option<String>,
    #[serde(default)]
    pub floor_glow: Option<String>,
    /// Rulers, corner brackets and the camera box.
    #[serde(default)]
    pub hud: bool,
    #[serde(default)]
    pub uppercase_titles: bool,
    /// The plain part's colour in the 3D view; the accent when absent.
    #[serde(default)]
    pub part: Option<String>,
    /// Edge lines drawn over a shaded part.
    #[serde(default)]
    pub edges: Option<String>,
    /// Viewport background from top to bottom; the window background when absent.
    #[serde(default)]
    pub viewport: Option<[String; 2]>,
    /// Which colours results use. The user's choice in View, Results colours replaces it.
    #[serde(default)]
    pub results_ramp: ResultsRamp,
    /// Twelve bands of colour instead of a smooth scale.
    #[serde(default)]
    pub banded: bool,
}

/// Results colours: the familiar blue-to-red scale, or the theme's own four colours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResultsRamp {
    #[default]
    Rainbow,
    Theme,
}

/// The theme a new install starts in.
pub const DEFAULT_THEME: &str = "Amber";

/// Number of bands in a banded plot.
pub const BANDS: u32 = 12;

/// Blue, cyan, green, yellow, red.
pub const RAINBOW: [[f32; 3]; 5] = [
    [0.0, 0.0, 1.0],
    [0.0, 1.0, 1.0],
    [0.0, 1.0, 0.0],
    [1.0, 1.0, 0.0],
    [1.0, 0.0, 0.0],
];

/// The colour at `t` in 0..1 along five stops; with `bands` above zero, the middle colour of
/// the band `t` falls in. The view's shader does the same.
pub fn ramp_at(stops: &[[f32; 3]; 5], bands: u32, t: f32) -> [f32; 3] {
    let mut x = t.clamp(0.0, 1.0);
    if bands > 0 {
        let n = bands as f32;
        x = ((x * n).floor().min(n - 1.0) + 0.5) / n;
    }
    let s = x * 4.0;
    let i = (s.floor() as usize).min(3);
    let k = s - i as f32;
    std::array::from_fn(|c| stops[i][c] + (stops[i + 1][c] - stops[i][c]) * k)
}

/// WCAG contrast ratio of two colours, 1 to 21.
#[cfg(test)]
pub fn contrast(a: Color32, b: Color32) -> f64 {
    let lum = |c: Color32| {
        let ch = |v: u8| {
            let v = v as f64 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

pub fn color(s: &str) -> Color32 {
    let h = s.trim_start_matches('#');
    let v = |i: usize| {
        h.get(2 * i..2 * i + 2)
            .and_then(|b| u8::from_str_radix(b, 16).ok())
    };
    match (v(0), v(1), v(2)) {
        (Some(r), Some(g), Some(b)) => Color32::from_rgba_unmultiplied(
            r,
            g,
            b,
            if h.len() >= 8 {
                v(3).unwrap_or(255)
            } else {
                255
            },
        ),
        _ => Color32::from_rgb(255, 0, 255), // loud, so a typo is noticed
    }
}

pub fn rgb(s: &str) -> [f32; 3] {
    let c = color(s);
    [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0)
}

fn folders() -> Vec<PathBuf> {
    let mut out = vec![];
    if let Some(d) = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.to_owned()))
    {
        out.push(d);
    }
    if let Some(d) = std::env::var_os("APPDATA") {
        out.push(PathBuf::from(d).join("toposimlite"));
    }
    out
}

/// Newest change time of any theme file in the folders read by `load`, in milliseconds.
pub fn stamp() -> u64 {
    folders()
        .into_iter()
        .filter_map(|d| std::fs::read_dir(d.join("themes")).ok())
        .flat_map(|files| files.flatten())
        .filter_map(|f| f.metadata().ok()?.modified().ok())
        .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .max()
        .unwrap_or(0)
}

/// Built-in themes, then any `themes/*.json` next to the app or in its settings folder.
/// A file with the same name replaces the built-in one. Problems are returned as text.
pub fn load() -> (Vec<Theme>, Vec<String>) {
    let mut themes: Vec<Theme> = [
        include_str!("../../../assets/themes/crt.json"),
        include_str!("../../../assets/themes/crt-console.json"),
        include_str!("../../../assets/themes/blueprint.json"),
        include_str!("../../../assets/themes/paper.json"),
        include_str!("../../../assets/themes/workbench.json"),
        include_str!("../../../assets/themes/amber.json"),
    ]
    .iter()
    .map(|t| serde_json::from_str(t).expect("built-in theme is valid"))
    .collect();
    let mut problems = vec![];
    for dir in folders() {
        let Ok(files) = std::fs::read_dir(dir.join("themes")) else {
            continue;
        };
        for f in files
            .flatten()
            .filter(|f| f.path().extension().is_some_and(|e| e == "json"))
        {
            let text = std::fs::read_to_string(f.path()).unwrap_or_default();
            match serde_json::from_str::<Theme>(&text) {
                Ok(t) => match themes.iter_mut().find(|o| o.name == t.name) {
                    Some(old) => *old = t,
                    None => themes.push(t),
                },
                Err(e) => problems.push(format!("Theme {:?}: {e}", f.file_name())),
            }
        }
    }
    (themes, problems)
}

const VT323: &[u8] = include_bytes!("../../../assets/fonts/VT323-Regular.ttf");

fn find_font(name: &str) -> Option<egui::FontData> {
    let bundled: &[u8] = match name {
        "ShareTechMono-Regular.ttf" => {
            include_bytes!("../../../assets/fonts/ShareTechMono-Regular.ttf")
        }
        "NotoSerifDisplay-CondensedExtraBold.ttf" => {
            include_bytes!("../../../assets/fonts/NotoSerifDisplay-CondensedExtraBold.ttf")
        }
        _ => &[],
    };
    if !bundled.is_empty() {
        return Some(egui::FontData::from_static(bundled));
    }
    let mut dirs: Vec<PathBuf> = folders().into_iter().map(|d| d.join("fonts")).collect();
    if let Some(d) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(d).join("Microsoft/Windows/Fonts"));
    }
    if let Some(d) = std::env::var_os("WINDIR") {
        dirs.push(PathBuf::from(d).join("Fonts"));
    }
    dirs.iter()
        .find_map(|d| std::fs::read(d.join(name)).ok())
        .map(egui::FontData::from_owned)
}

impl Theme {
    /// The five stops results are drawn with.
    pub fn result_stops(&self) -> [[f32; 3]; 5] {
        match self.results_ramp {
            ResultsRamp::Rainbow => RAINBOW,
            ResultsRamp::Theme => {
                let four = self.ramp.clone().map(|c| rgb(&c));
                // Four stops at thirds, sampled at quarters.
                std::array::from_fn(|i| {
                    let x = i as f32 / 4.0 * 3.0;
                    let a = (x.floor() as usize).min(2);
                    let k = x - a as f32;
                    std::array::from_fn(|c| four[a][c] + (four[a + 1][c] - four[a][c]) * k)
                })
            }
        }
    }

    /// The colour for a signed value `v` in -1 (compression) to 1 (tension), as the view's
    /// shader draws it: along the rainbow, or from the theme's first colour to `info` and to
    /// its third colour (as in version 1.2), never banded.
    pub fn signed_at(&self, v: f32) -> [f32; 3] {
        let v = v.clamp(-1.0, 1.0);
        if self.results_ramp == ResultsRamp::Rainbow {
            return ramp_at(&RAINBOW, self.bands(), v * 0.5 + 0.5);
        }
        let mid = rgb(&self.ramp[0]);
        let to = if v < 0.0 {
            rgb(&self.info)
        } else {
            rgb(&self.ramp[2])
        };
        let k = v.abs();
        std::array::from_fn(|c| mid[c] + (to[c] - mid[c]) * k)
    }

    /// Bands to draw results in; 0 is smooth.
    pub fn bands(&self) -> u32 {
        if self.banded {
            BANDS
        } else {
            0
        }
    }

    /// Returns the name of the font in use.
    pub fn apply(&self, ctx: &egui::Context) -> String {
        let mut fonts = egui::FontDefinitions::default();
        let mut used = String::from("default");
        // The default fonts stay behind ours for letters they lack, such as sigma.
        let mut put = |key: &str, names: &[String], families: &[FontFamily]| -> Option<String> {
            if names.is_empty() {
                return None;
            }
            let found = names
                .iter()
                .take_while(|n| *n != "default")
                .find_map(|n| Some((n.clone(), find_font(n)?)));
            let (name, data) = match found {
                Some(f) => f,
                // "default" in the list: the built-in fonts, with nothing put in front.
                None if names.iter().any(|n| n == "default") => {
                    if families.len() == 1 {
                        let body = fonts.families[&FontFamily::Proportional].clone();
                        fonts.families.insert(families[0].clone(), body);
                    }
                    return Some("default".into());
                }
                None => ("VT323 (bundled)".into(), egui::FontData::from_static(VT323)),
            };
            fonts.font_data.insert(key.into(), Arc::new(data));
            let fallback = fonts.families[&FontFamily::Proportional].clone();
            for f in families {
                let list = fonts
                    .families
                    .entry(f.clone())
                    .or_insert_with(|| fallback.clone());
                list.insert(0, key.into());
            }
            Some(name)
        };
        let body = [FontFamily::Proportional, FontFamily::Monospace];
        if let Some(n) = put("theme", &self.fonts, &body) {
            used = n;
        }
        let title = FontFamily::Name("title".into());
        if put("title", &self.heading_fonts, std::slice::from_ref(&title)).is_none() {
            let body = fonts.families[&FontFamily::Proportional].clone();
            fonts.families.insert(title.clone(), body);
        }
        ctx.set_fonts(fonts);
        ctx.set_theme(if self.dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        ctx.all_styles_mut(|s| {
            let size = self.text_size;
            s.text_styles = [
                (TextStyle::Small, size * 0.85),
                (TextStyle::Body, size),
                (TextStyle::Button, size),
                (TextStyle::Monospace, size),
                (TextStyle::Heading, self.heading_size),
            ]
            .into_iter()
            .map(|(t, z)| {
                let family = if t == TextStyle::Heading {
                    FontFamily::Name("title".into())
                } else if t == TextStyle::Monospace {
                    FontFamily::Monospace
                } else {
                    FontFamily::Proportional
                };
                (t, FontId::new(z, family))
            })
            .collect();
            let r = CornerRadius::same(self.radius);
            let v = &mut s.visuals;
            *v = if self.dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            };
            let (text, accent) = (color(&self.text), color(&self.accent));
            v.override_text_color = None;
            v.panel_fill = Color32::TRANSPARENT;
            v.window_fill = color(&self.card[1]).to_opaque();
            v.window_stroke = Stroke::new(1.0, color(&self.card_edge));
            v.window_corner_radius = r;
            v.menu_corner_radius = r;
            v.extreme_bg_color = color(&self.background);
            v.faint_bg_color = color(&self.card[0]);
            v.hyperlink_color = accent;
            v.selection.bg_fill = accent;
            v.selection.stroke = Stroke::new(1.0, color(&self.on_accent));
            v.warn_fg_color = color(&self.warning);
            v.error_fg_color = color(&self.danger);
            let w = &mut v.widgets;
            for (set, fill, edge, fg) in [
                (&mut w.noninteractive, &self.card[1], &self.card_edge, text),
                (&mut w.inactive, &self.widget, &self.card_edge, text),
                (&mut w.hovered, &self.widget_hover, &self.accent, text),
                (
                    &mut w.active,
                    &self.accent,
                    &self.accent,
                    color(&self.on_accent),
                ),
                (&mut w.open, &self.widget_hover, &self.accent, text),
            ] {
                set.bg_fill = color(fill);
                set.weak_bg_fill = color(fill);
                set.bg_stroke = Stroke::new(1.0, color(edge));
                set.fg_stroke = Stroke::new(1.0, fg);
                set.corner_radius = r;
                set.expansion = 0.0;
            }
            // Slider rails use this fill; button faces keep `widget`.
            s.visuals.widgets.inactive.bg_fill = color(&self.card_edge);
            s.visuals.slider_trailing_fill = true;
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(8.0, 4.0);
        });
        used
    }

    /// Paints a card: glow, gradient fill and a thin edge.
    pub fn paint_card(&self, painter: &egui::Painter, rect: egui::Rect) {
        let glow = color(&self.card_glow);
        if glow.a() > 0 {
            let shadow = egui::Shadow {
                offset: [0, 4],
                blur: 18,
                spread: 0,
                color: glow,
            };
            painter.add(shadow.as_shape(rect, CornerRadius::same(self.radius)));
        }
        let [top, mid, foot] = [0, 1, 2].map(|i| color(&self.card[i]));
        if self.radius == 0 {
            let mut mesh = egui::Mesh::default();
            for (at, c) in [(0.0, top), (0.18, mid), (0.8, mid), (1.0, foot)] {
                let y = rect.top() + at * rect.height();
                mesh.colored_vertex(egui::pos2(rect.left(), y), c);
                mesh.colored_vertex(egui::pos2(rect.right(), y), c);
            }
            for i in 0..3u32 {
                mesh.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
                mesh.add_triangle(2 * i + 1, 2 * i + 3, 2 * i + 2);
            }
            painter.add(mesh);
        } else {
            painter.rect_filled(rect, self.radius, mid);
        }
        painter.rect_stroke(
            rect,
            self.radius,
            Stroke::new(1.0, color(&self.card_edge)),
            egui::StrokeKind::Inside,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_themes_load_with_valid_colours() {
        let (t, _) = load();
        assert!(t.len() >= 6);
        assert_eq!(t[0].name, "CRT");
        for t in &t[..6] {
            let mut all = vec![
                &t.background,
                &t.phosphor,
                &t.card_edge,
                &t.card_glow,
                &t.text,
                &t.text_dim,
                &t.heading,
                &t.accent,
                &t.on_accent,
                &t.widget,
                &t.widget_hover,
                &t.success,
                &t.warning,
                &t.danger,
                &t.info,
            ];
            for c in [
                &t.data,
                &t.geometry,
                &t.ring,
                &t.neon,
                &t.floor_glow,
                &t.part,
                &t.edges,
            ] {
                all.extend(c);
            }
            all.extend(&t.card);
            all.extend(&t.ramp);
            for c in all {
                assert_ne!(color(c), Color32::from_rgb(255, 0, 255), "{}: {c}", t.name);
            }
        }
    }

    #[test]
    fn crt_matches_the_amber_aura_theme() {
        let t = &load().0[0];
        assert_eq!(t.accent, "#fd5b00");
        assert_eq!(t.text, "#ffa062");
        assert_eq!(t.fonts[0], "VCR_OSD_MONO_1.001.ttf");
        assert_eq!(t.radius, 0);
    }

    #[test]
    fn every_preset_uses_the_vcr_font_for_all_text() {
        // Workbench and Amber use the system font, or the built-in one.
        for t in load()
            .0
            .iter()
            .filter(|t| t.name != "Workbench" && t.name != "Amber")
        {
            assert_eq!(
                t.fonts.first().map(String::as_str),
                Some("VCR_OSD_MONO_1.001.ttf"),
                "{}",
                t.name
            );
            assert!(
                t.heading_fonts.is_empty(),
                "{} titles use another font",
                t.name
            );
        }
    }

    #[test]
    fn tension_and_compression_colours_stay_apart() {
        // Compression is drawn in `info`, tension in the third ramp colour.
        for t in &load().0 {
            let (a, b) = (color(&t.info), color(&t.ramp[2]));
            let d: f32 = [a.r(), a.g(), a.b()]
                .iter()
                .zip([b.r(), b.g(), b.b()])
                .map(|(x, y)| (*x as f32 - y as f32).powi(2))
                .sum::<f32>()
                .sqrt();
            assert!(
                d > 150.0,
                "{}: {} and {} look alike ({d:.0})",
                t.name,
                t.info,
                t.ramp[2]
            );
        }
    }

    #[test]
    fn azure_matches_the_azure_look() {
        let t = load().0.into_iter().find(|t| t.name == "Azure").unwrap();
        assert_eq!(t.background, "#02203c");
        assert_eq!(t.accent, "#419adb");
        assert_eq!(t.text, "#f2f8ff");
        assert_eq!(
            [t.success.as_str(), t.warning.as_str(), t.danger.as_str()],
            ["#4fb59a", "#e8b92e", "#e8574a"]
        );
    }

    #[test]
    fn console_matches_the_webpmesim_crt_colours() {
        let t = load()
            .0
            .into_iter()
            .find(|t| t.name == "CRT Console")
            .unwrap();
        assert_eq!(t.accent, "#ff8c1a");
        assert_eq!(t.heading, "#ffd24a");
        assert_eq!(t.data.as_deref(), Some("#3dff7a"));
        assert_eq!(t.geometry.as_deref(), Some("#3fe6c8"));
        assert_eq!(t.ring.as_deref(), Some("#2bff6a"));
        assert_eq!(t.neon.as_deref(), Some("#ff7a1a"));
        assert_eq!(t.effects.grain, 0.055);
        assert!(t.hud && t.effects.over());
    }

    #[test]
    fn workbench_theme_contrast() {
        let t = load()
            .0
            .into_iter()
            .find(|t| t.name == "Workbench")
            .unwrap();
        assert_eq!(t.background, "#ECEEF1");
        assert_eq!(t.card[1], "#F7F8FA");
        assert_eq!(t.text, "#1E2228");
        assert_eq!(t.accent, "#1F6FEB");
        assert_eq!(
            t.viewport,
            Some(["#C9D3DE".to_string(), "#FFFFFF".to_string()])
        );
        assert!(!t.effects.any(), "no screen effects");
        let panel = color(&t.card[1]);
        let text = contrast(color(&t.text), panel);
        let dim = contrast(color(&t.text_dim), panel);
        assert!(text >= 7.0, "text {text:.2}");
        assert!(dim >= 4.5, "dim text {dim:.2}");
        // Also on the window behind the panels.
        assert!(contrast(color(&t.text_dim), color(&t.background)) >= 4.5);
        // Black on white is the largest contrast there is.
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 1e-6);
        assert_eq!(t.results_ramp, ResultsRamp::Rainbow);
    }

    #[test]
    fn amber_theme_contrast() {
        let t = load().0.into_iter().find(|t| t.name == "Amber").unwrap();
        // The CRT colours, without the tube.
        assert_eq!(t.background, "#000000");
        assert_eq!(t.accent, "#fd5b00");
        assert_eq!(t.text, "#ffa062");
        assert_eq!(t.fonts[0], "segoeui.ttf");
        assert!(!t.effects.any(), "no screen effects");
        assert_eq!(t.results_ramp, ResultsRamp::Rainbow);
        assert!(t.part.is_some() && t.edges.is_some() && t.viewport.is_some());
        let c = |s: &str| color(s);
        let (back, card) = (c(&t.background), c(&t.card[1]));
        let (widget, hover) = (c(&t.widget), c(&t.widget_hover));
        // Normal text: 4.5 to 1 on everything it is drawn on.
        for (name, fg) in [
            ("text", &t.text),
            ("text_dim", &t.text_dim),
            ("heading", &t.heading),
            ("accent", &t.accent),
            ("success", &t.success),
            ("warning", &t.warning),
            ("danger", &t.danger),
            ("info", &t.info),
        ] {
            for (on, bg) in [
                ("background", back),
                ("card", card),
                ("widget", widget),
                ("hover", hover),
            ] {
                let r = contrast(c(fg), bg);
                assert!(r >= 4.5, "{name} on {on}: {r:.2}");
            }
        }
        let r = contrast(c(&t.on_accent), c(&t.accent));
        assert!(r >= 4.5, "on_accent on accent: {r:.2}");
        // Control edges: 3 to 1 against the card and the window.
        for bg in [back, card, widget] {
            let r = contrast(c(&t.card_edge), bg);
            assert!(r >= 3.0, "card_edge {r:.2}");
        }
        // Edge lines on the part, and on the white faces of hidden lines.
        let edges = c(t.edges.as_ref().unwrap());
        assert!(contrast(edges, c(t.part.as_ref().unwrap())) >= 3.0);
        assert!(contrast(edges, Color32::from_gray(232)) >= 3.0);
        // The part stands out from the viewport.
        let top = c(&t.viewport.as_ref().unwrap()[0]);
        assert!(contrast(c(t.part.as_ref().unwrap()), top) >= 3.0);
    }

    #[test]
    fn rainbow_ramp_ends() {
        let s = RAINBOW;
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
        assert!(near(ramp_at(&s, 0, 0.0), [0.0, 0.0, 1.0]), "blue");
        assert!(near(ramp_at(&s, 0, 1.0), [1.0, 0.0, 0.0]), "red");
        assert!(near(ramp_at(&s, 0, 0.5), [0.0, 1.0, 0.0]), "green");
        assert!(near(ramp_at(&s, 0, 0.25), [0.0, 1.0, 1.0]), "cyan");
        assert!(near(ramp_at(&s, 0, 0.75), [1.0, 1.0, 0.0]), "yellow");
        // Banded: twelve colours, one per band, the same across each band.
        let mut seen: Vec<[f32; 3]> = vec![];
        for i in 0..=1200 {
            let c = ramp_at(&s, 12, i as f32 / 1200.0);
            if !seen.iter().any(|o| near(*o, c)) {
                seen.push(c);
            }
        }
        assert_eq!(seen.len(), 12);
        assert!(near(ramp_at(&s, 12, 0.01), ramp_at(&s, 12, 0.08)));
        assert!(!near(ramp_at(&s, 12, 0.08), ramp_at(&s, 12, 0.09)));
        // A theme ramp of four stops becomes five.
        let mut t = load().0.remove(0);
        t.results_ramp = ResultsRamp::Theme;
        let five = t.result_stops();
        assert_eq!(five.len(), 5);
        assert!(near(five[0], rgb(&t.ramp[0])) && near(five[4], rgb(&t.ramp[3])));
    }

    #[test]
    fn signed_plots_match_the_view() {
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
        let mut t = load().0.remove(0);
        // Theme colours: as version 1.2, first colour in the middle, info for compression,
        // the third colour for tension, never banded.
        t.results_ramp = ResultsRamp::Theme;
        t.banded = true;
        assert!(near(t.signed_at(0.0), rgb(&t.ramp[0])));
        assert!(near(t.signed_at(-1.0), rgb(&t.info)));
        assert!(near(t.signed_at(1.0), rgb(&t.ramp[2])));
        // Rainbow: compression blue, tension red.
        t.results_ramp = ResultsRamp::Rainbow;
        t.banded = false;
        assert!(near(t.signed_at(-1.0), RAINBOW[0]));
        assert!(near(t.signed_at(1.0), RAINBOW[4]));
        assert!(near(t.signed_at(0.0), RAINBOW[2]));
    }

    #[test]
    fn colours_parse() {
        assert_eq!(color("#fd5b00"), Color32::from_rgb(0xfd, 0x5b, 0));
        assert_eq!(color("#00000080").a(), 0x80);
        assert_eq!(color("nope"), Color32::from_rgb(255, 0, 255));
    }
}
