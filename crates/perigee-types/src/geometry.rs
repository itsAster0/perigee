//! Geometry in whole physical pixels, and edges in logical units.

/// Relative to the parent node. `x` counts from the start edge, so it is the same in both layout
/// directions. The renderer mirrors it once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Start and end follow the layout direction. Left and right don't appear in the engine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges<T> {
    pub start: T,
    pub top: T,
    pub end: T,
    pub bottom: T,
}
