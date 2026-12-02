# Stage 7 results: reach (version 1.1)

![Charpy on the graphics card](../images/stage-7-charpy-on-the-card.png)
![A narrow window: the results panel as a drawer](../images/stage-7-narrow-window.png)
![An imported STL ring](../images/stage-7-imported-ring.png)
![The ISO 128 drawing sheet inside the PDF report](../images/stage-7-drawing-sheet.png)

Measured on the development laptop (NVIDIA RTX 5050 Laptop GPU, Intel RaptorLake-S Mobile
graphics, 16 processor threads) on 2 December 2026.

## What was asked, and what was done

| Asked | Done |
|---|---|
| Older and lower-power computers (a 7th-gen Core i5) | Runs on integrated graphics and, with no graphics driver, on Windows' software renderer. Low power mode, model limits from the adapter's memory and block size, a measured time per step. |
| A window that works at any size | From 640 x 480 up: panels shrink, then become drawers; the top bar folds into one menu; the interface scales with the window or by choice. |
| Docking and floating panels | Each panel docks left or right, floats as a window inside the app, or hides; dropping a floating panel at an edge docks it; the arrangement is saved. |
| Importing STL and OBJ | Binary and text STL, OBJ; surface checks; cells filled by a three-direction vote; Verify works on imported parts. |
| PDF through an embedded typesetter, ISO 128 drawings, DXF | Typst inside the app typesets the report; drawing sheets with three first-angle views; DXF outlines. |
| A graphics-card impact engine | Free fall, Charpy and Izod run on the card: 18 to 26 times faster with the same answers. |

## Older computers

No 7th-generation laptop was available. The stand-in is this laptop's integrated Intel graphics
(a 32-unit chip, the same class as an HD 620's 24 units) with two worker threads, which is what a
four-thread Core i5 gets.

| | Optimization step, 65,536 cells | 262,144 cells |
|---|---|---|
| RTX 5050, 1.0 | 0.139 s | 0.468 s |
| RTX 5050, 1.1 | 0.098 s | 0.341 s |
| Intel integrated, 1.0 code | 0.971 s | 4.08 s |
| Intel integrated, 1.1 | 0.810 s | 3.49 s |

- A 100-step optimization of a 65,000-cell part takes about 80 s on the integrated chip. An HD 620
  is probably about twice as slow again; the Detail line shows the real figure once a step has run.
- The coarse-level matrices were built one thread per element; they now use 64. That made the
  set-up 10 times faster on Intel (240 to 23 ms) and every step about 30 % faster on the RTX.
- The integrated chip and the software renderer give the same answers as the 64-bit reference
  (automatic tests on both).
- Launches that need more than 65,535 workgroups in a row (the most any adapter must allow;
  Intel allows no more) now wrap onto further rows. Before, a 4-million-cell mesh would have
  failed on Intel graphics.
- Whole design walk-through on the Intel chip with two threads: 0 slow frames while drawing,
  median frame 12 ms while solving.

What was tried and not kept: reading neighbours where they are used instead of holding all 27
(slower on Intel), and DX12 instead of Vulkan on Intel (2.6 times slower).

## Window sizes and panels

Walk-through at 640 x 480, 800 x 600, 1024 x 700 and 1366 x 768 with docked, drawer and floating
panels: every control reachable, no clipped buttons, 0 slow frames. At 1024 wide a toolbar button
was squeezed into one letter per line; buttons are now laid out by measured width.

## Import

- The sample ring (`assets/examples/ring.stl`, 3,072 triangles) imports, optimizes (40 steps,
  0.5 s each on the RTX at 72 cells) and verifies (final shape checked in 12.7 s).
- A cube fills exactly its share of cells; a sphere within 3 % of its volume; a hollow stays
  empty; with one triangle missing, the three-direction vote still fills the cube correctly.

## Drawings, DXF and PDF

- Drawing of the optimized ring: A4, 1:1, made in 0.08 s. On the clean ring seen along its axis,
  the visible outline is 377 mm long, the exact sum of the two circles, with nothing hidden.
- DXF: a block cut in the middle gives one closed rectangle with its corners at the right
  millimetres, checked by a strict reader written for the test.
- PDF: the ring report is 2 pages (report, then the A4 landscape drawing sheet), 616 kB, typeset
  in well under a second. Odd characters in names stay text.
- The download grew from 19.6 MB to 45.8 MB: Typst is most of it, even with libraries built for
  size. Fonts come from Windows, which saves another 10 MB.

## Impacts on the graphics card

| Test | 1.0, processor (16 threads) | 1.1, RTX 5050 |
|---|---|---|
| Free fall, 1 m | 6 s; 666 kN, 42 microseconds, 84 % rebound, 0.2 % unexplained | 0.8 s; 666 kN, 42 microseconds, 84 % rebound, 0.08 % unexplained |
| Charpy (with the coarser check) | 288 s; 26.6 J (33.0 J coarser), 9.6 kN, 2.8 % unexplained | 16.3 s; 26.2 J (31.5 J coarser), 9.6 kN, 3.0 % unexplained |
| Izod | 599 s; 5.4 J | 23.2 s; 5.4 J |
| Test to Failure | 27 s | 27.7 s (still on the processor) |

- One step of a 70,800-element block: 7.2 ms on 16 processor threads, 0.22 ms on the RTX (32
  times faster), 4.9 ms on the Intel chip (1.4 times faster than 16 threads; on a four-thread
  laptop the card wins by more). The software renderer is 4.6 times slower than the processor,
  so impacts never run on it.
- Checked against the processor engine on the same problems: a spinning part (no stress, radii
  kept), a bar hitting a wall (contact time within 2 %, rebound within 1 %, peak force within
  5 %), a slow pull (follows the flow curve within 6 %), and a notched bar pulled apart (breaks in
  the neck; external work within 2 %, energy balance no worse than the processor's).
- Side by side before anything breaks, the two engines agree to 4 digits in plastic strain;
  after breaking starts they drift apart, as any two runs of a fracture do.
- The card runs 32 steps at a time and the test's check sees every step from a log, so a run can
  go on up to 31 steps after the check says stop. That is under a microsecond of a Charpy swing.

## Checks

- 235 automatic tests pass on this laptop (37 core, 12 report, 110 solver, 23 tests, 53 app).
  GitHub's check runs formatting, lints and the 125 that need no graphics card.
- Deliberate bugs: 23 were put in one at a time (layout, power, import, mesh filling, DXF,
  drawing, PDF, dispatch and the GPU engine). All 23 are caught. On the first pass 3 were not:
  the memory cap (the test's memory was too large to make the cap bind), the rule that a
  triangle's neighbours do not hide its edge (no test had such a fold), and the GPU contact
  damping (the wall test's tolerances were loose). Each got a test that catches it. One planted
  "bug" changed nothing and was replaced by a real one.

## Not done, plainly

- **Test to Failure on the graphics card:** its grips change speed every step and it reads the
  grip force every step, which the batch log does not carry yet. It runs on the processor.
- **A real 7th-generation laptop** was not tested; the integrated-graphics stand-in is a newer,
  stronger chip of the same kind.
- **Floating panels** stay inside the app's window; they are not separate system windows.
- **Drawings** have overall dimensions only: no detail dimensions, sections or tolerances.
- **Supports and loads on imported parts** are boxes through the depth, as for drawn parts; they
  cannot yet be placed on a curved face.
- **The download** is 2.3 times bigger than 1.0 because of the typesetter.
