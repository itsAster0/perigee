//! Messages as plain JSON, for readers in any language.

use std::fmt::Write;

use perigee_types::env::{AppState, Contrast};
use perigee_types::geometry::Edges;
use perigee_types::schema::{PropSet, TextRole};
use perigee_types::text::{Finite, TextDirection, TextMetrics, TextRequest, TextWidth};
use perigee_types::value::*;
use perigee_types::wire::*;
use perigee_types::*;
use serde_json::{Map, Value as Json, json};

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        write!(text, "{byte:02x}").expect("a string takes everything");
        text
    })
}

pub fn wire_error(error: &WireError) -> &'static str {
    match error {
        WireError::Protocol { .. } => "protocol",
        WireError::Truncated => "truncated",
        WireError::TrailingBytes => "trailing_bytes",
        WireError::TooLarge => "too_large",
        WireError::NotUtf8 => "not_utf8",
        WireError::NotFinite => "not_finite",
        WireError::UnorderedKeys => "unordered_keys",
        WireError::EmptyRange => "empty_range",
        WireError::HandleNotAllowed => "handle_not_allowed",
        WireError::UnknownTag { .. } => "unknown_tag",
    }
}

/// Two nested themes around one that clears nothing.
pub fn scopes() -> Vec<Scope> {
    let role = |role, part| Color::Role(role, part);
    let pair = |fill, ink| Scope::from([(ColorRole::Accent, (fill, ink))]);
    vec![
        pair(
            role(ColorRole::Critical, ColorPart::Fill),
            role(ColorRole::Surface, ColorPart::Ink),
        ),
        Scope::new(),
        pair(
            role(ColorRole::Surface, ColorPart::Fill),
            role(ColorRole::Critical, ColorPart::Ink),
        ),
    ]
}

pub fn lower(name: impl std::fmt::Debug) -> String {
    format!("{name:?}").to_lowercase()
}

fn target(target: &Target) -> Json {
    json!({
        "surface": target.surface.0,
        "mount_gen": target.mount_gen.0,
        // Too large for a number in JSON.
        "attachment": target.attachment.0.to_string(),
    })
}

fn color(color: &Color) -> Json {
    let argb = |value: u32| format!("{value:08x}");
    match color {
        Color::Role(role, part) => json!({ "role": lower(role), "part": lower(part) }),
        Color::Literal(palette) => json!({
            "light": argb(palette.light),
            "dark": argb(palette.dark),
            "light_contrast": argb(palette.light_contrast),
            "dark_contrast": argb(palette.dark_contrast),
        }),
    }
}

fn span(span: &Span) -> Json {
    json!({
        "text": span.text,
        "size": span.size,
        "weight": span.weight,
        "italic": span.italic,
        "color": span.color.as_ref().map(color),
    })
}

fn scope(scope: &Scope) -> Json {
    let entry = |(role, (fill, ink)): (&ColorRole, &(Color, Color))| {
        (
            lower(role),
            json!({ "fill": color(fill), "ink": color(ink) }),
        )
    };
    Json::Object(scope.iter().map(entry).collect())
}

fn prop(value: &PropValue) -> Json {
    match value {
        PropValue::Bool(it) => json!({ "bool": it }),
        PropValue::Int(it) => json!({ "int": it }),
        PropValue::Number(it) => json!({ "number": it }),
        PropValue::Str(it) => json!({ "str": it }),
        PropValue::Choice(it) => json!({ "choice": it }),
        PropValue::Color(it) => json!({ "color": color(it) }),
        PropValue::Length(Length::Auto) => json!({ "length": "auto" }),
        PropValue::Length(Length::Fixed(it)) => json!({ "length": { "fixed": it } }),
        PropValue::Length(Length::Percent(it)) => json!({ "length": { "percent": it } }),
        PropValue::Length(Length::Space(it)) => json!({ "length": { "space": lower(it) } }),
        PropValue::Spans(it) => json!({ "spans": it.iter().map(span).collect::<Vec<_>>() }),
        PropValue::Scopes(it) => json!({ "scopes": it.iter().map(scope).collect::<Vec<_>>() }),
        PropValue::Handle(it) => json!({
            "handle": {
                "lease_id": it.lease_id.0.to_string(),
                "attachment": it.attachment.0.to_string(),
                "kind_hash": it.kind_hash.to_string(),
                "generation": it.generation.to_string(),
            }
        }),
    }
}

fn props(props: &PropSet) -> Json {
    let entry = |(id, value): (&PropId, &PropValue)| (id.0.to_string(), prop(value));
    Json::Object(props.iter().map(entry).collect())
}

fn rect(rect: &PxRect) -> Json {
    json!([rect.x, rect.y, rect.w, rect.h])
}

fn op(op: &Op) -> Json {
    match op {
        Op::Create { id, kind } => json!({ "create": id.0, "kind": kind.0 }),
        Op::Set { id, props: set } => json!({ "set": id.0, "props": props(set) }),
        Op::Reset { id, prop } => json!({ "reset": id.0, "prop": prop.0 }),
        Op::Insert { parent, id, index } => {
            json!({ "insert": id.0, "parent": parent.0, "index": index })
        }
        Op::Move { parent, id, index } => {
            json!({ "move": id.0, "parent": parent.0, "index": index })
        }
        Op::Remove { id } => json!({ "remove": id.0 }),
        Op::Bind {
            id,
            binding_gen,
            events,
        } => json!({ "bind": id.0, "binding_gen": binding_gen.0, "events": events.0 }),
        Op::Place {
            id,
            rect: place,
            content,
            measure_rev,
        } => json!({
            "place": id.0,
            "rect": rect(place),
            "content": content,
            "measure_rev": measure_rev.map(|rev| rev.0),
        }),
        Op::ShiftChildren {
            parent,
            start,
            count,
            dx,
            dy,
        } => json!({
            "shift_children": parent.0,
            "start": start,
            "count": count,
            "dx": dx,
            "dy": dy,
        }),
        Op::SetText { id, prop, text } => json!({
            "set_text": id.0,
            "prop": prop.0,
            "text": text,
        }),
    }
}

pub fn node(node: &NodeRecord) -> Json {
    json!({
        "id": node.id.0,
        "kind": node.kind.0,
        "parent": node.parent.map(|parent| parent.0),
        "props": props(&node.props),
        "binding_gen": node.binding_gen.0,
        "events": node.events.0,
        "rect": rect(&node.rect),
        "content": node.content,
        "measure_rev": node.measure_rev.map(|rev| rev.0),
    })
}

pub fn renderer_message(message: &ToRenderer) -> Json {
    match message {
        ToRenderer::Batch(batch) => json!({
            "message": "batch",
            "target": target(&batch.target),
            "base_rev": batch.base_rev.0,
            "rev": batch.rev.0,
            "env_rev": batch.env_rev.0,
            "ops": batch.ops.iter().map(op).collect::<Vec<_>>(),
        }),
        ToRenderer::Snapshot(snapshot) => json!({
            "message": "snapshot",
            "target": target(&snapshot.target),
            "rev": snapshot.rev.0,
            "env_rev": snapshot.env_rev.0,
            "nodes": snapshot.nodes.iter().map(node).collect::<Vec<_>>(),
        }),
    }
}

pub fn engine_message(message: &ToEngine) -> Json {
    match message {
        ToEngine::Event(event) => json!({
            "message": "event",
            "target": target(&event.target),
            "node": event.node.0,
            "binding_gen": event.binding_gen.0,
            "observed_rev": event.observed_rev.0,
            "event": event.name.0,
            "seq": event.seq,
            "payload": props(&event.payload),
        }),
        ToEngine::Ack(ack) => json!({
            "message": "ack",
            "target": target(&ack.target),
            "rev": ack.rev.0,
        }),
        ToEngine::Control(control) => json!({
            "message": match control.kind {
                ControlKind::Attach => "attach",
                ControlKind::Detach => "detach",
                ControlKind::Resync => "resync",
                ControlKind::ConfirmHealthy => "healthy",
            },
            "target": target(&control.target),
            "seen": control.seen.0,
        }),
        ToEngine::Env(update) => json!({
            "message": "environment",
            "target": target(&update.target),
            "env_rev": update.env_rev.0,
            "env": environment(&update.env),
        }),
        ToEngine::IslandReport(report) => json!({
            "message": "island_report",
            "target": target(&report.target),
            "node": report.node.0,
            "env_rev": report.env_rev.0,
            "measure_rev": report.measure_rev.0,
            "seq": report.seq,
            "width_px": report.width_px,
            "height_px": report.height_px,
        }),
    }
}

pub fn environment(env: &Env) -> Json {
    fn edges<T: Copy + Into<Json>>(edges: &Edges<T>) -> Json {
        let all = [edges.start, edges.top, edges.end, edges.bottom];
        Json::Array(all.map(Into::into).into())
    }
    let controls = env.metrics.controls.iter().map(|(name, control)| {
        let control = json!({
            "inset": edges(&control.inset),
            "min_width": control.min_width,
            "min_height": control.min_height,
        });
        (name.clone(), control)
    });
    json!({
        "viewport": env.viewport_px,
        "insets": edges(&env.insets_px),
        "density": env.density,
        "font_scale": env.font_scale,
        "locale": env.locale,
        "rtl": env.rtl,
        "contrast": match env.contrast {
            Contrast::Standard => "standard",
            Contrast::Medium => "medium",
            Contrast::High => "high",
        },
        "reduced_motion": env.reduced_motion,
        "reduced_transparency": env.reduced_transparency,
        "differentiate_without_color": env.differentiate_without_color,
        "font_rev": env.font_rev,
        "theme_rev": env.theme_rev,
        "generation": env.metrics.generation,
        "controls": controls.collect::<Map<_, _>>(),
        "dark": env.dark,
        "app_version_name": env.app_version_name,
        "app_version_build": env.app_version_build,
        "app_state": match env.app_state {
            AppState::Active => "active",
            AppState::Background => "background",
        },
        "is_24_hour": env.is_24_hour,
    })
}

pub fn host_data(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(it) => json!(it),
        Value::Number(it) => json!(it),
        Value::Str(it) => json!(it),
        Value::Bytes(it) => json!(it),
        Value::List(items) => items.iter().map(host_data).collect(),
        Value::Record(fields) => {
            let entry = |(name, value): (&String, &Value)| (name.clone(), host_data(value));
            Json::Object(fields.iter().map(entry).collect())
        }
        Value::Handle(it) => json!({
            "slot": it.slot,
            "generation": it.generation.to_string(),
            "kind_hash": it.kind_hash.to_string(),
        }),
    }
}

pub fn text(request: &TextRequest) -> Json {
    let (content, number) = (&request.content, |it: Option<Finite>| it.map(Finite::get));
    let (style, key) = (&content.style, &content.key);
    let spans = content.spans.iter().map(|span| {
        json!({
            "text": span.text,
            "size": number(span.size),
            "weight": span.weight,
            "italic": span.italic,
        })
    });
    json!({
        "spans": spans.collect::<Vec<_>>(),
        "role": match style.role {
            TextRole::Body => "body",
            TextRole::Title => "title",
            TextRole::Label => "label",
            TextRole::Display => "display",
            TextRole::Headline => "headline",
        },
        "control": style.control.as_deref(),
        "size": number(style.size),
        "weight": style.weight,
        "tracking": number(style.tracking),
        "leading": number(style.leading),
        "direction": match style.direction {
            TextDirection::Content => "content",
            TextDirection::Ltr => "ltr",
            TextDirection::Rtl => "rtl",
        },
        "ellipsis": style.ellipsis,
        "tabular_nums": style.tabular_nums,
        "emphasized": style.emphasized,
        "max_lines": content.max_lines,
        "density": key.density.get(),
        "font_scale": key.font_scale.get(),
        "font_rev": key.font_rev,
        "generation": key.generation,
        "locale": key.locale,
        "rtl": key.rtl,
        "selection": key.selection.to_string(),
        "width": match request.width {
            TextWidth::Definite(width) => json!(width),
            TextWidth::MinContent => json!("min"),
            TextWidth::MaxContent => json!("max"),
        },
    })
}

pub fn size(metrics: &TextMetrics) -> Json {
    json!({
        "w": metrics.w_px,
        "h": metrics.h_px,
        "baselines": metrics.baselines,
        "line_ends": metrics.line_ends,
        "lines": metrics.lines,
        "overflow": metrics.overflow,
    })
}
