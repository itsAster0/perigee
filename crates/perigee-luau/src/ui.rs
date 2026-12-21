//! The functions behind `@perigee/ui`. `lua/std/ui.luau` lists their types.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use mlua::{
    ChunkMode, Error, FromLua, Function, IntoLuaMulti, Lua, MultiValue, Table, Value as LuaValue,
};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::schema::ComponentTable;
use perigee_types::{
    ComponentId, EventSet, Fault, NodeId, OpId, OwnerId, PropId, StreamId, TaskId,
};
use perigee_vm::{Host, HostError, ModuleCallOutcome, StreamEvent};

use crate::convert;
use crate::sandbox::{Gate, Sandbox, compile_trusted, fault_code};

const OP_OPEN_OWNER: i64 = 1;
const OP_RELEASE_OWNER: i64 = 2;
const OP_CREATE: i64 = 3;
const OP_SET: i64 = 4;
const OP_RESET: i64 = 5;
const OP_BIND: i64 = 6;
const OP_PLACE: i64 = 7;
const OP_REPORT: i64 = 8;
const OP_WARN: i64 = 9;
const OP_REQUEST_TURN: i64 = 10;
const OP_HAS_MODULE: i64 = 11;
const OP_IS_HOST_MODULE: i64 = 12;
const OP_HAS_GRANT: i64 = 13;
const OP_CHECK_MODULE_ACCESS: i64 = 14;
const OP_CALL_MODULE: i64 = 15;
const OP_CANCEL_TASK: i64 = 16;
const OP_CLOSE_STREAM: i64 = 17;
const OP_REQUEST_STREAM_SNAPSHOT: i64 = 18;
const OP_SCHEDULE_TIMER: i64 = 19;
const OP_WALL_MS: i64 = 20;
const OP_SET_DISPLAY_SCALE: i64 = 21;

/// Persistent wrappers installed once per VM on `@perigee/ui`. They forward to the single
/// per-turn scoped dispatcher stored in the private `slot` table.
const BRIDGE_LUA: &str = r#"
local t, slot = ...
t.open_owner = function(parent) return slot[1](1, parent) end
t.release_owner = function(owner) return slot[1](2, owner) end
t.create = function(owner, kind) return slot[1](3, owner, kind) end
t.set = function(id, prop, value, component, field) return slot[1](4, id, prop, value, component, field) end
t.reset = function(id, prop) return slot[1](5, id, prop) end
t.bind = function(id, events) return slot[1](6, id, events) end
t.place = function(parent, id, before) return slot[1](7, parent, id, before) end
t.report = function(code, phase, message, safe) return slot[1](8, code, phase, message, safe) end
t.warn = function(message) return slot[1](9, message) end
t.request_turn = function() return slot[1](10) end
t.has_module = function(name) return slot[1](11, name) end
t._is_host_module = function(name) return slot[1](12, name) end
t.has_grant = function(grant) return slot[1](13, grant) end
t._check_module_access = function(name) return slot[1](14, name) end
t.call_module = function(owner, module, op, args, timeout_ms) return slot[1](15, owner, module, op, args, timeout_ms) end
t.cancel_task = function(task) return slot[1](16, task) end
t.close_stream = function(stream) return slot[1](17, stream) end
t.request_stream_snapshot = function(stream) return slot[1](18, stream) end
t.schedule_timer = function(owner, delay_ms, pause_when_detached) return slot[1](19, owner, delay_ms, pause_when_detached) end
t.wall_ms = function() return slot[1](20) end
t.set_display_scale = function(factor) return slot[1](21, factor) end
"#;

fn bridge_bytecode() -> &'static [u8] {
    static BYTECODE: OnceLock<Vec<u8>> = OnceLock::new();
    BYTECODE.get_or_init(|| compile_trusted(BRIDGE_LUA).expect("ui bridge chunk must compile"))
}

/// The frozen `@perigee/ui` table plus its private single-slot dispatcher cell.
pub struct HostTable {
    table: Table,
    slot: Table,
}

impl HostTable {
    pub fn table(&self) -> Table {
        self.table.clone()
    }
}

fn answer_multi(lua: &Lua, result: Result<(), HostError>) -> mlua::Result<MultiValue> {
    match result {
        Ok(()) => Ok(MultiValue::new()),
        Err(error) => (Some(error.code.name()), Some(error.message)).into_lua_multi(lua),
    }
}

fn made_multi(lua: &Lua, result: Result<u64, HostError>) -> mlua::Result<MultiValue> {
    match result {
        Ok(id) => id.into_lua_multi(lua),
        Err(error) => {
            (None::<u64>, Some(error.code.name()), Some(error.message)).into_lua_multi(lua)
        }
    }
}

fn next_arg<T: FromLua>(lua: &Lua, args: &mut MultiValue) -> mlua::Result<T> {
    T::from_lua(args.pop_front().unwrap_or(LuaValue::Nil), lua)
}

/// The table for the runtime, with the functions that need no turn and persistent wrappers for
/// turn-scoped host calls.
pub fn table(
    lua: &Lua,
    sandbox: &Sandbox,
    components: Arc<ComponentTable>,
    debug: bool,
) -> mlua::Result<HostTable> {
    let table = lua.create_table_with_capacity(0, 22)?;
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
    let slot = lua.create_table_with_capacity(1, 0)?;
    lua.load(bridge_bytecode())
        .set_name("=@perigee/ui-bridge")
        .set_mode(ChunkMode::Binary)
        .call::<()>((table.clone(), slot.clone()))?;
    table.set_readonly(true);
    Ok(HostTable { table, slot })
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

struct ClearSlot<'a>(&'a Table);

impl Drop for ClearSlot<'_> {
    fn drop(&mut self) {
        let _ = self.0.raw_set(1, LuaValue::Nil);
    }
}

fn dispatch_host(
    lua: &Lua,
    host: &RefCell<&mut dyn Host>,
    declared: &Rc<RefCell<BTreeSet<String>>>,
    debug: bool,
    mut args: MultiValue,
) -> mlua::Result<MultiValue> {
    let op = next_arg::<i64>(lua, &mut args)?;
    match op {
        OP_OPEN_OWNER => {
            let parent = next_arg::<u64>(lua, &mut args)?;
            made_multi(
                lua,
                host.borrow_mut().open_owner(OwnerId(parent)).map(|id| id.0),
            )
        }
        OP_RELEASE_OWNER => {
            let owner = next_arg::<u64>(lua, &mut args)?;
            answer_multi(lua, host.borrow_mut().release_owner(OwnerId(owner)))
        }
        OP_CREATE => {
            let owner = next_arg::<u64>(lua, &mut args)?;
            let kind = next_arg::<u16>(lua, &mut args)?;
            made_multi(
                lua,
                host.borrow_mut()
                    .create(OwnerId(owner), ComponentId(kind))
                    .map(|id| id.0),
            )
        }
        OP_SET => {
            let id = next_arg::<u64>(lua, &mut args)?;
            let prop = next_arg::<u16>(lua, &mut args)?;
            let value = args.pop_front().unwrap_or(LuaValue::Nil);
            let component = next_arg::<mlua::String>(lua, &mut args)?;
            let field = next_arg::<mlua::String>(lua, &mut args)?;
            let value = convert::read_allowing_handles(&value).map_err(|why| {
                let (component, field) = (component.display(), field.display());
                let message = format!("{component} · {field} · {why}");
                HostError::new(FaultCode::InvalidProp, message)
            });
            let result =
                value.and_then(|value| host.borrow_mut().set(NodeId(id), PropId(prop), &value));
            answer_multi(lua, result)
        }
        OP_RESET => {
            let id = next_arg::<u64>(lua, &mut args)?;
            let prop = next_arg::<u16>(lua, &mut args)?;
            answer_multi(lua, host.borrow_mut().reset(NodeId(id), PropId(prop)))
        }
        OP_BIND => {
            let id = next_arg::<u64>(lua, &mut args)?;
            let events = next_arg::<u32>(lua, &mut args)?;
            answer_multi(lua, host.borrow_mut().bind(NodeId(id), EventSet(events)))
        }
        OP_PLACE => {
            let parent = next_arg::<u64>(lua, &mut args)?;
            let id = next_arg::<u64>(lua, &mut args)?;
            let before = next_arg::<Option<u64>>(lua, &mut args)?;
            answer_multi(
                lua,
                host.borrow_mut()
                    .place(NodeId(parent), NodeId(id), before.map(NodeId)),
            )
        }
        OP_REPORT => {
            let code = next_arg::<String>(lua, &mut args)?;
            let phase = next_arg::<String>(lua, &mut args)?;
            let message = next_arg::<String>(lua, &mut args)?;
            let safe = next_arg::<bool>(lua, &mut args)?;
            let (fault, diagnostic) = fault(&code, &phase, &message, safe || debug)?;
            host.borrow_mut().report(fault, diagnostic);
            format!("{:016x}", fault.incident).into_lua_multi(lua)
        }
        OP_WARN => {
            let message = next_arg::<String>(lua, &mut args)?;
            host.borrow_mut().warn(&message);
            Ok(MultiValue::new())
        }
        OP_REQUEST_TURN => {
            host.borrow_mut().request_turn();
            Ok(MultiValue::new())
        }
        OP_HAS_MODULE => {
            let name = next_arg::<String>(lua, &mut args)?;
            let found = declared.borrow().contains(&name) && host.borrow().has_module(&name);
            found.into_lua_multi(lua)
        }
        OP_IS_HOST_MODULE => {
            let name = next_arg::<String>(lua, &mut args)?;
            host.borrow().has_module(&name).into_lua_multi(lua)
        }
        OP_HAS_GRANT => {
            let grant = next_arg::<String>(lua, &mut args)?;
            host.borrow().has_grant(&grant).into_lua_multi(lua)
        }
        OP_CHECK_MODULE_ACCESS => {
            let name = next_arg::<String>(lua, &mut args)?;
            answer_multi(lua, host.borrow().check_module_access(&name))
        }
        OP_CALL_MODULE => {
            let owner = next_arg::<u64>(lua, &mut args)?;
            let module = next_arg::<String>(lua, &mut args)?;
            let op = next_arg::<u16>(lua, &mut args)?;
            let call_args = args.pop_front().unwrap_or(LuaValue::Nil);
            let timeout_ms = next_arg::<Option<u64>>(lua, &mut args)?;
            if !declared.borrow().contains(&module) {
                return (
                    None::<Table>,
                    Some(FaultCode::Denied.name()),
                    Some(format!("{module}: module is not declared by this pack")),
                )
                    .into_lua_multi(lua);
            }
            let call_args = match convert::read_allowing_handles(&call_args) {
                Ok(value) => value,
                Err(why) => {
                    return (
                        None::<Table>,
                        Some(FaultCode::InvalidArgument.name()),
                        Some(format!("{module} · args · {why}")),
                    )
                        .into_lua_multi(lua);
                }
            };
            let outcome = {
                let mut host = host.borrow_mut();
                host.call_module(OwnerId(owner), &module, OpId(op), call_args, timeout_ms)
            };
            match outcome {
                Ok(outcome) => outcome_table(lua, &outcome)?.into_lua_multi(lua),
                Err(error) => (None::<Table>, Some(error.code.name()), Some(error.message))
                    .into_lua_multi(lua),
            }
        }
        OP_CANCEL_TASK => {
            let task = next_arg::<u64>(lua, &mut args)?;
            host.borrow_mut().cancel_task(TaskId(task));
            Ok(MultiValue::new())
        }
        OP_CLOSE_STREAM => {
            let stream = next_arg::<u64>(lua, &mut args)?;
            host.borrow_mut().close_stream(StreamId(stream));
            Ok(MultiValue::new())
        }
        OP_REQUEST_STREAM_SNAPSHOT => {
            let stream = next_arg::<u64>(lua, &mut args)?;
            host.borrow_mut().request_stream_snapshot(StreamId(stream));
            Ok(MultiValue::new())
        }
        OP_SCHEDULE_TIMER => {
            let owner = next_arg::<u64>(lua, &mut args)?;
            let delay_ms = next_arg::<u64>(lua, &mut args)?;
            let pause_when_detached = next_arg::<Option<bool>>(lua, &mut args)?.unwrap_or(false);
            let res =
                host.borrow_mut()
                    .schedule_timer(OwnerId(owner), delay_ms, pause_when_detached);
            match res {
                Ok(task) => (Some(task.0), None::<&str>, None::<String>).into_lua_multi(lua),
                Err(error) => {
                    (None::<u64>, Some(error.code.name()), Some(error.message)).into_lua_multi(lua)
                }
            }
        }
        OP_WALL_MS => (host.borrow().wall_ms() as f64).into_lua_multi(lua),
        OP_SET_DISPLAY_SCALE => {
            let factor = next_arg::<f64>(lua, &mut args)?;
            if !factor.is_finite() || factor <= 0.0 {
                return answer_multi(
                    lua,
                    Err(HostError::new(
                        FaultCode::InvalidArgument,
                        "display_scale must be a positive finite number",
                    )),
                );
            }
            answer_multi(lua, host.borrow_mut().set_display_scale(factor as f32))
        }
        _ => Err(Error::runtime("unknown host opcode")),
    }
}

/// Lends the host to the runtime while `work` runs.
pub fn with_host(
    lua: &Lua,
    host_table: &HostTable,
    gate: &Gate,
    debug: bool,
    declared: &Rc<RefCell<BTreeSet<String>>>,
    host: &mut dyn Host,
    work: impl FnOnce() -> mlua::Result<()>,
) -> mlua::Result<()> {
    let host = &RefCell::new(host);
    lua.scope(|scope| {
        let gate = gate.clone();
        let declared = declared.clone();
        let dispatcher = scope.create_function(move |lua, args: MultiValue| {
            gate.serve(|| dispatch_host(lua, host, &declared, debug, args))
        })?;
        host_table.slot.raw_set(1, dispatcher)?;
        let _clear = ClearSlot(&host_table.slot);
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
