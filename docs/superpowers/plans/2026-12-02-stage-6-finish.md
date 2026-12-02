# Stage 6: finish

**Goal:** friends download one program and open it; results leave the app in useful forms; a first-time user is shown around; the layout and themes can be adjusted without code.

**Spec:** `docs/superpowers/specs/2026-12-01-toposimlite-design.md` (Interface, Exports, Built to change, GitHub and sharing, Build order item 6).

## Rulings (made while the user was away)

The spec's stage 6 is larger than one pass. Done in this order, most useful first; anything not reached is listed in the results as not done.

1. **Download:** a GitHub Release with one portable `toposimlite.exe` (themes and fonts are built in), built and tested on this PC first. A GitHub Actions check builds every push and runs the tests that need no graphics card (the build machines have none); the GPU tests run here before each release. Unsigned: the guide says what Windows SmartScreen shows and never tells anyone to turn protection off.
2. **Exports:** OBJ (surface), CSV (every result row and curve of the last analysis or test), and a report as a self-contained HTML page (title, design, material with sources, results, warnings, pictures). The spec's PDF through an embedded typesetter, drawings to ISO 128 and DXF contours are not done in this pass; HTML prints to PDF from any browser.
3. **STL import:** a closed STL becomes a must-stay or design region on the grid (cells whose centres are inside), so an outside part can be optimized or tested. Open or inconsistent meshes are refused with the reason.
4. **Tutorial:** a short guided tour that points at each step (draw, material, loads, analyze, optimize, verify, test), can be replayed from the Help menu, and never blocks the app.
5. **Layout:** side panels can be hidden and resized; the sizes are remembered. Full docking and floating panels are not done in this pass.
6. **Themes:** theme files in the settings folder reload when they change, while the app runs.

## Tasks

- [x] 1 Release build, version shown in the app, CI workflow, release workflow, getting-started download section
- [x] 2 OBJ, CSV and HTML report exports with tests
- [ ] 3 STL import with tests (not done in this pass)
- [x] 4 Tutorial
- [x] 5 Panel hide/resize, remembered
- [x] 6 Theme hot reload
- [x] 7 Bug check, walk-through, results, merge, tag, release `v1.0.0`

## Execution notes

- egui's resizable panels shrink to their content; the side panels use fixed widths from the saved layout with their own drag handle instead.
- STL import, the PDF typesetter, ISO 128 drawings, DXF and docking are not done; they are on the roadmap.
