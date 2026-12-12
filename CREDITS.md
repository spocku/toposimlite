# Credits

TopoSimLite is made by spocku and released under the [MIT licence](LICENSE). It stands on other people's work, listed here.

## Fonts

The three fonts in `assets/fonts` are bundled with the app and licensed under the SIL Open Font License 1.1.

| Font | Used for | Copyright | Licence file |
|---|---|---|---|
| VT323 | CRT themes | The VT323 Project Authors | `assets/fonts/VT323-OFL.txt` |
| Share Tech Mono | Monospaced text | Carrois Type Design, Ralph du Carrois | `assets/fonts/ShareTechMono-OFL.txt` |
| Noto Serif Display (Condensed ExtraBold) | Headings | Google Inc. | `assets/fonts/NotoSerifDisplay-OFL.txt` |

Reports typeset to PDF use Arial and Consolas from the Windows font folder when they are present. These are not distributed with TopoSimLite.

The egui toolkit also carries its own default fonts; their licences are listed in [THIRD-PARTY.md](THIRD-PARTY.md).

## Icons

All icons and pictograms are drawn in code and belong to this project. No icon set is bundled.

## Material data

Every material value in the app names its source in the app and in `crates/core/materials/*.json`. In summary, the values come from:

- ASM and ASTM data sheets for 6061-T6 aluminium and A36 steel (strength, toughness, elongation)
- A supplier data sheet for annealed Ti-6Al-4V (grade 5)
- Published Johnson-Cook fits for hot-rolled A36, 6061 and Ti-6Al-4V (Seidt 2005, Akram et al. 2019, and a dry-cutting experiments database, arXiv 2209.04197)
- Brammer et al. 2013 for extruded 6061-T6
- Barsom's fatigue-crack growth fit for ferritic-pearlitic steels, as tabulated in Norton, Machine Design
- A published table of human bone properties (PLoS ONE, PMC3909231) for cortical bone toughness
- Typical handbook values for PLA and other entries, marked as such

Check your own supplier's data before relying on any value. Results are study-grade estimates.

## Main libraries

| Library | What it does | Licence |
|---|---|---|
| egui and eframe | Interface and window | MIT or Apache-2.0 |
| wgpu | Graphics card compute and drawing | MIT or Apache-2.0 |
| Typst | PDF report typesetting | Apache-2.0 |
| rayon | Multi-threaded solver loops | MIT or Apache-2.0 |
| serde | Saving and loading | MIT or Apache-2.0 |
| rfd | File open and save dialogs | MIT |

The full list of crates, with versions, licences and repositories, is in [THIRD-PARTY.md](THIRD-PARTY.md). Regenerate it with `powershell -ExecutionPolicy Bypass -File tools/licences.ps1`.
