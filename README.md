# toposimlite

A Windows app for mechanical engineering students: model a part in 3D, choose a material, hold and load it, see where stress goes, remove excess material, and test the result.

> **Version 2.0: the 3D workbench.** Parts are now modelled from sketches and features in a Feature tree, held and loaded anywhere on their surface, coloured by stress from blue to red, and tested with the test playing back in the view while its graphs draw. Every analysis and test you run is kept with the project, and a report holds the runs you choose. What is not done yet is listed below, and every stage's measured results are linked.

![Stress on a part modelled in the app](docs/images/stage-9-stress.png)

## Download and open

1. Go to **[Releases](https://github.com/spocku/toposimlite/releases/latest)** and download `toposimlite.exe`.
2. Double-click it. Nothing else to install; your settings go in `%APPDATA%\toposimlite`.
3. Windows may say "Windows protected your PC" because the program is not signed (signing costs money). Check that the file came from this page, then choose **More info, Run anyway**. Do not turn Windows protection off.

A short tour opens the first time; replay it from **Help** or with F11. The [getting-started guide](docs/getting-started.md) explains every step.

Needs Windows 10 or 11. A dedicated graphics card is fastest (tested on an NVIDIA RTX 5050 laptop); graphics built into the processor work too (tested on Intel graphics with two worker threads, like a 7th-generation Core i5 laptop), and with no graphics driver it still opens using Windows' software renderer. The 2.0 download is about 49 MB.

## What it does

- **Model in 3D:** sketch on the Front, Top or Right plane, an offset plane or a flat face of the part, with dimensions and relations (horizontal, vertical, coincident, parallel, perpendicular, tangent, equal, concentric, fixed) and an under / fully / over defined status
- **Features:** extrude and cut (blind, through all, mid-plane, draft), revolve, sweep, loft, fillet, chamfer, shell, hole (simple, counterbore, countersink), linear and circular pattern, mirror and reference planes. Edit, suppress, reorder or delete any of them in the Feature tree; the part rebuilds, and a feature that loses its edge or face says so in red
- **Examples to start from:** three parts made from features (a bracket with holes, a flanged shaft, a shelled box) and five drawn design spaces for optimization
- **Fixtures and loads picked on the part** in the 3D view from any side: fixed, roller and pin fixtures; force, pressure, torque, point mass, gravity and spin; several load cases. A force points normal to its face, along a picked edge (tilted by an angle), along a picked face normal, or by components
- **Results:** stress, strain, deflection, safety factor and load paths, as a smooth or banded blue-to-red fringe plot with a legend and yield line, the deformed shape, sections and a probe that reads the value under the pointer. Stress on the cube grid is marked PRELIMINARY
- **Topology optimization:** stiffest or lightest, stress limits, bone-like infill, printing without supports, with an honest converged / stopped / impossible verdict and a live graph of each step
- **Verify:** the smooth final shape analysed on a curved tetrahedral mesh with an error estimate
- **Virtual tests:** tension, compression, hanging, spinning, buckling, fatigue, crack prediction, drops onto a floor, Charpy and Izod (standard bar or your own part) and pulling to failure, each with its assumptions and warnings. Tests play back in the view with the rig drawn (play, pause, scrub, speed, loop), statics tests as a labelled load ramp; graphs draw while the test runs
- **Library and reports:** a home screen with New, Open, Examples and Recent work; each project keeps the history of the analyses and tests actually run, and a PDF or HTML report holds only the ones you tick
- **Imports and exports:** STL and OBJ in; STL, OBJ, DXF outlines, an ISO 128 drawing sheet (three first-angle views, hidden lines, section A-A, hole and overall dimensions, title block) and CSV out
- **Layout:** menu bar, Command bar with tabs, Feature tree and Properties, view cube and status bar, in the dark Amber theme (black with amber text, the default) or the light Workbench theme and the four older ones (CRT, CRT Console, Azure, White Paper), chosen in **View > Theme**. The layout follows common conventions of professional CAD software. Panels dock, float or open in their own windows; the interface scales with the window; a Low power mode for older laptops

![Charpy test playing back with its graph](docs/images/stage-9-charpy.png)

| | |
|---|---|
| ![Home screen with recent work](docs/images/stage-9-home.png) | ![A fillet being edited in Properties](docs/images/stage-9-modelling.png) |
| ![A force along a picked edge, turned into the face](docs/images/stage-9-load-at-an-angle.png) | ![Optimization with its live graph](docs/images/stage-9-live-graph.png) |

Results are study-grade estimates. They are not certification for safety-critical parts.

## Not done yet

- Assemblies and mates, sheet metal, weldments, surface modelling, equations and configurations
- STEP (or any other exact CAD format) import and export; parts come in as STL or OBJ and go out as meshes, outlines and drawings
- The part is held as a distance field and meshed, not as exact boundary geometry, so edges are as sharp as the model's resolution allows
- Drawings dimension round holes and overall sizes only; the section shows the cut face, not the edges behind it
- Anisotropic materials (printed PLA, bone), self-contact while crushing

## Find your way around

| What | Where |
|---|---|
| How to use it | [docs/getting-started.md](docs/getting-started.md) |
| Full design | [docs/superpowers/specs](docs/superpowers/specs/2026-12-01-toposimlite-design.md) |
| Speed and accuracy measurements | [stage 1](docs/results/stage-1.md), [stage 2](docs/results/stage-2.md), [stage 3](docs/results/stage-3.md), [stage 4](docs/results/stage-4.md), [stage 5](docs/results/stage-5.md), [stage 6](docs/results/stage-6.md), [stage 7](docs/results/stage-7.md), [stage 8](docs/results/stage-8.md), [stage 9](docs/results/stage-9.md) |
| What comes next | [ROADMAP.md](ROADMAP.md) |
| What changed | [CHANGELOG.md](CHANGELOG.md) |
| Suggest an idea or report a bug | Issues tab, New issue |

## Build it yourself

Needs Windows, [Rust](https://rustup.rs) and Microsoft C++ Build Tools.

```
cargo run --release -p toposimlite
cargo test --release --workspace
cargo build --profile dist -p toposimlite
```

The last line makes the smaller download build (`target/dist/toposimlite.exe`).

## Privacy, warranty and affiliation

- **Privacy:** this app works fully offline and collects no personal data.
- **Warranty:** provided as is, without warranty (see [LICENSE](LICENSE)). Results are study-grade estimates.
- **Affiliation:** TopoSimLite is an independent educational project. It is not affiliated with, endorsed by, or connected to any CAD vendor or exam board; product names belong to their owners.
- **Contact:** [open an issue on GitHub](https://github.com/spocku/toposimlite/issues).

## License

[MIT](LICENSE): free to use, change and share. Bundled fonts are under the SIL Open Font License (`assets/fonts`). See [CREDITS.md](CREDITS.md) and [THIRD-PARTY.md](THIRD-PARTY.md) for fonts, data sources and libraries.
