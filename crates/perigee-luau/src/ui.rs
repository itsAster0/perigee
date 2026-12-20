//! The functions behind `@perigee/ui`. `lua/std/ui.luau` lists their types.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use mlua::{Error, Function, Lua, Table, Value as LuaValue};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::schema::ComponentTable;
use perigee_types::{
    ComponentId, EventSet, Fault, NodeId, OpId, OwnerId, PropId, StreamId, TaskId,
};
use perigee_vm::{Host, HostError, ModuleCallOutcome, StreamEvent};

use crate::convert;
use crate::sandbox::{Gate, Sandbox, fault_code};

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
    table.raw_set(
        "error_code",
        sandbox.function(|_, value: LuaValue| {
            Ok(match value {
                LuaValue::Error(error) => fault_code(&error).map(FaultCode::name),
                _ => None,
            })
        })?,
    )?;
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
    declared: &Rc<RefCell<BTreeSet<String>>>,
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
                let value = convert::read_allowing_handles(&value).map_err(|why| {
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
        {
            let gate = gate.clone();
            let declared = declared.clone();
            let function = scope.create_function(move |_, name: String| {
                gate.serve(|| {
                    let host = host.borrow();
                    Ok(declared.borrow().contains(&name) && host.has_module(&name))
                })
            })?;
            table.raw_set("has_module", function)?;
        }
        {
            let gate = gate.clone();
            let function = scope.create_function(move |_, name: String| {
                gate.serve(|| Ok(host.borrow().has_module(&name)))
            })?;
            table.raw_set("_is_host_module", function)?;
        }
        {
            let gate = gate.clone();
            let function = scope.create_function(move |_, grant: String| {
                gate.serve(|| Ok(host.borrow().has_grant(&grant)))
            })?;
            table.raw_set("has_grant", function)?;
        }
        {
            let gate = gate.clone();
            let function = scope.create_function(move |_, name: String| {
                gate.serve(|| Ok(answer(host.borrow().check_module_access(&name))))
            })?;
            table.raw_set("_check_module_access", function)?;
        }
        {
            let gate = gate.clone();
            let declared = declared.clone();
            let function = scope.create_function(
                move |lua,
                      (owner, module, op, args, timeout_ms): (
                    u64,
                    String,
                    u16,
                    LuaValue,
                    Option<u64>,
                )| {
                    gate.serve(|| {
                        if !declared.borrow().contains(&module) {
                            return Ok((
                                None,
                                Some(FaultCode::Denied.name()),
                                Some(format!("{module}: module is not declared by this pack")),
                            ));
                        }
                        let args = match convert::read_allowing_handles(&args) {
                            Ok(value) => value,
                            Err(why) => {
                                return Ok((
                                    None,
                                    Some(FaultCode::InvalidArgument.name()),
                                    Some(format!("{module} · args · {why}")),
                                ));
                            }
                        };
                        let outcome = {
                            let mut host = host.borrow_mut();
                            host.call_module(OwnerId(owner), &module, OpId(op), args, timeout_ms)
                        };
                        match outcome {
                            Ok(outcome) => Ok((Some(outcome_table(lua, &outcome)?), None, None)),
                            Err(error) => Ok((None, Some(error.code.name()), Some(error.message))),
                        }
                    })
                },
            )?;
            table.raw_set("call_module", function)?;
        }
        provide!("cancel_task", |host, task => u64| host.cancel_task(TaskId(task)));
        provide!("close_stream", |host, stream => u64| host.close_stream(StreamId(stream)));
        provide!("request_stream_snapshot", |host, stream => u64| {
            host.request_stream_snapshot(StreamId(stream))
        });
        table.set_readonly(true);
        work()
    })
}

fn outcome_table(lua: &Lua, outcome: &ModuleCallOutcome) -> mlua::Result<Table> {
    let table = match outcome {
        ModuleCallOutcome::Ready(value) => {
            let out = lua.create_table_with_capacity(0, 2)?;
            out.raw_set("kind", "ready")?;
            out.raw_set("value", convert::write(lua, value)?)?;
            out
        }
        ModuleCallOutcome::Pending(task) => {
            let out = lua.create_table_with_capacity(0, 2)?;
            out.raw_set("kind", "pending")?;
            out.raw_set("task", task.0)?;
            out
        }
        ModuleCallOutcome::Stream { id, mode, initial } => {
            let out = lua.create_table_with_capacity(0, 5)?;
            out.raw_set("kind", "stream")?;
            out.raw_set("stream", id.0)?;
            out.raw_set("mode", mode.name())?;
            if let Some((version, value)) = initial {
                out.raw_set("has_initial", true)?;
                out.raw_set("version", *version)?;
                out.raw_set("value", convert::write(lua, value)?)?;
            } else {
                out.raw_set("has_initial", false)?;
            }
            out
        }
    };
    table.set_readonly(true);
    Ok(table)
}

/// Safe public fault shape matching `@perigee/std`'s `Fault`.
pub fn fault_table(lua: &Lua, fault: Fault) -> mlua::Result<LuaValue> {
    let out = lua.create_table_with_capacity(0, 3)?;
    out.raw_set("code", fault.code.name())?;
    out.raw_set("phase", fault.phase.name())?;
    out.raw_set("incident", format!("{:016x}", fault.incident))?;
    out.set_readonly(true);
    Ok(LuaValue::Table(out))
}

/// Converts a [`StreamEvent`] into a frozen table for `lua/std/streams.luau`.
pub fn stream_event_table(lua: &Lua, event: &StreamEvent) -> mlua::Result<Table> {
    let out = match event {
        StreamEvent::Snapshot { version, value } => {
            let table = lua.create_table_with_capacity(0, 3)?;
            table.raw_set("kind", "snapshot")?;
            table.raw_set("version", *version)?;
            table.raw_set("value", convert::write(lua, value)?)?;
            table
        }
        StreamEvent::Patch {
            base,
            version,
            value,
        } => {
            let table = lua.create_table_with_capacity(0, 4)?;
            table.raw_set("kind", "patch")?;
            table.raw_set("base", *base)?;
            table.raw_set("version", *version)?;
            table.raw_set("value", convert::write(lua, value)?)?;
            table
        }
        StreamEvent::Items(items) => {
            let table = lua.create_table_with_capacity(0, 3)?;
            let list = lua.create_table_with_capacity(items.len(), 0)?;
            for (at, item) in items.iter().enumerate() {
                list.raw_set(at + 1, convert::write(lua, item)?)?;
            }
            list.set_readonly(true);
            table.raw_set("kind", "items")?;
            table.raw_set("count", items.len())?;
            table.raw_set("items", list)?;
            table
        }
        StreamEvent::RefreshError(fault) => {
            let table = lua.create_table_with_capacity(0, 2)?;
            table.raw_set("kind", "refresh_error")?;
            table.raw_set("fault", fault_table(lua, *fault)?)?;
            table
        }
        StreamEvent::Closed(fault) => {
            let table = lua.create_table_with_capacity(0, 2)?;
            table.raw_set("kind", "closed")?;
            if let Some(fault) = fault {
                table.raw_set("fault", fault_table(lua, *fault)?)?;
            }
            table
        }
    };
    out.set_readonly(true);
    Ok(out)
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
