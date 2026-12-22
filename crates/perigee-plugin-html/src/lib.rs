//! Generic bounded HTML document parser and query plugin (`@perigee/html`).

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod parser;

use std::collections::BTreeMap;
use std::sync::Arc;

use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply, SDK_VERSION,
};
use perigee_types::{HandleRef, ModuleFault, ModuleSpec, OpId, SessionGen, Value, VersionRange};

use crate::modules::{HtmlAdapter, HtmlModule, Pending, html};
use crate::parser::Document;

/// Limits apply to one document or one query. The engine also bounds handles and wire values.
#[derive(Clone, Copy, Debug)]
pub struct HtmlPluginBuilder {
    max_html_bytes: usize,
    max_nodes: usize,
    max_depth: usize,
    max_results: usize,
    max_tables: usize,
    max_rows: usize,
    max_documents: usize,
}

impl Default for HtmlPluginBuilder {
    fn default() -> Self {
        Self {
            max_html_bytes: 1 << 20,
            max_nodes: 32_768,
            max_depth: 128,
            max_results: 256,
            max_tables: 32,
            max_rows: 512,
            max_documents: 8,
        }
    }
}

impl HtmlPluginBuilder {
    pub fn max_html_bytes(mut self, bytes: usize) -> Self {
        self.max_html_bytes = bytes.min(1 << 20);
        self
    }
    pub fn max_nodes(mut self, nodes: usize) -> Self {
        self.max_nodes = nodes;
        self
    }
    /// The recursive text walker has a hard ceiling of 128 nested elements.
    pub fn max_depth(mut self, depth: usize) -> Self {
        self.max_depth = depth.min(128);
        self
    }
    pub fn max_results(mut self, count: usize) -> Self {
        self.max_results = count;
        self
    }
    pub fn max_tables(mut self, count: usize) -> Self {
        self.max_tables = count;
        self
    }
    pub fn max_rows(mut self, count: usize) -> Self {
        self.max_rows = count;
        self
    }
    pub fn max_documents(mut self, count: usize) -> Self {
        self.max_documents = count;
        self
    }
    pub fn build(self) -> HtmlPlugin {
        HtmlPlugin { limits: self }
    }
}

#[derive(Default)]
pub struct HtmlPlugin {
    limits: HtmlPluginBuilder,
}

impl HtmlPlugin {
    pub fn builder() -> HtmlPluginBuilder {
        HtmlPluginBuilder::default()
    }
}

fn capped(requested: Option<i64>, ceiling: usize) -> usize {
    requested.map_or(ceiling, |n| (n.max(1) as usize).min(ceiling))
}

impl Plugin for HtmlPlugin {
    fn id(&self) -> &str {
        html::NAME
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.module(Arc::new(HtmlFactory {
            limits: self.limits,
            spec: html::spec(),
        }));
        registrar.script(html::SCRIPT);
        Ok(())
    }
}

struct HtmlFactory {
    limits: HtmlPluginBuilder,
    spec: ModuleSpec,
}

impl ModuleFactory for HtmlFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(HtmlModuleInstance(HtmlAdapter(HtmlInstance {
            limits: self.limits,
            docs: BTreeMap::new(),
        }))))
    }
}

struct HtmlModuleInstance(HtmlAdapter<HtmlInstance>);

impl Module for HtmlModuleInstance {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        self.0.call(cx, op, args)
    }

    fn on_session_change(&mut self, session: SessionGen) {
        self.0.on_session_change(session);
    }

    fn release_handle(&mut self, handle: HandleRef) {
        self.0.0.docs.remove(&handle);
    }
}

// The engine opens one instance per context. Its documents never cross mounts or engines.
struct HtmlInstance {
    limits: HtmlPluginBuilder,
    docs: BTreeMap<HandleRef, Document>,
}

impl HtmlInstance {
    fn get_doc(&self, cx: &Call<'_>, handle: HandleRef) -> Result<&Document, ModuleFault> {
        cx.verify_handle(handle, "document")?;
        self.docs
            .get(&handle)
            .ok_or_else(|| ModuleFault::stale_handle("HTML document was closed"))
    }
}

// Overlapping matches can duplicate the same subtree many times before wire validation.
#[derive(Default)]
struct QueryBudget(usize);

impl QueryBudget {
    fn charge(&mut self, bytes: usize) -> Result<(), ModuleFault> {
        self.0 = self.0.saturating_add(bytes);
        if self.0 > 1 << 20 {
            return Err(ModuleFault::limit("HTML query exceeds result budget"));
        }
        Ok(())
    }

    fn extract(&mut self, doc: &Document, id: usize) -> Result<String, ModuleFault> {
        let text = doc.compact_text(id);
        self.charge(text.len())?;
        Ok(text)
    }
}

impl HtmlModule for HtmlInstance {
    fn parse(
        &mut self,
        cx: &mut Call<'_>,
        args: html::ParseArgs,
    ) -> Result<html::ParseResult, ModuleFault> {
        if self.docs.len() >= self.limits.max_documents {
            return Err(ModuleFault::limit("too many open HTML documents"));
        }
        let doc = Document::parse(&args.html, self.limits, &cx.cancel)?;
        let handle = cx.register_handle("document", &["html.parse"])?;
        self.docs.insert(handle, doc);
        Ok(handle)
    }

    fn text_async(
        &mut self,
        _cx: &mut Call<'_>,
        args: html::TextAsyncArgs,
    ) -> Result<Pending<String>, ModuleFault> {
        let limits = self.limits;
        Ok(Pending::worker(move |cancel| {
            let doc = Document::parse(&args.html, limits, &cancel)?;
            Ok(doc.compact_text(0))
        }))
    }

    fn select(
        &mut self,
        cx: &mut Call<'_>,
        args: html::SelectArgs,
    ) -> Result<html::SelectResult, ModuleFault> {
        let doc = self.get_doc(cx, args.doc)?;
        let limit = capped(args.max_results, self.limits.max_results);
        let ids = doc
            .select(0, &args.selector, limit)
            .map_err(|_| ModuleFault::invalid_argument("invalid CSS selector"))?;
        let mut budget = QueryBudget::default();
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(el) = doc.element(id) {
                out.push(html::SelectResultItem {
                    tag: el.tag.clone(),
                    id: el.id().to_owned(),
                    class_name: el.class_name().to_owned(),
                    text: budget.extract(doc, id)?,
                    attrs: el.attrs.clone(),
                });
            }
        }
        Ok(out)
    }

    fn select_first(
        &mut self,
        cx: &mut Call<'_>,
        args: html::SelectFirstArgs,
    ) -> Result<html::SelectFirstResult, ModuleFault> {
        let doc = self.get_doc(cx, args.doc)?;
        let ids = doc
            .select(0, &args.selector, 1)
            .map_err(|_| ModuleFault::invalid_argument("invalid CSS selector"))?;
        let Some(id) = ids.into_iter().next() else {
            return Ok(None);
        };
        let Some(el) = doc.element(id) else {
            return Ok(None);
        };
        let mut budget = QueryBudget::default();
        Ok(Some(html::SelectFirstResultItem {
            tag: el.tag.clone(),
            id: el.id().to_owned(),
            class_name: el.class_name().to_owned(),
            text: budget.extract(doc, id)?,
            attrs: el.attrs.clone(),
        }))
    }

    fn text(
        &mut self,
        cx: &mut Call<'_>,
        args: html::TextArgs,
    ) -> Result<html::TextResult, ModuleFault> {
        let doc = self.get_doc(cx, args.doc)?;
        Ok(doc.compact_text(0))
    }

    fn inputs(
        &mut self,
        cx: &mut Call<'_>,
        args: html::InputsArgs,
    ) -> Result<html::InputsResult, ModuleFault> {
        let doc = self.get_doc(cx, args.doc)?;
        let root_id = if let Some(form_sel) = args.form_selector.as_deref() {
            let matches = doc
                .select(0, form_sel, 1)
                .map_err(|_| ModuleFault::invalid_argument("invalid CSS selector"))?;
            let Some(id) = matches.into_iter().next() else {
                return Ok(Vec::new());
            };
            id
        } else {
            0
        };
        let ids = doc
            .select(root_id, "input", self.limits.max_results)
            .map_err(|_| ModuleFault::invalid_argument("invalid CSS selector"))?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(el) = doc.element(id) {
                out.push(html::InputsResultItem {
                    name: el.attr("name").unwrap_or("").to_owned(),
                    input_type: el.attr("type").unwrap_or("text").to_owned(),
                    value: el.attr("value").unwrap_or("").to_owned(),
                    id: el.id().to_owned(),
                });
            }
        }
        Ok(out)
    }

    fn options(
        &mut self,
        cx: &mut Call<'_>,
        args: html::OptionsArgs,
    ) -> Result<html::OptionsResult, ModuleFault> {
        let doc = self.get_doc(cx, args.doc)?;
        let selects = doc
            .select(0, &args.selector, 1)
            .map_err(|_| ModuleFault::invalid_argument("invalid CSS selector"))?;
        let Some(select_id) = selects.into_iter().next() else {
            return Ok(Vec::new());
        };
        let option_ids = doc
            .select(select_id, "option", self.limits.max_results)
            .map_err(|_| ModuleFault::invalid_argument("invalid CSS selector"))?;
        let mut budget = QueryBudget::default();
        let mut out = Vec::with_capacity(option_ids.len());
        for id in option_ids {
            if let Some(el) = doc.element(id) {
                out.push(html::OptionsResultItem {
                    value: el.attr("value").unwrap_or("").to_owned(),
                    text: budget.extract(doc, id)?,
                    selected: el.attrs.contains_key("selected"),
                });
            }
        }
        Ok(out)
    }

    fn tables(
        &mut self,
        cx: &mut Call<'_>,
        args: html::TablesArgs,
    ) -> Result<html::TablesResult, ModuleFault> {
        let doc = self.get_doc(cx, args.doc)?;
        let max_tables = capped(args.max_tables, self.limits.max_tables);
        let max_rows = capped(args.max_rows, self.limits.max_rows);
        let selector = args.selector.as_deref().unwrap_or("table");
        let table_ids = doc
            .select(0, selector, max_tables)
            .map_err(|_| ModuleFault::invalid_argument("invalid CSS selector"))?;
        let mut budget = QueryBudget::default();
        let mut tables = Vec::with_capacity(table_ids.len());
        for table_id in table_ids {
            let Some(table_el) = doc.element(table_id) else {
                continue;
            };
            let row_ids = direct_table_rows(doc, table_id, max_rows);
            let mut rows = Vec::with_capacity(row_ids.len());
            for row_id in row_ids {
                let cell_ids = direct_row_cells(doc, row_id);
                let mut cells = Vec::with_capacity(cell_ids.len());
                let mut has_th = false;
                let mut has_td = false;
                for cell_id in cell_ids {
                    let Some(cell_el) = doc.element(cell_id) else {
                        continue;
                    };
                    let is_header = cell_el.tag == "th";
                    has_th |= is_header;
                    has_td |= !is_header;
                    let links = collect_clickable_descendants(
                        doc,
                        cell_id,
                        &mut budget,
                        self.limits.max_results,
                    )?;
                    cells.push(html::TablesResultItemRowsCells {
                        is_header,
                        text: budget.extract(doc, cell_id)?,
                        attrs: cell_el.attrs.clone(),
                        links,
                    });
                }
                rows.push(html::TablesResultItemRows {
                    is_header_only: has_th && !has_td,
                    cells,
                });
            }
            tables.push(html::TablesResultItem {
                id: table_el.id().to_owned(),
                class_name: table_el.class_name().to_owned(),
                rows,
            });
        }
        Ok(tables)
    }

    fn scripts(
        &mut self,
        cx: &mut Call<'_>,
        args: html::ScriptsArgs,
    ) -> Result<html::ScriptsResult, ModuleFault> {
        let doc = self.get_doc(cx, args.doc)?;
        Ok(doc
            .scripts
            .iter()
            .take(self.limits.max_results)
            .cloned()
            .collect())
    }

    fn close(
        &mut self,
        cx: &mut Call<'_>,
        args: html::CloseArgs,
    ) -> Result<html::CloseResult, ModuleFault> {
        cx.verify_handle(args.doc, "document")?;
        cx.close_handle(args.doc)?;
        Ok(self.docs.remove(&args.doc).is_some())
    }
}

/// Collects direct `<tr>` rows belonging to `table_id` without descending into nested tables.
fn direct_table_rows(doc: &Document, table_id: usize, max_rows: usize) -> Vec<usize> {
    let mut rows = Vec::new();
    let Some(table) = doc.nodes.get(table_id) else {
        return rows;
    };
    for &child in &table.children {
        if rows.len() >= max_rows {
            break;
        }
        let Some(el) = doc.element(child) else {
            continue;
        };
        if el.tag == "tr" {
            rows.push(child);
        } else if matches!(el.tag.as_str(), "thead" | "tbody" | "tfoot")
            && let Some(section) = doc.nodes.get(child)
        {
            for &sub in &section.children {
                if rows.len() >= max_rows {
                    break;
                }
                if doc.element(sub).is_some_and(|e| e.tag == "tr") {
                    rows.push(sub);
                }
            }
        }
    }
    rows
}

fn direct_row_cells(doc: &Document, row_id: usize) -> Vec<usize> {
    let Some(row) = doc.nodes.get(row_id) else {
        return Vec::new();
    };
    row.children
        .iter()
        .copied()
        .filter(|&id| {
            doc.element(id)
                .is_some_and(|e| e.tag == "td" || e.tag == "th")
        })
        .collect()
}

fn collect_clickable_descendants(
    doc: &Document,
    cell_id: usize,
    budget: &mut QueryBudget,
    limit: usize,
) -> Result<Vec<html::TablesResultItemRowsCellsLinks>, ModuleFault> {
    let mut out = Vec::new();
    for id in doc.descendants(cell_id) {
        if out.len() >= limit {
            break;
        }
        let Some(el) = doc.element(id) else {
            continue;
        };
        let href = el.attr("href").unwrap_or("");
        let onclick = el.attr("onclick").unwrap_or("");
        if !href.is_empty() || !onclick.is_empty() {
            budget.charge(el.tag.len() + href.len() + onclick.len())?;
            out.push(html::TablesResultItemRowsCellsLinks {
                tag: el.tag.clone(),
                href: href.to_owned(),
                onclick: onclick.to_owned(),
                text: budget.extract(doc, id)?,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_selectors_inputs_options_tables_and_visible_text() {
        let sample = r#"
            <html>
              <head><style>.hidden { color: red; }</style></head>
              <body>
                <!-- commented marker -->
                <script>var token = "abc";</script>
                <form id="f1">
                  <input type="hidden" name="csrf" value="tok-1">
                  <img class="a b c" src="data:image/jpeg;base64,AAAA">
                  <select id="picker">
                    <option value="">Choose</option>
                    <option value="S1" selected>First &amp; Best</option>
                  </select>
                </form>
                <span class="text-danger text-center" role="alert"> Bad   input </span>
                <table id="grid">
                  <tr><th>Col A</th><th>Col B</th></tr>
                  <tr>
                    <td>Val 1</td>
                    <td><a onclick="openDetail(&#39;A&#39;, &#39;B&#39;)" href="javascript:void(0)">View</a></td>
                  </tr>
                </table>
              </body>
            </html>
        "#;
        let doc =
            &Document::parse(sample, Default::default(), &perigee_sdk::CancelFlag::new()).unwrap();
        assert_eq!(doc.scripts, vec![r#"var token = "abc";"#]);
        let visible = doc.compact_text(0);
        assert!(!visible.contains("commented marker"));
        assert!(!visible.contains("var token"));
        assert!(visible.contains("Bad input"));

        let imgs = doc.select(0, "img.a.b.c[src^='data:image/']", 8).unwrap();
        assert_eq!(imgs.len(), 1);
        assert_eq!(
            doc.element(imgs[0]).unwrap().attr("src"),
            Some("data:image/jpeg;base64,AAAA")
        );

        let alert = doc
            .select(0, "span.text-danger.text-center[role='alert']", 1)
            .unwrap();
        assert_eq!(doc.compact_text(alert[0]), "Bad input");

        let tables = doc.select(0, "table#grid", 4).unwrap();
        let rows = direct_table_rows(doc, tables[0], 32);
        assert_eq!(rows.len(), 2);
        let cells = direct_row_cells(doc, rows[1]);
        let links =
            collect_clickable_descendants(doc, cells[1], &mut QueryBudget::default(), 5).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].onclick, "openDetail('A', 'B')");
    }

    #[test]
    fn nested_table_rows_do_not_leak_into_outer_table() {
        let sample = r#"
            <table id="outer">
              <tr><td>outer-1<table><tr><td>inner-1</td></tr></table></td><td>outer-2</td></tr>
            </table>
        "#;
        let doc =
            &Document::parse(sample, Default::default(), &perigee_sdk::CancelFlag::new()).unwrap();
        let outer = doc.select(0, "#outer", 1).unwrap()[0];
        let rows = direct_table_rows(doc, outer, 32);
        assert_eq!(rows.len(), 1);
        let cells = direct_row_cells(doc, rows[0]);
        assert_eq!(cells.len(), 2);
        assert_eq!(doc.compact_text(cells[1]), "outer-2");
    }
}

#[cfg(test)]
mod worker_tests {
    use super::*;
    use perigee_sdk::{CancelFlag, ContextKind, NoopHandleRegistrar, PendingWork};
    use perigee_types::{ContextGen, GrantEpoch, MountGen, OwnerId, SurfaceId, error::FaultCode};

    #[test]
    fn text_worker_observes_cancellation_and_uses_the_same_limits() {
        let scope = ContextScope {
            kind: ContextKind::Headless,
            pack: "reader".into(),
            surface: SurfaceId(0),
            mount: MountGen(0),
            context: ContextGen(1),
            session: SessionGen(0),
            grant_epoch: GrantEpoch(0),
            grants: ["html.parse".to_owned()].into(),
            clock: Arc::new(perigee_test::ManualClock::new()),
            limits: Default::default(),
        };
        let run = |input: &str, cancel: CancelFlag| {
            let mut adapter = HtmlAdapter(HtmlInstance {
                limits: HtmlPlugin::builder().max_html_bytes(16),
                docs: BTreeMap::new(),
            });
            let mut cx = Call {
                scope: &scope,
                owner: OwnerId(0),
                op: html::OP_TEXT_ASYNC,
                timeout_ms: 100,
                cancel: CancelFlag::new(),
                handles: &mut NoopHandleRegistrar,
            };
            let args = Value::record([("html", Value::Str(input.into()))]);
            let Reply::Pending(PendingWork::Worker(job)) =
                adapter.call(&mut cx, html::OP_TEXT_ASYNC, args).unwrap()
            else {
                panic!("expected a worker")
            };
            job(cancel)
        };
        assert_eq!(
            run("<p>a &amp; b", CancelFlag::new()).unwrap(),
            Value::Str("a & b".into())
        );
        assert_eq!(
            run(&"a".repeat(17), CancelFlag::new()).unwrap_err().code,
            FaultCode::Limit
        );
        let cancel = CancelFlag::new();
        cancel.cancel();
        assert_eq!(run("x", cancel).unwrap_err().code, FaultCode::Cancelled);
    }
}
