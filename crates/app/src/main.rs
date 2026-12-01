//! Stage 1 window: proves the solver can run without stalling the interface.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod mesh;
mod view;

use eframe::egui::{self, Color32, RichText};
use eframe::{egui_wgpu, wgpu};
use mesh::Faces;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use topo_core::{Grid, Problem};
use topo_solver::gpu::{GpuContext, GpuSolver};
use topo_solver::optimize::{lower_priority, Optimizer, RunHandle, RunState, Settings};

const SIZES: [[usize; 3]; 4] = [[64, 32, 16], [64, 32, 32], [128, 64, 32], [128, 64, 64]];
const AMBER: Color32 = Color32::from_rgb(255, 176, 60);
const GREEN: Color32 = Color32::from_rgb(95, 220, 130);
const RED: Color32 = Color32::from_rgb(255, 95, 80);

/// `--self-test out.png seconds` runs the largest mesh, then writes a picture and timings.
#[derive(Clone)]
struct SelfTest {
    png: PathBuf,
    seconds: f64,
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let test = args.iter().position(|a| a == "--self-test").and_then(|i| {
        Some(SelfTest {
            png: args.get(i + 1)?.into(),
            seconds: args.get(i + 2)?.parse().ok()?,
        })
    });
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(cores.saturating_sub(2).max(1))
        .start_handler(|_| lower_priority())
        .build_global();
    let mut window = egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]);
    // `--at x y` opens the window at a fixed place, for example on a second screen.
    if let Some(i) = args.iter().position(|a| a == "--at") {
        let n = |k: usize| args.get(i + k).and_then(|v| v.parse::<f32>().ok());
        if let (Some(x), Some(y)) = (n(1), n(2)) {
            window = window
                .with_position([x, y])
                .with_inner_size([1100.0, 700.0]);
        }
    }
    if test.is_some() {
        // A fully covered window gets no frames, so the test would never end.
        window = window.with_always_on_top().with_active(false);
    }
    let mut options = eframe::NativeOptions {
        depth_buffer: 32,
        viewport: window,
        ..Default::default()
    };
    // Drawing on the second GPU leaves the RTX free for solving.
    let dedicated = args.iter().any(|a| a == "--ui-dedicated");
    if let egui_wgpu::WgpuSetup::CreateNew(s) = &mut options.wgpu_options.wgpu_setup {
        s.power_preference = if dedicated {
            wgpu::PowerPreference::HighPerformance
        } else {
            wgpu::PowerPreference::LowPower
        };
    }
    eframe::run_native(
        "toposimlite",
        options,
        Box::new(move |cc| {
            let rs = cc
                .wgpu_render_state
                .as_ref()
                .ok_or("No graphics available")?;
            view::install(rs);
            let mut v = egui::Visuals::dark();
            v.panel_fill = Color32::from_rgb(9, 12, 14);
            cc.egui_ctx.set_visuals(v);
            Ok(Box::new(App::new(
                &cc.egui_ctx,
                rs.adapter.get_info().name,
                test,
            )))
        }),
    )
}

type GpuSlot = Arc<Mutex<Option<Result<Arc<GpuContext>, String>>>>;

struct App {
    gpu: GpuSlot,
    ui_gpu: String,
    run: Option<Arc<RunHandle>>,
    paused: bool,
    size: usize,
    threshold: f32,
    shared_threshold: Arc<AtomicU32>,
    faces: Arc<Mutex<Arc<Faces>>>,
    versions: Arc<AtomicU64>,
    camera: view::Camera,
    last_frame: Instant,
    gaps: VecDeque<f32>,
    work: VecDeque<f32>,
    test: Option<SelfTest>,
    test_start: Option<Instant>,
    focused: [usize; 2],
}

fn median_worst(v: &VecDeque<f32>) -> (f32, f32) {
    let mut s: Vec<f32> = v.iter().copied().collect();
    s.sort_by(f32::total_cmp);
    match s.last() {
        Some(&worst) => (s[s.len() / 2], worst),
        None => (0.0, 0.0),
    }
}

impl App {
    fn new(ctx: &egui::Context, ui_gpu: String, test: Option<SelfTest>) -> Self {
        let gpu: GpuSlot = Arc::default();
        let (slot, ctx) = (gpu.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = GpuContext::new().map(Arc::new).map_err(|e| e.to_string());
            *slot.lock().unwrap() = Some(r);
            ctx.request_repaint();
        });
        let size = if test.is_some() { 3 } else { 1 };
        Self {
            gpu,
            ui_gpu,
            run: None,
            paused: false,
            size,
            threshold: 0.5,
            shared_threshold: Arc::new(AtomicU32::new(0.5f32.to_bits())),
            faces: Arc::new(Mutex::new(Arc::new(Faces {
                grid: Grid::new(1, 1, 1, 1.0),
                data: vec![],
                version: 0,
            }))),
            versions: Arc::new(AtomicU64::new(1)),
            camera: view::Camera {
                yaw: 0.6,
                pitch: 0.45,
                distance: 2.3,
            },
            last_frame: Instant::now(),
            gaps: VecDeque::new(),
            work: VecDeque::new(),
            test,
            test_start: None,
            focused: [0; 2],
        }
    }

    fn start(&mut self, ctx: &egui::Context, gpu: Arc<GpuContext>) {
        let [nx, ny, nz] = SIZES[self.size];
        let grid = Grid::new(nx, ny, nz, 0.64 / nx as f64);
        let run = Arc::new(Optimizer::spawn(
            Problem::cantilever(grid),
            Settings::default(),
            Box::new(GpuSolver::new(gpu)),
        ));
        self.paused = false;
        self.gaps.clear();
        self.work.clear();
        // Builds the visible surface whenever the result or the threshold changes.
        let watch: Weak<RunHandle> = Arc::downgrade(&run);
        let (out, versions, threshold, ctx) = (
            self.faces.clone(),
            self.versions.clone(),
            self.shared_threshold.clone(),
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let mut done = (0, 0);
            while let Some(run) = watch.upgrade() {
                let t = threshold.load(Ordering::Relaxed);
                if let Some(s) = run.latest().filter(|s| (s.iteration, t) != done) {
                    let data = mesh::faces(grid, &s.density, f32::from_bits(t));
                    let version = versions.fetch_add(1, Ordering::Relaxed);
                    // Checked under the lock so a reset can never be undone by a late result.
                    let mut slot = out.lock().unwrap();
                    if watch.strong_count() > 1 {
                        *slot = Arc::new(Faces {
                            grid,
                            data,
                            version,
                        });
                        ctx.request_repaint();
                    }
                    done = (s.iteration, t);
                }
                drop(run);
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        self.run = Some(run);
    }

    fn reset(&mut self) {
        if let Some(r) = self.run.take() {
            r.cancel();
        }
        let grid = self.faces.lock().unwrap().grid;
        *self.faces.lock().unwrap() = Arc::new(Faces {
            grid,
            data: vec![],
            version: self.versions.fetch_add(1, Ordering::Relaxed),
        });
    }

    fn side(&mut self, ui: &mut egui::Ui) {
        ui.add_space(8.0);
        ui.label(
            RichText::new("toposimlite")
                .color(AMBER)
                .size(22.0)
                .strong(),
        );
        ui.label("Stage 1: solver proof");
        ui.separator();
        let gpu = self.gpu.lock().unwrap().clone();
        let state = self.run.as_ref().map(|r| r.state());
        let busy = state == Some(RunState::Running);
        ui.add_enabled_ui(!busy, |ui| {
            egui::ComboBox::from_label("Mesh")
                .selected_text(label(self.size))
                .show_ui(ui, |ui| {
                    for i in 0..SIZES.len() {
                        ui.selectable_value(&mut self.size, i, label(i));
                    }
                });
        });
        ui.horizontal(|ui| {
            if busy {
                let text = if self.paused { "Resume" } else { "Pause" };
                if ui.button(text).clicked() {
                    self.paused = !self.paused;
                    self.run.as_ref().unwrap().pause(self.paused);
                }
            } else {
                let ready = matches!(gpu, Some(Ok(_)));
                if ui.add_enabled(ready, egui::Button::new("Run")).clicked() {
                    self.reset();
                    if let Some(Ok(g)) = &gpu {
                        self.start(ui.ctx(), g.clone());
                    }
                }
            }
            if ui.button("Reset").clicked() {
                self.reset();
            }
        });
        if ui
            .add(egui::Slider::new(&mut self.threshold, 0.05..=0.95).text("Show density above"))
            .changed()
        {
            self.shared_threshold
                .store(self.threshold.to_bits(), Ordering::Relaxed);
        }
        ui.separator();
        match &gpu {
            None => drop(ui.label("Starting the graphics card...")),
            Some(Err(e)) => drop(ui.colored_label(RED, e)),
            Some(Ok(g)) => drop(ui.label(format!("Solver: {}", g.adapter_name()))),
        }
        ui.label(format!("Display: {}", self.ui_gpu));
        match &state {
            None => drop(ui.label("Ready")),
            Some(RunState::Running) => {
                let t = if self.paused { "Paused" } else { "Running" };
                ui.colored_label(AMBER, t);
            }
            Some(RunState::Converged) => drop(ui.colored_label(GREEN, "Converged")),
            Some(RunState::Stopped) => {
                ui.colored_label(AMBER, "Stopped before converging");
            }
            Some(RunState::Failed(m)) => drop(ui.colored_label(RED, m)),
        }
        if let Some(s) = self.run.as_ref().and_then(|r| r.latest()) {
            egui::Grid::new("values").num_columns(2).show(ui, |ui| {
                let mut row = |a: &str, b: String| {
                    ui.label(a);
                    ui.monospace(b);
                    ui.end_row();
                };
                row("Iteration", s.iteration.to_string());
                row("Compliance", format!("{:.4e} J", s.compliance));
                row("Volume", format!("{:.2} %", 100.0 * s.volume));
                row("Change", format!("{:.4}", s.change));
                row("True error", format!("{:.1e}", s.rel_residual));
                row("CG steps", s.solver_iterations.to_string());
                row("Step time", format!("{:.3} s", s.step_time.as_secs_f64()));
            });
        }
        ui.separator();
        let (m, w) = median_worst(&self.gaps);
        ui.monospace(format!("Frame  {m:5.1} ms  worst {w:5.1}"));
        let (m, w) = median_worst(&self.work);
        ui.monospace(format!("UI CPU {m:5.1} ms  worst {w:5.1}"));
        ui.separator();
        ui.small("Drag to turn, scroll to zoom. Cantilever test: left face held, 1 kN down on the lower right edge.");
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::drag());
        let d = resp.drag_delta();
        self.camera.yaw -= d.x * 0.008;
        self.camera.pitch = (self.camera.pitch + d.y * 0.008).clamp(-1.5, 1.5);
        if resp.hovered() {
            let s = ui.input(|i| i.smooth_scroll_delta().y);
            self.camera.distance = (self.camera.distance * (-s * 0.002).exp()).clamp(0.6, 8.0);
        }
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(5, 7, 9));
        if rect.width() > 1.0 && rect.height() > 1.0 {
            let faces = self.faces.lock().unwrap().clone();
            let draw = view::Draw::new(faces, &self.camera, rect.width() / rect.height());
            ui.painter()
                .add(egui_wgpu::Callback::new_paint_callback(rect, draw));
        }
    }

    fn self_test(&mut self, ctx: &egui::Context) {
        let Some(t) = self.test.clone() else { return };
        ctx.request_repaint();
        self.camera.yaw += 0.004;
        self.focused[ctx.input(|i| i.focused) as usize] += 1;
        let Some(start) = self.test_start else {
            let gpu = self.gpu.lock().unwrap().clone();
            if let Some(Ok(g)) = gpu {
                self.start(ctx, g);
                self.test_start = Some(Instant::now());
            }
            return;
        };
        if start.elapsed().as_secs_f64() < t.seconds {
            return;
        }
        self.test = None;
        let (gm, gw) = median_worst(&self.gaps);
        let (wm, ww) = median_worst(&self.work);
        let over = self.gaps.iter().filter(|g| **g > 16.0).count();
        let mut report = format!(
            "display {}\nframe interval median {gm:.2} ms worst {gw:.2} ms, over 16 ms: {over} of {}\nui cpu median {wm:.2} ms worst {ww:.2} ms\nfocused {:.0} %\nfaces {}\n",
            self.ui_gpu,
            self.gaps.len(),
            100.0 * self.focused[1] as f32 / (self.focused[0] + self.focused[1]).max(1) as f32,
            self.faces.lock().unwrap().data.len()
        );
        if let Some(r) = &self.run {
            report += &format!("state {:?}\n", r.state());
            if let Some(s) = r.latest() {
                report += &format!(
                    "iteration {} step {:.3} s\n",
                    s.iteration,
                    s.step_time.as_secs_f64()
                );
            }
        }
        let close = ctx.clone();
        let shot = egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
            let _ = std::fs::write(t.png.with_extension("txt"), report);
            if let Ok(f) = std::fs::File::create(&t.png) {
                let mut e = png::Encoder::new(f, img.width() as u32, img.height() as u32);
                e.set_color(png::ColorType::Rgba);
                if let Ok(mut w) = e.write_header() {
                    let _ = w.write_image_data(img.as_raw());
                }
            }
            close.send_viewport_cmd(egui::ViewportCommand::Close);
            close.request_repaint();
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(shot));
    }
}

fn label(i: usize) -> String {
    let [a, b, c] = SIZES[i];
    format!("{a} x {b} x {c} ({}k)", a * b * c / 1000)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let now = Instant::now();
        let gap = (now - self.last_frame).as_secs_f32() * 1e3;
        self.last_frame = now;
        if self
            .run
            .as_ref()
            .is_some_and(|r| r.state() == RunState::Running)
        {
            self.gaps.push_back(gap);
            self.work
                .push_back(frame.info().cpu_usage.unwrap_or(0.0) * 1e3);
            // Keep a long history for the self-test, a short one for the live readout.
            let keep = if self.test.is_some() { 20_000 } else { 600 };
            while self.gaps.len() > keep {
                self.gaps.pop_front();
                self.work.pop_front();
            }
            ui.ctx().request_repaint();
        }
        egui::Panel::left("side")
            .default_size(290.0)
            .show(ui, |ui| self.side(ui));
        egui::CentralPanel::no_frame().show(ui, |ui| self.viewport(ui));
        let ctx = ui.ctx().clone();
        self.self_test(&ctx);
    }
}
