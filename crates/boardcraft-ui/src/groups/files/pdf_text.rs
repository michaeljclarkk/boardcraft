use std::ops::Range;

use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache,
    InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt, font::Glyph,
};
use hayro_cmap::BfString;
use kurbo::{Affine, BezPath, Point, Rect, Shape};

use super::{PDF_SEARCH_PAGE_LIMIT, PdfFailure, pdf_failure};

const PDF_TEXT_GLYPH_LIMIT: usize = 1_000_000;

#[derive(Debug, Default)]
pub(super) struct PdfTextPage {
    pub text: String,
    pub glyphs: Vec<PdfGlyph>,
}

#[derive(Debug)]
pub(super) struct PdfGlyph {
    pub bytes: Range<usize>,
    // Coordinates in the displayed crop box before the viewer's extra rotation.
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PdfMatch {
    pub page: usize,
    pub bytes: Range<usize>,
}

pub(super) fn find_pdf_matches(pages: &[PdfTextPage], query: &str) -> Vec<PdfMatch> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    for (page, page_text) in pages.iter().enumerate() {
        let text = &page_text.text;
        let folded = text.to_lowercase();
        let mut occurrences = folded.match_indices(&needle).peekable();
        if occurrences.peek().is_none() {
            continue;
        }
        // Lowercasing can expand a character. Map both ends back to the
        // original UTF-8 span before intersecting it with the glyphs.
        let mut folded_end = 0;
        let ends: Vec<_> = text
            .char_indices()
            .map(|(start, ch)| {
                folded_end += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
                (folded_end, start, start + ch.len_utf8())
            })
            .collect();
        for (start, _) in occurrences {
            let first = ends.partition_point(|&(end, _, _)| end <= start);
            let last = ends.partition_point(|&(end, _, _)| end < start + needle.len());
            let bytes = ends[first].1..ends[last].2;
            matches.push(PdfMatch { page, bytes });
        }
    }
    matches
}

pub(super) fn rotate_pdf_rect(rect: Rect, degrees: u16) -> Rect {
    let Rect { x0, y0, x1, y1 } = rect;
    match degrees % 360 {
        90 => Rect::new(1. - y1, x0, 1. - y0, x1),
        180 => Rect::new(1. - x1, 1. - y1, 1. - x0, 1. - y0),
        270 => Rect::new(y0, 1. - x1, y1, 1. - x0),
        _ => rect,
    }
}

pub(super) fn extract_pdf_text(
    bytes: &[u8],
    password: &str,
) -> Result<Vec<PdfTextPage>, PdfFailure> {
    let pdf = craft_pdf::open_slice(bytes, (!password.is_empty()).then_some(password))
        .map_err(|error| pdf_failure(error, password))?;
    let mut pages = Vec::new();
    let mut remaining = PDF_TEXT_GLYPH_LIMIT;
    for page in pdf.pages().iter().take(PDF_SEARCH_PAGE_LIMIT) {
        if remaining == 0 {
            break;
        }
        let (width, height) = page.render_dimensions();
        if !(width.is_finite() && height.is_finite() && width > 0. && height > 0.) {
            pages.push(PdfTextPage::default());
            continue;
        }
        let frame = Rect::new(0., 0., width.into(), height.into());
        let cache = InterpreterCache::new();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            frame,
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut device = PdfTextDevice {
            page: PdfTextPage::default(),
            frame,
            limit: remaining,
            last: None,
        };
        if craft_pdf::interpret_page(page, &mut context, &mut device).is_ok() {
            remaining -= device.page.glyphs.len();
            pages.push(device.page);
        } else {
            pages.push(PdfTextPage::default());
        }
    }
    Ok(pages)
}

struct PreviousGlyph {
    origin: Point,
    end: Point,
    vertical: bool,
}

struct PdfTextDevice {
    page: PdfTextPage,
    frame: Rect,
    limit: usize,
    last: Option<PreviousGlyph>,
}

impl Device<'_> for PdfTextDevice {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'_>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}

    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'_>,
        transform: Affine,
        glyph_transform: Affine,
        _: &Paint<'_>,
        _: &GlyphDrawMode,
    ) {
        if self.page.glyphs.len() >= self.limit {
            return;
        }
        let Some(unicode) = glyph.as_unicode() else {
            return;
        };
        let mut single = [0_u8; 4];
        let text = match &unicode {
            BfString::Char(ch) => ch.encode_utf8(&mut single),
            BfString::String(text) => text.as_ref(),
        };
        if text.is_empty() {
            return;
        }

        let position = transform * glyph_transform;
        let origin = position * Point::ZERO;
        let (advance, vertical) = match glyph {
            Glyph::Outline(outline) if outline.is_vertical() => {
                (outline.vertical_glyph_width(), true)
            }
            Glyph::Outline(outline) => (outline.advance_width(), false),
            Glyph::Type3(glyph) => (glyph.advance_width(), false),
        };
        let advance = advance
            .filter(|width| width.is_finite() && *width > 0.)
            .map_or_else(
                || if text.trim().is_empty() { 250. } else { 500. },
                f64::from,
            );
        let (mut cell, end) = if vertical {
            (Rect::new(0., -200., advance, 800.), Point::new(0., -1000.))
        } else {
            (Rect::new(0., -200., advance, 800.), Point::new(advance, 0.))
        };
        if let Glyph::Outline(outline) = glyph
            && !text.trim().is_empty()
        {
            cell = cell.union(outline.outline().bounding_box());
        }
        let bounds = position.transform_rect_bbox(cell).intersect(self.frame);
        if !bounds.is_finite() || bounds.width() <= 0. || bounds.height() <= 0. {
            return;
        }
        if let Some(last) = &self.last {
            if last.origin == origin
                && self
                    .page
                    .glyphs
                    .last()
                    .is_some_and(|glyph| self.page.text[glyph.bytes.clone()] == *text)
            {
                // Fill-and-stroke reports the same glyph twice at the same origin.
                return;
            }
            let prior_origin = position.inverse() * last.origin;
            let prior_end = position.inverse() * last.end;
            let (line_offset, gap) = if vertical {
                (prior_origin.x, prior_end.y)
            } else {
                (prior_origin.y, -prior_end.x)
            };
            // PDF text can be drawn as independently positioned words, even
            // when its content stream contains no literal spaces or newlines.
            if vertical != last.vertical || line_offset.abs() > 500. {
                self.page.text.push('\n');
            } else if gap > 200.
                && !self.page.text.ends_with(char::is_whitespace)
                && !text.starts_with(char::is_whitespace)
            {
                self.page.text.push(' ');
            }
        }
        let start = self.page.text.len();
        self.page.text.push_str(text);
        self.page.glyphs.push(PdfGlyph {
            bytes: start..self.page.text.len(),
            rect: Affine::scale_non_uniform(1. / self.frame.width(), 1. / self.frame.height())
                .transform_rect_bbox(bounds),
        });
        self.last = Some(PreviousGlyph {
            origin,
            end: position * end,
            vertical,
        });
    }

    fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
