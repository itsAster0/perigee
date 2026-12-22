use std::fmt;
use std::ops::RangeInclusive;
use std::time::Duration;

/// Every number that an app can change, with what it may be. A build or a tuning store can set
/// them by these names.
pub const SETTINGS: [(&str, RangeInclusive<f64>); 7] = [
    // 0 measures nothing, whatever the user chose.
    ("enabled", 0.0..=1.0),
    // 0 leaves out spans and keeps stages, frames and faults.
    ("spans", 0.0..=1.0),
    // The share of runs that get details.
    ("detail_rate", 0.0..=1.0),
    ("sample_interval_ms", 1.0..=1_000.0),
    ("slow_ms", 1.0..=10_000.0),
    ("save_every_s", 5.0..=3_600.0),
    ("max_reports", 1.0..=64.0),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub enabled: bool,
    pub spans: bool,
    pub detail_rate: f64,
    pub sample_interval: Duration,
    pub slow: Duration,
    pub save_every: Duration,
    pub max_reports: usize,
}

impl Settings {
    /// A debug build gets details in every run, a release build in one of a hundred.
    pub fn new(debug: bool) -> Self {
        Self {
            enabled: true,
            spans: true,
            detail_rate: if debug { 1.0 } else { 0.01 },
            sample_interval: Duration::from_millis(5),
            // One frame at 60 Hz.
            slow: Duration::from_micros(16_667),
            save_every: Duration::from_secs(30),
            max_reports: 8,
        }
    }

    /// Takes one setting of `from`. Returns whether there is such a setting.
    pub(crate) fn copy(&mut self, name: &str, from: &Self) -> bool {
        match name {
            "enabled" => self.enabled = from.enabled,
            "spans" => self.spans = from.spans,
            "detail_rate" => self.detail_rate = from.detail_rate,
            "sample_interval_ms" => self.sample_interval = from.sample_interval,
            "slow_ms" => self.slow = from.slow,
            "save_every_s" => self.save_every = from.save_every,
            "max_reports" => self.max_reports = from.max_reports,
            _ => return false,
        }
        true
    }

    pub fn set(&mut self, name: &str, value: f64) -> Result<(), InvalidSetting> {
        let known = SETTINGS.iter().find(|(known, _)| *known == name);
        if !known.is_some_and(|(_, range)| range.contains(&value)) {
            return Err(InvalidSetting {
                name: name.to_owned(),
                range: known.map(|(_, range)| range.clone()),
            });
        }
        match name {
            "enabled" => self.enabled = value != 0.0,
            "spans" => self.spans = value != 0.0,
            "detail_rate" => self.detail_rate = value,
            "sample_interval_ms" => self.sample_interval = Duration::from_secs_f64(value / 1e3),
            "slow_ms" => self.slow = Duration::from_secs_f64(value / 1e3),
            "save_every_s" => self.save_every = Duration::from_secs_f64(value),
            "max_reports" => self.max_reports = value as usize,
            _ => unreachable!("every name in SETTINGS is handled"),
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InvalidSetting {
    pub name: String,
    /// `None` for a name that doesn't exist.
    pub range: Option<RangeInclusive<f64>>,
}

impl fmt::Display for InvalidSetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.range {
            None => write!(f, "insights have no setting `{}`", self.name),
            Some(range) => write!(
                f,
                "insights setting `{}` must be from {} to {}",
                self.name,
                range.start(),
                range.end()
            ),
        }
    }
}

impl std::error::Error for InvalidSetting {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_takes_its_whole_range() {
        let mut settings = Settings::new(false);
        for (name, range) in &SETTINGS {
            settings.set(name, *range.start()).unwrap();
            assert!(settings.copy(name, &Settings::new(false)));
            settings.set(name, *range.end()).unwrap();
            assert!(settings.set(name, range.end() + 1.0).is_err());
            assert!(settings.set(name, f64::NAN).is_err());
        }
        assert!(settings.set("other", 1.0).is_err());
    }
}
