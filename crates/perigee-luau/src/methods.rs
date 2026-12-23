//! The methods that modules publish on their handles.
//!
//! They come from the registry, which is complete before a script runs. Nothing here is reachable
//! from Luau except one published method at a time, through a handle of its kind.

use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use mlua::{Function, Lua, Table, Value as LuaValue};
use perigee_types::HandleMethods;

use crate::loader::Loader;
use crate::sandbox::Gate;

/// Functions are made the first time that something looks at a handle of their kind, so a screen
/// that uses no methods pays nothing for them.
pub struct Methods {
    published: Arc<HandleMethods>,
    loader: Rc<Loader>,
    gate: Gate,
    make: OnceCell<Function>,
    /// A screen knows a few kinds, so a search through them is the quickest.
    kinds: RefCell<Vec<(u64, Table)>>,
}

/// What a handle finds. It holds nothing alive, because the VM owns it.
struct Installed(Weak<Methods>);

impl Methods {
    pub fn install(
        lua: &Lua,
        published: Arc<HandleMethods>,
        loader: Rc<Loader>,
        gate: Gate,
    ) -> Rc<Self> {
        let methods = Rc::new(Self {
            published,
            loader,
            gate,
            make: OnceCell::new(),
            kinds: RefCell::default(),
        });
        lua.set_app_data(Installed(Rc::downgrade(&methods)));
        methods
    }

    fn known(&self, kind_hash: u64, name: &LuaValue) -> Option<mlua::Result<LuaValue>> {
        let kinds = self.kinds.borrow();
        let (_, table) = kinds.iter().find(|(kind, _)| *kind == kind_hash)?;
        Some(table.raw_get(name))
    }

    fn build(&self, lua: &Lua, kind_hash: u64) -> mlua::Result<()> {
        let Some(published) = self.published.of(kind_hash) else {
            return Ok(());
        };
        let make = match self.make.get() {
            Some(make) => make,
            None => {
                let make = self.loader.handle_methods(lua)?;
                self.make.get_or_init(|| make)
            }
        };
        let table = lua.create_table_with_capacity(0, published.len())?;
        for (name, method) in published {
            let function: Function = make.call((
                method.module.as_ref(),
                method.op.0,
                method.mode.name(),
                method.arg.as_str(),
            ))?;
            table.raw_set(name.as_str(), function)?;
        }
        self.kinds.borrow_mut().push((kind_hash, table));
        Ok(())
    }
}

/// The method `name` of a kind of handle, or nil if nobody published it.
pub fn find(lua: &Lua, kind_hash: u64, name: &LuaValue) -> mlua::Result<LuaValue> {
    if !name.is_string() {
        return Ok(LuaValue::Nil);
    }
    let installed = lua
        .app_data_ref::<Installed>()
        .and_then(|installed| installed.0.upgrade());
    let Some(methods) = installed else {
        return Ok(LuaValue::Nil);
    };
    if let Some(found) = methods.known(kind_hash, name) {
        return found;
    }
    methods.gate.serve(|| methods.build(lua, kind_hash))?;
    methods.known(kind_hash, name).unwrap_or(Ok(LuaValue::Nil))
}
