# Stage 1 results: solver proof

Measured 2 December 2026 on an i5-13450HX with an RTX 5050 Laptop GPU (8 GB), plugged in, Windows 11, other apps open. Cantilever, 30 % volume, one load case.

![Viewport while solving 524,288 elements](../images/stage-1.png)

## Against the targets

| Target | Result | Verdict |
|---|---|---|
| 524,288 elements under 1 s per step | Median 0.82 s in steps 2-11 and 0.62 s in steps 31-40. Worst early step 1.05 s | **Met on the median; missed by 5 % on the slowest early step** |
| Solve error at most 1e-6, checked in 64-bit | Worst 4.5e-7 in the benchmark; 6.8e-7 was the highest seen in the app | **Met** |
| 6 ms median frame while solving | 6.06 ms on the laptop's 165 Hz screen, which is that screen's full speed | **Met** (display limit) |
| No UI work above 16 ms | Worst UI CPU work 7.0 ms | **Met** on the laptop screen |
| Cancel within 250 ms | Passes as a test on 262,144 elements once the mesh is set up | **Met**; cancelling during first setup was not measured |

On the laptop screen 10 of 6,473 frames took longer than 16 ms (worst 59 ms).

## Step time by mesh (40 steps)

| Mesh | Elements | Steps 2-11, median | Steps 31-40, median | Worst of those |
|---|---|---|---|---|
| 64 x 32 x 32 | 65,536 | 0.133 s | 0.121 s | 0.167 s |
| 128 x 64 x 32 | 262,144 | 0.444 s | 0.358 s | 0.571 s |
| 128 x 64 x 64 | 524,288 | 0.823 s | 0.618 s | 1.050 s |

Step 1 also builds the GPU programs and is not included.

## Correctness checks

33 automatic tests pass, including: patch test, beam against Timoshenko theory (under 3 %), every gradient entry against finite differences (1e-4), GPU against 64-bit CPU displacements (1e-5) for solid, odd-sized and 1e-9-contrast meshes, and GPU against CPU optimization (0.1 %).

Eight deliberate breaks were made to the CPU code: seven were caught. The eighth was harmless to solves and is now covered by a GPU comparison.

## Known limits

- **External monitor on the RTX:** during solves about 5-7 % of frames were late at 100 Hz. Windows shares the RTX between the desktop and the solver. The cause is inferred, not proven, and it is not fixed.
- **Other GPU use slows solving:** in-app steps were between 0.6 s and over 3 s in some uncontrolled runs while the PC was in use.
- **Convergence:** the 65,536-element case had not converged after 200 steps (compliance 1.857e-3 J). The app says "Stopped before converging". Projection and continuation in stage 3 should help.
- **Memory:** the app held about 1.2 GB of committed memory at 524,288 elements. Solver graphics memory peaked about 522 MiB above idle (other apps were open, so this is approximate).
- Only a 3D cantilever. No stress, drawing, materials or export yet.

## Decision

Keep Rust + wgpu. Continue to stage 2.
