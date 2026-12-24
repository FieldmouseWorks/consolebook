//! In-process Typst `World` backed solely by compiled-in assets and
//! in-memory JSON data — no host filesystem, network, or system fonts.

use std::sync::LazyLock;

use anyhow::{Result, bail};
use time::OffsetDateTime;
use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration, Smart};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::{PdfOptions, Timestamp};

const TEMPLATE_SOURCE: &str = include_str!("template.typ");

struct SharedTypst {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    main_id: FileId,
    data_id: FileId,
    main_source: Source,
}

static SHARED: LazyLock<SharedTypst> = LazyLock::new(|| {
    let mut book = FontBook::new();
    let mut fonts = Vec::new();
    for raw in typst_assets::fonts() {
        let buffer = Bytes::new(raw);
        for font in Font::iter(buffer) {
            book.push(font.info().clone());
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
        main_id,
        data_id,
        main_source,
    }
});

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
pub(super) fn compile_pdf(data_json: Vec<u8>, finalized_at: i64, ident: &str) -> Result<Vec<u8>> {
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
    Ok(bytes)
}
