# Stage 1: Solver Proof Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Prove, with measurements on the RTX 5050, that a native GPU solver can do accurate 3D topology optimization without stalling the interface.

**Architecture:** A 64-bit CPU solver is the trusted reference. A matrix-free GPU solver uses 32-bit multigrid-preconditioned CG inside a 64-bit residual-correction loop on the CPU. The optimizer runs on a worker thread and publishes snapshots to a small egui/wgpu viewport.

**Tech Stack:** Rust stable, wgpu, bytemuck, pollster, eframe (egui, wgpu backend), rayon.

**Spec:** `docs/superpowers/specs/2026-12-01-toposimlite-design.md`

## Global Constraints

- Target for now is the user's PC; compute must explicitly select the RTX, not the Intel GPU.
- 500,000 elements in under 1 s per step, one load case. UI 6 ms median frame, no UI-thread task above 16 ms. Cancel within 250 ms.
- Targets are measured and reported honestly, including failures.
- A run reports converged, stopped or infeasible; unconverged solves are never shown as results.
- `core` and `solver` never depend on `app`. No network access at run time.
- Stage 1 covers 3D compliance only. 2D and constraints come in stages 2 and 3.

## Files

- `Cargo.toml`: workspace; release profile with thin LTO
- `crates/core/src/{lib,grid,problem,material}.rs`: grid numbering, loads, supports, presets
- `crates/solver/src/{lib,element,cpu,filter,oc,optimize}.rs`: reference and optimizer
- `crates/solver/src/gpu/{mod,context,mgcg}.rs`, `gpu/shaders.wgsl`: GPU solver
- `crates/bench/src/main.rs`: measurement command writing `docs/results/stage-1.md`
- `crates/app/src/main.rs`: minimal viewport

Node index is `i + (nx+1)*(j + (ny+1)*k)`; element index is `i + nx*(j + ny*k)`; dof is `3*node + axis`. Lengths m, forces N, stress Pa.

## Review Focus

- No supports, or supports that allow rigid motion: refuse with a clear error, not NaN.
- Zero total load: refuse before solving.
- Grid dimension not divisible by 8: coarsen as far as possible and still converge.
- Very high stiffness contrast (void 1e-9): converge or report failure, never silently stop.
- RTX absent or GPU out of memory: a readable error naming the cause.

### Task 1: Core model and H8 element

**Produces:** `Grid{nx,ny,nz,h}`, `Problem{grid,e0,nu,fixed:Vec<bool>,force:Vec<f64>}`, `Problem::validate()->Result<(),ProblemError>`, `Problem::cantilever(Grid)`, `h8_stiffness(nu,h)->[[f64;24];24]` for unit modulus.

- [x] Tests: matrix symmetric to 1e-12 relative; six rigid motions give zero force; six constant-strain fields give energy `0.5*eps:D:eps*h^3` to 1e-10; `validate` rejects no support, one fixed point (three pinned dofs only), and zero load.
- [x] See them fail, implement with 2x2x2 Gauss points, see them pass, commit.

### Task 2: CPU reference solver

**Produces:** `trait LinearSolver { fn solve(&mut self,&Problem,&[f64] /*elem modulus*/,&mut [f64] /*u*/,SolveOpts)->Result<SolveReport,SolveError>; }`, `SolveReport{iterations,rel_residual}`, `CpuSolver`.

- [x] Tests: uniaxial patch test exact to 1e-8; slender cantilever tip deflection tends to Timoshenko as the mesh refines (under 3% at finest); iteration cap returns `SolveError::NotConverged`, not `Ok`.
- [x] Implement f64 Jacobi-PCG with rayon slabs, pass, commit.

### Task 3: Filter, SIMP and OC

**Produces:** `DensityFilter::new(Grid,radius)`, `.apply`, `.transpose`; `compliance_and_gradient`; `oc_update(x,dc,dv,target)->Vec<f64>`.

- [x] Tests: constant density is unchanged; `<Ax,y> == <x,A'y>` to 1e-12; finite differences agree with the complete gradient to 1e-4 relative on every element of a 6x4x3 problem; filtered volume after OC is within 1e-4 of target.
- [x] Implement only a density filter (no second sensitivity filter), pass, commit.

### Task 4: GPU multigrid CG

**Produces:** `GpuContext::new()->Result<_,GpuError>` requiring a discrete adapter, `adapter_name()`, `GpuSolver: LinearSolver`.

- Geometric multigrid, trilinear transfer, element-modulus averaging on coarse levels, damped Jacobi or Chebyshev smoothing, up to four levels.
- Node-based gather stencil over eight elements, so no atomics.
- Outer loop: compute `r=f-Ku` in f64 on CPU; solve the correction on GPU in f32; repeat until relative residual is at most 1e-6.

- [x] Tests: GPU `Kx` matches CPU to 1e-5 for random fields; displacement matches CPU to 1e-5 for uniform and 1e-9-contrast densities; works on 12x10x7; cancellation flag returns within 250 ms; selected adapter is discrete.
- [x] Implement, pass, commit.

### Task 5: Optimization run

**Produces:** `Optimizer::spawn(Problem,Settings,Box<dyn LinearSolver+Send>)->RunHandle`; `RunHandle::{latest()->Option<Arc<Snapshot>>,pause,cancel}`; `RunState::{Running,Converged,Stopped,Failed(String)}`.

- [x] Tests: cantilever volume within 1e-4; final compliance below the uniform start; CPU and GPU final compliance within 0.1%; failed solve becomes `Failed`.
- [x] Implement, pass, commit.

### Task 6: Minimal viewport

Window with Run, Pause, Reset, resolution choice, orbit camera, density threshold, iteration/volume/compliance/residual readout and frame-time readout. Elements above threshold are drawn as instanced cubes; instance data is prepared off the UI thread.

- [x] Build, launch, capture a screenshot while solving, check it, commit.

### Task 7: Measure and decide

- [x] Run 64x32x32, 128x64x32 and 128x64x64 (524,288 elements), ten steps each after one warm-up, at uniform and evolved density. Record median and worst step time, iterations, true f64 residual, GPU name, GPU memory, UI frame median and worst.
- [x] Write `docs/results/stage-1.md` with pass or fail for each target. Update README, ROADMAP and CHANGELOG to match. Run `cargo fmt --check`, `cargo clippy -D warnings` and all tests; commit and push.

## Execution notes

- The first CPU code was drafted while the compiler was still installing, so its tests were proven afterwards by deliberately breaking the code instead of being watched to fail first.
- Coarse multigrid levels store Galerkin element matrices instead of averaging the modulus, for robustness at 1e-9 contrast.
- Final review was done by the author, not a fresh reviewer.
- No branch protection or automatic builds yet.
