# Changelog

## 1.2.0 (3 December 2026)

- Stage 8: Test to Failure on the graphics card (17 times faster, same results); Charpy and Izod on the drawn part as well as the standard bar; supports and loads on faces of imported parts, picked in the Sketch tab; drawing sheets with section A-A, hatching, the cutting plane and hole dimensions; panels that open in their own windows.

## 1.1.0 (2 December 2026)

- Stage 7: runs on integrated graphics and older laptops (adapter fallback down to Windows' software renderer, Low power mode, model limits from the memory, a measured time per step), any window size from 640 x 480 (panels shrink, then become drawers; the interface scales), panels that dock left or right or float, STL and OBJ import, DXF outlines, ISO 128 drawing sheets, PDF reports typeset with Typst inside the app, and impact tests (free fall, Charpy, Izod) on the graphics card. Optimization steps about 30 % faster on the dedicated card.

## 1.0.0 (2 December 2026)

- Stage 6: portable download, GitHub check on every push, OBJ, CSV and HTML report exports, a guided tour, hideable and resizable side panels, theme files that reload while running, version in the status bar.
- Stage 5: impact engine and four tests: free fall, Charpy (ISO 148), Izod (ISO 180) and Test to Failure, each with an energy balance that marks unusable runs.
- Stage 4: Tests tab with tension, compression, suspended, rotation, buckling, fatigue and fracture prediction on the drawn or optimized part; plots; warnings where a result goes past the model or the data. Nonlinear tests about 40 % faster. Verify no longer makes the interface stutter. The blue preset is now Azure.
- Stage 3: bone-like infill, stress limits, lightest part under a stress limit, prints without supports, honest convergence status, strut thickness check, and Verify: the smooth final shape analysed on a curved tetrahedral mesh with an error estimate and sharp-corner warnings. Every preset uses VCR OSD Mono.
- Stage 2: design app with sketch pad, materials, loads, stress, load paths, optimization, STL, projects and four themes (two CRT).

- Stage 1: GPU multigrid solver, 64-bit reference solver, optimizer, minimal 3D viewport and benchmark.
- MIT licence; repository made public.
- Project design, roadmap and repository structure.
