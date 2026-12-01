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

const STEPS: [&str; 14] = [
    "1-sketch",
    "2-preview",
    "3-von-mises",
    "4-load-paths",
    "5-bend",
    "6-section",
    "7-solving",
    "8-optimized",
    "9-tension",
    "10-blueprint",
    "11-paper",
    "12-2d",
    "13-console-preview",
    "14-console-stress",
];

impl Shots {
    pub fn new(folder: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&folder);
        Self {
            folder,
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
    /// Returns true when finished.
    pub fn run_shots(&mut self, ctx: &egui::Context, gap: f32, work: f32) -> bool {
        let Some(mut s) = self.shots.take() else {
            return false;
        };
        ctx.request_repaint();
        let busy = self.busy();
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
        if s.step >= STEPS.len() {
            let mut text = vec![summary("idle", &s.idle), summary("solving", &s.solving)];
            text.push(format!("display {}", self.ui_gpu));
            text.push(format!("font {}", self.font));
            text.extend(s.notes.iter().cloned());
            let _ = std::fs::write(s.folder.join("report.txt"), text.join("\n"));
            self.shots = Some(s);
            return true;
        }
        let name = STEPS[s.step];
        if !s.entered {
            s.entered = true;
            s.began = Instant::now();
            match s.step {
                0 => self.load(Design::examples().remove(1)),
                1 => self.tab = Tab::Model,
                2 => {
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::VonMises;
                }
                3 => self.options.mode = Mode::LoadPaths,
                4 => {
                    self.options.mode = Mode::Displacement;
                    self.options.bend = 0.08;
                }
                5 => {
                    self.options.bend = 0.0;
                    self.options.mode = Mode::VonMises;
                    self.section_on = true;
                    self.section = (2, 0.5);
                }
                6 => {
                    self.section_on = false;
                    let mut d = Design::examples().remove(0);
                    d.cells = 128;
                    d.size = [0.2, 0.1, 0.1];
                    d.supports[0].region.max[2] = 0.1;
                    d.loads[0].region.max[2] = 0.1;
                    d.optimize.max_iterations = 30;
                    self.load(d);
                    self.tab = Tab::Model;
                    self.do_action(ctx, Action::Optimize);
                    self.options.mode = Mode::Density;
                }
                8 => self.options.mode = Mode::Principal,
                9 => self.set_theme(ctx, 2),
                10 => self.set_theme(ctx, 3),
                12 => {
                    self.set_theme(ctx, 1);
                    self.load(Design::examples().remove(1));
                    self.tab = Tab::Model;
                }
                13 => {
                    self.do_action(ctx, Action::Analyze);
                    self.options.mode = Mode::LoadPaths;
                }
                11 => {
                    self.set_theme(ctx, 0);
                    let mut d = Design::examples().remove(4);
                    d.optimize.max_iterations = 40;
                    self.load(d);
                    self.tab = Tab::Model;
                    self.do_action(ctx, Action::Optimize);
                    self.options.mode = Mode::Density;
                    self.do_action(ctx, Action::ViewFront);
                }
                _ => {}
            }
        }
        let t = s.began.elapsed().as_secs_f32();
        let solved = match s.step {
            2 | 7 | 11 | 13 => !busy && self.run.is_some(),
            6 => t > 8.0,
            _ => true,
        };
        let ready = (solved && t > 2.5 && self.scene_is_current()) || t > 90.0;
        if ready && !s.asked {
            s.asked = true;
            let (a, b) = (summary("gap", &s.step_gaps), summary("cpu", &s.step_work));
            s.notes.push(format!("{name}: {a} | {b}"));
            s.step_gaps.clear();
            s.step_work.clear();
            s.saved = Arc::default();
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
                if !matches!(state, RunState::Running) || s.step == 6 {
                    s.notes
                        .push(format!("{name}: {state:?} {}", last.unwrap_or_default()));
                }
            }
            if t > 90.0 {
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
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(shot));
        }
        if s.asked && s.saved.load(Ordering::Relaxed) {
            s.asked = false;
            s.entered = false;
            s.step += 1;
        }
        self.shots = Some(s);
        false
    }
}
