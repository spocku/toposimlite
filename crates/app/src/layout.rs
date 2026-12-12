//! Where the two side panels go, and how the window adapts to its size.
//!
//! Each panel (the steps on the left, the results on the right by default) can be docked on
//! either side, float as a window inside the app, or be hidden. The arrangement is saved.
//! When the window is too narrow for the docked panels, they shrink first, then become
//! drawers that slide over the view when asked for.

/// The two side panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Steps,
    Results,
}

impl Pane {
    pub const BOTH: [Pane; 2] = [Pane::Steps, Pane::Results];
    pub fn title(self) -> &'static str {
        match self {
            Self::Steps => "Feature tree",
            Self::Results => "Results",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Steps => "steps",
            Self::Results => "results",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Left,
    Right,
    Float,
    /// In its own system window, which can go to another screen.
    Window,
}

impl Place {
    fn key(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Float => "float",
            Self::Window => "window",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "float" => Some(Self::Float),
            "window" => Some(Self::Window),
            _ => None,
        }
    }
}

pub const MIN_WIDTH: f32 = 220.0;
pub const MAX_WIDTH: f32 = 700.0;
/// The view in the middle keeps at least this much room before panels give way.
pub const MIN_CENTER: f32 = 360.0;
/// Docked panels shrink to share the room down to this width, then become drawers.
const SHRINK_MIN: f32 = 250.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneState {
    pub shown: bool,
    pub place: Place,
    pub width: f32,
    /// Floating window: left, top, width, height (points).
    pub float: [f32; 4],
    /// Own system window: left, top on the desktop, width, height (points); NaN until placed.
    pub window: [f32; 4],
}

/// Side panels: where they are, shown or hidden, and their sizes. Remembered between runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub steps: PaneState,
    pub results: PaneState,
    /// Interface size: 0 follows the window, otherwise a fixed zoom (0.7 to 1.6).
    pub zoom: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            steps: PaneState {
                shown: true,
                place: Place::Left,
                width: 300.0,
                float: [80.0, 120.0, 380.0, 560.0],
                window: [f32::NAN, f32::NAN, 380.0, 640.0],
            },
            results: PaneState {
                shown: true,
                place: Place::Right,
                width: 300.0,
                float: [900.0, 120.0, 340.0, 560.0],
                window: [f32::NAN, f32::NAN, 360.0, 640.0],
            },
            zoom: 0.0,
        }
    }
}

impl Layout {
    pub fn get(&self, p: Pane) -> &PaneState {
        match p {
            Pane::Steps => &self.steps,
            Pane::Results => &self.results,
        }
    }
    pub fn get_mut(&mut self, p: Pane) -> &mut PaneState {
        match p {
            Pane::Steps => &mut self.steps,
            Pane::Results => &mut self.results,
        }
    }

    /// Reads saved settings; version 1.0's `left`, `right` and widths still work.
    pub fn from_json(v: &serde_json::Value) -> Self {
        let mut l = Self::default();
        let width = |x: &serde_json::Value, d: f32| {
            x.as_f64()
                .map_or(d, |x| (x as f32).clamp(MIN_WIDTH, MAX_WIDTH))
        };
        for (pane, old_shown, old_width) in [
            (Pane::Steps, "left", "left_width"),
            (Pane::Results, "right", "right_width"),
        ] {
            let s = l.get_mut(pane);
            s.shown = v[old_shown].as_bool().unwrap_or(s.shown);
            s.width = width(&v[old_width], s.width);
            let n = &v[pane.key()];
            s.shown = n["shown"].as_bool().unwrap_or(s.shown);
            s.width = width(&n["width"], s.width);
            if let Some(p) = n["place"].as_str().and_then(Place::parse) {
                s.place = p;
            }
            if let Some(f) = n["float"].as_array() {
                let f: Vec<f32> = f
                    .iter()
                    .filter_map(|x| x.as_f64())
                    .map(|x| x as f32)
                    .collect();
                if f.len() == 4 && f.iter().all(|x| x.is_finite()) && f[2] >= 160.0 && f[3] >= 120.0
                {
                    s.float = [f[0], f[1], f[2], f[3]];
                }
            }
            if let Some(f) = n["window"].as_array() {
                let f: Vec<f32> = f
                    .iter()
                    .filter_map(|x| x.as_f64())
                    .map(|x| x as f32)
                    .collect();
                if f.len() == 4 && f.iter().all(|x| x.is_finite()) && f[2] >= 160.0 && f[3] >= 120.0
                {
                    s.window = [f[0], f[1], f[2], f[3]];
                }
            }
        }
        l.zoom = v["zoom"].as_f64().map_or(0.0, |z| z as f32);
        if l.zoom != 0.0 {
            l.zoom = l.zoom.clamp(0.7, 1.6);
        }
        l
    }

    pub fn to_json(self) -> serde_json::Value {
        let pane = |s: &PaneState| {
            serde_json::json!({
                "shown": s.shown,
                "place": s.place.key(),
                "width": s.width,
                "float": s.float,
                // An unplaced window is written as null and read back as unplaced.
                "window": if s.window.iter().all(|v| v.is_finite()) {
                    serde_json::json!(s.window)
                } else {
                    serde_json::Value::Null
                },
            })
        };
        serde_json::json!({
            "steps": pane(&self.steps),
            "results": pane(&self.results),
            "zoom": self.zoom,
        })
    }
}

/// How a docked panel is shown this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    /// Docked at this width.
    Docked(f32),
    /// Too little room: a drawer that slides over the view when opened.
    Drawer,
}

/// What the window looks like at its current size.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    /// Docked panels on each side, in order from the window edge inwards.
    pub left: Vec<(Pane, Fit)>,
    pub right: Vec<(Pane, Fit)>,
    /// The top bar folds its menus into one button.
    pub compact_top: bool,
    /// The top bar leaves out the project name and status words.
    pub tiny_top: bool,
}

impl Arrangement {
    pub fn fit(&self, p: Pane) -> Option<Fit> {
        self.left
            .iter()
            .chain(&self.right)
            .find(|(q, _)| *q == p)
            .map(|(_, f)| *f)
    }
}

/// Lays out the docked panels in a window `width` points wide.
pub fn arrange(layout: &Layout, width: f32) -> Arrangement {
    let docked: Vec<Pane> = Pane::BOTH
        .into_iter()
        .filter(|&p| {
            layout.get(p).shown && matches!(layout.get(p).place, Place::Left | Place::Right)
        })
        .collect();
    let room = (width - MIN_CENTER).max(0.0);
    let want: f32 = docked.iter().map(|&p| layout.get(p).width).sum();
    let mut fits: Vec<(Pane, Fit)> = vec![];
    if want <= room {
        fits = docked
            .iter()
            .map(|&p| (p, Fit::Docked(layout.get(p).width)))
            .collect();
    } else if docked.len() as f32 * SHRINK_MIN <= room {
        // Everyone shrinks by the same share, but not below the minimum.
        let mut scale = room / want;
        for _ in 0..4 {
            let used: f32 = docked
                .iter()
                .map(|&p| (layout.get(p).width * scale).max(SHRINK_MIN))
                .sum();
            if used <= room + 0.5 {
                break;
            }
            scale *= room / used;
        }
        fits = docked
            .iter()
            .map(|&p| {
                (
                    p,
                    Fit::Docked((layout.get(p).width * scale).max(SHRINK_MIN)),
                )
            })
            .collect();
    } else {
        // Keep the steps docked if they fit on their own; the rest become drawers.
        let mut left_room = room;
        for &p in &docked {
            let w = layout.get(p).width.min(left_room);
            if p == Pane::Steps && w >= MIN_WIDTH {
                fits.push((p, Fit::Docked(w)));
                left_room -= w;
            } else {
                fits.push((p, Fit::Drawer));
            }
        }
    }
    let side = |s: Place| {
        fits.iter()
            .filter(|(p, _)| layout.get(*p).place == s)
            .copied()
            .collect::<Vec<_>>()
    };
    Arrangement {
        left: side(Place::Left),
        right: side(Place::Right),
        compact_top: width < 1180.0,
        tiny_top: width < 760.0,
    }
}

/// The interface zoom for a window of `base` points (measured at zoom 1): smaller windows
/// get a smaller interface down to 75 %, so laptops at 1366 x 768 still show everything.
pub fn auto_zoom(base: [f32; 2]) -> f32 {
    (base[0] / 1280.0).min(base[1] / 760.0).clamp(0.75, 1.0)
}

/// Keeps a floating window inside the app's area, at least partly on screen.
pub fn clamp_float(f: [f32; 4], area: [f32; 4]) -> [f32; 4] {
    let w = f[2].clamp(160.0, area[2].max(160.0));
    let h = f[3].clamp(120.0, area[3].max(120.0));
    let x = f[0].clamp(area[0], (area[0] + area[2] - w).max(area[0]));
    let y = f[1].clamp(area[1], (area[1] + area[3] - h).max(area[1]));
    [x, y, w, h]
}

/// A floating window released this close to an edge of the app docks on that side.
pub fn snap(f: [f32; 4], area: [f32; 4]) -> Option<Place> {
    const NEAR: f32 = 14.0;
    if f[0] - area[0] < NEAR {
        Some(Place::Left)
    } else if area[0] + area[2] - (f[0] + f[2]) < NEAR {
        Some(Place::Right)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widths(a: &Arrangement) -> f32 {
        a.left
            .iter()
            .chain(&a.right)
            .map(|(_, f)| match f {
                Fit::Docked(w) => *w,
                Fit::Drawer => 0.0,
            })
            .sum()
    }

    #[test]
    fn wide_window_keeps_both_panels_at_their_width() {
        let l = Layout::default();
        let a = arrange(&l, 1920.0);
        assert_eq!(a.left, vec![(Pane::Steps, Fit::Docked(300.0))]);
        assert_eq!(a.right, vec![(Pane::Results, Fit::Docked(300.0))]);
        assert!(!a.compact_top);
    }

    /// From a phone-sized window to 4K, the view always keeps its room or panels give way.
    #[test]
    fn the_view_always_keeps_its_room() {
        let mut l = Layout::default();
        l.steps.width = 700.0;
        l.results.width = 650.0;
        for w in [
            480.0, 640.0, 800.0, 1024.0, 1280.0, 1366.0, 1600.0, 1920.0, 3840.0,
        ] {
            let a = arrange(&l, w);
            assert!(
                w - widths(&a) >= MIN_CENTER - 0.5 || widths(&a) == 0.0,
                "{w}: {a:?}"
            );
            for (_, f) in a.left.iter().chain(&a.right) {
                if let Fit::Docked(x) = f {
                    assert!(*x >= MIN_WIDTH - 0.01, "{w}: {a:?}");
                }
            }
            assert_eq!(
                a.left.len() + a.right.len(),
                2,
                "every shown panel is somewhere"
            );
        }
    }

    #[test]
    fn panels_shrink_before_becoming_drawers() {
        let l = Layout::default();
        // 900 leaves 540 for 600 wanted: both shrink.
        let a = arrange(&l, 900.0);
        assert!(matches!(a.fit(Pane::Steps), Some(Fit::Docked(w)) if w < 300.0));
        assert!(matches!(a.fit(Pane::Results), Some(Fit::Docked(_))));
        // 800 leaves 440: steps stay, results slide in when asked.
        let a = arrange(&l, 800.0);
        assert!(matches!(a.fit(Pane::Steps), Some(Fit::Docked(_))));
        assert_eq!(a.fit(Pane::Results), Some(Fit::Drawer));
        assert!(a.compact_top);
        // 560 leaves 200: both are drawers.
        let a = arrange(&l, 560.0);
        assert_eq!(a.fit(Pane::Steps), Some(Fit::Drawer));
        assert!(a.tiny_top);
    }

    #[test]
    fn panels_dock_on_either_side_or_float() {
        let mut l = Layout::default();
        l.results.place = Place::Left;
        let a = arrange(&l, 1920.0);
        assert_eq!(a.left.len(), 2);
        assert!(a.right.is_empty());
        l.steps.place = Place::Float;
        let a = arrange(&l, 1920.0);
        assert_eq!(a.fit(Pane::Steps), None);
        assert_eq!(a.left, vec![(Pane::Results, Fit::Docked(300.0))]);
        l.results.shown = false;
        assert!(arrange(&l, 1920.0).left.is_empty());
    }

    #[test]
    fn settings_round_trip_and_read_version_one() {
        let mut l = Layout::default();
        l.steps.place = Place::Float;
        l.steps.float = [10.0, 20.0, 300.0, 400.0];
        l.results.width = 500.0;
        l.zoom = 1.25;
        l.results.place = Place::Window;
        l.results.window = [-1400.0, 80.0, 360.0, 600.0];
        let back = Layout::from_json(&l.to_json());
        assert_eq!(back.results, l.results);
        assert_eq!(back.steps.place, Place::Float);
        assert!(
            back.steps.window[0].is_nan(),
            "an unplaced window stays unplaced"
        );
        // A panel in its own window takes no room in the main one: at 1024 points the steps
        // keep their full width, where two docked panels would have to shrink.
        assert!(arrange(&back, 1920.0).fit(Pane::Results).is_none());
        let mut one = Layout::default();
        one.results.place = Place::Window;
        assert_eq!(
            arrange(&one, 1024.0).fit(Pane::Steps),
            Some(Fit::Docked(300.0))
        );
        let old = serde_json::json!({"left": false, "right": true, "left_width": 300.0, "right_width": 9000.0});
        let l = Layout::from_json(&old);
        assert!(!l.steps.shown && l.results.shown);
        assert_eq!(l.steps.width, 300.0);
        assert_eq!(l.results.width, MAX_WIDTH);
        assert_eq!(l.steps.place, Place::Left);
        // Nonsense is ignored.
        let bad = serde_json::json!({"steps": {"place": "up", "float": [1, 2]}, "zoom": 99});
        let l = Layout::from_json(&bad);
        assert_eq!(l.steps.place, Place::Left);
        assert_eq!(l.steps.float, Layout::default().steps.float);
        assert_eq!(l.zoom, 1.6);
    }

    #[test]
    fn interface_shrinks_only_on_small_windows() {
        assert_eq!(auto_zoom([1920.0, 1080.0]), 1.0);
        assert_eq!(auto_zoom([1280.0, 760.0]), 1.0);
        assert!((auto_zoom([1024.0, 700.0]) - 0.8).abs() < 1e-6);
        assert_eq!(auto_zoom([640.0, 480.0]), 0.75);
    }

    #[test]
    fn floating_windows_stay_inside_and_snap_to_edges() {
        let area = [0.0, 50.0, 1000.0, 700.0];
        assert_eq!(
            clamp_float([-500.0, 0.0, 300.0, 400.0], area),
            [0.0, 50.0, 300.0, 400.0]
        );
        assert_eq!(
            clamp_float([900.0, 600.0, 300.0, 400.0], area),
            [700.0, 350.0, 300.0, 400.0]
        );
        // Bigger than the app: shrinks to fit.
        assert_eq!(
            clamp_float([0.0, 50.0, 5000.0, 5000.0], area),
            [0.0, 50.0, 1000.0, 700.0]
        );
        assert_eq!(snap([5.0, 60.0, 300.0, 300.0], area), Some(Place::Left));
        assert_eq!(snap([695.0, 60.0, 300.0, 300.0], area), Some(Place::Right));
        assert_eq!(snap([300.0, 60.0, 300.0, 300.0], area), None);
    }
}
