//! Native math and Mermaid in Markdown previews.

use gpui::{prelude::*, *};
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin, markdown_ast::Node,
};
use rakit_core::{i18n::t, theme::Theme};
use std::{
    collections::HashMap,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Inline,
    Math,
    Mermaid,
}

fn visual(node: &Node) -> Option<(Kind, &str)> {
    match node {
        Node::InlineMath(math) => Some((Kind::Inline, &math.value)),
        Node::Math(math) => Some((Kind::Math, &math.value)),
        Node::Code(code) if code.lang.as_deref() == Some("mermaid") => {
            Some((Kind::Mermaid, &code.value))
        }
        _ => None,
    }
}

struct Raster {
    image: Arc<Image>,
    width: f32,
    height: f32,
    baseline: f32,
}

type Images = HashMap<(Kind, String), Raster>;

#[derive(Default)]
pub(crate) struct Preview {
    source: String,
    appearance: (bool, u32),
    images: Arc<Images>,
    pending: bool,
    stop: Arc<AtomicBool>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Preview {
    pub(crate) fn prepare<T: 'static>(
        &mut self,
        source: String,
        theme: Theme,
        cx: &mut Context<T>,
        visuals: fn(&mut T) -> &mut Preview,
    ) {
        if self.pending || self.source == source && self.appearance == (theme.dark, theme.text) {
            return;
        }
        self.pending = true;
        self.source = source.clone();
        self.appearance = (theme.dark, theme.text);
        self.images = Arc::default();
        let stop = self.stop.clone();
        let task = cx.background_spawn(async move { prepare_images(&source, theme, &stop) });
        cx.spawn(async move |view, cx| {
            let images = Arc::new(task.await);
            let _ = view.update(cx, |view, cx| {
                let preview = visuals(view);
                preview.pending = false;
                preview.images = images;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn extensions(&self, theme: Theme) -> MarkdownExtensions {
        let images = if self.appearance == (theme.dark, theme.text) {
            self.images.clone()
        } else {
            Arc::default()
        };
        MarkdownExtensions::default()
            .raw_html(false)
            .plugin(Plugin {
                block: false,
                images: images.clone(),
            })
            .plugin(Plugin {
                block: true,
                images,
            })
    }
}

struct Plugin {
    block: bool,
    images: Arc<Images>,
}

impl MarkdownPlugin for Plugin {
    fn is_block(&self) -> bool {
        self.block
    }

    fn name(&self) -> &str {
        if self.block {
            "rakit-display"
        } else {
            "rakit-inline"
        }
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let source = cx.node_source(node).unwrap_or_default();
        match node {
            Node::Image(image) if !self.block => {
                return Some(
                    MarkdownNode::new(self.name(), ())
                        .text(if image.alt.is_empty() {
                            t("Image")
                        } else {
                            &image.alt
                        })
                        .markdown(source),
                );
            }
            Node::ImageReference(image) if !self.block => {
                return Some(
                    MarkdownNode::new(self.name(), ())
                        .text(if image.alt.is_empty() {
                            t("Image")
                        } else {
                            &image.alt
                        })
                        .markdown(source),
                );
            }
            _ => {}
        }
        let (kind, text) = visual(node)?;
        if self.block == (kind == Kind::Inline) {
            return None;
        }
        Some(
            MarkdownNode::new(self.name(), (kind, text.to_owned()))
                .text(source)
                .markdown(source),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Some(image) = node
            .data::<(Kind, String)>()
            .and_then(|key| self.images.get(key))
        else {
            return div().child(node.as_text().to_owned());
        };
        div().w_full().overflow_x_hidden().child(
            img(image.image.clone())
                .with_fallback(|| {
                    div()
                        .child(t("Unable to render diagram."))
                        .into_any_element()
                })
                .w(px(image.width))
                .h(px(image.height))
                .max_w_full()
                .object_fit(ObjectFit::Contain),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _: &mut Window,
        _: &mut App,
    ) -> Option<InlineElement> {
        let image = self.images.get(node.data::<(Kind, String)>()?)?;
        let scale = context.font_size() / 14.;
        Some(
            InlineElement::new(
                img(image.image.clone())
                    .w(scale * image.width)
                    .h(scale * image.height),
            )
            .with_baseline(scale * image.baseline),
        )
    }
}

fn prepare_images(source: &str, theme: Theme, stop: &AtomicBool) -> Images {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let Ok(root) = markdown::to_mdast(source, &options) else {
        return Images::new();
    };
    let mut nodes = vec![&root];
    let mut images = Images::new();
    let mut count = 0;
    while let Some(node) = nodes.pop() {
        if stop.load(Ordering::Acquire) || count == 32 {
            break;
        }
        if let Some((kind, text)) = visual(node) {
            let key = (kind, text.to_owned());
            if let std::collections::hash_map::Entry::Vacant(entry) = images.entry(key) {
                count += 1;
                let raster = if kind == Kind::Mermaid {
                    render_mermaid(text, theme.dark)
                } else {
                    render_math(text, kind, theme.text)
                };
                if let Some(raster) = raster {
                    entry.insert(raster);
                }
            }
        }
        if let Some(children) = node.children() {
            nodes.extend(children.iter().rev());
        }
    }
    images
}

fn render_math(text: &str, kind: Kind, foreground: u32) -> Option<Raster> {
    use ratex_types::{color::Color, math_style::MathStyle};

    if text.len() > 512 || text.bytes().filter(|&byte| byte == b'{').count() > 48 {
        return None;
    }
    let color = Color::from_hex(&format!("#{foreground:06x}"))?;
    let style = if kind == Kind::Inline {
        MathStyle::Text
    } else {
        MathStyle::Display
    };
    let options = ratex_layout::LayoutOptions::default()
        .with_style(style)
        .with_color(color);
    let nodes = ratex_parser::parse(text).ok()?;
    let list = ratex_layout::to_display_list(&ratex_layout::layout(&nodes, &options));
    let size = if kind == Kind::Inline { 14. } else { 18. };
    if list.width > 80. || list.height + list.depth > 20. {
        return None;
    }
    let png = ratex_render::render_to_png(
        &list,
        &ratex_render::RenderOptions {
            font_size: size,
            padding: 1.,
            device_pixel_ratio: 2.,
            background_color: Color::new(0., 0., 0., 0.),
            ..Default::default()
        },
    )
    .ok()?;
    let width = u32::from_be_bytes(png.get(16..20)?.try_into().ok()?) as f32 / 2.;
    let height = u32::from_be_bytes(png.get(20..24)?.try_into().ok()?) as f32 / 2.;
    Some(Raster {
        image: Arc::new(Image::from_bytes(ImageFormat::Png, png)),
        width,
        height,
        baseline: list.height as f32 * size + 1.,
    })
}

fn render_mermaid(text: &str, dark: bool) -> Option<Raster> {
    use resvg::{tiny_skia, usvg};

    if text.len() > 16_000 || text.lines().count() > 512 {
        return None;
    }
    let mut options = mermaid_rs_renderer::RenderOptions::mermaid_default();
    if dark {
        options.theme = mermaid_rs_renderer::Theme::dark();
    }
    let svg = mermaid_rs_renderer::render_with_options(text, options).ok()?;
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let options = usvg::Options {
        fontdb: FONTS
            .get_or_init(|| {
                let mut fonts = usvg::fontdb::Database::new();
                fonts.load_system_fonts();
                Arc::new(fonts)
            })
            .clone(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &options).ok()?;
    let size = tree.size();
    let scale = (1600. / size.width()).min(1200. / size.height()).min(2.);
    let mut pixmap = tiny_skia::Pixmap::new(
        (scale * size.width()).ceil() as u32,
        (scale * size.height()).ceil() as u32,
    )?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let image = Arc::new(Image::from_bytes(
        ImageFormat::Png,
        pixmap.encode_png().ok()?,
    ));
    Some(Raster {
        image,
        width: (scale * size.width()).min(800.),
        height: (scale * size.height()).min(600.),
        baseline: 0.,
    })
}

#[cfg(test)]
mod tests {
    use super::{Kind, render_math, render_mermaid};

    #[test]
    fn renders_formulae_and_flowcharts_without_web_content() {
        assert!(render_math(r"\frac{a}{b}", Kind::Inline, 0xffffff).is_some());
        assert!(render_mermaid("flowchart LR\n  A --> B", true).is_some());
        assert!(render_mermaid(&"a".repeat(16_001), false).is_none());
    }
}
