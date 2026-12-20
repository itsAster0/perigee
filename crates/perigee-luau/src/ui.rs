//! The functions behind `@perigee/ui`. `lua/std/ui.luau` lists their types.

use std::cell::RefCell;
use std::sync::Arc;

use mlua::{Error, Function, Lua, Table, Value as LuaValue};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::schema::ComponentTable;
use perigee_types::{ComponentId, EventSet, Fault, NodeId, OwnerId, PropId};
use perigee_vm::{Host, HostError};

use crate::convert;
use crate::sandbox::{Gate, Sandbox};

/// Nothing, or the code and message of a refusal.
type Answer = (Option<&'static str>, Option<String>);
/// The new number, or nothing and a refusal.
type Made = (Option<u64>, Option<&'static str>, Option<String>);

fn answer(result: Result<(), HostError>) -> Answer {
    match result {
        Ok(()) => (None, None),
        Err(error) => (Some(error.code.name()), Some(error.message)),
    }
}

fn made(result: Result<u64, HostError>) -> Made {
    match result {
        Ok(id) => (Some(id), None, None),
        Err(error) => (None, Some(error.code.name()), Some(error.message)),
    }
}

/// The table for the runtime, with the functions that need no turn.
pub fn table(
    lua: &Lua,
    sandbox: &Sandbox,
    components: Arc<ComponentTable>,
    debug: bool,
) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    table.raw_set("debug", debug)?;
    table.raw_set(
        "component",
        sandbox.function(move |_, (name, fingerprint): (String, String)| {
            Ok(match components.find(&name) {
                None => (None, Some(format!("this app has no component {name}"))),
                Some((_, spec)) if format!("{:016x}", spec.fingerprint) != fingerprint => {
                    let message = "was generated from another version of its descriptor";
                    (None, Some(format!("the script for {name} {message}")))
                }
                Some((id, _)) => (Some(id.0), None),
            })
        })?,
    )?;
    table.raw_set("where", sandbox.function(location)?)?;
    Ok(table)
}

/// A line in the pack: where a function starts, or what is running.
fn location(lua: &Lua, function: Option<Function>) -> mlua::Result<Option<String>> {
    // Files of a pack never start with these.
    let in_pack = |source: &str| !source.starts_with(['@', '[', '=']) && !source.is_empty();
    if let Some(function) = function {
        let info = function.info();
        let line = info.line_defined.unwrap_or(0);
        let source = info.short_src.filter(|source| in_pack(source));
        return Ok(source.map(|source| format!("{source}:{line}")));
    }
    for level in 1.. {
        let found = lua.inspect_stack(level, |frame| {
            let source = frame.source().short_src.map(|source| source.into_owned());
            let line = frame.current_line().unwrap_or(0);
            (source.filter(|source| in_pack(source))).map(|source| format!("{source}:{line}"))
        });
        match found {
            None => break,
            Some(None) => {}
            Some(found) => return Ok(found),
        }
    }
    Ok(None)
}

/// What a script threw may contain the user's data. Only its line is safe outside development.
pub fn redact(message: &str) -> String {
    const FILE: &str = ".luau:";
    let line = message.find(FILE).map(|at| {
        let start = message[..at].rfind([' ', '\n', '"']).map_or(0, |at| at + 1);
        let digits = &message[at + FILE.len()..];
        let end = digits.find(|c: char| !c.is_ascii_digit());
        let end = at + FILE.len() + end.unwrap_or(digits.len());
        format!("{}: a script failed", &message[start..end])
    });
    line.unwrap_or_else(|| "a script failed".to_owned())
}

/// Lends the host to the runtime while `work` runs.
pub fn with_host(
    lua: &Lua,
    table: &Table,
    gate: &Gate,
    debug: bool,
    host: &mut dyn Host,
    work: impl FnOnce() -> mlua::Result<()>,
) -> mlua::Result<()> {
    let host = &RefCell::new(host);
    lua.scope(|scope| {
        // The module system froze it like any other.
        table.set_readonly(false);
        macro_rules! provide {
            ($name:literal, |$host:ident, $args:pat_param => $types:ty| $body:expr) => {
                let gate = gate.clone();
                let function = scope.create_function(move |_, $args: $types| {
                    gate.serve(|| {
                        let mut $host = host.borrow_mut();
                        Ok($body)
                    })
                })?;
                table.raw_set($name, function)?;
            };
        }
        provide!("open_owner", |host, parent => u64| made(
            host.open_owner(OwnerId(parent)).map(|id| id.0)
        ));
        provide!("release_owner", |host, owner => u64| answer(
            host.release_owner(OwnerId(owner))
        ));
        provide!("create", |host, (owner, kind) => (u64, u16)| made(
            host.create(OwnerId(owner), ComponentId(kind))
                .map(|id| id.0)
        ));
        provide!(
            "set",
            |host, (id, prop, value, component, field) => (
                u64,
                u16,
                LuaValue,
                mlua::String,
                mlua::String
            )| {
                let value = convert::read(&value).map_err(|why| {
                    let (component, field) = (component.display(), field.display());
                    let message = format!("{component} · {field} · {why}");
                    HostError::new(FaultCode::InvalidProp, message)
                });
                answer(value.and_then(|value| host.set(NodeId(id), PropId(prop), &value)))
            }
        );
        provide!("reset", |host, (id, prop) => (u64, u16)| answer(
            host.reset(NodeId(id), PropId(prop))
        ));
        provide!("bind", |host, (id, events) => (u64, u32)| answer(
            host.bind(NodeId(id), EventSet(events))
        ));
        provide!(
            "place",
            |host, (parent, id, before) => (u64, u64, Option<u64>)| answer(host.place(
                NodeId(parent),
                NodeId(id),
                before.map(NodeId)
            ))
        );
        provide!(
            "report",
            |host, (code, phase, message, safe) => (String, String, String, bool)| {
                let (fault, diagnostic) = fault(&code, &phase, &message, safe || debug)?;
                host.report(fault, diagnostic);
                format!("{:016x}", fault.incident)
            }
        );
        provide!("warn", |host, message => String| host.warn(&message));
        provide!("request_turn", |host, () => ()| host.request_turn());
        table.set_readonly(true);
        work()
    })
}

/// A failure as the runtime describes it.
pub fn fault(
    code: &str,
    phase: &str,
    message: &str,
    keep: bool,
) -> mlua::Result<(Fault, perigee_types::error::Diagnostic)> {
    let code = FaultCode::named(code).ok_or_else(|| Error::runtime("no such fault code"))?;
    let phase = Phase::named(phase).ok_or_else(|| Error::runtime("no such phase"))?;
    Ok(if keep {
        Fault::new(code, phase, message)
    } else {
        Fault::new(code, phase, &redact(message))
    })
}
