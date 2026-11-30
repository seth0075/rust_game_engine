use unicode_bidi::BidiInfo;
use unicode_script::{Script, UnicodeScript};

use super::font::{GlyphMetrics, LineMetrics};
use super::{FontId, Fonts, TextError, TextStyle};

/// Horizontal placement of each line within the text box.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    /// Lines start at the box's left edge.
    #[default]
    Left,
    /// Lines are centered in the box.
    Center,
    /// Lines end at the box's right edge.
    Right,
}

/// Box settings for laying out text.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct TextLayoutOptions {
    /// Wrap lines wider than this many pixels at spaces (or mid-word when a
    /// single word is wider). `None` only breaks at newline characters.
    pub max_width: Option<f32>,
    /// How lines sit within the box; the box is `max_width` wide when it is
    /// set, otherwise as wide as the longest line.
    pub align: TextAlign,
}

/// One character with the style it was written in. Plain text uses the
/// [`TextStyle`] for every character; rich text varies color and size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StyledChar {
    /// The character.
    pub ch: char,
    /// RGBA color, each component from 0 to 1.
    pub color: [f32; 4],
    /// Size in pixels.
    pub size: f32,
}

/// A glyph with its final position, ready to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionedGlyph {
    /// The character drawn. For a ligature this is the first character it
    /// covers, and shaping can draw a different shape than the character's
    /// default (for example a joined Arabic letter).
    pub ch: char,
    /// The glyph index in [`PositionedGlyph::font`] that is actually drawn.
    pub glyph: u32,
    /// The font that supplied it (the first in the fallback chain that has it).
    pub font: FontId,
    /// Size in pixels.
    pub size: f32,
    /// RGBA color.
    pub color: [f32; 4],
    /// Top-left corner of the glyph bitmap, in pixels from the layout's
    /// top-left corner, with y increasing downward.
    pub position: [f32; 2],
    /// Bitmap width in pixels.
    pub width: u32,
    /// Bitmap height in pixels.
    pub height: u32,
}

/// Measurements of one laid-out line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextLine {
    /// Width of the visible text (trailing spaces excluded).
    pub width: f32,
    /// Distance from the layout's top to this line's top.
    pub top: f32,
    /// Distance from the layout's top to this line's baseline.
    pub baseline: f32,
    /// Vertical space the line occupies, including line spacing.
    pub height: f32,
    /// Horizontal offset applied by alignment.
    pub x: f32,
}

/// The result of laying out a string: where every glyph goes and how big the
/// text is. Layout only needs font metrics, so it never touches the atlas.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    /// Visible glyphs in reading order.
    pub glyphs: Vec<PositionedGlyph>,
    /// One entry per line, including blank ones.
    pub lines: Vec<TextLine>,
    /// Width of the longest line and total height, in pixels.
    pub size: [f32; 2],
}

// A glyph (usually one character) after font selection and shaping, with
// everything line breaking and bidirectional reordering need.
struct Item {
    ch: char,
    glyph: u32,
    font: usize,
    size: f32,
    color: [f32; 4],
    metrics: GlyphMetrics,
    line: LineMetrics,
    // Pen movement including kerning with the next glyph and letter spacing.
    advance: f32,
    spacing: f32,
    whitespace: bool,
    newline: bool,
    // Bidirectional embedding level: even is left-to-right, odd right-to-left.
    level: u8,
    // Whether the paragraph this item belongs to reads right to left.
    rtl_paragraph: bool,
    // Whether the shaper produced this item (it already applied kerning).
    shaped: bool,
}

pub(super) fn validate_color(color: [f32; 4]) -> Result<(), TextError> {
    if color
        .iter()
        .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
    {
        Ok(())
    } else {
        Err(TextError::InvalidStyle("colors must be between 0 and 1"))
    }
}

pub(super) fn validate_size(size: f32) -> Result<(), TextError> {
    if size.is_finite() && size > 0.0 && size <= 512.0 {
        Ok(())
    } else {
        Err(TextError::InvalidStyle(
            "font size must be positive and at most 512",
        ))
    }
}

pub(super) fn layout(
    fonts: &Fonts,
    text: &[StyledChar],
    style: &TextStyle,
    options: &TextLayoutOptions,
) -> Result<TextLayout, TextError> {
    style.validate(fonts)?;
    if options
        .max_width
        .is_some_and(|width| !width.is_finite() || width <= 0.0)
    {
        return Err(TextError::InvalidStyle("max_width must be positive"));
    }
    for styled in text {
        validate_size(styled.size)?;
        validate_color(styled.color)?;
    }
    let items = shape(fonts, text, style);
    let ranges = break_lines(&items, options.max_width);

    // Measure every line first so alignment can use the box width.
    let base = fonts
        .font(style.fonts[0])
        .expect("validated above")
        .line_metrics(style.size);
    let mut lines = Vec::with_capacity(ranges.len());
    let mut top = 0.0;
    for range in &ranges {
        let line_items = &items[range.clone()];
        let (ascent, height) = if line_items.is_empty() {
            (base.ascent, base.line_height)
        } else {
            let ascent = line_items.iter().map(|i| i.line.ascent).fold(0.0, f32::max);
            let height = line_items
                .iter()
                .map(|i| i.line.line_height)
                .fold(0.0, f32::max);
            (ascent, height)
        };
        let height = height + style.line_spacing;
        lines.push(TextLine {
            width: visible_width(line_items),
            top,
            baseline: top + ascent,
            height,
            x: 0.0,
        });
        top += height;
    }
    let widest = lines.iter().map(|line| line.width).fold(0.0, f32::max);
    let box_width = options.max_width.unwrap_or(widest);
    for line in &mut lines {
        line.x = match options.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => (box_width - line.width) / 2.0,
            TextAlign::Right => box_width - line.width,
        };
    }

    let mut glyphs = Vec::new();
    for (range, line) in ranges.iter().zip(&lines) {
        let line_items = &items[range.clone()];
        // Trailing spaces hang past the line's edge instead of taking part in
        // reordering, so they never push visible text around.
        let visible = line_items
            .iter()
            .rposition(|item| !item.whitespace)
            .map_or(0, |index| index + 1);
        let hanging: f32 = line_items[visible..].iter().map(|item| item.advance).sum();
        let right_to_left = line_items.first().is_some_and(|item| item.rtl_paragraph);
        let mut pen = if right_to_left {
            line.x - hanging
        } else {
            line.x
        };
        for index in visual_order(&line_items[..visible]) {
            let item = &line_items[index];
            let GlyphMetrics {
                width,
                height,
                left,
                bottom,
                ..
            } = item.metrics;
            if !item.whitespace && width > 0 && height > 0 {
                // Snap to whole pixels: bitmaps are rasterized on the pixel
                // grid, so fractional positions would only blur them.
                glyphs.push(PositionedGlyph {
                    ch: item.ch,
                    glyph: item.glyph,
                    font: FontId(item.font),
                    size: item.size,
                    color: item.color,
                    position: [
                        (pen + left).round(),
                        (line.baseline - (bottom + height as f32)).round(),
                    ],
                    width,
                    height,
                });
            }
            pen += item.advance;
        }
    }
    Ok(TextLayout {
        glyphs,
        lines,
        size: [widest, top],
    })
}

// A character that survived filtering, with the font chosen for it and its
// place in the bidirectional and script analysis.
struct Piece {
    styled: StyledChar,
    font: usize,
    level: u8,
    rtl_paragraph: bool,
}

impl Piece {
    // Newlines and tabs are laid out one at a time and never shaped.
    fn is_separator(&self) -> bool {
        self.styled.ch == '\n' || self.styled.ch == '\t'
    }

    // Pieces share a shaping run when everything that affects glyph choice
    // and drawing matches.
    fn same_run(&self, other: &Piece) -> bool {
        self.font == other.font
            && self.level == other.level
            && self.styled.size.to_bits() == other.styled.size.to_bits()
            && self.styled.color == other.styled.color
    }
}

// Embedding level of every character, from the Unicode bidirectional
// algorithm. Paragraphs (split at newlines) pick their own base direction
// from their first strong character.
fn bidi_levels(chars: &[StyledChar]) -> Vec<(u8, bool)> {
    let text: String = chars.iter().map(|styled| styled.ch).collect();
    let info = BidiInfo::new(&text, None);
    if !info.has_rtl() {
        return vec![(0, false); chars.len()];
    }
    text.char_indices()
        .map(|(byte, _)| {
            let rtl_paragraph = info
                .paragraphs
                .iter()
                .find(|paragraph| paragraph.range.contains(&byte))
                .is_some_and(|paragraph| paragraph.level.is_rtl());
            (info.levels[byte].number(), rtl_paragraph)
        })
        .collect()
}

// Turns styled characters into glyph items in reading order. Consecutive
// characters that share a font, size, color, direction and script are shaped
// together, so ligatures and joined scripts such as Arabic come out right.
fn shape(fonts: &Fonts, text: &[StyledChar], style: &TextStyle) -> Vec<Item> {
    let chars: Vec<StyledChar> = text
        .iter()
        .copied()
        .filter(|styled| {
            let ch = styled.ch;
            !(ch == '\r' || (ch.is_control() && ch != '\n' && ch != '\t'))
        })
        .collect();
    let levels = bidi_levels(&chars);
    let pieces: Vec<Piece> = chars
        .iter()
        .zip(levels)
        .map(|(styled, (level, rtl_paragraph))| Piece {
            styled: *styled,
            // Fallback chain: the first font that has the character wins; if
            // none does, the primary font draws its "missing glyph" box.
            font: style
                .fonts
                .iter()
                .find(|id| {
                    fonts
                        .font(**id)
                        .is_some_and(|font| font.has_glyph(lookup_char(styled.ch)))
                })
                .unwrap_or(&style.fonts[0])
                .0,
            level,
            rtl_paragraph,
        })
        .collect();

    let mut items: Vec<Item> = Vec::with_capacity(pieces.len());
    let mut start = 0;
    while start < pieces.len() {
        let mut end = start + 1;
        if !pieces[start].is_separator() {
            // `Common` and `Inherited` characters (spaces, digits, marks)
            // join whichever script they sit next to.
            let mut script = pieces[start].styled.ch.script();
            while end < pieces.len()
                && !pieces[end].is_separator()
                && pieces[start].same_run(&pieces[end])
            {
                let next = pieces[end].styled.ch.script();
                let neutral = |script: Script| {
                    matches!(script, Script::Common | Script::Inherited | Script::Unknown)
                };
                if neutral(script) {
                    script = next;
                } else if !neutral(next) && next != script {
                    break;
                }
                end += 1;
            }
        }
        push_run(fonts, style, &pieces[start..end], &mut items);
        start = end;
    }
    items
}

// A tab uses the space glyph, four times over.
fn lookup_char(ch: char) -> char {
    if ch == '\t' { ' ' } else { ch }
}

fn push_run(fonts: &Fonts, style: &TextStyle, run: &[Piece], items: &mut Vec<Item>) {
    let first = &run[0];
    let font_id = first.font;
    let source = fonts.font(FontId(font_id)).expect("validated above");
    let size = first.styled.size;
    let line = source.line_metrics(size);

    if !first.is_separator() {
        let text: String = run.iter().map(|piece| piece.styled.ch).collect();
        let right_to_left = first.level % 2 == 1;
        if let Some(glyphs) = source.shape(&text, size, right_to_left, style.kerning) {
            // Byte offset where each character starts, to map clusters back
            // to characters.
            let mut starts = Vec::with_capacity(run.len());
            let mut offset = 0;
            for piece in run {
                starts.push(offset);
                offset += piece.styled.ch.len_utf8();
            }
            for glyph in glyphs {
                let index = starts.partition_point(|&start| start <= glyph.cluster) - 1;
                let ch = run[index].styled.ch;
                let mut metrics = source.glyph_metrics_by_index(glyph.id, size);
                metrics.left += glyph.offset[0];
                metrics.bottom += glyph.offset[1];
                items.push(Item {
                    ch,
                    glyph: glyph.id,
                    font: font_id,
                    size,
                    color: first.styled.color,
                    metrics,
                    line,
                    advance: glyph.advance + style.letter_spacing,
                    spacing: style.letter_spacing,
                    whitespace: ch.is_whitespace(),
                    newline: false,
                    level: first.level,
                    rtl_paragraph: first.rtl_paragraph,
                    shaped: true,
                });
            }
            return;
        }
    }

    // One glyph per character: bitmap fonts, separators, and fonts the
    // shaper could not read.
    for piece in run {
        let ch = piece.styled.ch;
        let lookup = lookup_char(ch);
        let metrics = source.glyph_metrics(lookup, size);
        let newline = ch == '\n';
        let tab_scale = if ch == '\t' { 4.0 } else { 1.0 };
        let advance = if newline {
            0.0
        } else {
            metrics.advance * tab_scale + style.letter_spacing
        };
        if style.kerning
            && !newline
            && let Some(previous) = items.last_mut()
            && !previous.newline
            && !previous.shaped
            && previous.font == font_id
            && previous.size == size
        {
            previous.advance += source.kerning(previous.ch, lookup, size);
        }
        items.push(Item {
            ch,
            glyph: source.glyph_index(lookup),
            font: font_id,
            size,
            color: piece.styled.color,
            metrics,
            line,
            advance,
            spacing: if newline { 0.0 } else { style.letter_spacing },
            whitespace: ch.is_whitespace(),
            newline,
            level: piece.level,
            rtl_paragraph: piece.rtl_paragraph,
            shaped: false,
        });
    }
}

// Rule L2 of the Unicode bidirectional algorithm: from the highest level down
// to the lowest odd one, reverse every maximal sequence of items at that level
// or above. Returns, for each screen position, the index of the item to draw.
fn visual_order(items: &[Item]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    let Some(highest) = items.iter().map(|item| item.level).max() else {
        return order;
    };
    let Some(lowest_odd) = items
        .iter()
        .map(|item| item.level)
        .filter(|level| level % 2 == 1)
        .min()
    else {
        return order;
    };
    for level in (lowest_odd..=highest).rev() {
        let mut start = 0;
        while start < order.len() {
            if items[order[start]].level < level {
                start += 1;
                continue;
            }
            let mut end = start;
            while end < order.len() && items[order[end]].level >= level {
                end += 1;
            }
            order[start..end].reverse();
            start = end;
        }
    }
    order
}

// Width of a line's visible text: trailing spaces and the final letter
// spacing do not count.
fn visible_width(items: &[Item]) -> f32 {
    let end = items
        .iter()
        .rposition(|item| !item.whitespace)
        .map_or(0, |index| index + 1);
    let Some(last) = items[..end].last() else {
        return 0.0;
    };
    items[..end].iter().map(|item| item.advance).sum::<f32>() - last.spacing
}

// Splits items into lines, returning the index range of each line. Newline
// items end a line and belong to no range.
fn break_lines(items: &[Item], max_width: Option<f32>) -> Vec<std::ops::Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    // Index just after the most recent space: the preferred wrap point.
    let mut last_break: Option<usize> = None;
    let mut width = 0.0;
    let mut index = 0;
    while index < items.len() {
        let item = &items[index];
        if item.newline {
            lines.push(start..index);
            start = index + 1;
            last_break = None;
            width = 0.0;
            index += 1;
            continue;
        }
        // Spaces may hang past the edge; only visible glyphs force a wrap.
        let overflows = max_width
            .is_some_and(|max| !item.whitespace && width + item.advance - item.spacing > max);
        if overflows && index > start {
            match last_break.filter(|&point| point > start) {
                Some(point) => {
                    lines.push(start..point);
                    start = point;
                }
                None => {
                    lines.push(start..index);
                    start = index;
                }
            }
            last_break = None;
            // Restart measuring from the new line's first item.
            width = 0.0;
            index = start;
            continue;
        }
        width += item.advance;
        if item.whitespace {
            last_break = Some(index + 1);
        }
        index += 1;
    }
    lines.push(start..items.len());
    lines
}

/// Parses simple markup into styled characters.
///
/// Supported tags are `[color=#rrggbb]` (also `#rgb`, `#rrggbbaa`, or a name
/// such as `red`) and `[size=24]`, each closed by `[/color]` / `[/size]`.
/// `[[` writes a literal `[`. Tags may nest. Unclosed tags last to the end.
pub(super) fn parse_markup(
    markup: &str,
    base_color: [f32; 4],
    base_size: f32,
) -> Result<Vec<StyledChar>, TextError> {
    let bad = |message: String| TextError::Markup(message);
    let mut out = Vec::new();
    // Each open tag remembers the value to restore when it closes.
    let mut colors = vec![base_color];
    let mut sizes = vec![base_size];
    let mut open: Vec<&'static str> = Vec::new();
    let mut chars = markup.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '[' {
            out.push(StyledChar {
                ch,
                color: *colors.last().expect("never empty"),
                size: *sizes.last().expect("never empty"),
            });
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            out.push(StyledChar {
                ch: '[',
                color: *colors.last().expect("never empty"),
                size: *sizes.last().expect("never empty"),
            });
            continue;
        }
        let mut tag = String::new();
        loop {
            match chars.next() {
                Some(']') => break,
                Some(next) => tag.push(next),
                None => return Err(bad(format!("unclosed tag [{tag}"))),
            }
        }
        if let Some(name) = tag.strip_prefix('/') {
            let expected = open.pop();
            if expected != Some(name) {
                return Err(bad(format!("unexpected closing tag [/{name}]")));
            }
            match name {
                "color" => {
                    colors.pop();
                }
                _ => {
                    sizes.pop();
                }
            }
        } else if let Some(value) = tag.strip_prefix("color=") {
            colors.push(parse_color(value).ok_or_else(|| bad(format!("unknown color {value:?}")))?);
            open.push("color");
        } else if let Some(value) = tag.strip_prefix("size=") {
            let size: f32 = value
                .parse()
                .map_err(|_| bad(format!("invalid size {value:?}")))?;
            validate_size(size).map_err(|_| bad(format!("invalid size {value:?}")))?;
            sizes.push(size);
            open.push("size");
        } else {
            return Err(bad(format!("unknown tag [{tag}]")));
        }
    }
    Ok(out)
}

fn parse_color(value: &str) -> Option<[f32; 4]> {
    if let Some(hex) = value.strip_prefix('#') {
        let digits: Vec<u32> = hex.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
        let channel = |high: u32, low: u32| (high * 16 + low) as f32 / 255.0;
        return match digits.as_slice() {
            // #rgb repeats each digit: #f80 means #ff8800.
            [r, g, b] => Some([channel(*r, *r), channel(*g, *g), channel(*b, *b), 1.0]),
            [r1, r2, g1, g2, b1, b2] => {
                Some([channel(*r1, *r2), channel(*g1, *g2), channel(*b1, *b2), 1.0])
            }
            [r1, r2, g1, g2, b1, b2, a1, a2] => Some([
                channel(*r1, *r2),
                channel(*g1, *g2),
                channel(*b1, *b2),
                channel(*a1, *a2),
            ]),
            _ => None,
        };
    }
    Some(match value {
        "white" => [1.0, 1.0, 1.0, 1.0],
        "black" => [0.0, 0.0, 0.0, 1.0],
        "red" => [1.0, 0.2, 0.2, 1.0],
        "green" => [0.3, 0.9, 0.3, 1.0],
        "blue" => [0.3, 0.5, 1.0, 1.0],
        "yellow" => [1.0, 0.9, 0.2, 1.0],
        "orange" => [1.0, 0.6, 0.1, 1.0],
        "cyan" => [0.2, 0.9, 0.9, 1.0],
        "magenta" => [0.9, 0.3, 0.9, 1.0],
        "gray" => [0.6, 0.6, 0.6, 1.0],
        _ => return None,
    })
}
