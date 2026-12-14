//! PDF documents typeset by Typst, built into the program. The report's words and numbers
//! become a small Typst document; the window picture and the drawing go in as files beside
//! it. Fonts come from Windows (Arial, Consolas), so the program carries none of its own.
use std::collections::HashMap;
use std::sync::OnceLock;
use typst::diag::{FileError, FileResult};
use typst::foundations::Duration;
use typst::foundations::{Bytes, Datetime};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;

/// Rows of a report section: label, value, note.
pub type Rows = Vec<(String, String, String)>;

/// What a PDF report holds.
pub struct Report<'a> {
    pub title: &'a str,
    pub version: &'a str,
    pub sections: &'a [(String, Rows)],
    pub notes: &'a [String],
    /// A PNG picture of the window.
    pub picture: Option<&'a [u8]>,
    /// A drawing sheet (SVG) and its size in millimetres, placed on its own page.
    pub drawing: Option<(&'a str, [f64; 2])>,
}

const FONT_FILES: [&str; 5] = [
    "arial.ttf",
    "arialbd.ttf",
    "ariali.ttf",
    "consola.ttf",
    "consolab.ttf",
];

/// Fonts read once from the Windows font folder.
fn fonts() -> &'static Vec<Font> {
    static FONTS: OnceLock<Vec<Font>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        let dir = std::path::Path::new(&dir).join("Fonts");
        FONT_FILES
            .iter()
            .filter_map(|f| std::fs::read(dir.join(f)).ok())
            .flat_map(|data| {
                let bytes = Bytes::new(data);
                Font::iter(bytes).collect::<Vec<_>>()
            })
            .collect()
    })
}

struct Doc {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    main: FileId,
    files: HashMap<FileId, Bytes>,
    source: Source,
}

fn file_id(path: &str) -> FileId {
    RootedPath::new(
        VirtualRoot::Project,
        VirtualPath::new(path).expect("a plain file name"),
    )
    .intern()
}

impl World for Doc {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }
    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }
    fn main(&self) -> FileId {
        self.main
    }
    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            Ok(self.source.clone())
        } else {
            Err(FileError::AccessDenied)
        }
    }
    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main {
            return Ok(Bytes::from_string(self.source.text().to_string()));
        }
        self.files.get(&id).cloned().ok_or(FileError::AccessDenied)
    }
    fn font(&self, index: usize) -> Option<Font> {
        fonts().get(index).cloned()
    }
    fn today(&self, _: Option<Duration>) -> Option<Datetime> {
        None
    }
}

/// A Typst string literal.
pub(crate) fn lit(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The Typst document for a report.
pub fn source(r: &Report) -> String {
    let mut s = String::new();
    s += &format!(
        "#set document(title: {}, author: \"toposimlite\")\n",
        lit(r.title)
    );
    s += "#set page(paper: \"a4\", margin: (x: 18mm, y: 16mm), footer: context align(right, text(8pt, counter(page).display(\"1 / 1\", both: true))))\n";
    s += "#set text(font: (\"Arial\", \"Consolas\"), size: 9.5pt, lang: \"en\")\n";
    s += "#show heading.where(level: 2): it => block(above: 1.4em, below: 0.6em, stroke: (bottom: 0.5pt + gray), inset: (bottom: 3pt), width: 100%, it)\n";
    s += &format!("#heading(level: 1, {})\n", lit(r.title));
    s += &format!(
        "#text(fill: luma(80), {})\n\n",
        lit(&format!(
            "Made with toposimlite {}. These are estimates for study, not certification.",
            r.version
        ))
    );
    if r.picture.is_some() {
        s += "#figure(image(\"picture.png\", width: 100%), caption: [The app when the report was made.])\n";
    }
    for (name, rows) in r.sections {
        s += &format!("#heading(level: 2, {})\n", lit(name));
        s += "#table(columns: (auto, auto, 1fr), stroke: none, inset: (x: 4pt, y: 2.5pt), fill: (_, y) => if calc.odd(y) { luma(245) },\n";
        for (l, v, n) in rows {
            s += &format!(
                "  {}, text(font: \"Consolas\", {}), text(fill: luma(90), size: 8.5pt, {}),\n",
                lit(l),
                lit(v),
                lit(n)
            );
        }
        s += ")\n";
    }
    if !r.notes.is_empty() {
        s += "#heading(level: 2, \"Warnings and assumptions\")\n";
        for n in r.notes {
            s += &format!("- #text(fill: rgb(\"#884444\"), {})\n", lit(n));
        }
    }
    if let Some((_, [w, h])) = r.drawing {
        s += &format!(
            "#page(width: {w}mm, height: {h}mm, margin: 0pt, footer: none)[#image(\"drawing.svg\", width: 100%)]\n"
        );
    }
    s
}

/// Typesets a report into PDF bytes.
pub fn report_pdf(r: &Report) -> Result<Vec<u8>, String> {
    pdf_bytes(&typeset(r)?)
}

fn typeset(r: &Report) -> Result<PagedDocument, String> {
    let mut files = HashMap::new();
    if let Some(p) = r.picture {
        files.insert("/picture.png".to_string(), p.to_vec());
    }
    if let Some((svg, _)) = r.drawing {
        files.insert("/drawing.svg".to_string(), svg.as_bytes().to_vec());
    }
    typeset_source(source(r), files)
}

/// Typesets Typst source with the given virtual files (path such as "/picture.png" to bytes).
pub(crate) fn typeset_source(
    text: String,
    files: HashMap<String, Vec<u8>>,
) -> Result<PagedDocument, String> {
    if fonts().is_empty() {
        return Err("No fonts found in the Windows font folder (Arial, Consolas).".into());
    }
    let main = file_id("/main.typ");
    let files = files
        .into_iter()
        .map(|(k, v)| (file_id(&k), Bytes::new(v)))
        .collect();
    let doc = Doc {
        library: LazyHash::new(Library::default()),
        book: LazyHash::new(FontBook::from_fonts(fonts().iter())),
        main,
        files,
        source: Source::new(main, text),
    };
    typst::compile::<PagedDocument>(&doc)
        .output
        .map_err(|errors| {
            let first: Vec<String> = errors
                .iter()
                .take(3)
                .map(|e| e.message.to_string())
                .collect();
            format!("The report could not be typeset: {}", first.join("; "))
        })
}

/// PDF bytes of a typeset document.
pub(crate) fn pdf_bytes(typeset: &PagedDocument) -> Result<Vec<u8>, String> {
    typst_pdf::pdf(typeset, &typst_pdf::PdfOptions::default()).map_err(|errors| {
        let first: Vec<String> = errors
            .iter()
            .take(3)
            .map(|e| e.message.to_string())
            .collect();
        format!("The PDF could not be written: {}", first.join("; "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sections() -> Vec<(String, Rows)> {
        vec![(
            "Design".to_string(),
            vec![
                ("Size".into(), "100 x 50 x 20 mm".into(), "".into()),
                (
                    "Quote \" and \\ slash".into(),
                    "#not code".into(),
                    "$5 [x]".into(),
                ),
            ],
        )]
    }

    #[test]
    fn a_report_becomes_a_pdf_and_odd_text_stays_text() {
        let s = sections();
        let notes = vec!["Peak stress is at a sharp corner.".to_string()];
        let r = Report {
            title: "Bracket \"A\"",
            version: "1.1.0",
            sections: &s,
            notes: &notes,
            picture: None,
            drawing: None,
        };
        let src = source(&r);
        assert!(src.contains(r#""Quote \" and \\ slash""#), "{src}");
        let pdf = report_pdf(&r).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.len() > 2000);
    }

    #[test]
    fn the_drawing_gets_its_own_page() {
        let (p, t) = crate::dxf::tests::block([0.0; 3], [0.04, 0.02, 0.01]);
        let d = crate::drawing::drawing(&p, &t, &Default::default());
        let s = sections();
        let with = Report {
            title: "Block",
            version: "1.1.0",
            sections: &s,
            notes: &[],
            picture: None,
            drawing: Some((&d.svg, d.sheet)),
        };
        let without = Report {
            drawing: None,
            ..with
        };
        let (a, b) = (typeset(&with).unwrap(), typeset(&without).unwrap());
        assert_eq!(a.pages().len(), b.pages().len() + 1);
        // The drawing page has the sheet's size: A4 landscape.
        let size = a.pages().last().unwrap().frame.size();
        assert!((size.x.to_mm() - 297.0).abs() < 0.01 && (size.y.to_mm() - 210.0).abs() < 0.01);
        assert!(report_pdf(&with).unwrap().starts_with(b"%PDF-"));
    }

    #[test]
    fn a_picture_is_embedded() {
        // A 64 x 64 PNG of noise, which compresses poorly: the PDF grows by several kB.
        let mut png = vec![];
        {
            let mut e = png_encoder(&mut png);
            let noise: Vec<u8> = (0..64 * 64 * 4u32)
                .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
                .collect();
            e.write_image_data(&noise).unwrap();
        }
        let s = sections();
        let r = Report {
            title: "Picture",
            version: "1.1.0",
            sections: &s,
            notes: &[],
            picture: Some(&png),
            drawing: None,
        };
        let with = report_pdf(&r).unwrap().len();
        let without = report_pdf(&Report { picture: None, ..r }).unwrap().len();
        assert!(with > without + 4_000, "{with} vs {without}");
    }

    fn png_encoder(out: &mut Vec<u8>) -> png::Writer<&mut Vec<u8>> {
        let mut e = png::Encoder::new(out, 64, 64);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap()
    }
}
