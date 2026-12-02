use crate::node::{Align, Direction, Justify, NodeKind, UiNode};
use crate::theme::{Color, ThemeTokens};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x
            && px <= self.x + self.width
            && py >= self.y
            && py <= self.y + self.height
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DrawCommand {
    GlassRect {
        rect: Rect,
        radius: f32,
        tint: Color,
        border: Color,
    },
    SolidRect {
        rect: Rect,
        radius: f32,
        color: Color,
    },
    Text {
        rect: Rect,
        content: String,
        font_size: f32,
        color: Color,
    },
}

#[derive(Debug, Clone)]
pub struct LayoutOutput {
    pub commands: Vec<DrawCommand>,
    pub hit_targets: Vec<(String, Rect)>,
}

impl LayoutOutput {
    /// Z-order reverse hit test: returns the topmost node id containing (x, y).
    pub fn hit_test(&self, x: f32, y: f32) -> Option<&str> {
        self.hit_targets
            .iter()
            .rev()
            .find(|(_, rect)| rect.contains(x, y))
            .map(|(id, _)| id.as_str())
    }
}

fn to_style(node: &UiNode) -> taffy::Style {
    let (mut width, mut height) = (node.width, node.height);

    // Leaves have no measured intrinsic size; approximate text so it occupies
    // a sensible box even without an explicit width/height.
    if let NodeKind::Text {
        content,
        font_size,
        ..
    } = &node.kind
    {
        if width.is_none() {
            width = Some((content.chars().count() as f32 * font_size * 0.6).max(1.0));
        }
        if height.is_none() {
            height = Some((font_size * 1.25).max(1.0));
        }
    }

    let padding = node.padding;
    let style = taffy::Style {
        display: taffy::Display::Flex,
        flex_direction: match node.direction {
            Direction::Row => taffy::FlexDirection::Row,
            Direction::Column => taffy::FlexDirection::Column,
        },
        align_items: Some(match node.align_items {
            Align::Start => taffy::AlignItems::Start,
            Align::Center => taffy::AlignItems::Center,
            Align::End => taffy::AlignItems::End,
            Align::Stretch => taffy::AlignItems::Stretch,
        }),
        justify_content: Some(match node.justify_content {
            Justify::Start => taffy::JustifyContent::Start,
            Justify::Center => taffy::JustifyContent::Center,
            Justify::End => taffy::JustifyContent::End,
            Justify::SpaceBetween => taffy::JustifyContent::SpaceBetween,
        }),
        size: taffy::Size {
            width: width
                .map(taffy::Dimension::Length)
                .unwrap_or(taffy::Dimension::Auto),
            height: height
                .map(taffy::Dimension::Length)
                .unwrap_or(taffy::Dimension::Auto),
        },
        flex_grow: node.flex_grow,
        padding: taffy::Rect {
            top: taffy::LengthPercentage::Length(padding),
            right: taffy::LengthPercentage::Length(padding),
            bottom: taffy::LengthPercentage::Length(padding),
            left: taffy::LengthPercentage::Length(padding),
        },
        gap: taffy::Size {
            width: taffy::LengthPercentage::Length(node.gap),
            height: taffy::LengthPercentage::Length(node.gap),
        },
        ..Default::default()
    };
    style
}

struct Built<'a> {
    id: taffy::NodeId,
    node: &'a UiNode,
    children: Vec<Built<'a>>,
}

fn build_tree<'a>(tree: &mut taffy::TaffyTree<()>, node: &'a UiNode) -> Result<Built<'a>, String> {
    let children = node
        .children
        .iter()
        .map(|child| build_tree(tree, child))
        .collect::<Result<Vec<_>, _>>()?;
    let id = if children.is_empty() {
        tree.new_leaf(to_style(node))
    } else {
        let child_ids: Vec<_> = children.iter().map(|child| child.id).collect();
        tree.new_with_children(to_style(node), &child_ids)
    }
    .map_err(|_| "failed to create layout node".to_string())?;
    Ok(Built {
        id,
        node,
        children,
    })
}

fn emit(
    built: &Built<'_>,
    tree: &taffy::TaffyTree<()>,
    offset_x: f32,
    offset_y: f32,
    theme: &ThemeTokens,
    output: &mut LayoutOutput,
) {
    let layout = match tree.layout(built.id) {
        Ok(layout) => layout,
        Err(_) => return,
    };
    let rect = Rect {
        x: offset_x + layout.location.x,
        y: offset_y + layout.location.y,
        width: layout.size.width,
        height: layout.size.height,
    };

    match &built.node.kind {
        NodeKind::Container => {}
        NodeKind::GlassCard { radius } => output.commands.push(DrawCommand::GlassRect {
            rect,
            radius: *radius,
            tint: theme.surface_glass,
            border: theme.border_subtle,
        }),
        NodeKind::SolidRect { color, radius } => output.commands.push(DrawCommand::SolidRect {
            rect,
            radius: *radius,
            color: *color,
        }),
        NodeKind::Text {
            content,
            font_size,
            color,
        } => output.commands.push(DrawCommand::Text {
            rect,
            content: content.clone(),
            font_size: *font_size,
            color: *color,
        }),
    }

    if let Some(id) = &built.node.id {
        output.hit_targets.push((id.clone(), rect));
    }

    for child in &built.children {
        emit(child, tree, rect.x, rect.y, theme, output);
    }
}

pub fn compute_layout(
    root: &UiNode,
    viewport_width: f32,
    viewport_height: f32,
    theme: &ThemeTokens,
) -> Result<LayoutOutput, String> {
    let mut tree: taffy::TaffyTree<()> = taffy::TaffyTree::new();
    let built = build_tree(&mut tree, root)?;

    let available = taffy::Size {
        width: taffy::AvailableSpace::Definite(viewport_width),
        height: taffy::AvailableSpace::Definite(viewport_height),
    };
    tree.compute_layout(built.id, available)
        .map_err(|_| "layout computation failed".to_string())?;

    let mut output = LayoutOutput {
        commands: Vec::new(),
        hit_targets: Vec::new(),
    };
    emit(&built, &tree, 0.0, 0.0, theme, &mut output);
    Ok(output)
}
