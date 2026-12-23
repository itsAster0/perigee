//! Layout tests for native navigation chrome bars (`@perigee/screen` and `@perigee/tabs`).

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::{SURFACE, Stage, controls, env, n, node};
use perigee_builtins::components::{
    button, dialog, folding_header, screen, scroll, sheet, stack, tabs, text, view,
};
use perigee_layout::LayoutFault;
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::geometry::Edges;
use perigee_types::shared::id;
use perigee_types::{Env, Value};

fn nav_env(width: i32, height: i32, density: f32) -> Env {
    let base = controls(1);
    let mut map: BTreeMap<String, ControlMetrics> = base.controls.clone();
    map.insert(
        "screen.bar".to_owned(),
        ControlMetrics {
            inset: Edges {
                start: 0.0,
                top: 64.0,
                end: 0.0,
                bottom: 0.0,
            },
            min_width: 0.0,
            min_height: 64.0,
        },
    );
    map.insert(
        "screen.bar.large_title".to_owned(),
        ControlMetrics {
            inset: Edges {
                start: 0.0,
                top: 152.0,
                end: 0.0,
                bottom: 0.0,
            },
            min_width: 0.0,
            min_height: 152.0,
        },
    );
    map.insert(
        "tabs.bar".to_owned(),
        ControlMetrics {
            inset: Edges {
                start: 0.0,
                top: 0.0,
                end: 0.0,
                bottom: 80.0,
            },
            min_width: 0.0,
            min_height: 80.0,
        },
    );
    Env {
        viewport_px: (width, height),
        density,
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: map,
        }),
        ..Env::default()
    }
}

#[test]
fn screen_reserves_top_bar_and_large_title_insets_in_rust_layout() {
    let mut stage = Stage::new(nav_env(360, 640, 1.0));
    let (scr, body) = stage.build(|txn| {
        let s = node(txn, SURFACE, screen::NAME, &[]);
        let b = node(txn, s, view::NAME, &[(id::GROW, n(1.0))]);
        (s, b)
    });

    // Empty title reserves no top bar chrome.
    assert_eq!(stage.rect(scr), (0, 0, 360, 640));
    assert_eq!(stage.rect(body), (0, 0, 360, 640));

    // Setting a title reserves the 64dp standard top bar inset.
    stage.build(|txn| {
        txn.set(scr, screen::TITLE, &"Details".into()).unwrap();
    });
    assert_eq!(stage.rect(scr), (0, 0, 360, 640));
    assert_eq!(stage.rect(body), (0, 64, 360, 576));

    // Enabling large_title switches to the 152dp large top bar inset.
    stage.build(|txn| {
        txn.set(scr, screen::LARGE_TITLE, &Value::Bool(true))
            .unwrap();
    });
    assert_eq!(stage.rect(body), (0, 152, 360, 488));

    // User padding_top stacks cleanly on top of the native bar inset.
    stage.build(|txn| {
        txn.set(scr, id::PADDING_TOP, &n(12.0)).unwrap();
    });
    assert_eq!(stage.rect(body), (0, 164, 360, 476));

    // Clearing the title removes the bar inset while preserving user padding_top.
    stage.build(|txn| {
        txn.set(scr, screen::TITLE, &"   ".into()).unwrap();
    });
    assert_eq!(stage.rect(body), (0, 12, 360, 628));
}

#[test]
fn tabs_and_nested_screen_reserve_non_overlapping_chrome_at_scaled_density() {
    // 2.5x density: 360dp = 900px, 640dp = 1600px, top bar 64dp = 160px, tab bar 80dp = 200px.
    let mut stage = Stage::new(nav_env(900, 1600, 2.5));
    let (tab_node, scr_node, content) = stage.build(|txn| {
        let t = node(
            txn,
            SURFACE,
            tabs::NAME,
            &[(tabs::LABELS, "Cards|Settings".into())],
        );
        let s = node(
            txn,
            t,
            screen::NAME,
            &[(id::GROW, n(1.0)), (screen::TITLE, "Cards".into())],
        );
        let c = node(txn, s, view::NAME, &[(id::GROW, n(1.0))]);
        (t, s, c)
    });

    // Tabs occupies full viewport, reserves 200px at bottom for NavigationBar.
    assert_eq!(stage.rect(tab_node), (0, 0, 900, 1600));
    // Screen fits cleanly above the tab bar (1600 - 200 = 1400px).
    assert_eq!(stage.rect(scr_node), (0, 0, 900, 1400));
    // Screen's content starts below the 160px TopAppBar and ends above the tab bar (1400 - 160 = 1240px).
    assert_eq!(stage.rect(content), (0, 160, 900, 1240));

    // Clearing tab labels removes the bottom bar inset and expands Screen + content.
    stage.build(|txn| {
        txn.set(tab_node, tabs::LABELS, &"".into()).unwrap();
    });
    assert_eq!(stage.rect(scr_node), (0, 0, 900, 1600));
    assert_eq!(stage.rect(content), (0, 160, 900, 1440));
}

#[test]
fn docked_tabs_use_their_own_metric_and_fall_back_to_the_bar() {
    let mut stage = Stage::new(nav_env(400, 800, 1.0));
    let (tab_node, content) = stage.build(|txn| {
        let t = node(
            txn,
            SURFACE,
            tabs::NAME,
            &[
                (tabs::LABELS, "One|Two".into()),
                (tabs::BAR_STYLE, "docked".into()),
            ],
        );
        let c = node(txn, t, view::NAME, &[(id::GROW, n(1.0))]);
        (t, c)
    });
    // No `tabs.bar.docked`: the plain bar metric applies.
    assert_eq!(stage.rect(content), (0, 0, 400, 720));

    let mut metrics = (*stage.env.metrics).clone();
    metrics.controls.insert(
        "tabs.bar.docked".to_owned(),
        ControlMetrics {
            inset: Edges {
                start: 0.0,
                top: 0.0,
                end: 0.0,
                bottom: 64.0,
            },
            min_width: 0.0,
            min_height: 64.0,
        },
    );
    metrics.generation = 2;
    stage.env.metrics = Arc::new(metrics);
    stage.again().expect("a layout");
    assert_eq!(stage.rect(content), (0, 0, 400, 736));

    // Floating has no narrower metric here, so it keeps the plain bar.
    stage.build(|txn| {
        txn.set(tab_node, tabs::BAR_STYLE, &"floating".into())
            .unwrap();
    });
    assert_eq!(stage.rect(content), (0, 0, 400, 720));
}

#[test]
fn tabs_with_exit_always_let_the_content_run_under_the_bar() {
    let mut stage = Stage::new(nav_env(400, 800, 1.0));
    let (tab_node, content) = stage.build(|txn| {
        let t = node(
            txn,
            SURFACE,
            tabs::NAME,
            &[
                (tabs::LABELS, "One|Two".into()),
                (tabs::BAR_SCROLL, "exit_always".into()),
            ],
        );
        let c = node(txn, t, view::NAME, &[(id::GROW, n(1.0))]);
        (t, c)
    });
    assert_eq!(stage.rect(content), (0, 0, 400, 800));

    stage.build(|txn| {
        txn.set(tab_node, tabs::BAR_SCROLL, &"fixed".into())
            .unwrap();
    });
    assert_eq!(stage.rect(content), (0, 0, 400, 720));
}

#[test]
fn tabs_with_only_delimiters_and_spaces_reserves_no_bottom_bar() {
    let mut stage = Stage::new(nav_env(360, 640, 1.0));
    let (tab_node, body) = stage.build(|txn| {
        let t = node(txn, SURFACE, tabs::NAME, &[(tabs::LABELS, "|||".into())]);
        let b = node(txn, t, view::NAME, &[(id::GROW, n(1.0))]);
        (t, b)
    });

    assert_eq!(stage.rect(body), (0, 0, 360, 640));

    for empty_labels in [" , , ", " |  | ", "   "] {
        stage.build(|txn| {
            txn.set(tab_node, tabs::LABELS, &empty_labels.into())
                .unwrap();
        });
        assert_eq!(
            stage.rect(body),
            (0, 0, 360, 640),
            "labels `{empty_labels}` must not reserve bottom bar"
        );
    }

    for valid_labels in ["One, Two", "|Valid|"] {
        stage.build(|txn| {
            txn.set(tab_node, tabs::LABELS, &valid_labels.into())
                .unwrap();
        });
        assert_eq!(
            stage.rect(body),
            (0, 0, 360, 560),
            "labels `{valid_labels}` must reserve 80dp bottom bar"
        );
    }
}

#[test]
fn screen_reports_missing_metric_when_title_bar_active_without_metric() {
    let mut stage = Stage::new(env(360, 640, 1.0));
    let err = stage
        .edit(|txn| {
            node(
                txn,
                SURFACE,
                screen::NAME,
                &[(screen::TITLE, "Details".into())],
            );
        })
        .expect_err("missing screen.bar metric must fault");
    assert!(
        matches!(err, LayoutFault::MissingMetric { ref metric, .. } if metric == "screen.bar"),
        "expected MissingMetric(screen.bar), got {err:?}"
    );
}

#[test]
fn auto_sized_screen_and_tabs_include_bar_heights() {
    let mut stage = Stage::new(nav_env(360, 640, 1.0));
    let (scr, tab_box) = stage.build(|txn| {
        let root = node(txn, SURFACE, view::NAME, &[]);
        let s = node(txn, root, screen::NAME, &[(screen::TITLE, "Header".into())]);
        node(txn, s, view::NAME, &[(id::HEIGHT, n(100.0))]);

        let t = node(txn, root, tabs::NAME, &[(tabs::LABELS, "One|Two".into())]);
        node(txn, t, view::NAME, &[(id::HEIGHT, n(120.0))]);
        (s, t)
    });

    // 64dp top bar + 100dp child = 164dp.
    assert_eq!(stage.rect(scr), (0, 0, 360, 164));
    // 120dp child + 80dp bottom bar = 200dp, positioned directly below Screen.
    assert_eq!(stage.rect(tab_box), (0, 164, 360, 200));
}

#[test]
fn custom_framed_container_supports_choice_variants_and_unconditional_chrome() {
    use perigee_layout::{CacheLimits, Layout};
    use perigee_test::FakeMeasurer;
    use perigee_types::schema::{
        A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, ContainerFrame, Kind,
        Measure, PropSpec, Version,
    };
    use perigee_types::shared::Group;
    use perigee_types::{OwnerId, PropId, PxRect};
    use perigee_ui::{Tree, UiLimits};

    let mut panel = ComponentSpec {
        name: "@acme/panel".into(),
        version: Version::new(1, 0),
        fingerprint: 1,
        groups: vec![Group::Container, Group::Item],
        props: vec![
            PropSpec::new(
                1,
                "density",
                Kind::Choice(vec!["compact".into(), "tall".into()]),
            )
            .default(perigee_types::PropValue::Choice(0)),
        ],
        events: vec![],
        children: ChildRule::Many,
        measure: Measure::FramedContainer(ContainerFrame {
            metric: "panel.header".into(),
            when: None,
            by: Some(PropId(1)),
            edge_to_edge: None,
            visible: None,
            refine: None,
            over: None,
        }),
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    };
    let mut specs = perigee_builtins::components::components();
    specs.push(panel.clone());
    let table = Arc::new(ComponentTable::new(specs).expect("unique"));
    let panel_kind = table.find("@acme/panel").unwrap().0;
    let view_kind = table.find(view::NAME).unwrap().0;

    let mut tree = Tree::new(
        table.clone(),
        UiLimits {
            nodes: 100,
            depth: 16,
        },
    );
    let mut layout = Layout::new(
        table,
        CacheLimits {
            entries: 64,
            bytes: 1 << 16,
        },
    );
    let mut metrics_map = BTreeMap::new();
    metrics_map.insert(
        "panel.header.compact".to_owned(),
        ControlMetrics {
            inset: Edges {
                start: 0.0,
                top: 40.0,
                end: 0.0,
                bottom: 0.0,
            },
            min_width: 0.0,
            min_height: 40.0,
        },
    );
    metrics_map.insert(
        "panel.header.tall".to_owned(),
        ControlMetrics {
            inset: Edges {
                start: 0.0,
                top: 96.0,
                end: 0.0,
                bottom: 0.0,
            },
            min_width: 0.0,
            min_height: 96.0,
        },
    );
    let env = Env {
        viewport_px: (300, 500),
        density: 1.0,
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: metrics_map,
        }),
        ..Env::default()
    };
    let port = FakeMeasurer::default();

    let mut txn = tree.begin();
    let p = txn.create(OwnerId(0), panel_kind).unwrap();
    let child = txn.create(OwnerId(0), view_kind).unwrap();
    txn.set(child, id::GROW, &n(1.0)).unwrap();
    txn.insert(SURFACE, p, None).unwrap();
    txn.insert(p, child, None).unwrap();
    let changes = txn.commit();
    layout.apply(&changes, &env, &port).unwrap();
    let mut snap = tree.snapshot();
    layout.fill(&mut snap);
    let child_rect = snap.iter().find(|r| r.id == child).unwrap().rect;
    assert_eq!(
        child_rect,
        PxRect {
            x: 0,
            y: 40,
            w: 300,
            h: 460
        }
    );

    // Switch choice variant to "tall".
    let mut txn = tree.begin();
    txn.set(p, PropId(1), &"tall".into()).unwrap();
    let changes = txn.commit();
    layout.apply(&changes, &env, &port).unwrap();
    let mut snap = tree.snapshot();
    layout.fill(&mut snap);
    let child_rect = snap.iter().find(|r| r.id == child).unwrap().rect;
    assert_eq!(
        child_rect,
        PxRect {
            x: 0,
            y: 96,
            w: 300,
            h: 404
        }
    );

    // Silence unused mut warning on `panel` if needed.
    panel.fingerprint = 1;
}

#[test]
fn custom_delimited_framed_container_uses_schema_predicate_without_metric_special_case() {
    use perigee_layout::{CacheLimits, Layout};
    use perigee_test::FakeMeasurer;
    use perigee_types::schema::{
        A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, ContainerFrame, FrameWhen,
        Kind, Measure, PropSpec, Version,
    };
    use perigee_types::shared::Group;
    use perigee_types::{OwnerId, PropId, PxRect};
    use perigee_ui::{Tree, UiLimits};

    // Custom container with its own metric and delimiter priority (`;` then `/`).
    let ribbon = ComponentSpec {
        name: "@acme/ribbon".into(),
        version: Version::new(1, 0),
        fingerprint: 2,
        groups: vec![Group::Container, Group::Item],
        props: vec![
            PropSpec::new(1, "items", Kind::Str).default(perigee_types::PropValue::Str("".into())),
        ],
        events: vec![],
        children: ChildRule::Many,
        measure: Measure::FramedContainer(ContainerFrame {
            metric: "ribbon.strip".into(),
            when: Some(FrameWhen::Delimited {
                prop: PropId(1),
                delimiters: vec![";".into(), "/".into()],
            }),
            by: None,
            edge_to_edge: None,
            visible: None,
            refine: None,
            over: None,
        }),
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    };

    // Component using the literal metric name `tabs.bar` with `FrameWhen::Present` must NOT
    // inherit delimited parsing from the metric name.
    let plain_tabs_metric = ComponentSpec {
        name: "@acme/plain-bar".into(),
        version: Version::new(1, 0),
        fingerprint: 3,
        groups: vec![Group::Container, Group::Item],
        props: vec![
            PropSpec::new(1, "heading", Kind::Str)
                .default(perigee_types::PropValue::Str("".into())),
        ],
        events: vec![],
        children: ChildRule::Many,
        measure: Measure::FramedContainer(ContainerFrame {
            metric: "tabs.bar".into(),
            when: Some(FrameWhen::Present(PropId(1))),
            by: None,
            edge_to_edge: None,
            visible: None,
            refine: None,
            over: None,
        }),
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    };

    let mut specs = perigee_builtins::components::components();
    specs.push(ribbon);
    specs.push(plain_tabs_metric);
    let table = Arc::new(ComponentTable::new(specs).expect("unique"));
    let ribbon_kind = table.find("@acme/ribbon").unwrap().0;
    let plain_kind = table.find("@acme/plain-bar").unwrap().0;
    let view_kind = table.find(view::NAME).unwrap().0;

    let mut tree = Tree::new(
        table.clone(),
        UiLimits {
            nodes: 100,
            depth: 16,
        },
    );
    let mut layout = Layout::new(
        table,
        CacheLimits {
            entries: 64,
            bytes: 1 << 16,
        },
    );

    let mut metrics_map = BTreeMap::new();
    metrics_map.insert(
        "ribbon.strip".to_owned(),
        ControlMetrics {
            inset: Edges {
                start: 0.0,
                top: 44.0,
                end: 0.0,
                bottom: 0.0,
            },
            min_width: 0.0,
            min_height: 44.0,
        },
    );
    metrics_map.insert(
        "tabs.bar".to_owned(),
        ControlMetrics {
            inset: Edges {
                start: 0.0,
                top: 0.0,
                end: 0.0,
                bottom: 80.0,
            },
            min_width: 0.0,
            min_height: 80.0,
        },
    );
    let env = Env {
        viewport_px: (320, 480),
        density: 1.0,
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: metrics_map,
        }),
        ..Env::default()
    };
    let port = FakeMeasurer::default();

    let mut txn = tree.begin();
    let r = txn.create(OwnerId(0), ribbon_kind).unwrap();
    let body = txn.create(OwnerId(0), view_kind).unwrap();
    txn.set(body, id::GROW, &n(1.0)).unwrap();
    txn.insert(SURFACE, r, None).unwrap();
    txn.insert(r, body, None).unwrap();
    let changes = txn.commit();
    layout.apply(&changes, &env, &port).unwrap();

    let rect_of = |tree: &Tree, layout: &Layout, node_id| {
        let mut snap = tree.snapshot();
        layout.fill(&mut snap);
        snap.iter().find(|rec| rec.id == node_id).unwrap().rect
    };

    // Empty default and delimiter-only strings reserve no ribbon inset.
    assert_eq!(
        rect_of(&tree, &layout, body),
        PxRect {
            x: 0,
            y: 0,
            w: 320,
            h: 480
        }
    );
    for inactive in [";;;", " / / ", "   ", ";  ;"] {
        let mut txn = tree.begin();
        txn.set(r, PropId(1), &inactive.into()).unwrap();
        let changes = txn.commit();
        layout.apply(&changes, &env, &port).unwrap();
        assert_eq!(
            rect_of(&tree, &layout, body),
            PxRect {
                x: 0,
                y: 0,
                w: 320,
                h: 480
            },
            "ribbon items `{inactive}` must not reserve chrome"
        );
    }

    // Valid delimited items reserve the 44dp top inset; `;` takes precedence over `/`.
    for active in ["Home ; Feed", "One / Two", ";Solo;", "/;/"] {
        let mut txn = tree.begin();
        txn.set(r, PropId(1), &active.into()).unwrap();
        let changes = txn.commit();
        layout.apply(&changes, &env, &port).unwrap();
        assert_eq!(
            rect_of(&tree, &layout, body),
            PxRect {
                x: 0,
                y: 44,
                w: 320,
                h: 436
            },
            "ribbon items `{active}` must reserve 44dp top chrome"
        );
    }

    // Replace root with `@acme/plain-bar` (metric `tabs.bar`, `FrameWhen::Present`).
    let mut txn = tree.begin();
    txn.remove(r).unwrap();
    let p = txn.create(OwnerId(0), plain_kind).unwrap();
    let p_body = txn.create(OwnerId(0), view_kind).unwrap();
    txn.set(p, PropId(1), &"|||".into()).unwrap();
    txn.set(p_body, id::GROW, &n(1.0)).unwrap();
    txn.insert(SURFACE, p, None).unwrap();
    txn.insert(p, p_body, None).unwrap();
    let changes = txn.commit();
    layout.apply(&changes, &env, &port).unwrap();
    assert_eq!(
        rect_of(&tree, &layout, p_body),
        PxRect {
            x: 0,
            y: 0,
            w: 320,
            h: 400
        },
        "`FrameWhen::Present` must treat `|||` as non-blank even when metric is `tabs.bar`"
    );
}

#[test]
fn sheet_overlay_does_not_reserve_parent_flex_space() {
    use perigee_builtins::components::{scroll, sheet};

    let mut stage = Stage::new(nav_env(320, 480, 1.0));
    let (scr, sh, tall_content) = stage.build(|txn| {
        let root = node(txn, SURFACE, view::NAME, &[]);
        let scr = node(
            txn,
            root,
            scroll::NAME,
            &[(id::GROW, n(1.0)), (id::BASIS, n(0.0))],
        );
        let sh = node(txn, root, sheet::NAME, &[]);
        let content = node(txn, sh, view::NAME, &[(id::HEIGHT, n(220.0))]);
        (scr, sh, content)
    });

    // Sibling Scroll must get the full 480px height — closed Sheet reserves ZERO flex space.
    assert_eq!(stage.rect(scr), (0, 0, 320, 480));
    // Sheet itself covers the parent overlay bounds (0, 0, 320, 480).
    assert_eq!(stage.rect(sh), (0, 0, 320, 480));
    // Sheet's child is laid out at full parent width with its 220px height.
    assert_eq!(stage.rect(tall_content), (0, 0, 320, 220));
}

#[test]
fn stack_overlays_all_screens_to_fill_bounds_without_explicit_absolute_position() {
    let mut stage = Stage::new(nav_env(360, 640, 1.0));
    let (stk, screen_a, screen_b, screen_c) = stage.build(|txn| {
        let stk = node(txn, SURFACE, stack::NAME, &[(id::GROW, n(1.0))]);
        // Base screen styled 100% x 100% without position = "absolute".
        let a = node(
            txn,
            stk,
            screen::NAME,
            &[
                (screen::ROUTE_ID, "a".into()),
                (id::WIDTH, "100%".into()),
                (id::HEIGHT, "100%".into()),
            ],
        );
        // Pushed screen styled grow = 1 without position = "absolute".
        let b = node(
            txn,
            stk,
            screen::NAME,
            &[(screen::ROUTE_ID, "b".into()), (id::GROW, n(1.0))],
        );
        // Pushed screen with no layout style at all.
        let c = node(txn, stk, screen::NAME, &[(screen::ROUTE_ID, "c".into())]);
        (stk, a, b, c)
    });

    assert_eq!(stage.rect(stk), (0, 0, 360, 640));
    assert_eq!(stage.rect(screen_a), (0, 0, 360, 640));
    assert_eq!(stage.rect(screen_b), (0, 0, 360, 640));
    assert_eq!(stage.rect(screen_c), (0, 0, 360, 640));
}

#[test]
fn nested_sheet_inside_small_container_lays_out_at_full_window_size() {
    let mut stage = Stage::new(nav_env(360, 640, 1.0));
    let (outer_sheet, small_box, inner_sheet, inner_text, trailing_sibling) = stage.build(|txn| {
        let root = node(txn, SURFACE, view::NAME, &[(id::GROW, n(1.0))]);
        let outer = node(txn, root, sheet::NAME, &[(sheet::OPEN, Value::Bool(true))]);
        let box100 = node(txn, outer, view::NAME, &[(id::HEIGHT, n(100.0))]);
        let inner = node(
            txn,
            box100,
            sheet::NAME,
            &[(sheet::OPEN, Value::Bool(true))],
        );
        let txt = node(txn, inner, text::NAME, &[(text::TEXT, "second".into())]);
        // A normal sibling inserted AFTER the portaled modal inside `box100` must still
        // index cleanly in Taffy without panicking or being pushed off-screen.
        let sib = node(txn, box100, view::NAME, &[(id::HEIGHT, n(24.0))]);
        (outer, box100, inner, txt, sib)
    });

    // Both outer and nested sheets fill the entire 360x640 window; the 100dp wrapper keeps its 100px height.
    assert_eq!(stage.rect(outer_sheet), (0, 0, 360, 640));
    assert_eq!(stage.rect(small_box), (0, 0, 360, 100));
    assert_eq!(stage.rect(inner_sheet), (0, 0, 360, 640));
    assert_eq!(stage.rect(trailing_sibling), (0, 0, 360, 24));
    assert!(stage.rect(inner_text).2 > 0 && stage.rect(inner_text).3 > 0);

    // Removing the outer sheet cleanly detaches both outer and nested portaled Taffy nodes.
    stage.build(|txn| {
        txn.remove(outer_sheet).unwrap();
    });
}

#[test]
fn dialog_resolves_child_widths_against_card_content_width_and_caps_at_512dp() {
    let mut stage = Stage::new(nav_env(400, 800, 1.0));
    let (dlg, row, left_btn, right_btn, body_text) = stage.build(|txn| {
        let root = node(txn, SURFACE, view::NAME, &[(id::GROW, n(1.0))]);
        let dlg = node(
            txn,
            root,
            dialog::NAME,
            &[(dialog::OPEN, Value::Bool(true))],
        );
        let row = node(
            txn,
            dlg,
            view::NAME,
            &[(id::WIDTH, "100%".into()), (id::DIRECTION, "row".into())],
        );
        let left = node(
            txn,
            row,
            button::NAME,
            &[
                (button::LABEL, "Left".into()),
                (id::GROW, n(1.0)),
                (id::BASIS, n(0.0)),
            ],
        );
        let right = node(
            txn,
            row,
            button::NAME,
            &[
                (button::LABEL, "Right".into()),
                (id::GROW, n(1.0)),
                (id::BASIS, n(0.0)),
            ],
        );
        let body = node(
            txn,
            dlg,
            text::NAME,
            &[(
                text::TEXT,
                "A long dialog message that must wrap cleanly inside cardW - 48dp without overflowing the card edge".into(),
            )],
        );
        (dlg, row, left, right, body)
    });

    // At 400dp viewport: cardW = min(clamp(400-48, 240, 560), 400-32) = 352dp, contentW = 304dp.
    assert_eq!(stage.rect(dlg), (0, 0, 400, 800));
    assert_eq!(stage.rect(row).0, 0);
    assert_eq!(stage.rect(row).2, 304);
    assert_eq!(stage.rect(left_btn).0, 0);
    assert_eq!(stage.rect(left_btn).2, 152);
    assert_eq!(stage.rect(right_btn).0, 152);
    assert_eq!(stage.rect(right_btn).2, 152);
    assert!(stage.rect(body_text).2 <= 304);

    // Resize to a wide tablet viewport (900dp): cardW caps at 560dp so contentW caps at 512dp.
    stage.env = nav_env(900, 800, 1.0);
    stage.again().unwrap();
    assert_eq!(stage.rect(dlg), (0, 0, 900, 800));
    assert_eq!(stage.rect(row).2, 512);
    assert_eq!(stage.rect(left_btn).2, 256);
    assert_eq!(stage.rect(right_btn).0, 256);
    assert_eq!(stage.rect(right_btn).2, 256);
    assert!(stage.rect(body_text).2 <= 512);
}

/// As `ui.FoldingHeader` builds it: the content is as high as the whole component, whatever the
/// header needs, so folding never resizes it.
#[test]
fn content_below_a_folding_header_is_as_high_as_the_component() {
    let mut stage = Stage::new(nav_env(400, 800, 1.0));
    let fills = [
        (id::GROW, n(1.0)),
        (id::BASIS, n(0.0)),
        (id::MIN_HEIGHT, n(0.0)),
    ];
    let (folding, header, body, bottom) = stage.build(|txn| {
        let column = node(txn, SURFACE, view::NAME, &[(id::GROW, n(1.0))]);
        let folding = node(txn, column, folding_header::NAME, &fills);
        let header = node(txn, folding, view::NAME, &[(id::SHRINK, n(0.0))]);
        node(txn, header, view::NAME, &[(id::HEIGHT, n(120.0))]);
        let full = [(id::HEIGHT, "100%".into()), (id::SHRINK, n(0.0))];
        let body = node(txn, folding, view::NAME, &full);
        let list = node(txn, body, scroll::NAME, &fills);
        node(txn, list, view::NAME, &[(id::HEIGHT, n(3000.0))]);
        let bottom = node(txn, column, view::NAME, &[(id::HEIGHT, n(100.0))]);
        (folding, header, body, bottom)
    });
    assert_eq!(stage.rect(folding), (0, 0, 400, 700));
    assert_eq!(stage.rect(header), (0, 0, 400, 120));
    assert_eq!(stage.rect(body), (0, 120, 400, 700));
    assert_eq!(stage.rect(bottom), (0, 700, 400, 100));
}

#[test]
fn edge_to_edge_tracks_resets_and_ancestor_removal() {
    let mut env = nav_env(360, 640, 1.0);
    env.insets_px.top = 24;
    let mut stage = Stage::new(env);
    let (root, wrapper, scr) = stage.build(|txn| {
        let root = node(txn, SURFACE, view::NAME, &[]);
        let wrapper = node(txn, root, view::NAME, &[]);
        let scr = node(
            txn,
            wrapper,
            screen::NAME,
            &[(screen::EDGE_TO_EDGE, Value::Bool(true))],
        );
        (root, wrapper, scr)
    });
    assert_eq!(stage.rect(root).1, 0);
    stage.build(|txn| txn.reset(scr, screen::EDGE_TO_EDGE).unwrap());
    assert_eq!(stage.rect(root).1, 24);
    stage.build(|txn| {
        txn.set(scr, screen::EDGE_TO_EDGE, &Value::Bool(true))
            .unwrap()
    });
    assert_eq!(stage.rect(root).1, 0);
    stage.build(|txn| txn.remove(wrapper).unwrap());
    assert_eq!(stage.rect(root).1, 24);
}
