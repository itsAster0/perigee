use crate::modules::notifications::*;
use perigee_types::ModuleFault;
use std::collections::BTreeMap;

const LAST_MS: f64 = 253402300799999.0;
pub const YEAR_MS: f64 = 31_536_000_000.0;
/// Android counts progress in 32 bits.
const MAX_PROGRESS: f64 = i32::MAX as f64;
const DEFAULT_MAX: f64 = 100.0;

pub fn check(ok: bool, message: &'static str) -> Result<(), ModuleFault> {
    ok.then_some(())
        .ok_or_else(|| ModuleFault::invalid_argument(message))
}

pub fn valid_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn whole(n: f64, min: f64, max: f64) -> bool {
    (min..=max).contains(&n) && n.fract() == 0.0
}

pub fn time(n: Option<f64>) -> bool {
    n.is_none_or(|n| whole(n, 0.0, LAST_MS))
}

fn text(s: &Option<String>, max: usize) -> bool {
    s.as_ref().is_none_or(|s| (1..=max).contains(&s.len()))
}

fn valid_route(s: &str) -> bool {
    (1..=128).contains(&s.len()) && !s.chars().any(char::is_control)
}

fn valid_params(params: &Option<BTreeMap<String, String>>) -> bool {
    params.as_ref().is_none_or(|p| {
        p.len() <= 16
            && p.iter().all(|(k, v)| valid_id(k) && v.len() <= 256)
            && p.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() <= 1024
    })
}

pub fn channel(a: &ChannelArgs) -> Result<(), ModuleFault> {
    check(
        valid_id(&a.id) && (1..=128).contains(&a.name.len()) && text(&a.description, 300),
        "invalid notification channel",
    )
}

/// `from` and `to` are the positions of the first and last byte, as `string.find` returns them.
fn valid_tone_span(text: &str, from: i64, to: i64) -> bool {
    let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
        return false;
    };
    (1..=to).contains(&from) && text.is_char_boundary(from - 1) && text.is_char_boundary(to)
}

pub fn post(a: &PostArgs) -> Result<(), ModuleFault> {
    check(
        valid_id(&a.id)
            && valid_id(&a.channel)
            && (1..=256).contains(&a.title.len())
            && a.body.len() <= 2048
            && a.title_tone
                .as_ref()
                .is_none_or(|t| valid_tone_span(&a.title, t.from, t.to))
            && a.body_tone
                .as_ref()
                .is_none_or(|t| valid_tone_span(&a.body, t.from, t.to))
            && time(a.at_ms)
            && a.route.as_deref().is_none_or(valid_route)
            && (a.params.is_none() || a.route.is_some())
            && valid_params(&a.params),
        "invalid notification",
    )?;
    check(
        text(&a.big_text, 5120)
            && (a.lines.as_ref())
                .is_none_or(|l| l.len() <= 20 && l.iter().all(|line| line.len() <= 256))
            && text(&a.sub_text, 256)
            && text(&a.short_text, 64)
            && time(a.countdown_to_ms)
            && a.timeout_ms.is_none_or(|t| whole(t, 1.0, YEAR_MS)),
        "invalid notification style",
    )?;
    if let Some(p) = &a.progress {
        progress(p)?;
    }
    if let Some(actions) = &a.actions {
        check(actions.len() <= 3, "a notification has at most 3 actions")?;
        for (at, action) in actions.iter().enumerate() {
            let routed = match action.kind {
                // `auto_cancel` decides for a button that opens the app.
                PostArgsActionsKind::Route => {
                    action.route.as_deref().is_some_and(valid_route) && action.dismiss != Some(true)
                }
                PostArgsActionsKind::Event => action.route.is_none(),
            };
            check(
                routed
                    && valid_id(&action.id)
                    && actions[..at].iter().all(|other| other.id != action.id)
                    && (1..=128).contains(&action.title.len())
                    && valid_params(&action.params),
                "invalid notification action",
            )?;
        }
    }
    Ok(())
}

impl PostArgsProgress {
    /// Where the bar ends: `max`, else the sum of the segments, else 100.
    pub fn bar_max(&self) -> f64 {
        let segments = self.segments.iter().flatten().sum::<f64>();
        (self.max).unwrap_or(if segments > 0.0 {
            segments
        } else {
            DEFAULT_MAX
        })
    }
}

fn progress(p: &PostArgsProgress) -> Result<(), ModuleFault> {
    let max = p.bar_max();
    let segments = p.segments.as_deref().unwrap_or_default();
    let segment_tones = p.segment_tones.as_deref().unwrap_or_default();
    let points = p.points.as_deref().unwrap_or_default();
    let point_tones = p.point_tones.as_deref().unwrap_or_default();
    let segment_count = if segments.is_empty() {
        1
    } else {
        segments.len()
    };
    let timed = match (p.from_ms, p.to_ms) {
        (None, None) => false,
        (Some(from), Some(to)) if from < to => true,
        _ => return check(false, "progress needs from_ms before to_ms"),
    };
    let bar = timed || p.value.is_some() || p.indeterminate == Some(true);
    check(
        time(p.from_ms)
            && time(p.to_ms)
            && !(timed && p.value.is_some())
            // A promoted notification may show only its countdown or short text.
            && (bar || p.promoted == Some(true))
            && whole(max, 1.0, MAX_PROGRESS)
            && p.value.is_none_or(|v| whole(v, 0.0, MAX_PROGRESS))
            && segments.len() <= 16
            && segments.iter().all(|s| whole(*s, 1.0, MAX_PROGRESS))
            && (segments.is_empty() || segments.iter().sum::<f64>() == max)
            && (segment_tones.is_empty() || segment_tones.len() == segment_count)
            && points.len() <= 16
            && points.iter().all(|at| whole(*at, 0.0, max))
            && (point_tones.is_empty() || point_tones.len() == points.len()),
        "invalid notification progress",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice() -> PostArgs {
        PostArgs {
            id: "inbox".into(),
            channel: "news".into(),
            title: "News".into(),
            body: String::new(),
            title_tone: None,
            body_tone: None,
            at_ms: None,
            route: None,
            params: None,
            big_text: None,
            lines: None,
            sub_text: None,
            short_text: None,
            countdown_to_ms: None,
            ongoing: None,
            only_alert_once: None,
            auto_cancel: None,
            timeout_ms: None,
            progress: None,
            actions: None,
        }
    }

    fn with(change: impl FnOnce(&mut PostArgs)) -> bool {
        let mut a = notice();
        change(&mut a);
        post(&a).is_ok()
    }

    #[test]
    fn plain_bounds() {
        let one = Some([("id".into(), "42".into())].into());
        assert!(with(|_| ()));
        assert!(!with(|a| a.params = one.clone()));
        assert!(with(|a| {
            a.route = Some("inbox".into());
            a.params = one;
        }));
        assert!(!with(|a| a.at_ms = Some(f64::NAN)));
        assert!(!with(|a| {
            a.route = Some("inbox".into());
            a.params = Some((0..17).map(|n| (n.to_string(), "x".into())).collect());
        }));
        assert!(!valid_id(&"x".repeat(65)));
    }

    #[test]
    fn style_bounds() {
        assert!(with(|a| a.big_text = Some("x".repeat(5120))));
        assert!(!with(|a| a.big_text = Some("x".repeat(5121))));
        assert!(with(|a| a.lines = Some(vec!["x".into(); 20])));
        assert!(!with(|a| a.lines = Some(vec!["x".into(); 21])));
        assert!(!with(|a| a.short_text = Some(String::new())));
        assert!(!with(|a| a.countdown_to_ms = Some(-1.0)));
        for (timeout, ok) in [(1.0, true), (0.0, false), (1.5, false)] {
            assert_eq!(with(|a| a.timeout_ms = Some(timeout)), ok);
        }
    }

    #[test]
    fn progress_forms() {
        fn bar(change: impl FnOnce(&mut PostArgsProgress)) -> bool {
            let mut p = PostArgsProgress {
                value: None,
                max: None,
                indeterminate: None,
                from_ms: None,
                to_ms: None,
                segments: None,
                segment_tones: None,
                points: None,
                point_tones: None,
                promoted: None,
            };
            change(&mut p);
            progress(&p).is_ok()
        }
        assert!(!bar(|_| ()));
        assert!(bar(|p| p.promoted = Some(true)));
        assert!(bar(|p| p.indeterminate = Some(true)));
        // The host clamps a value past the end.
        assert!(bar(|p| p.value = Some(101.0)));
        assert!(!bar(|p| p.value = Some(0.5)));
        assert!(!bar(|p| {
            p.value = Some(0.0);
            p.max = Some(0.0);
        }));
        let timed = |p: &mut PostArgsProgress| {
            p.from_ms = Some(1000.0);
            p.to_ms = Some(2000.0);
        };
        assert!(bar(timed));
        assert!(!bar(|p| p.from_ms = Some(1000.0)));
        assert!(!bar(|p| {
            timed(p);
            p.to_ms = Some(1000.0);
        }));
        assert!(!bar(|p| {
            timed(p);
            p.value = Some(1.0);
        }));
        let split = |p: &mut PostArgsProgress| {
            p.value = Some(3.0);
            p.segments = Some(vec![4.0, 5.0]);
            p.points = Some(vec![4.0, 9.0]);
        };
        assert!(bar(split));
        assert!(!bar(|p| {
            split(p);
            p.max = Some(10.0);
        }));
        assert!(!bar(|p| {
            split(p);
            p.points = Some(vec![10.0]);
        }));
        assert!(!bar(|p| {
            split(p);
            p.segments = Some(vec![9.0, 0.0]);
        }));
    }

    #[test]
    fn action_bounds() {
        let action = |id: &str, kind, route: Option<&str>| PostArgsActions {
            id: id.into(),
            title: "Go".into(),
            kind,
            dismiss: None,
            route: route.map(String::from),
            params: None,
        };
        let event = |id: &str| action(id, PostArgsActionsKind::Event, None);
        assert!(with(
            |a| a.actions = Some(vec![event("a"), event("b"), event("c")])
        ));
        assert!(!with(
            |a| a.actions = Some(["a", "b", "c", "d"].map(event).to_vec())
        ));
        assert!(!with(|a| a.actions = Some(vec![event("a"), event("a")])));
        let route = |route| action("open", PostArgsActionsKind::Route, route);
        assert!(with(|a| a.actions = Some(vec![route(Some("inbox"))])));
        assert!(!with(|a| a.actions = Some(vec![route(Some(""))])));
        assert!(!with(|a| a.actions = Some(vec![route(None)])));
        let mixed = action("a", PostArgsActionsKind::Event, Some("inbox"));
        assert!(!with(|a| a.actions = Some(vec![mixed])));
        let dismissing = |mut action: PostArgsActions| {
            action.dismiss = Some(true);
            with(|a| a.actions = Some(vec![action]))
        };
        assert!(dismissing(event("a")));
        assert!(!dismissing(route(Some("inbox"))));
    }

    #[test]
    fn semantic_tone_bounds() {
        let title = |from, to| {
            with(|a| {
                // "·" takes bytes 7 and 8, so "Lab" is 10 to 12.
                a.title = "CS101 · Lab".into();
                a.title_tone = Some(PostArgsTitleTone {
                    from,
                    to,
                    tone: PostArgsTitleToneTone::Caution,
                });
            })
        };
        assert!(title(10, 12) && title(1, 12) && title(7, 8) && title(1, 1));
        for (from, to) in [
            (7, 7),
            (8, 12),
            (0, 3),
            (-1, 3),
            (4, 3),
            (10, 13),
            (1, i64::MAX),
        ] {
            assert!(!title(from, to), "{from} to {to}");
        }
        let body = |body: &str| {
            with(|a| {
                a.body = body.into();
                a.body_tone = Some(PostArgsBodyTone {
                    from: 1,
                    to: 4,
                    tone: PostArgsBodyToneTone::Info,
                });
            })
        };
        assert!(body("Room 302") && !body(""));
    }

    #[test]
    fn progress_tones_match_their_marks() {
        use PostArgsProgressPointTones as Point;
        use PostArgsProgressSegmentTones as Segment;
        let bar = |segments: &[f64], tones: Vec<Segment>, points: &[f64], marks: Vec<Point>| {
            with(|a| {
                a.progress = Some(PostArgsProgress {
                    value: Some(4.0),
                    max: Some(10.0),
                    indeterminate: None,
                    from_ms: None,
                    to_ms: None,
                    segments: (!segments.is_empty()).then(|| segments.to_vec()),
                    segment_tones: Some(tones),
                    points: Some(points.to_vec()),
                    point_tones: Some(marks),
                    promoted: None,
                });
            })
        };
        assert!(bar(&[], vec![], &[], vec![]));
        // A bar without segments is one segment.
        assert!(bar(&[], vec![Segment::Safe], &[], vec![]));
        assert!(!bar(&[], vec![Segment::Safe, Segment::None], &[], vec![]));
        assert!(bar(
            &[4.0, 6.0],
            vec![Segment::None, Segment::Danger],
            &[4.0],
            vec![Point::Info]
        ));
        assert!(!bar(&[4.0, 6.0], vec![Segment::Safe], &[], vec![]));
        assert!(!bar(&[], vec![], &[4.0], vec![Point::Info, Point::None]));
        assert!(!bar(&[], vec![], &[], vec![Point::Info]));
    }
}
