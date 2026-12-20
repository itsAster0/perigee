//! Resolves `require`. Nothing is read from disk: a name leads to a source that the engine
//! already holds, or nowhere.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use mlua::{Error, Function, Lua, Table, Value};
use perigee_sdk::Scripts;
use perigee_types::error::FaultCode;
use perigee_types::pack::Program;

use crate::sandbox::{FaultError, Sandbox, evaluate};

/// A script that ships with the engine.
#[derive(Clone, Copy, Debug)]
pub struct RuntimeModule {
    pub name: &'static str,
    pub source: &'static str,
    /// Packs and plugins may import it.
    pub public: bool,
}

macro_rules! runtime {
    ($($public:literal $name:literal)*) => {
        &[$(RuntimeModule {
            name: concat!("@perigee/", $name),
            source: include_str!(concat!("../../../lua/std/", $name, ".luau")),
            public: $public,
        }),*]
    };
}

/// Every script that ships with the engine.
pub const RUNTIME: &[RuntimeModule] = runtime! {
    true "component"
    false "env"
    false "flow"
    false "init"
    false "inspect"
    false "list"
    false "nav"
    false "nodes"
    false "owner"
    false "signals"
    true "std"
    false "streams"
    false "tasks"
    false "theme"
    false "ui"
};
const INIT: &str = "@perigee/init";
/// It gets the functions that Rust provides.
const UI: &str = "@perigee/ui";

fn runtime(name: &str) -> Option<&'static RuntimeModule> {
    RUNTIME.iter().find(|module| module.name == name)
}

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
    host: Table,
    declared: Rc<RefCell<BTreeSet<String>>>,
    pack: RefCell<BTreeMap<String, Arc<str>>>,
    modules: RefCell<BTreeMap<Module, State>>,
}

impl Loader {
    /// `host` holds the functions for the runtime.
    pub fn new(
        sandbox: Rc<Sandbox>,
        scripts: Arc<Scripts>,
        host: Table,
        declared: Rc<RefCell<BTreeSet<String>>>,
    ) -> Result<Rc<Self>, Error> {
        for name in scripts.keys() {
            if runtime(name).is_some() {
                return Err(Error::runtime(format!("a plugin can't be called {name}")));
            }
        }
        Ok(Rc::new(Self {
            sandbox,
            scripts,
            host,
            declared,
            pack: RefCell::default(),
            modules: RefCell::default(),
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
        self.declared
            .replace(program.modules.iter().cloned().collect());
        let value = self.load(lua, Module::Pack(program.entry.clone()))?;
        value.as_function().cloned().ok_or_else(|| {
            let (entry, kind) = (&program.entry, value.type_name());
            Error::runtime(format!(
                "{entry} must return its setup function, not {kind}"
            ))
        })
    }

    fn host_has_module(&self, name: &str) -> mlua::Result<bool> {
        let check: Option<Function> = self.host.raw_get("_is_host_module")?;
        match check {
            Some(function) => function.call(name),
            None => Ok(false),
        }
    }

    fn check_host_module_access(&self, name: &str) -> mlua::Result<()> {
        let check: Option<Function> = self.host.raw_get("_check_module_access")?;
        let Some(function) = check else {
            return Ok(());
        };
        let (code, message): (Option<String>, Option<String>) = function.call(name)?;
        if let Some(code_name) = code {
            let code = FaultCode::named(&code_name).unwrap_or(FaultCode::Denied);
            let why = message.unwrap_or_else(|| "access denied".to_owned());
            return Err(Error::external(FaultError::new(
                code,
                format!("can't import `{name}`: {why}"),
            )));
        }
        Ok(())
    }

    fn resolve(&self, from: &Module, name: &str) -> mlua::Result<Module> {
        let refuse = |why: &str| Err(Error::runtime(format!("can't import `{name}`: {why}")));
        let denied = |why: &str| {
            Err(Error::external(FaultError::denied(format!(
                "can't import `{name}`: {why}"
            ))))
        };
        if name.starts_with('@') {
            let inside = matches!(from, Module::Runtime(_));
            if let Some(module) = runtime(name) {
                return if module.public || inside {
                    Ok(Module::Runtime(name.to_owned()))
                } else {
                    refuse("it is private to the engine")
                };
            }
            if inside {
                return if self.scripts.contains_key(name) {
                    Ok(Module::Plugin(name.to_owned()))
                } else {
                    refuse("this app doesn't have it")
                };
            }
            let declared = self.declared.borrow().contains(name);
            if declared {
                self.check_host_module_access(name)?;
                if !self.host_has_module(name)? {
                    return denied("module is unavailable or not granted");
                }
                if self.scripts.contains_key(name) {
                    return Ok(Module::Plugin(name.to_owned()));
                }
                return denied("module script is unavailable");
            }
            if self.host_has_module(name)? {
                return denied("module is not declared by this pack");
            }
            if self.scripts.contains_key(name) {
                self.check_host_module_access(name)?;
                return Ok(Module::Plugin(name.to_owned()));
            }
            return refuse("this app doesn't have it");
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
            Module::Runtime(name) => runtime(name).map(|module| module.source.into()),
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
        let host = (*module == Module::Runtime(UI.to_owned())).then_some(&self.host);
        let value = evaluate(lua, module.name(), source, env, host)?;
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
