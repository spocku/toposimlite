# Stage 7: reach (version 1.1)

The user asked (2 December 2026) for the remaining roadmap items, done without waiting for approval:

1. Older and lower-power computers. Target: a 7th-generation Core i5 laptop (4 threads, Intel HD 620
   integrated graphics, 8 GB shared memory). It must open, draw, analyse and optimize; heavy work may
   be slower but must not crash or hang the window.
2. A window that works at any size: from a small laptop window to a 4K full screen.
3. Docking and floating panels.
4. Importing STL and OBJ parts.
5. PDF through an embedded typesetter, ISO 128 drawings and DXF contours.
6. A graphics-card version of the impact engine.

## Tasks

- [x] 1 Low-power support
  - Ask the adapter for its own limits and fit buffers and workgroups to them, never assume a
    dedicated card's limits.
  - Pick a default fineness from the adapter (integrated, discrete, software) and the memory it has.
  - Fall back to a software adapter (WARP) when no graphics card works, with a clear banner.
  - A "Low power" switch: fewer threads, lower frame rate when idle, no effects, coarser previews.
  - Tests: limits fitting, fineness choice, running the solver with the downlevel limits wgpu
    guarantees on any adapter.
- [x] 2 Window at any size
  - Side panels collapse automatically below a width, become overlays on very narrow windows, the
    toolbar wraps, scale follows the screen's pixel density, and the minimum window size is set.
  - Every panel scrolls instead of cutting off.
  - Test: layout rules for a range of window sizes; walk-through screenshots at 800x600, 1280x720,
    1920x1080.
- [x] 3 Docking and floating panels
  - Each side panel can be popped out to a floating window inside the app, moved, resized and docked
    back on the left or right edge. The arrangement is saved.
- [x] 4 STL and OBJ import
  - Binary and text STL, OBJ (triangles and polygons, negative indices). Checks: closed, consistent,
    size. Fills the design space by an inside test (ray parity with three directions voted) at the
    current fineness; scales to fit; units chosen on import.
  - Tests: cube and sphere fill fractions, a hole stays empty, broken files give a clear error.
- [x] 5 DXF, ISO 128 drawings, PDF
  - DXF R12 contours of the final shape cut at a height (and the outline of a 2D plate).
  - An ISO 128 drawing sheet: first-angle projection (ISO 5456-2) front, top and side views, visible
    lines continuous wide, hidden lines dashed narrow, title block (ISO 7200 fields), A4 or A3 frame,
    overall dimensions (ISO 129-1). Output as SVG and inside the PDF.
  - PDF report through an embedded typesetter (Typst), with the picture, tables and the drawing.
  - Tests: DXF opens with a strict reader written for the test, view projection of a known block,
    PDF starts with %PDF and contains the pages.
- [ ] 6 Graphics-card impact engine
  - The explicit engine's element step, nodal gather, contact and erosion as compute shaders, with
    the CPU engine kept as the reference and the fallback.
  - Tests: same answers as the CPU engine within a tolerance on the bar-on-wall and neck tests;
    energy balance; speed measured.
- [ ] 7 Bug checks, docs, release 1.1

## Rulings

(Decisions made without the user, written down as they come.)

- Floating panels are windows inside the app, not separate system windows: they cannot land on
  another screen, and they work the same with any graphics driver.
- Low power turns on by itself for integrated or software graphics or four or fewer processor
  threads; the user's own choice (View > Low power) wins after that.
- No integrated chip of the target's age was available. The measurements use this laptop's
  Intel RaptorLake-S Mobile graphics (a 32-unit chip, the same class as HD 620's 24 units) with
  2 worker threads; the software renderer covers a computer with no working driver.
- A shader variant that read neighbours where used (instead of holding all 27) was slower on
  Intel and was not kept; dropping the mask read on inputs was 10 % faster but would weaken a
  guarantee the tests check, so it was not kept either.
- Imported parts are stored in the project file as 32-bit numbers in base64 (a third of the
  size of writing them out). The depth field Verify needs is built once per part, 160 samples
  across, exact within three samples of the surface.
- Supports and loads on an imported part use the same boxes as drawn parts, which reach
  through the whole depth unless their own depth is set. Placing them on a curved 3D face
  directly is not done.
- First-angle symbol: the search for the ISO 5456-2 figure found two blogs that disagree. It
  follows from the method: the view from the left is drawn on the right, and that view shows two
  full circles only when the cone's small end faces left. So: cone narrow end left, circles right.
- PDF fonts come from Windows (Arial, Consolas) rather than being built in, to keep the download
  smaller. Typst still makes the download 45.8 MB (1.0 was 19.6 MB), with a `dist` build profile
  that optimises libraries for size and keeps graphics, interface and threading at full speed.
- Hidden lines ignore triangles within two steps of the edge itself; a faceted curved surface
  otherwise hides its own outline. Checked on the sample ring: 377 mm of outline, none hidden.
