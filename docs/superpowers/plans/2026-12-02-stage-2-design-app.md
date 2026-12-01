# Stage 2: Design App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Draw and extrude a solid, choose a material, add supports and loads, see stress, strain and load paths, remove excess material, save the project and export a closed STL.

**Architecture:** A versioned `Design` document in `topo-core` is turned into a solver `Problem` by one function. Solving, recovery, load paths and surfaces run off the interface thread. The app holds only documents, snapshots and drawing.

**Tech Stack:** stage 1 plus serde, serde_json, rfd.

**Spec:** `docs/superpowers/specs/2026-12-01-toposimlite-design.md`

## Global Constraints

- Everything is stored in SI. Units change display only.
- Voxel stresses are labelled **preliminary**.
- Missing material data disables dependent results; nothing is invented. Every property shows its source.
- `core` and `solver` never depend on `app`. No network access.
- Commands are registered once by name; buttons, menus and shortcuts call that list. Themes are data files.
- A failing STL check blocks export.
- Test windows open on screen 1 only (`--at -1480 70`), without taking focus.
- CRT preset matches the user's Amber Aura theme. VCR OSD Mono is loaded from the user's PC, never committed; VT323 (OFL) is the bundled fallback. The wallpaper is not used.

## Review Focus

- A loaded region that touches no material, or an island with a load and no support: name it, do not solve.
- Shapes that overlap, lie outside the box or are thinner than one element.
- Opening a damaged or newer project file: keep the current project, explain.
- Keep-in volume already above the target volume: "cannot be reached", not a silent change.
- Editing while a solve runs: old results must never be shown against new geometry.

### Task 1: Document (`core`)

`Material`, `library()`, `Units`, `Design`, `Shape{geometry,role,z}`, `Support`, `Load`, `LoadCase`, `Design::{to_json,from_json}`, `Design::build()->Result<Built,BuildError>` with `Built{problem,cells,warnings}`.

- Geometry: rectangle, circle, polygon, brush stroke. Roles: design, keep, hole; later shapes win, holes beat design, keep beats holes.
- Regions: point, box. Loads: force, pressure on exposed faces, torque about an axis, gravity.
- `Problem` gains `active`, `keep` and `cases: Vec<LoadCase>`; `force` moves into cases. Validation is per connected body.
- [x] Tests: volumes of rectangle, circle (2 %), polygon; role order; total force and moment of every load kind exact; gravity equals weight; island with load rejected, loose island removed with a warning; JSON round trip; newer version and damaged file rejected.

### Task 2: Solver for real shapes

`LinearSolver::solve(problem, force, modulus, u, opts)`; filter over active cells; keep cells fixed at 1; several weighted cases; 2D as a one-element slab with `u_z=0` on one face and loads scaled to the modelled thickness.

- [x] Tests: gradient with holes, keep cells and two cases against finite differences (1e-4); GPU against CPU with a hole (1e-5); 2D tension and bending against plane-stress theory; infeasible keep volume fails clearly.

### Task 3: Recovery and load paths

`recover(problem, density, simp, u)->Fields{stress,strain,von_mises,principal}`; `load_paths(...)->Vec<Line>` along `-sigma*d` where `d` is the load direction (that field has no sources inside the body, so lines run from loads to supports).

- [x] Tests: uniaxial and pure shear exact; bending stress within 5 % away from ends; bar paths straight, ending at the support; density threshold hides void.

### Task 4: Surface and STL

Marching tetrahedra on cell centres padded with zero, vertices shared by edge, so the surface is closed by construction. `check(mesh)->MeshReport{open_edges,bad_orientation,bodies,volume}`; binary STL in mm.

- [x] Tests: sphere volume 2 %; random fields have no open or misoriented edges; STL byte layout; a deliberately broken mesh is blocked.

### Task 5: App

Files: `actions`, `theme`, `crt` (background shader), `state` (document, undo, autosave, run), `sketch`, `view`, `panels`. Left workflow, centre sketch/3D, right properties, status bar, event log.

- [x] Tests: undo/redo; stale results discarded after an edit; theme files parse; every action has a unique name.
- [x] Run on screen 1: new project, example, analyze, optimize, each result view, all three themes; screenshot each.

### Task 6: Measure and publish

- [x] Frame times with the CRT background, step time against stage 1, short GPU submissions if they cost nothing.
- [x] `docs/results/stage-2.md`, getting started guide, README, roadmap, changelog; fmt, clippy, tests; merge, tag, push.

## Execution notes

- Shapes apply strictly in list order; the plan's role priority was contradictory.
- Short GPU submissions were tried and dropped: they did not reduce hitches.
- Added on request: a second preset, CRT Console, from the user's webpmesim document (CRT parts only).
- Not driven automatically: native file windows, and mouse drawing in the real window.
