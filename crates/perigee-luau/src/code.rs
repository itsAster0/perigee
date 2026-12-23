//! Compiled scripts that every context of a factory shares, and the files that keep them between
//! launches.
//!
//! Luau runs bytecode without checking it. So nothing here ever comes from a pack: we compile
//! verified sources ourselves, and read back only what we wrote. A file counts when its checksum
//! is right and its key names the same compiler and the same sources.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use perigee_sdk::Scripts;
use perigee_types::pack::{Hash, Program, dependency_bytecode_key};
use perigee_vm::Background;

use crate::sandbox::{BYTECODE_COMPILER_FINGERPRINT, compile_trusted};
use crate::{loader, ui};

/// The bytecode of one module, often a part of a whole file.
#[derive(Clone, Debug)]
pub struct Code {
    bytes: Arc<Vec<u8>>,
    range: Range<usize>,
}

impl Code {
    pub fn as_slice(&self) -> &[u8] {
        &self.bytes[self.range.clone()]
    }
}

impl From<Vec<u8>> for Code {
    fn from(bytes: Vec<u8>) -> Self {
        Self {
            range: 0..bytes.len(),
            bytes: Arc::new(bytes),
        }
    }
}

/// One module. Whoever needs it first compiles it, and the others wait for that. `None` if it
/// doesn't compile: its context then compiles it again and reports the error.
pub type Slot = OnceLock<Option<Code>>;

pub fn compiled<'a>(slot: &'a Slot, source: &str) -> Option<&'a Code> {
    slot.get_or_init(|| compile_trusted(source).ok().map(Code::from))
        .as_ref()
}

/// The scripts of one verified bundle. Its size is bounded by that of the bundle.
#[derive(Debug, Default)]
pub struct BundleCode {
    modules: BTreeMap<String, Slot>,
}

impl BundleCode {
    fn new<'a>(keys: impl Iterator<Item = &'a String>) -> Self {
        Self {
            modules: keys.map(|key| (key.clone(), Slot::new())).collect(),
        }
    }

    pub fn get(&self, key: &str, source: &str) -> Option<&Code> {
        compiled(self.modules.get(key)?, source)
    }
}

#[derive(Debug)]
struct Shared {
    bundle: Hash,
    code: Arc<BundleCode>,
}

#[derive(Debug, Default)]
pub struct CodeStore {
    files: Option<Files>,
    /// Of the bundle that was loaded last. Contexts of another one compile for themselves.
    shared: Mutex<Option<Shared>>,
}

impl CodeStore {
    pub fn in_dir(dir: PathBuf) -> Self {
        Self {
            files: Some(Files(dir.join("perigee-code"))),
            shared: Mutex::default(),
        }
    }

    fn shared(&self) -> MutexGuard<'_, Option<Shared>> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn bundle(&self, program: &Program) -> Option<Arc<BundleCode>> {
        let shared = self.shared();
        let shared = shared.as_ref()?;
        (Some(shared.bundle) == program.bundle).then(|| shared.code.clone())
    }

    /// What is on disk serves at once. The rest is left to the background.
    pub fn prepare_bundle(&self, program: &Program) -> Option<Background> {
        let bundle = program.bundle?;
        if (self.shared().as_ref()).is_some_and(|shared| shared.bundle == bundle) {
            return None;
        }
        let mut sources: BTreeMap<String, Arc<str>> = program.sources.clone();
        for (pack, files) in &program.extra_packs {
            for (path, source) in files {
                sources.insert(dependency_bytecode_key(pack, path), source.clone());
            }
        }
        let code = Arc::new(BundleCode::new(sources.keys()));
        let key = key([bundle.0.as_slice()].into_iter());
        let saved = (self.files.as_ref()).and_then(|files| files.read(APP, key));
        let found = saved.is_some();
        for (name, saved) in saved.into_iter().flatten() {
            if let Some(slot) = code.modules.get(&name) {
                let _ = slot.set(Some(saved));
            }
        }
        *self.shared() = Some(Shared {
            bundle,
            code: code.clone(),
        });
        if found {
            return None;
        }
        let files = self.files.clone();
        // The largest first. A mount that runs meanwhile then waits least, and rarely wants the
        // same module at the same moment.
        let mut sources: Vec<_> = sources.into_iter().collect();
        sources.sort_by_key(|(_, source)| std::cmp::Reverse(source.len()));
        Some(Box::new(move |stop| {
            let mut done = Vec::with_capacity(sources.len());
            for (name, source) in &sources {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(code) = code.get(name, source) {
                    done.push((name.as_str(), code));
                }
            }
            if let Some(files) = files {
                files.write(APP, key, &done);
            }
        }))
    }

    /// The runtime and the scripts of plugins, which every context runs.
    pub fn prepare_runtime(&self, scripts: Arc<Scripts>) -> Background {
        let files = self.files.clone();
        Box::new(move |stop: &AtomicBool| {
            let plugins: Vec<_> = (scripts.iter())
                .map(|(name, source)| (name, source, loader::plugin_slot(source)))
                .collect();
            let ours: Vec<_> = loader::runtime_slots().collect();
            let mut modules: Vec<(&str, &str, &Slot)> = ours;
            modules.push((ui::BRIDGE, ui::BRIDGE_LUA, ui::bridge_slot()));
            modules.extend(
                plugins
                    .iter()
                    .map(|(name, source, slot)| (&***name, &***source, &**slot)),
            );
            let mut found = false;
            let mut id = Hash([0; 32]);
            if let Some(files) = &files {
                let parts = modules
                    .iter()
                    .flat_map(|(name, source, _)| [*name, *source]);
                id = key(parts.map(str::as_bytes));
                let saved = files.read(RUNTIME, id);
                found = saved.is_some();
                let mut saved: BTreeMap<_, _> = saved.into_iter().flatten().collect();
                for (name, _, slot) in &modules {
                    if let Some(code) = saved.remove(*name) {
                        let _ = slot.set(Some(code));
                    }
                }
            }
            let mut done = Vec::with_capacity(modules.len());
            for (name, source, slot) in &modules {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(code) = compiled(slot, source) {
                    done.push((*name, code));
                }
            }
            if let (Some(files), false) = (files, found) {
                files.write(RUNTIME, id, &done);
            }
        })
    }

    /// Frees the bundle's code. Whoever needs a module again compiles it again.
    pub fn trim(&self) {
        if let Some(shared) = &mut *self.shared() {
            shared.code = Arc::new(BundleCode::new(shared.code.modules.keys()));
        }
    }
}

const RUNTIME: &str = "runtime";
const APP: &str = "app";

/// Stands for the compiler and every part, in order.
fn key<'a>(parts: impl Iterator<Item = &'a [u8]>) -> Hash {
    let mut hasher = blake3::Hasher::new();
    for part in [BYTECODE_COMPILER_FINGERPRINT.as_bytes()]
        .into_iter()
        .chain(parts)
    {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    Hash(*hasher.finalize().as_bytes())
}

/// One file for the runtime and one for the bundle, each replaced as a whole. The folder must
/// belong to the app alone, because whoever writes there decides what the app runs.
#[derive(Clone, Debug)]
struct Files(PathBuf);

impl Files {
    const MAGIC: &[u8; 8] = b"PGCODE\x00\x01";
    /// The magic, the checksum of everything after it, and the key.
    const CHECKED: usize = 8 + 32;
    const HEADER: usize = Self::CHECKED + 32;
    /// Room for the largest bundle, whose code is about as large as its source.
    const MAX_BYTES: usize = 32 << 20;

    /// `None` means that it has to be written again.
    fn read(&self, name: &str, key: Hash) -> Option<Vec<(String, Code)>> {
        let mut file = File::open(self.0.join(name)).ok()?;
        let size = usize::try_from(file.metadata().ok()?.len()).ok()?;
        if size > Self::MAX_BYTES {
            return None;
        }
        let mut bytes = Vec::with_capacity(size + 1);
        (&mut file).take(size as u64).read_to_end(&mut bytes).ok()?;
        let checksum = blake3::hash(bytes.get(Self::CHECKED..)?);
        if bytes.get(..8)? != Self::MAGIC
            || bytes.get(8..Self::CHECKED)? != checksum.as_bytes()
            || bytes.get(Self::CHECKED..Self::HEADER)? != key.0
        {
            return None;
        }
        let bytes = Arc::new(bytes);
        let mut rest = Self::HEADER..bytes.len();
        let mut take = |length: usize| {
            let start = rest.start;
            let end = start.checked_add(length).filter(|end| *end <= rest.end)?;
            rest.start = end;
            Some(start..end)
        };
        let mut modules = Vec::new();
        while let Some(lengths) = take(8) {
            let (name, code) = bytes[lengths].split_at(4);
            let length = |bytes: &[u8]| Some(u32::from_le_bytes(bytes.try_into().ok()?) as usize);
            let name = take(length(name)?)?;
            let range = take(length(code)?)?;
            let name = std::str::from_utf8(&bytes[name]).ok()?.to_owned();
            let bytes = bytes.clone();
            modules.push((name, Code { bytes, range }));
        }
        Some(modules)
    }

    /// Without it, the next launch compiles again. So a failure has nobody to tell.
    fn write(&self, name: &str, key: Hash, modules: &[(&str, &Code)]) {
        let _ = self.try_write(name, key, modules);
    }

    fn try_write(&self, name: &str, key: Hash, modules: &[(&str, &Code)]) -> io::Result<()> {
        let mut bytes = vec![0; Self::CHECKED];
        bytes[..8].copy_from_slice(Self::MAGIC);
        bytes.extend_from_slice(&key.0);
        for (name, code) in modules {
            let code = code.as_slice();
            bytes.extend_from_slice(&(name.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&(code.len() as u32).to_le_bytes());
            bytes.extend_from_slice(name.as_bytes());
            bytes.extend_from_slice(code);
        }
        if bytes.len() > Self::MAX_BYTES {
            return Ok(());
        }
        let checksum = blake3::hash(&bytes[Self::CHECKED..]);
        bytes[8..Self::CHECKED].copy_from_slice(checksum.as_bytes());
        fs::create_dir_all(&self.0)?;
        // No sync: the checksum finds a file that a power cut left half-written, and another
        // process that writes the same one.
        let draft = self.0.join(format!("{name}.new"));
        File::create(&draft)?.write_all(&bytes)?;
        fs::rename(draft, self.0.join(name))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let id = (std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let dir = std::env::temp_dir().join(format!("perigee-code-{}-{}", id.0, id.1));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join("perigee-code").join(name)
        }

        fn store(&self) -> CodeStore {
            CodeStore::in_dir(self.0.clone())
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const MAIN: &str = "return require('./other')";

    fn program(bundle: u8) -> Program {
        Program {
            bundle: Some(Hash([bundle; 32])),
            pack: "test".into(),
            entry: "main.luau".into(),
            sources: [("main.luau".into(), MAIN.into())].into(),
            extra_packs: [(
                "lib".into(),
                [
                    ("main.luau".into(), "return 'lib'".into()),
                    ("broken.luau".into(), "return return".into()),
                ]
                .into(),
            )]
            .into(),
            ..Program::default()
        }
    }

    fn run(work: Background) {
        work(&AtomicBool::new(false));
    }

    /// What is ready without compiling.
    fn ready(store: &CodeStore, program: &Program) -> Vec<String> {
        let code = store.bundle(program).expect("the bundle in use");
        let done = |slot: &Slot| slot.get().is_some_and(Option::is_some);
        (code.modules.iter())
            .filter(|(_, slot)| done(slot))
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn all() -> [String; 2] {
        [
            dependency_bytecode_key("lib", "main.luau"),
            "main.luau".into(),
        ]
    }

    #[test]
    fn the_next_launch_reads_what_this_one_compiled() {
        let (dir, program) = (TempDir::new(), program(1));
        let first = dir.store();
        let work = first.prepare_bundle(&program).expect("work to do");
        assert!(ready(&first, &program).is_empty(), "nothing compiles yet");
        run(work);
        assert_eq!(ready(&first, &program), all(), "a broken module is skipped");
        assert!(first.prepare_bundle(&program).is_none(), "already done");

        let next = dir.store();
        assert!(next.prepare_bundle(&program).is_none(), "nothing left");
        assert_eq!(ready(&next, &program), all());
        let code = next.bundle(&program).expect("the bundle in use");
        let main = code.get("main.luau", MAIN).expect("saved");
        assert_eq!(main.as_slice(), compile_trusted(MAIN).unwrap());
    }

    #[test]
    fn another_bundle_shares_nothing() {
        let dir = TempDir::new();
        let store = dir.store();
        run(store.prepare_bundle(&program(1)).expect("work to do"));
        assert!(store.bundle(&program(2)).is_none());
        let loose = Program {
            bundle: None,
            ..program(1)
        };
        assert!(store.bundle(&loose).is_none());
        assert!(store.prepare_bundle(&loose).is_none());

        let next = dir.store();
        run(next.prepare_bundle(&program(2)).expect("not in the file"));
        let last = dir.store();
        assert!(last.prepare_bundle(&program(2)).is_none(), "replaced");
        assert!(dir.store().prepare_bundle(&program(1)).is_some());
        let files = fs::read_dir(dir.file("")).expect("the folder");
        assert_eq!(files.count(), 1, "one file, whatever ran before");
    }

    #[test]
    fn a_damaged_file_is_never_run_and_gets_replaced() {
        let (dir, program) = (TempDir::new(), program(1));
        run(dir.store().prepare_bundle(&program).expect("work to do"));
        let good = fs::read(dir.file(APP)).expect("written");
        let step = (good.len() / 97).max(1);
        let flipped = (0..good.len()).step_by(step).map(|at| {
            let mut bytes = good.clone();
            bytes[at] ^= 0x10;
            bytes
        });
        let cut = (0..good.len()).step_by(step).map(|at| good[..at].to_vec());
        let longer = [good.iter().copied().chain([0]).collect()];
        for bad in flipped.chain(cut).chain(longer) {
            fs::write(dir.file(APP), &bad).expect("write");
            let store = dir.store();
            let work = store.prepare_bundle(&program).expect("work to do");
            assert!(ready(&store, &program).is_empty());
            run(work);
            assert_eq!(fs::read(dir.file(APP)).expect("written"), good);
        }
    }

    /// The checksum is right here, so only the bounds checks are left.
    #[test]
    fn lengths_that_lie_are_refused() {
        let (dir, key) = (TempDir::new(), key([].into_iter()));
        let files = Files(dir.0.clone());
        fs::create_dir_all(&dir.0).expect("a folder");
        for lengths in [[u32::MAX, 0], [0, u32::MAX], [3, 0], [0, 3], [1, 2]] {
            let mut rest = key.0.to_vec();
            rest.extend(lengths.iter().flat_map(|it| it.to_le_bytes()));
            rest.extend([0xff, 0xff]);
            let mut bytes = Files::MAGIC.to_vec();
            bytes.extend(blake3::hash(&rest).as_bytes());
            bytes.extend(rest);
            fs::write(dir.0.join("x"), bytes).expect("write");
            assert!(files.read("x", key).is_none(), "{lengths:?}");
        }
    }

    #[test]
    fn a_stopped_job_writes_nothing() {
        let dir = TempDir::new();
        let work = dir.store().prepare_bundle(&program(1));
        work.expect("work to do")(&AtomicBool::new(true));
        dir.store().prepare_runtime(Arc::default())(&AtomicBool::new(true));
        assert!(!dir.0.exists());
    }

    #[test]
    fn trimming_frees_code_that_compiles_again() {
        let (store, program) = (CodeStore::default(), program(1));
        run(store.prepare_bundle(&program).expect("work to do"));
        let old = Arc::downgrade(&store.bundle(&program).expect("the bundle in use"));
        store.trim();
        assert!(old.upgrade().is_none());
        assert!(ready(&store, &program).is_empty());
        let code = store.bundle(&program).expect("the bundle in use");
        assert!(code.get("main.luau", MAIN).is_some());
    }

    #[test]
    fn the_runtime_file_follows_the_scripts() {
        let dir = TempDir::new();
        let scripts = |source: &str| Arc::new(Scripts::from([("@a/b".into(), source.into())]));
        run(dir.store().prepare_runtime(scripts("return 1")));
        let first = fs::read(dir.file(RUNTIME)).expect("written");
        let names: Vec<_> = (loader::runtime_slots().map(|(name, ..)| name))
            .chain([ui::BRIDGE, "@a/b"])
            .collect();
        let id = Hash(first[Files::CHECKED..Files::HEADER].try_into().unwrap());
        let saved = Files(dir.file("")).read(RUNTIME, id).expect("readable");
        assert!(saved.iter().map(|(name, _)| name).eq(&names));
        run(dir.store().prepare_runtime(scripts("return 1")));
        assert_eq!(fs::read(dir.file(RUNTIME)).expect("kept"), first);
        run(dir.store().prepare_runtime(scripts("return 2")));
        assert_ne!(fs::read(dir.file(RUNTIME)).expect("replaced"), first);
    }

    /// Whoever updates Luau or its patches must change it, or old files would run on the new VM.
    #[test]
    fn the_fingerprint_names_the_linked_luau() {
        let lua = mlua::Lua::new();
        let version: String = lua.globals().raw_get("_VERSION").expect("a version");
        let version = version.trim_start_matches("Luau ");
        let expected = format!("luau-{version}-o1-d1");
        assert_eq!(BYTECODE_COMPILER_FINGERPRINT, expected);
    }
}
