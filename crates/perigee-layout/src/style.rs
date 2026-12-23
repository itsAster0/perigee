//! From validated props to a Taffy style, in pixels.

use perigee_types::geometry::Edges;
use perigee_types::schema::{ComponentSpec, Measure, StoredProps};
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
    /// True for stack containers (`@perigee/stack`) whose children overlap to fill the container.
    pub overlay_children: bool,
}

pub(crate) struct Props<'a> {
    pub spec: &'a ComponentSpec,
    pub set: &'a StoredProps,
    pub density: f32,
}

impl Props<'_> {
    pub fn get(&self, id: PropId) -> Option<&PropValue> {
        self.set
            .get(&id)
            .or_else(|| self.spec.prop(id)?.default.as_ref())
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

    fn px(&self, logical: f64) -> f32 {
        let px = logical * f64::from(self.density);
        if px.is_finite() {
            px.clamp(-2.0 * snap::MAX_PX, 2.0 * snap::MAX_PX) as f32
        } else {
            0.0
        }
    }

    /// Snaps standard integer / half-dp logical spacing (padding, margin, gap) to whole physical
    /// pixels so stacked items at fractional densities (e.g. 420dpi / 2.625x) keep stable integer
    /// heights across reorders instead of alternating ±1px on every list move.
    fn px_whole(&self, logical: f64) -> f32 {
        let px = logical * f64::from(self.density);
        if !px.is_finite() {
            0.0
        } else if px.abs() <= snap::MAX_PX && (logical * 2.0).fract() == 0.0 {
            snap::nearest(px) as f32
        } else {
            px.clamp(-2.0 * snap::MAX_PX, 2.0 * snap::MAX_PX) as f32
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
    fn spacing_from(&self, value: &PropValue) -> f32 {
        match value {
            PropValue::Length(Length::Fixed(v)) => self.px_whole(*v),
            PropValue::Length(Length::Space(space)) => self.px_whole(space.logical().into()),
            _ => 0.0,
        }
    }

    fn dimension_from(&self, value: &PropValue) -> Dimension {
        match value {
            PropValue::Length(Length::Auto) => Dimension::auto(),
            PropValue::Length(Length::Percent(v)) => Dimension::percent(Self::percent(*v)),
            PropValue::Length(Length::Fixed(v)) => Dimension::length(self.px(*v)),
            PropValue::Length(Length::Space(space)) => {
                Dimension::length(self.px(space.logical().into()))
            }
            _ => Dimension::auto(),
        }
    }

    fn limit_from(&self, value: &PropValue) -> LengthPercentageAuto {
        match value {
            PropValue::Length(Length::Auto) => LengthPercentageAuto::auto(),
            PropValue::Length(Length::Percent(v)) => {
                LengthPercentageAuto::percent(Self::percent(*v))
            }
            PropValue::Length(Length::Fixed(v)) => LengthPercentageAuto::length(self.px(*v)),
            PropValue::Length(Length::Space(space)) => {
                LengthPercentageAuto::length(self.px(space.logical().into()))
            }
            _ => LengthPercentageAuto::auto(),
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
            Some(PropValue::Choice(index)) => *index == 1,
            Some(_) => false,
        };
        let overlay_children = self.spec.name == "@perigee/stack";
        Flow {
            row,
            scroll,
            overlay_children,
        }
    }

    /// `frame` is the space that a native control adds around its content, in whole pixels.
    ///
    /// Builds directly from defaults and visits only the props actually present in `self.set`
    /// ($O(\text{set props})$ instead of ~40 schema lookups per node).
    pub fn style(&self, parent: Parent, frame: Edges<i32>) -> Style {
        let flow = self.flow();
        let is_overlay = matches!(self.spec.measure, Measure::Overlay);
        let mut padding = Rect {
            left: 0.0f32,
            right: 0.0f32,
            top: 0.0f32,
            bottom: 0.0f32,
        };
        let mut border_px = 0.0f32;
        let mut style = Style {
            display: Display::Flex,
            position: if is_overlay {
                Position::Absolute
            } else {
                Position::Relative
            },
            align_items: AlignItems::STRETCH,
            align_self: None,
            align_content: AlignContent::START,
            justify_content: JustifyContent::START,
            flex_direction: if flow.row {
                FlexDirection::Row
            } else {
                FlexDirection::Column
            },
            flex_wrap: FlexWrap::NoWrap,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            ..Style::default()
        };

        for (&prop_id, value) in self.set.iter() {
            match prop_id {
                id::WRAP => {
                    if matches!(value, PropValue::Bool(true)) {
                        style.flex_wrap = FlexWrap::Wrap;
                    }
                }
                id::ROW_GAP => {
                    style.gap.height = LengthPercentage::length(self.spacing_from(value));
                }
                id::COLUMN_GAP => {
                    style.gap.width = LengthPercentage::length(self.spacing_from(value));
                }
                id::PADDING_START => padding.left = self.spacing_from(value),
                id::PADDING_TOP => padding.top = self.spacing_from(value),
                id::PADDING_END => padding.right = self.spacing_from(value),
                id::PADDING_BOTTOM => padding.bottom = self.spacing_from(value),
                id::ALIGN => {
                    if let PropValue::Choice(c) = value {
                        style.align_items = match *c {
                            1 => AlignItems::START,
                            2 => AlignItems::CENTER,
                            3 => AlignItems::END,
                            4 => AlignItems::BASELINE,
                            _ => AlignItems::STRETCH,
                        };
                    }
                }
                id::JUSTIFY => {
                    if let PropValue::Choice(c) = value {
                        style.justify_content = match *c {
                            1 => JustifyContent::CENTER,
                            2 => JustifyContent::END,
                            3 => JustifyContent::SPACE_BETWEEN,
                            4 => JustifyContent::SPACE_AROUND,
                            5 => JustifyContent::SPACE_EVENLY,
                            _ => JustifyContent::START,
                        };
                    }
                }
                id::MARGIN_START => {
                    style.margin.left = LengthPercentageAuto::length(self.spacing_from(value));
                }
                id::MARGIN_TOP => {
                    style.margin.top = LengthPercentageAuto::length(self.spacing_from(value));
                }
                id::MARGIN_END => {
                    style.margin.right = LengthPercentageAuto::length(self.spacing_from(value));
                }
                id::MARGIN_BOTTOM => {
                    style.margin.bottom = LengthPercentageAuto::length(self.spacing_from(value));
                }
                id::ALIGN_SELF => {
                    if let PropValue::Choice(c) = value {
                        style.align_self = match *c {
                            1 => Some(AlignItems::STRETCH),
                            2 => Some(AlignItems::START),
                            3 => Some(AlignItems::CENTER),
                            4 => Some(AlignItems::END),
                            5 => Some(AlignItems::BASELINE),
                            _ => None,
                        };
                    }
                }
                id::GROW => {
                    if let PropValue::Number(n) = value
                        && n.is_finite()
                        && *n >= 0.0
                    {
                        style.flex_grow = *n as f32;
                    }
                }
                id::SHRINK => {
                    if let PropValue::Number(n) = value
                        && n.is_finite()
                        && *n >= 0.0
                    {
                        style.flex_shrink = *n as f32;
                    }
                }
                id::BASIS => style.flex_basis = self.dimension_from(value),
                id::WIDTH => style.size.width = self.dimension_from(value),
                id::HEIGHT => style.size.height = self.dimension_from(value),
                id::MIN_WIDTH => style.min_size.width = self.limit_from(value),
                id::MIN_HEIGHT => style.min_size.height = self.limit_from(value),
                id::MAX_WIDTH => style.max_size.width = self.limit_from(value),
                id::MAX_HEIGHT => style.max_size.height = self.limit_from(value),
                id::ASPECT => {
                    if let PropValue::Number(r) = value
                        && r.is_finite()
                        && *r > 0.0
                    {
                        style.aspect_ratio = Some(*r as f32);
                    }
                }
                id::POSITION => {
                    if let PropValue::Choice(c) = value {
                        style.position = match *c {
                            1 => Position::Absolute,
                            _ => Position::Relative,
                        };
                    }
                }
                id::INSET_START => style.inset.left = self.limit_from(value),
                id::INSET_TOP => style.inset.top = self.limit_from(value),
                id::INSET_END => style.inset.right = self.limit_from(value),
                id::INSET_BOTTOM => style.inset.bottom = self.limit_from(value),
                id::BORDER_WIDTH => {
                    if let PropValue::Number(n) = value {
                        border_px = self.px(*n);
                    }
                }
                _ => {}
            }
        }

        let is_leaf = !matches!(
            self.spec.measure,
            Measure::Container
                | Measure::Overlay
                | Measure::FramedContainer(_)
                | Measure::Scroll { .. }
        );
        let border = if is_leaf {
            let whole = |length: f32| snap::nearest(length.into());
            padding.left = whole(padding.left).saturating_add(frame.start) as f32;
            padding.top = whole(padding.top).saturating_add(frame.top) as f32;
            padding.right = whole(padding.right).saturating_add(frame.end) as f32;
            padding.bottom = whole(padding.bottom).saturating_add(frame.bottom) as f32;
            let b = whole(border_px) as f32;
            Rect {
                left: b,
                right: b,
                top: b,
                bottom: b,
            }
        } else {
            if frame != Edges::default() {
                padding.left += frame.start as f32;
                padding.top += frame.top as f32;
                padding.right += frame.end as f32;
                padding.bottom += frame.bottom as f32;
            }
            Rect {
                left: border_px,
                right: border_px,
                top: border_px,
                bottom: border_px,
            }
        };
        style.padding = padding.map(LengthPercentage::length);
        style.border = border.map(LengthPercentage::length);

        if is_overlay && style.position == Position::Absolute {
            if style.size.width.is_auto()
                && style.inset.left.is_auto()
                && style.inset.right.is_auto()
            {
                style.inset.left = LengthPercentageAuto::length(0.0);
                style.inset.right = LengthPercentageAuto::length(0.0);
            }
            if style.size.height.is_auto()
                && style.inset.top.is_auto()
                && style.inset.bottom.is_auto()
            {
                style.inset.top = LengthPercentageAuto::length(0.0);
                style.inset.bottom = LengthPercentageAuto::length(0.0);
            }
        }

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
                if flow.overlay_children {
                    style.position = Position::Absolute;
                    if style.size.width.is_auto()
                        && style.inset.left.is_auto()
                        && style.inset.right.is_auto()
                    {
                        style.inset.left = LengthPercentageAuto::length(0.0);
                        style.inset.right = LengthPercentageAuto::length(0.0);
                    }
                    if style.size.height.is_auto()
                        && style.inset.top.is_auto()
                        && style.inset.bottom.is_auto()
                    {
                        style.inset.top = LengthPercentageAuto::length(0.0);
                        style.inset.bottom = LengthPercentageAuto::length(0.0);
                    }
                    return;
                }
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
