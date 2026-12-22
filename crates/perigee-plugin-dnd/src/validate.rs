use crate::MAX_WINDOWS;
use crate::modules::dnd::*;
use perigee_types::ModuleFault;

const LAST_MS: f64 = 253402300799999.0;

fn check(ok: bool, message: &'static str) -> Result<(), ModuleFault> {
    ok.then_some(())
        .ok_or_else(|| ModuleFault::invalid_argument(message))
}

fn time(n: f64) -> bool {
    (0.0..=LAST_MS).contains(&n) && n.fract() == 0.0
}

pub fn rule(a: &SetRuleArgs) -> Result<(), ModuleFault> {
    check(
        !a.name.trim().is_empty() && a.name.len() <= 128 && a.trigger_description.len() <= 256,
        "invalid rule name or description",
    )?;
    check(
        a.windows.len() <= MAX_WINDOWS,
        "a rule has at most 256 windows",
    )?;
    check(
        a.windows.iter().all(|w| {
            time(w.from_ms) && time(w.to_ms) && w.to_ms > w.from_ms && w.label.len() <= 128
        }),
        "invalid rule window",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(from_ms: f64, to_ms: f64) -> SetRuleArgsWindows {
        SetRuleArgsWindows {
            from_ms,
            to_ms,
            label: "Class".into(),
        }
    }

    fn valid(name: &str, windows: Vec<SetRuleArgsWindows>) -> bool {
        rule(&SetRuleArgs {
            name: name.into(),
            trigger_description: String::new(),
            windows,
        })
        .is_ok()
    }

    #[test]
    fn a_rule_needs_a_name() {
        assert!(valid("Classes", vec![]));
        assert!(!valid("", vec![]));
        assert!(!valid("  ", vec![]));
        assert!(!valid(&"n".repeat(129), vec![]));
    }

    #[test]
    fn a_window_ends_after_it_starts() {
        assert!(valid("Classes", vec![window(0.0, 1.0)]));
        for (from, to) in [
            (5.0, 5.0),
            (6.0, 5.0),
            (-1.0, 5.0),
            (0.5, 5.0),
            (0.0, f64::NAN),
            (0.0, f64::INFINITY),
            (0.0, LAST_MS + 1.0),
        ] {
            assert!(!valid("Classes", vec![window(from, to)]), "{from}..{to}");
        }
    }

    #[test]
    fn windows_and_texts_are_bounded() {
        assert!(valid("Classes", vec![window(1.0, 2.0); MAX_WINDOWS]));
        assert!(!valid("Classes", vec![window(1.0, 2.0); MAX_WINDOWS + 1]));
        let mut long = window(1.0, 2.0);
        long.label = "l".repeat(129);
        assert!(!valid("Classes", vec![long]));
    }
}
