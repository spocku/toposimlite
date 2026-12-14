//! Every command, once. Buttons, menus and shortcuts all use this list, so the interface can be
//! rearranged without touching what the commands do.
use eframe::egui::{Key, KeyboardShortcut, Modifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    New,
    Open,
    Save,
    SaveAs,
    Undo,
    Redo,
    Delete,
    Sketch,
    Model,
    Tests,
    RunTest,
    Analyze,
    Optimize,
    Verify,
    Pause,
    Stop,
    ExportStl,
    ViewIso,
    ViewFront,
    ViewSide,
    ViewTop,
    XRay,
    Section,
    Bend,
    Grid,
    NextTheme,
    ExportObj,
    ExportCsv,
    ExportReport,
    Tour,
    LeftPanel,
    RightPanel,
    Effects,
    ImportPart,
    ExportDxf,
    ExportDrawing,
    ExportPdf,
    LowPower,
    DeleteStudy,
}

pub struct Info {
    pub action: Action,
    /// Stable name, for settings files and scripts.
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub shortcut: KeyboardShortcut,
}

const fn info(
    action: Action,
    id: &'static str,
    label: &'static str,
    hint: &'static str,
    modifiers: Modifiers,
    key: Key,
) -> Info {
    Info {
        action,
        id,
        label,
        hint,
        shortcut: KeyboardShortcut::new(modifiers, key),
    }
}

const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers {
    alt: false,
    ctrl: false,
    shift: true,
    mac_cmd: false,
    command: true,
};

#[rustfmt::skip]
pub const ACTIONS: &[Info] = &[
    info(Action::New, "new", "New", "Start an empty project", CTRL, Key::N),
    info(Action::Open, "open", "Open...", "Open a project file", CTRL, Key::O),
    info(Action::SaveAs, "save-as", "Save as...", "Save to another file", CTRL_SHIFT, Key::S),
    info(Action::Save, "save", "Save", "Save the project", CTRL, Key::S),
    info(Action::Undo, "undo", "Undo", "Undo the last change", CTRL, Key::Z),
    info(Action::Redo, "redo", "Redo", "Do it again", CTRL, Key::Y),
    info(Action::Delete, "delete", "Delete", "Delete what is selected", NONE, Key::Delete),
    info(Action::Sketch, "sketch", "Sketch", "Draw the solid, supports and loads", NONE, Key::F1),
    info(Action::Model, "model", "3D", "See the part and the results", NONE, Key::F2),
    info(Action::Tests, "tests", "Tests", "Virtual tests: tension, compression, spin and more", NONE, Key::F3),
    info(Action::RunTest, "run-test", "Run test", "Run the chosen virtual test", CTRL, Key::T),
    info(Action::Analyze, "analyze", "Analyze", "Solve the solid part: stress, strain, load paths", NONE, Key::F5),
    info(Action::Optimize, "optimize", "Optimize", "Remove material that carries little load", NONE, Key::F6),
    info(Action::Verify, "verify", "Verify", "Smooth the shape and analyze it on a mesh that follows its surface", NONE, Key::F4),
    info(Action::Pause, "pause", "Pause", "Pause or continue", NONE, Key::F7),
    info(Action::Stop, "stop", "Stop", "Stop and keep the last result", NONE, Key::F8),
    info(Action::ExportStl, "export-stl", "Export STL...", "Save the shown solid for printing (mm)", CTRL, Key::E),
    info(Action::ViewIso, "view-iso", "Iso", "View from the corner", NONE, Key::Num1),
    info(Action::ViewFront, "view-front", "Front", "View from the front", NONE, Key::Num2),
    info(Action::ViewSide, "view-side", "Side", "View from the side", NONE, Key::Num3),
    info(Action::ViewTop, "view-top", "Top", "View from above", NONE, Key::Num4),
    info(Action::XRay, "x-ray", "X-ray", "See through the part", NONE, Key::X),
    info(Action::Section, "section", "Section", "Cut the view open", NONE, Key::C),
    info(Action::Bend, "bend", "Bend", "Show the bending, exaggerated", NONE, Key::B),
    info(Action::Grid, "grid", "Marks", "Show supports, loads and the outline", NONE, Key::G),
    info(Action::NextTheme, "next-theme", "Theme", "Next theme", NONE, Key::F9),
    info(Action::ExportObj, "export-obj", "Export OBJ...", "Save the shown solid as an OBJ mesh (mm)", CTRL_SHIFT, Key::E),
    info(Action::ExportCsv, "export-csv", "Export results (CSV)...", "Save the last test's or run's numbers as a table", CTRL_SHIFT, Key::C),
    info(Action::ExportReport, "export-report", "Report (HTML)...", "The project report as a web page: the part and the ticked studies (Report tab)", CTRL, Key::R),
    info(Action::Tour, "tour", "Show me around", "A short guided tour of the steps", NONE, Key::F11),
    info(Action::LeftPanel, "left-panel", "Left panel", "Show or hide the steps on the left", CTRL, Key::L),
    info(Action::RightPanel, "right-panel", "Right panel", "Show or hide the results on the right", CTRL, Key::K),
    info(Action::Effects, "effects", "Effects", "Turn screen effects on or off", NONE, Key::F10),
    info(Action::ImportPart, "import-part", "Import STL/OBJ...", "Bring in a part made elsewhere as the solid, a must-stay region or a hole", CTRL, Key::I),
    info(Action::ExportDxf, "export-dxf", "Export DXF outline...", "Cut the shown solid at mid-depth and save the outline for CAD or laser cutting (mm)", CTRL_SHIFT, Key::D),
    info(Action::ExportDrawing, "export-drawing", "Drawing (ISO 128, SVG)...", "Three first-angle views with hidden lines, overall dimensions and a title block", CTRL_SHIFT, Key::W),
    info(Action::ExportPdf, "export-pdf", "Report (PDF)...", "The project report as a PDF: the part and the ticked studies (Report tab)", CTRL_SHIFT, Key::R),
    info(Action::DeleteStudy, "delete-study", "Delete study...", "Take the study selected on the Report tab out of the project, after asking", CTRL_SHIFT, Key::Delete),
    info(Action::LowPower, "low-power", "Low power", "For older or integrated-graphics computers: smaller models, slower redraws, no effects", CTRL_SHIFT, Key::P),
];

pub fn get(action: Action) -> &'static Info {
    ACTIONS
        .iter()
        .find(|i| i.action == action)
        .expect("every action is listed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_shortcuts_are_unique() {
        for (i, a) in ACTIONS.iter().enumerate() {
            for b in &ACTIONS[i + 1..] {
                assert_ne!(a.id, b.id);
                assert_ne!(a.action, b.action);
                assert!(a.shortcut != b.shortcut, "{} {}", a.id, b.id);
            }
        }
    }

    #[test]
    fn every_action_is_listed() {
        // DeleteStudy is the last variant.
        assert_eq!(ACTIONS.len(), Action::DeleteStudy as usize + 1);
    }
}
