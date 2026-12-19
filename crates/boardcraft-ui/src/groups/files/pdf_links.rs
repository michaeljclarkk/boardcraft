//! Clickable link regions from a page's `/Annots` dictionary.
//!
//! The pinned `craft-pdf` reader exposes no annotation model, but a link
//! annotation is plain PDF data: a `/Subtype /Link` dictionary with a `/Rect` in
//! default user space and either a `/A` URI action or an internal `/Dest`. This
//! module reads exactly that, so the preview keeps one PDF parser: the page
//! geometry, the transform into the rendered frame and the URL policy all come
//! from `craft-pdf`/`hayro-syntax` rather than a second content-stream reader.
//!
//! Rectangles are normalized to the page's rendered area (0..1) in the same
//! space as the search glyphs, so zoom, fit and the viewer's extra rotation move
//! a link with the picture it belongs to.

use craft_pdf::interpret::TransformExt;
use craft_pdf::syntax::{
    object::{Array, Dict, MaybeRef, Name, Object, Rect as PdfRect, String as PdfString},
    page::{Page, Pages},
};
use kurbo::{Affine, Point, Rect};

const ANNOTS: &str = "Annots";
const SUBTYPE: &str = "Subtype";
const RECT: &str = "Rect";
const ACTION: &str = "A";
const ACTION_TYPE: &str = "S";
const URI: &str = "URI";

/// One clickable link region on a page, in the page's rendered space (0..1).
/// The viewer's extra rotation is applied when the region is painted, exactly as
/// it is for search glyphs, so a link follows fit, zoom and rotation.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PdfLink {
    pub rect: Rect,
    pub target: PdfTarget,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum PdfTarget {
    External(String),
    Page(usize),
}

/// Every safe link on one page, in document order. Malformed annotations are
/// skipped one at a time: a bad rectangle must not hide the rest of the page.
pub(super) fn extract_pdf_links(page: &Page<'_>, pages: &Pages<'_>) -> Vec<PdfLink> {
    let (width, height) = page.render_dimensions();
    if !(width.is_finite() && height.is_finite() && width > 0. && height > 0.) {
        return Vec::new();
    }
    let Some(annots) = page.raw().get::<Array<'_>>(ANNOTS) else {
        return Vec::new();
    };
    let transform = page.initial_transform(true).to_kurbo();
    let mut links = Vec::new();
    for annot in annots.iter::<Dict<'_>>() {
        if annot.get::<Name<'_>>(SUBTYPE).as_ref().map(Name::as_str) != Some("Link") {
            continue;
        }
        let Some(rect) = annot.get::<PdfRect>(RECT) else {
            continue;
        };
        let Some(target) = link_target(&annot, pages) else {
            continue;
        };
        let Some(rect) = normalize_rect(transform, rect, width, height) else {
            continue;
        };
        links.push(PdfLink { rect, target });
    }
    links
}

fn link_target(annot: &Dict<'_>, pages: &Pages<'_>) -> Option<PdfTarget> {
    let dest = if let Some(action) = annot.get::<Dict<'_>>(ACTION) {
        match action.get::<Name<'_>>(ACTION_TYPE)?.as_str() {
            "URI" => {
                let uri = action.get::<PdfString<'_>>(URI)?;
                let url = pdf_uri(uri.as_bytes())?;
                return craft_pdf::safe_url(&url).then_some(PdfTarget::External(url));
            }
            "GoTo" => action.get::<Object<'_>>("D")?,
            _ => return None,
        }
    } else {
        annot.get::<Object<'_>>("Dest")?
    };
    let destination = match dest {
        Object::Array(array) => array,
        Object::Name(name) => named_destination(pages, name.as_str().as_bytes())?,
        Object::String(name) => named_destination(pages, name.as_bytes())?,
        _ => return None,
    };
    let mut parts = destination.raw_iter();
    // A jump back to the page containing this annotation is valid. Resolve
    // from the document root so it isn't treated as a cyclic child object.
    let MaybeRef::Ref(reference) = parts.next()? else {
        return None;
    };
    let target = pages.xref().get::<Dict<'_>>(reference.into())?;
    let MaybeRef::NotRef(Object::Name(kind)) = parts.next()? else {
        return None;
    };
    if !matches!(
        kind.as_str(),
        "XYZ" | "Fit" | "FitH" | "FitV" | "FitR" | "FitB" | "FitBH" | "FitBV"
    ) {
        return None;
    }
    pages
        .iter()
        // Unencrypted objects may have no object number in their reader
        // context. Match the actual dictionary slice in this PDF, including
        // when distinct pages happen to contain byte-identical dictionaries.
        .position(|page| std::ptr::eq(page.raw().data(), target.data()))
        .map(PdfTarget::Page)
}

fn named_destination<'a>(pages: &Pages<'a>, name: &[u8]) -> Option<Array<'a>> {
    let xref = pages.xref();
    let catalog = xref.get::<Dict<'_>>(xref.root_id())?;
    let array = |value| match value {
        Object::Array(a) => Some(a),
        Object::Dict(d) => d.get::<Array<'_>>("D"),
        _ => None,
    };
    if let Some(value) = catalog
        .get::<Dict<'_>>("Dests")
        .and_then(|d| d.get::<Object<'_>>(name))
    {
        return array(value);
    }
    let root = catalog.get::<Dict<'_>>("Names")?.get::<Dict<'_>>("Dests")?;
    // Bound traversal for corrupt name trees with cycles or repeated children.
    let mut nodes = vec![root];
    let mut seen = std::collections::HashSet::new();
    for _ in 0..4096 {
        let node = nodes.pop()?;
        if !seen.insert(node.data().as_ptr()) {
            continue;
        }
        if let Some(entries) = node.get::<Array<'_>>("Names") {
            let mut pairs = entries.iter::<Object<'_>>();
            while let (Some(key), Some(value)) = (pairs.next(), pairs.next()) {
                if matches!(key, Object::String(key) if key.as_bytes() == name) {
                    return array(value);
                }
            }
        }
        if let Some(kids) = node.get::<Array<'_>>("Kids") {
            nodes.extend(kids.iter::<Dict<'_>>().take(4096 - nodes.len()));
        }
    }
    None
}
/// Decode a PDF text string: UTF-16BE with a byte-order mark, UTF-8 with one, or
/// the single-byte code page URLs are written in. Trimming follows the PDF
/// reader, which ignores whitespace around a target.
fn pdf_uri(bytes: &[u8]) -> Option<String> {
    let text = if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16(&units).ok()?
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8(rest.to_vec()).ok()?
    } else {
        // PDFDocEncoding is ASCII-compatible; every byte maps into Latin-1.
        bytes.iter().map(|&byte| byte as char).collect()
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Map a default-user-space rectangle through the page's initial transform and
/// normalize it to the rendered frame, clipped to what the page actually shows.
fn normalize_rect(transform: Affine, rect: PdfRect, width: f32, height: f32) -> Option<Rect> {
    let corners = [
        (rect.x0, rect.y0),
        (rect.x1, rect.y0),
        (rect.x1, rect.y1),
        (rect.x0, rect.y1),
    ];
    let mut bounds: Option<Rect> = None;
    for (x, y) in corners {
        let corner = transform * Point::new(x, y);
        if !(corner.x.is_finite() && corner.y.is_finite()) {
            return None;
        }
        let point = Rect::new(corner.x, corner.y, corner.x, corner.y);
        bounds = Some(bounds.map_or(point, |bounds| bounds.union(point)));
    }
    let (width, height) = (f64::from(width), f64::from(height));
    let frame = Rect::new(0., 0., width, height);
    let clipped = bounds?.intersect(frame);
    if clipped.width() <= 0. || clipped.height() <= 0. {
        return None;
    }
    Some(Rect::new(
        clipped.x0 / width,
        clipped.y0 / height,
        clipped.x1 / width,
        clipped.y1 / height,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_pdf::syntax::Pdf;

    const PDF_LINKS: &[u8] = concat!(
        "%PDF-1.7\n",
        "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n",
        "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n",
        "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R",
        " /Annots [5 0 R 6 0 R 7 0 R 8 0 R] >> endobj\n",
        "4 0 obj << /Length 26 >> stream\n",
        "BT /F1 12 Tf 10 10 Td (x) Tj ET\n",
        "endstream endobj\n",
        // A normal web link in the lower-left quadrant.
        "5 0 obj << /Type /Annot /Subtype /Link /Rect [30 20 150 60]",
        " /A << /S /URI /URI (https://example.com/gpo) >> >> endobj\n",
        // A refused scheme, which must never become clickable.
        "6 0 obj << /Type /Annot /Subtype /Link /Rect [30 80 150 120]",
        " /A << /S /URI /URI (javascript:alert\\(1\\)) >> >> endobj\n",
        // An internal jump stays in the viewer.
        "7 0 obj << /Type /Annot /Subtype /Link /Rect [30 140 150 180]",
        " /Dest [3 0 R /Fit] >> endobj\n",
        // Not a link annotation at all.
        "8 0 obj << /Type /Annot /Subtype /Text /Rect [200 20 260 60] /Contents (note) >> endobj\n",
        "trailer << /Root 1 0 R >>\n",
        "%%EOF\n",
    )
    .as_bytes();

    #[test]
    fn pdf_links_keep_only_safe_uri_actions_and_normalize_their_rects() {
        let pdf = Pdf::new(PDF_LINKS.to_vec()).expect("fixture parses");
        let pages = pdf.pages();
        let links = extract_pdf_links(&pages[0], pages);
        assert_eq!(links.len(), 2);
        assert_eq!(
            links[0].target,
            PdfTarget::External("https://example.com/gpo".into())
        );
        assert_eq!(links[1].target, PdfTarget::Page(0));
        let rect = links[0].rect;
        assert!((rect.x0 - 0.1).abs() < 0.001, "{rect:?}");
        assert!((rect.x1 - 0.5).abs() < 0.001, "{rect:?}");
        // PDF y grows upward; the rendered frame grows downward.
        assert!((rect.y0 - 0.7).abs() < 0.001, "{rect:?}");
        assert!((rect.y1 - 0.9).abs() < 0.001, "{rect:?}");
    }

    #[test]
    fn pdf_uri_decodes_utf16_utf8_and_single_byte_targets() {
        // UTF-16BE with a byte-order mark, as writers emit non-ASCII targets.
        let utf16 = [
            0xFE, 0xFF, 0x00, 0x68, 0x00, 0x74, 0x00, 0x74, 0x00, 0x70, 0x00, 0x3A, 0x00, 0x2F,
            0x00, 0x2F, 0x00, 0xE9, 0x00, 0x2E, 0x00, 0x65, 0x00, 0x78,
        ];
        assert_eq!(pdf_uri(&utf16).as_deref(), Some("http://é.ex"));
        assert_eq!(
            pdf_uri(b"\xEF\xBB\xBFhttps://example.com/x").as_deref(),
            Some("https://example.com/x")
        );
        assert_eq!(
            pdf_uri(b"  https://example.com/y \n").as_deref(),
            Some("https://example.com/y")
        );
        assert_eq!(pdf_uri(b"caf\xE9"), Some("café".to_owned()));
        assert_eq!(pdf_uri(b"   "), None);
    }
}
