# toposimlite: design

Status: **draft, awaiting approval.** Items marked *(my call)* were chosen by Claude, not requested by the user.

## Intent

The user is a mechanical engineering student. They want to draw, extrude or pick a solid, choose a material, apply supports and loads, and see where stress and strain go. The software then removes the material that carries little load, producing a normal optimized part or a bone-like structure. It must also give stress-strain graphs, fatigue points, potential fracture paths and a set of virtual mechanical tests.

This is a brand-new project. It keeps the name `toposimlite` and reuses no code from older projects.

## Goals

- Results a student can defend: known limits, stated assumptions, checks against known answers.
- Very responsive: the interface never waits for a solver.
- Fully offline, portable Windows executable.
- Every feature in the original spec that is not replaced below.

## Non-goals

- Certification of real safety-critical parts.
- Replacing laboratory tests. Impact energies and fatigue lives are estimates.
- STEP/IGES import, assemblies with several parts, fluids, or heat transfer *(my call)*.

## Anti-goals (failure even if it runs)

- A confident-looking number from an unconverged solve or a made-up material value.
- A setting called a constraint that is not enforced.
- Interface stutter while solving.
- Any run-time dependency on the internet.

## Constraints

- **Target for now: the user's PC only.** i5-13450HX (10 cores), RTX 5050 Laptop 8 GB, 16 GB RAM, Windows 11. The 165 Hz screen reports on the Intel GPU, so compute must explicitly select the RTX.
- Rust and Microsoft C++ Build Tools are not installed yet.
- GPU arithmetic is 32-bit; accuracy must be recovered as described under Solvers.

## Approaches considered

**Foundation**

| Option | Trade-off |
|---|---|
| **Rust + wgpu + egui (selected)** | Native, no browser; solver and renderer share GPU memory. Custom UI takes more work. The user raised no objection to this recommendation. |
| Tauri + Rust | Easier styling; results still cross into a browser engine. |
| C++ + CUDA | Likely the fastest; NVIDIA-only and heavier setup. |

**Fracture: the user chose both**

| Option | Trade-off |
|---|---|
| A. Predict | Seconds; does not model the crack changing the stress. |
| B. Simulate | Breaks the part; likely minutes and harder to validate. |
| **C. Both (chosen by user)** | A during design; B through a Test to Failure button. Most work. |

**Engines for the tests** *(my call)*: one small solver per test was rejected because code and bugs multiply. Two engines cover everything: an implicit engine for slow loads and an explicit one for impact and breaking.

## Workflow

1. **Solid**: sketch and extrude, ready-made shapes, or STL/OBJ import.
2. **Material**: library or custom. Mark keep-in and keep-out regions.
3. **Loads**: supports; point, face, pressure, torque, gravity and spin loads; several load cases.
4. **Analyze**: stress, strain, deflection, safety factor and load-path lines.
5. **Optimize**: normal or bone-like, watched live.
6. **Verify**: remesh the smoothed result and analyze it again.
7. **Test**: run virtual tests, compare before and after, export.

## Solvers

### Optimization
- 2D plane stress (Q4) and 3D (H8) voxel grids; matrix-free multigrid-preconditioned CG on the GPU; warm start; 64-bit residual correction.
- Modified SIMP with density filter and projection. MMA for constrained problems; OC only for compliance with one volume limit.
- Exact chain-rule gradients for every filter and constraint.
- Stress: aggregated relaxed von Mises constraint. Objective may be minimum mass under a stress limit, or minimum compliance under a volume limit.
- Overhang: differentiable layer-wise 45-degree filter with a selectable build direction.
- Bone-like: local volume constraint with adjustable pore and strut size. Warn below four elements across a strut *(my call)*.
- A run reports converged, stopped or infeasible. It never calls an unmet constraint satisfied.

### Final-shape analysis
- Extract a closed surface, smooth it, and create a body-fitted tetrahedral mesh with quadratic elements.
- Fine and coarse meshes give an estimate of discretization error. A sharp re-entrant corner is flagged because its peak stress grows without limit as the mesh is refined.
- Small-strain J2 plasticity for ductile metals and pressure-sensitive yield for polymers and bone. Linear buckling check.

### Dynamics and failure
- Explicit GPU solver: large deformation, J2 plasticity, optional strain-rate hardening, contact with rigid bodies, and fracture-energy-regularized damage with element deletion.
- Slow Test to Failure runs use load ramping and mass scaling. Reject the run if kinetic energy exceeds 5% of internal energy outside the fracture event.
- Energy balance is always reported; a run with more than 5% unexplained energy is marked invalid.
- Self-contact is not in the first version. A test stops, with a message, when separate struts meet.

## Results

- **Load paths**: lines following principal stress and load flow from loads to supports, coloured tension or compression.
- **Stress-strain**: material curve, point probe, and whole-part curve. Whole-part engineering stress requires a user-visible reference area and gauge length; otherwise the app plots load-displacement.
- **Fatigue**: high-cycle stress-life using Basquin, Goodman mean-stress correction, surface-finish factor, and a chosen load cycle. Shows critical points, cycles and safety factor. If local yielding occurs, it says the method is outside its range.
- **Fracture prediction (A)**: starts at ranked hotspots; path grows normal to maximum principal tension. Uses fracture toughness for critical crack size and Paris data for growth life.
- **Fracture simulation (B)**: growing crack, load-displacement curve and absorbed energy.

## Virtual tests

| Test | Definition | Main outputs |
|---|---|---|
| Tension *(my addition; needed for the basic stress-strain curve)* | Pull between two grips | Stress-strain, yield, ultimate, break |
| Compression | Two rigid platens, adjustable friction | Curve, stiffness, yield, peak load, buckling, crush to first strut contact |
| Rotation stress *(my interpretation)* | Spin about a chosen axis at constant rpm. Torque on a fixed part remains a normal load | Stress, growth in radius, yield rpm, estimated burst rpm |
| Suspended *(my interpretation)* | Hang from chosen points under self-weight plus optional hung masses | Support reactions, sag, stress, safety factor |
| Free fall | Height and orientation onto a rigid floor. Starts just before impact at `sqrt(2gh)`; no air drag | Contact force, deceleration, peak stress, damage, rebound |
| Charpy | Metal V-notch preset 10 x 10 x 55 mm, plus custom specimen; three-point impact | Absorbed energy, force-time, crack path |
| Izod | Cantilever, notched; metal and plastic presets, plus custom specimen | Absorbed energy, force-time, crack path |

Specimen dimensions, notch radii, striker shapes and speeds must be checked against the relevant ISO/ASTM standard before presets ship. Optimized parts can be tested as a "custom part" impact; that result is not called a standard Charpy or Izod value.

Charpy data used to calibrate a material may not also be used to claim validation. Absolute impact energy is labelled an estimate; comparisons with the same material and settings are the intended use.

## Materials

- Initial library: structural steel, 6061-T6 aluminium, Ti-6Al-4V, PLA, cortical bone, and custom.
- Each property stores value, unit, source and temperature. Missing fatigue, toughness or rate data disables dependent results; nothing is silently invented.
- Anisotropy is not in the first version. PLA and bone show a prominent warning because layer or grain direction matters.

## Interface

- Default CRT phosphor; Blueprint and White Paper themes. Effects are GPU shaders and can be disabled.
- Top status bar, left workflow/sidebar, central 2D/3D viewport, floating panels, event log, live iteration data, cameras, X-ray, section and grid.
- Sketch: brush, rectangle, circle, polygon; active, solid and void paint; dimensions, snap, undo/redo.
- Original benchmark presets remain. Units: SI-mm, SI-m and Imperial, stored internally in SI.
- Offline equations and PDF reports through an embedded typesetter. Replayable tutorial.
- Save/load project files with autosave *(my call)*.

## Exports

Binary STL, OBJ, smooth 2D DXF contours, CSV, ISO 128 drawings, Standard/CRT PDF. 3D solids are checked for closed edges, consistent orientation and self-intersections. A failing check blocks STL export unless the user overrides it.

## Built to change

Requested by the user: the interface must be easy to change later, and new features found elsewhere must be easy to add.

- **Separate parts** *(my call)*: `core` (model, units, materials, project files), `solver` (GPU engines), `tests` (virtual tests), `export` (files and reports) and `app` (interface). Solvers never depend on the interface, so a new interface cannot change the physics.
- **Actions:** every command is registered once by name. Buttons, menus and shortcuts all call that list, so they can be moved freely.
- **Themes:** colours, fonts, spacing and effects live in theme files. CRT, Blueprint and Paper are the first three; a new theme needs no code and reloads while running.
- **Layout:** panels dock, float and hide. Layouts save, reset and export.
- **Extension points:** tests, materials, colour maps, load types and exporters each register through a common interface. Materials are data files.
- **Project files** carry a version number and are upgraded when opened; old files are never silently broken.
- Outside plug-ins loaded at run time are not in the first version *(my call)*: they add security and compatibility risk.
- A new idea becomes a GitHub issue, then a short design. Its source and licence are recorded; code is copied only when the licence permits it.

## GitHub and sharing

- Repository: `spocku/toposimlite`, private at first *(my call)*; going public is the user's decision.
- Claude keeps it organised and updated. Work happens on short branches; `main` always works. Finished stages are tagged with a changelog entry.
- Friends download one portable `.exe` from Releases and open it. No Rust, Python, Node or build tools needed.
- Automatic builds run the tests and package the release. GPU tests that the build server cannot run are run on the user's PC before release.
- Documents: short README, getting started, troubleshooting, build guide, roadmap and changelog. Every release states its known limits and tested hardware.
- The app is unsigned at first, so Windows SmartScreen may warn. The setup guide says so plainly and never tells people to turn protection off. Code signing costs money and is a later decision.
- A licence must be chosen by the user before the repository goes public.
- Commits use GitHub's private no-reply address.

## Planned features (not now)

- Older and lower-power systems: integrated GPUs, AMD/Intel testing, low-memory mode and a CPU fallback. Friends with other hardware are not promised support until this is done. To keep it possible, GPU limits are queried rather than hard-coded and solver backends sit behind one interface.
- Anisotropic PLA and bone, self-contact for crushing, and run-time plug-ins.

## Responsiveness targets

Targets to prove by measurement, not promises:

- UI: 6 ms median frame and no UI-thread task above 16 ms while solving.
- Optimization: 500,000 elements in under 1 s per step with one load case on the RTX 5050.
- Cancel within 250 ms; every long task shows progress.
- GPU work is split into short submissions so it cannot starve drawing. Out-of-memory is estimated before starting.

## Validation

- Finite-difference checks of every gradient; manufactured and patch tests.
- Beam, plate-with-hole, thick spinning disk, hanging bar, buckling column and published MBB comparisons.
- Plastic uniaxial bar; elastic impact of a bar; momentum and energy balance.
- Fracture specimen against independently sourced data.
- A stage ends only when its tests pass on the real PC and the results are shown to the user.

## Build order

1. **Solver proof**: GPU compliance solver, minimal viewport, speed and accuracy measurements. Reconsider the foundation if targets fail badly.
2. **Design app**: sketch/extrude, materials, supports/loads, stress/strain/load paths, normal optimization, saving and STL.
3. **Bone and constraints**: local volume, stress, overhang, smooth remeshing and final-shape analysis.
4. **Static tests**: tension, compression, suspended, rotation, buckling, stress-strain, fatigue, fracture prediction.
5. **Impact and breaking**: explicit solver, Test to Failure, free fall, Charpy, Izod.
6. **Finish**: full themes, imports, remaining exports, drawings, reports, tutorial and portable packaging.

Each stage gets its own implementation plan and ends in something usable. Approval of this document covers the whole direction; the first plan covers stage 1 only.

## Clarifications from the builder read-through *(my calls)*

- **Replaced from the original spec:** Electron, JavaScript worker and KaTeX become native Rust, GPU compute and an embedded typesetter. Jacobi EbE-PCG becomes multigrid-preconditioned matrix-free CG. The heuristic stress, overhang and lattice rules become real constraints. Box/cylinder keep-in and keep-out tools remain.
- **2D:** sketches can be solved and optimized as plane stress. Virtual tests need 3D, so a 2D result is first extruded.
- **Preliminary values:** voxel stresses (all of stage 2) are labelled preliminary. Fatigue and fracture numbers come only from the remeshed final shape.
- **Too-large requests:** before a run, show estimated memory and time. Refuse runs that cannot fit in GPU memory and suggest a coarser mesh.
- **No suitable GPU:** the first version explains what is missing and exits cleanly. Older systems are a planned feature (below).
- **Impact mesh:** refine locally at the notch; report the size sensitivity of absorbed energy from two meshes.
- **Breaking bone-like parts:** struts below the resolution limit produce a warning that the failure result is unreliable.

## Left to the builder

Crate versions, shader layout, multigrid cycle, mesh algorithm, damage model details and minor UI layout, provided the validation and targets hold.
