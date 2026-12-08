//! A small Markdown renderer tuned for explanations: real bold and italic
//! faces, highlighted code blocks with a copy button, lists, quotes and tables.

use eframe::egui::{
    self, text::LayoutJob, Align, CornerRadius, FontFamily, FontId, Frame, Layout, Margin,
    RichText, Stroke, TextFormat,
};
use egui_phosphor::regular as icon;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::highlight;
use crate::theme::{self, Palette};

const BODY_SIZE: f32 = 14.5;
const LINE_HEIGHT: f32 = 23.0;
const CODE_SIZE: f32 = 13.0;
const BLOCK_GAP: f32 = 10.0;

#[derive(Clone, Default)]
struct Span {
    text: String,
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
}

enum Block {
    Paragraph(Vec<Span>),
    Heading(u8, Vec<Span>),
    Code {
        lang: String,
        code: String,
    },
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    Rule,
    Table {
        header: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
    },
}

/// Keeps the parsed blocks of the last text shown, so a frame only parses
/// again when the text actually changed (e.g. a new chunk streamed in).
#[derive(Default)]
pub struct Cache {
    hash: u64,
    blocks: Vec<Block>,
}

/// Render `markdown` into `ui`, using the full available width.
pub fn show(ui: &mut egui::Ui, cache: &mut Cache, markdown: &str, p: &Palette) {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    markdown.hash(&mut h);
    let hash = h.finish();
    if hash != cache.hash || cache.blocks.is_empty() {
        cache.blocks = parse(markdown);
        cache.hash = hash;
    }
    render_blocks(ui, &cache.blocks, p);
}

// ── Parsing ──────────────────────────────────────────────────────────────

enum Container {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Item(Vec<Block>),
}

impl Container {
    fn blocks(&mut self) -> Option<&mut Vec<Block>> {
        match self {
            Container::Root(b) | Container::Quote(b) | Container::Item(b) => Some(b),
            Container::List { .. } => None,
        }
    }
}

#[derive(Default)]
struct Table {
    header: Vec<Vec<Span>>,
    rows: Vec<Vec<Vec<Span>>>,
    row: Vec<Vec<Span>>,
    in_head: bool,
}

#[derive(Default)]
struct Inline {
    bold: u32,
    italic: u32,
    strike: u32,
    link: u32,
}

struct Builder {
    stack: Vec<Container>,
    /// Inline text being collected for the current paragraph, heading or cell.
    spans: Option<Vec<Span>>,
    heading: Option<u8>,
    code: Option<(String, String)>,
    table: Option<Table>,
    inline: Inline,
}

impl Builder {
    fn push_block(&mut self, block: Block) {
        if let Some(blocks) = self.stack.last_mut().and_then(Container::blocks) {
            blocks.push(block);
        }
    }

    /// Close any open paragraph (tight list items have text without one).
    fn flush_spans(&mut self) {
        if self.table.is_some() {
            return;
        }
        // Take the heading level even when its text is empty (a lone `#`
        // line), or it would turn the next paragraph into a heading.
        let heading = self.heading.take();
        if let Some(spans) = self.spans.take() {
            if spans.iter().any(|s| !s.text.trim().is_empty()) {
                let block = match heading {
                    Some(level) => Block::Heading(level, spans),
                    None => Block::Paragraph(spans),
                };
                self.push_block(block);
            }
        }
    }

    fn text(&mut self, text: &str, code: bool) {
        if let Some((_, buf)) = &mut self.code {
            buf.push_str(text);
            return;
        }
        let span = Span {
            text: text.to_owned(),
            bold: self.inline.bold > 0,
            italic: self.inline.italic > 0,
            strike: self.inline.strike > 0,
            link: self.inline.link > 0,
            code,
        };
        self.spans.get_or_insert_with(Vec::new).push(span);
    }

    fn pop_into_parent(&mut self) {
        let Some(done) = self.stack.pop() else { return };
        match done {
            Container::Quote(blocks) => self.push_block(Block::Quote(blocks)),
            Container::List { start, items } => self.push_block(Block::List { start, items }),
            Container::Item(blocks) => {
                if let Some(Container::List { items, .. }) = self.stack.last_mut() {
                    items.push(blocks);
                }
            }
            Container::Root(_) => {}
        }
    }
}

fn parse(markdown: &str) -> Vec<Block> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let mut b = Builder {
        stack: vec![Container::Root(Vec::new())],
        spans: None,
        heading: None,
        code: None,
        table: None,
        inline: Inline::default(),
    };

    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => b.flush_spans(),
                Tag::Heading { level, .. } => {
                    b.flush_spans();
                    b.heading = Some(heading_level(level));
                }
                Tag::BlockQuote(_) => {
                    b.flush_spans();
                    b.stack.push(Container::Quote(Vec::new()));
                }
                Tag::CodeBlock(kind) => {
                    b.flush_spans();
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => info
                            .split_whitespace()
                            .next()
                            .unwrap_or_default()
                            .to_owned(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    b.code = Some((lang, String::new()));
                }
                Tag::List(start) => {
                    b.flush_spans();
                    b.stack.push(Container::List {
                        start,
                        items: Vec::new(),
                    });
                }
                Tag::Item => {
                    b.flush_spans();
                    b.stack.push(Container::Item(Vec::new()));
                }
                Tag::Table(_) => {
                    b.flush_spans();
                    b.table = Some(Table::default());
                }
                Tag::TableHead => {
                    if let Some(t) = &mut b.table {
                        t.in_head = true;
                    }
                }
                Tag::TableRow => {}
                Tag::TableCell => b.spans = Some(Vec::new()),
                Tag::Emphasis => b.inline.italic += 1,
                Tag::Strong => b.inline.bold += 1,
                Tag::Strikethrough => b.inline.strike += 1,
                Tag::Link { .. } => b.inline.link += 1,
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) => b.flush_spans(),
                TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item => {
                    b.flush_spans();
                    b.pop_into_parent();
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, mut code)) = b.code.take() {
                        if code.ends_with('\n') {
                            code.pop();
                        }
                        b.push_block(Block::Code { lang, code });
                    }
                }
                TagEnd::TableCell => {
                    let cell = b.spans.take().unwrap_or_default();
                    if let Some(t) = &mut b.table {
                        t.row.push(cell);
                    }
                }
                TagEnd::TableHead => {
                    if let Some(t) = &mut b.table {
                        t.header = std::mem::take(&mut t.row);
                        t.in_head = false;
                    }
                }
                TagEnd::TableRow => {
                    if let Some(t) = &mut b.table {
                        let row = std::mem::take(&mut t.row);
                        t.rows.push(row);
                    }
                }
                TagEnd::Table => {
                    if let Some(t) = b.table.take() {
                        b.push_block(Block::Table {
                            header: t.header,
                            rows: t.rows,
                        });
                    }
                }
                TagEnd::Emphasis => b.inline.italic = b.inline.italic.saturating_sub(1),
                TagEnd::Strong => b.inline.bold = b.inline.bold.saturating_sub(1),
                TagEnd::Strikethrough => b.inline.strike = b.inline.strike.saturating_sub(1),
                TagEnd::Link => b.inline.link = b.inline.link.saturating_sub(1),
                _ => {}
            },
            Event::Text(t) => b.text(&t, false),
            Event::Code(t) => b.text(&t, true),
            Event::SoftBreak => b.text(" ", false),
            Event::HardBreak => b.text("\n", false),
            Event::Rule => {
                b.flush_spans();
                b.push_block(Block::Rule);
            }
            Event::Html(t) | Event::InlineHtml(t) => b.text(&t, false),
            _ => {}
        }
    }

    // A response still streaming in can end mid-block: show what we have.
    if let Some((lang, code)) = b.code.take() {
        b.push_block(Block::Code { lang, code });
    }
    b.flush_spans();
    while b.stack.len() > 1 {
        b.pop_into_parent();
    }
    match b.stack.pop() {
        Some(Container::Root(blocks)) => blocks,
        _ => Vec::new(),
    }
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

// ── Rendering ────────────────────────────────────────────────────────────

fn render_blocks(ui: &mut egui::Ui, blocks: &[Block], p: &Palette) {
    for (i, block) in blocks.iter().enumerate() {
        if i > 0 {
            let extra = match block {
                Block::Heading(1 | 2, _) => 12.0,
                Block::Heading(..) => 6.0,
                _ => 0.0,
            };
            ui.add_space(BLOCK_GAP + extra);
        }
        render_block(ui, block, p);
    }
}

fn render_block(ui: &mut egui::Ui, block: &Block, p: &Palette) {
    match block {
        Block::Paragraph(spans) => {
            text(ui, spans, p, BODY_SIZE, false);
        }
        Block::Heading(level, spans) => {
            let size = match level {
                1 => 21.0,
                2 => 18.0,
                3 => 16.0,
                _ => 14.5,
            };
            text(ui, spans, p, size, true);
            if *level <= 2 {
                ui.add_space(2.0);
                let rect = ui.available_rect_before_wrap();
                ui.painter()
                    .hline(rect.x_range(), rect.top(), Stroke::new(1.0_f32, p.border));
                ui.add_space(2.0);
            }
        }
        Block::Code { lang, code } => code_block(ui, lang, code, p),
        Block::List { start, items } => list(ui, *start, items, p),
        Block::Quote(blocks) => quote(ui, blocks, p),
        Block::Rule => {
            ui.separator();
        }
        Block::Table { header, rows } => table(ui, header, rows, p),
    }
}

fn layout_spans(spans: &[Span], p: &Palette, size: f32, heading: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    let line_height = if heading { size * 1.35 } else { LINE_HEIGHT };
    for s in spans {
        let family = if s.bold || heading {
            theme::bold()
        } else if s.italic {
            theme::italic()
        } else {
            FontFamily::Proportional
        };
        let mut format = TextFormat {
            font_id: FontId::new(size, family),
            line_height: Some(line_height),
            color: if heading || s.bold {
                p.text_strong
            } else {
                p.text
            },
            italics: s.italic && (s.bold || heading),
            valign: Align::Center,
            ..Default::default()
        };
        if s.code {
            format.font_id = FontId::monospace(CODE_SIZE.min(size - 1.0));
            format.background = p.inline_code_bg;
            format.color = p.inline_code;
        }
        if s.link {
            format.color = p.accent;
            format.underline = Stroke::new(1.0_f32, p.accent.gamma_multiply(0.5));
        }
        if s.strike {
            format.strikethrough = Stroke::new(1.0_f32, p.text_weak);
        }
        // Pad inline code so its background doesn't touch the letters.
        if s.code {
            job.append("\u{2009}", 0.0, format.clone());
            job.append(&s.text, 0.0, format.clone());
            job.append("\u{2009}", 0.0, format);
        } else {
            job.append(&s.text, 0.0, format);
        }
    }
    job
}

fn text(ui: &mut egui::Ui, spans: &[Span], p: &Palette, size: f32, heading: bool) {
    let mut job = layout_spans(spans, p, size, heading);
    job.wrap.max_width = ui.available_width();
    ui.add(egui::Label::new(job).selectable(true));
}

fn code_block(ui: &mut egui::Ui, lang: &str, code: &str, p: &Palette) {
    Frame::new()
        .fill(p.editor)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Header: language and copy button.
            Frame::new()
                .fill(p.surface_alt)
                .corner_radius(CornerRadius {
                    nw: 8,
                    ne: 8,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(Margin::symmetric(12, 4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let label = if lang.is_empty() { "code" } else { lang };
                        ui.label(RichText::new(label).small().color(p.text_weak));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            copy_button(ui, code, p);
                        });
                    });
                });
            Frame::new()
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    egui::ScrollArea::horizontal()
                        .id_salt(("code_block", code.len(), lang))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let font = FontId::monospace(CODE_SIZE);
                            let job = highlight::highlight(ui.ctx(), code, lang, &font);
                            ui.add(egui::Label::new(job).selectable(true).extend());
                        });
                });
        });
}

/// Small "Copy" button that briefly turns into "Copied".
fn copy_button(ui: &mut egui::Ui, code: &str, p: &Palette) {
    let id = egui::Id::new(("copy_code", code));
    let now = ui.input(|i| i.time);
    let copied_at: Option<f64> = ui.data(|d| d.get_temp(id));
    let recently = copied_at.is_some_and(|t| now - t < 1.5);
    let text = if recently {
        format!("{} Copied", icon::CHECK)
    } else {
        format!("{} Copy", icon::COPY)
    };
    let button = egui::Button::new(RichText::new(text).small().color(p.text_weak))
        .frame(false)
        .min_size(egui::vec2(0.0, 22.0));
    if ui.add(button).clicked() {
        ui.ctx().copy_text(code.to_owned());
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    if recently {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }
}

fn list(ui: &mut egui::Ui, start: Option<u64>, items: &[Vec<Block>], p: &Palette) {
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            ui.add_space(4.0);
        }
        ui.with_layout(Layout::left_to_right(Align::TOP), |ui| {
            let marker = match start {
                Some(n) => format!("{}.", n + i as u64),
                None => "•".to_owned(),
            };
            // Same font and line height as the text, so the marker sits on its baseline.
            let mut job = LayoutJob::default();
            job.append(
                &marker,
                0.0,
                TextFormat {
                    font_id: FontId::proportional(BODY_SIZE),
                    line_height: Some(LINE_HEIGHT),
                    color: p.text_weak,
                    valign: Align::Center,
                    ..Default::default()
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(24.0, LINE_HEIGHT),
                Layout::right_to_left(Align::TOP),
                |ui| {
                    ui.add_space(8.0);
                    ui.add(egui::Label::new(job).selectable(false));
                },
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                render_blocks_tight(ui, item, p);
            });
        });
    }
}

/// List items: smaller gaps between their paragraphs.
fn render_blocks_tight(ui: &mut egui::Ui, blocks: &[Block], p: &Palette) {
    for (i, block) in blocks.iter().enumerate() {
        if i > 0 {
            ui.add_space(4.0);
        }
        render_block(ui, block, p);
    }
}

fn quote(ui: &mut egui::Ui, blocks: &[Block], p: &Palette) {
    let response = Frame::new()
        .fill(p.accent.gamma_multiply(0.06))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin {
            left: 16,
            right: 12,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            render_blocks(ui, blocks, p);
        })
        .response;
    let r = response.rect;
    ui.painter().vline(
        r.left() + 1.5,
        r.y_range(),
        Stroke::new(3.0_f32, p.accent.gamma_multiply(0.7)),
    );
}

fn table(ui: &mut egui::Ui, header: &[Vec<Span>], rows: &[Vec<Vec<Span>>], p: &Palette) {
    Frame::new()
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt(("table", rows.len(), header.len()))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Grid::new(ui.next_auto_id())
                        .striped(true)
                        .spacing([28.0, 10.0])
                        .min_col_width(40.0)
                        .show(ui, |ui| {
                            for cell in header {
                                ui.add(egui::Label::new(layout_spans(cell, p, 13.5, true)));
                            }
                            ui.end_row();
                            for row in rows {
                                for cell in row {
                                    ui.add(egui::Label::new(layout_spans(cell, p, 13.5, false)));
                                }
                                ui.end_row();
                            }
                        });
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_heading_does_not_style_next_paragraph() {
        let blocks = parse("#\n\nPlain text after an empty heading.");
        assert_eq!(blocks.len(), 1);
        assert!(matches!(blocks[0], Block::Paragraph(_)));
    }
}
