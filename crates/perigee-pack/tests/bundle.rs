//! Only complete, unchanged and compatible bundles become snapshots.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use perigee_builtins::{BundledAssets, Components};
use perigee_pack::*;
use perigee_sdk::{BundleRequest, ProviderError, RegistryBuilder};
use perigee_types::pack::*;
use perigee_types::schema::Platform;
use perigee_types::{Version, VersionRange};

fn range(text: &str) -> VersionRange {
    text.parse().expect("a range")
}

fn installed() -> Installed {
    Installed {
        api: Version::new(0, 1),
        sdk: Version::new(0, 1),
        std: Version::new(1, 2),
        platform: Platform::Android,
        components: [("@perigee/view".to_owned(), Version::new(1, 0))].into(),
        modules: [("@acme/html".to_owned(), Version::new(2, 1))].into(),
    }
}

fn manifest(id: &str) -> PackManifest {
    PackManifest {
        id: id.to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: range("0.1..1.0"),
        sdk: range("0.1..1.0"),
        std: range("1.0..2.0"),
        components: [("@perigee/view".to_owned(), range("1.0..2.0"))].into(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: BTreeMap::new(),
        optional: BTreeMap::new(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    }
}

fn cards() -> PackSource {
    PackSource {
        manifest: manifest("cards"),
        files: vec![
            (
                "main.luau".to_owned(),
                b"return require(\"./lib/row\")\n".to_vec(),
            ),
            ("lib/row.luau".to_owned(), b"return nil\n".to_vec()),
            ("logo.png".to_owned(), vec![0, 159, 146, 150]),
        ],
    }
}

fn with(change: impl FnOnce(&mut PackSource)) -> Candidate {
    let mut source = cards();
    change(&mut source);
    bundle("cards", vec![source])
}

/// Changes a manifest after it was built, and seals the result again.
fn forged(change: impl FnOnce(&mut PackManifest)) -> Candidate {
    let mut candidate = with(|_| {});
    let mut manifest = PackManifest::decode(&candidate.packs[0].manifest).expect("valid");
    change(&mut manifest);
    candidate.packs[0].manifest = manifest.encode();
    candidate.manifest = BundleManifest {
        entry: "cards".to_owned(),
        packs: vec![BundleMember {
            id: "cards".to_owned(),
            hash: hash(&candidate.packs[0].manifest),
        }],
    }
    .encode();
    candidate
}

fn refused(candidate: Candidate) -> PackError {
    verify(candidate, &installed()).expect_err("an invalid bundle")
}

#[test]
fn a_complete_bundle_becomes_a_program() {
    let snapshot = verify(with(|_| {}), &installed()).expect("a valid bundle");
    let program = snapshot.program(&installed());
    assert_eq!(
        (program.pack.as_str(), program.entry.as_str()),
        ("cards", "main.luau")
    );
    // Only sources reach the VM.
    assert_eq!(
        program.sources.keys().collect::<Vec<_>>(),
        ["lib/row.luau", "main.luau"]
    );
    assert_eq!(
        snapshot.file("cards", "logo.png").map(|bytes| bytes.len()),
        Some(4)
    );
}

#[test]
fn hashes_are_fixed_and_ignore_order() {
    let hash_of = |candidate: Candidate| verify(candidate, &installed()).expect("valid").hash();
    let first = hash_of(with(|_| {}));
    assert_eq!(first, hash_of(with(|source| source.files.reverse())));
    // Changing this changes the identity of every bundle that exists.
    assert_eq!(
        first.to_string(),
        "319b7b7ea38bdf8e3b5350041c0993b740a9d523b4f65be008895c5b2279bb99"
    );
    let changed = hash_of(with(|source| source.files[1].1.push(b' ')));
    assert_ne!(first, changed);
    let candidate = with(|_| {});
    assert_eq!(Candidate::decode(&candidate.encode()), Ok(candidate));
}

#[test]
fn unrelated_additions_do_not_matter() {
    let mut newer = installed();
    newer
        .components
        .insert("@acme/map".to_owned(), Version::new(3, 0));
    newer
        .components
        .insert("@perigee/view".to_owned(), Version::new(1, 4));
    assert!(verify(with(|_| {}), &newer).is_ok());
}

#[test]
fn every_requirement_is_checked_by_name() {
    type Change = fn(&mut PackManifest);
    let cases: [(&str, Change); 7] = [
        (
            "cards needs engine API 0.2..1.0, but this app has 0.1",
            |m| m.api = range("0.2..1.0"),
        ),
        ("cards needs SDK 0.2..1.0, but this app has 0.1", |m| {
            m.sdk = range("0.2..1.0")
        }),
        (
            "cards needs standard library 1.0..1.2, but this app has 1.2",
            |m| m.std = range("1.0..1.2"),
        ),
        (
            "cards needs @perigee/view 2.0..3.0, but this app has 1.0",
            |m| {
                m.components
                    .insert("@perigee/view".to_owned(), range("2.0..3.0"));
            },
        ),
        (
            "cards needs @acme/map 1.0..2.0, which this app doesn't have",
            |m| {
                m.components
                    .insert("@acme/map".to_owned(), range("1.0..2.0"));
            },
        ),
        (
            "cards needs @acme/html 1.0..2.0, but this app has 2.1",
            |m| {
                m.modules.insert("@acme/html".to_owned(), range("1.0..2.0"));
            },
        ),
        (
            "cards needs @acme/pdf 1.0..2.0, which this app doesn't have",
            |m| {
                m.modules.insert("@acme/pdf".to_owned(), range("1.0..2.0"));
            },
        ),
    ];
    for (message, change) in cases {
        let error = refused(with(|source| change(&mut source.manifest)));
        assert_eq!(error.to_string(), message);
    }
}

#[test]
fn optional_modules_may_be_absent() {
    let candidate = with(|source| {
        source.manifest.optional = [
            ("@acme/html".to_owned(), range("2.0..3.0")),
            ("@acme/pdf".to_owned(), range("1.0..2.0")),
        ]
        .into();
    });
    let snapshot = verify(candidate, &installed()).expect("both are optional");
    assert_eq!(snapshot.program(&installed()).modules, ["@acme/html"]);
}

#[test]
fn paths_that_could_escape_are_refused() {
    for path in [
        "/main.luau",
        "../main.luau",
        "a/../main.luau",
        "a\\b.luau",
        "a\0b",
        "",
        "a//b",
        "./a",
        "c:/a",
        "a/",
    ] {
        let candidate = with(|source| source.files[2].0 = path.to_owned());
        let bad = PackError::BadPath {
            pack: "cards".to_owned(),
            path: path.to_owned(),
        };
        assert_eq!(refused(candidate), bad, "{path:?}");
    }
}

#[test]
fn missing_extra_duplicate_and_damaged_files_are_refused() {
    let at = |path: &str| ("cards".to_owned(), path.to_owned());
    let mut missing = with(|_| {});
    missing.packs[0].files.remove(0);
    let (pack, path) = at("lib/row.luau");
    assert_eq!(refused(missing), PackError::MissingFile { pack, path });

    let mut extra = with(|_| {});
    extra.packs[0].files.push(("notes.txt".to_owned(), vec![]));
    let (pack, path) = at("notes.txt");
    assert_eq!(refused(extra), PackError::UnlistedFile { pack, path });

    let (pack, path) = at("logo.png");
    let twice = with(|source| source.files.push(source.files[2].clone()));
    assert_eq!(refused(twice), PackError::DuplicatePath { pack, path });
    let (pack, path) = at("lib/row.luau");
    let listed_twice = forged(|manifest| manifest.files.push(manifest.files[0].clone()));
    assert_eq!(
        refused(listed_twice),
        PackError::DuplicatePath { pack, path }
    );

    for change in [
        |bytes: &mut Vec<u8>| bytes[0] ^= 1,
        |bytes: &mut Vec<u8>| bytes.push(0),
    ] {
        let mut damaged = with(|_| {});
        change(&mut damaged.packs[0].files[2].1);
        let (pack, path) = at("main.luau");
        let found = refused(damaged);
        let logo = PackError::Corrupt {
            pack: pack.clone(),
            path: "logo.png".to_owned(),
        };
        assert!(
            found == logo || found == PackError::Corrupt { pack, path },
            "{found:?}"
        );
    }
}

#[test]
fn bundle_membership_is_exact() {
    let mut altered = with(|_| {});
    let last = altered.packs[0].manifest.len() - 1;
    altered.packs[0].manifest[last] ^= 1;
    assert_eq!(refused(altered), PackError::MissingPack("cards".to_owned()));

    let mut extra = with(|_| {});
    let other = bundle(
        "other",
        vec![PackSource {
            manifest: manifest("other"),
            ..cards()
        }],
    );
    let hash = hash(&other.packs[0].manifest);
    extra.packs.extend(other.packs);
    assert_eq!(refused(extra), PackError::UnlistedPack(hash));

    let elsewhere = bundle("home", vec![cards()]);
    assert_eq!(
        refused(elsewhere),
        PackError::MissingPack("home".to_owned())
    );

    let mut named = with(|_| {});
    let member = BundleMember {
        id: "cards2".to_owned(),
        hash: self::hash_of(&named),
    };
    named.manifest = BundleManifest {
        entry: "cards2".to_owned(),
        packs: vec![member],
    }
    .encode();
    assert_eq!(refused(named), PackError::MissingPack("cards2".to_owned()));

    let mut broken = with(|_| {});
    broken.manifest.truncate(5);
    assert!(matches!(refused(broken), PackError::Malformed { .. }));
}

fn hash_of(candidate: &Candidate) -> Hash {
    hash(&candidate.packs[0].manifest)
}

#[test]
fn entries_and_data_packs_are_checked() {
    let why = |candidate| match refused(candidate) {
        PackError::BadEntry { why, .. } => why,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        why(with(|s| s.manifest.entry = None)),
        "a code pack needs an entry"
    );
    assert_eq!(
        why(with(|s| s.manifest.entry = Some("home.luau".to_owned()))),
        "the entry isn't in the pack"
    );
    assert_eq!(
        why(with(|s| s.manifest.entry = Some("logo.png".to_owned()))),
        "the entry isn't a Luau file"
    );

    let data = |files: Vec<(String, Vec<u8>)>, entry: Option<String>| {
        let manifest = PackManifest {
            kind: PackKind::Data,
            entry,
            ..manifest("art")
        };
        bundle("cards", vec![cards(), PackSource { manifest, files }])
    };
    let logo = || vec![cards().files.remove(2)];
    assert!(verify(data(logo(), None), &installed()).is_ok());
    assert_eq!(
        why(data(logo(), Some("logo.png".to_owned()))),
        "a data pack can't have an entry"
    );
    let (pack, path) = ("art".to_owned(), "main.luau".to_owned());
    assert_eq!(
        refused(data(vec![cards().files.remove(0)], None)),
        PackError::NotSource { pack, path }
    );
    let mut first = data(logo(), None);
    let manifest = BundleManifest::decode(&first.manifest).expect("valid");
    first.manifest = BundleManifest {
        entry: "art".to_owned(),
        ..manifest
    }
    .encode();
    assert_eq!(why(first), "a data pack can't be the entry");
}

#[test]
fn bytecode_is_refused() {
    // Luau's format starts with its version, 6 today.
    for bytes in [
        vec![6, 3, 0],
        vec![0, b'x'],
        vec![0xFF, 0xFE],
        b"return 1\0".to_vec(),
    ] {
        let candidate = with(|source| source.files[1].1 = bytes);
        let (pack, path) = ("cards".to_owned(), "lib/row.luau".to_owned());
        assert_eq!(refused(candidate), PackError::NotSource { pack, path });
    }
}

#[test]
fn sizes_are_limited_at_the_edge() {
    let module = |size| with(move |source| source.files[1].1 = vec![b' '; size]);
    assert!(verify(module(MAX_MODULE_BYTES), &installed()).is_ok());
    assert!(matches!(
        refused(module(MAX_MODULE_BYTES + 1)),
        PackError::TooLarge { .. }
    ));

    let file = |size| {
        with(move |source| {
            source.files = vec![source.files.remove(0), ("a.bin".to_owned(), vec![0; size])]
        })
    };
    let main = cards().files[0].1.len();
    assert!(verify(file(MAX_PACK_BYTES - main), &installed()).is_ok());
    assert!(matches!(
        refused(file(MAX_PACK_BYTES - main + 1)),
        PackError::TooLarge { .. }
    ));

    let count = |count: usize| {
        with(move |source| {
            source.files.truncate(1);
            source
                .files
                .extend((1..count).map(|index| (format!("{index}.txt"), vec![])));
        })
    };
    assert!(verify(count(MAX_FILES), &installed()).is_ok());
    assert!(matches!(
        refused(count(MAX_FILES + 1)),
        PackError::TooLarge { .. }
    ));

    let packs = |count: usize| {
        let pack = |index| PackSource {
            manifest: manifest(&if index == 0 {
                "cards".to_owned()
            } else {
                format!("p{index}")
            }),
            ..cards()
        };
        bundle("cards", (0..count).map(pack).collect())
    };
    assert!(verify(packs(MAX_PACKS), &installed()).is_ok());
    assert!(matches!(
        refused(packs(MAX_PACKS + 1)),
        PackError::TooLarge { .. }
    ));
}

#[test]
fn a_failed_activation_keeps_the_bundle_in_use() {
    let mut active = Active::default();
    let first = active
        .activate(with(|_| {}), &installed())
        .expect("bundle A");
    let incompatible = with(|source| source.manifest.api = range("9.0..10.0"));
    let mut corrupt = with(|source| source.files[1].1 = b"return 2\n".to_vec());
    corrupt.packs[0].files[0].1[0] ^= 1;
    for candidate in [incompatible, corrupt] {
        let error = active
            .activate(candidate.clone(), &installed())
            .expect_err("refused");
        assert_ne!(error, PackError::AlreadyRejected);
        // The same bytes aren't worth a second look, however often they come back.
        for _ in 0..3 {
            let again = active.activate(candidate.clone(), &installed());
            assert_eq!(again, Err(PackError::AlreadyRejected));
        }
        assert!(Arc::ptr_eq(active.current().expect("still A"), &first));
    }
    let next = with(|source| source.files[1].1 = b"return 2\n".to_vec());
    let second = active
        .activate(next, &installed())
        .expect("the undamaged bundle");
    assert_ne!(second.hash(), first.hash());
}

#[test]
fn activate_checks_limits_before_encoding_or_remembering() {
    let mut active = Active::default();
    let first = active
        .activate(with(|_| {}), &installed())
        .expect("bundle A");

    let oversized = Candidate {
        manifest: vec![0; MAX_BUNDLE_BYTES + 1],
        packs: vec![],
    };
    for _ in 0..2 {
        let error = active
            .activate(oversized.clone(), &installed())
            .expect_err("oversized bundle");
        assert!(matches!(error, PackError::TooLarge { .. }), "{error:?}");
    }

    let too_many_packs = Candidate {
        manifest: vec![],
        packs: (0..=MAX_PACKS)
            .map(|_| CandidatePack {
                manifest: vec![],
                files: vec![],
            })
            .collect(),
    };
    let error = active
        .activate(too_many_packs, &installed())
        .expect_err("too many packs");
    assert!(matches!(error, PackError::TooLarge { .. }), "{error:?}");
    assert!(Arc::ptr_eq(active.current().expect("still A"), &first));
}

#[test]
fn compatibility_is_checked_again_at_activation() {
    let snapshot = verify(with(|_| {}), &installed()).expect("valid when verified");
    let mut updated = installed();
    updated.std = Version::new(2, 0);
    assert!(matches!(
        snapshot.check(&updated),
        Err(PackError::Incompatible { .. })
    ));
}

#[test]
fn bundled_assets_reach_the_verifier_through_the_public_sdk() {
    let resolve = |bytes: Vec<u8>| {
        let registry = RegistryBuilder::new(Platform::Android)
            .plugin(Arc::new(Components))
            .plugin(Arc::new(BundledAssets::new(bytes)))
            .bundles_from(BundledAssets::PROVIDER)
            .build()
            .expect("a registry");
        let installed = registry.installed(Version::new(1, 0));
        let targeting = BTreeMap::new();
        let request = BundleRequest {
            installed: &installed,
            targeting: &targeting,
            current: None,
        };
        (registry.bundles().resolve(&request), installed)
    };
    let (candidate, installed) = resolve(with(|_| {}).encode());
    assert!(verify(candidate.expect("the shipped bundle"), &installed).is_ok());
    let (broken, _) = resolve(vec![1, 2, 3]);
    assert!(matches!(broken, Err(ProviderError::Failed(_))));
}

#[test]
fn grants_roundtrip_and_are_validated() {
    let source = cards().grant("camera.use").grants(["location.read"]);
    let snapshot = verify(bundle("cards", vec![source]), &installed()).expect("valid grants");
    assert_eq!(snapshot.grants(), &["camera.use", "location.read"]);
    assert_eq!(
        snapshot.program(&installed()).grants,
        vec!["camera.use".to_owned(), "location.read".to_owned()]
    );

    // Duplicate grants are refused.
    let dup = with(|s| {
        s.manifest.grants = vec!["camera.use".to_owned(), "camera.use".to_owned()];
    });
    assert_eq!(
        refused(dup),
        PackError::DuplicateGrant {
            pack: "cards".to_owned(),
            grant: "camera.use".to_owned(),
        }
    );

    // Empty, whitespace, non-ASCII, and overly long grant names are refused.
    for bad in [
        "".to_owned(),
        "camera use".to_owned(),
        "camera\tuse".to_owned(),
        "caméra".to_owned(),
        "a".repeat(MAX_GRANT_NAME_BYTES + 1),
    ] {
        let candidate = with(|s| s.manifest.grants = vec![bad.clone()]);
        assert!(
            matches!(refused(candidate), PackError::BadGrant { .. }),
            "bad grant {bad:?} should fail"
        );
    }

    // Exceeding MAX_GRANTS is refused at decode/verify time.
    let too_many = with(|s| {
        s.manifest.grants = (0..=MAX_GRANTS).map(|i| format!("g.{i}")).collect();
    });
    assert!(matches!(
        refused(too_many),
        PackError::Malformed { .. } | PackError::TooLarge { .. }
    ));

    // Exactly MAX_GRANTS valid grants pass.
    let at_limit = with(|s| {
        s.manifest.grants = (0..MAX_GRANTS).map(|i| format!("g.{i}")).collect();
    });
    let snap = verify(at_limit, &installed()).expect("at limit");
    assert_eq!(snap.grants().len(), MAX_GRANTS);
}

#[test]
fn platform_components_and_optional_components_validate_per_target_platform() {
    use perigee_types::schema::Platform;

    let candidate = with(|s| {
        s.manifest.platform_components.insert(
            Platform::Android,
            BTreeMap::from([("@acme/android-card".to_owned(), range("1.0..2.0"))]),
        );
        s.manifest.platform_components.insert(
            Platform::Ios,
            BTreeMap::from([("@acme/ios-glass".to_owned(), range("1.0..2.0"))]),
        );
        s.manifest
            .optional_components
            .insert("@acme/opt-chart".to_owned(), range("1.0..2.0"));
    });

    // On Android with @acme/android-card installed (and neither iOS nor optional present): passes!
    let mut on_android = installed();
    on_android.platform = Platform::Android;
    on_android
        .components
        .insert("@acme/android-card".to_owned(), Version::new(1, 0));
    assert!(verify(candidate.clone(), &on_android).is_ok());

    // On Android without @acme/android-card: fails with Incompatible on @acme/android-card!
    let mut missing_android = installed();
    missing_android.platform = Platform::Android;
    assert!(matches!(
        verify(candidate.clone(), &missing_android),
        Err(PackError::Incompatible { needs, .. }) if needs == "@acme/android-card"
    ));

    // On iOS with @acme/ios-glass installed (and without @acme/android-card): passes!
    let mut on_ios = installed();
    on_ios.platform = Platform::Ios;
    on_ios
        .components
        .insert("@acme/ios-glass".to_owned(), Version::new(1, 2));
    assert!(verify(candidate.clone(), &on_ios).is_ok());

    // On iOS without @acme/ios-glass: fails with Incompatible on @acme/ios-glass!
    let mut missing_ios = installed();
    missing_ios.platform = Platform::Ios;
    assert!(matches!(
        verify(candidate, &missing_ios),
        Err(PackError::Incompatible { needs, .. }) if needs == "@acme/ios-glass"
    ));
}

#[test]
fn mixed_bundle_keeps_code_policies_separate_and_data_inert() {
    let mut app = cards();
    app.manifest.grants = vec!["entry.read".into()];
    let mut library = cards();
    library.manifest.id = "mod-b".into();
    library.manifest.codegen = CodegenPreference::Never;
    library.manifest.grants = vec!["html.parse".into()];
    library
        .manifest
        .modules
        .insert("@acme/html".into(), range("2.0..3.0"));
    library
        .manifest
        .optional
        .insert("@acme/absent".into(), range("1.0..2.0"));
    let mut data = cards();
    data.manifest.id = "data".into();
    data.files.retain(|(path, _)| !path.ends_with(".luau"));
    data.manifest.kind = PackKind::Data;
    data.manifest.entry = None;
    let snapshot = verify(bundle("cards", vec![app, library, data]), &installed()).unwrap();
    let program = snapshot.program(&installed());
    assert_eq!(program.grants, ["entry.read"]);
    assert_eq!(program.extra_packs.len(), 1);
    assert_eq!(program.extra_packs["mod-b"].len(), 2);
    assert_eq!(
        program.pack_policies["mod-b"].codegen,
        CodegenPreference::Never
    );
    assert_eq!(program.pack_policies["mod-b"].modules, ["@acme/html"]);
    assert!(program.pack_policies["cards"].modules.is_empty());
    let mut incompatible = installed();
    incompatible.modules.clear();
    assert!(
        matches!(snapshot.check(&incompatible),Err(PackError::Incompatible {pack,..}) if pack=="mod-b")
    );
}

#[test]
fn rejects_ambiguous_import_aliases_and_incompatible_library_requirements() {
    let mut lib = cards();
    lib.manifest.id = "@cards".into();
    assert!(matches!(
        refused(bundle("cards", vec![cards(), lib])),
        PackError::DuplicatePack(_)
    ));
    for field in ["api", "sdk", "std", "component", "platform"] {
        let mut lib = cards();
        lib.manifest.id = "mod-b".into();
        let bad = range("9.0..10.0");
        match field {
            "api" => lib.manifest.api = bad,
            "sdk" => lib.manifest.sdk = bad,
            "std" => lib.manifest.std = bad,
            "component" => {
                lib.manifest.components.insert("@perigee/view".into(), bad);
            }
            _ => {
                lib.manifest
                    .platform_components
                    .entry(Platform::Android)
                    .or_default()
                    .insert("@perigee/view".into(), bad);
            }
        }
        assert!(
            matches!(refused(bundle("cards",vec![cards(),lib])),PackError::Incompatible{pack,..} if pack=="mod-b")
        );
    }
}
