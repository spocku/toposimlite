# Stage 6 results: finish and version 1.0

Measured 2 December 2026 on an i5-13450HX with an RTX 5050 Laptop GPU, plugged in, Windows 11, window 1750 x 1025 pixels on the laptop's 165 Hz screen.

![The guided tour](../images/stage-6-tour.png)
![The Azure preset](../images/stage-6-azure.png)

## What works

- **Download:** one portable `toposimlite.exe` on GitHub Releases (themes and fonts are built in; settings go to `%APPDATA%\toposimlite`). The version shows in the status bar.
- **Automatic check on GitHub:** every push is formatted, linted, built and tested on GitHub's Windows machines. Those machines have no graphics card, so the tests that need one (the optimizer and its solver) run on this PC before each release.
- **Exports:** STL and OBJ (checked to be closed first), CSV (the last test's rows, warnings and curves in the chosen units, or the optimization's history) and a one-page HTML report with a picture of the window, the part, the material with its sources, the last run, the final shape, the last test, and every warning and assumption. It prints to PDF from any browser.
- **Guided tour:** nine steps from drawing to sharing; it opens once on first start, never blocks the app, and comes back from Help or F11.
- **Layout:** the side panels hide (View, Ctrl+L, Ctrl+K) and resize by dragging their inner edge; widths are remembered.
- **Themes:** theme files in `%APPDATA%\toposimlite\themes` reload within a second of saving. Effects moved into the View menu.
- **Specimen views:** the drawn part's supports and loads are no longer drawn over Charpy and Izod specimens.

## Checks

- 5 new automatic tests: OBJ numbering and millimetres, CSV units and quoting, base64 against the standard examples, report escaping and the embedded picture, tour step order. The finish walk-through wrote a real 546 KB report with its picture through the same code the menu uses.
- **Deliberate-bug check:** 5 bugs put in one at a time (base64 padding, report not escaped, OBJ numbered from zero, CSV curves left in metres, tour steps out of order); all 5 caught.
- 187 automatic tests in all, lint clean.
- Interface: 0 of 1,324 frames over 16 ms in the finish walk-through.

## Found and fixed

- egui's resizable panels shrank to the width of their content, which these panels paint around; they came out about 210 points wide. The panels keep fixed widths from the saved layout instead, with their own drag handle on the inner edge.
- Adding the View and Help menus pushed the Effects button off the top bar; it moved into View.

## Not done in this pass

The spec's stage 6 was larger than one pass. Not done:

- importing STL or OBJ parts;
- PDF through an embedded typesetter, ISO 128 drawings and DXF contours (the HTML report prints to PDF instead);
- docking and floating panels;
- a code-signed download (Windows SmartScreen warns once; the guide says what to do).

Carried over from earlier stages: a graphics-card impact engine, Charpy and Izod on the drawn part, support for older computers.
