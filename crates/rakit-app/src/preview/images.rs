//! Markdown previews never fetch pictures: each one shows as its text.

use gpui::{prelude::*, *};
use gpui_kit::component::text::{
    MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast::Node,
};
use rakit_core::i18n::t;

pub(crate) fn extensions() -> MarkdownExtensions {
    MarkdownExtensions::default()
        .raw_html(false)
        .plugin(TextOnly)
}

struct TextOnly;

impl MarkdownPlugin for TextOnly {
    fn is_block(&self) -> bool {
        false
    }

    fn name(&self) -> &str {
        "rakit-image"
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let alt = match node {
            Node::Image(image) => &image.alt,
            Node::ImageReference(image) => &image.alt,
            _ => return None,
        };
        Some(
            MarkdownNode::new(self.name(), ())
                .text(if alt.is_empty() { t("Image") } else { alt })
                .markdown(cx.node_source(node).unwrap_or_default()),
        )
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().child(node.as_text().to_owned())
    }
}
