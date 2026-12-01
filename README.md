# toposimlite

A Windows app for mechanical engineering students: draw a solid, choose a material, apply loads, see where stress goes, remove excess material, and test the result.

> **Status: stage 2 of 6 done.** You can draw, load, analyze and optimize a part and export STL. Bone-like structures, tests and a download come next.

![An optimized cantilever](docs/images/stage-2-crt.png)

## What it will do

- Normal and bone-like topology optimization in 2D and 3D
- Stress, strain, deflection and load-path views
- Stress-strain graphs, fatigue points and potential fracture paths
- Virtual tension, compression, rotation, suspended, free-fall, Charpy and Izod tests
- STL, OBJ, DXF, CSV, drawing and PDF exports

Results will be study-grade estimates. They are not certification for safety-critical parts.

## How to use it (once released)

Download the portable `.exe` from **Releases** and open it. Nothing else to install.

The first version targets an NVIDIA RTX 5050 laptop. Support for older systems is planned; see the [roadmap](ROADMAP.md).

## Find your way around

| What | Where |
|---|---|
| Full design | [docs/superpowers/specs](docs/superpowers/specs/2026-12-01-toposimlite-design.md) |
| How to use it | [docs/getting-started.md](docs/getting-started.md) |
| Speed and accuracy measurements | [stage 1](docs/results/stage-1.md), [stage 2](docs/results/stage-2.md) |
| What comes next | [ROADMAP.md](ROADMAP.md) |
| What changed | [CHANGELOG.md](CHANGELOG.md) |
| Suggest an idea or report a bug | Issues tab, New issue |

## Build it yourself

Needs Windows, a dedicated graphics card, [Rust](https://rustup.rs) and Microsoft C++ Build Tools.

```
cargo run --release -p toposimlite
cargo test --workspace
```

## License

[MIT](LICENSE): free to use, change and share. Bundled fonts are under the SIL Open Font License (`assets/fonts`).
