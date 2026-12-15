//! Keep one read-only layout per selection. The file service already bounds
//! text size. Moving the pointer or scrolling does not parse or measure it again.
use crate::{
    config::UiLanguage,
    renderer::{CapsuleInstance, TextAlign, TextItem},
    services::file_preview::TextKind,
    ui::{
        UiFrame,
        markdown::{self, MdBlock},
        tabs::TabDrawCtx,
    },
};
use glyphon::Color;

pub(super) struct Document<'a> {
    pub raw: &'a str,
    pub kind: TextKind,
    pub extension: &'a str,
    pub lang: UiLanguage,
}

#[derive(PartialEq)]
struct LayoutKey {
    width: f32,
    fs: f32,
    scale: f32,
    lang: UiLanguage,
    light: bool,
    text: [Color; 3],
    surfaces: [[f32; 4]; 3],
}

#[derive(Default)]
pub(crate) struct TextLayout {
    key: Option<LayoutKey>,
    height: f32,
    texts: Vec<TextItem>,
    marks: Vec<CapsuleInstance>,
}

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextLayout")
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

// The shared renderer has a minimum cell width. Flatten very wide tables
// rather than letting columns paint across the pane boundary.
fn blocks(raw: &str, lang: UiLanguage, width: f32, fs: f32) -> Vec<MdBlock> {
    let mut blocks = markdown::parse_markdown(raw);
    for block in &mut blocks {
        match block {
            MdBlock::CodeBlock { lang: label, .. } if label.is_empty() => {
                *label = lang.pick("코드", "Code").into();
            }
            MdBlock::TableRow { cells, .. } if cells.len() as f32 * 3.5 * fs > width => {
                let row = cells
                    .iter()
                    .map(|cell| markdown::spans_plain_text(cell))
                    .collect::<Vec<_>>()
                    .join("  ·  ");
                *block = MdBlock::Paragraph {
                    spans: markdown::parse_inline_opts(&row, false),
                };
            }
            _ => {}
        }
    }
    blocks
}

impl TextLayout {
    fn prepare(
        &mut self,
        frame: &UiFrame<'_>,
        ctx: &mut TabDrawCtx<'_>,
        width: f32,
        doc: Document<'_>,
    ) {
        let th = frame.theme;
        let fs = if doc.kind == TextKind::Code {
            ctx.metrics.label
        } else {
            ctx.metrics.body
        };
        let key = LayoutKey {
            width,
            fs,
            scale: ctx.s,
            lang: doc.lang,
            light: th.is_light > 0.5,
            text: [th.text_primary, th.text_secondary, th.text_accent],
            surfaces: [th.accent, th.hairline_border, th.bg_surface_high],
        };
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        self.marks.clear();
        self.texts.clear();
        if doc.kind == TextKind::Markdown {
            // Local coordinates and no message index keep chat-only selection
            // and copy controls out of the file preview.
            self.height = markdown::render_markdown_blocks(
                th,
                &blocks(doc.raw, doc.lang, width, fs),
                0.,
                0.,
                width,
                fs,
                ctx.s,
                0.,
                f32::MAX,
                0,
                None,
                None,
                0.,
                None,
                0.,
                None,
                None,
                ctx.measurer,
                &mut self.marks,
                &mut Vec::new(),
                &mut self.texts,
                &mut Vec::new(),
                &mut Vec::new(),
            );
            return;
        }
        let spans = if doc.kind == TextKind::Code {
            markdown::highlight_code_spans(th, doc.extension, doc.raw)
        } else {
            Vec::new()
        };
        self.height = if spans.is_empty() {
            ctx.measurer.measure_wrapped_line_count(doc.raw, width, fs) as f32 * fs * 1.25
        } else {
            ctx.measurer
                .measure_rich_text_height(&spans, width, fs, 1.25)
        };
        self.texts.push(TextItem {
            text: doc.raw.to_owned(),
            spans,
            left: 0.,
            top: 0.,
            width,
            height: self.height,
            font_size: fs,
            color: th.text_primary,
            bold: false,
            align: TextAlign::Left,
            clip_y: None,
        });
    }

    pub(super) fn draw(
        &mut self,
        frame: &mut UiFrame<'_>,
        ctx: &mut TabDrawCtx<'_>,
        [x, y, w, h]: [f32; 4],
        scroll: usize,
        doc: Document<'_>,
    ) -> (usize, usize) {
        let line = if doc.kind == TextKind::Code {
            ctx.metrics.label
        } else {
            ctx.metrics.body
        } * 1.25;
        self.prepare(frame, ctx, w - 15. * ctx.s, doc);
        let overflow = (self.height - h).max(0.);
        let offset = (scroll as f32 * line).min(overflow);
        let origin = y - offset;
        for mut mark in self.marks.iter().copied() {
            let [left, top, width, height] = mark.rect;
            let start = (top + origin).max(y);
            let end = (top + origin + height).min(y + h);
            if start < end {
                mark.rect = [x + left, start, width, end - start];
                frame.capsules.push(mark);
            }
        }
        for item in &self.texts {
            if item.top + item.height <= offset || item.top >= offset + h {
                continue;
            }
            let mut next = item.clone();
            next.left += x;
            next.top += origin;
            next.clip_y = Some([y, y + h]);
            frame.texts.push(next);
        }
        (
            (h / line).floor().max(1.) as usize,
            (overflow / line).ceil() as usize,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_markdown_keeps_values_and_localizes_unlabelled_code() {
        let raw = "|가|나|다|라|마|바|사|아|\n\n\x60\x60\x60\ncode\n\x60\x60\x60";
        for lang in [UiLanguage::Ko, UiLanguage::En] {
            let output = blocks(raw, lang, 150., 14.);
            let MdBlock::Paragraph { spans } = &output[0] else {
                panic!("table exceeds pane");
            };
            let line = markdown::spans_plain_text(spans);
            assert!(line.starts_with('가') && line.ends_with('아'));
            assert!(
                matches!(&output[1], MdBlock::CodeBlock { lang: label, .. } if label == lang.pick("코드", "Code"))
            );
            assert!(matches!(
                blocks(raw, lang, 750., 14.)[0],
                MdBlock::TableRow { .. }
            ));
        }
    }
}
