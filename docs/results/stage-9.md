# Stage 9 results: the 3D workbench (version 2.0)

![A bracket made from features, analysed](../images/stage-9-stress.png)
![Sketch with dimensions and relations](../images/stage-9-sketch.png)
![A force along a picked edge, turned 30 degrees into the face](../images/stage-9-load-at-an-angle.png)
![Charpy playing back, held at the striker's highest force](../images/stage-9-charpy.png)
![Report tab: the project's studies, ticked for the report](../images/stage-9-report.png)
![Home screen](../images/stage-9-home.png)

Measured on the development laptop (NVIDIA RTX 5050 Laptop GPU, 16 processor threads),
14 December 2026. Release build.

## What was asked, and what was done

| Asked | Now |
|---|---|
| A layout like professional CAD | Menu bar, Command bar with seven tabs, Feature tree that becomes Properties, view toolbar, view cube, triad, status bar, light Workbench theme |
| Model a real part in 3D | Sketches with dimensions, relations and an under / fully / over defined status; extrude, cut, revolve, sweep, loft, fillet, chamfer, shell, hole, patterns, mirror, planes; edit, suppress, reorder and delete in the tree |
| Loads anywhere, any direction | Fixtures and loads picked on faces, edges and points in the 3D view from any side; a force along a picked edge, tilted, or normal to a picked face |
| Results like a professional package | Blue-to-red fringe plot, smooth or banded, legend with the yield strength, probe |
| Watch the tests | Tests play back in the view with the rig drawn; statics tests are labelled as a load ramp |
| Graphs while running | Optimization objective and volume per step; test curves drawn as the run goes, with the played moment marked |
| Library and reports | Home screen with recent work; each project keeps its studies; a report holds only the ticked ones |
| Examples | Three parts made from features: Bracket with holes, Flanged shaft, Shelled box |

## Rebuild times

A model rebuild solves every sketch, evaluates the feature tree as a distance field and meshes
it by dual contouring at 160 cells along the longest side. Times from the `topo-cad` tests,
run one at a time (`cargo test --release -p topo-cad -- --test-threads=1 --nocapture`), three
runs each:

| Model | Triangles | Rebuild |
|---|---|---|
| 40 x 20 x 10 mm box (sketch and extrude) | 89 600 | 62-66 ms |
| Bar with a pattern of 50 holes | | 57-60 ms |
| Bracket with holes (L extrude, fillet, two holes) | 120 976 | 154-163 ms |
| Flanged shaft (revolve, counterbored hole, circular pattern of 6) | 149 620 | 158-171 ms |
| Shelled box (extrude, shell open at the top) | 177 376 | 177-182 ms |

The examples' volumes are within 0.2 % of the values worked out by hand from their dimensions
(the test allows 3 %): bracket 23.83 cm3, shaft 61.46 cm3, box 32.08 cm3.

## The walk

`toposimlite --shots <folder> --walk workbench` opens the home screen, starts a part, sketches a
60 x 40 mm rectangle, extrudes it 20 mm, fillets a side edge, fixes the left face, pushes on the
back face along its top edge turned 30 degrees into the face (800 N), analyses it, opens the
Bracket with holes example and analyses it, runs Charpy on the 3D cantilever in aluminium 6061-T6
and holds the playback at the striker's highest force, optimizes with the live graph showing,
and ends on the Report tab. In the final run every step saved its picture and none timed out.

Frame times from the walk's own log (time between frames, half a second after each step
starts). The walk was run four times; the pictures are from run 3. Run 4 was made after the
rebuild fix, with the window on the laptop screen.

| Run | Idle frames, median / 99 % / worst | Solving frames, median / 99 % / worst |
|---|---|---|
| 1 | 6.07 / 9.80 / 628 ms (68 777 frames) | 5.98 / 8.10 / 865 ms (3 539 frames) |
| 2 | 6.07 / 10.55 / 591 ms (2 988 frames) | 5.96 / 8.08 / 329 ms (3 731 frames) |
| 3 | 12.00 / 15.30 / 555 ms (1 846 frames) | 11.31 / 14.96 / 319 ms (2 324 frames) |
| 4 | 6.07 / 9.52 / 594 ms (2 989 frames) | 5.97 / 8.17 / 876 ms (3 710 frames) |

- Run 1 counts 65 000 extra idle frames because the bracket step waited until its time limit
  (the result was cleared by the first rebuild; see below). Run 3's medians are about twice runs 1 and 2's; its window opened at a different
  size and scale (1280 x 800 pictures instead of 1602 x 1002), so it was most likely on a
  different screen with a slower refresh. The processor time per frame was 0.7-2.3 ms median
  in every step of every run.
- The worst frames come from the first step (the home screen, 5 frames of 540-590 ms while the
  window, fonts and graphics start) and from opening the bracket example (one frame of
  510-876 ms). Every other step's worst frame was under 35 ms.
- Charpy ran in 15.6-16.8 s; absorbed energy 26.2 J, 31.5 J on the coarser mesh (16.8 %
  change), unexplained energy 3.0 %, valid. The GPU was not shared during these runs.
- Analysis of the bracket example (80 cells): one solve of 1.56-1.82 s; peak von Mises
  40.4 MPa under 500 N, safety factor 6.19 against the A36 yield strength. These are stresses
  on cubes, marked PRELIMINARY in the app; Verify was not run in the walk.

## Found and fixed in this task

- Opening a project with a model rebuilds it, and that first rebuild used to count as a change
  to the design, so a result asked for before it finished was cleared ("The design changed, so
  the old results were cleared"). The first rebuild of a part opened with its solid already
  made now only refreshes the view; the design and its revision stay as they were. The test
  `opening_a_built_part_keeps_its_revision` checks it, and the walk's bracket step now presses
  Analyze the moment the example opens (run 4 below: the result was kept).
- A study's picture is taken from the 3D view without its tools for three frames; the walk now
  waits for it, so its pictures keep the legend and the view tools.

## Download size

`cargo build --profile dist -p toposimlite` makes `toposimlite.exe` of 48 683 520 bytes
(48.7 MB). The ordinary release build is 62 833 664 bytes.

## Not measured

- Rebuild times inside the app while editing (the walk does not log them separately).
- Integrated graphics and the software renderer were not tried for 2.0.
