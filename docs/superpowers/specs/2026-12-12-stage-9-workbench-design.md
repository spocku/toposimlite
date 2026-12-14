# Stage 9: the 3D workbench (version 2.0)

Approved in conversation on 12 December 2026. The user asked for the build to run to the end
and be reported, without further questions; calls made without them are marked *(call)*.

## Intent

TopoSimLite 1.2 can draw a 2D outline, extrude it into a block of cubes, load it and test it.
Students who have used professional CAD find that limited and unfamiliar. Version 2.0 should
feel like a professional parametric CAD package: model a real part in 3D from sketches and
features, load and hold it anywhere on its surface in any direction, watch the tests happen,
read graphs while they run, see stress as the familiar blue-to-red fringe plot, and keep a
library of their work with a PDF report of exactly what they did.

Success: a student opens the app, lands on a home screen, starts a part, sketches on a plane
with dimensions and constraints, builds it from extrudes, cuts, revolves, fillets, holes and
patterns, holds one face, pushes on another at an angle, runs the analysis, sees a rainbow
fringe plot, runs a tension or Charpy test and watches it play out with the graph drawing as it
goes, then exports a PDF that holds only those runs.

## Goals

1. **Professional layout.** Menu bar, a command bar with tabs (Features, Sketch, Simulation,
   Optimize, Tests, Drawing, Report) and labelled icon buttons, a feature tree on the left
   that turns into a properties panel (OK / Cancel) while a feature is being edited, a
   viewport with a view toolbar, a view cube and an axis triad, and a status bar. A light,
   neutral default theme ("Workbench"); the four existing themes stay.
2. **3D modeling.** Sketch on the Front, Top or Right plane, on an offset plane, or on any flat
   face. Sketch tools: line, centre line, rectangle (corner and centre), circle, three-point
   arc, polygon, slot, spline, point, trim, offset, mirror, sketch fillet, linear and circular
   sketch pattern, smart dimension (length, distance, radius, diameter, angle) and
   relations (horizontal, vertical, coincident, parallel, perpendicular, tangent, equal,
   concentric, fixed), with a status: under, fully or over defined. Features: extruded boss
   and cut (blind, through all, mid-plane, up to depth with draft), revolved boss and cut,
   sweep, loft, fillet and chamfer on picked edges, shell with picked faces removed, hole
   (simple, counterbore, countersink), linear and circular pattern, mirror, reference plane.
   Every feature can be edited, suppressed, reordered or deleted from the tree; the part
   rebuilds.
3. **Loads anywhere, any direction.** Pick faces, edges or points of the part in the 3D view
   from any side. Fixtures: fixed, roller (normal fixed), pinned. Loads: force (normal to the
   face, along a picked edge or face, or by components, with its arrow shown), pressure,
   torque, point mass (its weight follows the case's gravity), gravity in any direction (by
   vector or along a picked edge or face normal), spin.
4. **Results like a professional package.** Continuous or banded blue-cyan-green-yellow-red
   fringe plot with a legend (min, max, yield line), deformed shape with a scale, a probe that
   reads the value under the cursor, an animation of the deformation, and section views.
5. **Animated tests.** Every test plays back in the viewport with play, pause, scrub, speed and
   loop: statics tests by ramping the load; pull to failure and the impacts from real
   snapshots; with the rig drawn (grips, supports, the Charpy and Izod hammer and anvil, the
   floor for drops).
6. **Graphs.** Live graphs while analysing: optimization objective and volume per step; test
   curves (force-extension, energy-time) drawn as the run goes; the finished graphs next to
   the viewport as now.
7. **Library and reports.** A home screen with New, Open, Examples and Recent work (thumbnail,
   name, date, tests run). Each project keeps a study history: every analysis and test the
   student actually ran, with inputs, results, graphs and a picture. Export one project's
   report as PDF (or HTML) containing only those runs.
8. **Legal and access basics.** `CREDITS.md` for fonts and libraries (with a generated list of
   dependency licences), a privacy line, the no-warranty line, a no-affiliation line, no third
   party icons or names; keyboard access and readable contrast.

## Non-goals

Assemblies and mates, sheet metal, weldments, surface modelling, equations and
configurations, STEP or other exact-geometry exchange, exact boundary-representation geometry,
cloud sync, accounts, analytics. Matching every feature of a full commercial CAD package is not
attempted; the set above is what students use in a first CAD course.

## Anti-goals

- Using another company's product names, trademarks, icons or look-alike assets. The app may be
  *like* professional CAD; it must not *claim* to be one or borrow its names. Panels are called
  "Feature tree", "Command bar", "Properties", never a vendor's names. The README may say the
  layout follows common professional CAD conventions, with a note that the project is not
  affiliated with any CAD vendor.
- Breaking existing projects. Version 1 files open and work; the 2D sketch stays available as
  the "design space" tool for topology optimization.
- Collecting anything. The app stays offline.
- Fake results. Animations of statics tests say they are a load ramp, not a time history.

## Constraints

- Rust workspace, egui 0.38 with wgpu 30, Windows 10/11, runs on integrated graphics. The voxel
  solver and the tetrahedral test engine are unchanged at their core.
- No downloaded assets. Icons are drawn in code; the UI font is the bundled OFL fonts or the
  Windows system font loaded at run time (never redistributed).
- `cargo fmt`, `clippy -D warnings` and the tests that need no graphics card stay green.

## Approaches considered for the modeling kernel

1. **Signed distance fields with dual contouring** *(picked)*. Each feature is a distance
   function; booleans are min/max; fillets and chamfers are local blends at picked edges; shell
   is a thickness band; patterns and mirror are coordinate transforms. The part is meshed by
   dual contouring with sharp-feature placement, then handed to the existing imported-part path
   (`Solid` mesh → voxels, `depth_at`, face picking, the tet mesher). Robust (booleans never
   fail), pure Rust, no new heavy dependency, and it matches a voxel solver. Cost: geometry is
   accurate to the meshing resolution, not exact; edges are crisp but not mathematically exact.
2. **truck (Rust B-rep).** Exact geometry, but its booleans fail on common cases, fillets are
   limited and it adds a large dependency; a failure means a part that will not rebuild.
3. **OpenCascade through bindings.** Industrial kernel with everything, but LGPL C++, a big
   build on Windows, and a download several times larger.

Approach 1 is picked: a student's part must always rebuild, and the solver works on a grid
anyway.

## Design

### Data

- `topo_core::cad` holds the data only (serde): `Model { features: Vec<Feature>, planes }`,
  `Sketch { plane, entities, constraints, dimensions }`, `Feature` enum with each feature's
  parameters, `suppressed`, `name`. `Design` gains `#[serde(default)] cad: Option<Model>` and
  `history: Vec<Study>`; `Solid` gains `#[serde(default)] from_model: bool`. File version 3;
  versions 1–2 still open.
- `crates/cad` (`topo-cad`): the sketch constraint solver (Gauss-Newton with damping on point
  coordinates and circle radii), sketch profiles (closed loops found from the entities, with
  arcs and splines flattened finely), feature distance functions, the evaluation of the tree,
  and dual-contouring meshing with an adaptive narrow band so a 256³ equivalent resolution is
  practical. Edge picking uses the mesh's sharp edges.
- Regenerating the model replaces the `from_model` solids in the design with the new mesh and
  sets the design box around it with a margin *(call: 10 % per side, at least two cells)*.
- `LoadKind::Mass { kg }` is new; its force is the mass times the case's gravity, applied at the
  picked region. Support gains `kind: Fixed | Roller | Pin` *(roller fixes the normal of the
  picked face; pin fixes translations, the same as fixed on a voxel grid, labelled honestly)*.

### Screens

```
┌ File Edit View Insert Tools Help ─────── quick: New Open Save Undo Redo Rebuild ┐
│ [Features][Sketch][Simulation][Optimize][Tests][Drawing][Report]                 │
│  ⬒ Extrude  ⬓ Cut  ◔ Revolve  ⌒ Sweep  ⧉ Loft  ◜ Fillet  ◸ Chamfer  ▢ Shell ...  │
├──────────────┬──────────────────────────────────────────────────────────────────┤
│ Feature tree │  view toolbar: fit • orientation • display style • section       │
│  Part1       │                                                       [cube]     │
│  ⛭ Material  │                     3D part                                      │
│  ▱ Front     │                                                                  │
│  ▱ Top       │                                                                  │
│  ▱ Right     │  [triad]                                       legend ▮ max      │
│  ⬒ Boss-1    │                                                                  │
│  ◔ Cut-1     │  ── animation bar (tests): ▶ ❚❚ ───●──── 1x  loop ──              │
│  Study       ├──────────────────────────────────────────────────────────────────┤
│   Fixtures   │ live graphs (while running) / finished graphs                    │
│   Loads      │                                                                  │
│   Results    │                                                                  │
├──────────────┴──────────────────────────────────────────────────────────────────┤
│ status: Editing Sketch1 • Fully defined • mm • GPU name • x 12.0 y 4.5           │
└──────────────────────────────────────────────────────────────────────────────────┘
```

Home screen on start (and from File, Home): New part, Open, Examples, and a grid of recent
projects with thumbnail, name, last opened and the tests run; each card opens or exports its
report.

Sketch mode: the view turns normal to the sketch plane; the command bar shows sketch tools;
dimensions are edited by double-clicking them; under-defined geometry is blue, fully defined
black, over-defined red *(call: the usual CAD colour convention)*. Exit Sketch and the
feature dialogs live in the properties panel.

### Results colours

A "Results" ramp independent of the theme: blue (0,0,1) → cyan → green → yellow → red, with an
option for 12 bands. The CRT themes keep their own ramp as an option.

### Tests

`topo_tests::Outcome` gains `frames: Vec<Frame>` (time or load fraction, displacement per mesh
point, optional per-frame layer values, rig body poses) and `kind_of_frames: Ramp | Time`.
Statics tests make 24 ramp frames from the solved field; pull to failure and impacts store real
snapshots *(call: at most 120 frames, evenly spaced, so memory stays small)*. `Ctl` gains a
live-sample callback so curves stream to the UI while running.

### Reports

`Study` records: kind, name, when, inputs (parameter labels and values), result rows, curves,
warnings, assumptions, validity, and a PNG picture of the viewport. The report crate renders a
project report from the design plus its history: title page, part summary (material, mass,
features list), one section per study with its picture, a table, and its graphs drawn by Typst
from the data.

## What is left to the builder

Exact icon drawings, spacing and sizes; the narrow-band resolution and blend formulas; the
constraint solver's details; which examples ship as 3D models (at least: bracket with holes,
flanged shaft by revolve, shelled box).
