//! The frame around the work: menu bar with quick-access buttons, the command bar (tabs of
//! labelled icon buttons), the Feature tree that turns into Properties while something is
//! edited, and the status bar.
use crate::actions::{self, Action};
use crate::icons::{self, Icon};
use crate::layout::{Fit, Layout, Pane};
use crate::scene::Mode;
use crate::sketch::{role_color, Pick, Tool};
use crate::theme::{color, ResultsRamp, Theme};
use crate::{App, Level, Tab};
use eframe::egui::{self, Color32, CornerRadius, FontId, Rect, RichText, Sense, Ui, Vec2};
use topo_core::design::*;
use topo_core::{Design, Units};

/// The home screen, or a part being worked on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    Home,
    Part,
}

/// The command bar's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ribbon {
    Features,
    Sketch,
    Simulation,
    Optimize,
    Tests,
    Drawing,
    Report,
}

impl Ribbon {
    pub const ALL: [Ribbon; 7] = [
        Ribbon::Features,
        Ribbon::Sketch,
        Ribbon::Simulation,
        Ribbon::Optimize,
        Ribbon::Tests,
        Ribbon::Drawing,
        Ribbon::Report,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Ribbon::Features => "Features",
            Ribbon::Sketch => "Sketch",
            Ribbon::Simulation => "Simulation",
            Ribbon::Optimize => "Optimize",
            Ribbon::Tests => "Tests",
            Ribbon::Drawing => "Drawing",
            Ribbon::Report => "Report",
        }
    }
}

/// Features of the 3D model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureKind {
    Sketch,
    Extrude,
    Cut,
    Revolve,
    RevolvedCut,
    Sweep,
    Loft,
    Fillet,
    Chamfer,
    Shell,
    Hole,
    LinearPattern,
    CircularPattern,
    Mirror,
    Plane,
}

/// What the Properties panel is editing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editing {
    Feature(usize),
    NewFeature(FeatureKind),
    Sketch(usize),
    Fixture(usize),
    Load(usize),
    Gravity(usize),
    Mass(usize),
}

/// The left panel shows the Feature tree, or the Properties of one thing being edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Tree,
    Properties(Editing),
}

/// What a properties form asks for this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormResult {
    Open,
    Ok,
    Cancel,
}

/// Study items a button adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Add {
    Fixture,
    Force,
    Pressure,
    Torque,
    Gravity,
    Mass,
    Spin,
    Case,
}

/// What a command bar button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Act(Action),
    /// Starts a feature of the 3D model (a part made with New part).
    Feature(FeatureKind),
    /// A tool of the open sketch.
    SketchTool(crate::sketcher::Tool),
    /// Leaves the open sketch, keeping it.
    ExitSketch,
    Insert(Add),
    /// A drawing tool of the optimization's design space.
    Draw(Tool),
    /// What new shapes in the design space are.
    Paint(Role),
    Snap,
    DesignSpace,
}

pub struct Button {
    pub label: &'static str,
    pub tip: &'static str,
    pub icon: Icon,
    pub cmd: Cmd,
}

const fn b(label: &'static str, icon: Icon, cmd: Cmd, tip: &'static str) -> Button {
    Button {
        label,
        tip,
        icon,
        cmd,
    }
}

use crate::sketcher::Tool as T;
use Cmd::*;
use FeatureKind as F;

#[rustfmt::skip]
const FEATURES: &[&[Button]] = &[
    &[b("Sketch", Icon::Sketch, Feature(F::Sketch), "Sketch: draw a 2D profile on a plane or a flat face of the part")],
    &[
        b("Extrude", Icon::Extrude, Feature(F::Extrude), "Extruded boss: add material by pushing a closed sketch out of its plane"),
        b("Cut", Icon::Cut, Feature(F::Cut), "Extruded cut: remove material by pushing a closed sketch through the part"),
        b("Revolve", Icon::Revolve, Feature(F::Revolve), "Revolved boss: turn a sketch about a centre line to add material"),
        b("Rev. cut", Icon::RevolvedCut, Feature(F::RevolvedCut), "Revolved cut: turn a sketch about a centre line to remove material"),
        b("Sweep", Icon::Sweep, Feature(F::Sweep), "Sweep: move a profile along a path sketch"),
        b("Loft", Icon::Loft, Feature(F::Loft), "Loft: blend between two or more profiles on different planes"),
    ],
    &[
        b("Fillet", Icon::Fillet, Feature(F::Fillet), "Fillet: round edges to a radius; a picked edge rounds the whole edge loop between its two faces"),
        b("Chamfer", Icon::Chamfer, Feature(F::Chamfer), "Chamfer: bevel edges by a distance; a picked edge bevels the whole edge loop between its two faces"),
        b("Shell", Icon::Shell, Feature(F::Shell), "Shell: hollow the part to a wall thickness, leaving picked faces open"),
        b("Hole", Icon::Hole, Feature(F::Hole), "Hole: simple, counterbored or countersunk, at a picked point on a face"),
    ],
    &[
        b("Linear", Icon::LinearPattern, Feature(F::LinearPattern), "Linear pattern: repeat features along a direction"),
        b("Circular", Icon::CircularPattern, Feature(F::CircularPattern), "Circular pattern: repeat features around an axis"),
        b("Mirror", Icon::Mirror, Feature(F::Mirror), "Mirror: copy features to the other side of a plane"),
    ],
    &[
        b("Plane", Icon::Plane, Feature(F::Plane), "Reference plane: a plane offset from another plane or a flat face"),
        b("Import", Icon::ImportPart, Act(Action::ImportPart), "Bring in a part made elsewhere (STL or OBJ) as the solid, a must-stay region or a hole"),
    ],
];

#[rustfmt::skip]
const SKETCH: &[&[Button]] = &[
    &[
        b("Select", Icon::Select, SketchTool(T::Select), "Select: click items, drag points, double-click a dimension to change it (Esc)"),
    ],
    &[
        b("Line", Icon::Line, SketchTool(T::Line), "Line: click points one after another; Esc ends the chain"),
        b("Centre line", Icon::CentreLine, SketchTool(T::CentreLine), "Centre line: a construction line, used as an axis or for mirroring"),
        b("Rectangle", Icon::Rectangle, SketchTool(T::Rect), "Corner rectangle: click one corner, then the opposite one"),
        b("Centre rect", Icon::CentreRectangle, SketchTool(T::CentreRect), "Centre rectangle: click the middle, then a corner"),
        b("Circle", Icon::Circle, SketchTool(T::Circle), "Circle: click the centre, then a point on the circle"),
        b("Arc", Icon::Arc, SketchTool(T::Arc), "Three-point arc: click both ends, then a point on the arc"),
        b("Polygon", Icon::Polygon, SketchTool(T::Polygon), "Polygon: a regular polygon; set the number of sides in Properties"),
        b("Slot", Icon::Slot, SketchTool(T::Slot), "Slot: click both end centres, then the width"),
        b("Spline", Icon::Spline, SketchTool(T::Spline), "Spline: a smooth curve through clicked points; Enter ends it"),
        b("Point", Icon::Point, SketchTool(T::Point), "Point: a sketch point, for holes and references"),
    ],
    &[
        b("Trim", Icon::Trim, SketchTool(T::Trim), "Trim: click the piece of a curve to remove between its crossings"),
        b("Offset", Icon::Offset, SketchTool(T::Offset), "Offset: copy picked curves at a set distance"),
        b("Mirror", Icon::Mirror, SketchTool(T::Mirror), "Mirror: pick curves, then a centre line to mirror them about"),
        b("Fillet", Icon::Fillet, SketchTool(T::Fillet), "Sketch fillet: click the corner where two lines meet"),
        b("Linear", Icon::LinearPattern, SketchTool(T::LinearPattern), "Linear sketch pattern: repeat picked curves along a direction"),
        b("Circular", Icon::CircularPattern, SketchTool(T::CircularPattern), "Circular sketch pattern: repeat picked curves around a point"),
    ],
    &[
        b("Dimension", Icon::Dimension, SketchTool(T::Dimension), "Smart dimension: length, distance, radius, diameter or angle, chosen by what you pick"),
        b("Relations", Icon::Relations, SketchTool(T::Relations), "Relations: horizontal, vertical, coincident, parallel, perpendicular, tangent, equal, concentric or fixed"),
    ],
    &[b("Exit sketch", Icon::Ok, ExitSketch, "Exit sketch: keep the sketch and return to the part (Enter)")],
];

#[rustfmt::skip]
const SIMULATION: &[&[Button]] = &[
    &[
        b("Fixture", Icon::Fixture, Insert(Add::Fixture), "Fixture: hold part of the solid still"),
        b("Force", Icon::Force, Insert(Add::Force), "Force: push or pull on part of the solid, in newtons"),
        b("Pressure", Icon::Pressure, Insert(Add::Pressure), "Pressure: push evenly on a face"),
        b("Torque", Icon::Torque, Insert(Add::Torque), "Torque: twist part of the solid about an axis"),
        b("Gravity", Icon::Gravity, Insert(Add::Gravity), "Gravity: the part's own weight, in any direction"),
        b("Mass", Icon::PointMass, Insert(Add::Mass), "Point mass: a weight hung on part of the solid; it follows the case's gravity"),
        b("Spin", Icon::Spin, Insert(Add::Spin), "Spin: the part turning about an axis, loaded by its own inertia"),
        b("Load case", Icon::LoadCase, Insert(Add::Case), "Load case: a set of loads that act together; the study weighs every case"),
    ],
    &[
        b("Analyze", Icon::Analyze, Act(Action::Analyze), "Solve the part: stress, strain, displacement and load paths"),
        b("Verify", Icon::Verify, Act(Action::Verify), "Smooth the shape and analyze it again on a mesh that follows its surface"),
        b("Pause", Icon::Pause, Act(Action::Pause), "Pause or continue the run"),
        b("Stop", Icon::Stop, Act(Action::Stop), "Stop and keep the last result"),
    ],
    &[
        b("Deformed", Icon::Deformed, Act(Action::Bend), "Deformed shape: show the bending, exaggerated"),
        b("Section", Icon::Section, Act(Action::Section), "Section view: cut the view open on a plane"),
        b("Marks", Icon::Marks, Act(Action::Grid), "Show fixtures, loads and the outline in the view"),
    ],
];

#[rustfmt::skip]
const OPTIMIZE: &[&[Button]] = &[
    &[
        b("Design space", Icon::DesignSpace, DesignSpace, "Design space: the 2D drawing of where material may go, with its fixtures and loads"),
        b("Select", Icon::Select, Draw(Tool::Select), "Select: click to select, drag to move"),
        b("Rectangle", Icon::Rectangle, Draw(Tool::Rect), "Rectangle: drag a corner to the opposite corner"),
        b("Circle", Icon::Circle, Draw(Tool::Circle), "Circle: drag from the middle outwards"),
        b("Polygon", Icon::Polygon, Draw(Tool::Polygon), "Polygon: click the corners; click the first one or press Enter to close"),
        b("Brush", Icon::Brush, Draw(Tool::Brush), "Brush: drag to paint"),
        b("Support", Icon::Fixture, Draw(Tool::Support), "Support: click a point, or drag along an edge or over an area"),
        b("Load", Icon::Force, Draw(Tool::Load), "Load: click a point, or drag along an edge or over an area"),
    ],
    &[
        b("Solid", Icon::RoleSolid, Paint(Role::Design), "New shapes are solid that the optimizer may remove"),
        b("Must stay", Icon::RoleKeep, Paint(Role::Keep), "New shapes are solid that the optimizer must keep"),
        b("Hole", Icon::RoleHole, Paint(Role::Hole), "New shapes are empty"),
        b("Snap", Icon::Snap, Snap, "Snap drawn points to a grid"),
    ],
    &[
        b("Optimize", Icon::Optimize, Act(Action::Optimize), "Remove material that carries little load"),
        b("Verify", Icon::Verify, Act(Action::Verify), "Smooth the shape and analyze it again on a mesh that follows its surface"),
        b("Pause", Icon::Pause, Act(Action::Pause), "Pause or continue the run"),
        b("Stop", Icon::Stop, Act(Action::Stop), "Stop and keep the last result"),
    ],
    &[b("Export STL", Icon::Stl, Act(Action::ExportStl), "Save the shown solid for printing, in millimetres")],
];

#[rustfmt::skip]
const TESTS: &[&[Button]] = &[
    &[
        b("Run test", Icon::RunTest, Act(Action::RunTest), "Run the chosen virtual test"),
        b("Stop", Icon::Stop, Act(Action::Stop), "Stop the test"),
    ],
    &[b("Results CSV", Icon::Table, Act(Action::ExportCsv), "Save the last test's or run's numbers as a table")],
];

#[rustfmt::skip]
const DRAWING: &[&[Button]] = &[
    &[
        b("Drawing", Icon::Drawing, Act(Action::ExportDrawing), "Drawing sheet (SVG): three first-angle views with hidden lines, overall dimensions and a title block"),
        b("DXF outline", Icon::Dxf, Act(Action::ExportDxf), "Cut the shown solid at mid-depth and save the outline for CAD or laser cutting"),
    ],
    &[
        b("STL", Icon::Stl, Act(Action::ExportStl), "Save the shown solid as STL for printing, in millimetres"),
        b("OBJ", Icon::Obj, Act(Action::ExportObj), "Save the shown solid as an OBJ mesh, in millimetres"),
    ],
];

#[rustfmt::skip]
const REPORT: &[&[Button]] = &[
    &[
        b("PDF report", Icon::Pdf, Act(Action::ExportPdf), "The project report as a PDF: the part and the studies ticked in the list"),
        b("HTML report", Icon::Html, Act(Action::ExportReport), "The project report as a web page: the part and the studies ticked in the list"),
        b("Delete study", Icon::Cancel, Act(Action::DeleteStudy), "Take the selected study out of the project, after asking"),
        b("Results CSV", Icon::Table, Act(Action::ExportCsv), "Save the last test's or run's numbers as a table"),
    ],
];

/// The commands of each menu that run an action; other menu entries (recent files, examples,
/// themes) are lists, not commands.
/// Each shows its keyboard shortcut beside it.
#[rustfmt::skip]
pub const MENUS: &[(&str, &[Action])] = &[
    ("File", &[Action::New, Action::Open, Action::Save, Action::SaveAs]),
    ("Import", &[Action::ImportPart]),
    ("Export", &[Action::ExportStl, Action::ExportObj, Action::ExportDxf, Action::ExportDrawing, Action::ExportCsv]),
    ("Report", &[Action::ExportPdf, Action::ExportReport, Action::DeleteStudy]),
    ("Edit", &[Action::Undo, Action::Redo, Action::Delete]),
    ("Go to", &[Action::Model, Action::Sketch, Action::Tests]),
    ("Panels", &[Action::LeftPanel, Action::RightPanel]),
    ("Show", &[Action::Section, Action::Bend, Action::Grid]),
    ("Standard views", &[Action::ViewFront, Action::ViewTop, Action::ViewSide, Action::ViewIso]),
    ("Display style", &[Action::XRay]),
    ("Theme", &[Action::NextTheme]),
    ("Screen", &[Action::Effects, Action::LowPower]),
    ("Tools", &[Action::Analyze, Action::Optimize, Action::Verify, Action::RunTest, Action::Pause, Action::Stop]),
    ("Help", &[Action::Tour]),
];

/// The actions of one list of [`MENUS`].
pub fn menu(name: &str) -> &'static [Action] {
    MENUS
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(&[], |(_, list)| list)
}

/// The command bar buttons the Insert menu repeats: every feature, then the study items.
pub fn insert_menu_buttons() -> impl Iterator<Item = &'static Button> {
    FEATURES
        .iter()
        .flat_map(|g| g.iter())
        .filter(|b| matches!(b.cmd, Feature(_)))
        .chain(SIMULATION[0].iter())
}

/// The buttons of a command bar tab, in groups.
pub fn ribbon_buttons(r: Ribbon) -> &'static [&'static [Button]] {
    match r {
        Ribbon::Features => FEATURES,
        Ribbon::Sketch => SKETCH,
        Ribbon::Simulation => SIMULATION,
        Ribbon::Optimize => OPTIMIZE,
        Ribbon::Tests => TESTS,
        Ribbon::Drawing => DRAWING,
        Ribbon::Report => REPORT,
    }
}

/// Colours for painted buttons, read once a frame.
#[derive(Clone, Copy)]
pub struct Ink {
    pub text: Color32,
    pub dim: Color32,
    pub accent: Color32,
    pub hover: Color32,
    pub edge: Color32,
    pub panel: Color32,
    pub radius: u8,
    pub small: f32,
}

impl Ink {
    pub fn of(t: &Theme) -> Self {
        Self {
            text: color(&t.text),
            dim: color(&t.text_dim),
            accent: color(&t.accent),
            hover: color(&t.widget_hover),
            edge: color(&t.card_edge),
            panel: color(&t.card[1]),
            radius: t.radius,
            small: (t.text_size * 0.86).max(11.0),
        }
    }
}

/// A painted button: an icon, with its label under it when `label` is given. `name` is what
/// screen readers say when only the icon is painted.
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    ui: &mut Ui,
    ink: Ink,
    icon: Icon,
    label: Option<&str>,
    name: &str,
    size: Vec2,
    on: bool,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    // Screen readers and keyboard users hear the name even when only the icon is painted.
    let name = label.unwrap_or(name).to_owned();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name.clone()));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    let r = CornerRadius::same(ink.radius);
    if on {
        p.rect_filled(rect, r, ink.accent.gamma_multiply(0.14));
        p.rect_stroke(
            rect,
            r,
            egui::Stroke::new(1.0, ink.accent.gamma_multiply(0.7)),
            egui::StrokeKind::Inside,
        );
    } else if enabled && resp.hovered() {
        p.rect_filled(rect, r, ink.hover);
        p.rect_stroke(
            rect,
            r,
            egui::Stroke::new(1.0, ink.edge),
            egui::StrokeKind::Inside,
        );
    }
    // A keyboard focus ring in the accent, on top of any other state.
    if enabled && resp.has_focus() {
        p.rect_stroke(
            rect,
            r,
            egui::Stroke::new(2.0, ink.accent),
            egui::StrokeKind::Inside,
        );
    }
    // Half strength keeps a disabled label at 3 to 1 or more on the panel.
    let fg = if !enabled {
        ink.text.gamma_multiply(0.5)
    } else if on {
        ink.accent
    } else {
        ink.text
    };
    let icon_size = (size.y.min(size.x) - 10.0).min(24.0);
    match label {
        Some(text) => {
            let box_ = Rect::from_center_size(
                egui::pos2(rect.center().x, rect.top() + 6.0 + icon_size / 2.0),
                Vec2::splat(icon_size),
            );
            icons::paint(p, box_, icon, fg);
            p.text(
                egui::pos2(rect.center().x, rect.bottom() - 5.0),
                egui::Align2::CENTER_BOTTOM,
                text,
                FontId::proportional(ink.small),
                fg,
            );
        }
        None => {
            let box_ = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
            icons::paint(p, box_, icon, fg);
        }
    }
    resp
}

impl App {
    pub fn ink(&self) -> Ink {
        Ink::of(self.theme())
    }

    /// Moves to a command bar tab and the view it works in.
    pub fn set_ribbon(&mut self, r: Ribbon) {
        self.ribbon = r;
        self.tab = match r {
            Ribbon::Tests => Tab::Tests,
            Ribbon::Optimize if self.tab == Tab::Sketch => Tab::Sketch,
            _ => Tab::Model,
        };
    }

    /// The version 1 views: Sketch is the design space under Optimize, Model is Simulation.
    pub fn show_tab(&mut self, t: Tab) {
        self.space = Space::Part;
        match t {
            Tab::Sketch => {
                self.ribbon = Ribbon::Optimize;
                self.tab = Tab::Sketch;
            }
            Tab::Model => {
                if matches!(self.ribbon, Ribbon::Tests) || self.tab == Tab::Sketch {
                    self.ribbon = Ribbon::Simulation;
                }
                self.tab = Tab::Model;
            }
            Tab::Tests => {
                self.ribbon = Ribbon::Tests;
                self.tab = Tab::Tests;
            }
        }
    }

    fn cmd_enabled(&self, c: Cmd) -> bool {
        match c {
            Act(a) => self.enabled(a),
            // A part made with New part has a feature tree; older designs do not.
            Feature(_) => self.doc.design.cad.is_some(),
            SketchTool(_) | ExitSketch => self.modeler.editor.is_some(),
            Insert(_) | Draw(_) | Paint(_) | Snap | DesignSpace => true,
        }
    }

    fn cmd_on(&self, c: Cmd) -> bool {
        match c {
            Act(a) => self.is_on(a),
            Draw(t) => self.tab == Tab::Sketch && self.sketch.tool == t,
            Paint(r) => self.sketch.role == r,
            Snap => self.sketch.snap,
            DesignSpace => self.tab == Tab::Sketch,
            SketchTool(t) => self.modeler.editor.as_ref().is_some_and(|e| e.tool == t),
            _ => false,
        }
    }

    fn run_cmd(&mut self, c: Cmd) {
        match c {
            Act(a) => self.queue.push(a),
            Insert(k) => self.add_item(k),
            Draw(t) => {
                self.show_tab(Tab::Sketch);
                self.sketch.cancel();
                self.sketch.tool = t;
            }
            Paint(r) => self.sketch.role = r,
            Snap => self.sketch.snap = !self.sketch.snap,
            DesignSpace => {
                if self.tab == Tab::Sketch {
                    self.tab = Tab::Model;
                } else {
                    self.show_tab(Tab::Sketch);
                }
            }
            Feature(k) => self.start_feature(k),
            SketchTool(t) => {
                if let Some(e) = self.modeler.editor.as_mut() {
                    e.set_tool(t);
                }
            }
            ExitSketch => {
                if self.modeler.editor.is_some() {
                    self.close_properties(FormResult::Ok);
                }
            }
        }
    }

    fn tip(&self, ui: &Ui, b: &Button) -> String {
        match b.cmd {
            Act(a) => {
                let s = actions::get(a).shortcut;
                let tip = format!("{} ({})", b.tip, ui.ctx().format_shortcut(&s));
                match self.waiting_hint(a) {
                    Some(w) => format!("{tip}\n{w}"),
                    None => tip,
                }
            }
            Feature(_) if self.doc.design.cad.is_none() => {
                format!("{}. Start a new part (File, New) to model in 3D.", b.tip)
            }
            SketchTool(_) if self.modeler.editor.is_none() => {
                format!("{}. Open a sketch first (Features, Sketch).", b.tip)
            }
            _ => b.tip.to_owned(),
        }
    }

    /// Adds a fixture, load or case and opens it for editing.
    pub fn add_item(&mut self, k: Add) {
        self.space = Space::Part;
        if self.tab == Tab::Tests {
            self.show_tab(Tab::Model);
        }
        let before = self.doc.design.clone();
        let d = &mut self.doc.design;
        let [w, h, t] = d.size;
        let face = |x: f64| Region {
            min: [x, 0.0, 0.0],
            max: [x, h, t],
        };
        let load = |name: String, kind: LoadKind, region: Region| Load {
            name,
            region,
            kind,
            case: 0,
            faces: None,
            picks: vec![],
        };
        let n = d.loads.len() + 1;
        let new = match k {
            Add::Fixture => {
                let n = d.supports.len() + 1;
                d.supports.push(Support {
                    name: format!("Fixture {n}"),
                    region: face(0.0),
                    fix: [true; 3],
                    kind: SupportKind::Fixed,
                    faces: None,
                    picks: vec![],
                });
                Some(Editing::Fixture(d.supports.len() - 1))
            }
            Add::Case => {
                let n = d.cases.len() + 1;
                d.cases.push(Case {
                    name: format!("Case {n}"),
                    weight: 1.0,
                });
                self.tree_open.insert("cases");
                None
            }
            other => {
                let (name, kind, region) = match other {
                    Add::Force => ("Force", LoadKind::Force([0.0, -1000.0, 0.0]), face(w)),
                    Add::Pressure => ("Pressure", LoadKind::Pressure(1e6), face(w)),
                    Add::Torque => ("Torque", LoadKind::Torque([0.0, 0.0, 10.0]), face(w)),
                    Add::Mass => ("Mass", LoadKind::Mass { kg: 1.0 }, face(w)),
                    Add::Spin => (
                        "Spin",
                        LoadKind::Spin {
                            axis: [0.0, 0.0, 1.0],
                            point: [w / 2.0, h / 2.0, 0.0],
                            rpm: 3000.0,
                        },
                        face(0.0),
                    ),
                    _ => (
                        "Gravity",
                        LoadKind::Gravity([0.0, -9.81, 0.0]),
                        Region {
                            min: [0.0; 3],
                            max: [0.0; 3],
                        },
                    ),
                };
                d.loads.push(load(format!("{name} {n}"), kind, region));
                Some(self.load_editing(self.doc.design.loads.len() - 1))
            }
        };
        if let Some(e) = new {
            self.open_properties_from(e, before);
        }
    }

    fn load_editing(&self, i: usize) -> Editing {
        match self.doc.design.loads[i].kind {
            LoadKind::Gravity(_) => Editing::Gravity(i),
            LoadKind::Mass { .. } => Editing::Mass(i),
            _ => Editing::Load(i),
        }
    }

    /// Opens the Properties panel; Cancel goes back to the design as it is now.
    pub fn open_properties(&mut self, e: Editing) {
        let before = self.doc.design.clone();
        self.open_properties_from(e, before);
    }

    pub(crate) fn open_properties_from(&mut self, e: Editing, before: Design) {
        self.panel = crate::shell::Panel::Properties(e);
        self.editing_before = Some(before);
        if self.arrangement.fit(Pane::Steps) == Some(Fit::Drawer) {
            self.drawer = Some(Pane::Steps);
        } else if !self.layout.steps.shown {
            self.layout.steps.shown = true;
        }
    }

    pub(crate) fn close_properties(&mut self, r: FormResult) {
        if r == FormResult::Cancel {
            if let Some(mut d) = self.editing_before.take() {
                // Studies kept while the form was open stay.
                d.history = std::mem::take(&mut self.doc.design.history);
                self.doc.design = d;
            }
        }
        self.editing_before = None;
        self.panel = Panel::Tree;
        self.model_closed(r);
    }

    // ---------------------------------------------------------------- menu bar

    pub fn menu_bar(&mut self, ui: &mut Ui) {
        let ink = self.ink();
        let compact = self.arrangement.compact_top;
        let tiny = self.arrangement.tiny_top;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let (mark, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            icons::paint(ui.painter(), mark, Icon::Optimize, ink.accent);
            ui.add_space(4.0);
            if !compact {
                ui.label(RichText::new("TopoSimLite").strong().color(ink.text));
                ui.add_space(10.0);
            }
            // Menu names are plain words until pointed at, as in any desktop menu bar.
            let saved = ui.visuals().widgets.inactive;
            let w = &mut ui.visuals_mut().widgets.inactive;
            w.bg_stroke = egui::Stroke::NONE;
            w.weak_bg_fill = Color32::TRANSPARENT;
            if tiny {
                ui.menu_button("Menu", |ui| self.menus(ui));
            } else {
                self.menus(ui);
            }
            ui.visuals_mut().widgets.inactive = saved;
            ui.add_space(10.0);
            let quick = [
                (Icon::Home, None),
                (Icon::New, Some(Action::New)),
                (Icon::Open, Some(Action::Open)),
                (Icon::Save, Some(Action::Save)),
                (Icon::Undo, Some(Action::Undo)),
                (Icon::Redo, Some(Action::Redo)),
            ];
            for (icon, a) in quick {
                let enabled = a.is_none_or(|a| self.enabled(a));
                let name = a.map_or("Home", |a| actions::get(a).label);
                let r = icon_button(ui, ink, icon, None, name, Vec2::splat(28.0), false, enabled);
                let tip = match a {
                    Some(a) => {
                        let i = actions::get(a);
                        format!("{} ({})", i.hint, ui.ctx().format_shortcut(&i.shortcut))
                    }
                    None => "Home: new, open, examples and recent work".into(),
                };
                let r = r.on_hover_text(&tip).on_disabled_hover_text(&tip);
                if r.clicked() {
                    match a {
                        Some(a) => self.queue.push(a),
                        None => self.go_home(),
                    }
                }
                if icon == Icon::Save {
                    ui.add_space(6.0);
                }
            }
            let rebuild = "Rebuild: build the part again from its feature tree";
            let can = self.doc.design.cad.is_some();
            let r = icon_button(
                ui,
                ink,
                Icon::Rebuild,
                None,
                "Rebuild",
                Vec2::splat(28.0),
                self.modeler.busy(),
                can,
            )
            .on_hover_text(rebuild)
            .on_disabled_hover_text(format!("{rebuild} (a part made with New part)"));
            if r.clicked() {
                self.modeler.force();
            }
            ui.add_space(12.0);
            if !compact && self.space == Space::Part {
                let name = &self.doc.design.name;
                let star = if self.doc.dirty() { " *" } else { "" };
                ui.label(RichText::new(format!("{name}{star}")).color(ink.dim));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (text, c) = self.status();
                if !compact {
                    ui.label(RichText::new(&text).color(c));
                }
                let lamp = ui
                    .allocate_exact_size(Vec2::splat(12.0), Sense::hover())
                    .1
                    .on_hover_text(text);
                ui.painter().circle_filled(lamp.rect.center(), 5.0, c);
                // Panels that became drawers on this narrow window slide in from these.
                for pane in Pane::BOTH {
                    if self.space == Space::Part && self.arrangement.fit(pane) == Some(Fit::Drawer)
                    {
                        let open = self.drawer == Some(pane);
                        if ui.selectable_label(open, pane.title()).clicked() {
                            self.toggle_pane(pane);
                        }
                    }
                }
            });
        });
    }

    /// File, Edit, View, Insert, Tools and Help.
    fn menus(&mut self, ui: &mut Ui) {
        ui.menu_button("File", |ui| self.file_menu(ui));
        ui.menu_button("Edit", |ui| self.menu_list(ui, "Edit"));
        ui.menu_button("View", |ui| self.view_menu(ui));
        ui.menu_button("Insert", |ui| self.insert_menu(ui));
        ui.menu_button("Tools", |ui| self.tools_menu(ui));
        ui.menu_button("Help", |ui| {
            self.menu_list(ui, "Help");
            ui.hyperlink_to("Guide and source", "https://github.com/spocku/toposimlite");
            ui.separator();
            self.dim_text(ui, format!("TopoSimLite {}", env!("CARGO_PKG_VERSION")));
        });
    }

    pub fn go_home(&mut self) {
        self.space = Space::Home;
        self.recent = crate::recent::checked();
        self.drawer = None;
    }

    /// Every action of one list of [`MENUS`].
    fn menu_list(&mut self, ui: &mut Ui, name: &str) {
        for &a in menu(name) {
            self.menu_action(ui, a);
        }
    }

    pub(crate) fn menu_action(&mut self, ui: &mut Ui, a: Action) {
        let i = actions::get(a);
        let label = match a {
            Action::Pause if self.paused => "Resume",
            _ => i.label,
        };
        let shortcut = ui.ctx().format_shortcut(&i.shortcut);
        let b = egui::Button::selectable(self.is_on(a), label).shortcut_text(shortcut);
        let r = ui
            .add_enabled(self.enabled(a), b)
            .on_hover_text(i.hint)
            .on_disabled_hover_text(self.waiting_hint(a).unwrap_or(i.hint));
        if r.clicked() {
            self.queue.push(a);
            ui.close();
        }
    }

    fn file_menu(&mut self, ui: &mut Ui) {
        if ui.button("Home").clicked() {
            self.go_home();
            ui.close();
        }
        self.menu_list(ui, "File");
        ui.menu_button("Recent", |ui| {
            let list = self.recent.clone();
            if list.is_empty() {
                self.dim_text(ui, "Nothing opened or saved yet");
            }
            for (e, ok) in list.iter().take(10) {
                let ok = *ok;
                if ui
                    .add_enabled(ok, egui::Button::new(&e.name))
                    .on_hover_text(&e.path)
                    .clicked()
                {
                    self.open_path(std::path::Path::new(&e.path));
                    ui.close();
                }
            }
        });
        ui.menu_button("Examples", |ui| self.examples_menu(ui));
        ui.separator();
        self.menu_list(ui, "Import");
        ui.menu_button("Export", |ui| self.menu_list(ui, "Export"));
        ui.menu_button("Report", |ui| self.menu_list(ui, "Report"));
    }

    pub fn examples_menu(&mut self, ui: &mut Ui) {
        for name in crate::home::example_names() {
            if ui.button(name).clicked() {
                if let Some(d) = crate::home::example(name) {
                    self.load(d);
                }
                ui.close();
            }
        }
    }

    fn view_menu(&mut self, ui: &mut Ui) {
        self.menu_list(ui, "Go to");
        ui.separator();
        self.menu_list(ui, "Panels");
        ui.separator();
        ui.menu_button("Standard views", |ui| self.views_menu(ui));
        ui.menu_button("Display style", |ui| self.style_menu(ui));
        self.menu_list(ui, "Show");
        ui.separator();
        ui.menu_button("Theme", |ui| {
            self.menu_list(ui, "Theme");
            ui.separator();
            let names: Vec<String> = self.themes.iter().map(|t| t.name.clone()).collect();
            for (i, n) in names.iter().enumerate() {
                if ui.selectable_label(i == self.theme_index, n).clicked() {
                    self.set_theme(ui.ctx(), i);
                    ui.close();
                }
            }
        });
        ui.menu_button("Results colours", |ui| self.ramp_menu(ui));
        self.menu_list(ui, "Screen");
        ui.menu_button("Interface size", |ui| {
            for (z, name) in [
                (0.0, "Fit the window"),
                (0.8, "80 %"),
                (0.9, "90 %"),
                (1.0, "100 %"),
                (1.1, "110 %"),
                (1.25, "125 %"),
                (1.5, "150 %"),
            ] {
                let on = (self.layout.zoom - z).abs() < 0.01;
                if ui.selectable_label(on, name).clicked() {
                    self.layout.zoom = z;
                    self.save_settings();
                }
            }
            self.dim_text(ui, "Ctrl + and Ctrl - also work");
        });
        if ui
            .button("Reset panels")
            .on_hover_text("Feature tree on the left, results on the right, default widths")
            .clicked()
        {
            let zoom = self.layout.zoom;
            self.layout = Layout {
                zoom,
                ..Layout::default()
            };
            self.save_settings();
        }
    }

    pub fn ramp_menu(&mut self, ui: &mut Ui) {
        let (mut ramp, mut banded) = (self.theme().results_ramp, self.theme().banded);
        ui.radio_value(&mut ramp, ResultsRamp::Rainbow, "Blue to red")
            .on_hover_text("Blue, cyan, green, yellow, red: the usual results colours");
        ui.radio_value(&mut ramp, ResultsRamp::Theme, "Theme colours")
            .on_hover_text("The theme's own four colours");
        ui.checkbox(&mut banded, "Banded (12 colours)")
            .on_hover_text("Steps of colour instead of a smooth scale; levels are easier to read");
        if (ramp, banded) != (self.theme().results_ramp, self.theme().banded) {
            self.ramp_choice = Some((ramp, banded));
            self.apply_ramp_choice();
            self.save_settings();
        }
    }

    fn insert_menu(&mut self, ui: &mut Ui) {
        let mut features = true;
        for b in insert_menu_buttons() {
            if features && !matches!(b.cmd, Feature(_)) {
                features = false;
                ui.separator();
            }
            let enabled = self.cmd_enabled(b.cmd);
            let r = ui
                .add_enabled(enabled, egui::Button::new(b.label))
                .on_hover_text(b.tip)
                .on_disabled_hover_text(b.tip);
            if r.clicked() {
                self.run_cmd(b.cmd);
                ui.close();
            }
        }
    }

    fn tools_menu(&mut self, ui: &mut Ui) {
        self.menu_list(ui, "Tools");
        ui.separator();
        ui.menu_button("Units", |ui| {
            for u in Units::ALL {
                if ui
                    .selectable_label(self.doc.design.units == u, u.name())
                    .clicked()
                {
                    self.doc.design.units = u;
                    ui.close();
                }
            }
        });
    }

    // ---------------------------------------------------------------- command bar

    /// Height of the command bar's tab row and button row together.
    pub fn command_bar_height(&self) -> f32 {
        let t = self.theme();
        let small = (t.text_size * 0.86).max(11.0);
        (t.text_size + 14.0) + (24.0 + small + 26.0)
    }

    pub fn command_bar(&mut self, ui: &mut Ui) {
        let ink = self.ink();
        let t = self.theme();
        let tab_h = t.text_size + 14.0;
        // Tabs.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for r in Ribbon::ALL {
                let font = FontId::proportional(self.theme().text_size);
                let g = ui
                    .painter()
                    .layout_no_wrap(r.label().into(), font, ink.text);
                let pad = if self.arrangement.compact_top {
                    12.0
                } else {
                    22.0
                };
                let size = Vec2::new(g.size().x + pad, tab_h);
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Tab, true, self.ribbon == r, r.label())
                });
                let on = self.ribbon == r;
                if resp.hovered() && !on {
                    ui.painter().rect_filled(
                        rect.shrink2(Vec2::new(0.0, 3.0)),
                        CornerRadius::same(ink.radius),
                        ink.hover,
                    );
                }
                let c = if on { ink.accent } else { ink.text };
                ui.painter().galley(rect.center() - g.size() / 2.0, g, c);
                if on {
                    let bar = Rect::from_min_max(
                        egui::pos2(rect.left() + 6.0, rect.bottom() - 3.0),
                        egui::pos2(rect.right() - 6.0, rect.bottom()),
                    );
                    ui.painter()
                        .rect_filled(bar, CornerRadius::same(1), ink.accent);
                }
                if resp.clicked() {
                    self.set_ribbon(r);
                }
            }
        });
        let line_y = ui.cursor().top();
        ui.painter().hline(
            ui.max_rect().x_range(),
            line_y,
            egui::Stroke::new(1.0, ink.edge),
        );
        ui.add_space(4.0);
        // Buttons, with their labels, or icons only when the window is too narrow.
        let groups = ribbon_buttons(self.ribbon);
        let font = FontId::proportional(ink.small);
        let width = |ui: &Ui, text: &str| {
            let g = ui
                .painter()
                .layout_no_wrap(text.to_owned(), font.clone(), ink.text);
            (g.size().x + 14.0).max(54.0)
        };
        let gap = 13.0;
        let full: f32 = groups
            .iter()
            .map(|g| g.iter().map(|b| width(ui, b.label) + 2.0).sum::<f32>() + gap)
            .sum();
        let labelled = full <= ui.available_width();
        let h = 24.0 + ink.small + 16.0;
        // On a very narrow window the row scrolls sideways rather than run off the edge.
        egui::ScrollArea::horizontal()
            .id_salt("command bar")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (gi, group) in groups.iter().enumerate() {
                        if gi > 0 {
                            ui.add_space(5.0);
                            let x = ui.cursor().left();
                            let y = ui.cursor().top();
                            ui.painter().vline(
                                x,
                                (y + 6.0)..=(y + h - 6.0),
                                egui::Stroke::new(1.0, ink.edge),
                            );
                            ui.add_space(6.0);
                        }
                        for b in group.iter() {
                            let enabled = self.cmd_enabled(b.cmd);
                            let on = self.cmd_on(b.cmd);
                            let label = match b.cmd {
                                Act(Action::Pause) if self.paused => "Resume",
                                _ => b.label,
                            };
                            let (size, text) = if labelled {
                                (Vec2::new(width(ui, label), h), Some(label))
                            } else {
                                (Vec2::new(36.0, 36.0), None)
                            };
                            let tip = if labelled {
                                self.tip(ui, b)
                            } else {
                                format!("{label}\n{}", self.tip(ui, b))
                            };
                            let r = icon_button(ui, ink, b.icon, text, label, size, on, enabled)
                                .on_hover_text(&tip)
                                .on_disabled_hover_text(&tip);
                            if r.clicked() {
                                self.run_cmd(b.cmd);
                            }
                        }
                    }
                })
            });
    }

    // ---------------------------------------------------------------- tree

    /// One row of the tree: an icon and a name, full width.
    pub(crate) fn tree_row(
        &self,
        ui: &mut Ui,
        depth: usize,
        icon: Icon,
        text: &str,
        on: bool,
        ink_text: Color32,
    ) -> egui::Response {
        let ink = self.ink();
        let h = self.theme().text_size + 10.0;
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, on, text));
        let p = ui.painter();
        if on {
            p.rect_filled(
                rect,
                CornerRadius::same(ink.radius),
                ink.accent.gamma_multiply(0.14),
            );
        } else if resp.hovered() || resp.has_focus() {
            p.rect_filled(rect, CornerRadius::same(ink.radius), ink.hover);
        }
        let x = rect.left() + 4.0 + depth as f32 * 16.0;
        let icon_rect =
            Rect::from_min_size(egui::pos2(x, rect.center().y - 9.0), Vec2::splat(18.0));
        icons::paint(p, icon_rect, icon, if on { ink.accent } else { ink.dim });
        let room = rect.right() - icon_rect.right() - 30.0;
        let font = FontId::proportional(self.theme().text_size);
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink_text);
        job.wrap.max_width = room.max(20.0);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let g = ui.painter().layout_job(job);
        p.galley(
            egui::pos2(icon_rect.right() + 7.0, rect.center().y - g.size().y / 2.0),
            g,
            ink_text,
        );
        resp
    }

    /// A tree row that opens and closes the part under it.
    fn tree_node(&mut self, ui: &mut Ui, key: &'static str, icon: Icon, text: &str) -> bool {
        let open = self.tree_open.contains(key);
        let ink = self.ink();
        let r = self.tree_row(ui, 0, icon, text, false, ink.text);
        // A small triangle on the right says it opens.
        let c = r.rect.right_center() - Vec2::new(10.0, 0.0);
        let tri = if open {
            vec![
                c + Vec2::new(-4.0, -2.0),
                c + Vec2::new(4.0, -2.0),
                c + Vec2::new(0.0, 3.0),
            ]
        } else {
            vec![
                c + Vec2::new(-2.0, -4.0),
                c + Vec2::new(-2.0, 4.0),
                c + Vec2::new(3.0, 0.0),
            ]
        };
        ui.painter().add(egui::Shape::convex_polygon(
            tri,
            ink.dim,
            egui::Stroke::NONE,
        ));
        let r = r.on_hover_text(if open {
            "Click to close"
        } else {
            "Click to open"
        });
        if r.clicked() {
            if open {
                self.tree_open.remove(key);
            } else {
                self.tree_open.insert(key);
            }
        }
        self.tree_open.contains(key)
    }

    fn section(&self, ui: &mut Ui, text: &str) {
        ui.add_space(8.0);
        let t = self.theme();
        let text = if t.uppercase_titles {
            text.to_uppercase()
        } else {
            text.to_owned()
        };
        ui.label(
            RichText::new(text)
                .color(color(&t.text_dim))
                .size(t.text_size * 0.86)
                .strong(),
        );
    }

    /// The left panel: the tree, the Properties of what is being edited, or the tests.
    pub fn left(&mut self, ui: &mut Ui) {
        if self.tab == Tab::Tests {
            self.tests_left(ui);
            return;
        }
        match self.panel {
            Panel::Tree => self.tree(ui),
            Panel::Properties(e) => self.properties_panel(ui, e),
        }
    }

    fn tree(&mut self, ui: &mut Ui) {
        let ink = self.ink();
        if self.restore.is_some() && ui.button("Restore last session").clicked() {
            if let Some(d) = self.restore.take() {
                self.load(d);
            }
        }
        let name = self.doc.design.name.clone();
        self.tree_row(ui, 0, Icon::Part, &name, false, ink.text)
            .on_hover_text("The part");
        let material = self.doc.design.material.name.clone();
        if self.tree_node(ui, "material", Icon::Material, &material) {
            ui.indent("material", |ui| self.material_form(ui));
        }
        // Planes, origin and the features of the 3D model.
        self.model_rows(ui);
        let d = &self.doc.design;
        let u = d.units;
        let size: Vec<String> = d
            .size
            .iter()
            .take(if d.two_d { 2 } else { 3 })
            .map(|v| u.text(topo_core::Quantity::Length, *v))
            .collect();
        let text = format!("Design space  {}", size.join(" x "));
        if self.tree_node(ui, "space", Icon::DesignSpace, &text) {
            ui.indent("space", |ui| self.design_space_form(ui));
            self.shape_rows(ui);
        }

        self.section(ui, "Study");
        let supports: Vec<String> = self
            .doc
            .design
            .supports
            .iter()
            .map(|s| s.name.clone())
            .collect();
        let n = supports.len();
        if self.tree_node(ui, "fixtures", Icon::Fixture, &format!("Fixtures ({n})")) {
            for (i, name) in supports.iter().enumerate() {
                let on = self.panel == Panel::Properties(Editing::Fixture(i));
                if self
                    .tree_row(ui, 1, Icon::Fixture, name, on, color(&self.theme().info))
                    .clicked()
                {
                    self.open_properties(Editing::Fixture(i));
                }
            }
        }
        let loads: Vec<(String, Icon)> = self
            .doc
            .design
            .loads
            .iter()
            .map(|l| {
                let icon = match l.kind {
                    LoadKind::Force(_) => Icon::Force,
                    LoadKind::Pressure(_) => Icon::Pressure,
                    LoadKind::Torque(_) => Icon::Torque,
                    LoadKind::Gravity(_) => Icon::Gravity,
                    LoadKind::Spin { .. } => Icon::Spin,
                    LoadKind::Mass { .. } => Icon::PointMass,
                };
                (l.name.clone(), icon)
            })
            .collect();
        let n = loads.len();
        if self.tree_node(ui, "loads", Icon::Force, &format!("Loads ({n})")) {
            let warn = color(&self.theme().warning);
            for (i, (name, icon)) in loads.iter().enumerate() {
                if self.tree_row(ui, 1, *icon, name, false, warn).clicked() {
                    let e = self.load_editing(i);
                    self.open_properties(e);
                }
            }
        }
        let n = self.doc.design.cases.len();
        if self.tree_node(ui, "cases", Icon::LoadCase, &format!("Load cases ({n})")) {
            ui.indent("cases", |ui| self.cases_form(ui));
        }
        if self.tree_node(ui, "optimize", Icon::Optimize, "Optimization settings") {
            ui.indent("optimize", |ui| self.optimize_form(ui));
        }
        if self.tree_node(ui, "results", Icon::Results, "Results") {
            let has = self
                .run
                .as_ref()
                .is_some_and(|r| r.handle.latest().is_some());
            if !has {
                ui.indent("no results", |ui| {
                    self.dim_text(ui, "Analyze or Optimize to see results here.");
                });
            }
            let safe = self.doc.design.material.yield_strength.is_some();
            for m in Mode::ALL {
                if m == Mode::Solid || !has || (m == Mode::Safety && !safe) {
                    continue;
                }
                let on = self.options.mode == m;
                if self
                    .tree_row(ui, 1, Icon::Results, m.label(), on, ink.text)
                    .clicked()
                {
                    self.options.mode = m;
                    self.show_tab(Tab::Model);
                }
            }
        }
    }

    /// Shapes and imported parts of the design space, under its tree row.
    fn shape_rows(&mut self, ui: &mut Ui) {
        let d = &self.doc.design;
        let mut rows: Vec<(Pick, String, Color32)> = vec![];
        for (i, s) in d.shapes.iter().enumerate() {
            let what = match s.geometry {
                Geometry::Rect { .. } => "Rectangle",
                Geometry::Circle { .. } => "Circle",
                Geometry::Polygon { .. } => "Polygon",
                Geometry::Stroke { .. } => "Brush",
            };
            rows.push((
                Pick::Shape(i),
                format!("{what} {}", i + 1),
                role_color(self.theme(), s.role),
            ));
        }
        for (i, s) in d.solids.iter().enumerate() {
            rows.push((
                Pick::Solid(i),
                format!("Part {}", s.part.name),
                role_color(self.theme(), s.role),
            ));
        }
        for (pick, name, c) in rows {
            let icon = if matches!(pick, Pick::Solid(_)) {
                Icon::ImportPart
            } else {
                Icon::RoleSolid
            };
            let on = self.sketch.selected == Some(pick);
            if self.tree_row(ui, 1, icon, &name, on, c).clicked() {
                self.sketch.selected = Some(pick);
                self.show_tab(Tab::Sketch);
            }
        }
    }

    // ---------------------------------------------------------------- properties

    fn editing_title(&self, e: Editing) -> String {
        let d = &self.doc.design;
        let feature = |i: usize| {
            d.cad
                .as_ref()
                .and_then(|m| m.features.get(i))
                .map(|n| n.name.clone())
        };
        let s = match e {
            Editing::Fixture(i) => d.supports.get(i).map(|s| format!("Fixture: {}", s.name)),
            Editing::Load(i) | Editing::Gravity(i) | Editing::Mass(i) => {
                d.loads.get(i).map(|l| format!("Load: {}", l.name))
            }
            Editing::Feature(i) | Editing::Sketch(i) => feature(i),
            Editing::NewFeature(FeatureKind::Sketch) => Some("New sketch".into()),
            Editing::NewFeature(k) => Some(crate::modeling::kind_name(k).into()),
        };
        s.unwrap_or_else(|| "Properties".into())
    }

    fn properties_panel(&mut self, ui: &mut Ui, e: Editing) {
        let ink = self.ink();
        self.section(ui, "Properties");
        let mut result = FormResult::Open;
        ui.horizontal(|ui| {
            let icon = match e {
                Editing::Fixture(_) => Icon::Fixture,
                Editing::Gravity(_) => Icon::Gravity,
                Editing::Mass(_) => Icon::PointMass,
                Editing::Load(_) => Icon::Force,
                Editing::Sketch(_) | Editing::NewFeature(_) => Icon::Sketch,
                Editing::Feature(i) => self
                    .doc
                    .design
                    .cad
                    .as_ref()
                    .and_then(|m| m.features.get(i))
                    .map_or(Icon::Extrude, |n| {
                        crate::modeling::icon_of(crate::modeling::kind_of(&n.feature))
                    }),
            };
            let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
            icons::paint(ui.painter(), r, icon, ink.accent);
            ui.label(
                RichText::new(self.editing_title(e))
                    .strong()
                    .color(ink.text),
            );
        });
        ui.horizontal(|ui| {
            let ok = icon_button(
                ui,
                ink,
                Icon::Ok,
                None,
                "OK",
                Vec2::new(40.0, 30.0),
                true,
                true,
            )
            .on_hover_text("OK: keep the changes (Enter)");
            let cancel = icon_button(
                ui,
                ink,
                Icon::Cancel,
                None,
                "Cancel",
                Vec2::new(40.0, 30.0),
                false,
                true,
            )
            .on_hover_text("Cancel: undo the changes made here (Esc)");
            if ok.clicked() {
                result = FormResult::Ok;
            }
            if cancel.clicked() {
                result = FormResult::Cancel;
            }
        });
        ui.separator();
        let form = self.properties_form(ui, e);
        if form != FormResult::Open {
            result = form;
        }
        // In the design space and the sketch editor, Enter and Esc finish or drop what is
        // being drawn; the sketch's own ✓ and Enter leave it.
        let drawing = self.tab == Tab::Sketch || matches!(e, Editing::Sketch(_));
        if result == FormResult::Open && !drawing && !ui.ctx().egui_wants_keyboard_input() {
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                result = FormResult::Ok;
            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                result = FormResult::Cancel;
            }
        }
        if result != FormResult::Open {
            self.close_properties(result);
        }
    }

    /// The form for what is being edited. Fixtures and loads use the study's own forms.
    pub fn properties_form(&mut self, ui: &mut Ui, e: Editing) -> FormResult {
        let d = &self.doc.design;
        match e {
            Editing::Fixture(i) if i < d.supports.len() => {
                self.fixture_form(ui, i);
                ui.add_space(8.0);
                if ui.button("Delete this fixture").clicked() {
                    self.doc.design.supports.remove(i);
                    return FormResult::Ok;
                }
            }
            Editing::Load(i) | Editing::Gravity(i) | Editing::Mass(i) if i < d.loads.len() => {
                self.load_form(ui, i, e);
                ui.add_space(8.0);
                if ui.button("Delete this load").clicked() {
                    self.doc.design.loads.remove(i);
                    return FormResult::Ok;
                }
            }
            Editing::Feature(i) => return self.feature_form(ui, i),
            Editing::Sketch(i) => return self.sketch_form(ui, i),
            Editing::NewFeature(FeatureKind::Sketch) => return self.new_sketch_form(ui),
            // Nothing left to edit: the item is gone, or the feature cannot be made here.
            _ => return FormResult::Cancel,
        }
        FormResult::Open
    }

    fn panel_editing(&self) -> Editing {
        match self.panel {
            Panel::Properties(e) => e,
            Panel::Tree => Editing::NewFeature(FeatureKind::Sketch),
        }
    }

    // ---------------------------------------------------------------- status bar

    pub fn status_bar(&mut self, ui: &mut Ui) {
        let ink = self.ink();
        ui.horizontal_centered(|ui| {
            let t = self.theme();
            let (level, text) = match self.log.last() {
                Some(l) => l.clone(),
                None => (Level::Info, "Ready".into()),
            };
            let c = match level {
                Level::Info => color(&t.text_dim),
                Level::Good => color(&t.success),
                Level::Warn => color(&t.warning),
                Level::Bad => color(&t.danger),
            };
            ui.menu_button("Log", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for (_, l) in self.log.iter().rev().take(60) {
                            ui.label(l);
                        }
                    });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.dim_text(ui, format!("v{}", env!("CARGO_PKG_VERSION")));
                if !self.arrangement.compact_top {
                    let (m, w) = self.frame_times();
                    self.dim_text(ui, format!("frame {m:.1} / {w:.0} ms"));
                }
                if !self.arrangement.tiny_top {
                    // Walks write pictures for the documents: no product names in them.
                    let name = match self.solver_name.split_once(" (") {
                        Some((_, kind)) if self.scripted => format!("Graphics card ({kind}"),
                        _ => self.solver_name.clone(),
                    };
                    self.dim_text(ui, name);
                }
                ui.separator();
                egui::ComboBox::from_id_salt("units")
                    .selected_text(self.doc.design.units.name())
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for u in Units::ALL {
                            ui.selectable_value(&mut self.doc.design.units, u, u.name());
                        }
                    })
                    .response
                    .on_hover_text("Units shown and typed");
                if self.space == Space::Part && !self.arrangement.compact_top {
                    ui.separator();
                    let what = match (self.tab, self.panel) {
                        (Tab::Sketch, _) => "Design space".to_string(),
                        (_, Panel::Properties(Editing::Sketch(_))) => {
                            let name = self.modeler.editor.as_ref().map(|ed| {
                                let light = {
                                    let bg = color(&self.theme().card[1]);
                                    (bg.r() as u32 + bg.g() as u32 + bg.b() as u32) > 384
                                };
                                crate::sketcher::status_text(&ed.status, light, self.theme())
                            });
                            if let Some((text, c)) = name {
                                ui.label(RichText::new(text).color(c));
                                ui.separator();
                            }
                            format!("Editing {}", self.editing_title(self.panel_editing()))
                        }
                        (_, Panel::Properties(e)) => format!("Editing {}", self.editing_title(e)),
                        _ => self.ribbon.label().to_string(),
                    };
                    ui.label(RichText::new(what).color(ink.dim));
                }
                // The message takes the room that is left, cut short when long.
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(text.clone()).color(c)).truncate())
                        .on_hover_text(text);
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ribbon_button_has_an_icon_label_and_tooltip() {
        let mut count = 0;
        for r in Ribbon::ALL {
            let groups = ribbon_buttons(r);
            assert!(!groups.is_empty(), "{r:?} has buttons");
            for g in groups {
                assert!(!g.is_empty(), "{r:?} has an empty group");
                for b in g.iter() {
                    count += 1;
                    assert!(!b.label.trim().is_empty(), "{r:?}: a button has no label");
                    assert!(b.label.len() <= 12, "{r:?}: {} is too long to fit", b.label);
                    assert!(
                        b.tip.len() > b.label.len(),
                        "{r:?}: {} needs a real tooltip",
                        b.label
                    );
                    assert!(
                        !b.tip.contains("Coming"),
                        "{r:?}: {} tip is a placeholder",
                        b.label
                    );
                    // Painting the icon must not panic.
                    let ctx = egui::Context::default();
                    let p = egui::Painter::new(
                        ctx,
                        egui::LayerId::background(),
                        Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(64.0)),
                    );
                    icons::paint(
                        &p,
                        Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(24.0)),
                        b.icon,
                        Color32::BLACK,
                    );
                }
            }
        }
        assert!(count >= 50, "{count} buttons");
        // Within a tab, no two buttons look alike.
        for r in Ribbon::ALL {
            let all: Vec<&Button> = ribbon_buttons(r).iter().flat_map(|g| g.iter()).collect();
            for (i, a) in all.iter().enumerate() {
                for b in &all[i + 1..] {
                    assert!(a.label != b.label, "{r:?}: {} twice", a.label);
                }
            }
        }
    }

    #[test]
    fn version_one_views_map_to_the_new_tabs() {
        assert_eq!(Ribbon::ALL.len(), 7);
        let names: Vec<&str> = Ribbon::ALL.iter().map(|r| r.label()).collect();
        assert_eq!(
            names,
            [
                "Features",
                "Sketch",
                "Simulation",
                "Optimize",
                "Tests",
                "Drawing",
                "Report"
            ]
        );
        // Nothing a version 1 user could do is lost: every command of the old bars is on a tab.
        let on_tabs: Vec<Action> = Ribbon::ALL
            .iter()
            .flat_map(|r| ribbon_buttons(*r).iter().flat_map(|g| g.iter()))
            .filter_map(|b| match b.cmd {
                Act(a) => Some(a),
                _ => None,
            })
            .collect();
        for a in [
            Action::Analyze,
            Action::Optimize,
            Action::Verify,
            Action::Pause,
            Action::Stop,
            Action::RunTest,
            Action::ExportStl,
            Action::ExportObj,
            Action::ExportDxf,
            Action::ExportDrawing,
            Action::ExportCsv,
            Action::ExportReport,
            Action::ExportPdf,
            Action::ImportPart,
            Action::Bend,
            Action::Section,
            Action::Grid,
        ] {
            assert!(on_tabs.contains(&a), "{a:?} is on no tab");
        }
    }
    #[test]
    fn every_menu_command_has_a_shortcut_or_is_reachable_by_keyboard() {
        let in_menus: Vec<Action> = MENUS
            .iter()
            .flat_map(|(_, list)| list.iter().copied())
            .collect();
        let ctx = egui::Context::default();
        for i in crate::actions::ACTIONS {
            assert!(in_menus.contains(&i.action), "{} is in no menu", i.label);
            assert!(
                !ctx.format_shortcut(&i.shortcut).is_empty(),
                "{} has no shortcut",
                i.label
            );
        }
        // Every command bar button is an action of the menus, a feature or study item of the
        // Insert menu, or a tool of the open sketch, which the keyboard reaches on the bar.
        for r in Ribbon::ALL {
            for b in ribbon_buttons(r).iter().flat_map(|g| g.iter()) {
                match b.cmd {
                    Act(a) => assert!(in_menus.contains(&a), "{} is in no menu", b.label),
                    Feature(_) | Insert(_) => assert!(
                        insert_menu_buttons().any(|m| m.cmd == b.cmd),
                        "{} is not in the Insert menu",
                        b.label
                    ),
                    _ => {}
                }
            }
        }
        // The report commands are the project report of the ticked studies, with their
        // shortcuts, and deleting a study is a menu command too.
        assert_eq!(
            menu("Report"),
            [Action::ExportPdf, Action::ExportReport, Action::DeleteStudy]
        );
        for a in [Action::ExportPdf, Action::ExportReport] {
            assert!(crate::actions::get(a).hint.contains("ticked studies"));
        }
        // The standard views and display styles show the shortcuts of their actions.
        for &a in menu("Standard views") {
            assert!(
                crate::viewtools::VIEWS
                    .iter()
                    .any(|v| crate::viewtools::view_action(v.0) == Some(a)),
                "{a:?} is not a standard view"
            );
        }
        // The bar's painted buttons take keyboard focus with Tab, say their name, and
        // Enter presses them.
        let mut clicked = vec![];
        let mut focus_names = vec![];
        let ink = Ink::of(&crate::theme::load().0[0]);
        let names = ["Analyze", "Verify", "Stop"];
        let frame = |events: Vec<egui::Event>, clicked: &mut Vec<&str>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                ui.horizontal(|ui| {
                    for n in names {
                        // Icons only, as on a narrow window: the name is still given.
                        let r = icon_button(
                            ui,
                            ink,
                            Icon::Analyze,
                            None,
                            n,
                            Vec2::splat(36.0),
                            false,
                            true,
                        );
                        if r.clicked() {
                            clicked.push(n);
                        }
                    }
                });
            })
        };
        let key = |k: egui::Key| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(vec![], &mut clicked);
        for _ in 0..2 {
            let out = frame(vec![key(egui::Key::Tab)], &mut clicked);
            for e in &out.platform_output.events {
                if let egui::output::OutputEvent::FocusGained(info) = e {
                    focus_names.push(info.label.clone().unwrap_or_default());
                }
            }
        }
        assert_eq!(focus_names, ["Analyze", "Verify"]);
        frame(vec![key(egui::Key::Enter)], &mut clicked);
        assert_eq!(clicked, ["Verify"]);
    }
}
