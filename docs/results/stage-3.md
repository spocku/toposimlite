# Stage 3 results: bone-like structures, real limits, final-shape analysis

Measured 2 December 2026 on an i5-13450HX with an RTX 5050 Laptop GPU, plugged in, Windows 11, other apps open, window 1750 x 1025 pixels on the laptop's 165 Hz screen.

![Bone-like cantilever](../images/stage-3-bone.png)
![Final-shape check of an L-bracket](../images/stage-3-final-shape.png)
![Lightest part under a stress limit](../images/stage-3-lightest.png)

## What works

- **Limits that are kept or reported:** material amount, stress (away from supports and loads), local fill for bone-like parts, and no steep overhangs for printing without supports. Every limit is shown with its value and "ok" or how far it is missed.
- **Goals:** stiffest part for the material kept, or lightest part under a stress limit.
- **Honest ending:** **Converged** only when sharpening is finished, every limit is met (within 1 %, material within 0.1 %) and the shape has stopped changing. **No design found** when a limit is missed and has stopped improving. Anything else is **Stopped**, with each missed limit named.
- **Thin-strut check:** strut thickness measured on the result; a warning under four cells.
- **Verify:** the result is smoothed into a surface that keeps its volume, filled with curved 10-node tetrahedra and analysed in 64-bit. A coarse and a fine mesh give an error estimate; sharp inward corners are listed and flagged when their stress keeps growing with a finer mesh. The STL comes from this surface.
- **Fonts:** every preset uses VCR OSD Mono for all text when it is on the PC, VT323 otherwise.

## How optimizations end

Every example with every kind of optimization, 300-step limit, sharpening on (`topo-bench converge`):

| Example | Stiffest | Bone-like | No overhangs | Stress limit | Lightest |
|---|---|---|---|---|---|
| 3D cantilever | Converged, 76 steps, 8 s | Converged, 95, 10 s | Converged, 82, 8 s | Converged, 82, 14 s | **Stopped** at 300, 169 s (stress limit met) |
| 3D L-bracket | Converged, 69, 23 s | Converged, 91, 51 s | Converged, 78, 30 s | Converged, 78, 42 s | Converged, 227, 281 s |
| 3D torque arm | Converged, 68, 25 s | Converged, 106, 131 s | Converged, 86, 41 s | Converged, 67, 42 s | Converged, 248, 383 s |
| 2D MBB beam | Converged, 86, 11 s | Converged, 256, 85 s | Converged, 198, 28 s | Converged, 80, 15 s | Converged, 207, 117 s |
| 2D bridge | Converged, 81, 10 s | Converged, 195, 49 s | Converged, 220, 33 s | Converged, 77, 14 s | Converged, 138, 61 s |

24 of 25 converged; stage 2 usually stopped at the step limit. Lightest-part runs are slow: 1 to 6.5 minutes.

## Speed

| Measure | Result | Target |
|---|---|---|
| Optimization step, 524,288 cells (`topo-bench 40`) | 0.74 s median early, 0.61 s later; worst 0.98 s | 1 s: **met** |
| Frame while idle | 6.0 ms median; none over 16 ms in 3,666 frames on the main walk-through | 6 ms (screen limit): **met** |
| Frame while optimizing | 6.0 ms median; 1.5 % (bone walk) to 5.1 % (main walk) of frames over 16 ms | **Median met; not stutter-free** |
| Interface processor work while Verify runs | 3.4 ms median, but up to 35 ms; 26 of about 6,800 frames over 16 ms | 16 ms: **not met during Verify** |
| Verify | 8 s (L-bracket, 227k elements) to 36-43 s (bone-like part) | none set |

Verify runs in 64-bit on the processor and competes with the interface for cores, which explains the slow frames while it runs. Giving it fewer threads is the likely fix.

## Correctness checks

168 automatic tests in this release (28 core, 91 solver, 31 app, 18 for stage 4 groundwork). New in this stage, among others: gradients of the density chain, stress and local-fill limits against finite differences; the MMA update; limits kept or reported as missed; an impossible limit reported as "No design found"; meshes closed with positive volumes and matching faces between neighbours; a sphere's volume converging; strut thickness; beam theory and reactions on the curved mesh; the textbook peak stress factor 2.51 at a hole in a plate (within 6 %); a sharp inward corner flagged and growing, with outward edges not flagged.

**Deliberate-bug check:** 11 bugs were put into the stage 3 code one at a time. The tests first caught only 6. The 5 they missed: a run called converged while still missing a limit; neighbouring cells splitting a shared face differently; outward edges flagged as sharp corners; the multigrid's smoothing removed (still right, just 2.5 times slower); and edge middles moved onto a far-away surface. New tests now catch all 11.

## Known limits

- **Thin skins:** bone-like parts tend to grow a skin one cell thick around a porous inside. It keeps the fill limit, but the app warns that struts under four cells have unreliable stress, and Verify shows high peaks there (224 MPa against 64 MPa on cubes in the walk-through). Use more detail or a larger smallest member.
- **Lightest part** can be slow and the 3D cantilever case stopped at the step limit.
- **Hitches while solving** remain, as in stage 2.
- **Self-intersection** of the exported surface is not tested directly; it is the outside of a mesh with positive volumes and matching faces, which leaves only places where the solid touches itself along an edge. Those are counted but do not block export.
- **Verify takes time:** 8 s for the L-bracket, 36 to 43 s for the bone-like part, and the interface stutters a little meanwhile.
- **Small windows:** at about 1125 x 750 pixels the side panels squeeze the 3D view to a sliver. Movable panels are planned for stage 6.
- **Display changes:** in one walk-through the window shrank part way, and a USB virtual display was connected; in stage 2 one stalled around a screen change. Cause not found.
- Stage 4 solver work (plastic flow, buckling, fatigue, crack growth) is in the code with tests but is not in the app yet.
- No fresh reviewer: the author reviewed this stage.
