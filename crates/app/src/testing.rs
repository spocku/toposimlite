//! The Tests tab: pick a virtual test, set it up, run it, read what it found.
use crate::actions::Action;
use crate::live::Live;
use crate::task::Task;
use crate::theme::color;
use crate::{App, Level, Tab};
use eframe::egui::{self, RichText, Ui};
use std::collections::HashMap;
use std::sync::Arc;
use topo_core::Quantity;
use topo_tests::{registry, Input, Kind, Outcome, Test, Value, Values};

pub struct Bench {
    pub tests: Vec<Box<dyn Test>>,
    pub pick: usize,
    pub values: HashMap<&'static str, Values>,
    /// Test the optimized shape rather than the part as drawn.
    pub optimized: bool,
    pub run: Option<TestRun>,
    pub layer: usize,
    /// Counts started runs, so each result gets its own picture.
    pub number: u64,
    /// The running test's curves as they arrive.
    pub live: Option<Live>,
}

pub struct TestRun {
    pub task: Task<Outcome>,
    pub revision: u64,
    pub name: &'static str,
    /// What was asked for, for the project's studies.
    pub inputs: Vec<(String, String)>,
    /// The user pressed Stop: nothing of it goes into the studies.
    pub cancelled: bool,
}

impl Default for Bench {
    fn default() -> Self {
        Self {
            tests: registry(),
            pick: 0,
            values: HashMap::new(),
            optimized: true,
            run: None,
            layer: 0,
            number: 0,
            live: None,
        }
    }
}

impl Bench {
    pub fn running(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.task.running())
    }
    pub fn outcome(&self) -> Option<Arc<Outcome>> {
        self.run.as_ref()?.task.result()
    }
    /// Scene key slot for the current test result.
    pub fn key(&self) -> u64 {
        u64::MAX - self.number
    }
}

impl App {
    fn test_input(&self) -> Result<Input, String> {
        let d = &self.doc.design;
        let optimized = self.bench.optimized
            && self
                .run
                .as_ref()
                .is_some_and(|r| !r.analyze && r.handle.latest().is_some());
        if optimized {
            let r = self.run.as_ref().unwrap();
            let s = r.handle.latest().unwrap();
            return Ok(Input {
                design: d.clone(),
                problem: r.problem.clone(),
                density: Some(s.density.clone()),
            });
        }
        let built = d.build(self.power.max_cells).map_err(|e| e.to_string())?;
        Ok(Input {
            design: d.clone(),
            problem: Arc::new(built.problem),
            density: None,
        })
    }

    pub fn start_test(&mut self, ctx: &egui::Context) {
        let input = match self.test_input() {
            Ok(i) => i,
            Err(e) => {
                self.say(Level::Bad, e);
                return;
            }
        };
        let b = &mut self.bench;
        let test = &b.tests[b.pick];
        let (id, name) = (test.id(), test.name());
        let values = b
            .values
            .entry(id)
            .or_insert_with(|| Values::defaults(test.as_ref(), &input.design))
            .clone();
        let inputs = crate::history::test_inputs(
            test.as_ref(),
            &input.design,
            &values,
            input.density.is_some(),
        );
        let wake = ctx.clone();
        let (live, tx) = Live::new(id);
        let ping = ctx.clone();
        let gpu = match &*self.gpu.lock().unwrap() {
            Some(Ok(g)) => Some(g.clone()),
            _ => None,
        };
        let task = Task::spawn(
            move || wake.request_repaint(),
            move |c| {
                let t = registry()
                    .into_iter()
                    .find(|t| t.id() == id)
                    .expect("the test is registered");
                // Each sample goes to the graphs under the view, which draw it at once.
                let sample = |i: usize, p: [f64; 2]| {
                    if tx.send((i, p)).is_ok() {
                        ping.request_repaint();
                    }
                };
                let ctl = topo_tests::Ctl {
                    cancel: c.cancel,
                    progress: c.progress,
                    gpu,
                    live: &sample,
                };
                topo_tests::run(t.as_ref(), &input, &values, &ctl)
            },
        );
        b.run = Some(TestRun {
            task,
            revision: self.doc.revision,
            name,
            inputs,
            cancelled: false,
        });
        b.layer = 0;
        b.number += 1;
        b.live = Some(live);
        self.tab = Tab::Tests;
        self.say(Level::Info, format!("{name}: running..."));
    }

    pub fn tests_left(&mut self, ui: &mut Ui) {
        self.title_text(ui, "Virtual tests");
        let pick = self.bench.pick;
        for i in 0..self.bench.tests.len() {
            let (name, hint, missing) = {
                let t = &self.bench.tests[i];
                (t.name(), t.hint(), t.missing(&self.doc.design))
            };
            let text = if missing.is_some() {
                RichText::new(name).color(color(&self.theme().text_dim))
            } else {
                RichText::new(name)
            };
            let r = ui
                .selectable_label(pick == i, text)
                .on_hover_text(missing.clone().unwrap_or_else(|| hint.into()));
            if r.clicked() {
                self.bench.pick = i;
            }
        }
        ui.separator();
        let has_result = self
            .run
            .as_ref()
            .is_some_and(|r| !r.analyze && r.handle.latest().is_some());
        ui.horizontal_wrapped(|ui| {
            ui.label("Test");
            ui.selectable_value(&mut self.bench.optimized, false, "As drawn");
            ui.add_enabled_ui(has_result, |ui| {
                ui.selectable_value(&mut self.bench.optimized, true, "Optimized")
                    .on_disabled_hover_text("Optimize first");
            });
        });
        let test = &self.bench.tests[self.bench.pick];
        self.dim_text(ui, test.hint());
        if let Some(m) = test.missing(&self.doc.design) {
            ui.colored_label(color(&self.theme().warning), m);
        }
        let params = test.params(&self.doc.design);
        let id = test.id();
        let design = self.doc.design.clone();
        let u = design.units;
        let values = self.bench.values.entry(id).or_insert_with(|| {
            Values::defaults(self.bench.tests[self.bench.pick].as_ref(), &design)
        });
        egui::Grid::new("test form").num_columns(2).show(ui, |ui| {
            for p in params {
                ui.label(p.label).on_hover_text(p.hint);
                let mut v = values.get(p.key);
                match &p.kind {
                    Kind::Number(q, min) => {
                        let (unit, k) = u.unit(*q);
                        let mut shown = v / k;
                        let speed = (shown.abs() * 0.01).max(1e-3);
                        let r = ui.add(
                            egui::DragValue::new(&mut shown)
                                .speed(speed)
                                .range(min / k..=f64::MAX)
                                .max_decimals(5)
                                .suffix(if unit.is_empty() {
                                    String::new()
                                } else {
                                    format!(" {unit}")
                                }),
                        );
                        if r.changed() {
                            v = shown * k;
                        }
                    }
                    Kind::Choice(list) => {
                        let mut i = v as usize;
                        egui::ComboBox::from_id_salt(p.key)
                            .selected_text(list.get(i).cloned().unwrap_or_default())
                            .show_ui(ui, |ui| {
                                for (k, name) in list.iter().enumerate() {
                                    ui.selectable_value(&mut i, k, name);
                                }
                            });
                        v = i as f64;
                    }
                    Kind::Switch => {
                        let mut on = v != 0.0;
                        ui.checkbox(&mut on, "");
                        v = on as u8 as f64;
                    }
                }
                values.set(p.key, v);
                ui.end_row();
            }
        });
        if ui.button("Reset values").clicked() {
            self.bench.values.remove(id);
        }
        ui.horizontal_wrapped(|ui| {
            self.button(ui, Action::RunTest);
            self.button(ui, Action::Stop);
        });
    }

    pub fn tests_right(&mut self, ui: &mut Ui) {
        let Some(run) = &self.bench.run else {
            self.dim_text(ui, "Pick a test on the left and press Run test.");
            return;
        };
        self.title_text(ui, run.name);
        if run.task.running() {
            let (text, share) = run.task.progress();
            ui.add(egui::ProgressBar::new(share).text(text));
            return;
        }
        let Some(o) = run.task.result() else {
            return;
        };
        if run.revision != self.doc.revision {
            ui.colored_label(
                color(&self.theme().warning),
                "The design changed after this test. Run it again.",
            );
        }
        if !o.valid {
            ui.colored_label(
                color(&self.theme().danger),
                "NOT VALID: do not use these numbers.",
            );
        }
        let u = self.doc.design.units;
        let (dim, data) = (
            color(&self.theme().text_dim),
            color(self.theme().data.as_ref().unwrap_or(&self.theme().text)),
        );
        for r in &o.rows {
            let v = match &r.value {
                Value::Si(v, Quantity::Cycles) => format!("{v:.3e} cycles"),
                Value::Si(v, q) => u.text(*q, *v),
                Value::Text(t) => t.clone(),
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&r.label).color(dim));
                ui.label(RichText::new(v).color(data));
            });
            if !r.note.is_empty() {
                ui.label(RichText::new(&r.note).small().color(dim));
            }
        }
        let warn = color(&self.theme().warning);
        for w in &o.warnings {
            ui.colored_label(warn, w);
        }
        egui::CollapsingHeader::new("Assumptions")
            .default_open(false)
            .show(ui, |ui| {
                for a in &o.assumptions {
                    ui.label(RichText::new(a).small());
                }
            });
        self.dim_text(
            ui,
            format!(
                "Took {:.1} s. These are estimates for study, not certification.",
                o.seconds
            ),
        );
    }

    /// Picture of the tested part above, its player and graphs below: live while it runs,
    /// the finished ones after.
    pub fn tests_center(&mut self, ui: &mut Ui) {
        if let Some(l) = &mut self.bench.live {
            l.drain();
        }
        let running = self.bench.running();
        let outcome = self.bench.outcome().filter(|_| !running);
        let (curves, cursor, bar) = match &outcome {
            Some(o) => {
                let view = o.view.as_ref();
                let frames = view.is_some_and(|v| !v.frames.is_empty());
                let timeline = view.map(|v| v.timeline);
                let cursor = (frames && timeline == Some(topo_tests::Timeline::Time))
                    .then_some(self.player.t);
                let bar = match view {
                    Some(v) if frames => crate::player::Bar::Player(v.timeline),
                    Some(_) => crate::player::Bar::Still,
                    None => crate::player::Bar::None,
                };
                (o.curves.clone(), cursor, bar)
            }
            None if running => (
                self.bench
                    .live
                    .as_ref()
                    .map(|l| l.curves.clone())
                    .unwrap_or_default(),
                None,
                crate::player::Bar::None,
            ),
            None => (vec![], None, crate::player::Bar::None),
        };
        self.center(ui, bar, &curves, cursor, running);
    }
}
