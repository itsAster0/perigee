//! Sizes of nodes without children: texts, controls and islands.

use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::ops::Deref;
use std::sync::{Arc, LazyLock};

use perigee_types::schema::StoredProps;
use perigee_types::text::{
    MeasureError, MetricsKey, TextContent, TextMetrics, TextPort, TextRequest, TextWidth,
};
use perigee_types::{MeasureRev, NodeId};
use taffy::prelude::*;
use taffy::{Baselines, LayoutInput, LayoutOutput, compute_leaf_layout};

use crate::cache::{Measured, TextCache};
use crate::{LayoutFault, Stats, snap};

pub(crate) struct Leaf {
    pub node: NodeId,
    pub kind: LeafKind,
}

pub(crate) enum LeafKind {
    Text(Text),
    Sized(f32, f32),
    Island(Island),
}

/// Text with its hash, which every look into the cache would otherwise work out again.
#[derive(Clone)]
pub(crate) struct Content {
    text: Arc<TextContent>,
    hash: u64,
}

impl Content {
    pub fn new(text: Arc<TextContent>) -> Self {
        // Seeded once per process, because the text can come from anywhere.
        static SEED: LazyLock<RandomState> = LazyLock::new(RandomState::new);
        let hash = SEED.hash_one(&*text);
        Self { text, hash }
    }
}

impl Deref for Content {
    type Target = TextContent;

    fn deref(&self) -> &TextContent {
        &self.text
    }
}

impl PartialEq for Content {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash && self.text == other.text
    }
}

impl Eq for Content {}

/// A [`TextRequest`] as a cache key.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct TextKey {
    pub content: Content,
    pub width: TextWidth,
}

impl TextKey {
    pub fn request(&self) -> TextRequest {
        TextRequest {
            content: self.content.text.clone(),
            width: self.width,
        }
    }
}

impl Hash for TextKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let width = match self.width {
            TextWidth::Definite(px) => u64::from(px.cast_unsigned()),
            TextWidth::MinContent => 1 << 32,
            TextWidth::MaxContent => 2 << 32,
        };
        state.write_u64(self.content.hash ^ width.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    }
}

pub(crate) struct Text {
    pub content: Content,
    /// A control's smallest size without the space around its label.
    pub min: Option<(i32, i32)>,
    /// The width that the last layout placed it at. Fractions next to it are measured there.
    pub fit: Option<i32>,
    /// Taffy can size a parent before a limit on this width is known, and then leaves too little
    /// height. For the rest of the update the content claims to be no wider than this.
    pub cap: Option<f32>,
    /// The last answer for a definite width.
    pub last: Option<(i32, Measured)>,
}

pub(crate) struct Island {
    pub measure_rev: MeasureRev,
    pub key: Arc<MetricsKey>,
    pub estimate: Option<(f32, f32)>,
    pub props: StoredProps,
    pub style: Box<Style>,
    pub parent: NodeId,
    /// With its sequence number.
    pub reported: Option<(u64, (i32, i32))>,
}

impl Text {
    pub fn new(content: Content, min: Option<(i32, i32)>) -> Self {
        Self {
            content,
            min,
            fit: None,
            cap: None,
            last: None,
        }
    }

    fn natural(&self, measured: Measured) -> f32 {
        let width = measured.width as f32;
        self.cap.map_or(width, |cap| width.min(cap))
    }

    /// The whole width at which to measure text in a box of this width.
    pub fn target(&self, width: f32) -> i32 {
        let near = snap::nearest(width.into());
        match self.fit {
            // A whole width stays the same wherever the box goes.
            Some(fit) if width.fract() != 0.0 && (fit - near).abs() <= 1 => fit,
            _ => near,
        }
    }
}

impl Island {
    pub fn size(&self) -> Option<(f32, f32)> {
        let reported = self.reported.map(|(_, (w, h))| (w as f32, h as f32));
        reported.or(self.estimate)
    }
}

/// Asks the cache first. After a failure it answers zero and asks nothing more.
pub(crate) struct Measurer<'a> {
    pub port: &'a dyn TextPort,
    pub cache: &'a mut TextCache,
    pub stats: &'a mut Stats,
    pub fault: Option<LayoutFault>,
    /// Taffy has remembered a wrong size for these.
    pub spoiled: Vec<taffy::NodeId>,
}

impl Measurer<'_> {
    fn text(&mut self, node: NodeId, content: &Content, width: TextWidth) -> Measured {
        if self.fault.is_some() {
            return Measured::default();
        }
        let key = TextKey {
            content: content.clone(),
            width,
        };
        if let Some(measured) = self.cache.get(&key) {
            return measured;
        }
        self.stats.port_calls += 1;
        match self.port.measure(&key.request()).and_then(|it| check(&it)) {
            Ok(measured) => {
                self.cache.insert(key, measured);
                measured
            }
            Err(error) => {
                self.fault = Some(LayoutFault::Measure { node, error });
                Measured::default()
            }
        }
    }

    pub fn leaf(
        &mut self,
        inputs: LayoutInput,
        id: taffy::NodeId,
        leaf: Option<&mut Leaf>,
        style: &Style,
    ) -> LayoutOutput {
        let Some(leaf) = leaf else {
            return compute_leaf_layout(inputs, style, |_, _| 0.0, |_, _| Size::ZERO);
        };
        self.stats.leaves += 1;
        // Taffy passes a known width on as the available one.
        let filled = inputs.known_dimensions.width.is_some();
        let mut lines = None;
        let mut output = compute_leaf_layout(
            inputs,
            style,
            |_, _| 0.0,
            |_, available| match &mut leaf.kind {
                LeafKind::Sized(width, height) => Size {
                    width: *width,
                    height: *height,
                },
                LeafKind::Island(island) => {
                    let (width, height) = island.size().unwrap_or_default();
                    Size { width, height }
                }
                LeafKind::Text(text) => {
                    let (width, measured) = self.fit_text(leaf.node, text, available.width, filled);
                    lines = Some(measured);
                    let (min_width, min_height) = text.min.unwrap_or_default();
                    Size {
                        width: width.max(min_width as f32),
                        height: measured.height.max(min_height) as f32,
                    }
                }
            },
        );
        if let (Some(lines), LeafKind::Text(text)) = (lines, &leaf.kind) {
            let space = whole(style.padding.top) + whole(style.border.top);
            let above = if text.min.is_some() {
                // Controls centre their label.
                let around = space + whole(style.padding.bottom) + whole(style.border.bottom);
                space + (output.size.height - around - lines.height as f32) / 2.0
            } else {
                space
            };
            output.baselines = Baselines {
                first: lines.first.map(|line| line + above),
                last: lines.last.map(|line| line + above),
            };
        }
        if self.fault.is_some() {
            self.spoiled.push(id);
        }
        output
    }

    fn fit_text(
        &mut self,
        node: NodeId,
        text: &mut Text,
        available: AvailableSpace,
        filled: bool,
    ) -> (f32, Measured) {
        let width = match available {
            AvailableSpace::MinContent => {
                let measured = self.text(node, &text.content, TextWidth::MinContent);
                return (text.natural(measured), measured);
            }
            AvailableSpace::Definite(width) if filled => width,
            AvailableSpace::Definite(width) => {
                let natural = self.text(node, &text.content, TextWidth::MaxContent);
                if text.cap.is_none() && width >= 0.0 && (natural.width as f32) <= width {
                    if self.fault.is_none() {
                        text.last = Some((natural.width, natural));
                    }
                    return (natural.width as f32, natural);
                }
                width.min(text.natural(natural))
            }
            AvailableSpace::MaxContent => {
                let natural = self.text(node, &text.content, TextWidth::MaxContent);
                if text.cap.is_none() {
                    if self.fault.is_none() {
                        text.last = Some((natural.width, natural));
                    }
                    return (natural.width as f32, natural);
                }
                text.natural(natural)
            }
        };
        let width = width.max(0.0);
        (width, self.exact(node, text, text.target(width)))
    }

    pub fn exact(&mut self, node: NodeId, text: &mut Text, width: i32) -> Measured {
        if let Some((at, measured)) = text.last
            && at == width
        {
            return measured;
        }
        let measured = self.text(node, &text.content, TextWidth::Definite(width));
        if self.fault.is_none() {
            text.last = Some((width, measured));
        }
        measured
    }
}

/// The space around a leaf is never a percentage.
fn whole(length: LengthPercentage) -> f32 {
    length.into_raw().value()
}

pub(crate) fn check(metrics: &TextMetrics) -> Result<Measured, MeasureError> {
    let fits = |px: i32| (0..=snap::MAX_PX as i32).contains(&px);
    if !fits(metrics.w_px)
        || !fits(metrics.h_px)
        || metrics.baselines.iter().any(|line| !line.is_finite())
    {
        return Err(MeasureError::Failed);
    }
    Ok(Measured {
        width: metrics.w_px,
        height: metrics.h_px,
        first: metrics.baselines.first().copied(),
        last: metrics.baselines.last().copied(),
    })
}
