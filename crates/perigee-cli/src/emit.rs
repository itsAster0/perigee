//! The files generated for a plugin. Each language gets its own function.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use perigee_types::schema::{
    ChildRule, Effect, EventSpec, FrameWhen, Kind, Measure, PropSpec, RoleSource, TextRecipe,
};
use perigee_types::shared::{self, Field, Group, SHORTHANDS};
use perigee_types::value::{Color, ColorPart, ColorRole, Length, PropValue, Space, Span};
use perigee_types::{OpMode, PropId, StreamMode, shared::Shorthand};
use serde_json::json;

use crate::descriptor::{Component, Module, ModuleField, ModuleOp, ModuleType, pascal};
use crate::outputs::MARK;
use crate::plugin::Plugin;

/// Formats into a string, which can't fail.
macro_rules! line {
    ($out:expr, $($arg:tt)*) => {
        writeln!($out, $($arg)*).expect("write to a string")
    };
}

// Rust

pub fn rust(plugin: &Plugin) -> String {
    let mut out = format!("//! {MARK}. Edit `schema/` instead.\n\n");
    out += "#![allow(dead_code, unused_imports, clippy::all)]\n\n";
    out += "use perigee_types::schema::*;\nuse perigee_types::shared::Group;\n";
    out += "use perigee_types::value::{Color, ColorPart, ColorRole, Length, Palette, PropValue, Space, Span};\n";
    out += "use perigee_types::{EventId, PropId};\n\n";
    out += "/// The Luau module with their types and constructors.\n";
    let script = format!("../luau/{}.luau", plugin.short_name());
    line!(out, "pub const SCRIPT: &str = include_str!({script:?});\n");
    out += "/// Every component of this plugin.\n";
    out += "pub fn components() -> Vec<ComponentSpec> {\n    vec![";
    let names: Vec<_> = plugin.components.iter().map(module).collect();
    out += &names
        .iter()
        .map(|n| format!("{n}::spec()"))
        .collect::<Vec<_>>()
        .join(", ");
    out += "]\n}\n";
    for component in &plugin.components {
        rust_component(&mut out, component);
    }
    out
}

fn module(component: &Component) -> String {
    let name = &component.spec.name;
    name.split('/')
        .next_back()
        .unwrap_or(name)
        .replace('-', "_")
}

fn rust_doc(out: &mut String, doc: &str) {
    for part in doc.lines() {
        if part.is_empty() {
            line!(out, "///");
        } else {
            line!(out, "/// {part}");
        }
    }
}

fn rust_component(out: &mut String, component: &Component) {
    let spec = &component.spec;
    out.push('\n');
    rust_doc(out, &component.doc);
    line!(out, "pub mod {} {{\n    use super::*;\n", module(component));
    line!(out, "    pub const NAME: &str = {:?};", spec.name);
    for prop in &spec.props {
        let upper = prop.name.to_uppercase();
        let name = if upper == "NAME" {
            "PROP_NAME".to_owned()
        } else {
            upper
        };
        line!(out, "    pub const {name}: PropId = PropId({});", prop.id.0);
    }
    for event in &spec.events {
        let name = event.name.to_uppercase();
        line!(
            out,
            "    pub const {name}: EventId = EventId({});",
            event.id.0
        );
    }
    line!(
        out,
        "\n    pub fn spec() -> ComponentSpec {{\n        ComponentSpec {{"
    );
    line!(out, "            name: NAME.into(),");
    let version = spec.version;
    line!(
        out,
        "            version: Version::new({}, {}),",
        version.major,
        version.minor
    );
    line!(out, "            fingerprint: {:#018x},", spec.fingerprint);
    let groups: Vec<_> = spec
        .groups
        .iter()
        .map(|g| format!("Group::{g:?}"))
        .collect();
    line!(out, "            groups: vec![{}],", groups.join(", "));
    line!(out, "            props: vec![");
    for prop in &spec.props {
        line!(out, "                {},", rust_prop(prop));
    }
    line!(out, "            ],\n            events: vec![");
    for event in &spec.events {
        let payload: Vec<_> = event.payload.iter().map(rust_prop).collect();
        line!(
            out,
            "                EventSpec {{ id: EventId({}), name: {:?}.into(), payload: vec![{}], positional: {} }},",
            event.id.0,
            event.name,
            payload.join(", "),
            event.positional
        );
    }
    line!(out, "            ],");
    line!(out, "            children: ChildRule::{:?},", spec.children);
    line!(out, "            measure: {},", rust_measure(&spec.measure));
    let (role, name) = (spec.a11y.role, rust_id(spec.a11y.name_from));
    line!(
        out,
        "            a11y: A11ySpec {{ role: A11yRole::{role:?}, name_from: {name} }},"
    );
    let platforms: Vec<_> = spec
        .platforms
        .iter()
        .map(|p| format!("Platform::{p:?}"))
        .collect();
    line!(
        out,
        "            platforms: vec![{}],",
        platforms.join(", ")
    );
    let behaviors: Vec<_> = spec
        .behaviors
        .iter()
        .map(|b| format!("{b:?}.into()"))
        .collect();
    line!(
        out,
        "            behaviors: vec![{}],",
        behaviors.join(", ")
    );
    match &spec.variants {
        None => line!(out, "            variants: None,"),
        Some(variants) => {
            let fallbacks: Vec<_> = (variants.fallbacks.iter())
                .map(|(from, to)| format!("({from:?}.into(), {to:?}.into())"))
                .collect();
            line!(
                out,
                "            variants: Some(Variants {{ prop: PropId({}), fallbacks: vec![{}] }}),",
                variants.prop.0,
                fallbacks.join(", ")
            );
        }
    }
    let grants: Vec<_> = spec
        .grants
        .iter()
        .map(|g| format!("{g:?}.into()"))
        .collect();
    line!(out, "            grants: vec![{}],", grants.join(", "));
    line!(out, "        }}\n    }}\n}}");
}

fn rust_id(id: Option<PropId>) -> String {
    id.map_or("None".to_owned(), |id| format!("Some(PropId({}))", id.0))
}

fn rust_prop(prop: &PropSpec) -> String {
    let kind = match &prop.kind {
        Kind::Bool => "Kind::Bool".to_owned(),
        Kind::Str => "Kind::Str".to_owned(),
        Kind::Text => "Kind::Text".to_owned(),
        Kind::Color => "Kind::Color".to_owned(),
        Kind::Scopes => "Kind::Scopes".to_owned(),
        Kind::Int { min, max } => {
            let min = if *min == i32::MIN {
                "i32::MIN".to_owned()
            } else {
                min.to_string()
            };
            let max = if *max == i32::MAX {
                "i32::MAX".to_owned()
            } else {
                max.to_string()
            };
            format!("Kind::Int {{ min: {min}, max: {max} }}")
        }
        Kind::Number { min, max } => {
            let min = if *min == f64::MIN {
                "f64::MIN".to_owned()
            } else {
                format!("{min:?}")
            };
            let max = if *max == f64::MAX {
                "f64::MAX".to_owned()
            } else {
                format!("{max:?}")
            };
            format!("Kind::Number {{ min: {min}, max: {max} }}")
        }
        Kind::Length {
            auto,
            percent,
            signed,
        } => format!("Kind::Length {{ auto: {auto}, percent: {percent}, signed: {signed} }}"),
        Kind::Choice(names) => {
            let names: Vec<_> = names
                .iter()
                .map(|name| format!("{name:?}.into()"))
                .collect();
            format!("Kind::Choice(vec![{}])", names.join(", "))
        }
        Kind::Handle { provider, resource } => format!(
            "Kind::Handle {{ provider: std::borrow::Cow::Borrowed({provider:?}), resource: std::borrow::Cow::Borrowed({resource:?}) }}"
        ),
    };
    let mut out = format!("PropSpec::new({}, {:?}, {kind})", prop.id.0, prop.name);
    if prop.required {
        out += ".required()";
    }
    if prop.effect == Effect::Paint {
        out += ".paint()";
    }
    if let Some(default) = &prop.default {
        let value = match default {
            PropValue::Str(text) => format!("PropValue::Str({text:?}.into())"),
            PropValue::Color(color) => format!("PropValue::Color({})", rust_color(color)),
            PropValue::Length(Length::Space(space)) => {
                format!("PropValue::Length(Length::Space(Space::{space:?}))")
            }
            PropValue::Length(length) => format!("PropValue::Length(Length::{length:?})"),
            PropValue::Spans(spans) => {
                let items: Vec<_> = spans.iter().map(rust_span).collect();
                format!("PropValue::Spans(vec![{}])", items.join(", "))
            }
            PropValue::Handle(_) => unreachable!("handle props cannot have defaults"),
            // The rest print as the code that builds them.
            other => format!("PropValue::{other:?}"),
        };
        write!(out, ".default({value})").expect("write to a string");
    }
    out
}

fn rust_color(color: &Color) -> String {
    match color {
        Color::Role(role, part) => format!("Color::Role(ColorRole::{role:?}, ColorPart::{part:?})"),
        Color::Literal(palette) => format!(
            "Color::Literal(Palette {{ light: {:#010x}, dark: {:#010x}, light_contrast: {:#010x}, dark_contrast: {:#010x} }})",
            palette.light, palette.dark, palette.light_contrast, palette.dark_contrast
        ),
    }
}

fn rust_span(span: &Span) -> String {
    let color = match &span.color {
        Some(color) => format!("Some({})", rust_color(color)),
        None => "None".to_owned(),
    };
    format!(
        "Span {{ text: {:?}.into(), size: {:?}, weight: {:?}, italic: {}, color: {color} }}",
        span.text, span.size, span.weight, span.italic
    )
}

fn rust_frame_when(when: &Option<FrameWhen>) -> String {
    match when {
        None => "None".to_owned(),
        Some(FrameWhen::Present(id)) => format!("Some(FrameWhen::Present(PropId({})))", id.0),
        Some(FrameWhen::Delimited { prop, delimiters }) => {
            let delimiters: Vec<_> = delimiters.iter().map(|d| format!("{d:?}.into()")).collect();
            format!(
                "Some(FrameWhen::Delimited {{ prop: PropId({}), delimiters: vec![{}] }})",
                prop.0,
                delimiters.join(", "),
            )
        }
    }
}

fn rust_measure(measure: &Measure) -> String {
    match measure {
        Measure::Container => "Measure::Container".to_owned(),
        Measure::Overlay => "Measure::Overlay".to_owned(),
        Measure::FramedContainer(frame) => format!(
            "Measure::FramedContainer(ContainerFrame {{ metric: {:?}.into(), when: {}, by: {}, edge_to_edge: {}, visible: {}, refine: {}, over: {} }})",
            frame.metric,
            rust_frame_when(&frame.when),
            rust_id(frame.by),
            rust_id(frame.edge_to_edge),
            rust_id(frame.visible),
            rust_id(frame.refine),
            rust_id(frame.over),
        ),
        Measure::Fixed(metric) => format!("Measure::Fixed({metric:?}.into())"),
        Measure::FixedBy { metric, by } => format!(
            "Measure::FixedBy {{ metric: {metric:?}.into(), by: PropId({}) }}",
            by.0
        ),
        Measure::FixedProp { metric, size } => format!(
            "Measure::FixedProp {{ metric: {metric:?}.into(), size: PropId({}) }}",
            size.0
        ),
        Measure::Scroll { axis } => format!("Measure::Scroll {{ axis: PropId({}) }}", axis.0),
        Measure::Island(estimate) => format!("Measure::Island({estimate:?})"),
        Measure::Text(recipe) => rust_recipe(recipe),
    }
}

fn rust_recipe(recipe: &TextRecipe) -> String {
    let role = match recipe.role {
        RoleSource::Fixed(role) => format!("RoleSource::Fixed(TextRole::{role:?})"),
        RoleSource::Prop(id) => format!("RoleSource::Prop(PropId({}))", id.0),
    };
    let frame = recipe.frame.as_ref().map_or("None".to_owned(), |frame| {
        let by = rust_id(frame.by);
        let refine = rust_id(frame.refine);
        let with = rust_id(frame.with);
        format!(
            "Some(Frame {{ metric: {:?}.into(), by: {by}, refine: {refine}, with: {with} }})",
            frame.metric
        )
    });
    let mut out = format!(
        "Measure::Text(TextRecipe {{ text: PropId({}), role: {role}, ",
        recipe.text.0
    );
    for (name, id) in [
        ("size", recipe.size),
        ("weight", recipe.weight),
        ("tracking", recipe.tracking),
        ("leading", recipe.leading),
        ("direction", recipe.direction),
        ("max_lines", recipe.max_lines),
        ("ellipsis", recipe.ellipsis),
        ("tabular_nums", recipe.tabular_nums),
        ("emphasized", recipe.emphasized),
    ] {
        write!(out, "{name}: {}, ", rust_id(id)).expect("write to a string");
    }
    out + &format!("frame: {frame} }})")
}

// Luau

pub fn luau(plugin: &Plugin) -> String {
    let mut out = format!("--!strict\n-- {MARK}. Edit `schema/` instead.\n\n");
    out += "local component = require(\"@perigee/component\")\n\n";
    let mut handles = BTreeSet::new();
    for component in &plugin.components {
        for prop in &component.spec.props {
            if let Kind::Handle { provider, resource } = &prop.kind {
                handles.insert((provider.to_string(), resource.to_string()));
            }
        }
    }
    let aliases = luau_handle_aliases(handles);
    out += "export type A11y = {\n";
    for field in group(&[Group::A11y]) {
        luau_field(
            &mut out,
            &field.prop.name,
            &luau_type(&field.prop.kind, &aliases),
            true,
        );
    }
    out += "}\n";
    emit_luau_handle_aliases(&mut out, &aliases);
    for component in &plugin.components {
        luau_types(&mut out, component, &aliases);
    }
    let shared_entries = |groups: &[Group]| -> Vec<(String, Vec<u16>)> {
        let short = shorthands(groups).map(|short| {
            (
                short.name.to_owned(),
                short.fields.iter().map(|id| id.0).collect(),
            )
        });
        let long = group(groups)
            .into_iter()
            .map(|field| (field.prop.name.to_string(), vec![field.prop.id.0]));
        short.chain(long).collect()
    };
    let mut style_tables: Vec<(Vec<Group>, String)> = Vec::new();
    for component in &plugin.components {
        if !style_tables
            .iter()
            .any(|(g, _)| g == &component.spec.groups)
        {
            let idx = style_tables.len();
            style_tables.push((component.spec.groups.clone(), format!("_style_{idx}")));
        }
    }
    if !plugin.components.is_empty() {
        out.push('\n');
        luau_shared_table(&mut out, "_a11y", &shared_entries(&[Group::A11y]));
        for (groups, var_name) in &style_tables {
            luau_shared_table(&mut out, var_name, &shared_entries(groups));
        }
    }
    out += "\nreturn table.freeze({\n";
    for component in &plugin.components {
        let style_var = &style_tables
            .iter()
            .find(|(g, _)| g == &component.spec.groups)
            .expect("registered style table")
            .1;
        luau_constructor(&mut out, component, style_var);
    }
    out + "})\n"
}

fn luau_handle_type_name(provider: &str, resource: &str) -> String {
    let mut out = String::from("Handle_");
    for ch in provider.trim_start_matches('@').chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out.push('_');
    for ch in resource.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out
}

fn luau_handle_aliases(handles: BTreeSet<(String, String)>) -> BTreeMap<(String, String), String> {
    let mut used = BTreeSet::new();
    let mut aliases = BTreeMap::new();
    for (provider, resource) in handles {
        let base = luau_handle_type_name(&provider, &resource);
        let mut name = base.clone();
        let mut suffix = 2usize;
        while !used.insert(name.clone()) {
            name = format!("{base}_{suffix}");
            suffix += 1;
        }
        aliases.insert((provider, resource), name);
    }
    aliases
}

fn emit_luau_handle_aliases(out: &mut String, aliases: &BTreeMap<(String, String), String>) {
    if aliases.is_empty() {
        return;
    }
    out.push('\n');
    for ((provider, resource), alias) in aliases {
        let brand = format!("{provider}:{resource}");
        line!(
            out,
            "export type {alias} = {{ read __perigee_handle_kind: {brand:?} }}"
        );
    }
}

fn group(groups: &[Group]) -> Vec<&'static Field> {
    let fields = shared::fields().iter();
    fields
        .filter(|field| groups.contains(&field.group))
        .collect()
}

fn shorthands(groups: &[Group]) -> impl Iterator<Item = &'static Shorthand> {
    SHORTHANDS
        .iter()
        .filter(|short| groups.contains(&short.group))
}

fn has_top_level_union(kind: &str) -> bool {
    let mut depth = 0usize;
    let bytes = kind.as_bytes();
    for i in 0..bytes.len() {
        match bytes[i] {
            b'(' | b'{' | b'<' => depth += 1,
            b')' | b'}' | b'>' => depth = depth.saturating_sub(1),
            b' ' if depth == 0 && kind[i..].starts_with(" | ") => return true,
            _ => {}
        }
    }
    false
}

fn luau_field(out: &mut String, name: &str, kind: &str, optional: bool) {
    let mark = if optional { "?" } else { "" };
    // `A | B?` would make only B optional.
    let kind = if optional && has_top_level_union(kind) {
        format!("({kind})")
    } else {
        kind.to_owned()
    };
    line!(out, "\tread {name}: {kind}{mark},");
}

fn luau_doc(out: &mut String, indent: &str, doc: &str) {
    for part in doc.lines() {
        if part.is_empty() {
            line!(out, "{indent}--");
        } else {
            line!(out, "{indent}-- {part}");
        }
    }
}

fn luau_note(out: &mut String, doc: Option<&String>) {
    if let Some(doc) = doc.filter(|doc| !doc.is_empty()) {
        luau_doc(out, "\t", doc);
    }
}

fn luau_type(kind: &Kind, aliases: &BTreeMap<(String, String), String>) -> String {
    match kind {
        Kind::Bool => "boolean".to_owned(),
        Kind::Int { .. } | Kind::Number { .. } => "number".to_owned(),
        Kind::Str => "string".to_owned(),
        Kind::Text => "string | { component.Span }".to_owned(),
        Kind::Color => "component.Color".to_owned(),
        Kind::Choice(names) => {
            let names: Vec<_> = names.iter().map(|name| format!("{name:?}")).collect();
            names.join(" | ")
        }
        Kind::Length {
            auto: false,
            percent: false,
            ..
        } => "number | component.Space".to_owned(),
        Kind::Length { .. } => "number | string | component.Space".to_owned(),
        Kind::Scopes => "never".to_owned(),
        Kind::Handle { provider, resource } => aliases
            .get(&(provider.to_string(), resource.to_string()))
            .cloned()
            .unwrap_or_else(|| {
                let brand = format!("{provider}:{resource}");
                format!("{{ read __perigee_handle_kind: {brand:?} }}")
            }),
    }
}

fn luau_types(
    out: &mut String,
    component: &Component,
    aliases: &BTreeMap<(String, String), String>,
) {
    let (name, spec) = (&component.luau, &component.spec);
    if !spec.groups.is_empty() {
        line!(out, "\nexport type {name}Style = {{");
        for short in shorthands(&spec.groups) {
            let kind =
                shared::field(short.fields[0]).map(|field| luau_type(&field.prop.kind, aliases));
            luau_field(out, short.name, &kind.unwrap_or_default(), true);
        }
        for field in group(&spec.groups) {
            luau_field(
                out,
                &field.prop.name,
                &luau_type(&field.prop.kind, aliases),
                true,
            );
        }
        line!(out, "}}");
    }
    out.push('\n');
    luau_doc(out, "", &component.doc);
    line!(out, "export type {name}Props = {{");
    for prop in &spec.props {
        luau_note(out, component.docs.get(prop.name.as_ref()));
        let base = luau_type(&prop.kind, aliases);
        let kind = if prop.required {
            format!("component.Value<{base}>")
        } else if base.contains('|') {
            format!("component.Value<({base})?>")
        } else {
            format!("component.Value<{base}?>")
        };
        luau_field(out, &prop.name, &kind, !prop.required);
    }
    for event in &spec.events {
        luau_note(out, component.docs.get(event.name.as_ref()));
        luau_field(
            out,
            &event.name,
            &format!("({})", luau_handler(event, aliases)),
            true,
        );
    }
    if !spec.groups.is_empty() {
        luau_field(out, "style", &format!("component.Value<{name}Style>"), true);
    }
    luau_field(out, "a11y", "component.Value<A11y>", true);
    if spec.children != ChildRule::None {
        line!(out, "\tread [number]: component.Node,");
    }
    line!(out, "}}");
}

fn luau_handler(event: &EventSpec, aliases: &BTreeMap<(String, String), String>) -> String {
    if event.payload.is_empty() {
        return "() -> ()".to_owned();
    }
    let fields: Vec<_> = (event.payload.iter())
        .map(|field| {
            let mark = if field.required { "" } else { "?" };
            format!(
                "read {}: ({}){mark}",
                field.name,
                luau_type(&field.kind, aliases)
            )
        })
        .collect();
    format!("({{ {} }}) -> ()", fields.join(", "))
}

fn luau_ids(out: &mut String, name: &str, entries: &[(String, Vec<u16>)]) {
    if entries.is_empty() {
        return line!(out, "\t\t{name} = {{}},");
    }
    line!(out, "\t\t{name} = {{");
    for (name, ids) in entries {
        let ids: Vec<_> = ids.iter().map(u16::to_string).collect();
        line!(out, "\t\t\t{name} = {{ {} }},", ids.join(", "));
    }
    line!(out, "\t\t}},");
}

fn luau_shared_table(out: &mut String, var_name: &str, entries: &[(String, Vec<u16>)]) {
    if entries.is_empty() {
        line!(out, "local {var_name}: {{ [string]: {{ number }} }} = {{}}");
        return line!(out, "table.freeze({var_name})");
    }
    line!(out, "local {var_name}: {{ [string]: {{ number }} }} = {{");
    for (name, ids) in entries {
        let ids: Vec<_> = ids.iter().map(u16::to_string).collect();
        line!(out, "\t{name} = {{ {} }},", ids.join(", "));
    }
    line!(out, "}}");
    line!(out, "table.freeze({var_name})");
}

fn luau_constructor(out: &mut String, component: &Component, style_var: &str) {
    let (name, spec) = (&component.luau, &component.spec);
    let own: Vec<_> = (spec.props.iter())
        .map(|prop| (prop.name.to_string(), vec![prop.id.0]))
        .collect();
    let required: Vec<_> = (spec.props.iter())
        .filter(|prop| prop.required)
        .map(|prop| format!("{:?}", prop.name))
        .collect();
    let children = match spec.children {
        ChildRule::None => "none",
        ChildRule::One => "one",
        ChildRule::Many => "many",
    };
    line!(out, "\t{name} = component.define({{");
    line!(out, "\t\tname = {:?},", spec.name);
    line!(out, "\t\tfingerprint = \"{:016x}\",", spec.fingerprint);
    line!(out, "\t\tchildren = {children:?},");
    luau_ids(out, "props", &own);
    line!(out, "\t\trequired = {{ {} }},", required.join(", "));
    line!(out, "\t\tstyle = {style_var},");
    line!(out, "\t\ta11y = _a11y,");
    let events: Vec<_> = (spec.events.iter())
        .map(|event| format!("{} = {}", event.name, event.id.0))
        .collect();
    line!(out, "\t\tevents = {{ {} }},", events.join(", "));
    line!(out, "\t}}) :: ({name}Props) -> component.Node,");
}

// Kotlin

pub fn kotlin(plugin: &Plugin, package: &str) -> String {
    let has_handles = plugin.components.iter().any(|component| {
        component
            .spec
            .props
            .iter()
            .any(|prop| matches!(prop.kind, Kind::Handle { .. }))
    });
    let mut out = format!("// {MARK}. Edit `schema/` instead.\n");
    out += "@file:Suppress(\"RedundantVisibilityModifier\")\n\n";
    line!(out, "package {package}\n");
    out += "import dev.perigee.api.ColorPart\nimport dev.perigee.api.ColorRole\n";
    out += "import dev.perigee.api.ColorValue\nimport dev.perigee.api.ComponentCodec\n";
    out += "import dev.perigee.api.EventPayload\n";
    if has_handles {
        out += "import dev.perigee.api.HandleLease\n";
    }
    out += "import dev.perigee.api.LengthValue\n";
    out += "import dev.perigee.api.PropValue\nimport dev.perigee.api.RichText\n";
    out += "import dev.perigee.api.Space\nimport dev.perigee.api.TextSpan\n";
    out += "import dev.perigee.api.UnknownPropException\n";
    for component in &plugin.components {
        kotlin_component(&mut out, component);
    }
    out
}

fn camel(name: &str, first_upper: bool) -> String {
    let mut out = String::new();
    for (index, part) in name.split('_').enumerate() {
        let mut letters = part.chars();
        let first = letters.next().into_iter();
        if index == 0 && !first_upper {
            out.extend(first);
        } else {
            out.extend(first.map(|c| c.to_ascii_uppercase()));
        }
        out.extend(letters);
    }
    out
}

/// A prop as a Kotlin member. Some prop names are keywords there.
fn kotlin_name(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "as",
        "break",
        "class",
        "continue",
        "do",
        "else",
        "false",
        "for",
        "fun",
        "if",
        "in",
        "interface",
        "is",
        "null",
        "object",
        "package",
        "return",
        "super",
        "this",
        "throw",
        "true",
        "try",
        "typealias",
        "typeof",
        "val",
        "var",
        "when",
        "while",
    ];
    let name = camel(name, false);
    if KEYWORDS.contains(&name.as_str()) {
        format!("`{name}`")
    } else {
        name
    }
}

/// The type, and the call on `PropValue` that checks and unwraps it.
fn kotlin_type(prefix: &str, prop: &PropSpec) -> (String, String) {
    let plain = |kind: &str, call: &str| (kind.to_owned(), format!("{call}()"));
    match &prop.kind {
        Kind::Bool => plain("Boolean", "bool"),
        Kind::Int { .. } => plain("Int", "int"),
        Kind::Number { .. } => plain("Double", "number"),
        Kind::Str => plain("String", "string"),
        Kind::Text => plain("RichText", "text"),
        Kind::Color => plain("ColorValue", "color"),
        Kind::Length { .. } => plain("LengthValue", "length"),
        Kind::Choice(_) => {
            let name = format!("{prefix}{}", camel(&prop.name, true));
            let call = format!("choice({name}.entries)");
            (name, call)
        }
        Kind::Handle { .. } => plain("HandleLease", "handle"),
        // Only Perigee's own shared field has this kind.
        Kind::Scopes => unreachable!("a descriptor can't declare scopes"),
    }
}

fn kotlin_default(kind: &str, prop: &PropSpec) -> Option<String> {
    match (&prop.default, &prop.kind) {
        (Some(PropValue::Bool(value)), _) => Some(value.to_string()),
        (Some(PropValue::Int(value)), _) => Some(value.to_string()),
        (Some(PropValue::Number(value)), _) => Some(format!("{value:?}")),
        (Some(PropValue::Str(text)), Kind::Text) => Some(format!("RichText({})", quoted(text))),
        (Some(PropValue::Str(text)), _) => Some(quoted(text)),
        (Some(PropValue::Spans(spans)), Kind::Text) => {
            let items: Vec<_> = spans.iter().map(kotlin_span).collect();
            Some(format!("RichText(listOf({}))", items.join(", ")))
        }
        (Some(PropValue::Choice(index)), Kind::Choice(names)) => Some(format!(
            "{kind}.{}",
            camel(&names[usize::from(*index)], true)
        )),
        (Some(PropValue::Color(color)), _) => Some(kotlin_color(color)),
        (Some(PropValue::Length(Length::Auto)), _) => Some("LengthValue.Auto".to_owned()),
        (Some(PropValue::Length(Length::Fixed(value))), _) => {
            Some(format!("LengthValue.Fixed({value:?})"))
        }
        (Some(PropValue::Length(Length::Percent(value))), _) => {
            Some(format!("LengthValue.Percent({value:?})"))
        }
        (Some(PropValue::Length(Length::Space(space))), _) => {
            Some(format!("LengthValue.Named(Space.{space:?})"))
        }
        // The engine refuses a node without it, so this value never reaches the screen.
        (None, Kind::Str) if prop.required => Some("\"\"".to_owned()),
        (None, Kind::Text) if prop.required => Some("RichText(\"\")".to_owned()),
        // Nothing to write down here. The engine sends the value.
        _ => None,
    }
}

fn kotlin_color(color: &Color) -> String {
    match color {
        Color::Role(role, part) => {
            format!("ColorValue.Role(ColorRole.{role:?}, ColorPart.{part:?})")
        }
        Color::Literal(palette) => format!(
            "ColorValue.Literal(0x{:08X}.toInt(), 0x{:08X}.toInt(), 0x{:08X}.toInt(), 0x{:08X}.toInt())",
            palette.light, palette.dark, palette.light_contrast, palette.dark_contrast
        ),
    }
}

fn kotlin_span(span: &Span) -> String {
    let mut args = vec![format!("text = {}", quoted(&span.text))];
    if let Some(size) = span.size {
        args.push(format!("size = {size:?}"));
    }
    if let Some(weight) = span.weight {
        args.push(format!("weight = {weight}"));
    }
    if span.italic {
        args.push("italic = true".to_owned());
    }
    if let Some(color) = &span.color {
        args.push(format!("color = {}", kotlin_color(color)));
    }
    format!("TextSpan({})", args.join(", "))
}

fn kotlin_doc(out: &mut String, doc: &str) {
    let safe = doc.replace("/*", "/ *").replace("*/", "* /");
    let lines: Vec<_> = safe.lines().collect();
    match lines.as_slice() {
        [] => {}
        [only] => line!(out, "/** {only} */"),
        many => {
            line!(out, "/**");
            for part in many {
                if part.is_empty() {
                    line!(out, " *");
                } else {
                    line!(out, " * {part}");
                }
            }
            line!(out, " */");
        }
    }
}

fn quoted(text: &str) -> String {
    // Kotlin reads `$` inside a string as a template.
    json!(text).to_string().replace('$', "\\$")
}

fn kotlin_component(out: &mut String, component: &Component) {
    let (name, spec) = (&component.luau, &component.spec);
    let payloads = spec.events.iter().flat_map(|event| {
        let prefix = format!("{name}{}", camel(&event.name, true));
        event
            .payload
            .iter()
            .map(move |field| (prefix.clone(), field))
    });
    for (prefix, prop) in (spec.props.iter().map(|p| (name.clone(), p))).chain(payloads) {
        if let Kind::Choice(names) = &prop.kind {
            let names: Vec<_> = names.iter().map(|name| camel(name, true)).collect();
            let (kind, _) = kotlin_type(&prefix, prop);
            line!(out, "\npublic enum class {kind} {{ {} }}", names.join(", "));
        }
    }
    out.push('\n');
    kotlin_doc(out, &component.doc);
    if spec.props.is_empty() {
        line!(out, "public data object {name}Props");
    } else {
        line!(out, "public data class {name}Props(");
        for prop in &spec.props {
            let (kind, _) = kotlin_type(name, prop);
            let member = kotlin_name(&prop.name);
            match kotlin_default(&kind, prop) {
                Some(default) => line!(out, "    val {member}: {kind} = {default},"),
                None => line!(out, "    val {member}: {kind}? = null,"),
            }
        }
        line!(out, ")");
    }
    let initial = if spec.props.is_empty() { "" } else { "()" };
    line!(
        out,
        "\npublic object {name}Codec : ComponentCodec<{name}Props> {{"
    );
    line!(out, "    override val name: String = {:?}", spec.name);
    line!(
        out,
        "    override val version: String = \"{}\"",
        spec.version
    );
    line!(
        out,
        "    override val fingerprint: Long = {}L",
        spec.fingerprint
    );
    line!(
        out,
        "    override val initial: {name}Props = {name}Props{initial}"
    );
    for event in &spec.events {
        let constant = event.name.to_uppercase();
        line!(out, "    public const val {constant}: Int = {}", event.id.0);
    }
    for (function, value, unwrap) in [("set", ", value: PropValue", true), ("reset", "", false)] {
        line!(
            out,
            "\n    override fun {function}(props: {name}Props, id: Int{value}): {name}Props = when (id) {{"
        );
        for prop in &spec.props {
            let member = kotlin_name(&prop.name);
            let from = if unwrap {
                format!("value.{}", kotlin_type(name, prop).1)
            } else {
                format!("initial.{member}")
            };
            line!(
                out,
                "        {} -> props.copy({member} = {from})",
                prop.id.0
            );
        }
        line!(
            out,
            "        else -> throw UnknownPropException(name, id)\n    }}"
        );
    }
    for event in &spec.events {
        kotlin_event(out, name, event);
    }
    line!(out, "}}");
}

fn kotlin_event(out: &mut String, component: &str, event: &EventSpec) {
    let prefix = format!("{component}{}", camel(&event.name, true));
    let mut parameters = Vec::new();
    let mut values = Vec::new();
    for field in &event.payload {
        let (kind, _) = kotlin_type(&prefix, field);
        let member = kotlin_name(&field.name);
        let mark = if field.required { "" } else { "? = null" };
        parameters.push(format!("{member}: {kind}{mark}"));
        values.push(format!("{} to {member}", field.id.0));
    }
    let (function, constant) = (kotlin_name(&event.name), event.name.to_uppercase());
    let values = values
        .iter()
        .map(|value| format!(", {value}"))
        .collect::<String>();
    line!(
        out,
        "\n    public fun {function}({}): EventPayload = EventPayload.of({constant}{values})",
        parameters.join(", ")
    );
}

// Swift

pub fn emit_swift(plugin: &Plugin) -> String {
    let mut out = format!("// {MARK}. Do not edit by hand. Edit `schema/` instead.\n\n");
    out += "import Foundation\nimport PerigeeAPI\n";
    for component in &plugin.components {
        swift_component(&mut out, component);
    }
    let summary = format!("{}Components", pascal(plugin.short_name()));
    line!(out, "\npublic enum {summary} {{");
    line!(
        out,
        "    public static let pluginId: String = {}",
        swift_quoted(&plugin.id)
    );
    if plugin.components.is_empty() {
        line!(out, "    public static let all: [any ComponentCodec] = []");
    } else {
        line!(out, "    public static let all: [any ComponentCodec] = [");
        for component in &plugin.components {
            line!(out, "        {}Codec.shared,", component.luau);
        }
        line!(out, "    ]");
    }
    line!(out, "}}");
    out
}

/// A member, parameter, case, or method identifier in Swift.
fn swift_name(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "_",
        "Any",
        "Self",
        "as",
        "associatedtype",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "continue",
        "default",
        "defer",
        "deinit",
        "do",
        "else",
        "enum",
        "extension",
        "fallthrough",
        "false",
        "fileprivate",
        "for",
        "func",
        "guard",
        "if",
        "import",
        "in",
        "init",
        "inout",
        "internal",
        "is",
        "let",
        "nil",
        "open",
        "operator",
        "precedencegroup",
        "private",
        "protocol",
        "public",
        "repeat",
        "rethrows",
        "return",
        "self",
        "static",
        "struct",
        "subscript",
        "super",
        "switch",
        "throw",
        "throws",
        "true",
        "try",
        "typealias",
        "var",
        "where",
        "while",
    ];
    let name = camel(name, false);
    if KEYWORDS.contains(&name.as_str()) {
        format!("`{name}`")
    } else {
        name
    }
}

/// Parameter declaration and local variable name for Swift `init` / `func` parameters.
///
/// Using `_self` as the internal parameter name prevents a parameter labeled `` `self` `` from
/// shadowing `self` inside the body.
fn swift_param(name: &str) -> (String, String) {
    let label = swift_name(name);
    match camel(name, false).as_str() {
        "self" => (format!("{label} _self"), "_self".to_owned()),
        "Self" => (format!("{label} _Self"), "_Self".to_owned()),
        _ => (label.clone(), label),
    }
}

fn swift_type(prefix: &str, prop: &PropSpec) -> (String, String) {
    let plain = |kind: &str, call: &str| (kind.to_owned(), format!("{call}()"));
    match &prop.kind {
        Kind::Bool => plain("Bool", "boolValue"),
        Kind::Int { .. } => plain("Int32", "intValue"),
        Kind::Number { .. } => plain("Double", "numberValue"),
        Kind::Str => plain("String", "stringValue"),
        Kind::Text => plain("RichText", "textValue"),
        Kind::Color => plain("ColorValue", "colorValue"),
        Kind::Length { .. } => plain("LengthValue", "lengthValue"),
        Kind::Choice(_) => {
            let name = format!("{prefix}{}", camel(&prop.name, true));
            let call = format!("choiceValue({name}.allCases)");
            (name, call)
        }
        Kind::Handle { .. } => plain("HandleLease", "handleValue"),
        Kind::Scopes => unreachable!("a descriptor can't declare scopes"),
    }
}

fn swift_default(kind: &str, prop: &PropSpec) -> Option<String> {
    match (&prop.default, &prop.kind) {
        (Some(PropValue::Bool(value)), _) => Some(value.to_string()),
        (Some(PropValue::Int(value)), _) => Some(value.to_string()),
        (Some(PropValue::Number(value)), _) => Some(format!("{value:?}")),
        (Some(PropValue::Str(text)), Kind::Text) => {
            Some(format!("RichText({})", swift_quoted(text)))
        }
        (Some(PropValue::Str(text)), _) => Some(swift_quoted(text)),
        (Some(PropValue::Spans(spans)), Kind::Text) => {
            let items: Vec<_> = spans.iter().map(swift_span).collect();
            Some(format!("RichText(spans: [{}])", items.join(", ")))
        }
        (Some(PropValue::Choice(index)), Kind::Choice(names)) => Some(format!(
            "{kind}.{}",
            swift_name(&names[usize::from(*index)])
        )),
        (Some(PropValue::Color(color)), _) => Some(swift_color(color)),
        (Some(PropValue::Length(Length::Auto)), _) => Some("LengthValue.auto".to_owned()),
        (Some(PropValue::Length(Length::Fixed(value))), _) => {
            Some(format!("LengthValue.fixed({value:?})"))
        }
        (Some(PropValue::Length(Length::Percent(value))), _) => {
            Some(format!("LengthValue.percent({value:?})"))
        }
        (Some(PropValue::Length(Length::Space(space))), _) => {
            let name = match space {
                Space::Xs => "xs",
                Space::Sm => "sm",
                Space::Md => "md",
                Space::Lg => "lg",
                Space::Xl => "xl",
            };
            Some(format!("LengthValue.named(.{name})"))
        }
        (None, Kind::Str) if prop.required => Some("\"\"".to_owned()),
        (None, Kind::Text) if prop.required => Some("RichText(\"\")".to_owned()),
        _ => None,
    }
}

fn swift_color(color: &Color) -> String {
    match color {
        Color::Role(role, part) => {
            let role = match role {
                ColorRole::Surface => "surface",
                ColorRole::Accent => "accent",
                ColorRole::Critical => "critical",
                ColorRole::Secondary => "secondary",
                ColorRole::Tertiary => "tertiary",
                ColorRole::SurfaceLowest => "surface_lowest",
                ColorRole::SurfaceLow => "surface_low",
                ColorRole::SurfaceContainer => "surface_container",
                ColorRole::SurfaceHigh => "surface_high",
                ColorRole::SurfaceHighest => "surface_highest",
                ColorRole::Outline => "outline",
                ColorRole::AccentContainer => "accent_container",
                ColorRole::SecondaryContainer => "secondary_container",
                ColorRole::TertiaryContainer => "tertiary_container",
                ColorRole::SurfaceVariant => "surface_variant",
                ColorRole::OutlineVariant => "outline_variant",
            };
            let part = match part {
                ColorPart::Fill => "fill",
                ColorPart::Ink => "ink",
            };
            format!("ColorValue.role(.{role}, .{part})")
        }
        Color::Literal(palette) => format!(
            "ColorValue.literal(light: 0x{:08X}, dark: 0x{:08X}, lightContrast: 0x{:08X}, darkContrast: 0x{:08X})",
            palette.light, palette.dark, palette.light_contrast, palette.dark_contrast
        ),
    }
}

fn swift_span(span: &Span) -> String {
    let mut args = vec![format!("text: {}", swift_quoted(&span.text))];
    if let Some(size) = span.size {
        args.push(format!("size: {size:?}"));
    }
    if let Some(weight) = span.weight {
        args.push(format!("weight: {weight}"));
    }
    if span.italic {
        args.push("italic: true".to_owned());
    }
    if let Some(color) = &span.color {
        args.push(format!("color: {}", swift_color(color)));
    }
    format!("SpanValue({})", args.join(", "))
}

fn swift_doc(out: &mut String, indent: &str, doc: &str) {
    if doc.is_empty() {
        return;
    }
    for part in doc.lines() {
        if part.is_empty() {
            line!(out, "{indent}///");
        } else {
            line!(out, "{indent}/// {part}");
        }
    }
}

fn swift_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => {
                write!(out, "\\u{{{:X}}}", c as u32).expect("write to a string");
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn swift_event_value(kind: &Kind, expr: &str) -> String {
    match kind {
        Kind::Bool => format!(".bool({expr})"),
        Kind::Int { .. } => format!(".whole({expr})"),
        Kind::Number { .. } => format!(".number({expr})"),
        Kind::Str => format!(".string({expr})"),
        Kind::Text => format!(".spans({expr}.spans)"),
        Kind::Color => format!(".color({expr})"),
        Kind::Length { .. } => format!(".length({expr})"),
        Kind::Choice(_) => format!(".choice({expr}.rawValue)"),
        Kind::Handle { .. } => unreachable!("event payloads cannot be handles"),
        Kind::Scopes => unreachable!("a descriptor can't declare scopes"),
    }
}

fn swift_component(out: &mut String, component: &Component) {
    let (name, spec) = (&component.luau, &component.spec);
    let payloads = spec.events.iter().flat_map(|event| {
        let prefix = format!("{name}{}", camel(&event.name, true));
        event
            .payload
            .iter()
            .map(move |field| (prefix.clone(), field))
    });
    for (prefix, prop) in (spec.props.iter().map(|p| (name.clone(), p))).chain(payloads) {
        if let Kind::Choice(names) = &prop.kind {
            let (kind, _) = swift_type(&prefix, prop);
            line!(
                out,
                "\npublic enum {kind}: UInt16, CaseIterable, Equatable, Hashable, Sendable {{"
            );
            for (index, choice) in names.iter().enumerate() {
                line!(out, "    case {} = {index}", swift_name(choice));
            }
            line!(out, "}}");
        }
    }
    if !spec.events.is_empty() {
        line!(out, "\npublic enum {name}Events {{");
        for event in &spec.events {
            if let Some(doc) = component.docs.get(event.name.as_ref()) {
                swift_doc(out, "    ", doc);
            }
            line!(
                out,
                "    public static let {}: UInt8 = {}",
                swift_name(&event.name),
                event.id.0
            );
        }
        line!(out, "}}");
    }
    out.push('\n');
    swift_doc(out, "", &component.doc);
    line!(
        out,
        "public struct {name}Props: Equatable, Hashable, Sendable {{"
    );
    if spec.props.is_empty() {
        line!(out, "    public init() {{}}");
    } else {
        for prop in &spec.props {
            if let Some(doc) = component.docs.get(prop.name.as_ref()) {
                swift_doc(out, "    ", doc);
            }
            let (kind, _) = swift_type(name, prop);
            let member = swift_name(&prop.name);
            let optional = if swift_default(&kind, prop).is_some() {
                ""
            } else {
                "?"
            };
            line!(out, "    public var {member}: {kind}{optional}");
        }
        line!(out, "\n    public init(");
        for (index, prop) in spec.props.iter().enumerate() {
            let (kind, _) = swift_type(name, prop);
            let (param_decl, _) = swift_param(&prop.name);
            let comma = if index + 1 == spec.props.len() {
                ""
            } else {
                ","
            };
            match swift_default(&kind, prop) {
                Some(default) => {
                    line!(out, "        {param_decl}: {kind} = {default}{comma}");
                }
                None => {
                    line!(out, "        {param_decl}: {kind}? = nil{comma}");
                }
            }
        }
        line!(out, "    ) {{");
        for prop in &spec.props {
            let member = swift_name(&prop.name);
            let (_, local) = swift_param(&prop.name);
            line!(out, "        self.{member} = {local}");
        }
        line!(out, "    }}");
    }
    line!(out, "}}");

    line!(out, "\npublic struct {name}Codec: ComponentCodec {{");
    line!(out, "    public static let shared = {name}Codec()\n");
    line!(
        out,
        "    public let name: String = {}",
        swift_quoted(&spec.name)
    );
    line!(
        out,
        "    public let version: String = {}",
        swift_quoted(&spec.version.to_string())
    );
    line!(
        out,
        "    public let fingerprint: UInt64 = {}",
        spec.fingerprint
    );
    line!(out, "    public let initial: {name}Props = {name}Props()\n");
    line!(out, "    public init() {{}}\n");

    line!(
        out,
        "    public func set(_ props: {name}Props, id: UInt16, value: PropValue) throws -> {name}Props {{"
    );
    if spec.props.is_empty() {
        line!(
            out,
            "        throw SchemaError.unknownProp(component: name, id: id)"
        );
    } else {
        line!(out, "        var copy = props");
        line!(out, "        switch id {{");
        for prop in &spec.props {
            let member = swift_name(&prop.name);
            let (_, unwrap) = swift_type(name, prop);
            line!(
                out,
                "        case {}: copy.{member} = try value.{unwrap}",
                prop.id.0
            );
        }
        line!(
            out,
            "        default: throw SchemaError.unknownProp(component: name, id: id)"
        );
        line!(out, "        }}");
        line!(out, "        return copy");
    }
    line!(out, "    }}\n");

    line!(
        out,
        "    public func reset(_ props: {name}Props, id: UInt16) throws -> {name}Props {{"
    );
    if spec.props.is_empty() {
        line!(
            out,
            "        throw SchemaError.unknownProp(component: name, id: id)"
        );
    } else {
        line!(out, "        var copy = props");
        line!(out, "        switch id {{");
        for prop in &spec.props {
            let member = swift_name(&prop.name);
            line!(
                out,
                "        case {}: copy.{member} = initial.{member}",
                prop.id.0
            );
        }
        line!(
            out,
            "        default: throw SchemaError.unknownProp(component: name, id: id)"
        );
        line!(out, "        }}");
        line!(out, "        return copy");
    }
    line!(out, "    }}");

    for event in &spec.events {
        swift_event(out, name, event);
    }
    line!(out, "}}");
}

fn swift_event(out: &mut String, component: &str, event: &EventSpec) {
    let prefix = format!("{component}{}", camel(&event.name, true));
    let mut parameters = Vec::new();
    let mut required_entries = Vec::new();
    let mut optional_entries = Vec::new();
    for field in &event.payload {
        let (kind, _) = swift_type(&prefix, field);
        let (param_decl, local) = swift_param(&field.name);
        if field.required {
            parameters.push(format!("{param_decl}: {kind}"));
            required_entries.push((field.id.0, swift_event_value(&field.kind, &local)));
        } else {
            parameters.push(format!("{param_decl}: {kind}? = nil"));
            optional_entries.push((field.id.0, local, swift_event_value(&field.kind, "_value")));
        }
    }
    let method = swift_name(&event.name);
    let event_ref = format!("{component}Events.{method}");
    line!(
        out,
        "\n    public static func {method}({}) -> EventPayload {{",
        parameters.join(", ")
    );
    if event.payload.is_empty() {
        line!(out, "        EventPayload.unchecked(event: {event_ref})");
    } else if optional_entries.is_empty() {
        line!(
            out,
            "        EventPayload.unchecked(event: {event_ref}, fields: ["
        );
        for (id, value) in required_entries {
            line!(out, "            {id}: {value},");
        }
        line!(out, "        ])");
    } else {
        if required_entries.is_empty() {
            line!(out, "        var _fields: PropSet = [:]");
        } else {
            line!(out, "        var _fields: PropSet = [");
            for (id, value) in required_entries {
                line!(out, "            {id}: {value},");
            }
            line!(out, "        ]");
        }
        for (id, local, value) in optional_entries {
            line!(
                out,
                "        if let _value = {local} {{ _fields[{id}] = {value} }}"
            );
        }
        line!(
            out,
            "        return EventPayload.unchecked(event: {event_ref}, fields: _fields)"
        );
    }
    line!(out, "    }}");
}

// Fixtures

/// One provider that fits each component, and one for each way that it can fail to fit.
pub fn provider_fixtures(plugin: &Plugin) -> String {
    // Every renderer of the plugin has these. A component can name fewer platforms.
    let shared = |component: &&Component| {
        component.platforms.is_empty() || component.platforms == plugin.platforms
    };
    let cases = plugin.components.iter().filter(shared).map(|component| {
        let spec = &component.spec;
        let variants = spec.variants.as_ref().and_then(|variants| {
            let Kind::Choice(names) = &spec.prop(variants.prop)?.kind else {
                return None;
            };
            Some((variants, names))
        });
        let provider = |fingerprint: u64, behaviors: &[_], names: &[_]| {
            json!({
                "id": format!("{}-fixture", spec.name),
                "design": "@fixture/design",
                "component": spec.name,
                "fingerprint": format!("{fingerprint:016x}"),
                "behaviors": behaviors,
                "variants": names,
            })
        };
        let names = variants.map_or(&[][..], |(_, names)| names);
        let mut refused = vec![json!({
            "why": "fingerprint",
            "provider": provider(spec.fingerprint ^ 1, &spec.behaviors, names),
        })];
        for (index, behavior) in spec.behaviors.iter().enumerate() {
            let mut fewer = spec.behaviors.clone();
            fewer.remove(index);
            refused.push(json!({
                "why": format!("behavior {behavior}"),
                "provider": provider(spec.fingerprint, &fewer, names),
            }));
        }
        let mut accepted = vec![provider(spec.fingerprint, &spec.behaviors, names)];
        for (index, name) in names.iter().enumerate() {
            let mut fewer = names.to_vec();
            fewer.remove(index);
            let provider = provider(spec.fingerprint, &spec.behaviors, &fewer);
            let declared = variants.is_some_and(|(v, _)| v.fallbacks.iter().any(|f| f.0 == *name));
            if declared {
                accepted.push(provider);
            } else {
                refused.push(json!({ "why": format!("variant {name}"), "provider": provider }));
            }
        }
        json!({ "component": spec.name, "accepted": accepted, "refused": refused })
    });
    let cases: Vec<_> = cases.collect();
    pretty(&json!({ "note": format!("{MARK}."), "cases": cases }))
}

pub fn pretty(value: &serde_json::Value) -> String {
    serde_json::to_string_pretty(value).expect("plain JSON") + "\n"
}

// Modules (Rust & Luau)

fn rust_ident(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "gen", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
        "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "if", "impl", "in",
        "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
        "return", "static", "struct", "trait", "true", "try", "type", "typeof", "unsafe",
        "unsized", "use", "virtual", "where", "while", "yield",
    ];
    if KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_owned()
    }
}

fn rust_module_ident(module: &Module) -> String {
    rust_ident(&module.short_name().replace('-', "_"))
}

fn rust_schema(out: &mut String, name: &str, kind: &ModuleType) -> String {
    match kind {
        ModuleType::Null => "()".into(),
        ModuleType::Bool => "bool".into(),
        ModuleType::Int => "i64".into(),
        ModuleType::Number => "f64".into(),
        ModuleType::String => "String".into(),
        ModuleType::Bytes => "Vec<u8>".into(),
        ModuleType::Any => "Value".into(),
        ModuleType::Handle { .. } => "HandleRef".into(),
        ModuleType::Optional(inner) => format!("Option<{}>", rust_schema(out, name, inner)),
        ModuleType::List(inner) => format!("Vec<{}>", rust_schema(out, name, inner)),
        ModuleType::Map(inner) => format!("BTreeMap<String, {}>", rust_schema(out, name, inner)),
        ModuleType::Choice(items) => {
            line!(
                out,
                "    #[derive(Clone, Debug, PartialEq)]\n    pub enum {name} {{"
            );
            for item in items {
                line!(out, "        {},", pascal(item));
            }
            line!(out, "    }}\n    impl ModuleValue for {name} {{");
            line!(
                out,
                "        fn from_module_value(value: Value) -> Result<Self, ModuleFault> {{"
            );
            line!(
                out,
                "            match String::from_module_value(value)?.as_str() {{"
            );
            for item in items {
                line!(
                    out,
                    "                {item:?} => Ok(Self::{}),",
                    pascal(item)
                );
            }
            line!(
                out,
                "                _ => Err(invalid()),\n            }}\n        }}"
            );
            line!(
                out,
                "        fn into_module_value(self) -> Result<Value, ModuleFault> {{"
            );
            line!(out, "            Ok(Value::Str(match self {{");
            for item in items {
                line!(out, "                Self::{} => {item:?},", pascal(item));
            }
            line!(out, "            }}.to_owned()))\n        }}\n    }}");
            name.into()
        }
        ModuleType::Record(fields) => {
            rust_record(out, name, fields);
            name.into()
        }
    }
}

fn contains_handle_non_record(kind: &ModuleType) -> bool {
    match kind {
        ModuleType::Handle { .. } => true,
        ModuleType::Optional(inner) | ModuleType::List(inner) | ModuleType::Map(inner) => {
            contains_handle_non_record(inner)
        }
        ModuleType::Null
        | ModuleType::Bool
        | ModuleType::Int
        | ModuleType::Number
        | ModuleType::String
        | ModuleType::Bytes
        | ModuleType::Any
        | ModuleType::Choice(_)
        | ModuleType::Record(_) => false,
    }
}

fn unwrap_optional(mut kind: &ModuleType) -> &ModuleType {
    while let ModuleType::Optional(inner) = kind {
        kind = inner;
    }
    kind
}

fn rust_decode_expr(kind: &ModuleType, expr: &str) -> String {
    if !contains_handle_non_record(kind) {
        return format!("ModuleValue::from_module_value({expr})?");
    }
    match kind {
        ModuleType::Handle { provider, resource } => {
            format!("decode_handle({expr}, handle_kind_hash({provider:?}, {resource:?}))?")
        }
        ModuleType::Optional(inner) => {
            let decoded = rust_decode_expr(inner, "value");
            format!("match {expr} {{ Value::Null => None, value => Some({decoded}) }}")
        }
        ModuleType::List(inner) => {
            let decoded = rust_decode_expr(inner, "item");
            format!(
                "match {expr} {{ Value::List(items) => items.into_iter().map(|item| Ok({decoded})).collect::<Result<Vec<_>, ModuleFault>>()?, Value::Record(map) if map.is_empty() => Vec::new(), _ => Err(invalid())? }}"
            )
        }
        ModuleType::Map(inner) => {
            let decoded = rust_decode_expr(inner, "v");
            format!(
                "match {expr} {{ Value::Record(fields) => fields.into_iter().map(|(k, v)| Ok((k, {decoded}))).collect::<Result<BTreeMap<_, _>, ModuleFault>>()?, _ => Err(invalid())? }}"
            )
        }
        _ => format!("ModuleValue::from_module_value({expr})?"),
    }
}

fn rust_encode_expr(kind: &ModuleType, expr: &str) -> String {
    if !contains_handle_non_record(kind) {
        return format!("{expr}.into_module_value()?");
    }
    match kind {
        ModuleType::Handle { provider, resource } => {
            format!("encode_handle({expr}, handle_kind_hash({provider:?}, {resource:?}))?")
        }
        ModuleType::Optional(inner) => {
            let encoded = rust_encode_expr(inner, "value");
            format!("match {expr} {{ None => Value::Null, Some(value) => {encoded} }}")
        }
        ModuleType::List(inner) => {
            let encoded = rust_encode_expr(inner, "item");
            format!(
                "Value::List({expr}.into_iter().map(|item| Ok({encoded})).collect::<Result<Vec<_>, ModuleFault>>()?)"
            )
        }
        ModuleType::Map(inner) => {
            let encoded = rust_encode_expr(inner, "v");
            format!(
                "Value::Record({expr}.into_iter().map(|(k, v)| Ok((k, {encoded}))).collect::<Result<BTreeMap<_, _>, ModuleFault>>()?)"
            )
        }
        _ => format!("{expr}.into_module_value()?"),
    }
}

fn rust_record(out: &mut String, name: &str, fields: &[ModuleField]) {
    let mut members = String::new();
    for field in fields {
        let child = format!("{name}{}", pascal(&field.name));
        let ty = rust_schema(out, &child, &field.kind);
        let ty = if field.required || matches!(field.kind, ModuleType::Optional(_)) {
            ty
        } else {
            format!("Option<{ty}>")
        };
        line!(members, "        pub {}: {ty},", rust_ident(&field.name));
    }
    line!(
        out,
        "    #[derive(Clone, Debug, PartialEq)]\n    pub struct {name} {{\n{members}    }}"
    );
    line!(out, "    impl ModuleValue for {name} {{");
    line!(
        out,
        "        fn from_module_value(value: Value) -> Result<Self, ModuleFault> {{"
    );
    let mutable = if fields.is_empty() { "" } else { "mut " };
    let all_optional = !fields.is_empty() && fields.iter().all(|field| !field.required);
    if all_optional {
        line!(
            out,
            "            let {mutable}fields = match value {{\n                Value::Record(fields) => fields,\n                Value::Null => BTreeMap::new(),\n                _ => return Err(invalid()),\n            }};"
        );
    } else {
        line!(
            out,
            "            let Value::Record({mutable}fields) = value else {{ return Err(invalid()) }};"
        );
    }
    line!(out, "            let result = Self {{");
    for field in fields {
        let key = &field.name;
        let fallback = if field.required {
            "ok_or_else(invalid)?"
        } else {
            "unwrap_or(Value::Null)"
        };
        let raw = format!("fields.remove({key:?}).{fallback}");
        let effective = if field.required || matches!(field.kind, ModuleType::Optional(_)) {
            field.kind.clone()
        } else {
            ModuleType::Optional(Box::new(field.kind.clone()))
        };
        let decoded = rust_decode_expr(&effective, &raw);
        line!(out, "                {}: {decoded},", rust_ident(key));
    }
    line!(out, "            }};");
    line!(
        out,
        "            if !fields.is_empty() {{ return Err(invalid()) }}"
    );
    line!(out, "            Ok(result)\n        }}");
    line!(
        out,
        "        fn into_module_value(self) -> Result<Value, ModuleFault> {{"
    );
    line!(out, "            let {mutable}fields = BTreeMap::new();");
    for field in fields {
        let key = &field.name;
        let ident = rust_ident(key);
        if field.required {
            let encoded = rust_encode_expr(&field.kind, &format!("self.{ident}"));
            line!(
                out,
                "            fields.insert({key:?}.to_owned(), {encoded});"
            );
        } else {
            let inner = unwrap_optional(&field.kind);
            let encoded = rust_encode_expr(inner, "value");
            line!(
                out,
                "            if let Some(value) = self.{ident} {{ fields.insert({key:?}.to_owned(), {encoded}); }}"
            );
        }
    }
    line!(
        out,
        "            Ok(Value::Record(fields))\n        }}\n    }}"
    );
}

fn rust_operation_types(out: &mut String, op: &ModuleOp) {
    let name = pascal(&op.spec.name);
    if op.args.is_empty() {
        line!(out, "    pub type {name}Args = ();");
    } else {
        rust_record(out, &format!("{name}Args"), &op.args);
    }
    let result = format!("{name}Result");
    let kind = op.result.as_ref().unwrap_or(&ModuleType::Null);
    if matches!(kind, ModuleType::Choice(_) | ModuleType::Record(_)) {
        rust_schema(out, &result, kind);
    } else if op.spec.mode != OpMode::Sync && contains_handle_non_record(kind) {
        rust_handle_reply(out, &result, kind);
    } else {
        let ty = rust_schema(out, &format!("{result}Item"), kind);
        line!(out, "    pub type {result} = {ty};");
    }
}

/// Async and stream values are encoded after the adapter returns, when only their type still knows
/// the operation. A type of its own lets it check the resource kind, as sync results do.
fn rust_handle_reply(out: &mut String, name: &str, kind: &ModuleType) {
    let ty = rust_schema(out, &format!("{name}Item"), kind);
    let decoded = rust_decode_expr(kind, "value");
    let encoded = rust_encode_expr(kind, "self.0");
    line!(
        out,
        "    #[derive(Clone, Debug, PartialEq)]\n    pub struct {name}(pub {ty});"
    );
    line!(out, "    impl ModuleValue for {name} {{");
    line!(
        out,
        "        fn from_module_value(value: Value) -> Result<Self, ModuleFault> {{\n            Ok(Self({decoded}))\n        }}"
    );
    line!(
        out,
        "        fn into_module_value(self) -> Result<Value, ModuleFault> {{\n            Ok({encoded})\n        }}\n    }}"
    );
}

pub fn rust_modules(plugin: &Plugin) -> String {
    let mut out = format!("//! {MARK}. Edit `schema/` instead.\n\n");
    out += "#![allow(dead_code, unused_imports)]\n\n";
    out += "use perigee_sdk::{Call, Module, PendingWork, Reply, Subscription};\n";
    out += "use perigee_types::schema::Platform;\n";
    out += "use perigee_types::{\n";
    out += "    ModuleFault, ModuleLimits, ModuleOpSpec, ModuleSpec, OpId, OpMode, SessionGen, StreamMode,\n";
    out += "    Value, Version,\n";
    out += "};\n\n";
    out += include_str!("module_adapter.rs.in");
    out += "/// Every module descriptor of this plugin.\n";
    out += "pub fn modules() -> Vec<ModuleSpec> {\n    vec![";
    let calls: Vec<_> = plugin
        .modules
        .iter()
        .map(|module| format!("spec_{}()", module.short_name().replace('-', "_")))
        .collect();
    out += &calls.join(", ");
    out += "]\n}\n";
    for module in &plugin.modules {
        rust_module(&mut out, module);
    }
    out
}

fn rust_module(out: &mut String, module: &Module) {
    let spec = &module.spec;
    let mod_ident = rust_module_ident(module);
    let spec_ident = module.short_name().replace('-', "_");
    let type_name = pascal(module.short_name());
    let script = format!("../luau/{}.luau", module.short_name());

    out.push('\n');
    line!(out, "pub fn spec_{spec_ident}() -> ModuleSpec {{");
    line!(out, "    {mod_ident}::spec()");
    line!(out, "}}");

    out.push('\n');
    rust_doc(out, &spec.doc);
    line!(out, "pub mod {mod_ident} {{");
    line!(out, "    use super::*;\n");
    line!(out, "    pub const NAME: &str = {:?};", spec.name);
    line!(
        out,
        "    pub const SCRIPT: &str = include_str!({script:?});"
    );
    for op in &module.ops {
        let upper = op.spec.name.to_uppercase();
        line!(
            out,
            "    pub const OP_{upper}: OpId = OpId({});",
            op.spec.id.0
        );
    }
    for op in &module.ops {
        rust_operation_types(out, op);
    }
    line!(out, "\n    pub fn spec() -> ModuleSpec {{");
    line!(out, "        ModuleSpec {{");
    line!(out, "            name: NAME.into(),");
    line!(
        out,
        "            version: Version::new({}, {}),",
        spec.version.major,
        spec.version.minor
    );
    line!(out, "            doc: {:?}.into(),", spec.doc);
    let platforms: Vec<_> = spec
        .platforms
        .iter()
        .map(|p| format!("Platform::{p:?}"))
        .collect();
    line!(
        out,
        "            platforms: vec![{}],",
        platforms.join(", ")
    );
    let grants: Vec<_> = spec
        .grants
        .iter()
        .map(|g| format!("{g:?}.into()"))
        .collect();
    line!(out, "            grants: vec![{}],", grants.join(", "));
    line!(out, "            ops: vec![");
    for op in &module.ops {
        let mode = match op.spec.mode {
            OpMode::Sync => "OpMode::Sync",
            OpMode::Async => "OpMode::Async",
            OpMode::Stream(StreamMode::State) => "OpMode::Stream(StreamMode::State)",
            OpMode::Stream(StreamMode::Ordered) => "OpMode::Stream(StreamMode::Ordered)",
        };
        let mut expr = format!(
            "ModuleOpSpec::new({}, {:?}, {mode})",
            op.spec.id.0, op.spec.name
        );
        if !op.spec.doc.is_empty() {
            write!(expr, ".doc({:?})", op.spec.doc).expect("write to a string");
        }
        for grant in &op.spec.grants {
            write!(expr, ".grant({grant:?})").expect("write to a string");
        }
        if let Some(timeout_ms) = op.spec.timeout_ms {
            write!(expr, ".timeout_ms({timeout_ms})").expect("write to a string");
        }
        if let Some(receiver) = &op.spec.receiver {
            write!(
                expr,
                ".receiver({:?}, {:?})",
                receiver.arg, receiver.resource
            )
            .expect("write to a string");
        }
        line!(out, "                {expr},");
    }
    line!(out, "            ],");
    line!(out, "            limits: ModuleLimits {{");
    line!(
        out,
        "                max_arg_bytes: {},",
        spec.limits.max_arg_bytes
    );
    line!(
        out,
        "                max_result_bytes: {},",
        spec.limits.max_result_bytes
    );
    line!(
        out,
        "                max_queue_items: {},",
        spec.limits.max_queue_items
    );
    line!(
        out,
        "                max_queue_bytes: {},",
        spec.limits.max_queue_bytes
    );
    line!(
        out,
        "                default_timeout_ms: {},",
        spec.limits.default_timeout_ms
    );
    line!(out, "            }},");
    line!(out, "        }}");
    line!(out, "    }}");
    line!(out, "}}");

    out.push('\n');
    rust_doc(out, &spec.doc);
    line!(out, "pub trait {type_name}Module {{");
    for op in &module.ops {
        if !op.spec.doc.is_empty() {
            for part in op.spec.doc.lines() {
                if part.is_empty() {
                    line!(out, "    ///");
                } else {
                    line!(out, "    /// {part}");
                }
            }
        }
        let method = rust_ident(&op.spec.name);
        let name = pascal(&op.spec.name);
        let result = format!("{mod_ident}::{name}Result");
        let ret = match op.spec.mode {
            OpMode::Sync => result,
            OpMode::Async => format!("Pending<{result}>"),
            OpMode::Stream(_) => format!("Stream<{result}>"),
        };
        line!(
            out,
            "    fn {method}(&mut self, cx: &mut Call<'_>, args: {mod_ident}::{name}Args) -> Result<{ret}, ModuleFault>;"
        );
    }
    line!(
        out,
        "\n    fn on_session_change(&mut self, _session: SessionGen) {{}}"
    );
    line!(out, "}}");

    out.push('\n');
    line!(out, "pub struct {type_name}Adapter<T>(pub T);");
    out.push('\n');
    line!(
        out,
        "impl<T: {type_name}Module> Module for {type_name}Adapter<T> {{"
    );
    if module.ops.is_empty() {
        line!(
            out,
            "    fn call(&mut self, _cx: &mut Call<'_>, _op: OpId, _args: Value) -> Result<Reply, ModuleFault> {{"
        );
        line!(
            out,
            "        Err(ModuleFault::invalid_argument(\"unknown op\"))"
        );
        line!(out, "    }}");
    } else {
        line!(
            out,
            "    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {{"
        );
        line!(out, "        let (expected, reply) = match op {{");
        for op in &module.ops {
            let upper = op.spec.name.to_uppercase();
            let method = rust_ident(&op.spec.name);
            let (expected, wrapped) = match op.spec.mode {
                OpMode::Sync => {
                    let result_kind = op.result.as_ref().unwrap_or(&ModuleType::Null);
                    let expr = if contains_handle_non_record(result_kind) {
                        let encoded = rust_encode_expr(result_kind, "value");
                        format!(
                            "{{ let value = self.0.{method}(cx, ModuleValue::from_module_value(args)?)?; Reply::Ready({encoded}) }}"
                        )
                    } else {
                        format!(
                            "Reply::Ready(self.0.{method}(cx, ModuleValue::from_module_value(args)?)?.into_module_value()?)"
                        )
                    };
                    ("OpMode::Sync", expr)
                }
                OpMode::Async => (
                    "OpMode::Async",
                    format!(
                        "Reply::Pending(self.0.{method}(cx, ModuleValue::from_module_value(args)?)?.0)"
                    ),
                ),
                OpMode::Stream(StreamMode::State) => (
                    "OpMode::Stream(StreamMode::State)",
                    format!(
                        "Reply::Stream(self.0.{method}(cx, ModuleValue::from_module_value(args)?)?.0)"
                    ),
                ),
                OpMode::Stream(StreamMode::Ordered) => (
                    "OpMode::Stream(StreamMode::Ordered)",
                    format!(
                        "Reply::Stream(self.0.{method}(cx, ModuleValue::from_module_value(args)?)?.0)"
                    ),
                ),
            };
            line!(
                out,
                "            {mod_ident}::OP_{upper} => ({expected}, {wrapped}),"
            );
        }
        line!(
            out,
            "            _ => return Err(ModuleFault::invalid_argument(\"unknown op\")),"
        );
        line!(out, "        }};");
        line!(out, "        if !reply.matches_mode(expected) {{");
        line!(
            out,
            "            return Err(ModuleFault::internal(\"reply mode mismatch\"));"
        );
        line!(out, "        }}");
        line!(out, "        Ok(reply)");
        line!(out, "    }}");
    }
    line!(
        out,
        "\n    fn on_session_change(&mut self, session: SessionGen) {{"
    );
    line!(out, "        self.0.on_session_change(session);");
    line!(out, "    }}");
    line!(out, "}}");
}

fn collect_module_handles(kind: &ModuleType, out: &mut BTreeSet<(String, String)>) {
    match kind {
        ModuleType::Handle { provider, resource } => {
            out.insert((provider.clone(), resource.clone()));
        }
        ModuleType::List(inner) | ModuleType::Map(inner) | ModuleType::Optional(inner) => {
            collect_module_handles(inner, out);
        }
        ModuleType::Record(fields) => {
            for field in fields {
                collect_module_handles(&field.kind, out);
            }
        }
        ModuleType::Null
        | ModuleType::Bool
        | ModuleType::Int
        | ModuleType::Number
        | ModuleType::String
        | ModuleType::Bytes
        | ModuleType::Any
        | ModuleType::Choice(_) => {}
    }
}

pub fn luau_module(module: &Module) -> String {
    let mut handles = BTreeSet::new();
    for op in &module.ops {
        for field in &op.args {
            collect_module_handles(&field.kind, &mut handles);
        }
        if let Some(result) = &op.result {
            collect_module_handles(result, &mut handles);
        }
    }
    let aliases = luau_handle_aliases(handles);

    let mut out = format!("--!strict\n-- {MARK}. Edit `schema/` instead.\n\n");
    out += "local std = require(\"@perigee/std\")\n\n";
    out += "export type Fault = std.Fault\n";
    out += "export type Pending<T> = std.Pending<T>\n";
    out += "export type StateStream<T> = std.StateStream<T>\n";
    out += "export type OrderedOptions = std.OrderedOptions\n";
    out += "export type OrderedStream = std.OrderedStream\n";
    let accepted = emit_luau_module_handles(&mut out, module, &aliases);

    for op in &module.ops {
        let op_pascal = pascal(&op.spec.name);
        if !op.args.is_empty() {
            line!(out, "\nexport type {op_pascal}Args = {{");
            emit_luau_args(&mut out, op.args.iter(), &aliases, &accepted);
            line!(out, "}}");
        }
        if op.spec.receiver.is_some() && method_args(op).next().is_some() {
            line!(out, "\nexport type {op_pascal}MethodArgs = {{");
            emit_luau_args(&mut out, method_args(op), &aliases, &accepted);
            line!(out, "}}");
        }
        let result_type = op
            .result
            .as_ref()
            .map_or_else(|| "nil".to_owned(), |kind| luau_module_type(kind, &aliases));
        line!(out, "\nexport type {op_pascal}Result = {result_type}");
    }

    let type_name = pascal(module.short_name());
    out.push('\n');
    luau_doc(&mut out, "", &module.spec.doc);
    line!(out, "export type {type_name} = {{");
    for op in &module.ops {
        if !op.spec.doc.is_empty() {
            luau_doc(&mut out, "\t", &op.spec.doc);
        }
        if let Some(example) = &op.example
            && !example.is_empty()
        {
            luau_doc(&mut out, "\t", &format!("Example: {example}"));
        }
        line!(out, "\tread {}: {},", op.spec.name, luau_op_signature(op));
    }
    line!(out, "}}");

    let mod_name = &module.spec.name;
    line!(out, "\nlocal client: {type_name} = {{");
    for op in &module.ops {
        let op_pascal = pascal(&op.spec.name);
        let id = op.spec.id.0;
        let args_param = luau_args_param(op);
        let all_optional_args = !op.args.is_empty() && op.args.iter().all(|field| !field.required);
        let pass_args = if op.args.is_empty() {
            "nil"
        } else if all_optional_args {
            "args or {}"
        } else {
            "args"
        };
        match op.spec.mode {
            OpMode::Sync => {
                let params = args_param.unwrap_or_default();
                line!(
                    out,
                    "\t{} = function({params}): {op_pascal}Result",
                    op.spec.name
                );
                line!(
                    out,
                    "\t\treturn std.call_sync({mod_name:?}, {id}, {pass_args})"
                );
                line!(out, "\tend,");
            }
            OpMode::Async => {
                let params = args_param.unwrap_or_default();
                line!(
                    out,
                    "\t{} = function({params}): Pending<{op_pascal}Result>",
                    op.spec.name
                );
                line!(
                    out,
                    "\t\treturn std.call_async({mod_name:?}, {id}, {pass_args}) :: any"
                );
                line!(out, "\tend,");
            }
            OpMode::Stream(StreamMode::State) => {
                let params = args_param.unwrap_or_default();
                line!(
                    out,
                    "\t{} = function({params}): StateStream<{op_pascal}Result>",
                    op.spec.name
                );
                line!(
                    out,
                    "\t\treturn std.subscribe_state({mod_name:?}, {id}, {pass_args})"
                );
                line!(out, "\tend,");
            }
            OpMode::Stream(StreamMode::Ordered) => {
                let tail =
                    format!("on_item: (item: {op_pascal}Result) -> (), options: OrderedOptions?");
                let params = match args_param {
                    Some(args) => format!("{args}, {tail}"),
                    None => tail,
                };
                line!(
                    out,
                    "\t{} = function({params}): OrderedStream",
                    op.spec.name
                );
                line!(
                    out,
                    "\t\treturn std.subscribe_ordered({mod_name:?}, {id}, {pass_args}, on_item, options)"
                );
                line!(out, "\tend,");
            }
        }
    }
    line!(out, "}}\n");
    out += "return table.freeze(client)\n";
    out
}

/// The handle types of a module. A kind with methods gets a second type without them, for
/// arguments: a component or another module hands out the same handle and doesn't know them.
/// Returns what arguments accept.
fn emit_luau_module_handles(
    out: &mut String,
    module: &Module,
    aliases: &BTreeMap<(String, String), String>,
) -> BTreeMap<(String, String), String> {
    let mut accepted = aliases.clone();
    let mut plain = BTreeMap::new();
    let mut rich = Vec::new();
    for (kind, alias) in aliases {
        let methods: Vec<_> = (module.ops.iter())
            .filter(|op| {
                kind.0 == *module.spec.name
                    && (op.spec.receiver.as_ref())
                        .is_some_and(|receiver| receiver.resource == kind.1)
            })
            .collect();
        if methods.is_empty() {
            plain.insert(kind.clone(), alias.clone());
            continue;
        }
        let mut name = format!("{alias}_ref");
        while aliases.values().any(|other| *other == name) {
            name.push('_');
        }
        plain.insert(kind.clone(), name.clone());
        accepted.insert(kind.clone(), name);
        rich.push((kind, alias, methods));
    }
    emit_luau_handle_aliases(out, &plain);
    for ((provider, resource), alias, methods) in rich {
        let brand = format!("{provider}:{resource}");
        line!(out, "\nexport type {alias} = {{");
        line!(out, "\tread __perigee_handle_kind: {brand:?},");
        for op in methods {
            if !op.spec.doc.is_empty() {
                luau_doc(out, "\t", &op.spec.doc);
            }
            line!(
                out,
                "\tread {}: {},",
                op.spec.name,
                luau_method_signature(op, alias)
            );
        }
        line!(out, "}}");
    }
    accepted
}

/// What a method takes besides its handle.
fn method_args(op: &ModuleOp) -> impl Iterator<Item = &ModuleField> {
    let receiver = op.spec.receiver.as_ref();
    (op.args.iter()).filter(move |field| receiver.is_none_or(|it| it.arg != field.name))
}

fn emit_luau_args<'a>(
    out: &mut String,
    fields: impl Iterator<Item = &'a ModuleField>,
    aliases: &BTreeMap<(String, String), String>,
    accepted: &BTreeMap<(String, String), String>,
) {
    for field in fields {
        if !field.doc.is_empty() {
            luau_doc(out, "\t", &field.doc);
        }
        // Luau compares the items of a list or map exactly, so those keep the type that results
        // have.
        let names = match field.kind {
            ModuleType::List(_) | ModuleType::Map(_) => aliases,
            _ => accepted,
        };
        luau_field(
            out,
            &field.name,
            &luau_module_type(&field.kind, names),
            !field.required && !matches!(field.kind, ModuleType::Optional(_)),
        );
    }
}

fn luau_args_param(op: &ModuleOp) -> Option<String> {
    if op.args.is_empty() {
        return None;
    }
    let op_pascal = pascal(&op.spec.name);
    let optional = if op.args.iter().all(|field| !field.required) {
        "?"
    } else {
        ""
    };
    Some(format!("args: {op_pascal}Args{optional}"))
}

fn luau_op_signature(op: &ModuleOp) -> String {
    luau_signature(op, luau_args_param(op))
}

fn luau_method_signature(op: &ModuleOp, handle: &str) -> String {
    let mut params = format!("self: {handle}");
    let mut required = method_args(op).map(|field| field.required).peekable();
    if required.peek().is_some() {
        let optional = if required.any(|required| required) {
            ""
        } else {
            "?"
        };
        write!(
            params,
            ", args: {}MethodArgs{optional}",
            pascal(&op.spec.name)
        )
        .expect("write to a string");
    }
    luau_signature(op, Some(params))
}

fn luau_signature(op: &ModuleOp, params: Option<String>) -> String {
    let op_pascal = pascal(&op.spec.name);
    match op.spec.mode {
        OpMode::Sync => {
            let params = params.unwrap_or_default();
            format!("({params}) -> {op_pascal}Result")
        }
        OpMode::Async => {
            let params = params.unwrap_or_default();
            format!("({params}) -> Pending<{op_pascal}Result>")
        }
        OpMode::Stream(StreamMode::State) => {
            let params = params.unwrap_or_default();
            format!("({params}) -> StateStream<{op_pascal}Result>")
        }
        OpMode::Stream(StreamMode::Ordered) => {
            let tail =
                format!("on_item: (item: {op_pascal}Result) -> (), options: OrderedOptions?");
            let params = match params {
                Some(args) => format!("{args}, {tail}"),
                None => tail,
            };
            format!("({params}) -> OrderedStream")
        }
    }
}

fn luau_module_type(kind: &ModuleType, aliases: &BTreeMap<(String, String), String>) -> String {
    match kind {
        ModuleType::Null => "nil".to_owned(),
        ModuleType::Bool => "boolean".to_owned(),
        ModuleType::Int | ModuleType::Number => "number".to_owned(),
        ModuleType::String => "string".to_owned(),
        ModuleType::Bytes => "buffer".to_owned(),
        ModuleType::Any => "any".to_owned(),
        ModuleType::Handle { provider, resource } => aliases
            .get(&(provider.clone(), resource.clone()))
            .cloned()
            .unwrap_or_else(|| {
                let brand = format!("{provider}:{resource}");
                format!("{{ read __perigee_handle_kind: {brand:?} }}")
            }),
        ModuleType::Choice(names) => names
            .iter()
            .map(|name| format!("{name:?}"))
            .collect::<Vec<_>>()
            .join(" | "),
        ModuleType::List(inner) => format!("{{ {} }}", luau_module_type(inner, aliases)),
        ModuleType::Map(inner) => format!("{{ [string]: {} }}", luau_module_type(inner, aliases)),
        ModuleType::Optional(inner) => {
            let rendered = luau_module_type(inner, aliases);
            if rendered.contains(" | ") && !rendered.ends_with('>') {
                format!("({rendered})?")
            } else {
                format!("{rendered}?")
            }
        }
        ModuleType::Record(fields) => {
            if fields.is_empty() {
                return "{}".to_owned();
            }
            let rendered: Vec<_> = fields
                .iter()
                .map(|field| luau_inline_field(field, aliases))
                .collect();
            format!("{{ {} }}", rendered.join(", "))
        }
    }
}

fn luau_inline_field(field: &ModuleField, aliases: &BTreeMap<(String, String), String>) -> String {
    let rendered = luau_module_type(&field.kind, aliases);
    let needs_optional = !field.required && !matches!(field.kind, ModuleType::Optional(_));
    let optional = if needs_optional { "?" } else { "" };
    let ty = if needs_optional && rendered.contains(" | ") && !rendered.ends_with('>') {
        format!("({rendered})")
    } else {
        rendered
    };
    format!("read {}: {ty}{optional}", field.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_field_with_optional_type_does_not_double_wrap_option() {
        let field = ModuleField {
            name: "tag".to_owned(),
            kind: ModuleType::Optional(Box::new(ModuleType::String)),
            required: false,
            doc: String::new(),
        };
        let mut out = String::new();
        rust_record(&mut out, "FilterArgs", std::slice::from_ref(&field));
        assert!(out.contains("pub tag: Option<String>,"), "{out}");
        assert!(!out.contains("Option<Option<"), "{out}");
        assert!(out.contains("Value::Null => BTreeMap::new(),"), "{out}");
        assert_eq!(
            luau_inline_field(&field, &BTreeMap::new()),
            "read tag: string?"
        );
    }
}
