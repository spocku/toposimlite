# Stage 2 results: design app

Measured 2 December 2026 on an i5-13450HX with an RTX 5050 Laptop GPU, plugged in, Windows 11, other apps open, window 1750 x 1025 pixels on the laptop's 165 Hz screen, drawn by the RTX.

![CRT preset: optimized cantilever](../images/stage-2-crt.png)
![CRT Console preset: load paths](../images/stage-2-console.png)

## What works

Draw (rectangle, circle, polygon, brush), extrude, holes and must-stay regions; materials with sources; supports; force, pressure, torque and gravity; load cases; 2D plates and 3D solids; stress, strain, displacement, tension/compression, safety factor and load paths; normal optimization; undo, save, autosave; closed-surface STL; three unit systems; four themes.

## Speed

| Measure | Result | Target |
|---|---|---|
| Frame while idle | 6.05 ms median, 99 % under 7.1 ms, none over 16 ms in 3,661 frames | 6 ms median: **met** (screen limit) |
| Frame while solving 524,288 cells | 6.14 ms median, but 4.6 % over 16 ms (99 % 18.6 ms) | **Median met; not stutter-free** |
| Interface processor work per frame | about 1 ms median; 12 ms worst in any measured run | 16 ms: **met** |
| Optimization step, 524,288 cells, inside the app | about 0.8 s | 1 s: **met** |
| L-bracket analysis, 153,600-cell box | about 0.3 to 0.4 s | none set |

## Correctness checks

99 automatic tests, including: exact total force and moment for every load kind; weight; uniaxial stress exact in 2D and 3D; bending stress within 5 % of beam theory in 2D and 3D; gradients with holes, must-stay cells, two load cases and self-weight against finite differences; GPU against CPU with a hole and for a thin slab; straight load paths in a bar; closed surfaces for random fields; files; undo; real pointer events on the sketch pad.

By hand: the L-bracket's vertical leg should carry about 24.5 MPa (22.5 bending + 2 axial). The app's colour scale tops out at 23.3 MPa, the 99th percentile.

Bugs these tests found and that are now fixed: 2D supports pinned the plate's free face; drags started several millimetres late.

## Known limits

- **Hitches while solving:** about 4.6 % of frames take three screen refreshes. Cause not found. Ruled out by measurement: length of GPU submissions, number of processor threads, memory allocation, interface processor time.
- **Integrated graphics:** drawing on the Intel chip takes about 8.3 ms a frame. Start with `--ui-integrated` to use it anyway.
- **One stalled walk-through:** an automatic run stopped getting frames once, around the time a screen was connected. It did not happen again.
- **Stress is on cubes** and marked PRELIMINARY. Peaks at corners, loads and supports are not exact until stage 3.
- **Convergence:** optimizations often reach the step limit and say "Stopped before converging".
- The native open/save windows and mouse drawing in the real window were not driven automatically; their code paths are tested without the window.
- Layout docking and floating panels are not built yet (stage 6).
- No fresh reviewer: the author reviewed this stage.

## Fonts

VCR OSD Mono is loaded from the user's own PC and is not in this repository, because its author published no licence text. VT323, Share Tech Mono and Noto Serif Display are under the SIL Open Font License; see `assets/fonts`.
