//! From validated props to a Taffy style, in pixels.

use perigee_types::geometry::Edges;
use perigee_types::schema::{ComponentSpec, Measure, PropSet};
use perigee_types::shared::id;
use perigee_types::value::Length;
use perigee_types::{PropId, PropValue};
use taffy::Overflow;
use taffy::prelude::*;

use crate::snap;

/// How a node places its children, as far as they need to know.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Flow {
    pub row: bool,
    /// `Some(true)` scrolls along the row.
    pub scroll: Option<bool>,
}

pub(crate) struct Props<'a> {
    pub spec: &'a ComponentSpec,
    pub set: &'a PropSet,
    pub density: f32,
}

impl Props<'_> {
    pub fn get(&self, id: PropId) -> Option<&PropValue> {
        self.spec.value(self.set, id)
    }

    pub fn choice(&self, id: PropId) -> u16 {
        match self.get(id) {
            Some(PropValue::Choice(index)) => *index,
            _ => 0,
        }
    }

    pub fn number(&self, id: PropId) -> Option<f64> {
        match self.get(id) {
            Some(PropValue::Number(number)) => Some(*number),
            _ => None,
        }
    }

    pub fn flag(&self, id: PropId) -> bool {
        matches!(self.get(id), Some(PropValue::Bool(true)))
    }

    fn length(&self, id: PropId) -> Length {
        match self.get(id) {
            Some(PropValue::Length(length)) => *length,
            _ => Length::Auto,
        }
    }

    fn px(&self, logical: f64) -> f32 {
        let px = logical * f64::from(self.density);
        if px.is_finite() {
            px.clamp(-2.0 * snap::MAX_PX, 2.0 * snap::MAX_PX) as f32
        } else {
            0.0
        }
    }

    fn percent(value: f64) -> f32 {
        let ratio = value / 100.0;
        if ratio.is_finite() {
            ratio.clamp(-snap::MAX_PX, snap::MAX_PX) as f32
        } else {
            0.0
        }
    }

    /// A length that can't be `auto`, or a fraction of the parent.
    fn spacing(&self, id: PropId) -> f32 {
        match self.length(id) {
            Length::Fixed(value) => self.px(value),
            Length::Space(space) => self.px(space.logical().into()),
            Length::Auto | Length::Percent(_) => 0.0,
        }
    }

    fn dimension(&self, id: PropId) -> Dimension {
        match self.length(id) {
            Length::Auto => Dimension::auto(),
            Length::Percent(value) => Dimension::percent(Self::percent(value)),
            Length::Fixed(_) | Length::Space(_) => Dimension::length(self.spacing(id)),
        }
    }

    fn limit(&self, id: PropId) -> LengthPercentageAuto {
        match self.length(id) {
            Length::Auto => LengthPercentageAuto::auto(),
            Length::Percent(value) => LengthPercentageAuto::percent(Self::percent(value)),
            Length::Fixed(_) | Length::Space(_) => LengthPercentageAuto::length(self.spacing(id)),
        }
    }

    fn edges<T>(&self, ids: [PropId; 4], read: impl Fn(&Self, PropId) -> T) -> Rect<T> {
        let [left, top, right, bottom] = ids.map(|id| read(self, id));
        Rect {
            left,
            right,
            top,
            bottom,
        }
    }

    pub fn flow(&self) -> Flow {
        let scroll = match self.spec.measure {
            Measure::Scroll { axis } => Some(self.choice(axis) == 1),
            _ => None,
        };
        // Children follow the scroll axis unless the author says otherwise.
        let row = match self.set.get(&id::DIRECTION) {
            None => scroll.unwrap_or(false),
            Some(_) => self.choice(id::DIRECTION) == 1,
        };
        Flow { row, scroll }
    }

    /// `frame` is the space that a native control adds around its content, in whole pixels.
    pub fn style(&self, parent: Parent, frame: Edges<i32>) -> Style {
        let flow = self.flow();
        let border = self.px(self.number(id::BORDER_WIDTH).unwrap_or(0.0));
        let mut padding = self.edges(
            [
                id::PADDING_START,
                id::PADDING_TOP,
                id::PADDING_END,
                id::PADDING_BOTTOM,
            ],
            Self::spacing,
        );
        let mut border = Rect {
            left: border,
            right: border,
            top: border,
            bottom: border,
        };
        let is_leaf = !matches!(
            self.spec.measure,
            Measure::Container
                | Measure::Overlay
                | Measure::FramedContainer(_)
                | Measure::Scroll { .. }
        );
        if is_leaf {
            // The renderer draws the content in whole pixels, so what surrounds it is whole too.
            let whole = |length: f32| snap::nearest(length.into());
            padding.left = whole(padding.left).saturating_add(frame.start) as f32;
            padding.top = whole(padding.top).saturating_add(frame.top) as f32;
            padding.right = whole(padding.right).saturating_add(frame.end) as f32;
            padding.bottom = whole(padding.bottom).saturating_add(frame.bottom) as f32;
            border = border.map(|length| whole(length) as f32);
        } else if frame != Edges::default() {
            padding.left += frame.start as f32;
            padding.top += frame.top as f32;
            padding.right += frame.end as f32;
            padding.bottom += frame.bottom as f32;
        }
        let is_overlay = matches!(self.spec.measure, Measure::Overlay);
        let position = match self.set.get(&id::POSITION) {
            Some(_) => match self.choice(id::POSITION) {
                1 => Position::Absolute,
                _ => Position::Relative,
            },
            None if is_overlay => Position::Absolute,
            None => Position::Relative,
        };
        let mut inset = self.edges(
            [
                id::INSET_START,
                id::INSET_TOP,
                id::INSET_END,
                id::INSET_BOTTOM,
            ],
            Self::limit,
        );
        let size = Size {
            width: self.dimension(id::WIDTH),
            height: self.dimension(id::HEIGHT),
        };
        if is_overlay && position == Position::Absolute {
            if size.width.is_auto() && inset.left.is_auto() && inset.right.is_auto() {
                inset.left = LengthPercentageAuto::length(0.0);
                inset.right = LengthPercentageAuto::length(0.0);
            }
            if size.height.is_auto() && inset.top.is_auto() && inset.bottom.is_auto() {
                inset.top = LengthPercentageAuto::length(0.0);
                inset.bottom = LengthPercentageAuto::length(0.0);
            }
        }
        let mut style = Style {
            display: Display::Flex,
            position,
            inset,
            size,
            min_size: Size {
                width: self.limit(id::MIN_WIDTH),
                height: self.limit(id::MIN_HEIGHT),
            },
            max_size: Size {
                width: self.limit(id::MAX_WIDTH),
                height: self.limit(id::MAX_HEIGHT),
            },
            aspect_ratio: self
                .number(id::ASPECT)
                .filter(|ratio| ratio.is_finite() && *ratio > 0.0)
                .map(|ratio| ratio as f32),
            margin: (self.edges(
                [
                    id::MARGIN_START,
                    id::MARGIN_TOP,
                    id::MARGIN_END,
                    id::MARGIN_BOTTOM,
                ],
                Self::spacing,
            ))
            .map(LengthPercentageAuto::length),
            padding: padding.map(LengthPercentage::length),
            border: border.map(LengthPercentage::length),
            align_items: match self.choice(id::ALIGN) {
                1 => AlignItems::START,
                2 => AlignItems::CENTER,
                3 => AlignItems::END,
                4 => AlignItems::BASELINE,
                _ => AlignItems::STRETCH,
            },
            align_self: match self.choice(id::ALIGN_SELF) {
                1 => Some(AlignItems::STRETCH),
                2 => Some(AlignItems::START),
                3 => Some(AlignItems::CENTER),
                4 => Some(AlignItems::END),
                5 => Some(AlignItems::BASELINE),
                _ => None,
            },
            // Lines stay together at the start instead of spreading over a tall box.
            align_content: AlignContent::START,
            justify_content: match self.choice(id::JUSTIFY) {
                1 => JustifyContent::CENTER,
                2 => JustifyContent::END,
                3 => JustifyContent::SPACE_BETWEEN,
                4 => JustifyContent::SPACE_AROUND,
                5 => JustifyContent::SPACE_EVENLY,
                _ => JustifyContent::START,
            },
            gap: Size {
                width: LengthPercentage::length(self.spacing(id::COLUMN_GAP)),
                height: LengthPercentage::length(self.spacing(id::ROW_GAP)),
            },
            flex_direction: if flow.row {
                FlexDirection::Row
            } else {
                FlexDirection::Column
            },
            flex_wrap: if self.flag(id::WRAP) {
                FlexWrap::Wrap
            } else {
                FlexWrap::NoWrap
            },
            flex_grow: self
                .number(id::GROW)
                .filter(|n| n.is_finite() && *n >= 0.0)
                .unwrap_or(0.0) as f32,
            flex_shrink: self
                .number(id::SHRINK)
                .filter(|n| n.is_finite() && *n >= 0.0)
                .unwrap_or(1.0) as f32,
            flex_basis: self.dimension(id::BASIS),
            ..Style::default()
        };
        // Across the scroll axis the content still counts, so a strip isn't squeezed by a list.
        match flow.scroll {
            Some(true) => style.overflow.x = Overflow::Scroll,
            Some(false) => style.overflow.y = Overflow::Scroll,
            None => {}
        }
        parent.adjust(&mut style);
        style
    }
}

/// What a child's style takes from where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Parent {
    Surface,
    Node(Flow),
}

impl Parent {
    fn adjust(self, style: &mut Style) {
        if style.position == Position::Absolute {
            return;
        }
        let scroll = match self {
            // The root fills the surface. Only what is inside it can scroll.
            Self::Surface => {
                if style.size.height.is_auto() && style.flex_basis.is_auto() {
                    style.flex_basis = Dimension::length(0.0);
                    style.flex_grow = 1.0;
                    if style.min_size.height.is_auto() {
                        style.min_size.height = LengthPercentageAuto::length(0.0);
                    }
                }
                None
            }
            Self::Node(flow) => {
                if flow.scroll == Some(flow.row) {
                    style.flex_shrink = 0.0;
                }
                flow.scroll
            }
        };
        // The narrowest content is one unbreakable word, which can be wider than the screen. A box
        // that only follows its content stops at its parent, and the word breaks inside.
        if scroll != Some(true)
            && style.size.width.is_auto()
            && style.min_size.width.is_auto()
            && style.max_size.width.is_auto()
        {
            style.max_size.width = LengthPercentageAuto::percent(1.0);
        }
    }
}
