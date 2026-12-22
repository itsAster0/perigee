//! Numbers that a build gives its app: limits of the engine and settings of plugins.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use perigee_sdk::limits::Limits;
use serde::Deserialize;

use crate::Result;

/// The bridge reads it with `option_env!`.
pub(crate) const VARIABLE: &str = "PERIGEE_TUNING";

/// `tuning` in `perigee.json`. The numbers of a variant win over those for all.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TuningJson {
    #[serde(default)]
    all: BTreeMap<String, f64>,
    #[serde(default)]
    debug: BTreeMap<String, f64>,
    #[serde(default)]
    release: BTreeMap<String, f64>,
}

/// What [`VARIABLE`] holds for this build, or `None` without any numbers. `options` are those of
/// the command line, which win.
pub(crate) fn resolve(
    json: &TuningJson,
    options: &[String],
    release: bool,
) -> Result<Option<String>> {
    let mut values = json.all.clone();
    values.extend(if release { &json.release } else { &json.debug }.clone());
    for option in options {
        let pair = option.split_once('=');
        let (name, value) = pair
            .and_then(|(name, value)| Some((name.trim(), value.trim().parse().ok()?)))
            .ok_or_else(|| format!("--tune {option}: expected name=number"))?;
        values.insert(name.to_owned(), value);
    }
    let mut limits = Limits::default();
    for (name, value) in &values {
        let is_name = |c: char| c.is_ascii_alphanumeric() || "._-/@".contains(c);
        if !name.contains('.') || !name.chars().all(is_name) || !value.is_finite() {
            return Err(format!(
                "tuning `{name}`: expected a name such as `limits.turn_ms` and a number"
            ));
        }
        if let Some(limit) = name.strip_prefix("limits.") {
            if *value < 0.0 || value.fract() != 0.0 {
                return Err(format!("tuning `{name}` must be a whole number"));
            }
            if !limits.set(limit, *value as u64) {
                return Err(format!(
                    "tuning `{name}`: no such limit (known: {}, plugins.<id>.<name>)",
                    Limits::NAMES.join(", ")
                ));
            }
        }
    }
    let list: Vec<_> = (values.iter())
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    Ok((!list.is_empty()).then(|| list.join(",")))
}

/// Numbers that nobody reads would look as if they had no effect.
pub(crate) fn check_bridge(bridge: &Path) -> Result<()> {
    if mentions(&bridge.join("src")) {
        return Ok(());
    }
    Err(format!(
        "{} never reads {VARIABLE}, so tuning would do nothing; see \"Tuning\" in docs/native-host-adapters.md",
        bridge.display()
    ))
}

fn mentions(path: &Path) -> bool {
    if path.is_dir() {
        let entries = fs::read_dir(path).into_iter().flatten().flatten();
        return entries.into_iter().any(|entry| mentions(&entry.path()));
    }
    path.extension().is_some_and(|it| it == "rs")
        && fs::read_to_string(path).is_ok_and(|text| text.contains(VARIABLE))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(json: &str, options: &[&str], release: bool) -> Result<Option<String>> {
        let options: Vec<_> = options.iter().map(|&it| it.to_owned()).collect();
        resolve(&serde_json::from_str(json).unwrap(), &options, release)
    }

    #[test]
    fn the_command_line_wins_over_the_variant_and_the_variant_over_all() {
        let json = r#"{
            "all": { "limits.turn_ms": 300, "insights.detail_rate": 0.02 },
            "debug": { "insights.detail_rate": 1 }
        }"#;
        let text = |options: &[&str], release| resolved(json, options, release).unwrap().unwrap();
        assert_eq!(
            text(&[], true),
            "insights.detail_rate=0.02,limits.turn_ms=300"
        );
        assert_eq!(
            text(&[], false),
            "insights.detail_rate=1,limits.turn_ms=300"
        );
        assert_eq!(
            text(
                &["limits.turn_ms=400", "limits.plugins.@perigee/http.slots=4"],
                false
            ),
            "insights.detail_rate=1,limits.plugins.@perigee/http.slots=4,limits.turn_ms=400"
        );
        assert_eq!(resolved("{}", &[], true).unwrap(), None);
    }

    #[test]
    fn mistakes_are_named() {
        for (option, message) in [
            ("limits.turn_ms", "expected name=number"),
            ("limits.turn_ms=fast", "expected name=number"),
            ("limits.turn=5", "no such limit"),
            ("limits.turn_ms=1.5", "whole number"),
            ("detail_rate=1", "expected a name such as"),
            ("insights.a,b=1", "expected a name such as"),
            ("insights.detail_rate=NaN", "expected a name such as"),
        ] {
            let error = resolved("{}", &[option], false).unwrap_err();
            assert!(error.contains(message), "{option}: {error}");
        }
    }
}
