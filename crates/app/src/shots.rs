//! `--shots folder`: walks through the app by itself, saving a picture of each view and the
//! frame times. Used to check the real window.
use crate::actions::Action;
use crate::scene::Mode;
use crate::{App, Tab};
use eframe::egui::{self, Pos2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use topo_core::Design;
use topo_solver::optimize::RunState;

pub struct Shots {
    folder: PathBuf,
    walk: usize,
    step: usize,
    began: Instant,
    entered: bool,
    /// Set by the picture callback once the file is written.
    saved: Arc<AtomicBool>,
    asked: bool,
    solving: Vec<f32>,
    idle: Vec<f32>,
    notes: Vec<String>,
    /// This step only: frame gaps and processor time.
    step_gaps: Vec<f32>,
    step_work: Vec<f32>,
}

/// Walks by name; `--walk` picks one.
const WALKS: [(&str, &[&str]); 17] = [
    (
        "modeling",
        &[
            "m-new",
            "m-sketch",
            "m-extrude",
            "m-hole",
            "m-fillet",
            "m-face-sketch",
            "m-cut",
            "m-part",
            "m-tree-1024",
            "m-plane-choice",
            "m-delete",
            "m-dark-sketch",
            "z-results-light",
            "z-results-dark",
        ],
    ),
    (
        "design",
        &[
            "1-sketch",
            "2-preview",
            "3-von-mises",
            "4-load-paths",
            "5-bend",
            "6-section",
            "7-solving",
            "8-optimized",
            "9-tension",
            "10-azure",
            "11-paper",
            "12-2d",
            "13-console-preview",
            "14-console-stress",
        ],
    ),
    (
        "bone",
        &[
            "1-verify",
            "2-corner",
            "3-bone",
            "3b-bone-inside",
            "4-bone-final",
            "5-stress",
            "6-print",
        ],
    ),
    ("verify", &["1-verify", "2-corner"]),
    (
        "finish",
        &["1-tour", "2-azure", "3-no-left-panel", "4-report"],
    ),
    (
        "impact",
        &[
            "0-part",
            "6-aluminium",
            "test-free-fall",
            "test-charpy",
            "test-izod",
            "test-failure",
            "7-drawn-bar",
            "test-charpy-drawn",
            "test-izod-drawn",
        ],
    ),
    (
        "import",
        &[
            "i-dialog",
            "i-sketch",
            "i-preview",
            "i-stress",
            "i-optimize",
            "i-verify",
            "i-exports",
        ],
    ),
    (
        "sizes",
        &[
            "s-sketch-640",
            "s-model-800",
            "s-drawer-800",
            "s-model-1024",
            "s-model-1366",
            "s-float-1366",
            "s-dock-left-1366",
            "s-tests-1024",
        ],
    ),
    (
        "tests",
        &[
            "0-part",
            "test-tension",
            "test-compression",
            "test-suspended",
            "test-rotation",
            "test-buckling",
            "6-aluminium",
            "test-fatigue",
            "test-fracture",
            "8-optimize",
            "9-fatigue-optimized",
        ],
    ),
    (
        "drawn",
        &["7-drawn-bar", "test-charpy-drawn", "test-izod-drawn"],
    ),
    ("faces", &["i-dialog", "f-faces", "f-sketch", "f-stress"]),
    (
        "playback",
        &[
            "0-part",
            "6-aluminium",
            "p-tension-ramp",
            "p-optimize-live",
            "p-probe",
            "p-charpy-swing",
            "p-charpy-broken",
        ],
    ),
    ("window", &["w-main", "w-window", "w-panel", "w-docked"]),
    (
        "studies",
        &[
            "r-analyze",
            "r-tension",
            "r-report",
            "r-delete-ask",
            "r-home",
        ],
    ),
    (
        "shell",
        &[
            "h-home-1280",
            "s-part-1280",
            "s-stress-1280",
            "s-space-1280",
            "s-props-1280",
            "s-stress-1920",
            "s-tests-1920",
            "s-banded-1920",
            "s-features-1024",
            "s-hidden-1280",
            "s-wire-1280",
        ],
    ),
    (
        "loads",
        &[
            "m-new",
            "m-sketch",
            "m-extrude",
            "l-fixture",
            "l-force-behind",
            "l-mass",
            "l-gravity",
            "l-stress",
        ],
    ),
    (
        "workbench",
        &[
            "wb-home",
            "m-new",
            "m-sketch",
            "m-extrude",
            "m-fillet",
            "l-fixture",
            "l-force-behind",
            "l-stress",
            "wb-example",
            "0-part",
            "6-aluminium",
            "p-charpy-swing",
            "p-optimize-live",
            "wb-report",
        ],
    ),
];

impl Shots {
    pub fn new(folder: PathBuf, walk: &str) -> Self {
        let _ = std::fs::create_dir_all(&folder);
        Self {
            folder,
            walk: WALKS.iter().position(|w| w.0 == walk).unwrap_or(0),
            step: 0,
            began: Instant::now(),
            entered: false,
            saved: Arc::default(),
            asked: false,
            solving: vec![],
            idle: vec![],
            notes: vec![],
            step_gaps: vec![],
            step_work: vec![],
        }
    }

    /// A pretend pointer, so the glow can be seen.
    pub fn pointer(&self, t: f32) -> Pos2 {
        Pos2::new(
            560.0 + 180.0 * (t * 0.9).sin(),
            420.0 + 90.0 * (t * 1.3).cos(),
        )
    }
}

fn summary(name: &str, v: &[f32]) -> String {
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    if s.is_empty() {
        return format!("{name}: no frames");
    }
    format!(
        "{name}: {} frames, median {:.2} ms, 99% {:.2} ms, worst {:.1} ms, over 16 ms: {}",
        s.len(),
        s[s.len() / 2],
        s[(s.len() - 1) * 99 / 100],
        s[s.len() - 1],
        s.iter().filter(|x| **x > 16.0).count()
    )
}

impl App {
    /// The theme walks use for their everyday pictures: Workbench, or the one `--theme` names.
    fn light_walk_theme(&self) -> &str {
        self.walk_theme.as_deref().unwrap_or("Workbench")
    }

    /// The final shape has been asked of the scene builder, so a current scene shows it.
    fn final_requested(&self) -> bool {
        self.submitted.is_some_and(|k| k.3)
    }

    /// The finished test's result is what the scene was last asked to draw.
    /// Also true when the test ended with an error, so the walk-through goes on.
    fn test_shown(&self) -> bool {
        !self.bench.running()
            && self.bench.run.is_some()
            && self.bench.outcome().is_none_or(|o| {
                o.view.is_none() || self.submitted.is_some_and(|k| k.1 == self.bench.key())
            })
    }

    /// Holds the test's playback at a share of the run, or at the striker's peak force when
    /// `None`. True once held.
    fn pin_player(&mut self, share: Option<f64>) -> bool {
        let Some(o) = self.bench.outcome() else {
            // Ended without a result: go on, the notes say why.
            return !self.bench.running() && self.bench.run.is_some();
        };
        let Some(v) = o.view.as_ref().filter(|v| !v.frames.is_empty()) else {
            return true;
        };
        let (a, b) = crate::player::span(&v.frames);
        let t = match share {
            Some(s) => a + s * (b - a),
            None => o
                .curves
                .first()
                .and_then(|c| c.lines.first())
                .and_then(|l| l.1.iter().max_by(|p, q| p[1].total_cmp(&q[1])))
                .map_or(a + 0.5 * (b - a), |p| p[0]),
        };
        self.player.playing = false;
        self.player.t = t.clamp(a, b);
        true
    }

    /// Holds the probe over the highest value shown.
    fn pin_probe(&mut self) {
        let sc = self.scene.clone();
        let Some(i) = (0..sc.raw.len()).max_by(|&a, &b| sc.raw[a].total_cmp(&sc.raw[b])) else {
            return;
        };
        let v = sc.vertices[i];
        let p = [0, 1, 2].map(|a| (v[a] + v[7 + a]) as f64);
        let (rect, size) = (self.view_rect, sc.size);
        let Some(at) = crate::pick::project(&self.camera, size, rect, p) else {
            return;
        };
        // The peak often sits on the outline, where a ray can just miss: step in a little.
        let meets = |q: Pos2| {
            let (o, d) = crate::pick::ray(&self.camera, size, rect, q);
            sc.probe.as_ref().is_some_and(|g| g.hit(o, d).is_some())
        };
        let near = (0..6).flat_map(|r| {
            (0..8).map(move |k| {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                at + egui::Vec2::new(a.cos(), a.sin()) * (2.0 * r as f32)
            })
        });
        self.probe_pin = near.into_iter().find(|q| meets(*q)).or(Some(at));
    }

    fn start_named_test(&mut self, ctx: &egui::Context, id: &str) {
        // "charpy-drawn": the same test on the drawn part.
        let (id, drawn) = match id.strip_suffix("-drawn") {
            Some(base) => (base, true),
            None => (id, false),
        };
        if let Some(i) = self.bench.tests.iter().position(|t| t.id() == id) {
            if drawn {
                // A result left from the last test must not count as this one's.
                self.bench.run = None;
                let t = &self.bench.tests[i];
                let mut v = topo_tests::Values::defaults(t.as_ref(), &self.doc.design);
                v.set("specimen", 1.0);
                v.set("along", 0.0);
                v.set("struck", 2.0);
                self.bench.values.insert(t.id(), v);
            }
            self.bench.pick = i;
            self.start_test(ctx);
        }
    }

    /// Returns true when finished.
    pub fn run_shots(&mut self, ctx: &egui::Context, gap: f32, work: f32) -> bool {
        let Some(mut s) = self.shots.take() else {
            return false;
        };
        ctx.request_repaint();
        let busy = self.busy() || self.verifying() || self.bench.running();
        // The first half second of each step includes set-up work.
        if s.entered && s.began.elapsed().as_secs_f32() > 0.5 && !s.asked {
            s.step_gaps.push(gap);
            s.step_work.push(work);
            if busy {
                s.solving.push(gap);
            } else {
                s.idle.push(gap);
            }
        }
        let steps = WALKS[s.walk].1;
        if s.step >= steps.len() {
            let mut text = vec![summary("idle", &s.idle), summary("solving", &s.solving)];
            text.push(format!("display {}", self.ui_gpu));
            text.push(format!("solver {}", self.solver_name));
            text.push(format!("font {}", self.font));
            text.extend(s.notes.iter().cloned());
            let _ = std::fs::write(s.folder.join("report.txt"), text.join("\n"));
            self.shots = Some(s);
            return true;
        }
        let name = steps[s.step];
        if !s.entered && self.gpu.lock().unwrap().is_none() {
            self.shots = Some(s);
            return false;
        }
        if !s.entered {
            s.entered = true;
            s.began = Instant::now();
            match name {
                "1-sketch" => self.load(Design::examples().remove(1)),
                "2-preview" => self.show_tab(Tab::Model),
                "3-von-mises" => {
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::VonMises;
                }
                "4-load-paths" => self.options.mode = Mode::LoadPaths,
                "5-bend" => {
                    self.options.mode = Mode::Displacement;
                    self.options.bend = 0.08;
                }
                "6-section" => {
                    self.options.bend = 0.0;
                    self.options.mode = Mode::VonMises;
                    self.section_on = true;
                    self.section = (2, 0.5);
                }
                "7-solving" => {
                    self.section_on = false;
                    let mut d = Design::examples().remove(0);
                    d.cells = 128;
                    d.size = [0.2, 0.1, 0.1];
                    d.supports[0].region.max[2] = 0.1;
                    d.loads[0].region.max[2] = 0.1;
                    d.optimize.max_iterations = 30;
                    self.load(d);
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Optimize);
                    self.options.mode = Mode::Density;
                }
                "9-tension" => self.options.mode = Mode::Principal,
                "10-azure" => self.set_theme(ctx, 2),
                "11-paper" => self.set_theme(ctx, 3),
                "13-console-preview" => {
                    self.set_theme(ctx, 1);
                    self.load(Design::examples().remove(1));
                    self.show_tab(Tab::Model);
                }
                "14-console-stress" => {
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::LoadPaths;
                }
                "12-2d" => {
                    self.set_theme(ctx, 0);
                    let mut d = Design::examples().remove(4);
                    d.optimize.max_iterations = 40;
                    self.load(d);
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Optimize);
                    self.options.mode = Mode::Density;
                    self.do_action(ctx, Action::ViewFront);
                }
                "1-verify" => {
                    self.load(Design::examples().remove(1));
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Analyze);
                }
                "2-corner" => {
                    self.options.mode = Mode::Principal;
                    self.section_on = true;
                    self.section = (2, 0.5);
                }
                "3-bone" => {
                    self.section_on = false;
                    let mut d = Design::examples().remove(0);
                    d.size = [0.12, 0.06, 0.04];
                    d.cells = 96;
                    d.supports[0].region.max = [0.0, 0.06, 0.04];
                    d.loads[0].region = topo_core::design::Region {
                        min: [0.12, 0.0, 0.0],
                        max: [0.12, 0.0, 0.04],
                    };
                    d.shapes[0].geometry = topo_core::design::Geometry::Rect {
                        min: [0.0; 2],
                        max: [0.12, 0.06],
                    };
                    d.optimize.radius = 2.5;
                    d.optimize.volume_fraction = 0.45;
                    d.optimize.bone = Some(topo_core::design::Bone {
                        fraction: 0.55,
                        pore: 0.016,
                    });
                    self.load(d);
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Optimize);
                }
                "3b-bone-inside" => {
                    // Cut half way through the thickness to show the pores behind the skin.
                    self.section_on = true;
                    self.section = (2, 0.5);
                }
                "4-bone-final" => {
                    self.section_on = false;
                    self.do_action(ctx, Action::Verify);
                }
                "5-stress" => {
                    let mut d = Design::examples().remove(1);
                    d.cells = 40;
                    d.optimize.max_iterations = 150;
                    d.optimize.goal = topo_core::design::Goal::Light;
                    d.optimize.stress = Some(topo_core::design::StressLimit {
                        limit: 120e6,
                        skip: 2.5,
                    });
                    self.load(d);
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Optimize);
                    self.options.mode = Mode::VonMises;
                }
                "6-print" => {
                    // The run before may still be going; it is dropped, which cancels it.
                    self.run = None;
                    let mut d = Design::examples().remove(4);
                    d.cells = 120;
                    d.optimize.overhang = Some(topo_core::design::BuildDir {
                        axis: 1,
                        positive: true,
                    });
                    self.load(d);
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Optimize);
                    self.do_action(ctx, Action::ViewFront);
                }
                "1-tour" => {
                    self.load(Design::examples().remove(1));
                    self.tour_shown_in_walk = true;
                    self.tour = Some(3);
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::VonMises;
                }
                "2-azure" => {
                    self.tour_shown_in_walk = false;
                    self.tour = None;
                    if let Some(i) = self.themes.iter().position(|t| t.name == "Azure") {
                        self.set_theme(ctx, i);
                    }
                    self.options.mode = Mode::Principal;
                }
                "3-no-left-panel" => self.layout.steps.shown = false,
                "r-analyze" => {
                    self.load(Design::examples().remove(1));
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::VonMises;
                }
                "r-tension" => self.start_named_test(ctx, "tension"),
                "r-report" => {
                    self.set_ribbon(crate::shell::Ribbon::Report);
                    let d = &self.doc.design;
                    let page = crate::history::report_html(d, &[]);
                    let _ = std::fs::write(s.folder.join("studies.html"), page);
                    match crate::history::report_pdf(d, &[]) {
                        Ok(b) => {
                            let _ = std::fs::write(s.folder.join("studies.pdf"), b);
                        }
                        Err(e) => s.notes.push(format!("r-report: PDF: {e}")),
                    }
                    let kept: Vec<String> = d
                        .history
                        .iter()
                        .map(|h| {
                            format!(
                                "{} '{}' rows {} curves {} picture {}",
                                h.kind,
                                h.title,
                                h.rows.len(),
                                h.curves.len(),
                                h.picture_png.as_ref().map_or(0, |p| p.len())
                            )
                        })
                        .collect();
                    s.notes.push(format!("r-report: {}", kept.join(" / ")));
                }
                "r-delete-ask" => {
                    self.report_pick = Some(0);
                    self.do_action(ctx, Action::DeleteStudy);
                }
                "r-home" => self.go_home(),
                "4-report" => {
                    self.layout.steps.shown = true;
                    let path = s.folder.join("report.html");
                    self.report_to(ctx, path);
                }
                "i-dialog" => {
                    let path = std::path::Path::new("assets/examples/ring.stl");
                    match crate::import::Importing::from_file(path) {
                        Ok(i) => self.importing = Some(i),
                        Err(e) => s.notes.push(format!("import failed: {e}")),
                    }
                }
                "i-sketch" => {
                    if let Some(i) = self.importing.take() {
                        self.add_part(&i);
                    }
                    let d = &mut self.doc.design;
                    let [w, h, t] = d.size;
                    d.cells = 72;
                    d.supports = vec![topo_core::design::Support {
                        name: "Left".into(),
                        region: topo_core::design::Region {
                            min: [0.0, 0.0, 0.0],
                            max: [0.0, h, t],
                        },
                        fix: [true; 3],
                        kind: topo_core::design::SupportKind::Fixed,
                        faces: None,
                        picks: vec![],
                    }];
                    d.loads = vec![topo_core::design::Load {
                        name: "Right".into(),
                        region: topo_core::design::Region {
                            min: [w, 0.0, 0.0],
                            max: [w, h, t],
                        },
                        kind: topo_core::design::LoadKind::Force([0.0, -800.0, 0.0]),
                        case: 0,
                        faces: None,
                        picks: vec![],
                    }];
                    self.show_tab(Tab::Sketch);
                }
                "i-preview" => self.show_tab(Tab::Model),
                "w-main" => {
                    self.load(Design::examples().remove(1));
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::VonMises;
                }
                "w-window" => {
                    self.layout.results.place = crate::layout::Place::Window;
                    self.layout.results.window = [f32::NAN, f32::NAN, 360.0, 560.0];
                }
                "w-docked" => self.layout.results.place = crate::layout::Place::Right,
                "f-faces" => {
                    if let Some(i) = self.importing.take() {
                        self.add_part(&i);
                    }
                    let d = &mut self.doc.design;
                    d.cells = 72;
                    let face = |x: f64| {
                        Some(topo_core::design::Faces {
                            solid: 0,
                            seed: [x, 0.038, 0.008],
                            angle: 30.0,
                            spread: 40.0,
                        })
                    };
                    let none = topo_core::design::Region {
                        min: [0.0; 3],
                        max: [0.0; 3],
                    };
                    d.supports = vec![topo_core::design::Support {
                        name: "Left rim".into(),
                        region: d.faces_box(&face(0.0).unwrap()).unwrap_or(none),
                        fix: [true; 3],
                        kind: topo_core::design::SupportKind::Fixed,
                        faces: face(0.0),
                        picks: vec![],
                    }];
                    d.loads = vec![topo_core::design::Load {
                        name: "Right rim".into(),
                        region: d.faces_box(&face(0.076).unwrap()).unwrap_or(none),
                        kind: topo_core::design::LoadKind::Force([0.0, -800.0, 0.0]),
                        case: 0,
                        faces: face(0.076),
                        picks: vec![],
                    }];
                    self.show_tab(Tab::Sketch);
                }
                "f-sketch" => {
                    self.show_tab(Tab::Sketch);
                    self.sketch.selected = Some(crate::sketch::Pick::Support(0));
                }
                "f-stress" => {
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::VonMises;
                }
                "i-exports" => {
                    let f = &self.scene.surface;
                    let at = self.doc.design.size[2] / 2.0;
                    let lines = topo_report::dxf::slice(&f.points, &f.triangles, 2, at);
                    let _ =
                        std::fs::write(s.folder.join("outline.dxf"), topo_report::dxf::dxf(&lines));
                    let started = Instant::now();
                    let d = topo_report::drawing::drawing(
                        &f.points,
                        &f.triangles,
                        &self.title_block_for_walk(),
                    );
                    s.notes.push(format!(
                        "drawing: {} {} {} visible, {} hidden pieces in {:.2} s; dxf {} outlines",
                        d.sheet_name,
                        d.scale_text,
                        d.visible_segments,
                        d.hidden_segments,
                        started.elapsed().as_secs_f64(),
                        lines.len()
                    ));
                    let _ = std::fs::write(s.folder.join("drawing.svg"), &d.svg);
                    let path = s.folder.join("report.pdf");
                    self.pdf_to(ctx, path);
                }
                "i-stress" => {
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::VonMises;
                }
                "i-optimize" => {
                    self.doc.design.optimize.max_iterations = 40;
                    self.do_action(ctx, Action::Optimize);
                    self.options.mode = Mode::Density;
                }
                "h-home-1280" | "wb-home" => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        1280.0, 800.0,
                    )));
                    self.go_home();
                    if let Some(i) = self
                        .themes
                        .iter()
                        .position(|t| t.name == self.light_walk_theme())
                    {
                        self.set_theme(ctx, i);
                    }
                    if name == "wb-home" {
                        // Smooth blue-to-red results, whatever the saved choice is.
                        self.layout = Default::default();
                        self.ramp_choice = Some((crate::theme::ResultsRamp::Rainbow, false));
                        self.apply_ramp_choice();
                    }
                    // Pretend recent work: two that exist and one that was moved away.
                    let entry = |path: &str, name: &str, tests: &[&str]| crate::recent::Entry {
                        path: path.into(),
                        name: name.into(),
                        opened: "2026-12-12".into(),
                        tests: tests.iter().map(|t| t.to_string()).collect(),
                        thumbnail_png: None,
                    };
                    self.recent = vec![
                        entry("Cargo.toml", "Bracket", &["Tension", "Charpy"]),
                        entry("README.md", "Flanged shaft", &[]),
                        entry("gone/old.topo", "Old project", &["Fatigue"]),
                    ]
                    .into_iter()
                    .map(|e| {
                        let ok = e.exists();
                        (e, ok)
                    })
                    .collect();
                }
                n if n.starts_with("s-") => {
                    let size = n.rsplit('-').next().unwrap_or("1366");
                    let (w, h) = match size {
                        "640" => (640.0, 480.0),
                        "1280" => (1280.0, 800.0),
                        "1920" => (1920.0, 1080.0),
                        "800" => (800.0, 600.0),
                        "1024" => (1024.0, 700.0),
                        _ => (1366.0, 768.0),
                    };
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
                    match n {
                        "s-sketch-640" => {
                            self.load(Design::examples().remove(1));
                            self.show_tab(Tab::Sketch);
                        }
                        "s-model-800" => {
                            self.show_tab(Tab::Model);
                            self.do_action(ctx, Action::Analyze);
                            self.options.mode = Mode::VonMises;
                        }
                        "s-drawer-800" => self.drawer = Some(crate::layout::Pane::Results),
                        "s-float-1366" => {
                            self.layout.results.place = crate::layout::Place::Float;
                            self.layout.results.float = [700.0, 140.0, 360.0, 480.0];
                        }
                        "s-part-1280" => {
                            self.layout = Default::default();
                            if let Some(i) = self
                                .themes
                                .iter()
                                .position(|t| t.name == self.light_walk_theme())
                            {
                                self.set_theme(ctx, i);
                            }
                            self.load(Design::examples().remove(1));
                            self.show_tab(Tab::Model);
                        }
                        "s-stress-1280" | "s-stress-1920" => {
                            self.panel = crate::shell::Panel::Tree;
                            self.show_tab(Tab::Model);
                            self.do_action(ctx, Action::Analyze);
                            self.options.mode = Mode::VonMises;
                        }
                        "s-space-1280" => self.show_tab(Tab::Sketch),
                        "s-props-1280" => {
                            self.show_tab(Tab::Model);
                            self.open_properties(crate::shell::Editing::Load(0));
                        }
                        "s-tests-1920" => self.show_tab(Tab::Tests),
                        "s-banded-1920" => {
                            self.show_tab(Tab::Model);
                            self.ramp_choice = Some((crate::theme::ResultsRamp::Rainbow, true));
                            self.apply_ramp_choice();
                        }
                        "s-features-1024" => {
                            self.set_ribbon(crate::shell::Ribbon::Features);
                            self.ramp_choice = Some((crate::theme::ResultsRamp::Rainbow, false));
                            self.apply_ramp_choice();
                        }
                        "s-hidden-1280" | "s-wire-1280" => {
                            let (theme, style) = if n == "s-hidden-1280" {
                                ("Azure", crate::view::Style::HiddenLines)
                            } else {
                                ("White Paper", crate::view::Style::Wireframe)
                            };
                            // `--theme` shows the line styles in that theme instead.
                            let theme = self.walk_theme.clone().unwrap_or(theme.into());
                            if let Some(i) = self.themes.iter().position(|t| t.name == theme) {
                                self.set_theme(ctx, i);
                            }
                            self.load(Design::examples().remove(1));
                            self.show_tab(Tab::Model);
                            self.style = style;
                        }
                        "s-dock-left-1366" => {
                            self.layout.results.place = crate::layout::Place::Left
                        }
                        "s-tests-1024" => {
                            self.layout = Default::default();
                            self.show_tab(Tab::Tests);
                        }
                        _ => {}
                    }
                }
                "m-new" => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        1280.0, 800.0,
                    )));
                    self.layout = Default::default();
                    if let Some(i) = self
                        .themes
                        .iter()
                        .position(|t| t.name == self.light_walk_theme())
                    {
                        self.set_theme(ctx, i);
                    }
                    self.new_part();
                }
                "m-sketch" => {
                    let (p, n) = crate::modeling::standard_plane(0);
                    self.sketch_on(p, n);
                    self.edit_current_sketch(|sk| {
                        crate::sketcher::scripted_rectangle(sk, [0.0, 0.0], [0.06, 0.04])
                    });
                }
                "m-extrude" => {
                    self.close_properties(crate::shell::FormResult::Ok);
                    self.start_feature(crate::shell::FeatureKind::Extrude);
                    self.set_last_feature(|f| {
                        if let topo_core::cad::Feature::Extrude { depth, .. } = f {
                            *depth = 0.02;
                        }
                    });
                }
                "m-hole" => {
                    self.close_properties(crate::shell::FormResult::Ok);
                    self.start_feature(crate::shell::FeatureKind::Hole);
                    self.set_last_feature(|f| {
                        if let topo_core::cad::Feature::Hole {
                            at,
                            normal,
                            diameter,
                            ..
                        } = f
                        {
                            *at = [0.02, 0.04, 0.01];
                            *normal = [0.0, 1.0, 0.0];
                            *diameter = 0.008;
                        }
                    });
                }
                "m-fillet" => {
                    self.close_properties(crate::shell::FormResult::Ok);
                    self.start_feature(crate::shell::FeatureKind::Fillet);
                    self.set_last_feature(|f| {
                        if let topo_core::cad::Feature::Fillet { edges, radius } = f {
                            *edges = vec![[0.06, 0.04, 0.01]];
                            *radius = 0.006;
                        }
                    });
                }
                "m-face-sketch" => {
                    self.close_properties(crate::shell::FormResult::Ok);
                    // Sketch on the part's top face: a circle to cut.
                    let plane = crate::modeling::face_plane([0.04, 0.04, 0.01], [0.0, 1.0, 0.0]);
                    self.sketch_on(plane, "Face");
                    self.edit_current_sketch(|sk| {
                        crate::sketcher::scripted_circle(sk, [0.045, -0.01], 0.01)
                    });
                }
                "m-cut" => {
                    self.close_properties(crate::shell::FormResult::Ok);
                    self.start_feature(crate::shell::FeatureKind::Cut);
                }
                "m-part" => {
                    self.close_properties(crate::shell::FormResult::Ok);
                    self.camera
                        .look(crate::viewtools::ISO.0, crate::viewtools::ISO.1);
                }
                "m-tree-1024" => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        1024.0, 700.0,
                    )));
                    self.modeler.selected = Some(crate::modeling::Sel::Feature(1));
                }
                "m-plane-choice" => {
                    self.modeler.selected = None;
                    self.start_feature(crate::shell::FeatureKind::Sketch);
                }
                "m-delete" => {
                    self.close_properties(crate::shell::FormResult::Cancel);
                    self.delete_feature(0);
                }
                "m-dark-sketch" => {
                    self.modeler.deleting = None;
                    self.set_theme(ctx, 0);
                    self.edit_sketch(0);
                }
                "z-results-light" | "z-results-dark" => {
                    let theme = if name == "z-results-light" {
                        "Workbench"
                    } else {
                        "CRT Console"
                    };
                    match self.themes.iter().position(|t| t.name == theme) {
                        Some(i) => self.set_theme(ctx, i),
                        None => self.set_theme(ctx, 0),
                    }
                    if name == "z-results-light" {
                        self.modeler.editor = None;
                        self.panel = crate::shell::Panel::Tree;
                        self.load(Design::examples().remove(1));
                        self.show_tab(Tab::Model);
                        self.do_action(ctx, Action::Analyze);
                        self.options.mode = Mode::VonMises;
                    }
                    // Zoomed well out: the edges must still sit on the part, not show through.
                    self.camera.distance = 6.0;
                }
                "l-fixture" => {
                    use crate::pick::PickFilter;
                    use crate::shell::{Add, Editing, FormResult, Ribbon};
                    self.close_properties(FormResult::Ok);
                    self.set_ribbon(Ribbon::Simulation);
                    self.doc.design.supports.clear();
                    self.doc.design.loads.clear();
                    // Hold the left end: looked at from the left, the face in the middle.
                    let h = std::f32::consts::FRAC_PI_2;
                    self.add_item(Add::Fixture);
                    if let Some(hit) = self.walk_pick(-h, 0.0, PickFilter::FACES) {
                        s.notes.push(format!("l-fixture: picked {hit:?}"));
                        self.study_click(Editing::Fixture(0), hit);
                    }
                    self.camera
                        .look(crate::viewtools::ISO.0, crate::viewtools::ISO.1);
                }
                "l-force-behind" => {
                    use crate::loads::{reference_of, Aim};
                    use crate::pick::{Hit, PickFilter};
                    use crate::shell::{Add, Editing, FormResult};
                    self.close_properties(FormResult::Ok);
                    self.add_item(Add::Force);
                    let e = Editing::Load(self.doc.design.loads.len() - 1);
                    self.study_open(e);
                    // Seen from behind and a little above: the back face, picked there.
                    let (yaw, pitch) = (std::f32::consts::PI + 0.5, 0.35);
                    let face = self.walk_pick(yaw, pitch, PickFilter::FACES);
                    if let Some(hit) = face {
                        s.notes.push(format!("l-force-behind: face {hit:?}"));
                        self.study_click(e, hit);
                    }
                    // Along the face's long top edge, turned 30 degrees into the face.
                    let edge = face.and_then(|f| self.walk_edge_of(f)).map(|e| match e {
                        Hit::Edge { a, b } => {
                            let all = topo_cad::mesh::sharp_edges(
                                self.doc.design.solids[0].part.triangles(),
                            );
                            let ends = crate::loads::edge_ends(&all);
                            let (a, b) = crate::loads::whole_edge(&all, &ends, a, b);
                            Hit::Edge { a, b }
                        }
                        other => other,
                    });
                    if let Some(edge) = edge {
                        s.notes.push(format!("l-force-behind: edge {edge:?}"));
                        self.study.aim = Aim::Edge;
                        self.study.reference = reference_of(&edge);
                        self.study.tilt = 30.0;
                        self.study.magnitude = 800.0;
                        self.study.hover = Some(edge);
                    }
                    if let Some(Hit::Face { .. }) = face {
                        self.camera.look(yaw, pitch);
                    }
                }
                "l-mass" => {
                    use crate::pick::Hit;
                    use crate::shell::{Add, Editing, FormResult};
                    self.close_properties(FormResult::Ok);
                    self.add_item(Add::Mass);
                    let e = Editing::Mass(self.doc.design.loads.len() - 1);
                    if let topo_core::design::LoadKind::Mass { kg } =
                        &mut self.doc.design.loads[e_index(e)].kind
                    {
                        *kg = 25.0;
                    }
                    // The top right front corner, seen from the usual view.
                    self.camera
                        .look(crate::viewtools::ISO.0, crate::viewtools::ISO.1);
                    let corner = self.walk_corner();
                    if let Some(c) = corner {
                        s.notes.push(format!("l-mass: corner {c:?}"));
                        self.study_click(e, Hit::Vertex(c));
                    }
                    self.camera
                        .look(crate::viewtools::ISO.0, crate::viewtools::ISO.1);
                }
                "l-gravity" => {
                    use crate::loads::{reference_of, Aim};
                    use crate::pick::PickFilter;
                    use crate::shell::{Add, FormResult};
                    self.close_properties(FormResult::Ok);
                    self.add_item(Add::Gravity);
                    self.study_open(crate::shell::Editing::Gravity(
                        self.doc.design.loads.len() - 1,
                    ));
                    // Along the normal of the front face (as if the part lay on its back).
                    let front = self.walk_pick(0.0, 0.0, PickFilter::FACES);
                    if let Some(f) = front {
                        s.notes.push(format!("l-gravity: face {f:?}"));
                        self.study.aim = Aim::Face;
                        self.study.reference = reference_of(&f);
                        self.study.flip = true;
                        self.study.aiming = false;
                    }
                    self.camera
                        .look(crate::viewtools::ISO.0, crate::viewtools::ISO.1);
                }
                "l-stress" => {
                    self.close_properties(crate::shell::FormResult::Ok);
                    let d = &self.doc.design;
                    for l in &d.loads {
                        s.notes.push(format!(
                            "l-stress: {} {:?} on {:?}",
                            l.name, l.kind, l.picks
                        ));
                    }
                    for f in &d.supports {
                        s.notes
                            .push(format!("l-stress: {} on {:?}", f.name, f.picks));
                    }
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::VonMises;
                }
                "wb-example" => {
                    // A ready-made part from the feature tree, analysed as it opens.
                    self.close_properties(crate::shell::FormResult::Ok);
                    let t = Instant::now();
                    let made = crate::home::example("Bracket with holes");
                    let built = t.elapsed().as_secs_f64() * 1e3;
                    match made {
                        Some(d) => self.load(d),
                        None => s.notes.push("wb-example: no bracket example".into()),
                    }
                    let loaded = t.elapsed().as_secs_f64() * 1e3 - built;
                    self.show_tab(Tab::Model);
                    self.camera
                        .look(crate::viewtools::ISO.0, crate::viewtools::ISO.1);
                    // Asked for at once, before the part's first build: the result must stay.
                    let t = Instant::now();
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::VonMises;
                    s.notes.push(format!(
                        "wb-example: made in {built:.0} ms, opened in {loaded:.0} ms, \
                         Analyze started in {:.0} ms",
                        t.elapsed().as_secs_f64() * 1e3
                    ));
                }
                "wb-report" => self.set_ribbon(crate::shell::Ribbon::Report),
                "7-drawn-bar" => {
                    // The ISO 148 bar's size, drawn, without its notch.
                    let mut d = Design::examples().remove(0);
                    d.name = "Drawn bar".into();
                    d.size = [0.055, 0.01, 0.01];
                    d.cells = 55;
                    d.shapes[0].geometry = topo_core::design::Geometry::Rect {
                        min: [0.0, 0.0],
                        max: [0.055, 0.01],
                    };
                    // The example's support and load, moved onto the bar's ends.
                    d.supports[0].region.max = [0.0, 0.01, 0.01];
                    d.loads[0].region.min = [0.055, 0.0, 0.0];
                    d.loads[0].region.max = [0.055, 0.0, 0.01];
                    if let Some(m) = topo_core::library()
                        .into_iter()
                        .find(|m| m.name.contains("6061"))
                    {
                        d.material = m;
                    }
                    self.load(d);
                    self.bench.optimized = false;
                    self.show_tab(Tab::Tests);
                }
                "0-part" => {
                    self.load(Design::examples().remove(0));
                    self.bench.optimized = false;
                    self.show_tab(Tab::Tests);
                }
                "6-aluminium" => {
                    // Structural steel has no fatigue or toughness data; this alloy has both.
                    if let Some(m) = topo_core::library()
                        .into_iter()
                        .find(|m| m.name.contains("6061"))
                    {
                        self.doc.design.material = m;
                    }
                }
                "8-optimize" => {
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Optimize);
                }
                "p-charpy-swing" => self.start_named_test(ctx, "charpy"),
                "p-tension-ramp" => self.start_named_test(ctx, "tension"),
                "p-optimize-live" => {
                    self.show_tab(Tab::Model);
                    self.do_action(ctx, Action::Optimize);
                    self.options.mode = Mode::Density;
                }
                "p-probe" => self.options.mode = Mode::VonMises,
                "9-fatigue-optimized" => {
                    self.bench.optimized = true;
                    self.start_named_test(ctx, "fatigue");
                }
                other => {
                    if let Some(id) = other.strip_prefix("test-") {
                        self.start_named_test(ctx, id);
                    }
                }
            }
        }
        let t = s.began.elapsed().as_secs_f32();
        let solved = match name {
            "3-von-mises" | "8-optimized" | "12-2d" | "14-console-stress" => {
                !busy && self.run.is_some()
            }
            "7-solving" => t > 8.0,
            "p-charpy-swing" => self.test_shown() && self.pin_player(None),
            "p-charpy-broken" => self.pin_player(Some(1.0)),
            "p-tension-ramp" => self.test_shown() && self.pin_player(Some(0.5)),
            "p-optimize-live" => t > 4.0,
            "p-probe" => {
                let shown = !busy && self.run.is_some() && self.scene.legend.present;
                if shown && self.probe_pin.is_none() && self.scene_is_current() {
                    self.pin_probe();
                }
                shown && self.probe_pin.is_some()
            }
            "1-verify" | "i-verify" => {
                if !busy && self.run.is_some() && self.final_run.is_none() {
                    self.do_action(ctx, Action::Verify);
                }
                !busy && self.final_run.is_some() && !self.verifying() && self.final_requested()
            }
            "4-bone-final" => !self.verifying() && self.final_requested(),
            "3-bone" | "5-stress" | "6-print" => !busy,
            "8-optimize" | "s-model-800" | "s-stress-1280" | "s-stress-1920" | "i-stress"
            | "i-optimize" | "f-stress" | "w-main" => !busy && self.run.is_some(),
            "1-tour" => !busy && self.run.is_some(),
            "wb-example" => {
                !busy
                    && self.run.is_some()
                    && !self.modeler.busy()
                    && self.scene.legend.present
                    && self.scene.revision == self.doc.revision
                    // The study's picture is taken without the view tools: wait for it.
                    && self.picture_due.is_empty()
                    && self.bare_view == 0
            }
            n if n.starts_with("m-") => !self.modeler.busy(),
            "z-results-light" | "z-results-dark" => !busy && self.run.is_some(),
            "l-stress" => {
                !busy
                    && self.run.is_some()
                    && self.scene.totals.is_some()
                    && self.scene.revision == self.doc.revision
            }
            "4-report" => s.folder.join("report.html").exists(),
            // Kept, with its picture.
            "r-analyze" | "r-tension" => {
                let kind = if name == "r-analyze" {
                    crate::history::ANALYSIS
                } else {
                    crate::history::TEST
                };
                !busy
                    && self.picture_due.is_empty()
                    && self
                        .doc
                        .design
                        .history
                        .last()
                        .is_some_and(|h| h.kind == kind && h.picture_png.is_some())
            }
            "i-exports" => s.folder.join("report.pdf").exists(),
            n if n.starts_with("test-") || n == "9-fatigue-optimized" => self.test_shown(),
            _ => true,
        };
        // Nonlinear tests can take many minutes; other steps give up sooner.
        let testish =
            name.starts_with("test-") || matches!(name, "p-charpy-swing" | "p-tension-ramp");
        let patience = if testish || name.starts_with('9') {
            1500.0
        } else {
            400.0
        };
        let ready = (solved && t > 2.5 && self.scene_is_current()) || t > patience;
        if ready && !s.asked {
            s.asked = true;
            let (a, b) = (summary("gap", &s.step_gaps), summary("cpu", &s.step_work));
            s.notes.push(format!("{name}: {a} | {b}"));
            s.step_gaps.clear();
            s.step_work.clear();
            s.saved = Arc::default();
            if testish || name == "9-fatigue-optimized" {
                match self.bench.run.as_ref().map(|r| r.task.result()) {
                    Some(Some(o)) => {
                        let rows: Vec<String> = o
                            .rows
                            .iter()
                            .map(|r| match &r.value {
                                topo_tests::Value::Si(v, _) => format!("{} = {v:.4e}", r.label),
                                topo_tests::Value::Text(x) => format!("{} = {x}", r.label),
                            })
                            .collect();
                        s.notes.push(format!(
                            "{name}: valid {} in {:.1} s | {} | warnings: {}",
                            o.valid,
                            o.seconds,
                            rows.join("; "),
                            o.warnings.join(" / ")
                        ));
                    }
                    _ => {
                        let why = self.log.last().map(|l| l.1.clone()).unwrap_or_default();
                        s.notes.push(format!("{name}: no result: {why}"));
                    }
                }
            }
            if let Some(r) = &self.run {
                let last = r.handle.latest().map(|l| {
                    format!(
                        "step {} {:.3} s, compliance {:.5e}, volume {:.4}",
                        l.iteration,
                        l.step_time.as_secs_f64(),
                        l.compliance,
                        l.volume
                    )
                });
                let state = r.handle.state();
                if !matches!(state, RunState::Running) || name == "7-solving" {
                    s.notes
                        .push(format!("{name}: {state:?} {}", last.unwrap_or_default()));
                }
            }
            if t > patience {
                s.notes.push(format!("{name}: TIMED OUT"));
            }
            let (file, done) = (s.folder.join(format!("{name}.png")), s.saved.clone());
            let shot = egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
                if let Ok(f) = std::fs::File::create(&file) {
                    let mut e = png::Encoder::new(f, img.width() as u32, img.height() as u32);
                    e.set_color(png::ColorType::Rgba);
                    if let Ok(mut w) = e.write_header() {
                        let _ = w.write_image_data(img.as_raw());
                    }
                }
                done.store(true, Ordering::Relaxed);
            });
            if name == "w-panel" {
                // The panel's own window, not the main one.
                let id = egui::ViewportId::from_hash_of(("pane window", "Results"));
                let w = self.layout.results.window;
                s.notes.push(format!(
                    "w-panel: own window at {:.0}, {:.0}, {:.0} x {:.0}",
                    w[0], w[1], w[2], w[3]
                ));
                ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Screenshot(shot));
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(shot));
            }
        }
        if s.asked && s.saved.load(Ordering::Relaxed) {
            self.probe_pin = None;
            s.asked = false;
            s.entered = false;
            s.step += 1;
        }
        self.shots = Some(s);
        false
    }
}

fn e_index(e: crate::shell::Editing) -> usize {
    use crate::shell::Editing;
    match e {
        Editing::Fixture(i) | Editing::Load(i) | Editing::Gravity(i) | Editing::Mass(i) => i,
        _ => 0,
    }
}

impl App {
    /// Turns the camera and picks at the middle of the view, as a click there would.
    fn walk_pick(
        &mut self,
        yaw: f32,
        pitch: f32,
        filter: crate::pick::PickFilter,
    ) -> Option<crate::pick::Hit> {
        self.camera.look(yaw, pitch);
        let rect = if self.view_rect.is_positive() {
            self.view_rect
        } else {
            egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))
        };
        crate::pick::pick(
            &self.camera,
            self.scene.size,
            rect,
            rect.center(),
            &self.doc.design,
            &[],
            &crate::pick::cover(&self.doc.design, &[]),
            &[],
            filter,
        )
    }

    /// The longest sharp edge of the part that lies on the face hit, nearest its top.
    fn walk_edge_of(&self, face: crate::pick::Hit) -> Option<crate::pick::Hit> {
        use crate::pick::{dot, sub, Hit};
        let Hit::Face {
            point,
            normal,
            solid: Some(i),
            ..
        } = face
        else {
            return None;
        };
        let tris = self.doc.design.solids.get(i)?.part.triangles();
        topo_cad::mesh::sharp_edges(tris)
            .into_iter()
            .filter(|[a, b]| {
                dot(sub(*a, point), normal).abs() < 1e-4 && dot(sub(*b, point), normal).abs() < 1e-4
            })
            .max_by(|x, y| {
                let k = |e: &[[f64; 3]; 2]| {
                    let d = sub(e[1], e[0]);
                    dot(d, d).sqrt() + 10.0 * (e[0][1] + e[1][1])
                };
                k(x).total_cmp(&k(y))
            })
            .map(|[a, b]| Hit::Edge { a, b })
    }

    /// The part's highest corner toward +x and +z.
    fn walk_corner(&self) -> Option<[f64; 3]> {
        let s = self.doc.design.solids.first()?;
        let (_, hi) = topo_core::mesh::bounds(s.part.triangles());
        Some(hi)
    }
}
