//! Resolves `require`. Nothing is read from disk: a name leads to a source that the engine
//! already holds, or nowhere.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use mlua::{Error, Function, Lua, Table, Value};
use perigee_sdk::Scripts;
use perigee_types::error::FaultCode;
use perigee_types::pack::{PackPolicy, Program, dependency_bytecode_key};

use crate::sandbox::{
    FaultError, Sandbox, compile_trusted, evaluate, evaluate_bytecode, should_enable_native,
};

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
    false "methods"
    false "nav"
    false "nodes"
    false "owner"
    true "queue"
    false "signals"
    true "std"
    false "streams"
    false "tasks"
    false "theme"
    false "ui"
};
const INIT: &str = "@perigee/init";
const INSPECT: &str = "@perigee/inspect";
const METHODS: &str = "@perigee/methods";
/// It gets the functions that Rust provides.
const UI: &str = "@perigee/ui";

fn runtime_index(name: &str) -> Option<usize> {
    RUNTIME.iter().position(|module| module.name == name)
}

fn runtime(name: &str) -> Option<&'static RuntimeModule> {
    runtime_index(name).map(|index| &RUNTIME[index])
}

fn runtime_bytecode(index: usize) -> &'static [u8] {
    static CACHE: [OnceLock<Vec<u8>>; RUNTIME.len()] = [const { OnceLock::new() }; RUNTIME.len()];
    CACHE[index].get_or_init(|| {
        compile_trusted(RUNTIME[index].source).unwrap_or_else(|err| {
            panic!("embedded {} failed to compile: {err}", RUNTIME[index].name)
        })
    })
}

/// Process-wide bounded bytecode cache for host-registered plugin scripts (such as
/// `@perigee/builtins`). Untrusted pack scripts never use this cache; they stay in the
/// per-context [`SourceCache`].
fn plugin_bytecode(source: &str) -> Option<Arc<[u8]>> {
    const MAX_PLUGINS: usize = 64;
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<[u8]>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(bytes) = guard.get(source)
    {
        return Some(bytes.clone());
    }
    let compiled: Arc<[u8]> = compile_trusted(source).ok()?.into();
    if let Ok(mut guard) = cache.lock()
        && guard.len() < MAX_PLUGINS
    {
        guard.insert(source.to_owned(), compiled.clone());
    }
    Some(compiled)
}

/// Whose code is asking. It decides what there is to find.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Module {
    Runtime(String),
    Plugin(String),
    /// By its path in the entry pack.
    Pack(String),
    /// By `(pack_id, path)` in a secondary code pack inside the same verified bundle.
    ExtraPack {
        pack: String,
        path: String,
    },
}

impl Module {
    /// As messages show it.
    fn name(&self) -> String {
        match self {
            Self::Runtime(name) | Self::Plugin(name) | Self::Pack(name) => name.clone(),
            Self::ExtraPack { pack, path } => format!("{pack}/{path}"),
        }
    }

    /// Key used when looking up locally-compiled trusted bytecode in `Program::compiled_bytecode`.
    fn cache_key(&self) -> Option<String> {
        match self {
            Self::Pack(path) => Some(path.clone()),
            Self::ExtraPack { pack, path } => Some(dependency_bytecode_key(pack, path)),
            Self::Runtime(_) | Self::Plugin(_) => None,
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
    debug: bool,
    factory_native: bool,
    declared: Rc<RefCell<BTreeSet<String>>>,
    program: OnceCell<Program>,
    modules: RefCell<BTreeMap<Module, State>>,
    release_inspect_stub: RefCell<Option<Value>>,
}

impl Loader {
    /// `host` holds the functions for the runtime.
    pub fn new(
        sandbox: Rc<Sandbox>,
        scripts: Arc<Scripts>,
        host: Table,
        debug: bool,
        factory_native: bool,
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
            debug,
            factory_native,
            declared,
            program: OnceCell::new(),
            modules: RefCell::default(),
            release_inspect_stub: RefCell::default(),
        }))
    }

    #[cfg(test)]
    pub fn loaded_runtime_modules(&self) -> Vec<String> {
        self.modules
            .borrow()
            .keys()
            .filter_map(|module| match module {
                Module::Runtime(name) => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn init(self: &Rc<Self>, lua: &Lua) -> mlua::Result<Table> {
        let init = self.load(lua, Module::Runtime(INIT.to_owned()))?;
        init.as_table()
            .cloned()
            .ok_or_else(|| Error::runtime("init returned no table"))
    }

    /// What makes the functions behind the methods of handles.
    pub fn handle_methods(self: &Rc<Self>, lua: &Lua) -> mlua::Result<Function> {
        let make = self.load(lua, Module::Runtime(METHODS.to_owned()))?;
        make.as_function()
            .cloned()
            .ok_or_else(|| Error::runtime("methods returned no function"))
    }

    /// Runs the entry module, which must return the function that builds the screen.
    pub fn entry(self: &Rc<Self>, lua: &Lua, program: &Program) -> mlua::Result<Function> {
        self.program
            .set(program.clone())
            .map_err(|_| Error::runtime("a context mounts one program"))?;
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

    fn policy(&self, module: &Module) -> Option<&PackPolicy> {
        let program = self.program.get()?;
        let id = match module {
            Module::Pack(_) => &program.pack,
            Module::ExtraPack { pack, .. } => pack,
            _ => return None,
        };
        program.pack_policies.get(id)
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
                if self
                    .policy(from)
                    .is_some_and(|policy| !policy.modules.iter().any(|m| m == name))
                {
                    return denied("module is not declared by this pack");
                }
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
                return Ok(Module::Plugin(name.to_owned()));
            }
            if matches!(from, Module::Pack(_) | Module::ExtraPack { .. })
                && let Some(resolved) = self.resolve_pack(name)
            {
                return resolved;
            }
            return refuse("this app doesn't have it");
        }
        let (path, pack) = match from {
            Module::Pack(path) => (path, None),
            Module::ExtraPack { pack, path } => (path, Some(pack)),
            _ => return refuse("only packs have files"),
        };
        let Some(path) = relative(path, name) else {
            return refuse("a path starts with `./` or `../` and stays in its pack");
        };
        let module = match pack {
            None => Module::Pack(path),
            Some(pack) => Module::ExtraPack {
                pack: pack.clone(),
                path,
            },
        };
        if self.source(&module).is_none() {
            return refuse("there is no such file");
        }
        Ok(module)
    }

    fn resolve_pack(&self, name: &str) -> Option<mlua::Result<Module>> {
        let program = self.program.get()?;
        let ids = program
            .extra_packs
            .keys()
            .chain(std::iter::once(&program.pack))
            .map(String::as_str);
        let (pack, sub) = pack_import(name, ids)?;
        let error = |why: &str| Error::runtime(format!("can't import `{name}`: {why}"));
        let path = match sub {
            Some(sub) => match cross_pack_path(sub) {
                Some(path) => path,
                None => return Some(Err(error("invalid cross-pack path"))),
            },
            None if pack == program.pack => program.entry.clone(),
            None => match program.pack_entries.get(pack) {
                Some(path) => path.clone(),
                None => return Some(Err(error("pack has no entry module"))),
            },
        };
        let module = if pack == program.pack {
            Module::Pack(path)
        } else {
            Module::ExtraPack {
                pack: pack.to_owned(),
                path,
            }
        };
        Some(
            self.source(&module)
                .map(|_| module)
                .ok_or_else(|| error("there is no such file")),
        )
    }

    fn source(&self, module: &Module) -> Option<Arc<str>> {
        match module {
            Module::Runtime(name) => runtime(name).map(|module| module.source.into()),
            Module::Plugin(name) => self.scripts.get(name).cloned(),
            Module::Pack(path) => self.program.get()?.sources.get(path).cloned(),
            Module::ExtraPack { pack, path } => self
                .program
                .get()?
                .extra_packs
                .get(pack)?
                .get(path)
                .cloned(),
        }
    }

    fn release_inspect_stub(&self, lua: &Lua) -> mlua::Result<Value> {
        if let Some(stub) = self.release_inspect_stub.borrow().as_ref() {
            return Ok(stub.clone());
        }
        let table = lua.create_table_with_capacity(0, 2)?;
        table.raw_set("enabled", false)?;
        table.raw_set("snapshot", self.sandbox.function(|_, ()| Ok(Value::Nil))?)?;
        table.set_readonly(true);
        let value = Value::Table(table);
        *self.release_inspect_stub.borrow_mut() = Some(value.clone());
        Ok(value)
    }

    /// Runs a module the first time something asks for it.
    fn load(self: &Rc<Self>, lua: &Lua, module: Module) -> mlua::Result<Value> {
        // In release mode, never compile or execute `inspect.luau` even if an unedited
        // runtime module imports it behind `host.debug` guards.
        if !self.debug && matches!(&module, Module::Runtime(name) if name == INSPECT) {
            return self.release_inspect_stub(lua);
        }
        match self.modules.borrow().get(&module) {
            Some(State::Ready(value)) => return Ok(value.clone()),
            Some(State::Running) => {
                let name = module.name();
                return Err(Error::runtime(format!("{name} imports itself")));
            }
            None => {}
        }
        (self.modules.borrow_mut()).insert(module.clone(), State::Running);
        let result = self.run(lua, &module);
        let mut modules = self.modules.borrow_mut();
        match &result {
            Ok(value) => modules.insert(module, State::Ready(value.clone())),
            // Nothing half-built stays, so a later attempt starts from the beginning.
            Err(_) => modules.remove(&module),
        };
        result
    }

    fn run(self: &Rc<Self>, lua: &Lua, module: &Module) -> mlua::Result<Value> {
        let (loader, from) = (Rc::downgrade(self), module.clone());
        let require = self.sandbox.function(move |lua, name: String| {
            let loader = loader.upgrade();
            let loader = loader.ok_or_else(|| Error::runtime("the screen is gone"))?;
            loader.load(lua, loader.resolve(&from, &name)?)
        })?;
        let env = self.sandbox.environment(&[("require", &require)])?;
        let host = (*module == Module::Runtime(UI.to_owned())).then_some(&self.host);
        let value = match module {
            Module::Runtime(name) => {
                let index = runtime_index(name)
                    .ok_or_else(|| Error::runtime(format!("there is no file {name}")))?;
                evaluate_bytecode(lua, name, runtime_bytecode(index), env, host)?
            }
            Module::Plugin(_) => {
                let name = module.name();
                let source = self
                    .source(module)
                    .ok_or_else(|| Error::runtime(format!("there is no file {name}")))?;
                if let Some(bytecode) = plugin_bytecode(&source) {
                    evaluate_bytecode(lua, &name, &bytecode, env, host)?
                } else {
                    evaluate(lua, &name, &source, env, host)?
                }
            }
            Module::Pack(_) | Module::ExtraPack { .. } => {
                let name = module.name();
                let program = self
                    .program
                    .get()
                    .ok_or_else(|| Error::runtime("no mounted program"))?;
                let source = self
                    .source(module)
                    .ok_or_else(|| Error::runtime(format!("there is no file {name}")))?;
                let preference = self.policy(module).map_or(program.codegen, |p| p.codegen);
                let enable_native = should_enable_native(self.factory_native, preference, &source);
                #[cfg(feature = "codegen")]
                lua.enable_jit(enable_native);
                #[cfg(not(feature = "codegen"))]
                let _ = enable_native;

                let eval_result = if let Some(key) = module.cache_key()
                    && let Some(bytecode) = program.compiled_bytecode.get(&key)
                {
                    evaluate_bytecode(lua, &name, bytecode, env, host)
                } else {
                    evaluate(lua, &name, &source, env, host)
                };

                #[cfg(feature = "codegen")]
                lua.enable_jit(self.factory_native);

                eval_result?
            }
        };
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

/// Resolve the most specific configured ID on a segment boundary, including scoped IDs.
pub fn pack_import<'a, 'b>(
    name: &'a str,
    ids: impl Iterator<Item = &'b str>,
) -> Option<(&'b str, Option<&'a str>)> {
    let name = name.strip_prefix('@')?;
    ids.filter_map(|id| {
        let alias = id.strip_prefix('@').unwrap_or(id);
        let rest = name.strip_prefix(alias)?;
        let sub = if rest.is_empty() {
            None
        } else {
            Some(rest.strip_prefix('/')?)
        };
        Some((id, sub))
    })
    .max_by_key(|(id, _)| id.len())
}

/// A cross-pack path is absolute within the named pack and has no traversal segments.
pub fn cross_pack_path(sub: &str) -> Option<String> {
    let stem = sub.strip_suffix(".luau").unwrap_or(sub);
    if stem.len() > 251
        || stem.contains(['\\', '\0', ':'])
        || stem.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return None;
    }
    Some(format!("{stem}.luau"))
}
