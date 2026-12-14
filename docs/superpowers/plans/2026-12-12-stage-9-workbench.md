# Stage 9: 3D Workbench Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn TopoSimLite 1.2 into a 3D parametric workbench (version 2.0): sketches with constraints, features, loads anywhere in 3D, fringe plots, animated tests, live graphs, a library and per-project PDF reports.

**Architecture:** Data types live in `topo-core` (`cad.rs`, study history). A new crate `topo-cad` solves sketches, evaluates the feature tree as a signed distance field and meshes it by dual contouring into `Vec<Tri>`; the app puts that mesh into the design as a `Solid { from_model: true }`, so the existing voxel, face-picking, solver and test paths are reused unchanged. Tests gain frames and a live-sample callback; the report crate renders a project report from the history; the app gets a new shell.

**Tech Stack:** Rust 2021 workspace, egui/eframe 0.38 + wgpu 30, rayon, serde, Typst 0.15 (report).

**Spec:** `docs/superpowers/specs/2026-12-12-stage-9-workbench-design.md`

## Global Constraints

- Never use a CAD vendor's product or panel names in code-facing UI text: "Feature tree", "Command bar", "Properties"; no third-party icons (icons are painted in code).
- No downloaded assets or fonts. Optional UI font: load `C:\Windows\Fonts\segoeui.ttf` at run time if present; never copy it into the repo.
- Version 1 and 2 project files must still open (`FILE_VERSION` becomes 3; new fields use `#[serde(default)]`).
- `cargo fmt --all -- --check`, `cargo clippy --release --workspace --all-targets -- -D warnings`, and `cargo test --release -p topo-core -p topo-cad -p topo-tests -p topo-report -p toposimlite` pass after every task.
- Units SI inside (m, N, Pa, kg); the UI converts with the existing `Units`/`Quantity`.
- Statics-test animations are labelled "load ramp", never presented as a time history.
- The app stays offline and collects nothing.
- Implementers do not run `git commit`; the controller commits after review.

## Review Focus

1. A sketch with an open loop, overlapping loops or zero-length lines → the feature reports a clear error in the tree (red mark, message) and the rest of the part still rebuilds. (Task 2/3 test `open_profile_is_an_error_not_a_panic`.)
2. Editing an early dimension so a later feature's picked face or edge no longer exists → that feature shows an error, nothing panics, loads on a vanished face show a warning. (Task 3 test `fillet_on_missing_edge_is_an_error`.)
3. A cut that removes the whole part, or a part with zero volume → "The part is empty" message, no NaN mesh, no crash in voxelisation. (Task 3 test `cut_everything_gives_empty_not_nan`.)
4. Over-constrained or contradictory sketch dimensions → status Over with the conflicting constraints listed; geometry is not moved to garbage. (Task 2 test `contradictory_dimensions_are_over_defined`.)
5. Opening a 1.2 project file → loads, shows its 2D shapes as before, can be analysed. (Task 1 test `version_two_files_still_open`.)

---

### Task 1: Core data for models, loads and history

**Files:**
- Create: `crates/core/src/cad.rs`
- Modify: `crates/core/src/design.rs`, `crates/core/src/lib.rs`

**Interfaces:**
- Produces (all `Clone, Debug, PartialEq, Serialize, Deserialize`):
  - `pub struct Plane { pub origin: [f64;3], pub x: [f64;3], pub y: [f64;3] }` with `front()` (x=+X, y=+Y), `top()` (x=+X, y=−Z, normal +Y), `right()` (x=−Z, y=+Y, normal +X), `normal()`, `to_world([f64;2]) -> [f64;3]`, `to_local([f64;3]) -> [f64;3]` (u, v, height along normal), `offset(d) -> Plane`.
  - `pub enum Entity { Line { a: usize, b: usize, construction: bool }, Circle { c: usize, r: f64, construction: bool }, Arc { c: usize, a: usize, b: usize, construction: bool }` (counter-clockwise from a to b about c), `Spline { pts: Vec<usize>, construction: bool }`, `Point { p: usize } }`; points are indices into `Sketch::points`.
  - `pub enum Constraint { Coincident(usize, usize), OnEntity(usize, usize), Horizontal(usize), Vertical(usize), Parallel(usize, usize), Perpendicular(usize, usize), Tangent(usize, usize), Equal(usize, usize), Concentric(usize, usize), Fixed(usize), Midpoint(usize, usize), Distance { a: usize, b: usize, value: f64 }, HDistance { a, b, value }, VDistance { a, b, value }, Length { e: usize, value: f64 }, Radius { e: usize, value: f64 }, Diameter { e: usize, value: f64 }, Angle { a: usize, b: usize, degrees: f64 } }` (point indices for point constraints, entity indices otherwise).
  - `pub struct Sketch { pub plane: Plane, pub on: String, pub points: Vec<[f64;2]>, pub entities: Vec<Entity>, pub constraints: Vec<Constraint> }`
  - `pub enum EndCondition { Blind, ThroughAll, MidPlane }`, `pub enum HoleKind { Simple, Counterbore { diameter: f64, depth: f64 }, Countersink { diameter: f64, degrees: f64 } }`
  - `pub enum Feature { Sketch(Sketch), Plane(Plane), Extrude { sketch: usize, depth: f64, end: EndCondition, reverse: bool, draft_deg: f64, cut: bool }, Revolve { sketch: usize, axis: usize, degrees: f64, cut: bool }, Sweep { profile: usize, path: usize, cut: bool }, Loft { profiles: Vec<usize>, cut: bool }, Fillet { edges: Vec<[f64;3]>, radius: f64 }, Chamfer { edges: Vec<[f64;3]>, distance: f64 }, Shell { open_faces: Vec<[f64;3]>, thickness: f64 }, Hole { at: [f64;3], normal: [f64;3], diameter: f64, depth: Option<f64>, kind: HoleKind }, LinearPattern { features: Vec<usize>, dir: [f64;3], count: usize, spacing: f64 }, CircularPattern { features: Vec<usize>, point: [f64;3], axis: [f64;3], count: usize, degrees: f64 }, Mirror { features: Vec<usize>, plane: Plane } }`. `sketch`, `profile`, `path`, `features` are indices into `Model::features`; `axis` is an entity index (a construction line) in that sketch; edge and face picks are world points on the edge or face.
  - `pub struct Node { pub name: String, pub suppressed: bool, pub feature: Feature }`, `pub struct Model { pub features: Vec<Node>, pub resolution: usize }` (default resolution 160).
  - `pub struct Study { pub kind: String, pub title: String, pub when: String, pub inputs: Vec<(String, String)>, pub rows: Vec<(String, String)>, pub curves: Vec<StudyCurve>, pub warnings: Vec<String>, pub assumptions: Vec<String>, pub valid: bool, pub picture_png: Option<String> }` (base64 via the existing `mesh::Part::encode`), `pub struct StudyCurve { pub title: String, pub x_label: String, pub y_label: String, pub lines: Vec<(String, Vec<[f64;2]>)> }`.
  - `Design` gains `#[serde(default)] pub cad: Option<cad::Model>`, `#[serde(default)] pub history: Vec<cad::Study>`; `Solid` gains `#[serde(default)] pub from_model: bool`; `Support` gains `#[serde(default)] pub kind: SupportKind` (`Fixed` default, `Roller`, `Pin`); `LoadKind::Mass { kg: f64 }`. `FILE_VERSION = 3`.
  - In `Design::build`: `Mass { kg }` adds force `kg × case gravity` shared over the picked nodes like `Force`; with zero gravity in its case it adds nothing and pushes the warning "Point mass {name} has no gravity in its case.". `Roller` fixes only the component along the face's average normal (nearest axis on the voxel grid, stated in the warning list once: "Roller supports hold the nearest axis to the face normal on the grid."); `Pin` behaves as `Fixed`.

- [ ] **Step 1: Write failing tests** in `design.rs` tests: `version_two_files_still_open` (a JSON written by 1.2 — take `Design::examples()[0]`, serialize, strip the new keys, set `"version": 2`, parse → Ok and equal shapes); `plane_round_trip` (for front/top/right/offset: `to_local(to_world(p))` = `(p, 0)` within 1e-12, normals +Z, +Y, +X); `point_mass_weighs_its_mass_times_gravity` (block design, case gravity `[0,-9.81,0]`, Mass 2 kg → total force `[0,-19.62,0]` within 1e-9 on top of the gravity body load); `files_round_trip_with_model` (design with a model containing one Sketch and one Extrude round-trips).
- [ ] **Step 2:** `cargo test --release -p topo-core` → the new tests fail to compile.
- [ ] **Step 3:** Implement the types and build changes above.
- [ ] **Step 4:** `cargo test --release -p topo-core` → all pass; clippy clean.

### Task 2: Sketch solver and profiles (`topo-cad`)

**Files:**
- Create: `crates/cad/Cargo.toml` (name `topo-cad`, deps `topo-core`, `rayon`, `serde`), `crates/cad/src/lib.rs`, `crates/cad/src/sketch.rs`, `crates/cad/src/profile.rs`
- Modify: root `Cargo.toml` members; `.github/workflows/check.yml` test line adds `-p topo-cad`

**Interfaces:**
- Produces:
  - `pub enum Status { Under { free: usize }, Full, Over { conflicts: Vec<usize> } }`
  - `pub fn solve(s: &mut Sketch) -> Status` — damped Gauss-Newton (Levenberg-Marquardt) over point coordinates and circle radii; at most 100 iterations; converged when the residual norm < 1e-10 × sketch size. If it cannot converge, the sketch is left unchanged and `Over` lists the constraints whose residual stays above tolerance. `free` = unknowns − rank of the Jacobian (numerical rank, SVD-free: Gaussian elimination with pivot tolerance 1e-9).
  - `pub fn drag(s: &mut Sketch, point: usize, to: [f64;2]) -> Status` — solves with a soft pull of that point to `to`.
  - `pub struct Profile { pub loops: Vec<Vec<[f64;2]>> }` with `fn distance(&self, p: [f64;2]) -> f64` (negative inside, even-odd rule over all loops, so a circle inside a rectangle is a hole), `fn bounds()`, `fn area()`.
  - `pub fn profile(s: &Sketch) -> Result<Profile, String>` — builds closed loops from non-construction entities (endpoints joined within 1e-9 × size); arcs flattened to ≤ 0.2° chord angle error 1e-4 × radius, splines (Catmull-Rom through points) to 64 segments per span. Errors: "The sketch has an open end at (x, y)." / "The sketch has no closed shape."
  - `pub fn path(s: &Sketch) -> Result<Vec<[f64;3]>, String>` — one open or closed chain, in world coordinates, for sweeps.
  - `pub fn sketch_fillet(s: &mut Sketch, point: usize, radius: f64) -> Result<(), String>`, `pub fn offset(s: &Sketch, entities: &[usize], d: f64) -> Vec<Entity>` (returns new entities with new points appended), `pub fn trim(s: &mut Sketch, entity: usize, at: [f64;2])`, `pub fn mirror(s: &mut Sketch, entities: &[usize], about_line: usize)`, `pub fn pattern_linear(s, entities, dir: [f64;2], count, spacing)`, `pub fn pattern_circular(s, entities, centre: [f64;2], count, degrees)`.
- [ ] **Step 1: Failing tests** in `sketch.rs`/`profile.rs`: `rectangle_with_two_dimensions_and_relations_is_fully_defined` (4 lines, H/V relations, coincident corners, fixed corner, Length 0.04 and 0.02 → `Full`, corner at (0.04, 0.02) within 1e-9); `free_rectangle_reports_its_freedom` (no dimensions → `Under { free: 4 }` with one corner fixed); `contradictory_dimensions_are_over_defined` (Length 0.04 and Distance between its ends 0.05 → `Over` contains both indices, points unchanged); `tangent_arc_meets_line` (line + arc tangent → angle between line direction and radius at the joint = 90° within 1e-6); `circle_inside_rectangle_is_a_hole` (distance at the circle centre > 0, between circle and rectangle < 0, area = rect − πr² within 0.1 %); `open_profile_is_an_error_not_a_panic`; `sketch_fillet_rounds_a_corner` (area loss = r²(1 − π/4) within 0.5 %).
- [ ] **Step 2:** `cargo test --release -p topo-cad` → fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests pass; clippy clean.

### Task 3: Features, field and meshing (`topo-cad`)

**Files:**
- Create: `crates/cad/src/field.rs` (the distance tree), `crates/cad/src/features.rs` (feature → tree nodes), `crates/cad/src/mesh.rs` (dual contouring), `crates/cad/src/build.rs`

**Interfaces:**
- Consumes: Task 1 types; Task 2 `profile`, `path`, `solve`.
- Produces:
  - `pub struct Built { pub tris: Vec<Tri>, pub lo: [f64;3], pub hi: [f64;3], pub volume: f64, pub edges: Vec<[[f64;3];2]>, pub errors: Vec<(usize, String)>, pub statuses: Vec<(usize, Status)> }` (`errors`/`statuses` keyed by feature index).
  - `pub fn rebuild(model: &Model) -> Built` — solves each sketch, evaluates features in order, skipping suppressed ones and ones with errors (later features still build), meshes. Empty part → `tris` empty, `volume` 0, error on the last feature "The part is empty."
  - `pub fn rebuild_upto(model: &Model, last: usize) -> Built` (roll back to a feature, for editing).
  - `pub fn edge_near(built: &Built, p: [f64;3], within: f64) -> Option<[[f64;3];2]>`.
- Approach (the parts the signatures don't decide):
  - The field is a tree: leaves are profile extrusions/revolutions/sweeps/lofts/hole solids; inner nodes are `Union`, `Subtract`, `Intersect` with an optional `Blend::{Sharp, Round(r), Chamfer(c)}`; `Transform` nodes for patterns and mirror (a pattern unions the listed features' leaves at each copy; cuts in the list subtract at each copy). Extrude leaf: `max(profile.distance(u,v), |w − mid| − h/2)` as a two-operand node so its cap edges can be blended; draft scales the profile distance by height. Revolve: `profile.distance(radius, axial)` in the axis frame, limited by the angle with two half-planes. Sweep: nearest point on the path polyline with rotation-minimising frames, profile distance in the frame, capped at the ends. Loft: profiles on parallel planes only (else error "Loft profiles must be on parallel planes."), linear interpolation of the profile distances between neighbouring planes. Hole: revolve of the hole's half-section (simple, counterbore, countersink), through-all = 2 × model size.
  - Round blend (Inigo Quilez forms): intersection `max(a,b)` → `min(-r, max(a,b)) + |max(r+a, r+b, 0)|`; union → `max(r, min(a,b)) − |max(r−a, r−b, 0)|`; chamfer intersection `max(max(a,b), (a+b+c)·√½)`, union `min(min(a,b), (a+b−c)·√½)`.
  - Fillet/Chamfer: for each picked edge point, walk the tree at that point and take the deciding two-operand node whose operands are both within 1.5 cells of zero; set that node's blend. If the picked point is on a vertical edge that comes from a corner of a profile (no such node), round that profile vertex instead with Task 2's `sketch_fillet` geometry on the flattened loop. No node and no vertex within 2 cells → error "Edge not found; it may have moved. Pick it again."
  - Shell: field `max(d, −(d' + t))` where `d'` is the field with each open face's deciding leaf operand pushed out by `2t`.
  - Meshing: bounds from leaf bounds expanded by 2 cells; cell size = longest side / `resolution`; coarse pass at 8× cells skips blocks with `|d| > block diagonal`; dual contouring (one vertex per sign-changing cell, QEF from Hermite data with central-difference gradients, solution clamped to the cell, mass-point bias 0.05); quads split into triangles along the shorter diagonal; outward orientation. Parallel over blocks with rayon.
- [ ] **Step 1: Failing tests** in `build.rs`: `extruded_box_volume` (40×20 mm rectangle extruded 10 mm → volume 8e-6 m³ within 1 %, `mesh::check(&tris).closed()`); `revolved_cylinder_volume` (rectangle r=10 mm h=30 mm revolved 360° → πr²h within 1.5 %); `cut_through_hole_removes_volume` (box minus Ø10 through hole within 1.5 %); `hole_counterbore_volume`; `linear_pattern_of_three_holes`; `mirror_doubles_a_boss`; `fillet_rounds_cap_edges` (volume falls by the expected amount within 15 %, `edges` count near the cap drops); `fillet_on_missing_edge_is_an_error` (pick point 1 m away → error on that feature, `tris` non-empty); `shell_box_open_top` (volume ≈ outer − inner within 3 %); `sweep_along_l_path`; `loft_square_to_circle` (volume between the two prisms); `cut_everything_gives_empty_not_nan`; `suppressed_feature_is_skipped`; `rebuild_160_box_under_one_second` (release build, `Instant`, prints time; asserts < 3 s to stay robust on CI).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass, clippy clean.

### Task 4: Test frames and live samples (`topo-tests`)

**Files:**
- Modify: `crates/tests/src/lib.rs`, `crates/tests/src/statics.rs`, `crates/tests/src/pull.rs`, `crates/tests/src/impact.rs`, `crates/tests/src/fatigue.rs`, `crates/tests/src/fracture.rs`, `crates/tests/src/rig.rs`; `crates/app/src/testing.rs` only to pass the new `Ctl` field.

**Interfaces:**
- Produces:
  - `pub enum Timeline { Ramp, Time }`; `pub struct Body { pub name: String, pub tris: Arc<Vec<Tri>> }` (rig bodies: grips, anvil, hammer, floor, in their rest pose); `pub struct Frame { pub t: f64, pub displacement: Vec<f64> /* same layout as View::displacement */, pub values: Option<Vec<f64>> /* for View::layers[0] */, pub poses: Vec<[f64;12]> /* per body: 3x3 rotation row-major then translation */ }`.
  - `View` gains `pub bodies: Vec<Body>`, `pub frames: Vec<Frame>`, `pub timeline: Timeline`.
  - `Ctl` gains `pub live: &'a (dyn Fn(usize, [f64; 2]) + Sync)` — curve index and point, called as each curve point is computed.
  - Statics, fatigue and fracture tests: 24 `Ramp` frames (t = 0..1) scaling the solved displacement; bodies: the grips/supports they model. Pull to failure: real snapshots, at most 120, evenly spaced over the run, `Time` timeline in load-step fraction labelled as such; grips move. Free fall, Charpy, Izod: real snapshots at most 120 with `t` in seconds; hammer/striker, anvil/supports and floor as bodies with poses.
- [ ] **Step 1: Failing tests**: `statics_frames_ramp_to_the_result` (tension on a bar: 24 frames, last frame displacement equals `View::displacement`, first is zero); `pull_frames_are_bounded_and_ordered` (≤ 120, t increasing); `charpy_hammer_moves` (hammer pose translation changes between first and last frame); `live_samples_match_final_curve` (collect `live` calls for curve 0 in a `Mutex<Vec>`; equals the outcome's first curve's first line).
- [ ] **Step 2–4:** fail, implement, pass (`cargo test --release -p topo-tests`).

### Task 5: Project report from the history (`topo-report`)

**Files:**
- Create: `crates/report/src/project.rs`
- Modify: `crates/report/src/lib.rs`, `crates/report/src/pdf.rs` (reuse its Typst world)

**Interfaces:**
- Produces: `pub fn project_pdf(d: &Design, features: &[String], studies: &[usize]) -> Result<Vec<u8>, String>` and `pub fn project_html(d: &Design, features: &[String], studies: &[usize]) -> String`. `features` = the feature tree names in order; `studies` = indices into `d.history` to include (the app passes all of them by default). Sections: title page (project name, date, "Study-grade estimates; not certification for safety-critical parts."), part (material with source, volume, mass, feature list), fixtures and loads, one section per study (picture, inputs table, results table, each curve drawn as a Typst line plot with axes and labels from the data, warnings, assumptions, "Not valid" banner when `valid` is false). Nothing for studies not listed.
- [ ] **Step 1: Failing tests**: `report_holds_only_listed_studies` (design with 3 studies titled A, B, C; `project_html` with `[0, 2]` contains "A" and "C" titles, not "B"); `pdf_with_curves_compiles` (two studies with curves → bytes start with `%PDF`); `empty_history_still_makes_a_report`.
- [ ] **Step 2–4:** fail, implement, pass (`cargo test --release -p topo-report`).

### Task 6: Licences, credits and README basics

**Files:**
- Create: `CREDITS.md`, `THIRD-PARTY.md` (generated), `tools/licences.ps1` (generates `THIRD-PARTY.md` from `cargo metadata --format-version 1`: crate, version, licence, repository, grouped by licence)
- Modify: `README.md`, `LICENSE` (unchanged MIT unless the year/name is missing)

- [ ] **Step 1:** Run the script; check no dependency is GPL/AGPL/LGPL-only (list any `*GPL*` licence strings; a crate with an "OR" alternative counts as fine). Expected: none, or report them.
- [ ] **Step 2:** `CREDITS.md`: fonts (VT323, Share Tech Mono, Noto Serif Display — SIL OFL 1.1, files in `assets/fonts`), the optional Windows system font (not distributed), icons (drawn in code, project's own), material data sources (as cited in `material.rs`), main libraries (egui/eframe MIT-or-Apache-2.0, wgpu MIT-or-Apache-2.0, Typst Apache-2.0, rayon, serde, rfd) and a pointer to `THIRD-PARTY.md`.
- [ ] **Step 3:** README additions: "Privacy: this app works fully offline and collects no personal data."; "Provided as is, without warranty (see LICENSE). Results are study-grade estimates."; "TopoSimLite is an independent educational project. It is not affiliated with, endorsed by, or connected to any CAD vendor or exam board; product names belong to their owners."; contact: GitHub Issues link.

### Task 7: Workbench theme, result colours and the new shell

**Files:**
- Create: `crates/app/src/icons.rs` (painted icons: `pub fn paint(p: &egui::Painter, rect: Rect, icon: Icon, color: Color32)` with an `Icon` enum covering every command bar button), `crates/app/src/shell.rs` (menu bar, command bar, tree/properties panel, status bar), `crates/app/src/viewtools.rs` (view toolbar, view cube, triad), `crates/app/src/home.rs` (home screen and recent-work library), `crates/app/src/recent.rs`
- Modify: `crates/app/src/main.rs`, `theme.rs`, `view.rs` (ramp), `layout.rs`, `actions.rs`, `assets/themes/` (add `workbench.json`)

**Interfaces:**
- Produces:
  - `pub enum Space { Home, Part }` and `pub enum Ribbon { Features, Sketch, Simulation, Optimize, Tests, Drawing, Report }` on `App` (`App::space`, `App::ribbon`); the old `Tab` maps Sketch→Optimize's "Design space" view, Model→Simulation, Tests→Tests.
  - `App::panel: Panel` where `pub enum Panel { Tree, Properties(Editing) }`; `pub enum Editing { Feature(usize), NewFeature(FeatureKind), Sketch(usize), Fixture(usize), Load(usize), Gravity(usize), Mass(usize) }` — later tasks fill each properties form through `fn properties_form(&mut self, ui, e: Editing) -> FormResult` where `pub enum FormResult { Open, Ok, Cancel }`.
  - `recent::Entry { path: String, name: String, opened: String, tests: Vec<String>, thumbnail_png: Option<String> }`, `recent::load() -> Vec<Entry>`, `recent::touch(entry)`, stored at `%APPDATA%\toposimlite\recent.json`, at most 24 entries, missing files shown greyed with "Remove".
  - Results ramp: `theme.results_ramp: ResultsRamp { Rainbow, Theme }` default Rainbow; `Rainbow` = blue (0,0,1) → cyan → green → yellow → red, 5 stops; `banded: bool` with 12 bands; the shader gets 5 stops and a band count (0 = smooth). The legend shows 7 labelled ticks, min, max and the yield line when shown quantity is stress.
  - Workbench theme: light grey window `#ECEEF1`, panels `#F7F8FA`, text `#1E2228`, accent `#1F6FEB`, viewport gradient `#C9D3DE`→`#FFFFFF` top to bottom, no CRT effects; contrast of text on panels ≥ 7:1 and of dim text ≥ 4.5:1 (checked by a unit test computing WCAG contrast); default theme for new installs.
  - View cube: clicking a face/edge/corner sets the camera; triad bottom-left; view toolbar: zoom to fit, standard views (front, back, top, bottom, left, right, isometric), display style (shaded with edges, shaded, wireframe, hidden lines removed), section view, results on/off.
- [ ] **Step 1: Failing tests**: `workbench_theme_contrast` (≥ 7.0 and ≥ 4.5); `rainbow_ramp_ends` (ramp(0) = blue, ramp(1) = red, ramp(0.5) = green within 1e-6, banded value quantised to 12 steps); `recent_list_is_capped_and_most_recent_first`; `every_ribbon_button_has_an_icon_label_and_tooltip` (iterate the button table).
- [ ] **Step 2–4:** fail, implement, pass. Then run `cargo run --release -p toposimlite -- --shots <scratch>` (existing walks) and look at the pictures: nothing overlaps at 1280×800 and 1920×1080.

### Task 8: Modeling UI (sketch mode, features, tree)

**Files:**
- Create: `crates/app/src/modeling.rs` (rebuild worker, tree items, feature forms), `crates/app/src/sketcher.rs` (2D sketch editor: tools, snapping, inferred relations, dimensions)
- Modify: `main.rs`, `shell.rs`, `icons.rs`, `actions.rs`, `scene.rs` (show the model mesh with its sharp edges and the planes)

**Interfaces:**
- Consumes: `topo_cad::{rebuild, solve, drag, profile, Status, Built}`; Task 7 `Editing`, `FormResult`, `Ribbon`.
- Produces: `App::model_built: Option<Arc<Built>>`; after every accepted change `modeling::apply(&mut Design, &Built)` replaces the `from_model` solids with `Part::new(name, built.tris)` and resizes `design.size` to the built bounds plus 10 % (at least 2 cells) each side, shifting the part into the box.
- Sketch editor: shows the plane face-on in the viewport area; the part's edges projected as faint lines for reference; tools Line (chained clicks), Centre line, Rectangle (corner, centre), Circle, 3-point Arc, Polygon (sides), Slot, Spline, Point, Trim, Offset, Mirror, Sketch fillet, Linear and Circular sketch pattern, Smart dimension (picks decide the kind; value typed in a popup, unit aware), relations from a context menu on the selection; snapping to points, midpoints, horizontal/vertical inference (adds the relation). Colours: under-defined `#1F6FEB`, fully defined `#1E2228`, over `#D73A49`, construction dashed. Status bar shows the status. Esc ends a tool; Enter or the ✓ exits the sketch.
- Feature forms in Properties for every `Feature` variant, with OK/Cancel and a live preview (rebuild on a worker thread, latest wins, like `scene::spawn`). Edge, face and point fields fill by clicking in the 3D view (Task 9's picking; until then a typed point is allowed).
- Tree: Part name, Material, Front/Top/Right planes, Origin, each feature with its icon and error/warning mark; right-click: Edit, Edit sketch, Suppress/Unsuppress, Move up/down, Rename, Delete (with "Also delete features that use it?" when needed).
- [ ] **Step 1: Failing tests** (headless egui like `sketch.rs` tests): `drawing_a_rectangle_adds_four_lines_with_relations`; `dimension_popup_sets_length`; `apply_puts_the_mesh_in_the_design_box` (built box 40×20×10 mm → `design.solids` has one `from_model` solid, size = bounds +10 %); `deleting_a_sketch_used_by_an_extrude_asks_first`.
- [ ] **Step 2–4:** fail, implement, pass. Then make the bracket example by hand through the app's shot walk (Task 12 adds the walk) — here: launch and check a sketch → extrude → cut works.

### Task 9: Picking in 3D; fixtures and loads in any direction

**Files:**
- Create: `crates/app/src/pick.rs`
- Modify: `view.rs` (camera ray), `main.rs` (`marks()` arrows), `panels.rs` (fixture/load forms move into Properties), `modeling.rs`

**Interfaces:**
- Produces: `pub enum Hit { Face { point: [f64;3], normal: [f64;3], solid: usize }, Edge { a: [f64;3], b: [f64;3] }, Vertex([f64;3]) }`, `pub fn pick(camera: &Camera, rect: Rect, at: Pos2, design: &Design, edges: &[[[f64;3];2]], filter: PickFilter) -> Option<Hit>` (ray–triangle, nearest hit; edges and vertices win within 6 px on screen). Hover highlights the face patch (via `mesh::patch`), edge or vertex.
- Fixture form: type (Fixed, Roller, Pin), list of picked faces/edges/vertices. Load form: Force (direction: Normal to face [in/out], Along edge or face normal picked, or Components X/Y/Z; magnitude), Pressure, Torque (about a picked axis or components), Point mass (kg, at a picked vertex/point), Gravity (9.81 default, direction: −Y default, picked face normal or edge, or components), Spin. Each shows an arrow (or arrow field on faces) in the viewport, coloured per type.
- Faces → `Faces { solid, seed, angle: 30, spread: 180 }`; edges and vertices → small `Region` boxes one cell thick around them.
- [ ] **Step 1: Failing tests**: `ray_hits_the_near_face_of_a_box_from_any_side` (6 axis cameras, each hit normal points back at the camera); `force_along_picked_edge_has_that_direction`; `force_normal_into_face_points_inward`.
- [ ] **Step 2–4:** fail, implement, pass.

### Task 10: Results, test playback and live graphs

**Files:**
- Create: `crates/app/src/player.rs`, `crates/app/src/live.rs`
- Modify: `scene.rs` (frames and bodies), `view.rs` (draw bodies), `testing.rs`, `main.rs` (legend, probe), `plot.rs`

**Interfaces:**
- Consumes: Task 4 `Frame`, `Body`, `Timeline`, `Ctl::live`; optimizer history the app already keeps in `Run`.
- Produces: `Player { playing: bool, t: f64, speed: f64, looping: bool }` with a bar under the viewport (▶/❚❚, scrubber, 0.25×–4×, loop, "Load ramp" or seconds label); frames interpolated linearly; bodies drawn with their poses; the fringe follows the frame's values when present. Deformation scale control (auto, 1×, custom) for static results and an "Animate" button that ramps 0→1→0. Probe: hovering the result shows value + units at the cursor (sample from the scene vertex nearest the ray hit).
- Live graphs: a panel under the viewport while anything runs — optimization: objective and volume fraction per step; tests: their curves as `live` samples arrive (channel to the UI, repaint on sample). It turns into the finished graphs when done.
- [ ] **Step 1: Failing tests**: `player_interpolates_between_frames`; `player_loops_and_clamps`; `live_curve_receives_samples_in_order`.
- [ ] **Step 2–4:** fail, implement, pass.

### Task 11: Study history, report export, library actions, keyboard access

**Files:**
- Create: `crates/app/src/history.rs`
- Modify: `testing.rs`, `main.rs`, `home.rs`, `export.rs`, `shell.rs`

**Interfaces:**
- Consumes: Task 1 `Study`, Task 5 `project_pdf/project_html`, Task 7 `recent`.
- Produces: `history::record(design: &mut Design, outcome: &Outcome, picture_png: Option<Vec<u8>>)` called when a test or analysis finishes (analysis records max stress, max displacement, min safety factor, mass; optimization records its verdict and its convergence curve). The picture is the viewport captured with the existing screenshot path, scaled to 800 px wide. Report tab: list of this project's studies with checkboxes (all on), "Export PDF…", "Export HTML…", "Delete study". Home cards: "Open", "Export report", tests run listed. Keyboard: every command reachable from the menu with its shortcut; Tab moves through panel fields; the view cube and command bar buttons have accessible labels (`widget_info`).
- [ ] **Step 1: Failing tests**: `finishing_a_test_records_one_study`; `report_export_uses_checked_studies_only`; `every_menu_command_has_a_shortcut_or_is_reachable_by_keyboard`.
- [ ] **Step 2–4:** fail, implement, pass.

### Task 12: Examples, walk, docs, version 2.0.0

**Files:**
- Modify: `crates/core/src/design.rs` (`examples()` gains three model-based parts: "Bracket with holes" (L profile extruded, two through holes, filleted inside corner), "Flanged shaft" (revolve, counterbore holes in a circular pattern), "Shelled box" (box, shell open top)), `crates/app/src/shots.rs` (walk "workbench": home, sketch, extrude, fillet, fixtures, load at an angle, rainbow stress, Charpy playback mid-swing, live graph, report tab), `README.md`, `docs/getting-started.md`, `CHANGELOG.md`, `ROADMAP.md`, `Cargo.toml` version `2.0.0`, `docs/results/stage-9.md`.
- [ ] **Step 1:** `every_example_builds_without_warnings` extends to the new examples (already iterates `examples()`).
- [ ] **Step 2:** Run the full check set (Global Constraints) and the walk; inspect every picture.
- [ ] **Step 3:** Docs: getting-started rewritten around the workbench; README feature list and screenshots; stage-9 results with rebuild times and the walk's frame times.
