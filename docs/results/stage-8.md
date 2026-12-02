# Stage 8 results: the rest (version 1.2)

![Section A-A with the hole dimensioned](../images/stage-8-section-sheet.png)
![Support and load on faces of an imported ring](../images/stage-8-face-supports.png)
![The results panel in its own window](../images/stage-8-panel-window.png)
![Charpy on a drawn bar](../images/stage-8-charpy-drawn-part.png)

Measured on the development laptop (NVIDIA RTX 5050 Laptop GPU, 16 processor threads),
2 to 3 December 2026.

## What was asked, and what was done

Everything 1.1 listed as not done:

| Not done in 1.1 | Now |
|---|---|
| Test to Failure on the graphics card | Runs on the card: 1.6 s instead of 27.7 s, same results |
| Charpy and Izod on the drawn part | A Specimen choice: the ISO bar or the drawn part on the same machine |
| Supports and loads on curved faces of imported parts | Picked in the Sketch tab: the smooth face around the clicked point |
| Detail dimensions and sections on drawings | Section A-A with hatching and the cutting plane; round holes dimensioned |
| Panels as separate system windows | A Window place: the panel gets its own window, which can go to another screen |

## Test to Failure on the graphics card

The test reads the grip force and movement every step and checks the energies while it pulls,
and its grips speed up over a ramp. Both engines now do all three themselves.

| | 1.1, processor | 1.2, RTX 5050 |
|---|---|---|
| Time | 27.7 s | 1.6 s |
| Highest load | 1.887 MN | 1.887 MN |
| Movement at the highest load | 16.91 mm | 16.90 mm |
| Energy to break | 30.06 kJ | 30.19 kJ |

On a notched bar pulled the same way on both engines: peak grip force 25,582 N on the processor
and 25,580 N on the card; the same movement, kinetic share and time to break.

## Charpy and Izod on the drawn part

- The drawn part rests on two anvils 40/55 of its length apart (the ISO 148 ratio) and is struck
  in the middle, or (Izod) is clamped over the low half of its length and struck 0.55 of the free
  length above the clamp (the ISO 180 ratio). You choose the length axis and the strike direction.
- A drawn 55 x 10 x 10 mm aluminium bar, the ISO bar's size without its notch: Charpy absorbed
  33.2 J (34.4 J on the coarser mesh, 3.5 % apart) against the notched standard
  bar's 26.2 J, in 9.2 s on the card. Izod on the same bar: 4.4 J, valid, with a 6 % energy
  warning because a short clamped bar bends hard.

## Faces of imported parts

- A support or load can take "On a face of the imported part": click the part in the Sketch tab
  and it takes the smooth face around that point. The face stops at edges sharper than an angle
  (30 degrees by default) and, for smooth parts, at a chosen turn from the clicked direction.
- On a test cylinder the side is one face (64 triangles) and the ends are not; a 50 degree limit
  keeps 9 of the 32 facets. A support on the side holds only points within about a cell of it.
- On the sample ring: a support on the left of the outer rim and a load on the right, both picked
  as faces within 40 degrees; analysed with no warnings.

## Drawings

- Section A-A through the middle of the depth beside the side view, hatched at 45 degrees with the
  hatching kept out of holes, and the cutting plane drawn on the top view (chain line, wide ends,
  arrows and letters).
- Round holes in the cut get centre lines, a diameter and their centre's distances from the left
  and bottom edges. The sample ring: a 44 mm hole centred 38 mm from both edges, as it is.
- Layout: the sheet now holds four views, so a part may get a smaller scale or an A3 sheet.

## Panel windows

- A panel can open in its own window (Window button). The first time it opens beside the main
  window's corner, so on the same screen; after that where it was left. Closing it docks the panel
  back. Checked: the Results panel in its own window on screen 1, the main view using the room.
- The screenshot runner now watches every window of the app, so a test window on screen 2 stops
  the run.

## Checks

- 245 automatic tests pass on this laptop (39 core, 15 report, 111 solver, 27 tests, 53 app);
  GitHub's check runs the 134 that need no graphics card.
- Deliberate bugs: 15 were put in one at a time (grip ramp on both engines, grip force, logged
  energy, anvil span, Izod clamp, strike direction, face picking, section, hatching, hole
  finding, panel windows). All 15 are caught. On the first pass 2 were not: a round part's own
  outline taken as a hole (the test's outline was not round), and a panel in its own window still
  taking room in the main one (only the shrinking of the other panel showed it). Both got tests.

## Not done, plainly

- Supports and loads on faces are picked from the front (the Sketch tab looks along z); a face
  only visible from the back has to be picked through the part's front.
- Drawings dimension round holes only; slots, steps and other features keep overall dimensions.
- The section is the cut face only, not the edges behind it.
- Charpy and Izod on the drawn part use the part's bounding box to place the machine; a part
  whose ends do not rest flat may touch the anvils at a corner.
