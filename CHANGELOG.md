# Changelog

## 2.0.0 (14 December 2026)

- Stage 9, the 3D workbench. Parts are now modelled in 3D: sketches on the Front, Top or Right plane, an offset plane or a flat face, with dimensions, relations and an under / fully / over defined status; extrudes and cuts (blind, through all, mid-plane, draft), revolves, sweeps, lofts, fillets and chamfers, shells, holes (simple, counterbore, countersink), linear and circular patterns, mirrors and reference planes, all kept in a Feature tree where each can be edited, suppressed, reordered or deleted and the part rebuilds.
- New layout: menu bar, Command bar with tabs, Feature tree that turns into Properties while a feature is edited, view toolbar, view cube and a status bar; a home screen with New, Open, Examples and Recent work; the light Workbench theme (the four older themes stay).
- Fixtures (fixed, roller, pin) and loads (force, pressure, torque, point mass, gravity, spin) are picked on faces, edges and points of the part in the 3D view from any side; a force can point along a picked edge or face normal, tilted by an angle.
- Results as a blue-to-red fringe plot, smooth or banded, with a probe that reads the value under the pointer.
- Tests play back in the view with play, pause, scrub and speed; statics tests are labelled as a load ramp; graphs draw while a test or an optimization runs.
- Each project keeps a history of the analyses and tests actually run; a report (PDF or HTML) holds only the studies you tick.
- Three new examples made from features: Bracket with holes, Flanged shaft, Shelled box.
- Project files are version 3; files from 1.x still open.
- The new dark Amber theme is the default for new installs: the CRT colours with the system font and no screen effects, every text colour at 4.5:1 contrast or more. Saved theme choices are kept; View > Theme lists all six.
- Interface polish: graph titles, drop-downs and the status bar cut long text with "..." and show it whole on hover; graph line names sit outside the plotted lines; the legend's top band reads "≥" when the scale stops below the peak; view cube names fit their faces; plain menu names, equal panel buttons, a keyboard focus ring on toolbar buttons and readable disabled labels.
- CREDITS.md, a generated list of library licences, and privacy, warranty and affiliation notes.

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
