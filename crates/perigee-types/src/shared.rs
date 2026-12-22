//! Fields that mean the same on every component: box styles, accessibility and theme scopes.
//!
//! Layout reads the box styles of any component by these IDs, so a plugin's component gets
//! layout without the engine knowing the plugin.

use std::sync::LazyLock;

use crate::ids::PropId;
use crate::schema::{Kind, PropSpec};
use crate::value::{Length, PropValue};

/// The first ID a plugin can't use.
pub const FIRST: u16 = 0x8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// How a box places its children.
    Container,
    /// The box's own size, margin and position.
    Item,
    /// How the box looks.
    Decoration,
    /// Accepted by every component.
    A11y,
    /// Accepted by every component. Written by `Theme` and by the regions that come and go
    /// (`Show`, `For`, `Swap`), never by an author.
    Theme,
}

impl Group {
    pub const STYLE: [(&'static str, Self); 3] = [
        ("container", Self::Container),
        ("item", Self::Item),
        ("decoration", Self::Decoration),
    ];

    pub fn is_universal(self) -> bool {
        matches!(self, Self::A11y | Self::Theme)
    }
}

#[derive(Clone, Debug)]
pub struct Field {
    pub group: Group,
    pub prop: PropSpec,
}

/// A name that authors can write for several fields at once.
#[derive(Clone, Copy, Debug)]
pub struct Shorthand {
    pub name: &'static str,
    pub group: Group,
    pub fields: &'static [PropId],
}

macro_rules! fields {
    ($($group:ident { $($id:ident = $number:literal $name:literal $spec:expr;)* })*) => {
        /// IDs of the shared fields.
        pub mod id {
            use crate::ids::PropId;
            $($(pub const $id: PropId = PropId($number);)*)*
        }

        static FIELDS: LazyLock<Vec<Field>> = LazyLock::new(|| vec![
            $($(Field { group: Group::$group, prop: $spec(PropSpec::new($number, $name, Kind::Bool)) },)*)*
        ]);
    };
}

fn choice(names: &'static [&'static str]) -> impl Fn(PropSpec) -> PropSpec {
    move |prop| PropSpec {
        kind: Kind::Choice(names.iter().map(|name| (*name).into()).collect()),
        default: Some(PropValue::Choice(0)),
        ..prop
    }
}

fn number(min: f64, max: f64, default: f64) -> impl Fn(PropSpec) -> PropSpec {
    move |prop| PropSpec {
        kind: Kind::Number { min, max },
        default: Some(PropValue::Number(default)),
        ..prop
    }
}

fn optional_number(min: f64, max: f64) -> impl Fn(PropSpec) -> PropSpec {
    move |prop| PropSpec {
        kind: Kind::Number { min, max },
        default: None,
        ..prop
    }
}

fn flag(prop: PropSpec) -> PropSpec {
    prop.default(PropValue::Bool(false))
}

/// A non-negative gap or padding. Zero unless set.
fn spacing(prop: PropSpec) -> PropSpec {
    PropSpec {
        kind: Kind::Length {
            auto: false,
            percent: false,
            signed: false,
        },
        default: Some(PropValue::Length(Length::Fixed(0.0))),
        ..prop
    }
}

/// A signed margin spacing (allows negative margins, matching CSS and Taffy). Zero unless set.
fn signed_spacing(prop: PropSpec) -> PropSpec {
    PropSpec {
        kind: Kind::Length {
            auto: false,
            percent: false,
            signed: true,
        },
        default: Some(PropValue::Length(Length::Fixed(0.0))),
        ..prop
    }
}

fn size(prop: PropSpec) -> PropSpec {
    PropSpec {
        kind: Kind::Length {
            auto: true,
            percent: true,
            signed: false,
        },
        default: Some(PropValue::Length(Length::Auto)),
        ..prop
    }
}

fn offset(prop: PropSpec) -> PropSpec {
    PropSpec {
        kind: Kind::Length {
            auto: true,
            percent: true,
            signed: true,
        },
        ..size(prop)
    }
}

fn aspect(prop: PropSpec) -> PropSpec {
    PropSpec {
        kind: Kind::Number {
            min: 0.01,
            max: 100.0,
        },
        ..prop
    }
}

fn color(prop: PropSpec) -> PropSpec {
    PropSpec {
        kind: Kind::Color,
        ..prop
    }
    .paint()
}

fn paint(inner: impl Fn(PropSpec) -> PropSpec) -> impl Fn(PropSpec) -> PropSpec {
    move |prop| inner(prop).paint()
}

fn text(prop: PropSpec) -> PropSpec {
    PropSpec {
        kind: Kind::Str,
        ..prop
    }
    .paint()
}

fn scopes(prop: PropSpec) -> PropSpec {
    PropSpec {
        kind: Kind::Scopes,
        ..prop
    }
    .paint()
}

const HUGE: f64 = 1_000_000.0;

/// Names of the motion tokens, after "no preference".
const MOTION: &[&str] = &[
    "none",
    "fast_spatial",
    "default_spatial",
    "slow_spatial",
    "fast_effects",
    "default_effects",
    "slow_effects",
];

/// How a branch arrives or leaves.
const PRESENCE: &[&str] = &["none", "fade", "scale", "slide_x", "slide_y", "expand"];

/// A spring's damping ratio. Above zero, so it always settles.
fn damping(prop: PropSpec) -> PropSpec {
    paint(optional_number(0.1, 4.0))(prop)
}

/// A spring's stiffness for a mass of one.
fn stiffness(prop: PropSpec) -> PropSpec {
    paint(optional_number(1.0, 100_000.0))(prop)
}

fields! {
    Container {
        DIRECTION = 0x8001 "direction" choice(&["column", "row"]);
        WRAP = 0x8002 "wrap" flag;
        ROW_GAP = 0x8003 "row_gap" spacing;
        COLUMN_GAP = 0x8004 "column_gap" spacing;
        PADDING_START = 0x8005 "padding_start" spacing;
        PADDING_TOP = 0x8006 "padding_top" spacing;
        PADDING_END = 0x8007 "padding_end" spacing;
        PADDING_BOTTOM = 0x8008 "padding_bottom" spacing;
        ALIGN = 0x8009 "align" choice(&["stretch", "start", "center", "end", "baseline"]);
        JUSTIFY = 0x800A "justify" choice(&["start", "center", "end", "between", "around", "evenly"]);
    }
    Item {
        MARGIN_START = 0x8101 "margin_start" signed_spacing;
        MARGIN_TOP = 0x8102 "margin_top" signed_spacing;
        MARGIN_END = 0x8103 "margin_end" signed_spacing;
        MARGIN_BOTTOM = 0x8104 "margin_bottom" signed_spacing;
        ALIGN_SELF = 0x8105 "align_self" choice(&["auto", "stretch", "start", "center", "end", "baseline"]);
        GROW = 0x8106 "grow" number(0.0, HUGE, 0.0);
        SHRINK = 0x8107 "shrink" number(0.0, HUGE, 1.0);
        BASIS = 0x8108 "basis" size;
        WIDTH = 0x8109 "width" size;
        HEIGHT = 0x810A "height" size;
        MIN_WIDTH = 0x810B "min_width" size;
        MIN_HEIGHT = 0x810C "min_height" size;
        MAX_WIDTH = 0x810D "max_width" size;
        MAX_HEIGHT = 0x810E "max_height" size;
        ASPECT = 0x810F "aspect" aspect;
        POSITION = 0x8110 "position" choice(&["relative", "absolute"]);
        INSET_START = 0x8111 "inset_start" offset;
        INSET_TOP = 0x8112 "inset_top" offset;
        INSET_END = 0x8113 "inset_end" offset;
        INSET_BOTTOM = 0x8114 "inset_bottom" offset;
    }
    Decoration {
        BACKGROUND = 0x8201 "background" color;
        // Reserves space, so it moves the children.
        BORDER_WIDTH = 0x8202 "border_width" number(0.0, HUGE, 0.0);
        BORDER_COLOR = 0x8203 "border_color" color;
        RADIUS = 0x8204 "radius" paint(number(0.0, HUGE, 0.0));
        OPACITY = 0x8205 "opacity" paint(number(0.0, 1.0, 1.0));
        CLIP = 0x8206 "clip" paint(flag);
        ELEVATION = 0x8207 "elevation" paint(number(0.0, 24.0, 0.0));
        SHAPE = 0x8208 "shape" paint(choice(&[
            "rect", "pill", "cookie9", "cookie7", "sunny", "clover4", "soft_burst",
            "cookie12", "cookie4", "cookie6", "clover8", "oval", "diamond", "pentagon",
            "gem", "flower", "burst", "heart"
        ]));
        RADIUS_TOP_START = 0x8209 "radius_top_start" paint(optional_number(0.0, HUGE));
        RADIUS_TOP_END = 0x820A "radius_top_end" paint(optional_number(0.0, HUGE));
        RADIUS_BOTTOM_START = 0x820B "radius_bottom_start" paint(optional_number(0.0, HUGE));
        RADIUS_BOTTOM_END = 0x820C "radius_bottom_end" paint(optional_number(0.0, HUGE));
        BORDER_STYLE = 0x820D "border_style" paint(choice(&["solid", "dashed"]));
        BORDER_DASH = 0x820E "border_dash" paint(number(0.5, HUGE, 6.0));
        BORDER_GAP = 0x820F "border_gap" paint(number(0.5, HUGE, 4.0));
        TRANSLATE_X = 0x8210 "translate_x" paint(number(-HUGE, HUGE, 0.0));
        TRANSLATE_Y = 0x8211 "translate_y" paint(number(-HUGE, HUGE, 0.0));
        SCALE_X = 0x8212 "scale_x" paint(number(0.0, 100.0, 1.0));
        SCALE_Y = 0x8213 "scale_y" paint(number(0.0, 100.0, 1.0));
        ROTATION = 0x8214 "rotation" paint(number(-36000.0, 36000.0, 0.0));
        RIPPLE = 0x8215 "ripple" paint(flag);
        RIPPLE_COLOR = 0x8216 "ripple_color" color;
        TRANSITION = 0x8217 "transition" paint(choice(MOTION));
        BACKDROP_BLUR = 0x8218 "backdrop_blur" paint(number(0.0, 100.0, 0.0));
        PRESSED_SCALE = 0x8219 "pressed_scale" paint(optional_number(0.5, 1.5));
        PRESSED_RADIUS = 0x821A "pressed_radius" paint(optional_number(0.0, HUGE));
        PRESSED_OPACITY = 0x821B "pressed_opacity" paint(optional_number(0.0, 1.0));
        TRANSITION_REPEAT = 0x8230 "transition_repeat" paint(choice(&["none", "reverse", "restart"]));
        TRANSITION_LAYOUT = 0x8231 "transition_layout" paint(choice(MOTION));
        PULSE_KEY = 0x8232 "pulse_key" text;
        PULSE = 0x8233 "pulse" paint(choice(&["pop", "flash"]));
    }
    A11y {
        A11Y_LABEL = 0x9001 "label" text;
        A11Y_VALUE = 0x9002 "value" text;
        A11Y_ROLE = 0x9003 "role" paint(choice(&["auto", "none", "button", "heading", "image", "link", "tab", "tablist", "radio"]));
        A11Y_SELECTED = 0x9004 "selected" paint(flag);
        A11Y_CHECKED = 0x9005 "checked" paint(choice(&["none", "off", "on", "mixed"]));
        A11Y_HIDDEN = 0x9006 "hidden" paint(flag);
        A11Y_GROUP = 0x9007 "group" paint(flag);
        A11Y_LIVE = 0x9008 "live" paint(choice(&["off", "polite", "assertive"]));
    }
    Theme {
        THEME = 0xA001 "theme" scopes;
        DISPLAY_SCALE = 0xA002 "display_scale" number(0.5, 3.0, 1.0);
        MOTION_FAST_SPATIAL_DAMPING = 0xA010 "motion_fast_spatial_damping" damping;
        MOTION_FAST_SPATIAL_STIFFNESS = 0xA011 "motion_fast_spatial_stiffness" stiffness;
        MOTION_DEFAULT_SPATIAL_DAMPING = 0xA012 "motion_default_spatial_damping" damping;
        MOTION_DEFAULT_SPATIAL_STIFFNESS = 0xA013 "motion_default_spatial_stiffness" stiffness;
        MOTION_SLOW_SPATIAL_DAMPING = 0xA014 "motion_slow_spatial_damping" damping;
        MOTION_SLOW_SPATIAL_STIFFNESS = 0xA015 "motion_slow_spatial_stiffness" stiffness;
        MOTION_FAST_EFFECTS_DAMPING = 0xA016 "motion_fast_effects_damping" damping;
        MOTION_FAST_EFFECTS_STIFFNESS = 0xA017 "motion_fast_effects_stiffness" stiffness;
        MOTION_DEFAULT_EFFECTS_DAMPING = 0xA018 "motion_default_effects_damping" damping;
        MOTION_DEFAULT_EFFECTS_STIFFNESS = 0xA019 "motion_default_effects_stiffness" stiffness;
        MOTION_SLOW_EFFECTS_DAMPING = 0xA01A "motion_slow_effects_damping" damping;
        MOTION_SLOW_EFFECTS_STIFFNESS = 0xA01B "motion_slow_effects_stiffness" stiffness;
        ENTER = 0xA020 "enter" paint(choice(PRESENCE));
        EXIT = 0xA021 "exit" paint(choice(PRESENCE));
        PRESENCE_SPEC = 0xA022 "presence_spec" paint(choice(MOTION));
        SWAP_DIRECTION = 0xA023 "swap_direction" paint(choice(&["none", "forward", "backward"]));
    }
}

const PADDING_X: &[PropId] = &[id::PADDING_START, id::PADDING_END];
const PADDING_Y: &[PropId] = &[id::PADDING_TOP, id::PADDING_BOTTOM];
const MARGIN_X: &[PropId] = &[id::MARGIN_START, id::MARGIN_END];
const MARGIN_Y: &[PropId] = &[id::MARGIN_TOP, id::MARGIN_BOTTOM];
const RADIUS_TOP: &[PropId] = &[id::RADIUS_TOP_START, id::RADIUS_TOP_END];
const RADIUS_BOTTOM: &[PropId] = &[id::RADIUS_BOTTOM_START, id::RADIUS_BOTTOM_END];

pub const SHORTHANDS: &[Shorthand] = &[
    Shorthand {
        name: "gap",
        group: Group::Container,
        fields: &[id::ROW_GAP, id::COLUMN_GAP],
    },
    Shorthand {
        name: "padding",
        group: Group::Container,
        fields: &[
            id::PADDING_START,
            id::PADDING_TOP,
            id::PADDING_END,
            id::PADDING_BOTTOM,
        ],
    },
    Shorthand {
        name: "padding_x",
        group: Group::Container,
        fields: PADDING_X,
    },
    Shorthand {
        name: "padding_y",
        group: Group::Container,
        fields: PADDING_Y,
    },
    Shorthand {
        name: "radius_top",
        group: Group::Decoration,
        fields: RADIUS_TOP,
    },
    Shorthand {
        name: "radius_bottom",
        group: Group::Decoration,
        fields: RADIUS_BOTTOM,
    },
    Shorthand {
        name: "margin",
        group: Group::Item,
        fields: &[
            id::MARGIN_START,
            id::MARGIN_TOP,
            id::MARGIN_END,
            id::MARGIN_BOTTOM,
        ],
    },
    Shorthand {
        name: "margin_x",
        group: Group::Item,
        fields: MARGIN_X,
    },
    Shorthand {
        name: "margin_y",
        group: Group::Item,
        fields: MARGIN_Y,
    },
];

/// All shared fields, sorted by ID.
pub fn fields() -> &'static [Field] {
    &FIELDS
}

pub fn field(id: PropId) -> Option<&'static Field> {
    let found = FIELDS.binary_search_by_key(&id, |field| field.prop.id);
    found.ok().map(|index| &FIELDS[index])
}
