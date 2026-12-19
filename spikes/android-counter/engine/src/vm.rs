//! The language-neutral VM port and its Luau implementation.
use crate::wire::{BUTTON, Kind, Props, Schema, TEXT, VIEW, Value};
use mlua::{Function, Lua, MultiValue, Table, Value as Lv};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum NodeOp {
    Create { id: u64, kind: u16 },
    Set { id: u64, props: Props },
    Insert { parent: u64, id: u64, index: u32 },
    Bind { id: u64, handler: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    After { ms: u64, callback: u32 },
    Job { name: String, callback: u32 },
    /// Cancels the job that would have called `callback`.
    Cancel { callback: u32 },
}

#[derive(Debug, Default, PartialEq)]
pub struct Effects {
    pub ops: Vec<NodeOp>,
    pub requests: Vec<Request>,
}

/// Created, used and dropped on the engine thread. Deliberately not `Send`.
pub trait Vm {
    fn mount(&mut self) -> Result<Effects, String>;
    fn call(&mut self, callback: u32, argument: Option<i32>) -> Result<Effects, String>;
    fn host_input(&mut self, value: i32) -> Result<Effects, String>;
}

pub trait VmFactory: Send + Sync {
    fn create(&self) -> Result<Box<dyn Vm>, String>;
}

pub struct LuauFactory {
    pub source: String,
}

impl VmFactory for LuauFactory {
    fn create(&self) -> Result<Box<dyn Vm>, String> {
        LuauVm::new(&self.source).map(|vm| Box::new(vm) as Box<dyn Vm>).map_err(|e| e.to_string())
    }
}

struct LuauVm {
    // Fields drop in order: functions before the VM that owns them.
    mount: Function,
    call: Function,
    host: Function,
    effects: Rc<RefCell<Effects>>,
    _lua: Lua,
}

fn schema(kind: u16) -> Option<&'static Schema> {
    [&VIEW, &TEXT, &BUTTON].into_iter().find(|s| s.kind == kind)
}

fn convert(kind: u16, table: &Table) -> mlua::Result<Props> {
    let schema = schema(kind).ok_or_else(|| mlua::Error::runtime(format!("unknown component {kind}")))?;
    let mut props = Props::new();
    for pair in table.pairs::<u16, Lv>() {
        let (id, value) = pair?;
        let expected = schema.fields.iter().find(|f| f.0 == id).map(|f| f.1);
        let value = match (expected, value) {
            (Some(Kind::Bool), Lv::Boolean(b)) => Value::Bool(b),
            (Some(Kind::Str), Lv::String(s)) => Value::Str(s.to_str()?.to_owned()),
            (Some(Kind::Num), Lv::Integer(n)) => Value::Num(n as f32),
            (Some(Kind::Num), Lv::Number(n)) if n.is_finite() => Value::Num(n as f32),
            (Some(Kind::Int), Lv::Integer(n)) if i32::try_from(n).is_ok() => Value::Int(n as i32),
            (expected, v) => {
                return Err(mlua::Error::runtime(format!(
                    "prop {id} of component {kind}: expected {expected:?}, got {}",
                    v.type_name()
                )));
            }
        };
        props.insert(id, value);
    }
    Ok(props)
}

impl LuauVm {
    fn new(source: &str) -> mlua::Result<Self> {
        let lua = Lua::new();
        let effects = Rc::new(RefCell::new(Effects::default()));
        let host = lua.create_table()?;
        let next = Rc::new(RefCell::new(1u64));
        let e = effects.clone();
        host.set(
            "create",
            lua.create_function(move |_, kind: u16| {
                let mut id = next.borrow_mut();
                *id += 1;
                e.borrow_mut().ops.push(NodeOp::Create { id: *id, kind });
                Ok(*id as f64)
            })?,
        )?;
        let e = effects.clone();
        host.set(
            "set",
            lua.create_function(move |_, (id, kind, props): (f64, u16, Table)| {
                let props = convert(kind, &props)?;
                e.borrow_mut().ops.push(NodeOp::Set { id: id as u64, props });
                Ok(())
            })?,
        )?;
        let e = effects.clone();
        host.set(
            "insert",
            lua.create_function(move |_, (parent, id, index): (f64, f64, u32)| {
                e.borrow_mut().ops.push(NodeOp::Insert { parent: parent as u64, id: id as u64, index });
                Ok(())
            })?,
        )?;
        let e = effects.clone();
        host.set(
            "bind",
            lua.create_function(move |_, (id, handler): (f64, u32)| {
                e.borrow_mut().ops.push(NodeOp::Bind { id: id as u64, handler });
                Ok(())
            })?,
        )?;
        let e = effects.clone();
        host.set(
            "after",
            lua.create_function(move |_, (ms, callback): (u32, u32)| {
                e.borrow_mut().requests.push(Request::After { ms: ms.into(), callback });
                Ok(())
            })?,
        )?;
        let e = effects.clone();
        host.set(
            "job",
            lua.create_function(move |_, (name, callback): (String, u32)| {
                e.borrow_mut().requests.push(Request::Job { name, callback });
                Ok(())
            })?,
        )?;
        let e = effects.clone();
        host.set(
            "cancel",
            lua.create_function(move |_, callback: u32| {
                e.borrow_mut().requests.push(Request::Cancel { callback });
                Ok(())
            })?,
        )?;
        let (std, runtime): (Table, Table) =
            lua.load(include_str!("../lua/std.luau")).set_name("=std").call(host)?;
        lua.globals().set(
            "require",
            lua.create_function(move |_, name: String| match name.as_str() {
                "@perigee/std" => Ok(std.clone()),
                other => Err(mlua::Error::runtime(format!("unknown module {other}"))),
            })?,
        )?;
        lua.sandbox(true)?;
        let app: Function = lua.load(source).set_name("=counter").eval()?;
        let mount: Function = runtime.get::<Function>("mount")?.bind(app)?;
        Ok(Self { mount, call: runtime.get("call")?, host: runtime.get("host")?, effects, _lua: lua })
    }

    fn run(&self, f: &Function, args: MultiValue) -> Result<Effects, String> {
        let result = f.call::<()>(args).map_err(|e| e.to_string());
        let effects = std::mem::take(&mut *self.effects.borrow_mut());
        result.map(|()| effects)
    }
}

impl Vm for LuauVm {
    fn mount(&mut self) -> Result<Effects, String> {
        self.run(&self.mount, MultiValue::new())
    }
    fn call(&mut self, callback: u32, argument: Option<i32>) -> Result<Effects, String> {
        let argument = argument.map_or(Lv::Nil, |n| Lv::Number(n.into()));
        self.run(&self.call, MultiValue::from_iter([Lv::Number(callback.into()), argument]))
    }
    fn host_input(&mut self, value: i32) -> Result<Effects, String> {
        self.run(&self.host, MultiValue::from_iter([Lv::Number(value.into())]))
    }
}
