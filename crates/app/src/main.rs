//! toposimlite: draw a solid, load it, see where the load goes, remove the rest.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod actions;
mod crt;
mod dock;
mod export;
mod fit;
mod history;
mod home;
mod icons;
mod import;
mod layout;
mod live;
mod loads;
mod modeling;
mod panels;
mod pick;
mod player;
mod plot;
mod power;
mod probe;
mod recent;
mod scene;
mod shell;
mod shots;
mod sketch;
mod sketcher;
mod state;
mod task;
mod testing;
mod theme;
mod tour;
mod view;
mod viewtools;

use actions::{Action, ACTIONS};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Ui, Vec2};
use eframe::{egui_wgpu, wgpu};
use layout::{Fit, Layout, Pane, Place};
use scene::{Builder, Job, Mode, Options, Scene, Source};
use shell::{Panel, Ribbon, Space};
use state::Doc;
use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use theme::{color, ResultsRamp, Theme};
use topo_core::{Design, Problem};
use topo_solver::gpu::{GpuContext, GpuSolver};
use topo_solver::oc::Simp;
use topo_solver::optimize::{lower_priority, Optimizer, RunHandle, RunState, Settings};
use topo_solver::tet::shape::{verify, Verified, BUDGET};

/// About 4 GB of graphics memory: the most any computer is given.
pub const MAX_CELLS: u64 = 4_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Sketch,
    Model,
    Tests,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Good,
    Warn,
    Bad,
}

pub struct Run {
    pub handle: Arc<RunHandle>,
    pub problem: Arc<Problem>,
    pub depth_scale: f64,
    pub analyze: bool,
    /// Document revision this answers for.
    revision: u64,
    number: u64,
    reported: bool,
    /// The user pressed Stop: nothing of it goes into the studies.
    cancelled: bool,
}

/// The final-shape analysis of a run's result.
pub struct FinalRun {
    pub task: task::Task<Verified>,
    revision: u64,
    number: u64,
}

type Note = (Level, String);
type GpuSlot = Arc<Mutex<Option<Result<Arc<GpuContext>, String>>>>;

pub struct App {
    doc: Doc,
    tab: Tab,
    sketch: sketch::Sketch,
    camera: view::Camera,
    options: Options,
    section_on: bool,
    section: (usize, f32),
    marks: bool,
    queue: Vec<Action>,
    run: Option<Run>,
    bench: testing::Bench,
    final_run: Option<FinalRun>,
    /// Show the final shape rather than the cubes, once there is one.
    show_final: bool,
    runs: u64,
    paused: bool,
    builder: Builder,
    scene: Arc<Scene>,
    /// What the scene was last asked to show; the last is the playback time's bits.
    submitted: Option<(u64, u64, usize, bool, Options, u64)>,
    serial: u64,
    gpu: GpuSlot,
    solver_name: String,
    /// Fitted to this computer once the solver's adapter is known.
    power: power::Power,
    /// The user's Low power switch; `None` until they touch it (then the adapter decides).
    low_power: Option<bool>,
    threads: usize,
    /// Seconds per cell for one optimization step, measured on this computer.
    step_rate: Option<f64>,
    ui_gpu: String,
    themes: Vec<Theme>,
    theme_index: usize,
    font: String,
    effects: bool,
    tube: crt::Tube,
    log: Vec<(Level, String)>,
    mail: (Sender<Note>, Receiver<Note>),
    last_frame: Instant,
    gaps: VecDeque<f32>,
    saved_auto: Instant,
    auto_design: Design,
    restore: Option<Design>,
    shots: Option<shots::Shots>,
    /// The app is driving itself; keep the user's settings and autosave alone.
    scripted: bool,
    layout: Layout,
    /// How the panels fit the window this frame.
    arrangement: layout::Arrangement,
    /// A panel shown as a drawer over the view (narrow windows).
    drawer: Option<Pane>,
    /// The interface zoom this app last set; a different one came from Ctrl + / Ctrl -.
    applied_zoom: f32,
    /// The last face found for a face-picked support or load, and its box.
    face_box: Option<(topo_core::design::Faces, topo_core::design::Region)>,
    /// An STL or OBJ part waiting for the user's import choices.
    importing: Option<import::Importing>,
    /// The area between the top and bottom bars, for floating panels and drawers.
    work: Rect,
    /// Step of the guided tour on screen, if any.
    tour: Option<usize>,
    /// The tour has been seen once, so it does not open by itself again.
    toured: bool,
    /// A walk-through wants the tour on screen.
    tour_shown_in_walk: bool,
    /// `--theme name`: the theme walks switch to where they would pick Workbench.
    walk_theme: Option<String>,
    /// When theme files were last looked at, and their newest change then.
    theme_check: (Instant, u64),
    /// The home screen or a part.
    pub space: Space,
    /// The command bar's tab.
    pub ribbon: Ribbon,
    /// The left panel: Feature tree or Properties.
    pub panel: Panel,
    /// The design when Properties opened, for Cancel.
    editing_before: Option<Design>,
    /// The open fixture or load form: its direction and what the pointer is over.
    study: loads::Study,
    /// Tree rows that are open.
    tree_open: HashSet<&'static str>,
    /// How the part is drawn.
    style: view::Style,
    /// The plot to go back to when results are turned on again.
    plot_before: Mode,
    /// Recent work, for the home screen and File, Recent, with whether each file is there.
    recent: Vec<(recent::Entry, bool)>,
    /// Frames left to draw the 3D view without its tools, for a clean picture of it.
    bare_view: u8,
    /// Pictures of recent work, loaded once.
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    /// The user's results colours, over every theme's own.
    ramp_choice: Option<(ResultsRamp, bool)>,
    /// Where the 3D view was last drawn, for pictures of it.
    view_rect: Rect,
    /// The last build of the 3D model, once there is one.
    pub model_built: Option<Arc<topo_cad::Built>>,
    /// Rebuilds, selection, picks and the sketch editor of the 3D model.
    modeler: modeling::Modeler,
    /// Playback of the shown test.
    player: player::Player,
    /// The test result the player was set up for.
    player_for: u64,
    /// "Animate" on a still result: when the swing started.
    animate: Option<Instant>,
    /// The deformation scale chosen.
    deform: player::Deform,
    /// The optimization graphs under the view were closed.
    graphs_hidden: bool,
    /// Bending shown for a test's playback, or for Animate and a chosen scale on a still
    /// result, without turning on the user's Deformed toggle.
    test_bend: bool,
    still_bend: bool,
    /// A walk-through holds the probe here instead of the pointer.
    probe_pin: Option<Pos2>,
    /// Finished runs and pictures on their way into the project's studies.
    studies: (Sender<history::Mail>, Receiver<history::Mail>),
    /// A study waiting for its picture of the view.
    picture_due: VecDeque<history::Due>,
    /// The study waiting for the user to confirm its deletion.
    delete_asked: Option<usize>,
    /// The question just opened: Cancel takes the keyboard.
    delete_focus: bool,
    /// Which studies go into the report (Report tab), and the one selected.
    report_ticks: Vec<bool>,
    /// An analysis or test asked for while the part was rebuilding: started once it is done.
    held: Option<Action>,
    report_pick: Option<usize>,
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let after = |name: &str| args.iter().position(|a| a == name);
    let shots = after("--shots")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);
    let walk = after("--walk")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_default();
    // `--theme name` starts in that theme without saving it, for example for a walk.
    let start_theme = after("--theme").and_then(|i| args.get(i + 1)).cloned();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    // Half the logical processors: with every one busy, the interface shares a core with a
    // worker and Verify made frames late (13 of 1,089 over 16 ms with 14 workers, none with 8,
    // for 4 % more time). `TOPO_THREADS` overrides it.
    let workers = std::env::var("TOPO_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or((cores / 2).max(1));
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .start_handler(|_| lower_priority())
        .build_global();
    let mut window = egui::ViewportBuilder::default()
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([640.0, 480.0]);
    // `--at x y` opens the window at a fixed place, for example on a second screen.
    if let Some(i) = after("--at") {
        let n = |k: usize| args.get(i + k).and_then(|v| v.parse::<f32>().ok());
        if let (Some(x), Some(y)) = (n(1), n(2)) {
            window = window
                .with_position([x, y])
                .with_inner_size([1400.0, 820.0]);
        }
    }
    if shots.is_some() {
        // A fully covered window gets no frames, so the walk-through would never end.
        window = window.with_always_on_top().with_active(false);
    }
    let mut options = eframe::NativeOptions {
        depth_buffer: 32,
        viewport: window,
        ..Default::default()
    };
    // Measured: the integrated chip needs 8 ms for this interface, the dedicated one 6 ms.
    let integrated = after("--ui-integrated").is_some();
    if let egui_wgpu::WgpuSetup::CreateNew(s) = &mut options.wgpu_options.wgpu_setup {
        s.power_preference = if integrated {
            wgpu::PowerPreference::LowPower
        } else {
            wgpu::PowerPreference::HighPerformance
        };
        // Any adapter that can show the window, best first; Windows' software renderer last,
        // so a computer without a working graphics driver still opens.
        s.native_adapter_selector = Some(Arc::new(move |adapters, surface| {
            use topo_solver::gpu::AdapterKind;
            adapters
                .iter()
                .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
                .min_by_key(|a| match AdapterKind::of(a.get_info().device_type) {
                    AdapterKind::Dedicated => integrated as u8,
                    AdapterKind::Integrated => !integrated as u8,
                    AdapterKind::Software => 2,
                })
                .cloned()
                .ok_or_else(|| "No graphics adapter can draw this window.".to_string())
        }));
    }
    let open = args
        .get(1)
        .filter(|a| a.ends_with(".topo"))
        .map(PathBuf::from);
    eframe::run_native(
        "toposimlite",
        options,
        Box::new(move |cc| {
            let rs = cc
                .wgpu_render_state
                .as_ref()
                .ok_or("No graphics available")?;
            crt::install(rs);
            view::install(rs);
            let ui_gpu = rs.adapter.get_info().name;
            let mut app = App::new(&cc.egui_ctx, ui_gpu);
            app.scripted = shots.is_some();
            app.shots = shots.map(|f| shots::Shots::new(f, &walk));
            if app.scripted {
                app.space = Space::Part;
            }
            if let Some(i) = start_theme
                .as_ref()
                .and_then(|n| app.themes.iter().position(|t| &t.name == n))
            {
                app.theme_index = i;
                app.font = app.themes[i].apply(&cc.egui_ctx);
                app.walk_theme = start_theme;
            }
            if let Some(p) = open {
                app.open_path(&p);
            }
            Ok(Box::new(app))
        }),
    )
}

impl App {
    fn new(ctx: &egui::Context, ui_gpu: String) -> Self {
        let gpu: GpuSlot = Arc::default();
        let (slot, wake) = (gpu.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = GpuContext::new().map(Arc::new).map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some(r);
            wake.request_repaint();
        });
        let wake = ctx.clone();
        let builder = Builder::spawn(move || wake.request_repaint());
        let scene = builder.latest.lock().unwrap().clone();
        let wake = ctx.clone();
        let modeler = modeling::Modeler::new(move || wake.request_repaint());
        let (themes, problems) = theme::load();
        let settings = load_settings().unwrap_or(serde_json::Value::Null);
        // New installs start with the dark Amber theme.
        let theme_index = settings["theme"]
            .as_str()
            .and_then(|name| themes.iter().position(|t| t.name == name))
            .or_else(|| themes.iter().position(|t| t.name == theme::DEFAULT_THEME))
            .unwrap_or(0);
        let ramp_choice = match (
            settings["results_ramp"].as_str(),
            settings["banded"].as_bool(),
        ) {
            (Some(r), Some(b)) => Some((
                if r == "theme" {
                    ResultsRamp::Theme
                } else {
                    ResultsRamp::Rainbow
                },
                b,
            )),
            _ => None,
        };
        let toured = settings["toured"].as_bool().unwrap_or(false);
        let mut themes = themes;
        if let Some((r, b)) = ramp_choice {
            for t in &mut themes {
                t.results_ramp = r;
                t.banded = b;
            }
        }
        let font = themes[theme_index].apply(ctx);
        let design = Design::examples().remove(0);
        let restore = state::settings_dir()
            .and_then(|d| std::fs::read_to_string(d.join("autosave.topo")).ok())
            .and_then(|t| Design::from_json(&t).ok())
            .filter(|d| *d != design);
        Self {
            scene,
            builder,
            auto_design: design.clone(),
            doc: Doc::new(design),
            tab: Tab::Model,
            sketch: Default::default(),
            camera: Default::default(),
            options: Options {
                mode: Mode::Solid,
                case: 0,
                threshold: 0.5,
                bend: 0.0,
                times: None,
                yield_strength: None,
                paths: 60,
            },
            section_on: false,
            section: (2, 0.5),
            marks: true,
            queue: vec![],
            run: None,
            bench: Default::default(),
            final_run: None,
            show_final: true,
            runs: 0,
            paused: false,
            submitted: None,
            serial: 0,
            gpu,
            solver_name: "Starting the graphics card...".into(),
            power: power::fit(
                topo_solver::gpu::AdapterKind::Dedicated,
                u64::MAX,
                None,
                settings["low_power"].as_bool().unwrap_or(false),
            ),
            low_power: settings["low_power"].as_bool(),
            threads: std::thread::available_parallelism().map_or(4, |n| n.get()),
            step_rate: None,
            ui_gpu,
            themes,
            theme_index,
            font,
            effects: settings["effects"].as_bool().unwrap_or(true),
            layout: Layout::from_json(&settings["layout"]),
            arrangement: layout::arrange(&Layout::default(), 1920.0),
            drawer: None,
            applied_zoom: 1.0,
            work: Rect::NOTHING,
            importing: None,
            face_box: None,
            tour: (!toured).then_some(0),
            toured,
            tour_shown_in_walk: false,
            walk_theme: None,
            theme_check: (Instant::now(), theme::stamp()),
            tube: Default::default(),
            log: problems.into_iter().map(|p| (Level::Warn, p)).collect(),
            mail: channel(),
            last_frame: Instant::now(),
            gaps: VecDeque::new(),
            saved_auto: Instant::now(),
            restore,
            shots: None,
            scripted: false,
            space: Space::Home,
            ribbon: Ribbon::Simulation,
            panel: Panel::Tree,
            editing_before: None,
            study: loads::Study::default(),
            tree_open: ["fixtures", "loads", "results"].into_iter().collect(),
            style: view::Style::ShadedEdges,
            plot_before: Mode::VonMises,
            recent: recent::checked(),
            bare_view: 0,
            thumbs: HashMap::new(),
            ramp_choice,
            view_rect: Rect::NOTHING,
            model_built: None,
            modeler,
            player: Default::default(),
            player_for: 0,
            animate: None,
            deform: player::Deform::Auto,
            graphs_hidden: false,
            test_bend: false,
            still_bend: false,
            probe_pin: None,
            studies: channel(),
            picture_due: VecDeque::new(),
            delete_asked: None,
            delete_focus: false,
            report_ticks: vec![],
            held: None,
            report_pick: None,
        }
    }

    /// The user's results colours replace each theme's own.
    pub fn apply_ramp_choice(&mut self) {
        if let Some((r, b)) = self.ramp_choice {
            for t in &mut self.themes {
                t.results_ramp = r;
                t.banded = b;
            }
        }
    }

    /// Opens a project file and remembers it in recent work.
    pub fn open_path(&mut self, p: &std::path::Path) {
        match self.doc.open(p) {
            Ok(()) => {
                self.report_ticks.clear();
                self.report_pick = None;
                self.sketch = Default::default();
                self.options.mode = Mode::Solid;
                self.space = Space::Part;
                self.panel = Panel::Tree;
                self.editing_before = None;
                self.say(Level::Good, format!("Opened {}", p.display()));
                self.remember(p);
            }
            Err(e) => self.say(Level::Bad, e),
        }
    }

    /// Puts the project at the front of recent work.
    fn remember(&mut self, p: &std::path::Path) {
        if self.scripted {
            return;
        }
        recent::touch(recent::Entry {
            path: p.display().to_string(),
            name: self.doc.design.name.clone(),
            opened: export::today(),
            tests: vec![],
            thumbnail_png: None,
        });
        self.recent = recent::checked();
    }

    /// Saves a small picture of the 3D view for the project's recent-work card.
    fn save_thumbnail(&mut self, ctx: &egui::Context, project: &std::path::Path) {
        if self.scripted || self.tab != Tab::Model || !self.view_rect.is_positive() {
            return;
        }
        let Some(file) = recent::thumbnail_path(&project.display().to_string()) else {
            return;
        };
        let (view, ppp) = (self.view_rect, ctx.pixels_per_point());
        let key = project.display().to_string();
        self.thumbs.remove(&file.display().to_string());
        // The picture is of a later frame, drawn without the toolbar, cube and legend.
        self.bare_view = 3;
        let shot = egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
            let crop = img.region(&view, Some(ppp));
            // About 320 pixels wide, by taking every n-th pixel.
            let step = (crop.width() / 320).max(1);
            let (w, h) = (crop.width() / step, crop.height() / step);
            let mut out = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                for x in 0..w {
                    out.extend_from_slice(
                        &crop.pixels()[y * step * crop.width() + x * step].to_srgba_unmultiplied(),
                    );
                }
            }
            if let Ok(f) = std::fs::File::create(&file) {
                let mut e = png::Encoder::new(f, w as u32, h as u32);
                e.set_color(png::ColorType::Rgba);
                if let Ok(mut wr) = e.write_header() {
                    if wr.write_image_data(&out).is_ok() {
                        let name = file.display().to_string();
                        recent::update(&key, |e| e.thumbnail_png = Some(name));
                    }
                }
            }
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(shot));
    }

    /// Sizes limits and pacing for the solver's adapter and this computer.
    fn fit_power(&mut self, g: &GpuContext) {
        let first = self.low_power.is_none();
        let low = self
            .low_power
            .unwrap_or_else(|| power::starts_low(g.kind(), self.threads));
        self.power = power::fit(g.kind(), g.largest_block(), power::system_memory(), low);
        self.solver_name = format!(
            "{} ({}{})",
            g.adapter_name(),
            g.kind().name(),
            if low { ", low power" } else { "" }
        );
        if first && low && !self.scripted {
            self.effects = false;
            self.say(
                Level::Info,
                format!(
                    "This computer uses {} graphics, so Low power is on: models up to {}k cells, no screen effects. View > Low power changes it.",
                    g.kind().name(),
                    self.power.max_cells / 1000
                ),
            );
        }
    }

    fn toggle_low_power(&mut self) {
        let low = !self.power.low;
        self.low_power = Some(low);
        self.effects = !low;
        let g = self.gpu.lock().unwrap().clone();
        match g {
            Some(Ok(g)) => self.fit_power(&g),
            _ => self.power.low = low,
        }
        self.save_settings();
    }

    pub fn theme(&self) -> &Theme {
        &self.themes[self.theme_index]
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, i: usize) {
        self.theme_index = i % self.themes.len();
        // Files are read again, so an edited theme shows without restarting.
        let (themes, problems) = theme::load();
        self.themes = themes;
        self.theme_index = self.theme_index.min(self.themes.len() - 1);
        for p in problems {
            self.say(Level::Warn, p);
        }
        self.apply_ramp_choice();
        self.font = self.themes[self.theme_index].apply(ctx);
        self.save_settings();
    }

    fn save_settings(&self) {
        if self.scripted {
            return;
        }
        if let Some(d) = state::settings_dir() {
            let v = serde_json::json!({
                "theme": self.theme().name,
                "effects": self.effects,
                "layout": self.layout.to_json(),
                "toured": self.toured,
                "low_power": self.low_power,
                "results_ramp": self.ramp_choice.map(|c| match c.0 {
                    ResultsRamp::Rainbow => "rainbow",
                    ResultsRamp::Theme => "theme",
                }),
                "banded": self.ramp_choice.map(|c| c.1),
            });
            let _ = state::write_safely(&d.join("settings.json"), v.to_string().as_bytes());
        }
    }

    pub fn say(&mut self, level: Level, text: impl Into<String>) {
        self.log.push((level, text.into()));
        if self.log.len() > 500 {
            self.log.remove(0);
        }
    }

    pub fn frame_times(&self) -> (f32, f32) {
        let mut s: Vec<f32> = self.gaps.iter().copied().collect();
        s.sort_by(f32::total_cmp);
        match s.last() {
            Some(&w) => (s[s.len() / 2], w),
            None => (0.0, 0.0),
        }
    }

    pub fn busy(&self) -> bool {
        let running = |r: &Run| r.handle.state() == RunState::Running;
        self.run.as_ref().is_some_and(running)
    }

    pub fn verifying(&self) -> bool {
        self.final_run.as_ref().is_some_and(|f| f.task.running())
    }

    /// The finished final-shape analysis.
    pub fn verified(&self) -> Option<Arc<Verified>> {
        self.final_run.as_ref()?.task.result()
    }

    pub fn scene_is_current(&self) -> bool {
        self.scene.version == self.serial
    }

    pub fn load(&mut self, d: Design) {
        self.say(Level::Info, format!("Opened \"{}\"", d.name));
        let cad = d.cad.is_some();
        let built = d.solids.iter().any(|s| s.from_model);
        self.doc.replace(d, None);
        self.report_ticks.clear();
        self.report_pick = None;
        self.held = None;
        self.space = Space::Part;
        self.panel = Panel::Tree;
        self.editing_before = None;
        self.model_built = None;
        self.modeler.reset(built);
        self.set_ribbon(if cad {
            Ribbon::Features
        } else {
            Ribbon::Simulation
        });
        self.sketch = Default::default();
        self.camera = Default::default();
        self.options.case = 0;
        self.options.mode = Mode::Solid;
    }

    pub fn status(&self) -> (String, Color32) {
        let t = self.theme();
        let plain = color(&t.text_dim);
        if let Some(f) = self.final_run.as_ref().filter(|f| f.task.running()) {
            return (f.task.progress().0, color(&t.warning));
        }
        match self
            .run
            .as_ref()
            .map(|r| (r.handle.state(), r.handle.latest()))
        {
            None => ("Ready".into(), plain),
            Some((RunState::Running, _)) if self.paused => ("Paused".into(), color(&t.warning)),
            Some((RunState::Running, s)) => {
                let n = s.map_or(0, |s| s.iteration);
                (format!("Solving, step {}", n + 1), color(&t.warning))
            }
            Some((RunState::Converged, _)) => ("Done".into(), color(&t.success)),
            Some((RunState::Stopped, _)) => ("Stopped".into(), color(&t.warning)),
            Some((RunState::Infeasible(_), _)) => ("Limits not met".into(), color(&t.danger)),
            Some((RunState::Failed(_), _)) => ("Failed".into(), color(&t.danger)),
        }
    }

    pub fn is_on(&self, a: Action) -> bool {
        match a {
            Action::Sketch => self.tab == Tab::Sketch,
            Action::Model => self.tab == Tab::Model,
            Action::Tests => self.tab == Tab::Tests,
            Action::XRay => self.style == view::Style::Wireframe,
            Action::Section => self.section_on,
            Action::Bend => self.options.bend > 0.0 || self.local_bend(),
            Action::Grid => self.marks,
            Action::Effects => self.effects,
            Action::LowPower => self.power.low,
            Action::Pause => self.paused,
            Action::LeftPanel => self.pane_visible(Pane::Steps),
            Action::RightPanel => self.pane_visible(Pane::Results),
            Action::Tour => self.tour.is_some(),
            _ => false,
        }
    }

    /// The part has an edit not yet rebuilt into the design.
    pub fn rebuilding(&self) -> bool {
        self.modeler.waiting(self.doc.design.cad.as_ref())
    }

    /// Why an action is off for now, when the reason is a rebuild still running.
    pub fn waiting_hint(&self, a: Action) -> Option<&'static str> {
        let waits = matches!(
            a,
            Action::Analyze | Action::Optimize | Action::Verify | Action::RunTest
        );
        (waits && self.rebuilding())
            .then_some("Rebuilding the part\u{2026} it starts when the rebuild is done")
    }

    pub fn enabled(&self, a: Action) -> bool {
        let has = || {
            self.run
                .as_ref()
                .is_some_and(|r| r.handle.latest().is_some())
        };
        match a {
            Action::Undo => self.doc.can_undo(),
            Action::Redo => self.doc.can_redo(),
            Action::Delete => self.sketch.selected.is_some() || self.model_can_delete(),
            Action::Analyze | Action::Optimize | Action::Verify | Action::RunTest
                if self.rebuilding() =>
            {
                false
            }
            Action::Analyze | Action::Optimize => {
                !self.busy() && matches!(*self.gpu.lock().unwrap(), Some(Ok(_)))
            }
            Action::Verify => has() && !self.busy() && !self.verifying(),
            Action::Pause => self.busy(),
            Action::DeleteStudy => self
                .report_pick
                .is_some_and(|i| i < self.doc.design.history.len()),
            Action::Stop => self.busy() || self.verifying() || self.bench.running(),
            Action::Bend => has() || self.bench.outcome().is_some_and(|o| o.view.is_some()),
            Action::RunTest => {
                !self.bench.running()
                    && matches!(*self.gpu.lock().unwrap(), Some(Ok(_)))
                    && self.bench.tests[self.bench.pick]
                        .missing(&self.doc.design)
                        .is_none()
            }
            Action::ExportStl | Action::ExportObj | Action::ExportDxf | Action::ExportDrawing => {
                !self.scene.indices.is_empty() && !self.stale()
            }
            Action::ExportCsv => self.run.is_some() || self.bench.outcome().is_some(),
            Action::Effects => self.theme().effects.any(),
            _ => true,
        }
    }

    /// The scene on screen no longer matches the design.
    fn stale(&self) -> bool {
        self.scene.revision != self.doc.revision
    }

    pub fn do_action(&mut self, ctx: &egui::Context, a: Action) {
        if self.waiting_hint(a).is_some() {
            // Asked for by its shortcut while the part rebuilds: started when it is done.
            if self.held.replace(a) != Some(a) {
                self.say(Level::Info, "Waiting for the part to finish rebuilding...");
            }
            return;
        }
        if !self.enabled(a) {
            return;
        }
        match a {
            Action::New => self.new_part(),
            Action::Open => {
                let pick = rfd::FileDialog::new()
                    .add_filter("toposimlite project", &["topo"])
                    .pick_file();
                if let Some(p) = pick {
                    self.open_path(&p);
                }
            }
            Action::Save | Action::SaveAs => {
                let known = self.doc.path.clone().filter(|_| a == Action::Save);
                let path = known.or_else(|| {
                    rfd::FileDialog::new()
                        .add_filter("toposimlite project", &["topo"])
                        .set_file_name(format!("{}.topo", file_name(&self.doc.design.name)))
                        .save_file()
                });
                if let Some(p) = path {
                    match self.doc.save(&p) {
                        Ok(()) => {
                            self.say(Level::Good, format!("Saved {}", p.display()));
                            self.remember(&p);
                            self.save_thumbnail(ctx, &p);
                        }
                        Err(e) => self.say(Level::Bad, e),
                    }
                }
            }
            Action::Undo => {
                self.doc.undo();
                self.sketch_after_undo();
            }
            Action::Redo => {
                self.doc.redo();
                self.sketch_after_undo();
            }
            Action::Delete if self.model_can_delete() => self.model_delete(),
            Action::Delete => {
                let before = self.doc.design.clone();
                self.sketch.delete(&mut self.doc.design);
                self.doc.commit(before, true);
            }
            Action::Sketch => self.show_tab(Tab::Sketch),
            Action::Model => self.show_tab(Tab::Model),
            Action::Tests => self.show_tab(Tab::Tests),
            Action::RunTest => self.start_test(ctx),
            Action::Analyze => self.start(true),
            Action::Optimize => self.start(false),
            Action::Verify => self.start_verify(ctx),
            Action::Pause => {
                self.paused = !self.paused;
                if let Some(r) = &self.run {
                    r.handle.pause(self.paused);
                }
            }
            Action::Stop => {
                if let Some(r) = &mut self.run {
                    r.handle.cancel();
                    r.cancelled = r.handle.state() == RunState::Running;
                }
                if let Some(f) = &self.final_run {
                    f.task.cancel();
                }
                if let Some(t) = &mut self.bench.run {
                    t.task.cancel();
                    t.cancelled = t.task.running();
                }
            }
            Action::ExportStl => self.export_stl(ctx),
            Action::ExportObj => self.export_obj(ctx),
            Action::ExportCsv => self.export_csv(ctx),
            Action::ExportReport => self.export_studies(ctx, false),
            Action::Tour => {
                self.tour = if self.tour.is_some() { None } else { Some(0) };
            }
            Action::LeftPanel => self.toggle_pane(Pane::Steps),
            Action::RightPanel => self.toggle_pane(Pane::Results),
            Action::ViewIso => self.camera.look(viewtools::ISO.0, viewtools::ISO.1),
            Action::ViewFront => self.camera.look(0.0, 0.0),
            Action::ViewSide => self.camera.look(std::f32::consts::FRAC_PI_2, 0.0),
            Action::ViewTop => self.camera.look(0.0, 1.5),
            Action::XRay => {
                self.style = if self.style == view::Style::Wireframe {
                    view::Style::ShadedEdges
                } else {
                    view::Style::Wireframe
                };
            }
            Action::Section => self.section_on = !self.section_on,
            Action::Bend => {
                if self.is_on(Action::Bend) {
                    self.options.bend = 0.0;
                    self.set_local_bend(false);
                } else {
                    self.options.bend = 0.08;
                }
            }
            Action::Grid => self.marks = !self.marks,
            Action::NextTheme => self.set_theme(ctx, (self.theme_index + 1) % self.themes.len()),
            Action::Effects => {
                self.effects = !self.effects;
                self.save_settings();
            }
            Action::LowPower => self.toggle_low_power(),
            Action::ImportPart => self.import_part(),
            Action::ExportDxf => self.export_dxf(ctx),
            Action::ExportDrawing => self.export_drawing(ctx),
            Action::ExportPdf => self.export_studies(ctx, true),
            Action::DeleteStudy => self.ask_delete_study(),
        }
    }

    fn start(&mut self, analyze: bool) {
        let Some(Ok(gpu)) = self.gpu.lock().unwrap().clone() else {
            return;
        };
        let built = match self.doc.design.build(self.power.max_cells) {
            Ok(b) => b,
            Err(e) => {
                self.say(Level::Bad, e.to_string());
                return;
            }
        };
        for w in &built.warnings {
            self.say(Level::Warn, w.clone());
        }
        let o = &self.doc.design.optimize;
        let settings = Settings {
            analyze_only: analyze,
            volume_fraction: o.volume_fraction,
            radius: o.radius,
            simp: Simp {
                penalty: o.penalty,
                ..Default::default()
            },
            max_iterations: o.max_iterations,
            goal: o.goal,
            sharpen: o.sharpen,
            stress: o.stress,
            local: o
                .bone
                .map(|b| (b.fraction, 0.5 * b.pore / built.problem.grid.h)),
            overhang: o.overhang,
            ..Default::default()
        };
        self.final_run = None;
        let problem = Arc::new(built.problem);
        let solver = Box::new(GpuSolver::new(gpu));
        let handle = Optimizer::spawn((*problem).clone(), settings, solver);
        self.runs += 1;
        self.paused = false;
        self.options.case = self.options.case.min(problem.cases.len() - 1);
        self.run = Some(Run {
            handle: Arc::new(handle),
            problem,
            depth_scale: built.depth_scale,
            analyze,
            revision: self.doc.revision,
            number: self.runs,
            reported: false,
            cancelled: false,
        });
        self.show_model_view();
        if !self.options.mode.needs_result() || !analyze {
            self.options.mode = if analyze {
                Mode::VonMises
            } else {
                Mode::Density
            };
        }
        let what = if analyze { "Analyzing" } else { "Optimizing" };
        self.say(Level::Info, format!("{what}..."));
    }

    /// Shows the 3D view, keeping the command bar's tab unless it is Tests.
    fn show_model_view(&mut self) {
        self.space = Space::Part;
        self.tab = Tab::Model;
        if self.ribbon == Ribbon::Tests {
            self.ribbon = Ribbon::Simulation;
        }
    }

    fn start_verify(&mut self, ctx: &egui::Context) {
        let Some(run) = &self.run else { return };
        let Some(snapshot) = run.handle.latest() else {
            return;
        };
        let (design, problem) = (self.doc.design.clone(), run.problem.clone());
        let whole = run.analyze;
        let wake = ctx.clone();
        let task = task::Task::spawn(
            move || wake.request_repaint(),
            move |c| {
                let density = (!whole).then_some(&snapshot.density[..]);
                verify(&design, &problem, density, BUDGET, c.cancel, c.progress)
                    .map_err(|e| e.to_string())
            },
        );
        self.final_run = Some(FinalRun {
            task,
            revision: self.doc.revision,
            number: run.number,
        });
        self.show_final = true;
        self.show_model_view();
        self.say(Level::Info, "Checking the final shape...");
    }

    fn export_stl(&mut self, ctx: &egui::Context) {
        let pick = rfd::FileDialog::new()
            .add_filter("STL", &["stl"])
            .set_file_name(format!("{}.stl", file_name(&self.doc.design.name)))
            .save_file();
        let Some(path) = pick else { return };
        let (surface, mail, ctx) = (self.scene.surface.clone(), self.mail.0.clone(), ctx.clone());
        self.say(Level::Info, "Checking the surface...");
        std::thread::spawn(move || {
            let r = surface.check();
            let m = match r.problem() {
                Some(p) => (Level::Bad, format!("Not exported. {p}")),
                None => match state::write_safely(&path, &surface.stl()) {
                    Err(e) => (Level::Bad, e),
                    Ok(()) if r.bodies > 1 => (
                        Level::Warn,
                        format!(
                            "Saved {}, but it has {} separate pieces.",
                            path.display(),
                            r.bodies
                        ),
                    ),
                    Ok(()) => (
                        Level::Good,
                        format!(
                            "Saved {} (closed, {} triangles)",
                            path.display(),
                            surface.triangles.len()
                        ),
                    ),
                },
            };
            let _ = mail.send(m);
            ctx.request_repaint();
        });
    }

    /// Results of an older design are dropped, and the scene follows what should be shown.
    fn follow(&mut self, ctx: &egui::Context) {
        if self
            .run
            .as_ref()
            .is_some_and(|r| r.revision != self.doc.revision)
        {
            self.run = None;
            self.final_run = None;
            self.paused = false;
            self.options.mode = Mode::Solid;
            self.options.bend = 0.0;
            self.still_bend = false;
            self.animate = None;
            self.say(
                Level::Info,
                "The design changed, so the old results were cleared.",
            );
        }
        let mut done = None;
        if let Some(r) = &mut self.run {
            let state = r.handle.state();
            if state != RunState::Running && !r.reported {
                r.reported = true;
                let latest = r.handle.latest();
                done = Some((state, latest.as_ref().map_or(0, |s| s.iteration)));
                // Seconds per cell per step on this computer, for the time estimate.
                if let Some(s) = latest.filter(|s| s.iteration > 1) {
                    let cells = r.problem.grid.elements() as f64;
                    self.step_rate = Some(s.step_time.as_secs_f64() / cells);
                }
            }
        }
        if done.is_some() {
            self.record_run(Some(ctx));
        }
        match done {
            Some((RunState::Failed(m) | RunState::Infeasible(m), _)) => self.say(Level::Bad, m),
            Some((RunState::Converged, n)) => {
                self.say(Level::Good, format!("Finished after {n} step(s)."))
            }
            Some((_, n)) => self.say(
                Level::Warn,
                format!("Stopped after {n} steps, not converged."),
            ),
            None => {}
        }
        if let Some(f) = &mut self.final_run {
            match f.task.news() {
                Some(Ok(v)) => {
                    for w in &v.warnings {
                        self.say(Level::Warn, w.clone());
                    }
                    self.say(
                        Level::Good,
                        format!("Final shape checked in {:.1} s.", v.seconds),
                    );
                    let m = self.options.mode;
                    if matches!(m, Mode::Density | Mode::Strain | Mode::Solid) {
                        self.options.mode = Mode::VonMises;
                    }
                }
                Some(Err(e)) => self.say(Level::Bad, e),
                None => {}
            }
        }
        if let Some(r) = &mut self.bench.run {
            let name = r.name;
            let news = r.task.news();
            if let Some(o) = history::finished(news.as_ref(), r.cancelled) {
                let (inputs, revision) = (r.inputs.clone(), r.revision);
                self.record_test(&o, inputs, revision);
            }
            match news {
                Some(Ok(o)) => {
                    for w in &o.warnings {
                        self.say(Level::Warn, format!("{name}: {w}"));
                    }
                    self.say(Level::Good, format!("{name}: done in {:.1} s.", o.seconds));
                    if let Some(p) = self.doc.path.as_ref().filter(|_| !self.scripted) {
                        recent::update(&p.display().to_string(), |e| {
                            if !e.tests.iter().any(|t| t == name) {
                                e.tests.push(name.to_string());
                            }
                        });
                    }
                }
                Some(Err(e)) => self.say(Level::Bad, format!("{name}: {e}")),
                None => {}
            }
        }
        // Whether a test result is shown; the view itself is cloned only when it changes.
        let has_test =
            self.tab == Tab::Tests && self.bench.outcome().is_some_and(|o| o.view.is_some());
        let run_number = self.run.as_ref().map_or(0, |r| r.number);
        let final_now = self
            .final_run
            .as_ref()
            .filter(|f| {
                self.show_final && f.number == run_number && f.revision == self.doc.revision
            })
            .and_then(|f| f.task.result());
        let latest = self.run.as_ref().and_then(|r| {
            Some((
                r.number,
                r.handle.latest()?,
                r.problem.clone(),
                r.depth_scale,
            ))
        });
        let local = if has_test {
            self.test_bend
        } else {
            self.still_bend
        };
        let o = &mut self.options;
        o.yield_strength = self
            .doc
            .design
            .material
            .yield_strength
            .as_ref()
            .map(|y| y.value);
        if o.mode == Mode::Safety && o.yield_strength.is_none() {
            o.mode = Mode::Solid;
        }
        o.times = self.deform.times();
        // The user's toggle, or the playback's own bending.
        let o = Options {
            bend: if o.bend > 0.0 || !local { o.bend } else { 0.08 },
            ..*o
        };
        let key = match &latest {
            Some((n, s, _, _)) => (
                self.doc.revision,
                *n,
                s.iteration,
                final_now.is_some(),
                o,
                0,
            ),
            None => {
                let shown = Options {
                    mode: Mode::Solid,
                    bend: 0.0,
                    threshold: 0.5,
                    ..o
                };
                (self.doc.revision, 0, 0, false, shown, 0)
            }
        };
        let playing_at = if has_test {
            self.bench
                .outcome()
                .and_then(|o| o.view.as_ref().map(|v| !v.frames.is_empty()))
                .unwrap_or(false)
                .then_some(self.player.t)
        } else {
            None
        };
        let key = match has_test {
            true => (
                self.doc.revision,
                self.bench.key(),
                self.bench.layer,
                false,
                Options {
                    mode: Mode::VonMises,
                    ..key.4
                },
                playing_at.map_or(0, f64::to_bits),
            ),
            false => key,
        };
        if self.submitted != Some(key) {
            let test_view = if has_test {
                self.bench.outcome().filter(|o| o.view.is_some())
            } else {
                None
            };
            self.submitted = Some(key);
            self.serial += 1;
            let (source, depth_scale) = match (test_view, latest) {
                (Some(o), _) => (Source::Test(o, self.bench.layer), 1.0),
                (None, latest) => match latest {
                    Some(_) if final_now.is_some() => (Source::Final(final_now.unwrap()), 1.0),
                    Some((_, snapshot, problem, k)) => (Source::Result { problem, snapshot }, k),
                    None if self.doc.design.cad.is_some() => {
                        let d = &self.doc.design;
                        let off = d.model_offset.map(|v| v as f32);
                        let edges = self
                            .model_built
                            .as_ref()
                            .map(|b| {
                                b.edges
                                    .iter()
                                    .map(|e| {
                                        let (a, b) = (e[0], e[1]);
                                        [
                                            a[0] as f32 + off[0],
                                            a[1] as f32 + off[1],
                                            a[2] as f32 + off[2],
                                            b[0] as f32 + off[0],
                                            b[1] as f32 + off[1],
                                            b[2] as f32 + off[2],
                                        ]
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let source = Source::Model {
                            design: Arc::new(d.clone()),
                            edges: Arc::new(edges),
                        };
                        (source, 1.0)
                    }
                    None => {
                        let d = &self.doc.design;
                        let k = match d.grid() {
                            Ok(g) if d.two_d => d.size[2] / g.h,
                            _ => 1.0,
                        };
                        (Source::Preview(Arc::new(d.clone())), k)
                    }
                },
            };
            self.builder.submit(Job {
                serial: self.serial,
                revision: self.doc.revision,
                source,
                depth_scale,
                options: key.4,
                at: playing_at,
            });
        }
        self.scene = self.builder.latest.lock().unwrap().clone();
    }

    fn autosave(&mut self) {
        let due = self.saved_auto.elapsed() > Duration::from_secs(20);
        if due && self.doc.design != self.auto_design && !self.scripted {
            self.saved_auto = Instant::now();
            self.auto_design = self.doc.design.clone();
            if let Some(d) = state::settings_dir() {
                let text = self.doc.design.to_json();
                std::thread::spawn(move || {
                    let _ = state::write_safely(&d.join("autosave.topo"), text.as_bytes());
                });
            }
        }
    }

    fn marks(&self) -> Vec<view::Mark> {
        if !self.marks {
            return vec![];
        }
        // Standard specimens are not the drawn part: its supports and loads mean nothing there.
        let specimen = self.tab == Tab::Tests
            && self
                .bench
                .outcome()
                .is_some_and(|o| o.test == "Charpy" || o.test == "Izod");
        if specimen {
            return vec![];
        }
        let d = &self.doc.design;
        let t = self.theme();
        let size = d.size.map(|v| v as f32);
        let mut out = vec![];
        if let Some(c) = &t.ring {
            rings(&mut out, size, theme::rgb(c).map(|v| v * 0.55));
        }
        if let Some(c) = &t.geometry {
            axes(&mut out, size, theme::rgb(c).map(|v| v * 0.8));
        }
        let mut cage =
            |lo: [f32; 3], hi: [f32; 3], color: [f32; 3]| cage_into(&mut out, lo, hi, color);
        let dim = theme::rgb(&t.text_dim).map(|v| v * 0.45);
        // A modelled part has no design box to show; its planes and origin say where it is.
        if d.cad.is_none() {
            cage([0.0; 3], size, dim);
        }
        // Supports and loads: fixture marks on their faces, arrows along each load.
        self.study_marks(&mut out);
        out
    }

    fn viewport(&mut self, ui: &mut Ui) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let d = resp.drag_delta();
        if resp.dragged_by(egui::PointerButton::Primary) {
            self.camera.yaw -= d.x * 0.008;
            self.camera.pitch = (self.camera.pitch + d.y * 0.008).clamp(-1.55, 1.55);
        } else if resp.dragged() {
            let k = self.camera.distance * 0.0011;
            self.camera.pan[0] += d.x * k;
            self.camera.pan[1] -= d.y * k;
        }
        if resp.hovered() {
            let s = ui.input(|i| i.smooth_scroll_delta().y);
            self.camera.distance = (self.camera.distance * (-s * 0.002).exp()).clamp(0.4, 9.0);
        }
        if rect.width() < 2.0 || rect.height() < 2.0 {
            return;
        }
        self.model_pointer(ui, &resp, rect);
        self.study_pointer(ui, &resp, rect);
        self.view_rect = rect;
        if let Some([top, foot]) = self.theme().viewport.clone() {
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(rect.left_top(), color(&top));
            mesh.colored_vertex(rect.right_top(), color(&top));
            mesh.colored_vertex(rect.left_bottom(), color(&foot));
            mesh.colored_vertex(rect.right_bottom(), color(&foot));
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(1, 3, 2);
            ui.painter().add(mesh);
        }
        // Results of an older design are never drawn over a new one.
        let hide = self.stale() && self.scene.legend.present;
        if !hide {
            let ppp = ui.ctx().pixels_per_point();
            let mut marks = self.marks();
            marks.extend(self.model_marks());
            let look = view::Look {
                camera: &self.camera,
                theme: self.theme(),
                size: [rect.width() * ppp, rect.height() * ppp],
                xray: false,
                section: self.section_on.then_some(self.section),
                style: self.style,
                deform: self.deform_shown(),
            };
            let draw = view::Draw::new(self.scene.clone(), &marks, &look);
            ui.painter()
                .add(egui_wgpu::Callback::new_paint_callback(rect, draw));
            if self.bare_view > 0 {
                return;
            }
            if self.theme().hud {
                self.hud(ui, rect);
            }
            self.plane_labels(ui, rect);
            self.legend(ui, rect);
            self.probe(ui, &resp, rect);
        }
        self.view_chrome(ui, rect);
    }

    /// Rulers, corner brackets, camera box and caption.
    fn hud(&self, ui: &Ui, rect: Rect) {
        let t = self.theme();
        let p = ui.painter_at(rect);
        let accent = color(&t.accent);
        let soft = egui::Stroke::new(1.0, accent.gamma_multiply(0.5));
        for i in 0..(rect.width() / 10.0) as usize {
            let x = rect.left() + i as f32 * 10.0;
            let len = if i % 5 == 0 { 9.0 } else { 4.0 };
            let top = Pos2::new(x, rect.top());
            p.line_segment([top, top + Vec2::new(0.0, len)], soft);
        }
        for i in 0..(rect.height() / 10.0) as usize {
            let y = rect.top() + i as f32 * 10.0;
            let len = if i % 5 == 0 { 9.0 } else { 4.0 };
            let left = Pos2::new(rect.left(), y);
            p.line_segment([left, left + Vec2::new(len, 0.0)], soft);
        }
        let inner = rect.shrink(16.0);
        let bold = egui::Stroke::new(2.0, accent);
        for (c, dx, dy) in [
            (inner.left_top(), 1.0, 1.0),
            (inner.right_top(), -1.0, 1.0),
            (inner.left_bottom(), 1.0, -1.0),
            (inner.right_bottom(), -1.0, -1.0),
        ] {
            p.line_segment([c, c + Vec2::new(26.0 * dx, 0.0)], bold);
            p.line_segment([c, c + Vec2::new(0.0, 26.0 * dy)], bold);
        }
        let font = FontId::proportional(t.text_size);
        let teal = color(t.geometry.as_ref().unwrap_or(&t.info));
        let c = &self.camera;
        let text = format!(
            "YAW {:+04.0}\nPITCH {:+03.0}\nDIST {:.2}",
            c.yaw.to_degrees() % 360.0,
            c.pitch.to_degrees(),
            c.distance
        );
        let boxed = |text: String, ink: Color32, edge: Color32, right: bool| {
            let g = p.layout_no_wrap(text, font.clone(), ink);
            let size = g.size() + Vec2::new(16.0, 10.0);
            // Along the bottom: the view toolbar, cube and legend hold the top.
            let min = if right {
                inner.right_bottom() + Vec2::new(-size.x - 12.0, -size.y - 12.0)
            } else {
                inner.right_bottom() + Vec2::new(-size.x - 12.0, -size.y - 92.0)
            };
            let at = Rect::from_min_size(min, size);
            let line = egui::Stroke::new(1.0, edge);
            let fill = Color32::from_black_alpha(160);
            p.rect(at, 0.0, fill, line, egui::StrokeKind::Inside);
            p.galley(at.min + Vec2::new(8.0, 5.0), g, ink);
        };
        boxed(text, teal, teal, true);
        let mode = self.scene.mode.label().to_uppercase();
        let name = self.doc.design.name.to_uppercase();
        let caption = format!("VIEWPORT // {name} // {mode}");
        boxed(caption, color(&t.heading), accent, false);
    }

    fn background(&mut self, ui: &Ui, dt: f32) {
        let rect = ui.max_rect();
        let ctx = ui.ctx();
        if !(self.effects && self.theme().effects.any()) {
            ui.painter()
                .rect_filled(rect, 0.0, color(&self.theme().background));
            return;
        }
        let time = ctx.input(|i| i.time) as f32;
        let pointer = match &self.shots {
            Some(s) => Some(s.pointer(time)),
            None => ctx.input(|i| i.pointer.hover_pos()),
        };
        let pressed = ctx.input(|i| i.pointer.any_pressed());
        self.tube.step(rect, pointer, pressed, dt.min(0.1));
        let draw = self
            .tube
            .draw(rect, ctx.pixels_per_point(), time, self.theme());
        ui.painter()
            .add(egui_wgpu::Callback::new_paint_callback(rect, draw));
        if self.tube.lively() {
            ctx.request_repaint();
        } else if ctx.input(|i| i.focused) {
            // The band drifts slowly; a low rate is enough and saves power.
            ctx.request_repaint_after(Duration::from_millis(66));
        }
    }
}

fn cage_into(out: &mut Vec<view::Mark>, lo: [f32; 3], hi: [f32; 3], color: [f32; 3]) {
    for a in 0..3 {
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        for k in 0..4 {
            let mut p = lo;
            if k & 1 == 1 {
                p[b] = hi[b];
            }
            if k & 2 == 2 {
                p[c] = hi[c];
            }
            let mut q = p;
            q[a] = hi[a];
            out.push(view::Mark { a: p, b: q, color });
        }
    }
}

/// Polar rings on the floor; the outer one is graduated.
fn rings(out: &mut Vec<view::Mark>, size: [f32; 3], color: [f32; 3]) {
    let big = size.iter().fold(0.0f32, |m, v| m.max(*v));
    let at = |r: f32, t: f32| {
        let (s, c) = t.sin_cos();
        [size[0] / 2.0 + r * c, -0.02 * big, size[2] / 2.0 + r * s]
    };
    let n = 96;
    let turn = |i: usize| i as f32 / n as f32 * std::f32::consts::TAU;
    for k in 1..=4 {
        let r = big * 0.2 * k as f32;
        for i in 0..n {
            out.push(view::Mark {
                a: at(r, turn(i)),
                b: at(r, turn(i + 1)),
                color: color.map(|v| v * if k == 4 { 1.0 } else { 0.55 }),
            });
        }
    }
    for i in 0..72 {
        let t = i as f32 / 72.0 * std::f32::consts::TAU;
        let long = if i % 6 == 0 { 0.05 } else { 0.02 };
        out.push(view::Mark {
            a: at(big * 0.8, t),
            b: at(big * (0.8 + long), t),
            color,
        });
    }
}

/// Scale axes with tick marks from the corner of the part.
fn axes(out: &mut Vec<view::Mark>, size: [f32; 3], color: [f32; 3]) {
    let big = size.iter().fold(0.0f32, |m, v| m.max(*v));
    let step = sketch::snap_step(big as f64 * 4.0) as f32;
    let off = -0.03 * big;
    for a in 0..3 {
        let point = |v: f32, side: f32| {
            let mut p = [off; 3];
            p[a] = v;
            p[(a + 1) % 3] += side;
            p
        };
        let end = size[a] + 0.12 * big;
        out.push(view::Mark {
            a: point(off, 0.0),
            b: point(end, 0.0),
            color,
        });
        for i in 0..((end / step) as usize + 1).min(200) {
            let v = i as f32 * step;
            out.push(view::Mark {
                a: point(v, 0.0),
                b: point(v, -0.015 * big),
                color,
            });
        }
    }
}

fn file_name(s: &str) -> String {
    let keep = |c: char| {
        if c.is_alphanumeric() || "-_ ()".contains(c) {
            c
        } else {
            '_'
        }
    };
    let t: String = s.chars().map(keep).collect();
    let t = t.trim();
    if t.is_empty() {
        "part".into()
    } else {
        t.into()
    }
}

fn load_settings() -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(state::settings_dir()?.join("settings.json")).ok()?;
    serde_json::from_str(&text).ok()
}

impl eframe::App for App {
    fn on_exit(&mut self) {
        if self.doc.dirty() && !self.scripted {
            if let Some(d) = state::settings_dir() {
                let text = self.doc.design.to_json();
                let _ = state::write_safely(&d.join("autosave.topo"), text.as_bytes());
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32();
        self.last_frame = now;
        self.gaps.push_back(dt * 1e3);
        if self.gaps.len() > 400 {
            self.gaps.pop_front();
        }
        while let Ok((l, t)) = self.mail.1.try_recv() {
            self.say(l, t);
        }
        let ready = self.gpu.lock().unwrap().clone();
        match ready {
            Some(Ok(g)) => {
                let name = g.adapter_name().to_string();
                if !self.solver_name.starts_with(&name) {
                    self.fit_power(&g);
                }
            }
            Some(Err(e)) => self.solver_name = e,
            None => {}
        }
        let ctx = ui.ctx().clone();
        if !ctx.egui_wants_keyboard_input() {
            for i in ACTIONS {
                if ctx.input_mut(|s| s.consume_shortcut(&i.shortcut)) {
                    self.queue.push(i.action);
                }
            }
        }
        self.background(ui, dt);

        self.fit_window(&ctx);
        self.model_follow();
        if !self.rebuilding() {
            if let Some(a) = self.held.take() {
                self.queue.push(a);
            }
        }
        let before = self.doc.snapshot();
        let none = egui::Frame::NONE;
        let menu = self.theme().text_size.max(14.0) + 22.0;
        let part = self.space == Space::Part;
        let line = if part {
            menu + self.command_bar_height() + 14.0
        } else {
            menu + 12.0
        };
        // Panels borrow the app only inside their own closure.
        egui::Panel::top("top")
            .frame(none)
            .exact_size(line)
            .show_separator_line(false)
            .show(ui, |ui| {
                self.theme()
                    .paint_card(ui.painter(), ui.max_rect().shrink(4.0));
                let inner = ui.max_rect().shrink2(Vec2::new(12.0, 6.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                    ui.allocate_ui(Vec2::new(inner.width(), menu), |ui| self.menu_bar(ui));
                    if part {
                        self.command_bar(ui);
                    }
                });
            });
        let low = self.theme().text_size.max(14.0) + 22.0;
        egui::Panel::bottom("bottom")
            .frame(none)
            .exact_size(low)
            .show_separator_line(false)
            .show(ui, |ui| {
                self.theme()
                    .paint_card(ui.painter(), ui.max_rect().shrink(4.0));
                let inner = ui.max_rect().shrink2(Vec2::new(12.0, 4.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                    self.status_bar(ui)
                });
            });
        self.work = ui.available_rect_before_wrap();
        let mut docked = vec![];
        for (place, list) in [
            (Place::Left, self.arrangement.left.clone()),
            (Place::Right, self.arrangement.right.clone()),
        ] {
            for (pane, fit) in list {
                let Fit::Docked(w) = fit else { continue };
                if !part {
                    continue;
                }
                let panel = match place {
                    Place::Left => egui::Panel::left(pane.title()),
                    _ => egui::Panel::right(pane.title()),
                };
                let r = panel
                    .frame(none)
                    .exact_size(w)
                    .show_separator_line(false)
                    .show(ui, |ui| self.pane_card(ui, pane, ui.max_rect()));
                docked.push((pane, place, r.response.rect));
            }
        }
        // Drag a docked panel's inner edge to resize it; the width is kept once the drag ends.
        // (egui's own resizable panels shrink to their content, which these paint around.)
        let mut ended = false;
        for (pane, place, rect) in docked {
            let x = if place == Place::Left {
                rect.right()
            } else {
                rect.left()
            };
            let edge = Rect::from_min_max(
                Pos2::new(x - 5.0, rect.top()),
                Pos2::new(x + 5.0, rect.bottom()),
            );
            let id = ui.scope_id().with(("edge", pane.title()));
            let drag = ui.interact(edge, id, Sense::drag());
            if drag.hovered() || drag.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if let (true, Some(p)) = (drag.dragged(), drag.interact_pointer_pos()) {
                let w = if place == Place::Left {
                    p.x - rect.left()
                } else {
                    rect.right() - p.x
                };
                self.layout.get_mut(pane).width = w.clamp(layout::MIN_WIDTH, layout::MAX_WIDTH);
            }
            ended |= drag.drag_stopped();
        }
        if ended {
            self.save_settings();
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            let rect = ui.max_rect().shrink(4.0);
            if !part {
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| self.home(ui));
                return;
            }
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| match self.tab {
                Tab::Sketch => {
                    let mut s = std::mem::take(&mut self.sketch);
                    s.show(ui, &mut self.doc.design, &self.themes[self.theme_index]);
                    self.sketch = s;
                }
                Tab::Model if self.modeler.editor.is_some() => self.sketch_view(ui),
                Tab::Model => self.results_center(ui),
                Tab::Tests => self.tests_center(ui),
            });
        });
        if part {
            self.floating(&ctx);
            self.system_windows(&ctx);
            self.show_drawer(&ctx);
        }
        self.import_window(&ctx);
        if self.effects && self.theme().effects.over() {
            let top = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("screen"));
            let whole = ctx.content_rect();
            ctx.layer_painter(top)
                .add(egui_wgpu::Callback::new_paint_callback(whole, crt::Overlay));
        }
        let settled = !ctx.input(|i| i.pointer.any_down());
        self.doc.commit(before, settled);
        for a in std::mem::take(&mut self.queue) {
            self.do_action(&ctx, a);
        }
        if self.shots.is_none() || self.tour_shown_in_walk {
            self.tour_window(&ctx);
        }
        // Theme files in the settings folder show their changes within a second or so.
        if self.theme_check.0.elapsed() > Duration::from_secs(1) {
            let stamp = theme::stamp();
            if stamp != self.theme_check.1 {
                self.set_theme(&ctx, self.theme_index);
                self.say(Level::Info, "Theme files changed; reloaded.");
            }
            self.theme_check = (Instant::now(), stamp);
        }
        self.step_player(&ctx, dt);
        let finished = self.run_shots(&ctx, dt * 1e3, frame.info().cpu_usage.unwrap_or(0.0) * 1e3);
        self.follow(&ctx);
        self.follow_history(&ctx);
        self.autosave();
        if (self.busy() && !self.paused) || self.verifying() || self.bench.running() {
            match self.power.busy_frame_ms {
                0 => ctx.request_repaint(),
                ms => ctx.request_repaint_after(Duration::from_millis(ms)),
            }
        }
        if self.bare_view > 0 {
            self.bare_view -= 1;
            ctx.request_repaint();
        }
        if finished {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("3D L-bracket (v2)"), "3D L-bracket (v2)");
        assert_eq!(file_name("a/b\\c:d"), "a_b_c_d");
        assert_eq!(file_name("  "), "part");
    }
}
