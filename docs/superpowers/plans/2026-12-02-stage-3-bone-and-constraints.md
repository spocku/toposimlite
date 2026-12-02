# Stage 3: bone-like structures, real limits, final-shape analysis

**Goal:** optimize with limits that are enforced, make bone-like parts, and check the final shape on a mesh that follows its surface.

## Rulings (made while the user was away)

- **Density chain:** cone filter, tanh projection, 45-degree filter (Langelaar 2017). Every link has an exact transpose.
- **Update:** OC for stiffness with one volume limit. MMA (Svanberg 1987, dual solved by projected Newton) for everything else.
- **Stress:** cell-centre von Mises, relaxed by `rho^0.5`, P-norm (P = 8) rescaled each step so the limit applies to the true maximum (Le et al. 2010). Cells within a shown distance of supports and loads are not checked; the screen says so.
- **Bone-like:** local volume limit (Wu et al. 2018) with the same rescaling. Pore size is the diameter of the neighbourhood; must-stay cells are not counted.
- **Converged** means: last projection level, all limits within 1 % (volume 0.1 %), and either no density changed by more than 0.01 or the goal moved under 0.1 % in ten steps. **Infeasible** means a limit is missed by more than 1 % and has stopped improving. Anything else that ends is **Stopped**, with every missed limit named.
- **Strut check:** thickness measured on the result by an exact distance transform; warn under four cells.
- **Final shape:** level set = smoothed density and the drawn geometry's true distance, cut by a body-centred lattice with snapping (Labelle and Shewchuk 2007). Threshold chosen so volume is kept. The exported surface is that mesh's boundary.
- **Final analysis:** straight-sided 10-node tetrahedra, 64-bit CG with a vertex-mesh and smoothed-aggregation multigrid preconditioner on the processor. Two meshes give the error estimate; sharp inward edges are listed, and marked when the stress there keeps growing.

## Tasks

- [x] 1 `core`: body loads (gravity, spin), file format 2, distance of the drawn shape
- [x] 2 `solver`: MMA, density chain, stress and local volume with finite-difference tests
- [x] 3 `solver`: optimizer with continuation, limit status, infeasible reporting, thickness
- [x] 4 `solver`: lattice mesh, surface check (self-intersection: see notes)
- [x] 5 `solver`: sparse matrices, multigrid, T10 analysis, error estimate, corner flags
- [x] 6 `app`: limits, bone-like, Verify, pictures
- [x] 7 Break the code on purpose, results, documents, merge, tag

## Execution notes

- Deliberate-bug check: 11 bugs put in one at a time. The first round missed 5 (a settled run over a limit called converged; quad splits that disagree between neighbours; outward edges flagged as sharp corners; unsmoothed multigrid; edge middles moved to a far surface). New tests now catch all 11.
- Fonts: on request, every preset now uses VCR OSD Mono for all text (VT323 when it is not on the PC).
- Started early and kept out of this stage: stage 4 solver work (plastic flow, buckling, fatigue, crack growth, test rigs) is in the code with its own tests, but the app does not show it yet.
- Self-intersection is not tested directly. The exported surface is the outside of a tetrahedral mesh whose pieces all have positive volume and whose shared faces match (now tested), which leaves only places where the solid touches itself along an edge. Those are counted but do not block export.
