//! Where things go, what is measured for it, and what happens when that fails.

#![forbid(unsafe_code)]

mod common;

use std::sync::Arc;

use common::{SURFACE, Stage, button, controls, env, n, node, row, text, view};
use perigee_builtins::components::{
    button as button_spec, scroll, slider as slider_spec, text as text_spec,
};
use perigee_layout::{
    CacheLimits, IslandOutcome, IslandReport, LayoutFault, MAX_ISLAND_PX, Recovery,
};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::geometry::Edges;
use perigee_types::shared::id;
use perigee_types::text::{MeasureError, TextMetrics, TextRequest, TextWidth};
use perigee_types::wire::Op;
use perigee_types::{MeasureRev, NodeId, OwnerId, PropId, Value};

fn words(request: &TextRequest) -> String {
    let spans = request.content.spans.iter();
    spans.map(|span| span.text.as_str()).collect()
}

/// The widths asked for one text, in order.
fn asked(requests: &[TextRequest], about: &str) -> Vec<TextWidth> {
    (requests.iter())
        .filter(|request| words(request) == about)
        .map(|request| request.width)
        .collect()
}

fn moved(places: &[Op]) -> Vec<NodeId> {
    let ids = places.iter().map(|op| match op {
        Op::Place { id, .. } => *id,
        other => panic!("{other:?} isn't a place"),
    });
    ids.collect()
}

#[test]
fn the_root_fills_the_content_area() {
    let mut env = env(400, 800, 2.0);
    env.insets_px = Edges {
        start: 10,
        top: 50,
        end: 0,
        bottom: 30,
    };
    let mut stage = Stage::new(env);
    let (root, child) = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::PADDING_TOP, n(4.0))]);
        (root, view(txn, root, &[(id::HEIGHT, n(5000.0))]))
    });
    assert_eq!(stage.rect(root), (10, 50, 390, 720));
    // It may shrink, because an empty box has no smallest height.
    assert_eq!(stage.rect(child), (0, 8, 390, 712));
}

#[test]
fn flex_row_grow_shares() {
    let mut stage = Stage::new(env(300, 100, 1.0));
    let [a, b] = stage.build(|txn| {
        let root = view(txn, SURFACE, &[row()]);
        [1.0, 2.0].map(|grow| view(txn, root, &[(id::GROW, n(grow))]))
    });
    assert_eq!(stage.rect(a), (0, 0, 100, 100));
    assert_eq!(stage.rect(b), (100, 0, 200, 100));
}

#[test]
fn min_max_content_queries_reach_measurer() {
    let mut stage = Stage::new(env(120, 100, 1.0));
    let (words, long) = ("ab cdef", "one two three four five");
    let [a, b] = stage.build(|txn| {
        let root = view(txn, SURFACE, &[row()]);
        [text(txn, root, words, &[]), text(txn, root, long, &[])]
    });
    let requests = stage.port.take();
    for about in [words, long] {
        let widths = asked(&requests, about);
        assert!(widths.contains(&TextWidth::MinContent), "{widths:?}");
        assert!(widths.contains(&TextWidth::MaxContent), "{widths:?}");
        assert!(matches!(widths.last(), Some(TextWidth::Definite(_))));
    }
    let ((.., a_width, _), (b_start, _, b_width, b_height)) = (stage.rect(a), stage.rect(b));
    assert!(a_width >= 32, "the longest word of the first stays whole");
    assert_eq!((b_start, b_start + b_width), (a_width, 120));
    assert_eq!(b_height, 100, "stretched");
}

#[test]
fn fractional_density_snaps_edges_once() {
    let mut stage = Stage::new(env(1080, 500, 2.625));
    let children = stage.build(|txn| {
        let root = view(txn, SURFACE, &[row(), (id::PADDING_START, n(0.3))]);
        [(); 7].map(|()| {
            let child = view(txn, root, &[(id::GROW, n(1.0))]);
            view(txn, child, &[]);
            child
        })
    });
    let mut edge = 1;
    for child in children {
        let (x, _, w, _) = stage.rect(child);
        assert_eq!(x, edge, "no gap and no overlap");
        assert!((154..=155).contains(&w), "{w}");
        edge += w;
    }
    assert_eq!(edge, 1080);
}

#[test]
fn text_measured_at_final_snapped_width() {
    let mut stage = Stage::new(env(1080, 2000, 2.625));
    let texts = [
        "one two three four five six seven",
        "eight nine ten eleven",
        "x",
    ];
    let nodes = stage.build(|txn| {
        let root = view(txn, SURFACE, &[row(), (id::PADDING_START, n(1.7))]);
        texts.map(|words| {
            let style = [(id::GROW, n(1.0)), (id::BASIS, n(0.0))];
            text(txn, root, words, &style)
        })
    });
    let requests = stage.port.take();
    for (words, node) in texts.iter().zip(nodes) {
        let (_, _, width, _) = stage.rect(node);
        let last = asked(&requests, words).pop();
        assert_eq!(last, Some(TextWidth::Definite(width)), "{words}");
    }
}

#[test]
fn a_stretched_text_costs_one_call() {
    let mut stage = Stage::new(env(300, 800, 1.0));
    stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        text(txn, root, "one two three four five six seven eight", &[]);
    });
    assert_eq!(stage.port.take().len(), 1);
}

fn words_len(words: &str) -> i32 {
    words.len() as i32
}

#[test]
fn long_word_stays_inside_parent() {
    let url = "https://example.com/a/path/without/any/place/to/break/it";
    let mut stage = Stage::new(env(200, 900, 1.0));
    let start = (id::ALIGN, "start".into());
    let (inside, beside) = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::PADDING_START, n(10.0))]);
        let stretched = text(txn, root, url, &[]);
        let column = view(txn, root, std::slice::from_ref(&start));
        let aligned = text(txn, column, url, &[]);
        // Their parent takes its size before it knows how wide it may be.
        let narrow = view(txn, root, &[start.clone(), row()]);
        let pushed = view(txn, narrow, &[]);
        let early = text(txn, pushed, url, &[]);
        let single = view(txn, root, &[row()]);
        let alone = text(txn, single, url, &[]);
        let nested = view(txn, single, &[]);
        let deep = text(txn, nested, url, &[]);
        let shared = view(txn, root, &[row()]);
        let words = text(txn, shared, url, &[(id::MIN_WIDTH, n(0.0))]);
        let press = button(txn, shared, "Open", &[]);
        (
            vec![
                (stretched, 200),
                (aligned, 190),
                (early, 190),
                (alone, 190),
                (deep, 190),
            ],
            (words, press),
        )
    });
    for (node, parent) in inside {
        let (x, _, w, h) = stage.rect(node);
        assert!(x >= 0 && x + w <= parent, "{node:?} is {w} wide");
        assert_eq!(h, 20 * (words_len(url) * 8 / w + 1), "room for every line");
    }
    let ((_, _, words, _), (x, _, w, _)) = (stage.rect(beside.0), stage.rect(beside.1));
    assert_eq!((words, x, x + w), (190 - w, words, 190));
    assert_eq!(w, 4 * 7 + 48, "the label stays whole");
}

#[test]
fn buttons_use_the_native_metrics() {
    let mut stage = Stage::new(env(1080, 2000, 2.625));
    let plain = [(button_spec::VARIANT, Value::from("plain"))];
    let [short, long, thin] = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::ALIGN, "start".into())]);
        [
            button(txn, root, "a", &[]),
            button(txn, root, "Continue", &[]),
            button(txn, root, "Continue", &plain),
        ]
    });
    // 58 by 40, then 8 characters of 18 px and the space around them.
    assert_eq!(stage.rect(short), (0, 0, 152, 105));
    assert_eq!(stage.rect(long), (0, 105, 8 * 18 + 2 * 63, 105));
    let (_, _, w, h) = stage.rect(thin);
    assert_eq!((w, h), (8 * 18 + 2 * 32, 105));
    for request in stage.port.take() {
        let control = request.content.style.control.as_deref();
        assert!(control.is_some_and(|name| name.starts_with("button.")));
    }
}

#[test]
fn baselines_line_up() {
    let mut stage = Stage::new(env(600, 400, 1.0));
    let [title, body, press] = stage.build(|txn| {
        let root = view(txn, SURFACE, &[row(), (id::ALIGN, "baseline".into())]);
        let title = text(txn, root, "Big", &[(text_spec::ROLE, "title".into())]);
        [
            title,
            text(txn, root, "small", &[]),
            button(txn, root, "Go", &[]),
        ]
    });
    // The fake puts a baseline at three quarters of a line. The label is centred in its button.
    let line = |node, height: f64, inside: f64| f64::from(stage.rect(node).1) + inside + height;
    let (title, body) = (line(title, 28.0 * 0.75, 0.0), line(body, 15.0, 0.0));
    let press = line(press, 18.0 * 0.75, (40.0 - 18.0) / 2.0);
    assert!((title - body).abs() <= 1.0 && (title - press).abs() <= 1.0);
}

#[test]
fn fixed_controls_come_from_the_metrics() {
    let mut stage = Stage::new(env(400, 400, 1.5));
    let switch = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::ALIGN, "start".into())]);
        node(txn, root, "switch", &[])
    });
    assert_eq!(stage.rect(switch), (0, 0, 78, 48));
    assert_eq!(stage.port.take(), vec![]);
}

#[test]
fn a_missing_metric_names_the_control_and_heals() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    stage.env.metrics = Arc::new(Metrics::default());
    let fault = stage.edit(|txn| {
        let root = view(txn, SURFACE, &[]);
        button(txn, root, "Go", &[]);
    });
    let Err(LayoutFault::MissingMetric { metric, .. }) = fault else {
        panic!("{fault:?}");
    };
    assert_eq!(metric, "button.filled");
    stage.env.metrics = controls(2);
    assert_eq!(stage.again().expect("a layout").len(), 2);
}

#[test]
fn scrolling_content_keeps_its_size() {
    let mut stage = Stage::new(env(300, 200, 1.0));
    let (list, rows, strip, cards) = stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        let padding = [(id::PADDING_BOTTOM, n(16.0)), (id::GROW, n(1.0))];
        let list = node(txn, root, scroll::NAME, &padding);
        let tall = [(id::HEIGHT, n(100.0)), (id::MARGIN_BOTTOM, n(4.0))];
        let rows = [(); 5].map(|()| view(txn, list, &tall));
        let strip = node(
            txn,
            root,
            scroll::NAME,
            &[(scroll::AXIS, "horizontal".into())],
        );
        let wide = [(id::WIDTH, n(200.0)), (id::HEIGHT, n(50.0))];
        (list, rows, strip, [(); 3].map(|()| view(txn, strip, &wide)))
    });
    assert_eq!(stage.rect(list), (0, 0, 300, 150));
    assert_eq!(stage.record(list).content, Some((300, 5 * 104 + 16)));
    assert_eq!(stage.rect(rows[4]), (0, 416, 300, 100));
    assert_eq!(stage.rect(strip), (0, 150, 300, 50));
    assert_eq!(stage.record(strip).content, Some((600, 50)));
    assert_eq!(stage.rect(cards[2]), (400, 0, 200, 50));
    assert_eq!(stage.record(cards[2]).content, None);

    // Content that grows out of sight still reaches the renderer.
    let places = stage.edit(|txn| txn.set(rows[4], id::HEIGHT, &n(120.0)));
    assert_eq!(moved(&places.expect("a layout").1), [list, rows[4]]);
    assert_eq!(stage.record(list).content, Some((300, 5 * 104 + 36)));

    // A wide box in a vertical strip stays unshrunk only along the new axis.
    stage.build(|txn| {
        txn.set(strip, scroll::AXIS, &"vertical".into())
            .expect("valid")
    });
    assert_eq!(stage.rect(cards[2]), (0, 100, 200, 50));
}

#[test]
fn absolute_children_use_their_parent() {
    let mut stage = Stage::new(env(400, 400, 2.0));
    let badge = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::PADDING_TOP, n(50.0))]);
        let card = view(
            txn,
            root,
            &[(id::HEIGHT, n(50.0)), (id::MARGIN_START, n(20.0))],
        );
        let place = [
            (id::POSITION, "absolute".into()),
            (id::INSET_END, n(-5.0)),
            (id::INSET_TOP, n(10.0)),
            (id::WIDTH, n(20.0)),
            (id::HEIGHT, n(10.0)),
        ];
        view(txn, card, &place)
    });
    assert_eq!(stage.rect(badge), (360 - 40 + 10, 20, 40, 20));
}

/// A column with a title above a row of two texts.
fn article(stage: &mut Stage) -> [NodeId; 4] {
    stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        let title = text(txn, root, "one two three four", &[]);
        let line = view(txn, root, &[row()]);
        let left = text(txn, line, "left", &[]);
        let right = text(txn, line, "right", &[]);
        [title, line, left, right]
    })
}

#[test]
fn font_scale_change_invalidates_text_cache() {
    let mut stage = Stage::new(env(100, 400, 1.0));
    let [title, line, _, right] = article(&mut stage);
    assert_eq!(stage.rect(title), (0, 0, 100, 40));
    assert_eq!(stage.rect(right), (32, 0, 40, 20));
    stage.port.take();
    stage.env.font_scale = 1.5;
    stage.again().expect("a layout");
    assert_eq!(stage.rect(title), (0, 0, 100, 90), "two became three");
    assert_eq!(stage.rect(line).1, 90);
    assert_eq!(stage.rect(right).0, 48);
    let scaled = |request: &TextRequest| request.content.key.font_scale.get() == 1.5;
    assert!(stage.port.take().iter().all(scaled));

    // The old sizes are still known, so going back asks nothing.
    stage.env.font_scale = 1.0;
    stage.again().expect("a layout");
    assert_eq!(stage.port.take(), vec![]);
    assert_eq!(stage.rect(title), (0, 0, 100, 40));
}

#[test]
fn font_replacement_invalidates_ancestors() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let (card, words) = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::ALIGN, "start".into())]);
        let card = view(txn, root, &[(id::PADDING_START, n(8.0))]);
        let inner = view(txn, card, &[]);
        (card, text(txn, inner, "four", &[]))
    });
    assert_eq!(stage.rect(card).2, 40);
    stage.env.font_rev += 1;
    stage.env.theme_rev += 1;
    stage.again().expect("a layout");
    assert_eq!((stage.rect(words).2, stage.rect(card).2), (36, 44));
}

#[test]
fn palette_only_skips_measure_and_layout() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    article(&mut stage);
    stage.port.take();
    let before = stage.layout.stats();
    stage.env.theme_rev += 1;
    stage.env.contrast = perigee_types::env::Contrast::High;
    stage.env.reduced_motion = true;
    assert_eq!(stage.again(), Ok(vec![]));
    assert_eq!(stage.layout.stats(), before);
    assert_eq!(stage.port.take(), vec![]);
}

fn color(role: &str) -> Value {
    Value::record([
        ("kind", "color".into()),
        ("role", role.into()),
        ("part", "ink".into()),
    ])
}

#[test]
fn paint_keeps_measurements() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let span = |role| Value::record([("text", "words".into()), ("color", color(role))]);
    let spans = |role| Value::List(vec![span(role)]);
    let [plain, rich] = stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        let rich = text(txn, root, "", &[(text_spec::TEXT, spans("surface"))]);
        [text(txn, root, "words", &[]), rich]
    });
    stage.port.take();
    let before = stage.layout.stats();
    let (_, places) = (stage.edit(|txn| {
        txn.set(plain, text_spec::COLOR, &color("accent"))
            .expect("valid");
        txn.set(rich, text_spec::TEXT, &spans("critical"))
            .expect("valid");
    }))
    .expect("a layout");
    assert_eq!(places, vec![]);
    assert_eq!(stage.layout.stats(), before);
}

#[test]
fn sibling_scopes_distinguish_metrics() {
    let mut stage = Stage::new(env(1000, 400, 1.0));
    let nodes = stage.build(|txn| {
        let root = view(txn, SURFACE, &[row(), (id::ALIGN, "start".into())]);
        [
            text(txn, root, "same", &[]),
            text(txn, root, "same", &[(text_spec::ROLE, "title".into())]),
            text(txn, root, "same", &[(text_spec::SIZE, n(30.0))]),
            button(txn, root, "same", &[]),
            button(txn, root, "same", &[(button_spec::VARIANT, "plain".into())]),
        ]
    });
    let widths = nodes.map(|node| stage.rect(node).2);
    assert_eq!(widths, [32, 44, 60, 28 + 48, 58]);
    let mut contents: Vec<_> = (stage.port.take().into_iter())
        .map(|request| request.content.style.clone())
        .collect();
    contents.dedup();
    assert_eq!(contents.len(), 5, "none borrowed another's measurement");
}

#[test]
fn spacing_moves_only_what_follows() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let (column, texts) = stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        let column = view(txn, root, &[]);
        (
            column,
            ["a", "b", "c"].map(|words| text(txn, column, words, &[])),
        )
    });
    stage.port.take();
    let space = Value::record([("kind", "space".into()), ("id", "md".into())]);
    let (_, places) = (stage.edit(|txn| txn.set(column, id::ROW_GAP, &space))).expect("a layout");
    assert_eq!(moved(&places), [column, texts[1], texts[2]]);
    assert_eq!(texts.map(|node| stage.rect(node).1), [0, 32, 64]);
    assert_eq!(stage.port.take(), vec![], "no text changed its width");
}

#[test]
fn a_provider_with_wider_padding_reflows() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let [press, after] = stage.build(|txn| {
        let root = view(txn, SURFACE, &[row(), (id::ALIGN, "start".into())]);
        [
            button(txn, root, "Save", &[]),
            text(txn, root, "after", &[]),
        ]
    });
    assert_eq!((stage.rect(press).2, stage.rect(after).0), (76, 76));
    stage.port.take();
    let mut metrics = (*controls(2)).clone();
    let filled = metrics.controls.get_mut("button.filled").expect("listed");
    filled.inset.start = 40.0;
    stage.env.metrics = Arc::new(metrics);
    stage.again().expect("a layout");
    assert_eq!((stage.rect(press).2, stage.rect(after).0), (92, 92));
    let asked = stage.port.take();
    assert!(
        asked.iter().any(|it| words(it) == "Save"),
        "a new control may have another font"
    );
    assert!(asked.iter().all(|it| it.content.key.generation == 2));

    // Another variant is another control.
    stage.build(|txn| {
        txn.set(press, button_spec::VARIANT, &"plain".into())
            .expect("valid")
    });
    assert_eq!((stage.rect(press).2, stage.rect(after).0), (58, 58));
}

#[test]
fn a_size_metric_narrows_the_variant_and_falls_back() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let large = [(button_spec::SIZE, Value::from("large"))];
    let press = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::ALIGN, "start".into())]);
        button(txn, root, "Save", &large)
    });
    // No `button.filled.large`: the variant metric applies.
    assert_eq!(stage.rect(press).3, 40);

    let mut metrics = (*controls(2)).clone();
    let sized = ControlMetrics {
        inset: Edges {
            start: 48.0,
            top: 32.0,
            end: 48.0,
            bottom: 32.0,
        },
        min_width: 96.0,
        min_height: 96.0,
    };
    metrics
        .controls
        .insert("button.filled.large".to_owned(), sized);
    stage.env.metrics = Arc::new(metrics);
    stage.again().expect("a layout");
    assert_eq!(stage.rect(press).3, 96);
    let asked = stage.port.take();
    assert!(
        asked
            .iter()
            .any(|it| it.content.style.control.as_deref() == Some("button.filled.large")),
        "the label is measured as the narrower control"
    );

    // Back to the default size: the variant metric again.
    stage.build(|txn| {
        txn.set(press, button_spec::SIZE, &"small".into())
            .expect("valid")
    });
    assert_eq!(stage.rect(press).3, 40);
}

#[test]
fn a_set_icon_widens_the_button_frame_when_the_host_has_one() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let (plain, with_icon) = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::ALIGN, "start".into())]);
        let plain = button(txn, root, "Save", &[]);
        let with_icon = button(txn, root, "Save", &[(button_spec::ICON, "plus".into())]);
        (plain, with_icon)
    });
    // No `button.filled.icon`: the icon changes nothing.
    assert_eq!(stage.rect(plain).2, stage.rect(with_icon).2);

    let mut metrics = (*controls(2)).clone();
    let mut wide = metrics.controls["button.filled"];
    wide.inset.start += 28.0;
    metrics
        .controls
        .insert("button.filled.icon".to_owned(), wide);
    stage.env.metrics = Arc::new(metrics);
    stage.again().expect("a layout");
    assert_eq!(stage.rect(with_icon).2, stage.rect(plain).2 + 28);

    // A blank icon is no icon.
    stage.build(|txn| {
        txn.set(with_icon, button_spec::ICON, &"  ".into())
            .expect("valid")
    });
    assert_eq!(stage.rect(with_icon).2, stage.rect(plain).2);
}

#[test]
fn a_fixed_size_narrows_by_choice_and_falls_back() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let mut metrics = (*controls(2)).clone();
    let size = |min_width, min_height| ControlMetrics {
        inset: Edges::default(),
        min_width,
        min_height,
    };
    metrics
        .controls
        .insert("slider".to_owned(), size(128.0, 48.0));
    metrics
        .controls
        .insert("slider.xlarge".to_owned(), size(128.0, 108.0));
    stage.env.metrics = Arc::new(metrics);
    let (small, large, xlarge) = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::ALIGN, "start".into())]);
        let slider = |txn: &mut perigee_ui::Txn<'_>, size: &str| {
            node(
                txn,
                root,
                slider_spec::NAME,
                &[(slider_spec::SIZE, size.into())],
            )
        };
        (
            slider(txn, "small"),
            slider(txn, "large"),
            slider(txn, "xlarge"),
        )
    });
    assert_eq!(stage.rect(small).3, 48);
    assert_eq!(stage.rect(large).3, 48, "no `slider.large`: the base size");
    assert_eq!(stage.rect(xlarge).3, 108);
}

#[test]
fn only_dirty_subtrees_relaid() {
    let mut stage = Stage::new(env(400, 4000, 1.0));
    let texts = stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        let mut texts = vec![];
        for section in 0..10 {
            let section_view = view(txn, root, &[]);
            for line in 0..10 {
                texts.push(text(txn, section_view, &format!("{section} {line}"), &[]));
            }
        }
        texts
    });
    let before = stage.layout.stats();
    stage.port.take();
    let edit = |txn: &mut perigee_ui::Txn<'_>| txn.set(texts[42], text_spec::TEXT, &"new".into());
    let (_, places) = stage.edit(edit).expect("a layout");
    assert_eq!(places, vec![], "its box is as large as before");
    assert_eq!(asked(&stage.port.take(), "new").len(), 1);
    let after = stage.layout.stats();
    assert_eq!(after.passes - before.passes, 1);
    assert!(after.leaves - before.leaves <= 4, "{after:?} {before:?}");
}

#[test]
fn rtl_mirrors_once() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let [_, _, left, right] = article(&mut stage);
    let before = [left, right].map(|node| stage.rect(node));
    stage.env.rtl = true;
    assert_eq!(
        stage.again(),
        Ok(vec![]),
        "the renderer mirrors, so no rectangle changes"
    );
    assert_eq!([left, right].map(|node| stage.rect(node)), before);
    assert!(
        stage
            .port
            .take()
            .iter()
            .any(|request| request.content.key.rtl)
    );
}

#[test]
fn a_failed_measurement_publishes_nothing_and_heals() {
    let mut stage = Stage::new(env(200, 400, 1.0));
    let [title, ..] = article(&mut stage);
    let shown = stage.mirror.records();
    stage.port.take();
    for error in [MeasureError::Unavailable, MeasureError::Failed] {
        stage.port.answer_with(move |_, _| Err(error));
        let text = format!("changed {error:?} and longer than before");
        let fault = stage.edit(|txn| txn.set(title, text_spec::TEXT, &text.as_str().into()));
        assert_eq!(fault, Err(LayoutFault::Measure { node: title, error }));
        assert_eq!(stage.mirror.records(), shown);
        assert_eq!(stage.port.take().len(), 1, "one failure stops the pass");
    }
    stage.port.answer_normally();
    let places = stage.again().expect("a layout");
    assert!(moved(&places).contains(&title), "{places:?}");
    assert!(stage.rect(title).3 > 20);
}

#[test]
fn impossible_metrics_are_refused() {
    let answers: [fn(&mut TextMetrics); 4] = [
        |metrics| metrics.w_px = -1,
        |metrics| metrics.h_px = i32::MAX,
        |metrics| metrics.baselines = vec![f32::NAN],
        |metrics| metrics.baselines = vec![1.0, f32::INFINITY],
    ];
    for spoil in answers {
        let mut stage = Stage::new(env(200, 400, 1.0));
        stage.port.answer_with(move |_, mut metrics| {
            spoil(&mut metrics);
            Ok(metrics)
        });
        let fault = stage.edit(|txn| text(txn, SURFACE, "words", &[]));
        let error = MeasureError::Failed;
        assert!(matches!(fault, Err(LayoutFault::Measure { error: it, .. }) if it == error));
    }
}

#[test]
fn positions_out_of_range_are_refused() {
    let mut stage = Stage::new(env(200, 400, 3.0));
    let fault = stage.edit(|txn| {
        let root = view(txn, SURFACE, &[]);
        // Each valid 1,000,000 dp box is 3,000,000 px at density 3.0; 6 exceed MAX_PX.
        let tall = [(id::HEIGHT, n(1_000_000.0)), (id::SHRINK, n(0.0))];
        for _ in 0..6 {
            view(txn, root, &tall);
        }
    });
    assert_eq!(fault.map(|_| ()), Err(LayoutFault::OutOfRange));
}

#[test]
fn invalid_control_metrics_are_refused() {
    for bad_inset in [f32::NAN, f32::INFINITY, -1.0, 1e30] {
        let mut stage = Stage::new(env(400, 400, 2.0));
        let mut metrics = (*controls(2)).clone();
        metrics
            .controls
            .get_mut("button.filled")
            .expect("listed")
            .inset
            .start = bad_inset;
        stage.env.metrics = Arc::new(metrics);
        let fault = stage.edit(|txn| {
            let root = view(txn, SURFACE, &[]);
            button(txn, root, "Go", &[]);
        });
        assert_eq!(
            fault.map(|_| ()),
            Err(LayoutFault::OutOfRange),
            "{bad_inset}"
        );
    }
}

#[test]
fn recovery_keeps_only_a_frame_that_still_fits() {
    let mut stage = Stage::new(env(200, 400, 1.0));
    assert_eq!(
        stage.layout.recovery(true),
        Recovery::NativeFallback,
        "nothing was shown"
    );
    let [title, ..] = article(&mut stage);
    stage.port.answer_with(|_, _| Err(MeasureError::Failed));
    let fail = |stage: &mut Stage, words: &str| {
        let fault = stage.edit(|txn| txn.set(title, text_spec::TEXT, &words.into()));
        assert!(fault.is_err());
    };
    fail(&mut stage, "x");
    assert_eq!(stage.layout.recovery(true), Recovery::KeepFrame);
    assert_eq!(
        stage.layout.recovery(false),
        Recovery::NativeFallback,
        "revoked data"
    );
    stage.env.theme_rev += 1;
    fail(&mut stage, "y");
    assert_eq!(stage.layout.recovery(true), Recovery::KeepFrame);
    stage.env.viewport_px = (400, 200);
    fail(&mut stage, "z");
    assert_eq!(
        stage.layout.recovery(true),
        Recovery::NativeFallback,
        "rotated"
    );
}

fn island(stage: &mut Stage, kind: &str) -> common::Result<[NodeId; 2]> {
    let nodes = stage.edit(|txn| {
        let root = view(txn, SURFACE, &[(id::ALIGN, "start".into())]);
        [node(txn, root, kind, &[]), text(txn, root, "below", &[])]
    });
    nodes.map(|(nodes, _)| nodes)
}

#[test]
fn islands_start_at_their_estimate_and_ignore_stale_reports() {
    let mut stage = Stage::new(env(400, 400, 2.0));
    let [map, below] = island(&mut stage, "map").expect("an estimate");
    assert_eq!(stage.rect(map), (0, 0, 200, 100));
    let rev = stage
        .layout
        .island_measure_rev(map)
        .expect("island has measure_rev");
    assert_eq!(stage.record(map).measure_rev, Some(rev));
    assert_eq!(stage.record(below).measure_rev, None);
    let key = stage.layout.metrics_key().expect("a layout").clone();
    let report = |seq, height| IslandReport {
        node: map,
        measure_rev: rev,
        seq,
        key: key.clone(),
        size_px: (200, height),
    };
    assert_eq!(
        stage.layout.apply_island_report(&report(1, 100)),
        IslandOutcome::Unchanged,
        "matching estimate skips relayout"
    );
    assert_eq!(stage.again(), Ok(vec![]));
    assert_eq!(
        stage.layout.apply_island_report(&report(2, 150)),
        IslandOutcome::Changed
    );
    assert_eq!(moved(&stage.again().expect("a layout")), [map, below]);
    assert_eq!(stage.rect(below).1, 150);
    assert_eq!(
        stage.record(map).measure_rev,
        Some(rev),
        "reporting a size preserves measure_rev"
    );
    assert!(!stage.layout.report_island(&report(2, 10)), "a repeat");
    assert!(!stage.layout.report_island(&report(1, 10)), "reordered");
    assert!(!stage.layout.report_island(&report(3, -10)));
    assert!(!stage.layout.report_island(&report(3, MAX_ISLAND_PX + 1)));
    assert!(!stage.layout.report_island(&IslandReport {
        measure_rev: MeasureRev(rev.0 + 1),
        ..report(3, 180)
    }));
    let stranger = IslandReport {
        node: below,
        ..report(9, 10)
    };
    assert!(!stage.layout.report_island(&stranger));
    assert_eq!(stage.again(), Ok(vec![]));

    stage.env.font_rev += 1;
    stage.again().expect("a layout");
    assert_eq!(stage.rect(map).3, 100, "its size came from the old font");
    let next_rev = stage.layout.island_measure_rev(map).expect("new rev");
    assert!(next_rev > rev);
    assert!(
        !stage.layout.report_island(&report(4, 150)),
        "and so does this one"
    );
}

#[test]
fn an_island_without_an_estimate_has_to_report_first() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let fault = island(&mut stage, "strict map");
    let Err(LayoutFault::AwaitingIsland(map)) = fault else {
        panic!("{fault:?}");
    };
    // Core gives up after its timeout. Nothing was ever shown, so only the host can help.
    assert_eq!(stage.layout.recovery(true), Recovery::NativeFallback);
    let key = stage.layout.metrics_key().expect("an attempt").clone();
    let rev = stage
        .layout
        .island_measure_rev(map)
        .expect("island has measure_rev even while awaiting");
    let report = IslandReport {
        node: map,
        measure_rev: rev,
        seq: 1,
        key,
        size_px: (80, 60),
    };
    assert_eq!(
        stage.layout.apply_island_report(&report),
        IslandOutcome::Changed
    );
    assert_eq!(stage.again().expect("a layout").len(), 3);
    assert_eq!(stage.rect(map), (0, 0, 80, 60));
    assert_eq!(stage.record(map).measure_rev, Some(rev));

    // With a frame on screen, a late island leaves that one up.
    let root = stage.record(map).parent.expect("a root");
    let fault = stage.edit(|txn| node(txn, root, "strict map", &[]));
    assert!(matches!(fault, Err(LayoutFault::AwaitingIsland(_))));
    assert_eq!(stage.layout.recovery(true), Recovery::KeepFrame);
}

#[test]
fn island_measure_rev_preserves_paint_and_advances_on_geometry_or_metrics() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let (container, map) = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::ALIGN, "start".into())]);
        let container = view(
            txn,
            root,
            &[(id::WIDTH, n(300.0)), (id::ALIGN, "start".into())],
        );
        let map = node(txn, container, "map", &[(PropId(1), "initial".into())]);
        (container, map)
    });
    let rev1 = stage.layout.island_measure_rev(map).expect("rev1");
    let key1 = stage.layout.metrics_key().expect("key1").clone();
    assert_eq!(
        stage.layout.apply_island_report(&IslandReport {
            node: map,
            measure_rev: rev1,
            seq: 1,
            key: key1.clone(),
            size_px: (140, 90),
        }),
        IslandOutcome::Changed
    );
    stage.again().expect("apply reported size");
    assert_eq!(stage.rect(map), (0, 0, 140, 90));

    // Paint-only prop update and palette-only env update preserve measure_rev and reported size.
    let before = stage.layout.stats();
    let (_, places) = stage
        .edit(|txn| {
            txn.set(map, PropId(2), &color("accent"))
                .expect("paint prop");
        })
        .expect("paint only");
    assert!(places.is_empty());
    stage.env.theme_rev += 1;
    assert_eq!(stage.again(), Ok(vec![]));
    assert_eq!(stage.layout.stats(), before);
    assert_eq!(stage.layout.island_measure_rev(map), Some(rev1));
    assert_eq!(stage.rect(map), (0, 0, 140, 90));

    // Content prop change advances measure_rev and resets cached reported size to estimate.
    stage.build(|txn| {
        txn.set(map, PropId(1), &"updated".into())
            .expect("content prop");
    });
    let rev2 = stage.layout.island_measure_rev(map).expect("rev2");
    assert!(rev2 > rev1);
    assert_eq!(stage.record(map).measure_rev, Some(rev2));
    assert_eq!(stage.rect(map), (0, 0, 100, 50));

    // Ancestor layout constraint change advances measure_rev.
    stage.build(|txn| {
        txn.set(container, id::WIDTH, &n(200.0))
            .expect("ancestor constraint");
    });
    let rev3 = stage.layout.island_measure_rev(map).expect("rev3");
    assert!(rev3 > rev2);

    // Viewport resize advances measure_rev.
    stage.env.viewport_px = (600, 400);
    stage.again().expect("viewport change");
    let rev4 = stage.layout.island_measure_rev(map).expect("rev4");
    assert!(rev4 > rev3);

    // Provider selection change advances measure_rev and invalidates text caches even when sizes match.
    stage.layout.set_selection(0xdead_beef);
    stage.again().expect("selection change");
    let rev5 = stage.layout.island_measure_rev(map).expect("rev5");
    assert!(rev5 > rev4);
    assert_eq!(
        stage.layout.metrics_key().expect("key").selection,
        0xdead_beef
    );
}

#[test]
fn provider_selection_swap_misses_text_cache_with_identical_metrics() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        button(txn, root, "Save", &[]);
    });
    assert!(!stage.port.take().is_empty());
    // Re-running with the same selection hits the cache.
    stage.again().expect("cached");
    assert!(stage.port.take().is_empty());

    // Swapping selection with identical ControlMetrics forces re-measurement under the new selection.
    stage.layout.set_selection(0x1234_5678);
    stage.again().expect("remeasured");
    let requests = stage.port.take();
    assert!(!requests.is_empty());
    assert!(
        requests
            .iter()
            .all(|req| req.content.key.selection == 0x1234_5678)
    );
}

#[test]
fn removing_a_branch_frees_everything_in_it() {
    let mut stage = Stage::with_cache(
        env(400, 400, 1.0),
        CacheLimits {
            entries: 1,
            bytes: 1 << 20,
        },
    );
    let (branch, kept) = stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        let branch = view(txn, root, &[]);
        for index in 0..3 {
            let inner = view(txn, branch, &[]);
            let deeper = view(txn, inner, &[]);
            text(txn, deeper, &format!("gone {index}"), &[]);
            text(txn, inner, &format!("gone too {index}"), &[]);
        }
        (branch, text(txn, root, "kept", &[]))
    });
    let requests = stage.port.take();
    let contents = |about| {
        let found = requests
            .iter()
            .filter(move |request| words(request).starts_with(about));
        let mut found: Vec<_> = found.map(|it| Arc::downgrade(&it.content)).collect();
        found.sort_by_key(|content| content.as_ptr());
        found.dedup_by(|a, b| a.ptr_eq(b));
        found
    };
    let (gone, stays) = (contents("gone"), contents("kept"));
    drop(requests);
    assert_eq!((gone.len(), stays.len()), (6, 1));
    assert_eq!(stage.layout.len(), 15);

    let (_, places) = stage.edit(|txn| txn.remove(branch)).expect("a layout");
    assert_eq!(moved(&places), [kept]);
    assert_eq!(stage.layout.len(), 2);
    let alive = gone
        .iter()
        .filter(|content| content.strong_count() > 0)
        .count();
    assert_eq!(alive, 0, "each context dropped once its node went");
    assert!(stays[0].strong_count() > 0);

    stage.tree.dispose_owner(OwnerId(0)).expect("the mount");
    let changes = perigee_types::wire::Changes {
        ops: vec![Op::Remove {
            id: stage.mirror.records()[0].id,
        }],
        ..Default::default()
    };
    assert_eq!(
        stage.layout.apply(&changes, &stage.env, &stage.port),
        Ok(vec![])
    );
    assert!(stage.layout.is_empty());
    assert_eq!(stage.layout.len(), 0);
    drop(stage);
    assert_eq!(stays[0].strong_count(), 0);
}

#[test]
fn the_cache_stays_within_its_limits() {
    let limits = CacheLimits {
        entries: 50,
        bytes: 20_000,
    };
    let mut stage = Stage::with_cache(env(400, 400, 1.0), limits);
    let texts = stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        let words = (0..200).map(|index| text(txn, root, &format!("text {index}"), &[]));
        words.collect::<Vec<_>>()
    });
    let (entries, bytes) = stage.layout.cache_use();
    assert!(
        (1..=50).contains(&entries) && bytes <= 20_000,
        "{entries} {bytes}"
    );
    // What fell out of the cache isn't measured again for an unrelated change.
    stage.port.take();
    stage.build(|txn| {
        txn.set(texts[0], text_spec::TEXT, &"new".into())
            .expect("valid")
    });
    assert_eq!(stage.port.take().len(), 1);
}

#[test]
fn the_deepest_tree_fits_the_stack() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let leaf = stage.build(|txn| {
        let mut parent = SURFACE;
        for level in 0..99 {
            let style = if level % 2 == 0 { vec![row()] } else { vec![] };
            parent = view(txn, parent, &style);
        }
        text(txn, parent, "deep", &[])
    });
    assert_eq!(stage.rect(leaf).0, 0);
    let calls = stage.layout.stats().leaves;
    assert!(calls < 100, "{calls} measurements of one text");
}

/// A host whose heights jump by the pixel, and boxes whose widths follow their heights.
#[test]
fn nonconvergence_never_commits_bad_rects() {
    let mut stage = Stage::new(env(247, 3000, 2.625));
    stage.port.answer_with(|request, mut metrics| {
        if let TextWidth::Definite(width) = request.width {
            metrics.h_px = 10 + width * 29 % 40;
        }
        Ok(metrics)
    });
    let build = |txn: &mut perigee_ui::Txn<'_>| {
        let wrap = (id::WRAP, Value::Bool(true));
        let root_style = [
            (id::PADDING_BOTTOM, n(4.318_936_166_187_061)),
            (id::PADDING_START, n(7.989_334_898_336_716)),
            wrap.clone(),
        ];
        let root = view(txn, SURFACE, &root_style);
        let first = [
            row(),
            (id::ASPECT, n(1.960_302_833_831_611_7)),
            (id::HEIGHT, n(117.434_030_046_122_07)),
        ];
        view(txn, root, &first);
        let second = [
            (id::COLUMN_GAP, n(3.994_623_792_905_386)),
            (id::HEIGHT, n(174.086_604_677_090_12)),
            (id::ASPECT, n(2.759_170_587_380_123_3)),
            wrap,
        ];
        let box_ = view(txn, root, &second);
        [
            text(txn, box_, "qy df ezq jhil", &[]),
            text(txn, box_, "jb erw rg aqz", &[]),
        ]
    };
    let before = stage.layout.stats().passes;
    assert_eq!(
        stage.edit(build).map(|_| ()),
        Err(LayoutFault::NoConvergence)
    );
    assert!(stage.layout.stats().passes - before <= 3);
    assert_eq!(stage.mirror.records(), vec![]);
    assert_eq!(stage.layout.recovery(true), Recovery::NativeFallback);

    // A sane host settles the same tree.
    stage.port.answer_normally();
    stage.env.metrics = controls(2);
    assert_eq!(stage.again().expect("a layout").len(), 5);
}

#[test]
fn trim_memory_sheds_text_cache_on_moderate_and_critical_pressure() {
    use perigee_types::MemoryPressure;

    let mut stage = Stage::with_cache(
        env(400, 1200, 1.0),
        CacheLimits {
            entries: 32,
            bytes: 2 << 20,
        },
    );
    let _nodes = stage.build(|txn| {
        let root = view(txn, SURFACE, &[]);
        [
            "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta",
        ]
        .map(|label| text(txn, root, label, &[]))
    });
    let (before_entries, before_bytes) = stage.layout.cache_use();
    assert!(
        before_entries >= 8,
        "expected populated text cache, got {before_entries}"
    );
    assert!(before_bytes > 0);

    // Moderate pressure trims the cache down to at most half its prior entries.
    stage.layout.trim_memory(MemoryPressure::Moderate);
    let (mid_entries, mid_bytes) = stage.layout.cache_use();
    assert!(
        mid_entries <= before_entries / 2,
        "mid={mid_entries} before={before_entries}"
    );
    assert!(mid_bytes <= before_bytes);

    // Critical pressure clears the reconstructible text cache completely.
    stage.layout.trim_memory(MemoryPressure::Critical);
    assert_eq!(stage.layout.cache_use(), (0, 0));
}

#[test]
fn single_line_definite_text_skips_redundant_definite_port_call() {
    let mut stage = Stage::new(env(400, 400, 1.0));
    let label = stage.build(|txn| {
        let root = view(txn, SURFACE, &[(id::ALIGN, "start".into())]);
        text(txn, root, "Short label", &[])
    });
    let requests = stage.port.take();
    assert_eq!(
        asked(&requests, "Short label"),
        vec![TextWidth::MaxContent],
        "single-line non-stretched text should not make a second Definite port call"
    );
    assert_eq!(stage.rect(label), (0, 0, 11 * 8, 20));
}

#[test]
fn twenty_uncached_text_leaves_measure_in_one_batch() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use perigee_types::text::TextPort;

    struct CountingPort {
        inner: perigee_test::FakeMeasurer,
        single_calls: AtomicUsize,
        batch_calls: AtomicUsize,
        batch_items: AtomicUsize,
    }

    impl TextPort for CountingPort {
        fn measure(&self, request: &TextRequest) -> Result<TextMetrics, MeasureError> {
            self.single_calls.fetch_add(1, Ordering::Relaxed);
            self.inner.measure(request)
        }

        fn measure_batch(
            &self,
            requests: &[TextRequest],
        ) -> Result<Vec<TextMetrics>, MeasureError> {
            self.batch_calls.fetch_add(1, Ordering::Relaxed);
            self.batch_items
                .fetch_add(requests.len(), Ordering::Relaxed);
            requests.iter().map(|r| self.inner.measure(r)).collect()
        }
    }

    // Both stretched column texts and align-start single-line texts batch into a single call.
    for align_start in [false, true] {
        let mut stage = Stage::new(env(400, 4000, 1.0));
        let port = CountingPort {
            inner: perigee_test::FakeMeasurer::default(),
            single_calls: AtomicUsize::new(0),
            batch_calls: AtomicUsize::new(0),
            batch_items: AtomicUsize::new(0),
        };
        let mut txn = stage.tree.begin();
        let root_style = if align_start {
            vec![(id::ALIGN, "start".into())]
        } else {
            vec![]
        };
        let root = view(&mut txn, SURFACE, &root_style);
        for index in 0..20 {
            text(&mut txn, root, &format!("Item {index}"), &[]);
        }
        let changes = txn.commit();
        let places = stage
            .layout
            .apply(&changes, &stage.env, &port)
            .expect("layout succeeds");
        assert_eq!(places.len(), 21);
        assert_eq!(
            port.batch_calls.load(Ordering::Relaxed),
            1,
            "align_start={align_start}"
        );
        assert_eq!(
            port.batch_items.load(Ordering::Relaxed),
            20,
            "align_start={align_start}"
        );
        assert_eq!(
            port.single_calls.load(Ordering::Relaxed),
            0,
            "align_start={align_start}"
        );
        assert_eq!(stage.layout.stats().port_calls, 1);
    }
}
