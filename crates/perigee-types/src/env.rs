//! What the host tells the engine about its surroundings.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::geometry::Edges;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Contrast {
    #[default]
    Standard,
    Medium,
    High,
}

/// Whether the app is on screen. A dialog or a system panel in front of it changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppState {
    #[default]
    Active,
    Background,
}

/// Sizes of one native control, in logical units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControlMetrics {
    pub inset: Edges<f32>,
    pub min_width: f32,
    pub min_height: f32,
}

/// Measured by the host from its real controls. One value never changes after it is published.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    /// Names this set of values in caches. The host increases it when any value changes, when it
    /// selects other controls, or when text scales differently at the same `font_scale`.
    pub generation: u32,
    /// Keyed by metric name, such as `button.filled`.
    pub controls: BTreeMap<String, ControlMetrics>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Env {
    /// The whole surface. Content goes inside the insets.
    pub viewport_px: (i32, i32),
    pub insets_px: Edges<i32>,
    pub density: f32,
    /// For scripts that want to adapt. Text sizes come from the host, which may scale by role.
    pub font_scale: f32,
    pub locale: String,
    pub rtl: bool,
    pub contrast: Contrast,
    pub reduced_motion: bool,
    pub reduced_transparency: bool,
    pub differentiate_without_color: bool,
    /// Increases when a font finishes loading or the font configuration changes.
    pub font_rev: u32,
    /// Increases when the host palette changes. Layout ignores it.
    pub theme_rev: u32,
    pub metrics: Arc<Metrics>,
    /// True when the host's resolved system/surface color scheme is dark. Layout ignores it.
    pub dark: bool,
    /// Host application user-visible version name (Android `versionName` / iOS `CFBundleShortVersionString`).
    pub app_version_name: String,
    /// Host application build number (Android `longVersionCode` / iOS `CFBundleVersion`).
    pub app_version_build: String,
    /// Layout ignores it.
    pub app_state: AppState,
    /// True when the device shows 24-hour time. Layout ignores it.
    pub is_24_hour: bool,
}

impl Default for Env {
    fn default() -> Self {
        Self {
            viewport_px: (0, 0),
            insets_px: Edges::default(),
            density: 1.0,
            font_scale: 1.0,
            locale: "en".to_owned(),
            rtl: false,
            contrast: Contrast::default(),
            reduced_motion: false,
            reduced_transparency: false,
            differentiate_without_color: false,
            font_rev: 0,
            theme_rev: 0,
            metrics: Arc::default(),
            dark: false,
            app_version_name: String::new(),
            app_version_build: String::new(),
            app_state: AppState::default(),
            is_24_hour: false,
        }
    }
}
