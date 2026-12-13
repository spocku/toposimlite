# toposimlite

A Windows app for mechanical engineering students: draw a solid, choose a material, apply loads, see where stress goes, remove excess material, and test the result.

> **Version 1.2: all eight stages built.** Runs on older laptops, fits any window, imports STL and OBJ parts with supports on their curved faces, makes drawings with sections and PDF reports, and runs every impact test on the graphics card, on standard specimens or your own part. What is not done yet is listed below, and every stage's measured results are linked.

![Final-shape check of an L-bracket](docs/images/stage-3-final-shape.png)

## Download and open

1. Go to **[Releases](https://github.com/spocku/toposimlite/releases/latest)** and download `toposimlite.exe`.
2. Double-click it. Nothing else to install; your settings go in `%APPDATA%\toposimlite`.
3. Windows may say "Windows protected your PC" because the program is not signed (signing costs money). Check that the file came from this page, then choose **More info, Run anyway**. Do not turn Windows protection off.

A short tour opens the first time; replay it from **Help** or with F11. The [getting-started guide](docs/getting-started.md) explains every step.

Needs Windows 10 or 11. A dedicated graphics card is fastest (tested on an NVIDIA RTX 5050 laptop); graphics built into the processor work too (tested on Intel graphics with two worker threads, like a 7th-generation Core i5 laptop), and with no graphics driver it still opens using Windows' software renderer. The download is about 46 MB.

## What it does

- Draw in 2D and extrude, or work on a plate; holes and must-stay regions; materials with their sources
- Import STL and OBJ parts as the solid, a must-stay region or a hole; put supports and loads on their curved faces
- Supports (fixed, roller, pin), forces, pressure, torque, point masses, gravity, spin; several load cases. Faces, edges and points are picked on the part in the 3D view from any side; a force points normal to its face, along a picked edge or face normal, or by components
- Stress, strain, deflection, safety factor and load paths, live on the graphics card
- Topology optimization: stiffest or lightest, stress limits, bone-like infill, printing without supports, with an honest converged / stopped / impossible verdict
- Verify: the smooth final shape analysed on a curved tetrahedral mesh with an error estimate
- Virtual tests: tension, compression, hanging, spinning, buckling, fatigue, crack prediction, drops onto a floor, Charpy and Izod (standard bar or your own part) and pulling to failure, each with its assumptions and warnings; impacts and pulling to failure run on the graphics card
- Exports: STL, OBJ, DXF outlines, an ISO 128 drawing sheet (three first-angle views, hidden lines, section A-A, hole and overall dimensions, title block), CSV, and reports as PDF (typeset inside the app) or HTML
- Four themes (CRT, CRT Console, Azure, White Paper); your own themes reload while the app runs
- Panels dock left or right, float, open in their own windows, or slide in as drawers on small windows; the interface scales with the window; a Low power mode for older laptops

Results are study-grade estimates. They are not certification for safety-critical parts.

## Not done yet

- Drawings dimension round holes and overall sizes only; the section shows the cut face, not the edges behind it
- Anisotropic materials (printed PLA, bone), self-contact while crushing

## Find your way around

| What | Where |
|---|---|
| How to use it | [docs/getting-started.md](docs/getting-started.md) |
| Full design | [docs/superpowers/specs](docs/superpowers/specs/2026-12-01-toposimlite-design.md) |
| Speed and accuracy measurements | [stage 1](docs/results/stage-1.md), [stage 2](docs/results/stage-2.md), [stage 3](docs/results/stage-3.md), [stage 4](docs/results/stage-4.md), [stage 5](docs/results/stage-5.md), [stage 6](docs/results/stage-6.md), [stage 7](docs/results/stage-7.md), [stage 8](docs/results/stage-8.md) |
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
