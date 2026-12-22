use crate::MAX_EVENTS;
use crate::modules::calendar::*;
use perigee_types::ModuleFault;
use std::collections::BTreeSet;

const LAST_MS: f64 = 253402300799999.0;
const DAY_MS: f64 = 86_400_000.0;

fn check(ok: bool, message: &'static str) -> Result<(), ModuleFault> {
    ok.then_some(())
        .ok_or_else(|| ModuleFault::invalid_argument(message))
}

fn time(n: f64) -> bool {
    (0.0..=LAST_MS).contains(&n) && n.fract() == 0.0
}

fn text(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max
}

/// The shape of an IANA name. Only the host knows which zones exist.
fn zone(s: &str) -> bool {
    text(s, 64) && (s.bytes()).all(|b| b.is_ascii_alphanumeric() || b"_+-/".contains(&b))
}

fn color(s: &str) -> bool {
    s.strip_prefix('#')
        .is_some_and(|hex| matches!(hex.len(), 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn sync(a: &SyncArgs) -> Result<(), ModuleFault> {
    check(text(&a.name, 128), "invalid calendar name")?;
    check(zone(&a.time_zone), "invalid time zone")?;
    check(
        a.color.as_deref().is_none_or(color),
        "a color is #RRGGBB or #AARRGGBB",
    )?;
    check(time(a.from_ms), "invalid from_ms")?;
    check(
        a.events.len() <= MAX_EVENTS,
        "a calendar sync has at most 1024 events",
    )?;
    let mut keys = BTreeSet::new();
    for e in &a.events {
        check(text(&e.key, 256), "invalid event key")?;
        check(keys.insert(&*e.key), "duplicate event key")?;
        check(!e.title.trim().is_empty(), "an event needs a title")?;
        check(
            time(e.start_ms) && time(e.end_ms) && e.end_ms > e.start_ms,
            "invalid event time",
        )?;
        check(
            e.all_day != Some(true) || (e.start_ms % DAY_MS == 0.0 && e.end_ms % DAY_MS == 0.0),
            "an all-day event starts and ends at midnight UTC",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(key: &str, start_ms: f64, end_ms: f64) -> SyncArgsEvents {
        SyncArgsEvents {
            key: key.into(),
            title: "Maths".into(),
            start_ms,
            end_ms,
            all_day: None,
            location: None,
            description: None,
        }
    }

    fn args(events: Vec<SyncArgsEvents>) -> SyncArgs {
        SyncArgs {
            name: "Classes".into(),
            color: None,
            time_zone: "Asia/Kolkata".into(),
            from_ms: 0.0,
            events,
        }
    }

    fn valid(edit: impl FnOnce(&mut SyncArgs)) -> bool {
        let mut args = args(vec![event("a", 1.0, 2.0)]);
        edit(&mut args);
        sync(&args).is_ok()
    }

    #[test]
    fn a_calendar_needs_a_name_a_zone_and_a_start() {
        assert!(valid(|_| {}));
        for name in ["", "  ", &"n".repeat(129)] {
            assert!(!valid(|a| a.name = name.into()), "{name:?}");
        }
        for zone in ["UTC", "Etc/GMT+5", "America/Port-au-Prince"] {
            assert!(valid(|a| a.time_zone = zone.into()), "{zone:?}");
        }
        for zone in ["", " ", "Asia/Kol kata", &"z".repeat(65)] {
            assert!(!valid(|a| a.time_zone = zone.into()), "{zone:?}");
        }
        for from in [-1.0, 0.5, f64::NAN, f64::INFINITY, LAST_MS + 1.0] {
            assert!(!valid(|a| a.from_ms = from), "{from}");
        }
    }

    #[test]
    fn a_color_is_hex_with_six_or_eight_digits() {
        for color in ["#1a73E8", "#801A73E8"] {
            assert!(valid(|a| a.color = Some(color.into())), "{color}");
        }
        for color in [
            "", "#", "1A73E8", "#FFF", "#1A73E", "#1A73EG", "#1A73E8F", "red", "#é73E8",
        ] {
            assert!(!valid(|a| a.color = Some(color.into())), "{color}");
        }
    }

    #[test]
    fn an_event_has_a_key_a_title_and_ends_after_it_starts() {
        for key in ["", " ", &"k".repeat(257)] {
            assert!(!valid(|a| a.events[0].key = key.into()), "{key:?}");
        }
        assert!(!valid(|a| a.events[0].title = " ".into()));
        for (from, to) in [
            (5.0, 5.0),
            (6.0, 5.0),
            (-1.0, 5.0),
            (0.5, 5.0),
            (0.0, f64::NAN),
            (0.0, LAST_MS + 1.0),
        ] {
            assert!(!valid(|a| a.events = vec![event("a", from, to)]));
        }
    }

    #[test]
    fn an_all_day_event_covers_whole_days_in_utc() {
        for (from, to, ok) in [
            (0.0, DAY_MS, true),
            (DAY_MS * 20_000.0, DAY_MS * 20_003.0, true),
            (0.0, DAY_MS - 1.0, false),
            (1.0, DAY_MS, false),
            (DAY_MS, DAY_MS, false),
        ] {
            let all_day = |a: &mut SyncArgs| {
                a.events = vec![event("a", from, to)];
                a.events[0].all_day = Some(true);
            };
            assert_eq!(valid(all_day), ok, "{from}..{to}");
        }
    }

    #[test]
    fn keys_are_unique_and_events_are_bounded() {
        let events = |n: usize| (0..n).map(|i| event(&i.to_string(), 1.0, 2.0)).collect();
        assert!(valid(|a| a.events = events(MAX_EVENTS)));
        assert!(!valid(|a| a.events = events(MAX_EVENTS + 1)));
        assert!(!valid(|a| a.events.push(event("a", 3.0, 4.0))));
    }
}
