//! Resolves `require`. Nothing is read from disk: a name leads to a source that the engine
//! already holds, or nowhere.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use mlua::{Error, Function, Lua, Table, Value};
use perigee_sdk::Scripts;
use perigee_types::pack::Program;

use crate::sandbox::{Sandbox, evaluate};

/// The scripts that ship with the engine, and whether anyone else may import them.
const RUNTIME: &[(&str, bool, &str)] = &[
    (
        "@perigee/component",
        true,
        include_str!("../../../lua/std/component.luau"),
    ),
    (INIT, false, include_str!("../../../lua/std/init.luau")),
    (
        "@perigee/std",
        true,
        include_str!("../../../lua/std/std.luau"),
    ),
];
const INIT: &str = "@perigee/init";
/// Made in Rust, so it has no source.
const UI: &str = "@perigee/ui";

/// Whose code is asking. It decides what there is to find.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Module {
    Runtime(String),
    Plugin(String),
    /// By its path in the pack.
    Pack(String),
}

impl Module {
    /// As messages show it.
    fn name(&self) -> &str {
        match self {
            Self::Runtime(name) | Self::Plugin(name) | Self::Pack(name) => name,
        }
    }
}

enum State {
    Running,
    Ready(Value),
}

pub struct Loader {
    sandbox: Rc<Sandbox>,
    scripts: Arc<Scripts>,
    pack: RefCell<BTreeMap<String, Arc<str>>>,
    modules: RefCell<BTreeMap<Module, State>>,
}

impl Loader {
    /// `ui` is what the runtime gets for the private module.
    pub fn new(sandbox: Rc<Sandbox>, scripts: Arc<Scripts>, ui: &Table) -> Result<Rc<Self>, Error> {
        for name in scripts.keys() {
            if name == UI || RUNTIME.iter().any(|(reserved, ..)| name == reserved) {
                return Err(Error::runtime(format!("a plugin can't be called {name}")));
            }
        }
        let ui = State::Ready(Value::Table(ui.clone()));
        Ok(Rc::new(Self {
            sandbox,
            scripts,
            pack: RefCell::default(),
            modules: RefCell::new(BTreeMap::from([(Module::Runtime(UI.to_owned()), ui)])),
        }))
    }

    pub fn init(self: &Rc<Self>, lua: &Lua) -> mlua::Result<Table> {
        let init = self.load(lua, Module::Runtime(INIT.to_owned()))?;
        init.as_table()
            .cloned()
            .ok_or_else(|| Error::runtime("init returned no table"))
    }

    /// Runs the entry module, which must return the function that builds the screen.
    pub fn entry(self: &Rc<Self>, lua: &Lua, program: &Program) -> mlua::Result<Function> {
        self.pack.replace(program.sources.clone());
        let value = self.load(lua, Module::Pack(program.entry.clone()))?;
        value.as_function().cloned().ok_or_else(|| {
            let (entry, kind) = (&program.entry, value.type_name());
            Error::runtime(format!(
                "{entry} must return its setup function, not {kind}"
            ))
        })
    }

    fn resolve(&self, from: &Module, name: &str) -> mlua::Result<Module> {
        let refuse = |why: &str| Err(Error::runtime(format!("can't import `{name}`: {why}")));
        if name.starts_with('@') {
            let inside = matches!(from, Module::Runtime(_));
            let private = || refuse("it is private to the engine");
            return match RUNTIME.iter().find(|(known, ..)| *known == name) {
                _ if name == UI && !inside => private(),
                Some((_, false, _)) if !inside => private(),
                Some(_) => Ok(Module::Runtime(name.to_owned())),
                None if name == UI => Ok(Module::Runtime(name.to_owned())),
                None if self.scripts.contains_key(name) => Ok(Module::Plugin(name.to_owned())),
                None => refuse("this app doesn't have it"),
            };
        }
        let Module::Pack(path) = from else {
            return refuse("only packs have files");
        };
        let Some(path) = relative(path, name) else {
            return refuse("a path starts with `./` or `../` and stays in its pack");
        };
        if !self.pack.borrow().contains_key(&path) {
            return refuse("there is no such file");
        }
        Ok(Module::Pack(path))
    }

    fn source(&self, module: &Module) -> Option<Arc<str>> {
        match module {
            Module::Runtime(name) => {
                let found = RUNTIME.iter().find(|(known, ..)| known == name)?;
                Some(found.2.into())
            }
            Module::Plugin(name) => self.scripts.get(name).cloned(),
            Module::Pack(path) => self.pack.borrow().get(path).cloned(),
        }
    }

    /// Runs a module the first time something asks for it.
    fn load(self: &Rc<Self>, lua: &Lua, module: Module) -> mlua::Result<Value> {
        match self.modules.borrow().get(&module) {
            Some(State::Ready(value)) => return Ok(value.clone()),
            Some(State::Running) => {
                let name = module.name();
                return Err(Error::runtime(format!("{name} imports itself")));
            }
            None => {}
        }
        let source = self.source(&module);
        let source =
            source.ok_or_else(|| Error::runtime(format!("there is no file {}", module.name())))?;
        (self.modules.borrow_mut()).insert(module.clone(), State::Running);
        let result = self.run(lua, &module, &source);
        let mut modules = self.modules.borrow_mut();
        match &result {
            Ok(value) => modules.insert(module, State::Ready(value.clone())),
            // Nothing half-built stays, so a later attempt starts from the beginning.
            Err(_) => modules.remove(&module),
        };
        result
    }

    fn run(self: &Rc<Self>, lua: &Lua, module: &Module, source: &str) -> mlua::Result<Value> {
        let (loader, from) = (Rc::downgrade(self), module.clone());
        let require = self.sandbox.function(move |lua, name: String| {
            let loader = loader.upgrade();
            let loader = loader.ok_or_else(|| Error::runtime("the screen is gone"))?;
            loader.load(lua, loader.resolve(&from, &name)?)
        })?;
        let env = self.sandbox.environment(&[("require", &require)])?;
        let value = evaluate(lua, module.name(), source, env)?;
        match &value {
            Value::Nil => {
                let name = module.name();
                return Err(Error::runtime(format!("{name} returns nothing to import")));
            }
            // Importers share it.
            Value::Table(exports) => exports.set_readonly(true),
            _ => {}
        }
        Ok(value)
    }
}

/// `./card` in `screens/home.luau` is `screens/card.luau`.
fn relative(from: &str, name: &str) -> Option<String> {
    if !name.starts_with("./") && !name.starts_with("../") {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in name.split('/') {
        match part {
            "." => {}
            ".." => {
                parts.pop()?;
            }
            "" => return None,
            part => parts.push(part),
        }
    }
    Some(parts.join("/") + ".luau")
}
