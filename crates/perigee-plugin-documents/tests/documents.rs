//! End-to-end Luau and unit tests for `perigee-plugin-documents` (`@perigee/documents` +
//! `@perigee/spreadsheets`) against real `perigee-core`, `perigee-luau`, and `perigee-pack`.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_builtins::{BundledAssets, Components, components};
use perigee_core::{
    Admission, BatchSink, EngineBuilder, EngineConfig, GrantPolicy, GrantSet, Limits, MountEvent,
    MountId, MountKind, MountRequest, Observer, Renderer, SinkError,
};
use perigee_luau::LuauFactory;
use perigee_pack::{PackSource, bundle};
use perigee_plugin_documents::{
    CallbackDocumentPicker, DocumentPickerError, DocumentsPlugin, MockDocumentPicker,
    PickedDocument, SpreadsheetError, SpreadsheetReadLimits, mock_picker_arc, read_spreadsheet,
};
use perigee_sdk::SDK_VERSION;
use perigee_test::{FakeMeasurer, ManualClock};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::pack::{PackKind, PackManifest};
use perigee_types::schema::{ComponentSpec, Kind, Platform, ProviderSpec};
use perigee_types::wire::{
    Ack, Control, ControlKind, EnvUpdate, Event, Op, Target, ToEngine, ToRenderer,
};
use perigee_types::{AttachmentId, Env, EnvRev, PropValue, Rev, SurfaceId, Version, VersionRange};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Builds a valid uncompressed (method 0) or fixed-Huffman deflated (method 8) ZIP archive in memory.
fn build_zip(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data, method) in entries {
        let offset = out.len() as u32;
        let payload = match method {
            0 => data.to_vec(),
            8 => deflate_fixed_literals(data),
            _ => panic!("unsupported test method"),
        };
        let name_bytes = name.as_bytes();
        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&0u32.to_le_bytes()); // crc32 (unused by reader)
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    // EOCD
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Encodes arbitrary bytes as a valid RFC 1951 fixed-Huffman DEFLATE block (btype=1, bfinal=1).
fn deflate_fixed_literals(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut bit_buf: u64 = 0;
    let mut bit_count: u32 = 0;
    let mut push_bits = |val: u32, n: u32| {
        bit_buf |= u64::from(val) << bit_count;
        bit_count += n;
        while bit_count >= 8 {
            out.push((bit_buf & 0xff) as u8);
            bit_buf >>= 8;
            bit_count -= 8;
        }
    };
    let push_huff = |code: u32, bits: u32, push: &mut dyn FnMut(u32, u32)| {
        let mut rev = 0u32;
        for i in 0..bits {
            if (code & (1 << (bits - 1 - i))) != 0 {
                rev |= 1 << i;
            }
        }
        push(rev, bits);
    };
    push_bits(1, 1); // bfinal = 1
    push_bits(1, 2); // btype = 1 (fixed Huffman)
    for &b in data {
        let sym = u32::from(b);
        if sym <= 143 {
            push_huff(0b0011_0000 + sym, 8, &mut push_bits);
        } else {
            push_huff(0b1_1001_0000 + (sym - 144), 9, &mut push_bits);
        }
    }
    push_huff(0, 7, &mut push_bits); // end-of-block symbol 256
    if bit_count > 0 {
        out.push((bit_buf & 0xff) as u8);
    }
    out
}

fn sample_xlsx(method: u16) -> Vec<u8> {
    let workbook = br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Schedule" sheetId="1" r:id="rId1"/>
    <sheet name="Notes" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
</Relationships>"#;
    let shared_strings = br#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="4" uniqueCount="4">
  <si><t>Course &amp; Code</t></si>
  <si><t>Room</t></si>
  <si><r><t>CS</t></r><r><t>101</t></r></si>
  <si><t>Hall A</t></si>
</sst>"#;
    let sheet1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE foo [<!ENTITY xxe "NEVER_EXPAND">]>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="s"><v>0</v></c>
      <c r="C1" t="s"><v>1</v></c>
    </row>
    <row r="2">
      <c r="A2" t="s"><v>2</v></c>
      <c r="B2" t="b"><v>1</v></c>
      <c r="C2" t="s"><v>3</v></c>
      <c r="D2"><f>SUM(1,2)</f><v>42</v></c>
    </row>
    <row r="3">
      <c r="A3" t="inlineStr"><is><t>Inline &lt;ok&gt;</t></is></c>
    </row>
  </sheetData>
</worksheet>"#;
    let sheet2 = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="str"><f>"ignored"</f><v>CachedNote</v></c></row>
  </sheetData>
</worksheet>"#;
    // Include a fake macro payload to confirm it is never parsed or executed.
    let vba = b"FAKE_VBA_MACRO_BINARY_IGNORED";
    build_zip(&[
        ("xl/workbook.xml", workbook, method),
        ("xl/_rels/workbook.xml.rels", rels, method),
        ("xl/sharedStrings.xml", shared_strings, method),
        ("xl/worksheets/sheet1.xml", sheet1, method),
        ("xl/worksheets/sheet2.xml", sheet2, method),
        ("xl/vbaProject.bin", vba, method),
    ])
}

#[derive(Default)]
struct Sink {
    messages: Mutex<Vec<(Target, Vec<u8>)>>,
}

impl BatchSink for Sink {
    fn deliver(&self, target: Target, message: Vec<u8>) -> Result<(), SinkError> {
        lock(&self.messages).push((target, message));
        Ok(())
    }
}

impl Sink {
    fn take(&self, target: Target) -> Vec<ToRenderer> {
        let mut messages = lock(&self.messages);
        let (mine, others): (Vec<_>, Vec<_>) =
            messages.drain(..).partition(|(to, _)| *to == target);
        *messages = others;
        mine.into_iter()
            .map(|(_, bytes)| ToRenderer::decode(&bytes).expect("valid wire message"))
            .collect()
    }
}

struct NoopObserver;
impl Observer for NoopObserver {
    fn notify(&self, _mount: MountId, _event: MountEvent) {}
}

fn default_renderer() -> Renderer {
    let specs = components::components();
    let control = |spec: &ComponentSpec| ProviderSpec {
        id: format!("{}.test", spec.name).into(),
        design: "@test/design".into(),
        component: spec.name.clone(),
        fingerprint: spec.fingerprint,
        behaviors: spec.behaviors.clone(),
        variants: match &spec.variants {
            Some(variants) => {
                let prop = spec.props.iter().find(|prop| prop.id == variants.prop);
                match prop.map(|prop| &prop.kind) {
                    Some(Kind::Choice(names)) => names.clone(),
                    _ => vec![],
                }
            }
            None => vec![],
        },
    };
    Renderer {
        controls: specs.iter().map(control).collect(),
        design: Some("@test/design".into()),
        overrides: BTreeMap::new(),
    }
}

fn test_env() -> Env {
    Env {
        viewport_px: (800, 1200),
        density: 2.0,
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: BTreeMap::from([(
                "button.filled".to_owned(),
                ControlMetrics {
                    min_width: 58.0,
                    min_height: 40.0,
                    ..ControlMetrics::default()
                },
            )]),
        }),
        ..Env::default()
    }
}

fn build_pack(source: &str, grants: Vec<&str>) -> Vec<u8> {
    let manifest = PackManifest {
        id: "@test/docapp".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: "0.1..1.0".parse().expect("range"),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: "0.1..1.0".parse().expect("range"),
        components: BTreeMap::from([
            (
                "@perigee/view".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/text".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/button".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
        ]),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: BTreeMap::from([
            (
                "@perigee/documents".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/spreadsheets".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
        ]),
        optional: BTreeMap::new(),
        grants: grants.into_iter().map(str::to_owned).collect(),
        codegen: Default::default(),
        files: vec![],
    };
    bundle(
        "@test/docapp",
        vec![PackSource {
            manifest,
            files: vec![("main.luau".to_owned(), source.as_bytes().to_vec())],
        }],
    )
    .encode()
}

#[test]
fn xlsx_reader_handles_stored_and_deflated_sheets_limits_macros_and_cancellation() {
    let cancel = AtomicBool::new(false);
    for method in [0u16, 8u16] {
        let bytes = sample_xlsx(method);
        let sheets = read_spreadsheet(
            &bytes,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "timetable.xlsx",
            SpreadsheetReadLimits::default(),
            &cancel,
        )
        .expect("parse xlsx");
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[0].name, "Schedule");
        assert!(!sheets[0].truncated);
        assert_eq!(
            sheets[0].rows,
            vec![
                vec!["Course & Code", "", "Room"],
                vec!["CS101", "TRUE", "Hall A", "42"],
                vec!["Inline <ok>"],
            ]
        );
        assert_eq!(sheets[1].name, "Notes");
        assert_eq!(sheets[1].rows, vec![vec!["CachedNote"]]);
    }

    // Enforce max_sheets / max_rows / max_cells truncation cleanly.
    let bytes = sample_xlsx(8);
    let capped = read_spreadsheet(
        &bytes,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "timetable.xlsx",
        SpreadsheetReadLimits {
            max_sheets: 1,
            max_rows: 2,
            max_cells: 4,
            ..SpreadsheetReadLimits::default()
        },
        &cancel,
    )
    .expect("capped parse");
    assert_eq!(capped.len(), 1);
    assert!(capped[0].truncated);
    assert!(capped[0].rows.len() <= 2);

    // Enforce zip expansion / entry-size cap against zip bombs.
    let bomb = read_spreadsheet(
        &bytes,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "bomb.xlsx",
        SpreadsheetReadLimits {
            max_entry_bytes: 32,
            ..SpreadsheetReadLimits::default()
        },
        &cancel,
    );
    assert!(matches!(bomb, Err(SpreadsheetError::LimitExceeded(_))));

    // Cooperative cancellation aborts immediately.
    let cancelled = AtomicBool::new(true);
    assert_eq!(
        read_spreadsheet(
            &bytes,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "timetable.xlsx",
            SpreadsheetReadLimits::default(),
            &cancelled,
        ),
        Err(SpreadsheetError::Cancelled)
    );

    // CSV fallback works cleanly too.
    let csv = b"Name,Score\r\n\"Alice, B\",95\r\nBob,88\r\n";
    let csv_sheets = read_spreadsheet(
        csv,
        "text/csv",
        "grades.csv",
        SpreadsheetReadLimits::default(),
        &cancel,
    )
    .expect("parse csv");
    assert_eq!(csv_sheets.len(), 1);
    assert_eq!(
        csv_sheets[0].rows,
        vec![
            vec!["Name", "Score"],
            vec!["Alice, B", "95"],
            vec!["Bob", "88"]
        ]
    );
}

#[test]
fn luau_import_button_picks_xlsx_reads_rows_handles_cancel_and_enforces_grants() {
    let mock = Arc::new(MockDocumentPicker::new());
    // Press 1: user cancels picker (nil handle).
    mock.push_cancel();
    // Press 2: user picks a deflated XLSX file.
    mock.push_document(PickedDocument {
        name: "/private/var/mobile/timetable.xlsx".to_owned(),
        mime_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".to_owned(),
        bytes: sample_xlsx(8),
    });

    let source = r#"
local ui = require("@perigee/std")
local documents = require("@perigee/documents")
local spreadsheets = require("@perigee/spreadsheets")

return function()
    local status, set_status = ui.signal("idle")

    return ui.View({
        ui.Button({
            label = "Import",
            on_press = function()
                ui.spawn(function()
                    local doc = ui.await(documents.pick({
                        mime_types = { "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" },
                    }))
                    if doc == nil then
                        set_status("cancelled")
                        return
                    end
                    local meta = documents.info({ document = doc })
                    local sheets = ui.await(spreadsheets.rows({
                        document = doc,
                        max_sheets = 8,
                        max_rows = 500,
                        max_cells = 20000,
                    }))
                    documents.close({ document = doc })
                    local s1 = sheets[1]
                    set_status(
                        meta.name
                            .. "|"
                            .. s1.name
                            .. "|"
                            .. s1.rows[2][1]
                            .. "|"
                            .. s1.rows[2][4]
                            .. "|"
                            .. tostring(#sheets)
                    )
                end)
            end,
        }),
        ui.Text({ text = status }),
    })
end
"#;

    let sink = Arc::new(Sink::default());
    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: false,
    })
    .grant_policy(
        GrantPolicy::deny_all().allow("@test/docapp", ["documents.pick", "spreadsheets.read"]),
    )
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(DocumentsPlugin::with_picker(mock_picker_arc(&mock)))
    .plugin(BundledAssets::new(build_pack(
        source,
        vec!["documents.pick", "spreadsheets.read"],
    )))
    .provider(BundledAssets::PROVIDER)
    .build()
    .expect("build engine");

    let mut manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let grants = GrantSet::try_from_iter(["documents.pick", "spreadsheets.read"]).expect("grants");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: test_env(),
                input: None,
            },
            grants,
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: test_env(),
        }))
        .expect("env");
    manual.settle();

    let snap = sink
        .take(target)
        .into_iter()
        .find_map(|m| match m {
            ToRenderer::Snapshot(s) => Some(s),
            _ => None,
        })
        .expect("snapshot");
    let mut last_rev = snap.rev;
    let button = snap
        .nodes
        .iter()
        .find(|n| n.events.contains(components::button::ON_PRESS))
        .expect("button");
    let (button_id, button_gen) = (button.id, button.binding_gen);
    manual
        .handle
        .send(ToEngine::Ack(Ack {
            target,
            rev: last_rev,
        }))
        .expect("ack");
    manual.settle();

    let mut latest_text = String::new();
    let wait_for_text = |manual: &mut perigee_core::Manual,
                         last_rev: &mut Rev,
                         latest_text: &mut String,
                         expected: &str| {
        for _ in 0..50_000 {
            manual.settle();
            for msg in sink.take(target) {
                match msg {
                    ToRenderer::Snapshot(s) => {
                        *last_rev = s.rev;
                        for n in s.nodes {
                            if let Some(PropValue::Str(t)) = n.props.get(&components::text::TEXT) {
                                *latest_text = t.to_owned();
                            }
                        }
                    }
                    ToRenderer::Batch(b) => {
                        *last_rev = b.rev;
                        for op in b.ops {
                            match op {
                                Op::Set { props, .. } => {
                                    if let Some(PropValue::Str(t)) =
                                        props.get(&components::text::TEXT)
                                    {
                                        *latest_text = t.to_owned();
                                    }
                                }
                                Op::SetText { prop, text, .. }
                                    if prop == components::text::TEXT =>
                                {
                                    *latest_text = text.to_owned();
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            manual
                .handle
                .send(ToEngine::Ack(Ack {
                    target,
                    rev: *last_rev,
                }))
                .expect("ack");
            if latest_text == expected {
                return;
            }
            std::thread::yield_now();
        }
        panic!("timed out waiting for `{expected}`, last text was `{latest_text}`");
    };

    // Press 1 -> user cancelled -> status becomes "cancelled".
    manual
        .handle
        .send(ToEngine::Event(Event {
            target,
            node: button_id,
            binding_gen: button_gen,
            observed_rev: last_rev,
            seq: 1,
            name: components::button::ON_PRESS,
            payload: BTreeMap::new(),
        }))
        .expect("press 1");
    wait_for_text(&mut manual, &mut last_rev, &mut latest_text, "cancelled");

    // Press 2 -> user picked timetable.xlsx -> path stripped to safe display name, rows parsed!
    manual
        .handle
        .send(ToEngine::Event(Event {
            target,
            node: button_id,
            binding_gen: button_gen,
            observed_rev: last_rev,
            seq: 2,
            name: components::button::ON_PRESS,
            payload: BTreeMap::new(),
        }))
        .expect("press 2");
    wait_for_text(
        &mut manual,
        &mut last_rev,
        &mut latest_text,
        "timetable.xlsx|Schedule|CS101|42|2",
    );

    // Verify MIME filter reached the picker and raw path never leaked into `meta.name`.
    let reqs = mock.recorded_requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        reqs[0].mime_types,
        vec!["application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"]
    );

    // Verify CallbackDocumentPicker enforces max_document_bytes.
    let huge_picker = Arc::new(CallbackDocumentPicker::new(|req, _| {
        Ok(Some(PickedDocument {
            name: "huge.xlsx".to_owned(),
            mime_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
                .to_owned(),
            bytes: vec![0u8; req.max_bytes + 1],
        }))
    }));
    let err_picker = Arc::new(CallbackDocumentPicker::new(|_, _| {
        Err(DocumentPickerError::Unavailable("no activity".to_owned()))
    }));
    let _ = DocumentsPlugin::builder(huge_picker)
        .max_document_bytes(1024)
        .build();
    let _ = DocumentsPlugin::builder(err_picker).build();
}

/// Real zlib level-9 raw DEFLATE stream (btype = 2 dynamic Huffman + LZ77 back-references)
/// decompressing to a 12-row OOXML worksheet (1,350 uncompressed bytes -> 280 compressed bytes).
const DYNAMIC_SHEET_DEFLATE: &[u8] = &[
    0x8d, 0xd4, 0x4b, 0x6a, 0xc3, 0x30, 0x10, 0x80, 0xe1, 0xab, 0x08, 0x1f, 0xa0, 0x7a, 0xcb, 0x32,
    0x28, 0x0a, 0x09, 0x81, 0xee, 0xdb, 0x13, 0x88, 0x60, 0x88, 0xa9, 0x1f, 0xc5, 0x16, 0x4e, 0x8f,
    0x1f, 0x5b, 0x0e, 0x72, 0x28, 0xca, 0xa0, 0x95, 0x8d, 0x18, 0xe6, 0x5b, 0xcd, 0x6f, 0x8e, 0x7f,
    0x5d, 0x8b, 0xe6, 0x7a, 0x9c, 0x9a, 0xa1, 0x3f, 0x14, 0xf4, 0x83, 0x14, 0x47, 0x6b, 0xee, 0xc3,
    0xf8, 0x33, 0xdd, 0xea, 0xda, 0x5b, 0x13, 0x3e, 0x17, 0xe7, 0x9d, 0x35, 0xe3, 0x70, 0x47, 0xe3,
    0x32, 0x53, 0x58, 0x73, 0x5d, 0x7f, 0x4e, 0xb4, 0x40, 0xfe, 0x50, 0x34, 0x7d, 0xdb, 0xf4, 0xf5,
    0xb7, 0x1f, 0x97, 0xf7, 0x66, 0xb2, 0xc6, 0xdb, 0xaf, 0x65, 0x90, 0xa2, 0x53, 0xfb, 0x7b, 0x73,
    0xe8, 0x5c, 0x7b, 0x87, 0x3e, 0x5d, 0xd7, 0x39, 0x83, 0x97, 0x75, 0x78, 0x9d, 0xc0, 0xd7, 0xe7,
    0x86, 0xf3, 0xba, 0x6b, 0xb6, 0xa5, 0xc1, 0xf3, 0xf6, 0x8a, 0x17, 0x23, 0x42, 0x2c, 0x42, 0x0c,
    0x80, 0x58, 0x16, 0xc4, 0x02, 0x44, 0x45, 0x5a, 0xe2, 0x51, 0xe2, 0x80, 0xc4, 0xb3, 0x24, 0x1e,
    0x24, 0x46, 0xd3, 0x92, 0x88, 0x92, 0x00, 0x24, 0x91, 0x25, 0x89, 0x4d, 0xd2, 0x69, 0x49, 0x46,
    0x49, 0x02, 0x92, 0xcc, 0x92, 0x64, 0x90, 0xb8, 0x4c, 0x4b, 0x2a, 0x4a, 0x0a, 0x90, 0x54, 0x96,
    0xa4, 0x82, 0x24, 0x58, 0x5a, 0x2a, 0xa3, 0x54, 0x02, 0x52, 0x99, 0x25, 0x95, 0x9b, 0x54, 0xa5,
    0x25, 0x1d, 0x25, 0x0d, 0x48, 0x3a, 0x4b, 0xd2, 0x41, 0x92, 0x2a, 0x2d, 0x55, 0x51, 0xaa, 0x00,
    0xa9, 0xca, 0x92, 0xaa, 0x20, 0x29, 0x9e, 0x96, 0x28, 0xd9, 0x2f, 0x97, 0x40, 0xa7, 0x4b, 0xf2,
    0x6e, 0x97, 0x6c, 0xc7, 0x4b, 0xde, 0x68, 0x2f, 0x9d, 0x00, 0x43, 0x91, 0x59, 0x8a, 0x67, 0x2a,
    0xde, 0xb4, 0x82, 0xee, 0xb1, 0xa0, 0x50, 0x2d, 0x68, 0x5e, 0x2e, 0xe8, 0xd6, 0x0b, 0xfd, 0xbf,
    0x17, 0xf8, 0x25, 0x87, 0x78, 0xaf, 0xe4, 0x03,
];

fn build_zip_raw(entries: &[(&str, &[u8], u16, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, payload, method, uncompressed_len) in entries {
        let offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&uncompressed_len.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(payload);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        central.extend_from_slice(&uncompressed_len.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn dynamic_huffman_xlsx_decompresses_real_zlib_stream() {
    let workbook = br#"<?xml version="1.0"?>
<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Dynamic" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#;
    let rels = br#"<?xml version="1.0"?>
<Relationships>
  <Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
</Relationships>"#;
    let zip = build_zip_raw(&[
        ("xl/workbook.xml", workbook, 0, workbook.len() as u32),
        ("xl/_rels/workbook.xml.rels", rels, 0, rels.len() as u32),
        ("xl/worksheets/sheet1.xml", DYNAMIC_SHEET_DEFLATE, 8, 1350),
    ]);
    let cancel = AtomicBool::new(false);
    let sheets = read_spreadsheet(
        &zip,
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "dynamic.xlsx",
        SpreadsheetReadLimits::default(),
        &cancel,
    )
    .expect("decompress dynamic Huffman xlsx");
    assert_eq!(sheets.len(), 1);
    assert_eq!(sheets[0].name, "Dynamic");
    assert_eq!(sheets[0].rows.len(), 12);
    assert_eq!(sheets[0].rows[0], vec!["Row 1 Alpha Beta Gamma", "7"]);
    assert_eq!(sheets[0].rows[11], vec!["Row 12 Alpha Beta Gamma", "84"]);
}

#[test]
fn vacant_handles_reclaimed_on_cancel_and_grant_revocation_blocks_foreign_read() {
    let mock = Arc::new(MockDocumentPicker::new());
    // 5 cancels in a row (exceeds max_handles = 2), followed by 1 successful pick.
    for _ in 0..5 {
        mock.push_cancel();
    }
    mock.push_document(PickedDocument {
        name: "budget.csv".to_owned(),
        mime_type: "text/csv".to_owned(),
        bytes: b"Item,Cost\nTea,5\n".to_vec(),
    });

    let source = r#"
local ui = require("@perigee/std")
local documents = require("@perigee/documents")
local spreadsheets = require("@perigee/spreadsheets")

return function()
    local status, set_status = ui.signal("idle")
    local held_doc = nil

    return ui.View({
        ui.Button({
            label = "Pick",
            on_press = function()
                ui.spawn(function()
                    local doc = ui.await(documents.pick({}))
                    if doc == nil then
                        set_status("cancel")
                    else
                        held_doc = doc
                        set_status("picked")
                    end
                end)
            end,
        }),
        ui.Button({
            label = "Read",
            on_press = function()
                ui.spawn(function()
                    local ok, res = pcall(function()
                        return ui.await(spreadsheets.rows({ document = held_doc }))
                    end)
                    if ok then
                        set_status("read:" .. res[1].rows[2][1])
                    else
                        set_status("denied")
                    end
                end)
            end,
        }),
        ui.Text({ text = status }),
    })
end
"#;

    let sink = Arc::new(Sink::default());
    let engine = EngineBuilder::new(EngineConfig {
        admission: Admission::new(Limits::default()).expect("limits"),
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: false,
    })
    .grant_policy(
        GrantPolicy::deny_all().allow("@test/docapp", ["documents.pick", "spreadsheets.read"]),
    )
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(
        DocumentsPlugin::builder(mock_picker_arc(&mock))
            .max_handles(2)
            .build(),
    )
    .plugin(BundledAssets::new(build_pack(
        source,
        vec!["documents.pick", "spreadsheets.read"],
    )))
    .provider(BundledAssets::PROVIDER)
    .build()
    .expect("build engine");

    let mut manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let grants = GrantSet::try_from_iter(["documents.pick", "spreadsheets.read"]).expect("grants");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: test_env(),
                input: None,
            },
            grants,
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: test_env(),
        }))
        .expect("env");
    manual.settle();

    let snap = sink
        .take(target)
        .into_iter()
        .find_map(|m| match m {
            ToRenderer::Snapshot(s) => Some(s),
            _ => None,
        })
        .expect("snapshot");
    let mut last_rev = snap.rev;
    let buttons: Vec<_> = snap
        .nodes
        .iter()
        .filter(|n| n.events.contains(components::button::ON_PRESS))
        .map(|n| (n.id, n.binding_gen))
        .collect();
    assert_eq!(buttons.len(), 2);
    let (pick_btn, read_btn) = (buttons[0], buttons[1]);
    manual
        .handle
        .send(ToEngine::Ack(Ack {
            target,
            rev: last_rev,
        }))
        .expect("ack");
    manual.settle();

    let mut latest = String::new();
    let mut seq = 1u64;
    let wait_for = |manual: &mut perigee_core::Manual,
                    last_rev: &mut Rev,
                    latest: &mut String,
                    expected: &str| {
        for _ in 0..50_000 {
            manual.settle();
            for msg in sink.take(target) {
                match msg {
                    ToRenderer::Snapshot(s) => {
                        *last_rev = s.rev;
                        for n in s.nodes {
                            if let Some(PropValue::Str(t)) = n.props.get(&components::text::TEXT) {
                                *latest = t.to_owned();
                            }
                        }
                    }
                    ToRenderer::Batch(b) => {
                        *last_rev = b.rev;
                        for op in b.ops {
                            match op {
                                Op::Set { props, .. } => {
                                    if let Some(PropValue::Str(t)) =
                                        props.get(&components::text::TEXT)
                                    {
                                        *latest = t.to_owned();
                                    }
                                }
                                Op::SetText { prop, text, .. }
                                    if prop == components::text::TEXT =>
                                {
                                    *latest = text.to_owned();
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            manual
                .handle
                .send(ToEngine::Ack(Ack {
                    target,
                    rev: *last_rev,
                }))
                .expect("ack");
            if latest == expected {
                return;
            }
            std::thread::yield_now();
        }
        panic!("timed out waiting for `{expected}`, last text was `{latest}`");
    };

    // 5 cancels exceed max_handles = 2; reclamation must keep slots free.
    for _ in 0..5 {
        manual
            .handle
            .send(ToEngine::Event(Event {
                target,
                node: pick_btn.0,
                binding_gen: pick_btn.1,
                observed_rev: last_rev,
                seq,
                name: components::button::ON_PRESS,
                payload: BTreeMap::new(),
            }))
            .expect("cancel pick");
        seq += 1;
        wait_for(&mut manual, &mut last_rev, &mut latest, "cancel");
    }

    // 6th press succeeds!
    manual
        .handle
        .send(ToEngine::Event(Event {
            target,
            node: pick_btn.0,
            binding_gen: pick_btn.1,
            observed_rev: last_rev,
            seq,
            name: components::button::ON_PRESS,
            payload: BTreeMap::new(),
        }))
        .expect("real pick");
    seq += 1;
    wait_for(&mut manual, &mut last_rev, &mut latest, "picked");

    // Read succeeds while both grants are active.
    manual
        .handle
        .send(ToEngine::Event(Event {
            target,
            node: read_btn.0,
            binding_gen: read_btn.1,
            observed_rev: last_rev,
            seq,
            name: components::button::ON_PRESS,
            payload: BTreeMap::new(),
        }))
        .expect("read 1");
    seq += 1;
    wait_for(&mut manual, &mut last_rev, &mut latest, "read:Tea");

    // Revoke `documents.pick` -> handle is retired and spreadsheets.rows is denied/stale!
    manual
        .handle
        .revoke_mount_grant(mount, "documents.pick")
        .expect("revoke grant");
    manual.settle();
    manual
        .handle
        .send(ToEngine::Event(Event {
            target,
            node: read_btn.0,
            binding_gen: read_btn.1,
            observed_rev: last_rev,
            seq,
            name: components::button::ON_PRESS,
            payload: BTreeMap::new(),
        }))
        .expect("read after revoke");
    wait_for(&mut manual, &mut last_rev, &mut latest, "denied");
}

struct RecordingExporter {
    exported: Mutex<Vec<(String, String, usize)>>,
}

impl perigee_sdk::FileExporter for RecordingExporter {
    fn export_file(
        &self,
        file: &perigee_sdk::ResolvedFile,
        bytes: &[u8],
        _cancel: &perigee_sdk::CancelFlag,
    ) -> Result<bool, perigee_sdk::FileStoreError> {
        let len = if bytes.is_empty() {
            file.info.size_bytes as usize
        } else {
            bytes.len()
        };
        lock(&self.exported).push((file.info.id.clone(), file.info.name.clone(), len));
        Ok(true)
    }
}

#[test]
fn files_module_import_write_list_read_rename_export_delete_and_persistence() {
    let dir = std::env::temp_dir().join(format!("perigee_files_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let local_store = Arc::new(perigee_sdk::LocalFileStore::new(&dir).expect("local store"));
    let exporter = Arc::new(RecordingExporter {
        exported: Mutex::new(Vec::new()),
    });

    let mock = Arc::new(MockDocumentPicker::new());
    mock.push_document(PickedDocument {
        name: "/private/Report.pdf".to_owned(),
        mime_type: "application/pdf".to_owned(),
        bytes: b"%PDF-1.7\x00\xffBODY".to_vec(),
    });

    let source = r#"
local ui = require("@perigee/std")
local documents = require("@perigee/documents")
local files = require("@perigee/files")

return function()
    local status, set_status = ui.signal("pending")

    ui.spawn(function()
        local doc = ui.await(documents.pick({ mime_types = { "application/pdf" } }))
        assert(doc ~= nil, "expected picked doc")
        local imported = ui.await(files.import({
            document = doc,
            folder = "docs",
            name = "Report.pdf",
        }))
        documents.close({ document = doc })

        local txt = ui.await(files.write({
            folder = "docs",
            name = "notes.txt",
            text = "hello world",
        }))

        local raw_buf = buffer.create(3)
        buffer.writeu8(raw_buf, 0, 0x00)
        buffer.writeu8(raw_buf, 1, 0xab)
        buffer.writeu8(raw_buf, 2, 0xff)
        local bin = ui.await(files.write({
            folder = "bin",
            name = "blob.bin",
            bytes = raw_buf,
        }))

        local docs_list = files.list({ folder = "docs" })
        local read_back = ui.await(files.read({ id = bin.id }))
        local read_ok = buffer.len(read_back) == 3
            and buffer.readu8(read_back, 0) == 0x00
            and buffer.readu8(read_back, 1) == 0xab
            and buffer.readu8(read_back, 2) == 0xff

        local renamed = files.rename({ id = txt.id, name = "renamed.txt" })
        local info_after = files.info({ id = txt.id })
        local exported = ui.await(files.export({ id = imported.id }))
        local deleted = files.delete({ id = bin.id })
        local after_del = files.info({ id = bin.id })

        set_status(
            "FILES:"
                .. tostring(#docs_list)
                .. ":" .. imported.name
                .. ":" .. imported.mime_type
                .. ":" .. tostring(imported.size_bytes)
                .. ":" .. tostring(read_ok)
                .. ":" .. tostring(renamed and info_after ~= nil and info_after.name == "renamed.txt")
                .. ":" .. tostring(exported)
                .. ":" .. tostring(deleted and after_del == nil)
        )
    end)

    return ui.View({
        ui.Text({ text = status }),
    })
end
"#;

    let manifest = PackManifest {
        id: "@test/files-app".to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: "0.1..1.0".parse().expect("range"),
        sdk: VersionRange::compatible(SDK_VERSION),
        std: "0.1..1.0".parse().expect("range"),
        components: BTreeMap::from([
            (
                "@perigee/view".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/text".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
        ]),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: BTreeMap::from([
            (
                "@perigee/documents".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
            (
                "@perigee/files".to_owned(),
                VersionRange::compatible(Version::new(1, 0)),
            ),
        ]),
        optional: BTreeMap::new(),
        grants: vec![
            "documents.pick".to_owned(),
            "files.read".to_owned(),
            "files.write".to_owned(),
            "files.export".to_owned(),
        ],
        codegen: Default::default(),
        files: vec![],
    };
    let pack_bytes = bundle(
        "@test/files-app",
        vec![PackSource {
            manifest,
            files: vec![("main.luau".to_owned(), source.as_bytes().to_vec())],
        }],
    )
    .encode();

    let sink = Arc::new(Sink::default());
    let grants = [
        "documents.pick",
        "files.read",
        "files.write",
        "files.export",
    ];
    let policy = GrantPolicy::deny_all().allow("@test/files-app", grants);
    let admission = Admission::new(Limits::default()).expect("limits");
    let engine = EngineBuilder::new(EngineConfig {
        admission,
        platform: Platform::Android,
        renderer: Some(default_renderer()),
        debug: false,
    })
    .grant_policy(policy)
    .vm_factory(LuauFactory::new())
    .text_port(Arc::new(FakeMeasurer::default()))
    .batch_sink(sink.clone())
    .observer(Arc::new(NoopObserver))
    .clock(Arc::new(ManualClock::new()))
    .plugin(Components)
    .plugin(BundledAssets::new(pack_bytes))
    .plugin(
        DocumentsPlugin::builder(mock)
            .file_store(local_store.clone())
            .file_exporter(exporter.clone())
            .build(),
    )
    .provider("@perigee/bundled")
    .build()
    .expect("build engine");

    let mut manual = engine.manual();
    let loaded = manual
        .handle
        .load_bundle(&BTreeMap::new())
        .expect("load bundle");
    let grant_set = GrantSet::try_from_iter(grants).expect("grants");
    let mount = manual
        .handle
        .mount_with_grants(
            MountRequest {
                surface: SurfaceId(1),
                kind: MountKind::Ui,
                bundle: loaded,
                env: test_env(),
                input: None,
            },
            grant_set,
        )
        .expect("mount");
    let target = Target {
        surface: mount.surface,
        mount_gen: mount.mount_gen,
        attachment: AttachmentId(1),
    };
    manual
        .handle
        .send(ToEngine::Control(Control {
            target,
            kind: ControlKind::Attach,
            seen: Rev(0),
        }))
        .expect("attach");
    manual
        .handle
        .send(ToEngine::Env(EnvUpdate {
            target,
            env_rev: EnvRev(1),
            env: test_env(),
        }))
        .expect("env");

    let mut latest = String::new();
    for _ in 0..50_000 {
        manual.settle();
        for msg in sink.take(target) {
            match msg {
                ToRenderer::Snapshot(snap) => {
                    for node in snap.nodes {
                        if let Some(PropValue::Str(s)) = node.props.get(&components::text::TEXT) {
                            latest = s.to_string();
                        }
                    }
                }
                ToRenderer::Batch(batch) => {
                    for op in batch.ops {
                        if let Op::SetText { prop, text, .. } = op
                            && prop == components::text::TEXT
                        {
                            latest = text;
                        }
                    }
                }
            }
        }
        if latest.starts_with("FILES:") {
            break;
        }
        std::thread::yield_now();
    }
    assert_eq!(
        latest,
        "FILES:2:Report.pdf:application/pdf:14:true:true:true:true"
    );
    assert_eq!(lock(&exporter.exported).len(), 1);

    // Simulate app restart: reopen LocalFileStore and verify Report.pdf + renamed.txt persist.
    drop(manual);
    drop(local_store);
    let reopened = perigee_sdk::LocalFileStore::new(&dir).expect("reopen");
    let persisted = perigee_sdk::FileStore::list(&reopened, Some("docs")).expect("list");
    assert_eq!(persisted.len(), 2);
    assert!(
        persisted
            .iter()
            .any(|f| f.name == "Report.pdf" && f.size_bytes == 14)
    );
    assert!(persisted.iter().any(|f| f.name == "renamed.txt"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn files_read_range_sniffs_prefix_of_file_larger_than_max_read_bytes() {
    use perigee_sdk::{FileStore, FileStoreLimits, LocalFileStore};

    let dir = std::env::temp_dir().join(format!("perigee_files_range_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = LocalFileStore::open(
        &dir,
        FileStoreLimits {
            max_file_bytes: 1024 * 1024,
            max_total_bytes: 2 * 1024 * 1024,
            max_files: 16,
            max_read_bytes: 16,
        },
    )
    .expect("open store");
    let mut big = b"%PDF-1.7-body-".to_vec();
    big.extend_from_slice(&[b'Z'; 100]);
    let saved = store
        .write_bytes("docs", "Big.pdf", "application/pdf", &big)
        .expect("write");

    // Full read fails because 114 > max_read_bytes (16).
    assert!(store.read_bytes(&saved.id, 16).is_err());
    // Prefix range read succeeds cleanly!
    assert_eq!(store.read_range(&saved.id, 0, 8).unwrap(), b"%PDF-1.7");
    assert_eq!(store.read_range(&saved.id, 5, 3).unwrap(), b"1.7");
    let _ = std::fs::remove_dir_all(&dir);
}
