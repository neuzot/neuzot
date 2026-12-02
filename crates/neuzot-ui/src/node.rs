use crate::theme::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Row,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NodeKind {
    Container,
    GlassCard { radius: f32 },
    SolidRect { color: Color, radius: f32 },
    Text {
        content: String,
        font_size: f32,
        color: Color,
    },
}

#[derive(Debug, Clone)]
pub struct UiNode {
    pub id: Option<String>,
    pub kind: NodeKind,
    pub direction: Direction,
    pub align_items: Align,
    pub justify_content: Justify,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub flex_grow: f32,
    pub gap: f32,
    pub padding: f32,
    pub children: Vec<UiNode>,
}

impl UiNode {
    fn base(kind: NodeKind, direction: Direction) -> Self {
        Self {
            id: None,
            kind,
            direction,
            align_items: Align::Stretch,
            justify_content: Justify::Start,
            width: None,
            height: None,
            flex_grow: 0.0,
            gap: 0.0,
            padding: 0.0,
            children: Vec::new(),
        }
    }

    pub fn container() -> Self {
        Self::base(NodeKind::Container, Direction::Column)
    }

    pub fn row() -> Self {
        Self::base(NodeKind::Container, Direction::Row)
    }

    pub fn column() -> Self {
        Self::base(NodeKind::Container, Direction::Column)
    }

    pub fn glass_card(radius: f32) -> Self {
        Self::base(NodeKind::GlassCard { radius }, Direction::Column)
    }

    pub fn solid(color: Color, radius: f32) -> Self {
        Self::base(NodeKind::SolidRect { color, radius }, Direction::Column)
    }

    pub fn text(content: impl Into<String>, font_size: f32, color: Color) -> Self {
        Self::base(
            NodeKind::Text {
                content: content.into(),
                font_size,
                color,
            },
            Direction::Column,
        )
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn size(mut self, width: f32, height: f32) -> Self {
        self.width = Some(width);
        self.height = Some(height);
        self
    }

    pub fn grow(mut self, flex_grow: f32) -> Self {
        self.flex_grow = flex_grow;
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align_items = align;
        self
    }

    pub fn justify(mut self, justify: Justify) -> Self {
        self.justify_content = justify;
        self
    }

    pub fn children(mut self, children: Vec<UiNode>) -> Self {
        self.children = children;
        self
    }

    pub fn child(mut self, child: UiNode) -> Self {
        self.children.push(child);
        self
    }
}
