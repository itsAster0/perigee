//! Versions of contracts, and the ranges that others accept.

use std::fmt;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
}

impl Version {
    pub const fn new(major: u16, minor: u16) -> Self {
        Self { major, minor }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

impl FromStr for Version {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        text.split_once('.')
            .and_then(|(major, minor)| Some(Self::new(major.parse().ok()?, minor.parse().ok()?)))
            // Reject spellings such as `01.0` and `+1.0`, so one version has one form.
            .filter(|version| version.to_string() == text)
            .ok_or_else(|| format!("`{text}` is not a version such as `1.0`"))
    }
}

/// From `min` up to, but not including, `below`. Written `1.0..2.0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VersionRange {
    min: Version,
    below: Version,
}

impl VersionRange {
    /// `None` for a range that nothing can be in.
    pub fn new(min: Version, below: Version) -> Option<Self> {
        (min < below).then_some(Self { min, below })
    }

    /// Everything that keeps the promises of this version.
    pub const fn compatible(version: Version) -> Self {
        Self {
            min: version,
            below: Version::new(version.major.saturating_add(1), 0),
        }
    }

    pub fn contains(self, version: Version) -> bool {
        self.min <= version && version < self.below
    }

    pub fn bounds(self) -> (Version, Version) {
        (self.min, self.below)
    }
}

impl fmt::Display for VersionRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}..{}", self.min, self.below)
    }
}

impl FromStr for VersionRange {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let invalid = || format!("`{text}` is not a range such as `1.0..2.0`");
        let (min, below) = text.split_once("..").ok_or_else(invalid)?;
        Self::new(min.parse()?, below.parse()?).ok_or_else(invalid)
    }
}
