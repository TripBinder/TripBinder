use std::{borrow::Cow, collections::HashMap, fs, path::Path};

use krilla::{
    action::{Action, LinkAction},
    annotation::{LinkAnnotation, Target},
    color::rgb,
    geom::{Point, Rect, Size, Transform},
    image::Image,
    metadata::Metadata,
    page::PageSettings,
    paint::Fill,
    text::{Font, GlyphId, KrillaGlyph, Tag, TextDirection},
    Document,
};
use parley::{
    style::{FontFamily, FontStack, FontWeight, LineHeight, StyleProperty},
    FontContext, LayoutContext,
};
use tripbinder::journey::ImageKind;

use crate::{Paper, PdfError};

const MARGIN: f32 = 48.0;

pub(super) enum Block<'a> {
    Text {
        value: String,
        level: u8,
        link: Option<String>,
    },
    Image {
        bytes: &'a [u8],
        kind: ImageKind,
        caption: &'a str,
    },
}

struct TextRun {
    x: f32,
    font: Font,
    size: f32,
    glyphs: Vec<KrillaGlyph>,
}

enum Item {
    Text {
        y: f32,
        value: std::sync::Arc<str>,
        runs: Vec<TextRun>,
        color: rgb::Color,
    },
    Image {
        x: f32,
        y: f32,
        size: Size,
        image: Image,
    },
}

struct Renderer {
    document: Document,
    fonts: FontContext,
    stack: FontStack<'static>,
    layout: LayoutContext<()>,
    font_cache: HashMap<(u64, u32, u16), Font>,
    width: f32,
    height: f32,
    cursor: f32,
    page_number: usize,
    items: Vec<Item>,
    links: Vec<LinkAnnotation>,
}

pub(super) fn render(
    title: &str,
    paper: Paper,
    font_path: Option<&Path>,
    blocks: Vec<Block<'_>>,
) -> Result<Vec<u8>, PdfError> {
    let (width, height) = match paper {
        Paper::A4 => (595.28, 841.89),
        Paper::Letter => (612.0, 792.0),
    };
    let (fonts, stack) = load_fonts(font_path)?;
    let mut document = Document::new();
    document.set_metadata(Metadata::new().title(title.to_owned()));
    let mut renderer = Renderer {
        document,
        fonts,
        stack,
        layout: LayoutContext::new(),
        font_cache: HashMap::new(),
        width,
        height,
        cursor: MARGIN,
        page_number: 0,
        items: Vec::new(),
        links: Vec::new(),
    };
    for block in blocks {
        match block {
            Block::Text { value, level, link } => renderer.text(value, level, link.as_deref())?,
            Block::Image {
                bytes,
                kind,
                caption,
            } => renderer.image(bytes, kind, caption)?,
        }
    }
    renderer.flush_page();
    renderer
        .document
        .finish()
        .map_err(|error| PdfError::Render(format!("{error:?}")))
}

impl Renderer {
    fn text(&mut self, value: String, level: u8, link: Option<&str>) -> Result<(), PdfError> {
        let (size, before, after) = match level {
            1 => (24.0, 0.0, 7.0),
            2 => (16.0, 14.0, 5.0),
            3 => (12.0, 7.0, 2.0),
            _ => (10.5, 0.0, 3.0),
        };
        let color = if link.is_some() {
            rgb::Color::new(28, 82, 145)
        } else if level > 0 {
            rgb::Color::new(18, 42, 62)
        } else {
            rgb::Color::new(33, 41, 48)
        };
        let value: std::sync::Arc<str> = value
            .chars()
            .map(|ch| {
                if ch.is_control() && ch != '\n' {
                    ' '
                } else {
                    ch
                }
            })
            .collect::<String>()
            .into();
        let mut builder = self
            .layout
            .ranged_builder(&mut self.fonts, &value, 1.0, false);
        builder.push_default(StyleProperty::FontStack(self.stack.clone()));
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
            1.45,
        )));
        if level > 0 {
            builder.push_default(StyleProperty::FontWeight(FontWeight::BOLD));
        }
        let mut layout = builder.build(&value);
        layout.break_all_lines(Some(self.width - MARGIN * 2.0));
        self.ensure_space(before + size * 1.45 + if level > 0 { 15.0 } else { 0.0 });
        self.cursor += before;
        for line in layout.lines() {
            let metrics = line.metrics();
            self.ensure_space(metrics.line_height);
            let mut runs = Vec::new();
            let mut x = MARGIN + metrics.offset;
            for run in line.runs() {
                let font_size = run.font_size();
                let font = run.font().clone();
                let (data, id) = font.data.into_raw_parts();
                let weight = if run.normalized_coords().is_empty() {
                    0
                } else if level > 0 {
                    700
                } else {
                    400
                };
                let key = (id, font.index, weight);
                if let std::collections::hash_map::Entry::Vacant(entry) = self.font_cache.entry(key)
                {
                    let data = data.into();
                    let krilla_font = if weight == 0 {
                        Font::new(data, font.index)
                    } else {
                        Font::new_variable(
                            data,
                            font.index,
                            &[(Tag::new(b"wght"), f32::from(weight))],
                        )
                    }
                    .ok_or(PdfError::UnsupportedFont)?;
                    entry.insert(krilla_font);
                }
                let start = x;
                let mut glyphs: Vec<KrillaGlyph> = Vec::new();
                for cluster in run.visual_clusters() {
                    if cluster.is_ligature_continuation() {
                        if let Some(glyph) = glyphs.last_mut() {
                            let range = cluster.text_range();
                            glyph.text_range.start = glyph.text_range.start.min(range.start);
                            glyph.text_range.end = glyph.text_range.end.max(range.end);
                        }
                        continue;
                    }
                    for glyph in cluster.glyphs() {
                        glyphs.push(KrillaGlyph::new(
                            GlyphId::new(glyph.id),
                            glyph.advance / font_size,
                            glyph.x / font_size,
                            glyph.y / font_size,
                            0.0,
                            cluster.text_range(),
                            None,
                        ));
                        x += glyph.advance;
                    }
                }
                runs.push(TextRun {
                    x: start,
                    font: self.font_cache[&key].clone(),
                    size: font_size,
                    glyphs,
                });
            }
            if let Some(uri) = link {
                if let Some(rect) =
                    Rect::from_xywh(MARGIN, self.cursor, x - MARGIN, metrics.line_height)
                {
                    self.links.push(LinkAnnotation::new(
                        rect,
                        Target::Action(Action::Link(LinkAction::new(uri.to_owned()))),
                    ));
                }
            }
            self.items.push(Item::Text {
                y: self.cursor + metrics.baseline - metrics.min_coord,
                value: value.clone(),
                runs,
                color,
            });
            self.cursor += metrics.line_height;
        }
        self.cursor += after;
        Ok(())
    }

    fn image(&mut self, bytes: &[u8], kind: ImageKind, caption: &str) -> Result<(), PdfError> {
        let image = match kind {
            ImageKind::Jpeg => Image::from_jpeg(bytes.to_vec().into(), false),
            ImageKind::Png => Image::from_png(bytes.to_vec().into(), false),
        }
        .map_err(PdfError::Render)?;
        let (width, height) = image.size();
        let scale = ((self.width - MARGIN * 2.0) / width as f32).min(375.0 / height as f32);
        let size = Size::from_wh(width as f32 * scale, height as f32 * scale)
            .ok_or_else(|| PdfError::Render("invalid image size".into()))?;
        self.ensure_space(size.height() + 32.0);
        self.cursor += 6.0;
        self.items.push(Item::Image {
            x: MARGIN,
            y: self.cursor,
            size,
            image,
        });
        self.cursor += size.height() + 5.0;
        self.text(caption.to_owned(), 0, None)
    }

    fn ensure_space(&mut self, height: f32) {
        if !self.items.is_empty() && self.cursor + height > self.height - MARGIN {
            self.flush_page();
        }
    }

    fn flush_page(&mut self) {
        self.page_number += 1;
        let mut page = self.document.start_page_with(
            PageSettings::from_wh(self.width, self.height).expect("fixed paper size"),
        );
        let mut surface = page.surface();
        let footer_font = self.items.iter().find_map(|item| match item {
            Item::Text { runs, .. } => runs.first().map(|run| run.font.clone()),
            Item::Image { .. } => None,
        });
        for item in self.items.drain(..) {
            match item {
                Item::Text {
                    y,
                    value,
                    runs,
                    color,
                } => {
                    surface.set_fill(Some(Fill {
                        paint: color.into(),
                        ..Fill::default()
                    }));
                    for run in runs {
                        surface.draw_glyphs(
                            Point::from_xy(run.x, y),
                            &run.glyphs,
                            run.font,
                            &value,
                            run.size,
                            false,
                        );
                    }
                }
                Item::Image { x, y, size, image } => {
                    surface.push_transform(&Transform::from_translate(x, y));
                    surface.draw_image(image, size);
                    surface.pop();
                }
            }
        }
        if let Some(font) = footer_font {
            surface.set_fill(Some(Fill {
                paint: rgb::Color::new(100, 110, 120).into(),
                ..Fill::default()
            }));
            surface.draw_text(
                Point::from_xy(self.width / 2.0, self.height - 22.0),
                font,
                9.0,
                &self.page_number.to_string(),
                false,
                TextDirection::Auto,
            );
        }
        surface.finish();
        for link in self.links.drain(..) {
            page.add_annotation(link.into());
        }
        page.finish();
        self.cursor = MARGIN;
    }
}

fn load_fonts(path: Option<&Path>) -> Result<(FontContext, FontStack<'static>), PdfError> {
    let mut context = FontContext::default();
    if let Some(path) = path {
        if path.is_dir() {
            register_directory(&mut context, path)?;
        } else {
            let data = fs::read(path).map_err(|source| PdfError::FontFile {
                path: path.into(),
                source,
            })?;
            if context
                .collection
                .register_fonts(data.into(), None)
                .is_empty()
            {
                return Err(PdfError::UnsupportedFont);
            }
        }
    } else {
        // The Rust renderer reads font files directly. Common system fonts are
        // enough for the default Latin/CJK use case without a fontconfig service.
        for path in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/Helvetica.ttc",
        ] {
            if let Ok(data) = fs::read(path) {
                context.collection.register_fonts(data.into(), None);
            }
        }
        if let Some(windows) = std::env::var_os("WINDIR") {
            for font in ["msyh.ttc", "arial.ttf"] {
                if let Ok(data) = fs::read(Path::new(&windows).join("Fonts").join(font)) {
                    context.collection.register_fonts(data.into(), None);
                }
            }
        }
    }
    let available = context
        .collection
        .family_names()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if available.is_empty() {
        return Err(PdfError::NoFonts);
    }
    let mut families = [
        "Noto Sans CJK SC",
        "Noto Sans SC",
        "PingFang SC",
        "Microsoft YaHei",
        "DejaVu Sans",
        "Liberation Sans",
        "Arial",
        "Helvetica",
    ]
    .into_iter()
    .filter(|name| {
        available
            .iter()
            .any(|other| other.eq_ignore_ascii_case(name))
    })
    .map(|name| FontFamily::Named(Cow::Borrowed(name)))
    .collect::<Vec<_>>();
    for name in available {
        if !families.iter().any(|family| matches!(family, FontFamily::Named(other) if other.eq_ignore_ascii_case(&name))) {
            families.push(FontFamily::Named(Cow::Owned(name)));
        }
    }
    Ok((context, FontStack::List(Cow::Owned(families))))
}

fn register_directory(context: &mut FontContext, path: &Path) -> Result<(), PdfError> {
    let mut files = fs::read_dir(path)
        .map_err(|source| PdfError::FontFile {
            path: path.into(),
            source,
        })?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    files.sort();
    for file in files {
        if file.is_dir() && !file.symlink_metadata()?.is_symlink() {
            register_directory(context, &file)?;
        } else if file
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                ["ttf", "otf", "ttc", "otc"]
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
            })
        {
            context
                .collection
                .register_fonts(fs::read(file)?.into(), None);
        }
    }
    Ok(())
}
