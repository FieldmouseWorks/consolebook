//! In-process Typst `World` backed solely by compiled-in assets and
//! in-memory JSON data — no host filesystem, network, or system fonts.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use anyhow::{Result, bail};
use time::OffsetDateTime;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::layout::{Abs, Frame, FrameItem};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::{PdfOptions, Timestamp};

const TEMPLATE_SOURCE: &str = include_str!("template.typ");

/// Output of one deterministic Typst PDF compilation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CompiledPdf {
    pub bytes: Vec<u8>,
    pub page_count: usize,
}

struct SharedTypst {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    /// Subset of `fonts` whose families are used by `template.typ` for
    /// prose and monospace values (`Libertinus Serif` and `DejaVu Sans Mono`).
    template_fonts: Vec<Font>,
    main_id: FileId,
    data_id: FileId,
    main_source: Source,
}

static SHARED: LazyLock<SharedTypst> = LazyLock::new(|| {
    let mut book = FontBook::new();
    let mut fonts = Vec::new();
    let mut template_fonts = Vec::new();
    for raw in typst_assets::fonts() {
        let buffer = Bytes::new(raw);
        for font in Font::iter(buffer) {
            let info = font.info().clone();
            let family = info.family.to_ascii_lowercase();
            if family == "libertinus serif" || family == "dejavu sans mono" {
                template_fonts.push(font.clone());
            }
            book.push(info);
            fonts.push(font);
        }
    }
    let main_id = FileId::new(RootedPath::new(
        VirtualRoot::Project,
        VirtualPath::new("/main.typ").expect("static virtual path"),
    ));
    let data_id = FileId::new(RootedPath::new(
        VirtualRoot::Project,
        VirtualPath::new("/data.json").expect("static virtual path"),
    ));
    let main_source = Source::new(main_id, TEMPLATE_SOURCE.to_owned());
    SharedTypst {
        library: LazyHash::new(Library::default()),
        book: LazyHash::new(book),
        fonts,
        template_fonts,
        main_id,
        data_id,
        main_source,
    }
});

/// Evicts Typst's process-global `comemo` caches on drop (success or error) so
/// distinct record contents never accumulate across requests or offline batches.
struct ComemoEvictGuard;

impl Drop for ComemoEvictGuard {
    fn drop(&mut self) {
        typst::comemo::evict(0);
    }
}

struct RecordWorld {
    data: Bytes,
    today: Datetime,
}

impl World for RecordWorld {
    fn library(&self) -> &LazyHash<Library> {
        &SHARED.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &SHARED.book
    }

    fn main(&self) -> FileId {
        SHARED.main_id
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == SHARED.main_id {
            Ok(SHARED.main_source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == SHARED.data_id {
            Ok(self.data.clone())
        } else if id == SHARED.main_id {
            Ok(Bytes::from_string(TEMPLATE_SOURCE))
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        SHARED.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        Some(self.today)
    }
}

/// Returns every distinct printable scalar value in `texts` that is absent from
/// the template's bundled fonts (`Libertinus Serif` and `DejaVu Sans Mono`).
///
/// Failing closed on uncovered characters prevents silently rendering missing-
/// glyph placeholders (`□□□`) in an official record presentation.
pub(super) fn find_uncovered_chars<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<char> {
    let mut missing = BTreeSet::new();
    for text in texts {
        for ch in text.chars() {
            if ch.is_whitespace() || ch.is_control() || is_format_char(ch) {
                continue;
            }
            if !SHARED
                .template_fonts
                .iter()
                .any(|font| font.info().coverage.contains(u32::from(ch)))
            {
                missing.insert(ch);
            }
        }
    }
    missing.into_iter().collect()
}

fn is_format_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{00AD}' // soft hyphen
            | '\u{200B}'..='\u{200F}' // zero-width & directional marks
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
    )
}

fn datetime_from_unix(unix_seconds: i64) -> Result<Datetime> {
    let dt = OffsetDateTime::from_unix_timestamp(unix_seconds)
        .map_err(|err| anyhow::anyhow!("invalid unix timestamp {unix_seconds}: {err}"))?;
    let month = u8::from(dt.month());
    Datetime::from_ymd_hms(
        dt.year(),
        month,
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second(),
    )
    .ok_or_else(|| anyhow::anyhow!("out-of-range PDF datetime for timestamp {unix_seconds}"))
}

/// Compiles the built-in Typst template with `data_json` into deterministic
/// tagged PDF bytes pinned to `finalized_at` and `ident`.
pub(super) fn compile_pdf(
    data_json: Vec<u8>,
    finalized_at: i64,
    ident: &str,
) -> Result<CompiledPdf> {
    let _evict = ComemoEvictGuard;
    let dt = datetime_from_unix(finalized_at)?;
    let world = RecordWorld {
        data: Bytes::new(data_json),
        today: dt,
    };

    let compiled = typst::compile::<PagedDocument>(&world);
    let document = compiled.output.map_err(|errors| {
        let summary = errors
            .into_iter()
            .map(|diag| diag.message.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        anyhow::anyhow!("typst compilation failed: {summary}")
    })?;
    if !compiled.warnings.is_empty() {
        let summary = compiled
            .warnings
            .into_iter()
            .map(|diag| diag.message.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        bail!("typst compilation emitted warnings: {summary}");
    }

    let page_count = document.pages().len();
    check_horizontal_bounds(&document)?;
    let options = PdfOptions {
        ident: Smart::Custom(ident.to_owned()),
        creator: Smart::Custom(Some(format!("Consolebook {}", crate::VERSION))),
        timestamp: Some(Timestamp::new_utc(dt)),
        tagged: true,
        ..PdfOptions::default()
    };

    let bytes = typst_pdf::pdf(&document, &options).map_err(|errors| {
        let summary = errors
            .into_iter()
            .map(|diag| diag.message.to_string())
            .collect::<Vec<_>>()
            .join("; ");
        anyhow::anyhow!("typst PDF export failed: {summary}")
    })?;

    if !bytes.starts_with(b"%PDF-") {
        bail!("typst PDF exporter produced non-PDF output");
    }
    Ok(CompiledPdf { bytes, page_count })
}

/// Fails closed if any laid-out text run extends beyond the page width or
/// overlaps an adjacent text run on the same line (catching grid/table cell
/// collisions even when Typst inlines cells into a wider parent frame).
fn check_horizontal_bounds(document: &PagedDocument) -> Result<()> {
    let tolerance = Abs::pt(1.0);
    for (idx, page) in document.pages().iter().enumerate() {
        let page_number = idx + 1;
        let page_width = page.frame.width();
        let mut boxes = Vec::new();
        collect_text_boxes(&page.frame, Abs::zero(), Abs::zero(), &mut boxes);
        for &(x1, x2, _, _) in &boxes {
            if x2 > page_width + tolerance {
                bail!(
                    "rendered PDF text on page {page_number} overflows page width ({:.1}pt > {:.1}pt)",
                    x2.to_pt(),
                    page_width.to_pt()
                );
            }
            if x1 < -tolerance {
                bail!(
                    "rendered PDF text on page {page_number} extends past left edge ({:.1}pt)",
                    x1.to_pt()
                );
            }
        }
        for i in 0..boxes.len() {
            let (ax1, ax2, ay, a_size) = boxes[i];
            for &(bx1, bx2, by, b_size) in &boxes[i + 1..] {
                let same_line = (ay - by).abs() < a_size.min(b_size) * 0.5;
                let x_overlap = ax1 < bx2 - tolerance && bx1 < ax2 - tolerance;
                if same_line && x_overlap {
                    bail!(
                        "rendered PDF text runs overlap on page {page_number} (y={:.1}pt vs {:.1}pt, x=[{:.1}..{:.1}] vs [{:.1}..{:.1}])",
                        ay.to_pt(),
                        by.to_pt(),
                        ax1.to_pt(),
                        ax2.to_pt(),
                        bx1.to_pt(),
                        bx2.to_pt()
                    );
                }
            }
        }
    }
    Ok(())
}

fn collect_text_boxes(
    frame: &Frame,
    origin_x: Abs,
    origin_y: Abs,
    out: &mut Vec<(Abs, Abs, Abs, Abs)>,
) {
    for (pos, item) in frame.items() {
        let x = origin_x + pos.x;
        let y = origin_y + pos.y;
        match item {
            FrameItem::Group(group) => {
                collect_text_boxes(&group.frame, x, y, out);
            }
            FrameItem::Text(text) => {
                let width = text.width();
                if width <= Abs::zero() {
                    continue;
                }
                out.push((x, x + width, y, text.size));
            }
            _ => {}
        }
    }
}
