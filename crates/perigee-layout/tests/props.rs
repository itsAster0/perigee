//! What holds for any tree, density and text.

#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeMap;

use common::{SURFACE, Stage, button, env, n, row, text, view};
use perigee_builtins::components::{button as button_spec, text as text_spec};
use perigee_layout::LayoutFault;
use perigee_test::FakeMeasurer;
use perigee_types::shared::id;
use perigee_types::text::{MeasureError, TextMetrics, TextPort, TextRequest, TextWidth};
use perigee_types::wire::NodeRecord;
use perigee_types::{NodeId, PropId, PropValue, Value};
use perigee_ui::Txn;
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Part {
    Text(String),
    Button(String),
    View(Vec<(PropId, Value)>, Vec<Part>),
    Badge,
}

fn words() -> impl Strategy<Value = String> {
    prop::collection::vec("[a-z]{1,4}", 0..8).prop_map(|words| words.join(" "))
}

fn one_of(prop: PropId, names: &'static [&'static str]) -> impl Strategy<Value = (PropId, Value)> {
    prop::sample::select(names).prop_map(move |name| (prop, name.into()))
}

fn style() -> impl Strategy<Value = Vec<(PropId, Value)>> {
    let small = |prop: PropId| (0.0..9.0).prop_map(move |size| (prop, n(size)));
    let choices = prop_oneof![
        one_of(id::DIRECTION, &["row", "column"]),
        one_of(
            id::ALIGN,
            &["stretch", "start", "center", "end", "baseline"]
        ),
        one_of(
            id::JUSTIFY,
            &["start", "center", "end", "between", "around", "evenly"]
        ),
        (0.0..3.0).prop_map(|grow| (id::GROW, n(grow))),
        small(id::PADDING_START),
        small(id::PADDING_TOP),
        small(id::PADDING_END),
        small(id::PADDING_BOTTOM),
        small(id::ROW_GAP),
        small(id::COLUMN_GAP),
        small(id::BORDER_WIDTH),
    ];
    prop::collection::vec(choices, 0..6)
}

/// Widths that depend on heights, which is what it takes to never settle.
fn tangled() -> impl Strategy<Value = Vec<(PropId, Value)>> {
    let more = prop_oneof![
        Just((id::WRAP, Value::Bool(true))),
        (0.3..3.0).prop_map(|ratio| (id::ASPECT, n(ratio))),
        (10.0..200.0).prop_map(|height| (id::HEIGHT, n(height))),
        (10.0..200.0).prop_map(|height| (id::MAX_HEIGHT, n(height))),
    ];
    (style(), prop::collection::vec(more, 1..4)).prop_map(|(a, b)| [a, b].concat())
}

fn part() -> impl Strategy<Value = Part> {
    let leaf = prop_oneof![
        6 => words().prop_map(Part::Text),
        2 => "[A-Z][a-z]{1,5}".prop_map(Part::Button),
        1 => Just(Part::Badge),
    ];
    grow(leaf, style().boxed())
}

fn tangled_part() -> impl Strategy<Value = Part> {
    grow(words().prop_map(Part::Text), tangled().boxed())
}

fn grow(
    leaf: impl Strategy<Value = Part> + 'static,
    style: BoxedStrategy<Vec<(PropId, Value)>>,
) -> impl Strategy<Value = Part> {
    leaf.prop_recursive(4, 24, 4, move |inner| {
        (style.clone(), prop::collection::vec(inner, 0..4))
            .prop_map(|(style, parts)| Part::View(style, parts))
    })
}

fn plant(txn: &mut Txn<'_>, parent: NodeId, part: &Part) {
    match part {
        Part::Text(words) => {
            text(txn, parent, words, &[]);
        }
        Part::Button(label) => {
            button(txn, parent, label, &[]);
        }
        Part::View(style, parts) => {
            let node = view(txn, parent, style);
            parts.iter().for_each(|part| plant(txn, node, part));
        }
        Part::Badge => {
            let style = [
                (id::POSITION, "absolute".into()),
                (id::INSET_TOP, n(-4.0)),
                (id::INSET_END, n(-4.0)),
                (id::WIDTH, n(8.0)),
                (id::HEIGHT, n(8.0)),
            ];
            view(txn, parent, &style);
        }
    }
}

fn is_absolute(record: &NodeRecord) -> bool {
    record.props.get(&id::POSITION) == Some(&PropValue::Choice(1))
}

/// Texts are as high as the host says for the width they got, or higher if stretched.
fn check_texts(stage: &Stage, port: &dyn TextPort) -> Result<(), TestCaseError> {
    let mut contents = BTreeMap::new();
    for request in stage.port.take() {
        let words: String = request
            .content
            .spans
            .iter()
            .map(|it| it.text.as_str())
            .collect();
        contents.insert(
            (words, request.content.style.control.is_some()),
            request.content,
        );
    }
    for record in stage.mirror.records() {
        let (words, frame, high) = match (
            record.props.get(&text_spec::TEXT),
            record.kind == common::kind("@perigee/text"),
            record.kind == common::kind("@perigee/button"),
        ) {
            (Some(PropValue::Str(words)), true, _) => (words, 0, 0),
            (Some(PropValue::Str(words)), _, true) => {
                let density = stage.env.density;
                let px = |dp: f32| (dp * density).round() as i32;
                (words, 2 * px(24.0), 2 * px(8.0))
            }
            _ => continue,
        };
        let content = contents[&(words.clone(), frame > 0)].clone();
        let width = TextWidth::Definite((record.rect.w - frame).max(0));
        let metrics = port
            .measure(&TextRequest { content, width })
            .expect("a size");
        prop_assert!(
            record.rect.h >= metrics.h_px + high,
            "`{}` needs {} but got {:?}",
            words,
            metrics.h_px,
            record.rect
        );
    }
    Ok(())
}

/// Heights that have nothing to do with the widths next to them.
fn jumpy(
    factor: i32,
) -> impl Fn(&TextRequest, TextMetrics) -> Result<TextMetrics, MeasureError> + Send {
    move |request, mut metrics| {
        if let TextWidth::Definite(width) = request.width {
            metrics.h_px = 10 + width * factor % 40;
        }
        Ok(metrics)
    }
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    /// Everything fits because the surface is larger than any content that can be generated.
    #[test]
    fn children_inside_parent_unless_absolute(
        tree in (style(), prop::collection::vec(part(), 0..5)),
        density in prop_oneof![Just(1.0_f32), Just(2.625), Just(3.5), 0.75..4.0_f32],
    ) {
        let mut stage = Stage::new(env(40_000, 40_000, density));
        stage.build(|txn| plant(txn, SURFACE, &Part::View(tree.0, tree.1)));
        let records = stage.mirror.records();
        let by_id: BTreeMap<_, _> = records.iter().map(|it| (it.id, it)).collect();
        for record in &records {
            let rect = record.rect;
            prop_assert!(rect.w >= 0 && rect.h >= 0);
            if let Some(parent) = record.parent.map(|id| by_id[&id].rect)
                && !is_absolute(record)
            {
                prop_assert!(rect.x >= 0 && rect.x + rect.w <= parent.w, "{rect:?} in {parent:?}");
                prop_assert!(rect.y >= 0 && rect.y + rect.h <= parent.h, "{rect:?} in {parent:?}");
            }
        }
        check_texts(&stage, &FakeMeasurer::default())?;
    }

    /// On a contiguous row that is filled completely.
    #[test]
    fn snapped_widths_sum_to_parent(
        weights in prop::collection::vec(0.01..5.0_f64, 1..40),
        width in 1..4000_i32,
        density in 0.5..4.0_f32,
        start in 0.0..20.0_f64,
    ) {
        let mut stage = Stage::new(env(width, 100, density));
        let (parent, children) = stage.build(|txn| {
            let root = view(txn, SURFACE, &[(id::PADDING_START, n(start))]);
            let parent = view(txn, root, &[row(), (id::GROW, n(1.0))]);
            let children = weights.iter().map(|weight| {
                // Weights below one in total would leave a part of the row empty.
                view(txn, parent, &[(id::GROW, n(weight + 1.0)), (id::BASIS, n(0.0))])
            });
            (parent, children.collect::<Vec<_>>())
        });
        let mut edge = 0;
        for child in children {
            let (x, _, w, _) = stage.rect(child);
            prop_assert_eq!(x, edge);
            edge += w;
        }
        prop_assert_eq!(edge, stage.rect(parent).2);
    }

    /// Even where words are wider than the surface.
    #[test]
    fn text_gets_room_for_all_its_lines(
        tree in (style(), prop::collection::vec(part(), 1..5)),
        width in 60..900_i32,
        density in prop_oneof![Just(2.625_f32), 1.0..4.0_f32],
    ) {
        let mut stage = Stage::new(env(width, 30_000, density));
        stage.build(|txn| plant(txn, SURFACE, &Part::View(tree.0, tree.1)));
        check_texts(&stage, &FakeMeasurer::default())?;
    }

    #[test]
    fn unsettled_rectangles_never_escape(
        tree in (tangled(), prop::collection::vec(tangled_part(), 1..5)),
        width in 100..900_i32,
        factor in 1..50_i32,
    ) {
        let mut stage = Stage::new(env(width, 3000, 2.625));
        stage.port.answer_with(jumpy(factor));
        let plan = Part::View(tree.0, tree.1);
        if let Err(fault) = stage.edit(|txn| plant(txn, SURFACE, &plan)) {
            prop_assert_eq!(fault, LayoutFault::NoConvergence);
            prop_assert!(stage.mirror.records().is_empty());
            let mut records = stage.tree.snapshot();
            let empty = records.clone();
            stage.layout.fill(&mut records);
            prop_assert_eq!(records, empty);
        }
    }

    /// Small steps end where one large step does.
    #[test]
    fn incremental_layout_equals_a_fresh_one(
        parts in prop::collection::vec(part(), 1..4),
        edits in prop::collection::vec((any::<prop::sample::Index>(), words(), 0.0..30.0_f64), 1..8),
        rotate in any::<bool>(),
    ) {
        let mut stage = Stage::new(env(700, 900, 2.625));
        stage.build(|txn| plant(txn, SURFACE, &Part::View(vec![], parts)));
        for (at, words, size) in edits {
            let records = stage.mirror.records();
            let record = at.get(&records);
            let (node, kind) = (record.id, record.kind);
            stage.build(|txn| {
                let result = if kind == common::kind("@perigee/text") {
                    txn.set(node, text_spec::TEXT, &words.as_str().into())
                } else if kind == common::kind("@perigee/button") {
                    txn.set(node, button_spec::VARIANT, &"plain".into())
                } else {
                    txn.set(node, id::PADDING_TOP, &n(size))
                };
                result.expect("a valid prop");
            });
        }
        if rotate {
            stage.env.viewport_px = (900, 700);
            stage.env.font_scale = 1.3;
            stage.again().expect("a layout");
        }
        let mut fresh = Stage::new(stage.env.clone());
        let everything = stage.tree.snapshot();
        fresh.layout.apply(&common::from_records(&everything), &fresh.env, &fresh.port)
            .expect("a layout");
        let mut expected = everything;
        fresh.layout.fill(&mut expected);
        prop_assert_eq!(stage.mirror.records(), expected);
    }
}
