//! Messages as text that a person can review.

use perigee_builtins::components;
use perigee_types::schema::{ComponentSpec, Kind, PropSet};
use perigee_types::shared::Group;
use perigee_types::value::*;
use perigee_types::wire::*;
use perigee_types::*;

pub struct Names(Vec<ComponentSpec>);

impl Names {
    pub fn new() -> Self {
        let mut specs = components::components();
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        Self(specs)
    }

    fn component(&self, kind: ComponentId) -> &ComponentSpec {
        &self.0[usize::from(kind.0) - 1]
    }

    fn prop(&self, kind: ComponentId, id: PropId) -> (String, &Kind) {
        if let Some(own) = self.component(kind).props.iter().find(|it| it.id == id) {
            return (own.name.to_string(), &own.kind);
        }
        let shared = perigee_types::shared::field(id).expect("a known prop");
        let group = if shared.group == Group::A11y {
            "a11y."
        } else {
            ""
        };
        (format!("{group}{}", shared.prop.name), &shared.prop.kind)
    }

    fn props(&self, node: ComponentId, props: &PropSet) -> String {
        let one = |(id, value): (&PropId, &PropValue)| {
            let (name, kind) = self.prop(node, *id);
            format!(" {name}={}", show(value, kind))
        };
        props.iter().map(one).collect()
    }

    pub fn node(&self, node: &NodeRecord, depth: usize) -> String {
        let name = self
            .component(node.kind)
            .name
            .trim_start_matches("@perigee/")
            .to_owned();
        let pad = "  ".repeat(depth);
        let props = self.props(node.kind, &node.props);
        let place = place(&node.rect, node.content);
        let bound = match node.binding_gen.0 {
            0 => String::new(),
            generation => format!(" bound#{generation}"),
        };
        format!("{pad}{name} {}{place}{bound}{props}", node.id.0)
    }

    /// `kind` finds what an ID stands for.
    pub fn op(&self, op: &Op, kind: &dyn Fn(NodeId) -> ComponentId) -> String {
        match op {
            Op::Create { id, kind } => format!("create {} {}", id.0, self.component(*kind).name),
            Op::Set { id, props } => format!("set {}{}", id.0, self.props(kind(*id), props)),
            Op::SetText { id, prop, text } => {
                let mut map = perigee_types::schema::PropSet::new();
                map.insert(*prop, PropValue::Str(text.clone()));
                format!("set {}{}", id.0, self.props(kind(*id), &map))
            }
            Op::Reset { id, prop } => format!("reset {} {}", id.0, self.prop(kind(*id), *prop).0),
            Op::Insert { parent, id, index } => {
                format!("insert {} into {} at {index}", id.0, parent.0)
            }
            Op::Move { parent, id, index } => format!("move {} to {} at {index}", id.0, parent.0),
            Op::Remove { id } => format!("remove {}", id.0),
            Op::Bind {
                id, binding_gen, ..
            } => format!("bind {}#{}", id.0, binding_gen.0),
            Op::Place {
                id, rect, content, ..
            } => format!("place {}{}", id.0, place(rect, *content)),
            Op::ShiftChildren {
                parent,
                start,
                count,
                dx,
                dy,
            } => format!(
                "shift {}[{}..{}] by ({dx},{dy})",
                parent.0,
                start,
                start + count
            ),
        }
    }
}

fn show(value: &PropValue, kind: &Kind) -> String {
    match (value, kind) {
        (PropValue::Bool(it), _) => it.to_string(),
        (PropValue::Int(it), _) => it.to_string(),
        (PropValue::Number(it), _) => it.to_string(),
        (PropValue::Str(it), _) => format!("{it:?}"),
        (PropValue::Length(Length::Fixed(it)), _) => it.to_string(),
        (PropValue::Choice(at), Kind::Choice(names)) => names[usize::from(*at)].to_string(),
        (PropValue::Color(Color::Role(role, part)), _) => {
            format!("{role:?}.{part:?}").to_lowercase()
        }
        (PropValue::Color(Color::Literal(it)), _) => format!("#{:08x}/#{:08x}", it.light, it.dark),
        (other, _) => format!("{other:?}"),
    }
}

fn place(rect: &PxRect, content: Option<(i32, i32)>) -> String {
    let content = content.map_or(String::new(), |(w, h)| format!(" content {w}x{h}"));
    format!(" [{} {} {}x{}]{content}", rect.x, rect.y, rect.w, rect.h)
}
