use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Pinned upstream `luau0-src` archive that provides the exact Luau `0.709` sources and
/// `Custom/` shims expected by `mlua 0.11.6`.
const UPSTREAM_VERSION: &str = "0.18.3+luau709";
const UPSTREAM_CRATE_FILE: &str = "luau0-src-0.18.3+luau709.crate";
const UPSTREAM_PREFIX: &str = "luau0-src-0.18.3+luau709";
const UPSTREAM_URL: &str =
    "https://static.crates.io/crates/luau0-src/luau0-src-0.18.3%2Bluau709.crate";
const UPSTREAM_SHA256: &str =
    "e73f7d752fe2ef0a41f132b83d0be154c6ae0ed84967b4df80a16901866be075";

/// Represents the configuration for building Luau artifacts.
pub struct Build {
    out_dir: Option<PathBuf>,
    target: Option<String>,
    host: Option<String>,
    // Max number of Lua stack slots that a C function can use
    max_cstack_size: usize,
    // Use longjmp instead of C++ exceptions
    use_longjmp: bool,
    // Enable code generator (jit)
    enable_codegen: bool,
    // Vector size, must be 3 (default) or 4
    vector_size: usize,
}

/// Represents the artifacts produced by the build process.
pub struct Artifacts {
    lib_dir: PathBuf,
    libs: Vec<String>,
    cpp_stdlib: Option<String>,
    watch_paths: Vec<PathBuf>,
}

impl Default for Build {
    fn default() -> Self {
        Build {
            out_dir: env::var_os("OUT_DIR").map(PathBuf::from),
            target: env::var("TARGET").ok(),
            host: env::var("HOST").ok(),
            max_cstack_size: 1000000,
            use_longjmp: false,
            enable_codegen: false,
            vector_size: 3,
        }
    }
}

impl Build {
    /// Creates a new `Build` instance with default settings.
    pub fn new() -> Build {
        Build::default()
    }

    /// Sets the output directory for the build artifacts.
    ///
    /// Default is the environment variable `OUT_DIR`.
    pub fn out_dir<P: AsRef<Path>>(&mut self, path: P) -> &mut Build {
        self.out_dir = Some(path.as_ref().to_path_buf());
        self
    }

    /// Sets the target architecture for the build.
    ///
    /// Default is the environment variable `TARGET`.
    pub fn target(&mut self, target: &str) -> &mut Build {
        self.target = Some(target.to_string());
        self
    }

    /// Sets the host architecture for the build.
    ///
    /// Default is the environment variable `HOST`.
    pub fn host(&mut self, host: &str) -> &mut Build {
        self.host = Some(host.to_string());
        self
    }

    /// Sets the maximum number of Lua stack slots that a C function can use.
    ///
    /// Default is 1,000,000.
    pub fn set_max_cstack_size(&mut self, size: usize) -> &mut Build {
        self.max_cstack_size = size;
        self
    }

    /// Sets whether to use longjmp instead of C++ exceptions.
    ///
    /// Default is false.
    pub fn use_longjmp(&mut self, r#use: bool) -> &mut Build {
        self.use_longjmp = r#use;
        self
    }

    /// Sets whether to enable the code generator (JIT).
    ///
    /// Default is false.
    pub fn enable_codegen(&mut self, enable: bool) -> &mut Build {
        self.enable_codegen = enable;
        self
    }

    /// Sets the vector size (3 or 4).
    ///
    /// Default is 3.
    pub fn set_vector_size(&mut self, size: usize) -> &mut Build {
        assert!(size == 3 || size == 4, "vector size must be 3 or 4");
        self.vector_size = size;
        self
    }

    /// Fetches (or reuses cached) pinned upstream Luau sources, verifies SHA-256,
    /// unpacks into `OUT_DIR`, applies `patches/*.patch`, and compiles all Luau libs.
    pub fn build(&mut self) -> Artifacts {
        let target = &self.target.as_ref().expect("TARGET is not set")[..];
        let host = &self.host.as_ref().expect("HOST is not set")[..];
        let out_dir = self.out_dir.as_ref().expect("OUT_DIR is not set");
        let build_dir = out_dir.join("luau-build");
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let patches_dir = manifest_dir.join("patches");

        let (luau_dir, watch_paths) = prepare_patched_sources(manifest_dir, &patches_dir, out_dir);

        let common_include_dir = luau_dir.join("Common").join("include");
        let vm_source_dir = luau_dir.join("VM").join("src");
        let vm_include_dir = luau_dir.join("VM").join("include");

        // Cleanup build output directory
        if build_dir.exists() {
            fs::remove_dir_all(&build_dir).unwrap();
        }

        // Configure C++
        let mut config = cc::Build::new();
        config
            .warnings(false)
            .cargo_metadata(false)
            .std("c++17")
            .cpp(true);

        if target.ends_with("emscripten") {
            config.flag_if_supported("-fexceptions");
        }

        // Common defines
        config.define("LUAI_MAXCSTACK", &*self.max_cstack_size.to_string());
        config.define("LUA_VECTOR_SIZE", &*self.vector_size.to_string());
        config.define("LUA_API", "extern \"C\"");

        if self.use_longjmp {
            config.define("LUA_USE_LONGJMP", "1");
        }

        if cfg!(debug_assertions) {
            config.define("LUAU_ENABLE_ASSERT", None);
        } else {
            config.flag_if_supported("-fno-math-errno");
        }

        config.include(&common_include_dir);

        // Build `Ast` library
        let ast_lib_name = "luauast";
        let ast_source_dir = luau_dir.join("Ast").join("src");
        let ast_include_dir = luau_dir.join("Ast").join("include");
        config
            .clone()
            .include(&ast_include_dir)
            .add_files_by_ext_sorted(&ast_source_dir, "cpp")
            .out_dir(&build_dir)
            .compile(ast_lib_name);

        // Build `CodeGen` library
        let codegen_lib_name = "luaucodegen";
        let codegen_source_dir = luau_dir.join("CodeGen").join("src");
        let codegen_include_dir = luau_dir.join("CodeGen").join("include");
        if self.enable_codegen {
            if target.ends_with("emscripten") {
                panic!("codegen (jit) is not supported on emscripten");
            }

            config
                .clone()
                .include(&codegen_include_dir)
                .include(&vm_include_dir)
                .include(&vm_source_dir)
                .define("LUACODEGEN_API", "extern \"C\"")
                .add_files_by_ext_sorted(&codegen_source_dir, "cpp")
                .out_dir(&build_dir)
                .compile(codegen_lib_name);
        }

        // Build `Common` library
        let common_lib_name = "luaucommon";
        let common_source_dir = luau_dir.join("Common").join("src");
        config
            .clone()
            .include(&common_include_dir)
            .add_files_by_ext_sorted(&common_source_dir, "cpp")
            .out_dir(&build_dir)
            .compile(common_lib_name);

        // Build `Compiler` library
        let compiler_lib_name = "luaucompiler";
        let compiler_source_dir = luau_dir.join("Compiler").join("src");
        let compiler_include_dir = luau_dir.join("Compiler").join("include");
        config
            .clone()
            .include(&compiler_include_dir)
            .include(&ast_include_dir)
            .define("LUACODE_API", "extern \"C\"")
            .add_files_by_ext_sorted(&compiler_source_dir, "cpp")
            .out_dir(&build_dir)
            .compile(compiler_lib_name);

        // Build `Config` library
        let config_lib_name = "luauconfig";
        let config_source_dir = luau_dir.join("Config").join("src");
        let config_include_dir = luau_dir.join("Config").join("include");
        config
            .clone()
            .include(&config_include_dir)
            .include(&ast_include_dir)
            .include(&compiler_include_dir)
            .include(&vm_include_dir)
            .add_files_by_ext_sorted(&config_source_dir, "cpp")
            .out_dir(&build_dir)
            .compile(config_lib_name);

        // Build customization library
        let custom_lib_name = "luaucustom";
        let custom_source_dir = luau_dir.join("Custom").join("src");
        config
            .clone()
            .include(&vm_include_dir)
            .include(&vm_source_dir)
            .add_files_by_ext_sorted(&custom_source_dir, "cpp")
            .out_dir(&build_dir)
            .compile(custom_lib_name);

        // Build `Require` library
        let require_lib_name = "luaurequire";
        let require_source_dir = luau_dir.join("Require").join("src");
        let require_include_dir = luau_dir.join("Require").join("include");
        config
            .clone()
            .include(&require_include_dir)
            .include(&ast_include_dir)
            .include(&config_include_dir)
            .include(&vm_include_dir)
            .add_files_by_ext_sorted(&require_source_dir, "cpp")
            .out_dir(&build_dir)
            .compile(require_lib_name);

        // Build VM
        let vm_lib_name = "luauvm";
        config
            .clone()
            .include(&vm_include_dir)
            .add_files_by_ext_sorted(&vm_source_dir, "cpp")
            .out_dir(&build_dir)
            .compile(vm_lib_name);

        let mut artifacts = Artifacts {
            lib_dir: build_dir,
            libs: vec![
                vm_lib_name.to_string(),
                compiler_lib_name.to_string(),
                ast_lib_name.to_string(),
                common_lib_name.to_string(),
                config_lib_name.to_string(),
                custom_lib_name.to_string(),
                require_lib_name.to_string(),
            ],
            cpp_stdlib: Self::get_cpp_link_stdlib(target, host),
            watch_paths,
        };

        if self.enable_codegen {
            artifacts.libs.push(codegen_lib_name.to_string());
        }

        artifacts
    }

    fn get_cpp_link_stdlib(target: &str, host: &str) -> Option<String> {
        let kind = if host == target { "HOST" } else { "TARGET" };
        let res = env::var(format!("CXXSTDLIB_{target}"))
            .or_else(|_| env::var(format!("CXXSTDLIB_{}", target.replace('-', "_"))))
            .or_else(|_| env::var(format!("{kind}_CXXSTDLIB")))
            .or_else(|_| env::var("CXXSTDLIB"))
            .ok();
        if res.is_some() {
            return res;
        }

        if target.contains("msvc") {
            None
        } else if target.contains("apple") | target.contains("freebsd") | target.contains("openbsd")
        {
            Some("c++".to_string())
        } else if target.contains("android") {
            Some("c++_shared".to_string())
        } else {
            Some("stdc++".to_string())
        }
    }
}

impl Artifacts {
    pub fn lib_dir(&self) -> &Path {
        &self.lib_dir
    }

    pub fn libs(&self) -> &[String] {
        &self.libs
    }

    pub fn print_cargo_metadata(&self) {
        println!("cargo:rustc-link-search=native={}", self.lib_dir.display());
        for lib in &self.libs {
            println!("cargo:rustc-link-lib=static={lib}");
        }
        if let Some(ref cpp_stdlib) = self.cpp_stdlib {
            println!("cargo:rustc-link-lib={cpp_stdlib}");
        }
        if let Some(version) = self.version() {
            println!("cargo:rustc-env=LUAU_VERSION={version}");
        }
        println!("cargo:rerun-if-env-changed=PERIGEE_LUAU_CRATE");
        for path in &self.watch_paths {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }

    pub fn version(&self) -> Option<String> {
        let pkg_version = env!("CARGO_PKG_VERSION");
        let (_, luau_version) = pkg_version.split_once("+luau")?;
        Some(format!("0.{luau_version}"))
    }
}

fn prepare_patched_sources(
    manifest_dir: &Path,
    patches_dir: &Path,
    out_dir: &Path,
) -> (PathBuf, Vec<PathBuf>) {
    let crate_archive = resolve_upstream_crate(manifest_dir);
    verify_sha256(&crate_archive, UPSTREAM_SHA256);

    let unpacked_root = out_dir.join("luau-src");
    if unpacked_root.exists() {
        fs::remove_dir_all(&unpacked_root).expect("remove previous unpacked luau-src");
    }
    fs::create_dir_all(&unpacked_root).expect("create unpacked luau-src directory");

    let member = format!("{UPSTREAM_PREFIX}/luau");
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(&crate_archive)
        .arg("-C")
        .arg(&unpacked_root)
        .arg("--strip-components=1")
        .arg(&member)
        .status()
        .expect("run tar to extract luau0-src archive");
    assert!(
        status.success(),
        "failed to extract {member} from {}",
        crate_archive.display()
    );

    let luau_dir = unpacked_root.join("luau");
    assert!(
        luau_dir.is_dir(),
        "expected extracted Luau directory at {}",
        luau_dir.display()
    );

    let mut patches: Vec<PathBuf> = fs::read_dir(patches_dir)
        .unwrap_or_else(|e| panic!("read patches dir {}: {e}", patches_dir.display()))
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("patch"))
        .collect();
    patches.sort();
    assert!(
        !patches.is_empty(),
        "expected at least one .patch file in {}",
        patches_dir.display()
    );

    for patch in &patches {
        let output = Command::new("patch")
            .arg("-p1")
            .arg("--batch")
            .arg("--forward")
            .arg("-d")
            .arg(&luau_dir)
            .arg("-i")
            .arg(patch)
            .output()
            .unwrap_or_else(|e| panic!("run patch for {}: {e}", patch.display()));
        assert!(
            output.status.success(),
            "failed to apply Luau patch {}:\nstdout:\n{}\nstderr:\n{}",
            patch.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let mut watch_paths = vec![patches_dir.to_path_buf()];
    watch_paths.extend(patches);
    (luau_dir, watch_paths)
}

fn resolve_upstream_crate(manifest_dir: &Path) -> PathBuf {
    if let Ok(explicit) = env::var("PERIGEE_LUAU_CRATE") {
        let path = PathBuf::from(explicit);
        assert!(
            path.is_file(),
            "PERIGEE_LUAU_CRATE does not exist: {}",
            path.display()
        );
        return path;
    }

    // Repo-local cache inside `target/luau-cache/` (gitignored).
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(manifest_dir);
    let cache_dir = repo_root.join("target").join("luau-cache");
    let cached = cache_dir.join(UPSTREAM_CRATE_FILE);
    if cached.is_file() {
        return cached;
    }

    // Reuse Cargo's own registry cache if already fetched (works 100% offline).
    if let Some(from_cargo) = find_in_cargo_cache() {
        return from_cargo;
    }

    // Otherwise download the pinned archive from crates.io into `target/luau-cache/`.
    fs::create_dir_all(&cache_dir).expect("create target/luau-cache directory");
    let tmp = cache_dir.join(format!("{UPSTREAM_CRATE_FILE}.{}.tmp", std::process::id()));
    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--retry",
            "3",
            "--retry-delay",
            "1",
            "-o",
        ])
        .arg(&tmp)
        .arg(UPSTREAM_URL)
        .status()
        .expect("run curl to fetch pinned luau0-src crate");
    if !status.success() {
        let _ = fs::remove_file(&tmp);
        panic!(
            "failed to download pinned luau0-src {UPSTREAM_VERSION} from {UPSTREAM_URL}. \
             Set PERIGEE_LUAU_CRATE to a local copy of {UPSTREAM_CRATE_FILE} for offline builds."
        );
    }
    verify_sha256(&tmp, UPSTREAM_SHA256);
    if let Err(err) = fs::rename(&tmp, &cached) {
        // Another parallel build may have won the race; clean up tmp if cached now exists.
        let _ = fs::remove_file(&tmp);
        if !cached.is_file() {
            panic!("failed to move downloaded luau0-src into cache: {err}");
        }
    }
    cached
}

fn find_in_cargo_cache() -> Option<PathBuf> {
    let cargo_home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")))?;
    let registry_cache = cargo_home.join("registry").join("cache");
    let entries = fs::read_dir(registry_cache).ok()?;
    for entry in entries.flatten() {
        let candidate = entry.path().join(UPSTREAM_CRATE_FILE);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn verify_sha256(path: &Path, expected: &str) {
    let output = Command::new("shasum")
        .args(["-a", "256"])
        .arg(path)
        .output()
        .or_else(|_| Command::new("sha256sum").arg(path).output())
        .expect("run shasum or sha256sum to verify luau0-src archive checksum");
    assert!(
        output.status.success(),
        "checksum tool failed on {}",
        path.display()
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let actual = stdout.split_whitespace().next().unwrap_or("");
    assert_eq!(
        actual,
        expected,
        "SHA-256 mismatch for {}: expected {expected}, got {actual}",
        path.display()
    );
}

trait AddFilesByExt {
    fn add_files_by_ext_sorted(&mut self, dir: &Path, ext: &str) -> &mut Self;
}

impl AddFilesByExt for cc::Build {
    fn add_files_by_ext_sorted(&mut self, dir: &Path, ext: &str) -> &mut Self {
        let mut sources: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension() == Some(ext.as_ref()))
            .map(|e| e.path())
            .collect();

        sources.sort();

        for source in sources {
            self.file(source);
        }

        self
    }
}
