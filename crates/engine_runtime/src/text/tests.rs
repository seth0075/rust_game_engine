use std::path::{Path, PathBuf};

use super::*;
use crate::{Texture, TextureRegion, World};

fn font_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts")
        .join("PressStart2P-Regular.ttf")
}

// A pixel font with cells 4x6: 'A' is solid, 'B' is solid on its left half.
fn bitmap_font_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut sheet = image::RgbaImage::new(8, 6);
    for (x, y, pixel) in sheet.enumerate_pixels_mut() {
        let solid = x < 4 || x < 6;
        if solid {
            *pixel = image::Rgba([255, 255, 255, 255]);
        }
        let _ = y;
    }
    sheet.save(dir.path().join("font.png")).unwrap();
    std::fs::write(
        dir.path().join("font.toml"),
        "image = 'font.png'\ncell_width = 4\ncell_height = 6\ncharacters = ['AB']\n\
         baseline = 5\nspacing = 1\n[kerning]\nAB = -1.0\n",
    )
    .unwrap();
    dir
}

fn fonts_with_vector() -> (Fonts, FontId) {
    let mut fonts = Fonts::new();
    let id = fonts.load(font_path()).unwrap();
    (fonts, id)
}

fn plain() -> TextLayoutOptions {
    TextLayoutOptions::default()
}

// ---- Font loading ----

#[test]
fn fonts_load_and_report_metrics() {
    let (fonts, id) = fonts_with_vector();
    let font = fonts.font(id).unwrap();
    assert!(font.has_glyph('A'));
    assert!(!font.has_glyph('\u{4e2d}'));
    let metrics = font.glyph_metrics('A', 16.0);
    assert!(metrics.advance > 0.0 && metrics.width > 0 && metrics.height > 0);
    let line = font.line_metrics(16.0);
    assert!(line.ascent > 0.0 && line.descent <= 0.0 && line.line_height > 0.0);
    // Larger sizes give larger glyphs.
    assert!(font.glyph_metrics('A', 32.0).width > metrics.width);
}

#[test]
fn glyphs_rasterize_to_coverage_bitmaps() {
    let (fonts, id) = fonts_with_vector();
    let glyph = fonts.font(id).unwrap().rasterize('A', 16.0);
    assert_eq!(
        glyph.coverage.len(),
        (glyph.metrics.width * glyph.metrics.height) as usize
    );
    assert!(glyph.coverage.iter().any(|value| *value > 200));
    assert!(glyph.coverage.contains(&0));
}

#[test]
fn bad_font_files_are_errors() {
    let mut fonts = Fonts::new();
    assert!(matches!(
        fonts.load("no/such/font.ttf"),
        Err(TextError::Read { .. })
    ));
    assert!(matches!(
        Font::from_bytes("junk", b"not a font"),
        Err(TextError::Font { .. })
    ));
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bad.toml"), "image = 'x.png'\nunknown = 1").unwrap();
    assert!(fonts.load(dir.path().join("bad.toml")).is_err());
}

#[test]
fn bitmap_fonts_scale_in_whole_pixels() {
    let dir = bitmap_font_dir();
    let font = Font::load(dir.path().join("font.toml")).unwrap();
    assert!(font.has_glyph('A') && !font.has_glyph('C'));
    let native = font.glyph_metrics('A', 6.0);
    assert_eq!((native.width, native.height, native.advance), (4, 6, 5.0));
    // Sizes round to a multiple of the cell height.
    let doubled = font.glyph_metrics('A', 11.0);
    assert_eq!(
        (doubled.width, doubled.height, doubled.advance),
        (8, 12, 10.0)
    );
    let glyph = font.rasterize('B', 6.0);
    assert_eq!(glyph.coverage.len(), 24);
    assert_eq!(font.kerning('A', 'B', 12.0), -2.0);
}

// ---- Atlas ----

#[test]
fn glyphs_share_one_cached_atlas_texture() {
    let (mut fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 16.0);
    let layout = fonts.layout("Hello", &style, &plain()).unwrap();
    let first = fonts.sprites(&layout, &style, [0.0, 0.0]).unwrap();
    assert_eq!(first.len(), 5);
    let texture = first[0].texture.clone();
    assert!(first.iter().all(|sprite| sprite.texture == texture));
    // 'l' appears twice but is rasterized once.
    assert_eq!(fonts.cached_glyphs(), 4);

    // Drawing the same text again changes nothing, so the texture is reused.
    let second = fonts.sprites(&layout, &style, [0.0, 0.0]).unwrap();
    assert_eq!(fonts.cached_glyphs(), 4);
    assert!(second[0].texture == texture);

    // A new glyph rebuilds the texture.
    let layout = fonts.layout("Hello!", &style, &plain()).unwrap();
    let third = fonts.sprites(&layout, &style, [0.0, 0.0]).unwrap();
    assert!(third[0].texture != texture);
}

#[test]
fn atlas_regions_never_overlap_and_stay_inside_the_texture() {
    let (mut fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 40.0);
    // Enough distinct glyphs at a large size to force the atlas to grow.
    let text: String = ('!'..='~').collect();
    let layout = fonts.layout(&text, &style, &plain()).unwrap();
    let sprites = fonts.sprites(&layout, &style, [0.0, 0.0]).unwrap();
    let size = sprites[0].texture.size();
    assert!(size[0] > 256, "the atlas should have grown");
    let regions: Vec<TextureRegion> = sprites.iter().map(|sprite| sprite.region).collect();
    for region in &regions {
        assert!(region.x + region.width <= size[0] && region.y + region.height <= size[1]);
    }
    for (index, a) in regions.iter().enumerate() {
        for b in &regions[index + 1..] {
            let apart = a.x + a.width <= b.x
                || b.x + b.width <= a.x
                || a.y + a.height <= b.y
                || b.y + b.height <= a.y;
            assert!(apart, "{a:?} overlaps {b:?}");
        }
    }
}

#[test]
fn atlas_pixels_are_white_with_coverage_in_alpha() {
    let (mut fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 16.0);
    let layout = fonts.layout("A", &style, &plain()).unwrap();
    let sprite = fonts
        .sprites(&layout, &style, [0.0, 0.0])
        .unwrap()
        .remove(0);
    let texture: Texture = sprite.texture.clone();
    let [width, _] = texture.size();
    let pixels = &texture.data.pixels;
    let region = sprite.region;
    let mut solid = 0;
    for y in region.y..region.y + region.height {
        for x in region.x..region.x + region.width {
            let offset = ((y * width + x) * 4) as usize;
            assert_eq!(pixels[offset..offset + 3], [255, 255, 255]);
            solid += usize::from(pixels[offset + 3] == 255);
        }
    }
    assert!(solid > 0);
    // The padding ring around the glyph stays transparent.
    let above = (((region.y - 1) * width + region.x) * 4 + 3) as usize;
    assert_eq!(pixels[above], 0);
}

#[test]
fn crisp_text_has_only_fully_on_or_off_pixels() {
    let (mut fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 12.0).crisp();
    let layout = fonts.layout("S", &style, &plain()).unwrap();
    let sprite = fonts
        .sprites(&layout, &style, [0.0, 0.0])
        .unwrap()
        .remove(0);
    assert_eq!(sprite.filter, TextureFilter::Nearest);
    let [width, _] = sprite.texture.size();
    let region = sprite.region;
    for y in region.y..region.y + region.height {
        for x in region.x..region.x + region.width {
            let alpha = sprite.texture.data.pixels[((y * width + x) * 4 + 3) as usize];
            assert!(alpha == 0 || alpha == 255);
        }
    }
}

// ---- Layout ----

#[test]
fn strings_advance_left_to_right_with_spacing() {
    let (fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 16.0);
    let tight = fonts.layout("AAA", &style, &plain()).unwrap();
    let xs: Vec<f32> = tight.glyphs.iter().map(|glyph| glyph.position[0]).collect();
    assert!(xs[0] < xs[1] && xs[1] < xs[2]);
    let advance = fonts.font(id).unwrap().glyph_metrics('A', 16.0).advance;
    assert_eq!(tight.size[0].round(), (advance * 3.0).round());

    let mut spaced_style = style.clone();
    spaced_style.letter_spacing = 4.0;
    let spaced = fonts.layout("AAA", &spaced_style, &plain()).unwrap();
    // Two gaps between three letters; no spacing after the last.
    assert_eq!(spaced.size[0] - tight.size[0], 8.0);
}

#[test]
fn kerning_adjusts_matching_pairs_only() {
    let dir = bitmap_font_dir();
    let mut fonts = Fonts::new();
    let id = fonts.load(dir.path().join("font.toml")).unwrap();
    let mut style = TextStyle::new(id, 6.0);
    let kerned = fonts.layout("AB", &style, &plain()).unwrap();
    // Each glyph advances 5; the AB pair pulls B in by 1.
    assert_eq!(kerned.glyphs[1].position[0], 4.0);
    style.kerning = false;
    let unkerned = fonts.layout("AB", &style, &plain()).unwrap();
    assert_eq!(unkerned.glyphs[1].position[0], 5.0);
    // The reverse pair has no entry.
    style.kerning = true;
    assert_eq!(
        fonts.layout("BA", &style, &plain()).unwrap().glyphs[1].position[0],
        5.0
    );
}

#[test]
fn newlines_start_new_lines() {
    let (fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 16.0);
    let layout = fonts.layout("A\n\nA", &style, &plain()).unwrap();
    assert_eq!(layout.lines.len(), 3);
    assert_eq!(layout.glyphs.len(), 2);
    assert_eq!(layout.lines[1].width, 0.0);
    let line_height = layout.lines[0].height;
    assert_eq!(layout.size[1], line_height * 3.0);
    assert_eq!(
        layout.glyphs[1].position[1] - layout.glyphs[0].position[1],
        line_height * 2.0
    );
    let mut spaced = style.clone();
    spaced.line_spacing = 5.0;
    let layout = fonts.layout("A\nA", &spaced, &plain()).unwrap();
    assert_eq!(layout.lines[1].top - layout.lines[0].top, line_height + 5.0);
}

#[test]
fn measuring_matches_layout_and_ignores_trailing_spaces() {
    let (fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 16.0);
    let size = fonts.measure("Hi", &style, &plain()).unwrap();
    assert_eq!(size, fonts.layout("Hi", &style, &plain()).unwrap().size);
    assert_eq!(fonts.measure("Hi   ", &style, &plain()).unwrap(), size);
    assert_eq!(fonts.measure("", &style, &plain()).unwrap()[0], 0.0);
}

#[test]
fn word_wrapping_breaks_at_spaces_within_the_width() {
    let (fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 8.0);
    // Press Start 2P is monospaced: every glyph advances 8 pixels.
    let options = TextLayoutOptions {
        max_width: Some(64.0),
        ..plain()
    };
    let layout = fonts.layout("aaa bbb ccc ddd", &style, &options).unwrap();
    assert_eq!(layout.lines.len(), 2);
    assert!(layout.lines.iter().all(|line| line.width <= 64.0));
    // Each line holds two words, so ccc starts the second line.
    let c = layout.glyphs.iter().find(|g| g.ch == 'c').unwrap();
    assert_eq!(c.position[0], 0.0);

    // A word wider than the box is broken mid-word.
    let narrow = TextLayoutOptions {
        max_width: Some(24.0),
        ..plain()
    };
    let layout = fonts.layout("abcdefgh", &style, &narrow).unwrap();
    assert_eq!(layout.lines.len(), 3);
    assert!(layout.lines.iter().all(|line| line.width <= 24.0));
}

#[test]
fn alignment_positions_lines_within_the_box() {
    let (fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 8.0);
    let layout_for = |align| {
        fonts
            .layout(
                "aaaa\naa",
                &style,
                &TextLayoutOptions {
                    max_width: Some(40.0),
                    align,
                },
            )
            .unwrap()
    };
    // Second line is 16 wide in a 40 wide box.
    assert_eq!(layout_for(TextAlign::Left).lines[1].x, 0.0);
    assert_eq!(layout_for(TextAlign::Center).lines[1].x, 12.0);
    assert_eq!(layout_for(TextAlign::Right).lines[1].x, 24.0);
    let right = layout_for(TextAlign::Right);
    assert_eq!(right.glyphs[4].position[0], 24.0);
}

#[test]
fn invalid_styles_and_options_are_rejected() {
    let (fonts, id) = fonts_with_vector();
    let bad_size = TextStyle::new(id, 0.0);
    assert!(fonts.layout("a", &bad_size, &plain()).is_err());
    let mut bad_color = TextStyle::new(id, 8.0);
    bad_color.color = [2.0, 0.0, 0.0, 1.0];
    assert!(fonts.layout("a", &bad_color, &plain()).is_err());
    let mut no_fonts = TextStyle::new(id, 8.0);
    no_fonts.fonts.clear();
    assert!(fonts.layout("a", &no_fonts, &plain()).is_err());
    let missing = TextStyle::new(FontId(9), 8.0);
    assert!(matches!(
        fonts.layout("a", &missing, &plain()),
        Err(TextError::UnknownFont(9))
    ));
    let wide = TextLayoutOptions {
        max_width: Some(-1.0),
        ..plain()
    };
    assert!(fonts.layout("a", &TextStyle::new(id, 8.0), &wide).is_err());
}

// ---- Styling ----

#[test]
fn sizes_and_colors_reach_the_sprites() {
    let (mut fonts, id) = fonts_with_vector();
    let small = TextStyle::new(id, 8.0).with_color([1.0, 0.5, 0.25, 0.5]);
    let layout = fonts.layout("A", &small, &plain()).unwrap();
    let sprite = fonts
        .sprites(&layout, &small, [10.0, 20.0])
        .unwrap()
        .remove(0);
    assert_eq!(sprite.tint, [1.0, 0.5, 0.25]);
    assert_eq!(sprite.opacity, 0.5);
    // y grows upward in the scene, so text hangs below its anchor.
    assert!(sprite.position[1] < 20.0);
    assert!(sprite.position[0] >= 10.0);
    let big = TextStyle::new(id, 32.0);
    let big_layout = fonts.layout("A", &big, &plain()).unwrap();
    assert!(big_layout.size[0] > layout.size[0] * 3.0);
}

#[test]
fn shadows_and_outlines_add_copies_underneath() {
    let (mut fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 16.0)
        .with_shadow([2.0, 2.0], [0.0, 0.0, 0.0, 0.5])
        .with_outline(1.0, [0.0, 0.0, 1.0, 1.0]);
    let layout = fonts.layout("A", &style, &plain()).unwrap();
    let sprites = fonts.sprites(&layout, &style, [0.0, 0.0]).unwrap();
    // One shadow, eight outline offsets, then the text itself.
    assert_eq!(sprites.len(), 10);
    let text = &sprites[9];
    assert_eq!(text.tint, [1.0, 1.0, 1.0]);
    let shadow = &sprites[0];
    assert_eq!(shadow.opacity, 0.5);
    // The shadow sits 2 right and 2 down (lower y) from the text.
    assert_eq!(shadow.position[0] - text.position[0], 2.0);
    assert_eq!(text.position[1] - shadow.position[1], 2.0);
    assert!(sprites[1..9].iter().all(|s| s.tint == [0.0, 0.0, 1.0]));
}

#[test]
fn bitmap_fonts_draw_as_crisp_scaled_sprites() {
    let dir = bitmap_font_dir();
    let mut fonts = Fonts::new();
    let id = fonts.load(dir.path().join("font.toml")).unwrap();
    let style = TextStyle::new(id, 12.0).crisp();
    let layout = fonts.layout("AB", &style, &plain()).unwrap();
    let sprites = fonts.sprites(&layout, &style, [0.0, 0.0]).unwrap();
    assert_eq!(sprites.len(), 2);
    assert_eq!((sprites[0].size[0], sprites[0].size[1]), (8.0, 12.0));
}

// ---- Rich text ----

#[test]
fn rich_text_changes_color_and_size_between_tags() {
    let (fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 8.0);
    let layout = fonts
        .layout_rich(
            "a[color=#ff0000]b[size=16]c[/size][/color]d [[e",
            &style,
            &plain(),
        )
        .unwrap();
    let glyphs = &layout.glyphs;
    assert_eq!(glyphs.iter().map(|g| g.ch).collect::<String>(), "abcd[e");
    assert_eq!(glyphs[0].color, [1.0; 4]);
    assert_eq!(glyphs[1].color, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(glyphs[2].size, 16.0);
    assert_eq!(glyphs[2].color, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!((glyphs[3].size, glyphs[3].color), (8.0, [1.0; 4]));
    // Mixed sizes share a baseline: the larger glyph is taller, not lower.
    let bottom = |g: &PositionedGlyph| g.position[1] + g.height as f32;
    assert!((bottom(&glyphs[1]) - bottom(&glyphs[2])).abs() <= 1.0);
}

#[test]
fn bad_markup_is_an_error() {
    let (fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 8.0);
    for markup in [
        "[bold]x",
        "[color=nope]x",
        "[color=#12]x",
        "x[/color]",
        "[color=red]x[/size]",
        "[size=abc]x",
        "[color=red",
    ] {
        assert!(
            matches!(
                fonts.layout_rich(markup, &style, &plain()),
                Err(TextError::Markup(_))
            ),
            "{markup}"
        );
    }
}

// ---- Fallbacks ----

#[test]
fn missing_characters_use_the_next_font_in_the_chain() {
    let dir = bitmap_font_dir();
    let mut fonts = Fonts::new();
    let bitmap = fonts.load(dir.path().join("font.toml")).unwrap();
    let vector = fonts.load(font_path()).unwrap();
    // The bitmap font only has 'A' and 'B'.
    let style = TextStyle::new(bitmap, 8.0).with_fallback(vector);
    let layout = fonts.layout("AzB", &style, &plain()).unwrap();
    let used: Vec<FontId> = layout.glyphs.iter().map(|glyph| glyph.font).collect();
    assert_eq!(used, [bitmap, vector, bitmap]);
    // Without the fallback, the primary font draws its own stand-in.
    let alone = TextStyle::new(bitmap, 8.0);
    let layout = fonts.layout("z", &alone, &plain()).unwrap();
    assert_eq!(layout.glyphs[0].font, bitmap);
}

#[test]
fn non_ascii_characters_are_laid_out_one_scalar_at_a_time() {
    let (fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 8.0);
    // Characters no font covers do not panic and still take up space.
    let layout = fonts.layout("a\u{4e2d}b", &style, &plain()).unwrap();
    assert_eq!(layout.glyphs.len(), 3);
    assert!(layout.size[0] > 0.0);
}

// ---- Drawing ----

#[test]
fn draw_submits_sprites_to_the_scene_atomically() {
    let (mut fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 16.0);
    let mut scene = RenderScene::default();
    let before = scene.clone();
    fonts
        .draw_text(
            &mut scene,
            "Hi",
            &style,
            &plain(),
            [0.0, 0.0],
            DrawOptions::default(),
        )
        .unwrap();
    assert_ne!(scene, before);

    let mut scene = RenderScene::default();
    let mut bad = style.clone();
    bad.color = [f32::NAN; 4];
    assert!(
        fonts
            .draw_text(
                &mut scene,
                "Hi",
                &bad,
                &plain(),
                [0.0, 0.0],
                DrawOptions::default()
            )
            .is_err()
    );
    assert_eq!(scene, RenderScene::default());
}

// ---- Shaping and bidirectional text ----

fn arabic_path() -> PathBuf {
    font_path().with_file_name("NotoSansArabic.ttf")
}

fn arabic_fonts() -> (Fonts, FontId) {
    let mut fonts = Fonts::new();
    let id = fonts.load(arabic_path()).unwrap();
    (fonts, id)
}

// Glyph x positions sorted left to right, paired with the glyph id.
fn visual_glyphs(layout: &TextLayout) -> Vec<(f32, u32)> {
    let mut glyphs: Vec<_> = layout
        .glyphs
        .iter()
        .map(|g| (g.position[0], g.glyph))
        .collect();
    glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
    glyphs
}

#[test]
fn arabic_letters_take_joined_forms() {
    let (fonts, id) = arabic_fonts();
    let style = TextStyle::new(id, 24.0);
    // Lam alone, then lam followed by another lam: the first one must become
    // an initial form, which is a different glyph from the isolated one.
    let alone = fonts.layout("\u{644}", &style, &plain()).unwrap();
    let joined = fonts.layout("\u{644}\u{644}", &style, &plain()).unwrap();
    assert_eq!(alone.glyphs.len(), 1);
    assert_eq!(joined.glyphs.len(), 2);
    // Glyphs come back in visual order, so the first lam is the rightmost.
    let first = joined
        .glyphs
        .iter()
        .max_by(|a, b| a.position[0].total_cmp(&b.position[0]))
        .unwrap();
    assert_ne!(first.glyph, alone.glyphs[0].glyph);
}

#[test]
fn right_to_left_text_reads_from_the_right() {
    let (fonts, id) = arabic_fonts();
    let style = TextStyle::new(id, 24.0);
    // Layout returns glyphs in visual order: the first typed letter is on the right.
    let layout = fonts
        .layout("\u{627}\u{62f}\u{631}", &style, &plain())
        .unwrap();
    assert_eq!(layout.glyphs.len(), 3);
    let chars: Vec<char> = layout.glyphs.iter().map(|g| g.ch).collect();
    assert_eq!(chars, vec!['\u{631}', '\u{62f}', '\u{627}']);
    assert!(layout.glyphs[0].position[0] < layout.glyphs[2].position[0]);
}

#[test]
fn mixed_directions_keep_latin_runs_left_to_right() {
    let (mut fonts, arabic) = arabic_fonts();
    let latin = fonts.load(font_path()).unwrap();
    let mut style = TextStyle::new(latin, 16.0);
    style.fonts.push(arabic);
    let layout = fonts
        .layout("ab \u{627}\u{62f}\u{631} cd", &style, &plain())
        .unwrap();
    // Left-to-right paragraph: "ab" first, "cd" last, Arabic reversed between.
    let chars: Vec<char> = {
        let mut glyphs: Vec<_> = layout.glyphs.iter().collect();
        glyphs.sort_by(|a, b| a.position[0].total_cmp(&b.position[0]));
        glyphs.iter().map(|g| g.ch).collect()
    };
    assert_eq!(
        chars,
        vec!['a', 'b', '\u{631}', '\u{62f}', '\u{627}', 'c', 'd']
    );
}

#[test]
fn shaping_distinguishes_scripts_but_keeps_latin_unchanged() {
    let (fonts, id) = fonts_with_vector();
    let style = TextStyle::new(id, 16.0);
    let layout = fonts.layout("ab", &style, &plain()).unwrap();
    assert_eq!(visual_glyphs(&layout).len(), 2);
    assert_eq!(layout.glyphs[0].ch, 'a');
    assert_eq!(layout.glyphs[1].ch, 'b');
}

// ---- Asset manager and ECS integration ----

fn asset_root() -> PathBuf {
    font_path()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn fonts_load_through_the_asset_manager_and_share() {
    let mut assets = AssetManager::new(asset_root());
    let mut fonts = Fonts::new();
    let a = fonts
        .load_asset(&mut assets, "fonts/PressStart2P-Regular.ttf")
        .unwrap();
    let b = fonts
        .load_asset(&mut assets, "fonts/PressStart2P-Regular.ttf")
        .unwrap();
    assert_ne!(a, b);
    assert!(fonts.font(a).unwrap().has_glyph('A'));
    assert!(std::ptr::eq(fonts.font(a).unwrap(), fonts.font(b).unwrap()));
}

#[test]
fn missing_font_assets_report_errors() {
    let mut assets = AssetManager::new(asset_root());
    let mut fonts = Fonts::new();
    assert!(matches!(
        fonts.load_asset(&mut assets, "fonts/nope.ttf"),
        Err(TextError::Asset(_))
    ));
}

#[test]
fn bitmap_font_images_are_tracked_as_dependencies() {
    let dir = bitmap_font_dir();
    let mut assets = AssetManager::new(dir.path());
    let handle = assets.load::<Font>("font.toml").unwrap();
    let dependencies = assets.dependencies(&handle);
    assert!(dependencies.iter().any(|path| path.ends_with("font.png")));
}

#[test]
fn hot_reloaded_fonts_replace_the_old_one_and_clear_the_atlas() {
    let dir = bitmap_font_dir();
    let mut assets = AssetManager::new(dir.path());
    let mut fonts = Fonts::new();
    let id = fonts.load_asset(&mut assets, "font.toml").unwrap();
    let style = TextStyle::new(id, 6.0);
    let mut scene = RenderScene::default();
    fonts
        .draw_text(
            &mut scene,
            "A",
            &style,
            &plain(),
            [0.0; 2],
            DrawOptions::default(),
        )
        .unwrap();
    assert_eq!(fonts.cached_glyphs(), 1);
    assert_eq!(fonts.sync_assets(&assets), 0);

    // Rewrite the font so its spacing differs, then wait for the reload.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let toml = std::fs::read_to_string(dir.path().join("font.toml")).unwrap();
    std::fs::write(
        dir.path().join("font.toml"),
        toml.replace("spacing = 1", "spacing = 3"),
    )
    .unwrap();
    assert!(assets.reload_changed() > 0);
    let mut changed = 0;
    for _ in 0..200 {
        assets.update();
        changed = fonts.sync_assets(&assets);
        if changed > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(changed, 1);
    assert_eq!(fonts.cached_glyphs(), 0);
}

fn text_world() -> (World, FontId) {
    let mut fonts = Fonts::new();
    let id = fonts.load(font_path()).unwrap();
    let mut world = World::new();
    world.insert_resource(fonts);
    (world, id)
}

#[test]
fn text_components_draw_at_their_entity_position() {
    let (mut world, id) = text_world();
    let entity = world.spawn().unwrap();
    world
        .insert(
            entity,
            crate::Transform2d {
                position: glam::Vec2::new(10.0, 20.0),
                ..Default::default()
            },
        )
        .unwrap();
    world
        .insert(entity, Text::new("Hi", TextStyle::new(id, 8.0)))
        .unwrap();
    let mut scene = RenderScene::default();
    assert_eq!(world.draw_text(&mut scene).unwrap(), 1);
    assert_ne!(scene, RenderScene::default());

    // Hidden entities draw nothing.
    world.insert(entity, crate::Visibility(false)).unwrap();
    let mut hidden = RenderScene::default();
    assert_eq!(world.draw_text(&mut hidden).unwrap(), 0);
    assert_eq!(hidden, RenderScene::default());
}

#[test]
fn text_offsets_move_the_drawn_text() {
    let (mut world, id) = text_world();
    let entity = world.spawn().unwrap();
    world.insert(entity, crate::Transform2d::default()).unwrap();
    let text = Text::new("Hi", TextStyle::new(id, 8.0));
    world.insert(entity, text.clone()).unwrap();
    let mut first = RenderScene::default();
    world.draw_text(&mut first).unwrap();
    world.insert(entity, text.with_offset([5.0, 0.0])).unwrap();
    let mut second = RenderScene::default();
    world.draw_text(&mut second).unwrap();
    assert_ne!(first, second);
}

#[test]
fn drawing_text_without_fonts_does_nothing() {
    let mut world = World::new();
    let entity = world.spawn().unwrap();
    world
        .insert(entity, Text::new("Hi", TextStyle::new(FontId(0), 8.0)))
        .unwrap();
    let mut scene = RenderScene::default();
    assert_eq!(world.draw_text(&mut scene).unwrap(), 0);
}

#[test]
fn font_system_runs_with_and_without_assets() {
    let (mut world, _) = text_world();
    font_system(&mut world).unwrap();
    world.insert_resource(AssetManager::new(asset_root()));
    font_system(&mut world).unwrap();
}
