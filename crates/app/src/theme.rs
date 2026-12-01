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
}

impl Effects {
    pub fn any(&self) -> bool {
        self.scanlines + self.mesh + self.glow + self.band + self.tube > 0.0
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

/// Built-in themes, then any `themes/*.json` next to the app or in its settings folder.
/// A file with the same name replaces the built-in one. Problems are returned as text.
pub fn load() -> (Vec<Theme>, Vec<String>) {
    let mut themes: Vec<Theme> = [
        include_str!("../../../assets/themes/crt.json"),
        include_str!("../../../assets/themes/blueprint.json"),
        include_str!("../../../assets/themes/paper.json"),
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

fn find_font(name: &str) -> Option<Vec<u8>> {
    let mut dirs: Vec<PathBuf> = folders().into_iter().map(|d| d.join("fonts")).collect();
    if let Some(d) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(d).join("Microsoft/Windows/Fonts"));
    }
    if let Some(d) = std::env::var_os("WINDIR") {
        dirs.push(PathBuf::from(d).join("Fonts"));
    }
    dirs.iter().find_map(|d| std::fs::read(d.join(name)).ok())
}

impl Theme {
    /// Returns the name of the font in use.
    pub fn apply(&self, ctx: &egui::Context) -> String {
        let mut fonts = egui::FontDefinitions::default();
        let mut used = String::from("default");
        if !self.fonts.is_empty() {
            let found = self.fonts.iter().find_map(|n| Some((n, find_font(n)?)));
            let data = match found {
                Some((n, d)) => {
                    used = n.clone();
                    egui::FontData::from_owned(d)
                }
                None => {
                    used = "VT323 (bundled)".into();
                    egui::FontData::from_static(include_bytes!(
                        "../../../assets/fonts/VT323-Regular.ttf"
                    ))
                }
            };
            fonts.font_data.insert("theme".into(), Arc::new(data));
            // The default fonts stay behind it for letters it lacks, such as sigma.
            for f in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts
                    .families
                    .entry(f)
                    .or_default()
                    .insert(0, "theme".into());
            }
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
                let family = if t == TextStyle::Monospace {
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
        assert!(t.len() >= 3);
        assert_eq!(t[0].name, "CRT");
        for t in &t[..3] {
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
    fn colours_parse() {
        assert_eq!(color("#fd5b00"), Color32::from_rgb(0xfd, 0x5b, 0));
        assert_eq!(color("#00000080").a(), 0x80);
        assert_eq!(color("nope"), Color32::from_rgb(255, 0, 255));
    }
}
