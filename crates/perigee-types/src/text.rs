//! Asking the host how large some text is. The only call into the platform that waits for an answer.

use std::fmt;
use std::sync::Arc;

use crate::schema::TextRole;
use crate::value::Span;

/// Answers on the engine thread and never waits for the platform's main thread.
pub trait TextPort: Send + Sync {
    /// The same request always gets the same answer.
    fn measure(&self, request: &TextRequest) -> Result<TextMetrics, MeasureError>;

    /// Measures several requests in one call.
    fn measure_batch(&self, requests: &[TextRequest]) -> Result<Vec<TextMetrics>, MeasureError> {
        requests
            .iter()
            .map(|request| self.measure(request))
            .collect()
    }
}

/// Everything that can change the answer, and nothing else. It is also the cache key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextRequest {
    pub content: Arc<TextContent>,
    pub width: TextWidth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextWidth {
    /// Lines break at exactly this many pixels, and the renderer draws at the same width.
    Definite(i32),
    /// The narrowest width that breaks no word.
    MinContent,
    /// No limit.
    MaxContent,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextContent {
    pub spans: Vec<MetricSpan>,
    pub style: TextStyle,
    pub max_lines: Option<i32>,
    pub key: Arc<MetricsKey>,
}

/// A span without its paint, so that a new colour keeps its measurement.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MetricSpan {
    pub text: String,
    pub size: Option<Finite>,
    pub weight: Option<u16>,
    pub italic: bool,
}

impl From<&Span> for MetricSpan {
    fn from(span: &Span) -> Self {
        Self {
            text: span.text.clone(),
            size: span.size.map(Finite::new),
            weight: span.weight,
            italic: span.italic,
        }
    }
}

/// The renderer builds its own style from the same fields. `None` leaves the choice to the role.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextStyle {
    pub role: TextRole,
    /// The native control that the text is part of, such as `button.filled`. It may have its own font.
    pub control: Option<Arc<str>>,
    pub size: Option<Finite>,
    pub weight: Option<u16>,
    pub tracking: Option<Finite>,
    pub leading: Option<Finite>,
    pub direction: TextDirection,
    pub ellipsis: bool,
    pub tabular_nums: bool,
    pub emphasized: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextDirection {
    /// Follows the first strong letter.
    #[default]
    Content,
    Ltr,
    Rtl,
}

/// The part of the environment that text depends on. The host finds its fonts and scales by it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MetricsKey {
    pub density: Finite,
    pub font_scale: Finite,
    pub font_rev: u32,
    /// From `Metrics`. Covers the chosen controls and any scaling that the numbers above miss.
    pub generation: u32,
    pub locale: String,
    pub rtl: bool,
    /// Identifies the selected control providers so swaps isolate caches even when sizes match.
    pub selection: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextMetrics {
    pub w_px: i32,
    pub h_px: i32,
    /// One per line, from the top.
    pub baselines: Vec<f32>,
    /// Where each line ends, in UTF-16 units of the whole text.
    pub line_ends: Vec<u32>,
    pub lines: u32,
    /// Some text was cut.
    pub overflow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasureError {
    /// The host has gone, or doesn't know the request's `MetricsKey` any more.
    Unavailable,
    /// The host failed, or answered with impossible numbers.
    Failed,
}

impl fmt::Display for MeasureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "text measurement is unavailable",
            Self::Failed => "text measurement failed",
        })
    }
}

impl std::error::Error for MeasureError {}

/// A number that can be part of a key. Never NaN or infinite, and zero has no sign.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Finite(u64);

impl Finite {
    /// Validated values are finite already. Anything else becomes zero.
    pub fn new(value: f64) -> Self {
        // Adding zero turns -0 into 0.
        Self(if value.is_finite() { value + 0.0 } else { 0.0 }.to_bits())
    }

    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }
}

impl From<f32> for Finite {
    fn from(value: f32) -> Self {
        Self::new(value.into())
    }
}

impl fmt::Debug for Finite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.get().fmt(f)
    }
}
