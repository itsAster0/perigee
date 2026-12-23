//! What a screen pays for a table in Rust next to the same work in Luau on Lua tables. Both run in
//! the engine, so the table's numbers include the whole module call and the rows it returns.
//!
//! `cargo bench -p perigee-plugin-table --bench table`

#![forbid(unsafe_code)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use perigee_core::Limits;
use perigee_plugin_table::TablePlugin;
use perigee_types::Value;

const SCRIPT: &str = r#"--!strict
local ui = require("@perigee/std")
local tables = require("@perigee/table")
local note = (require("@test/note") :: any).note

local N = COUNT
local WORDS = { "alpha", "Budget", "coffee", "Design", "engine", "Flight", "garden", "House" }
type Row = { id: number, title: string, body: string, due: number, done: boolean }
local rows: { Row } = table.create(N)
local parts = table.create(N)
for i = 1, N do
    local k = (i * 7919) % 100003
    local title = `{WORDS[k % 8 + 1]} item {k}`
    local body = `Some longer body text about {WORDS[(k // 8) % 8 + 1]} and {WORDS[(k // 64) % 8 + 1]}, number {k}.`
    rows[i] = { id = i, title = title, body = body, due = k, done = k % 3 == 0 }
    parts[i] = `\{"id":{i},"title":"{title}","body":"{body}","due":{k},"done":{k % 3 == 0}}`
end
local json = "[" .. table.concat(parts, ",") .. "]"
local folded = table.create(N)
for i, r in rows do folded[i] = string.lower(r.title) .. "\0" .. string.lower(r.body) end
local function by_due(a: Row, b: Row): boolean return a.due < b.due end
local function by_title(a: Row, b: Row): boolean return a.title < b.title end
local function page(from: { Row }): number
    local size = 0
    for i = 1, math.min(20, #from) do size += #from[i].title + #from[i].body end
    return size
end
local FIELDS = { id = "number", title = "string", body = "string", due = "number", done = "boolean" } :: any

return function()
    local t = tables.create({ key = "id", fields = FIELDS })
    local function measure(name: string, fn: () -> any)
        for _ = 1, 25 do
            note("start")
            local got = fn()
            note(`{name}|{got}`)
        end
    end
    local function load()
        for from = 1, N, 1000 do
            t:upsert({ rows = table.move(rows, from, math.min(from + 999, N), 1, {}) :: any })
        end
        return t:query({ limit = 0 }).total
    end
    local ok, err: any = pcall(function()
    measure("load Lua rows|table", load)

    measure("filter, search, sort, page of 20|luau", function()
        local out: { Row } = {}
        for i, r in rows do
            if not r.done and string.find(folded[i], "flight", 1, true) then table.insert(out, r) end
        end
        table.sort(out, by_due)
        return page(out)
    end)
    measure("filter, search, sort, page of 20|table", function()
        return page(t:query({
            where = { { field = "done", op = "eq" :: "eq", value = false } },
            search = { text = "Flight" }, sort = { { field = "due" } }, limit = 20,
        }).rows :: any)
    end)
    measure("search, page of 20|luau", function()
        local out: { Row } = {}
        for i, r in rows do if string.find(folded[i], "flight", 1, true) then table.insert(out, r) end end
        return page(out)
    end)
    measure("search, page of 20|table", function()
        return page(t:query({ search = { text = "Flight" }, limit = 20 }).rows :: any)
    end)
    measure("sort by number, page of 20|luau", function()
        local out = table.clone(rows)
        table.sort(out, by_due)
        return page(out)
    end)
    measure("sort by number, page of 20|table", function()
        return page(t:query({ sort = { { field = "due" } }, limit = 20 }).rows :: any)
    end)
    measure("sort by text, page of 20|luau", function()
        local out = table.clone(rows)
        table.sort(out, by_title)
        return #out
    end)
    measure("sort by text, page of 20|table", function()
        return t:query({ sort = { { field = "title" } }, limit = 20 }).total
    end)
    measure("sum|luau", function()
        local sum = 0
        for _, r in rows do sum += r.due end
        return sum
    end)
    measure("sum|table", function() return t:totals({ field = "due" }).sum end)
    measure("page of 20, nothing else|table", function() return page(t:query({ limit = 20 }).rows :: any) end)
    measure("change one row|table", function()
        return t:upsert({ rows = { { id = N // 2, title = "New title" } } })
    end)
    measure("get one row|table", function() return (t:get({ key = 7 }) :: any).due end)
    end)
    if not ok then note(`FAILED {if type(err) == "table" then err.message or err.code else tostring(err)}`) end

    ui.spawn(function()
        for _ = 1, 25 do
            note("start")
            local got = ui.await(t:load_json({ json = json }))
            note(`load JSON text, on a worker|table|{got}`)
        end
        note("done")
    end)
    return ui.Show({ when = function() return false end, render = function() return ui.View({}) end })
end
"#;

#[derive(Default)]
struct Times {
    since: Option<Instant>,
    /// Work, who did it, times and answers.
    all: Vec<(String, String, Vec<Duration>, String)>,
    done: bool,
}

#[expect(
    clippy::disallowed_methods,
    reason = "a benchmark measures real time, not the engine's clock"
)]
fn hear(times: &Mutex<Times>, note: &Value) {
    let now = Instant::now();
    let mut times = times.lock().expect("times");
    let Value::Str(note) = note else { return };
    assert!(!note.starts_with("FAILED"), "{note}");
    if note == "done" {
        times.done = true;
    } else if note != "start" {
        let took = now - times.since.expect("a start");
        let mut parts = note.split('|').map(str::to_owned);
        let mut next = || parts.next().expect("a part");
        let (work, by, got) = (next(), next(), next());
        match (times.all.iter_mut()).find(|it| it.0 == work && it.1 == by) {
            Some(known) => known.2.push(took),
            None => times.all.push((work, by, vec![took], got)),
        }
    }
    times.since = Some(Instant::now());
}

fn main() {
    for count in [200, 10_000] {
        let times = Arc::<Mutex<Times>>::default();
        let (heard, seen) = (times.clone(), times.clone());
        let limits = Limits {
            headless_heap_bytes: 64 << 20,
            host_heap_bytes: 128 << 20,
            ..Limits::default()
        };
        let _engine = common::run(
            &SCRIPT.replace("COUNT", &count.to_string()),
            TablePlugin::default(),
            limits,
            move |note| hear(&heard, &note),
            move || seen.lock().expect("times").done,
        );
        let times = times.lock().expect("times");
        println!("{count} rows, median µs                       luau     table");
        let median = |work: &str, by: &str| {
            let (.., took, got) = (times.all.iter()).find(|it| it.0 == work && it.1 == by)?;
            let mut took = took.clone();
            took.sort_unstable();
            Some((took[took.len() / 2].as_secs_f64() * 1e6, got.clone()))
        };
        for (work, _, _, got) in times.all.iter().filter(|it| it.1 == "table") {
            let (table, _) = median(work, "table").expect("measured");
            let luau = median(work, "luau");
            if let Some((_, other)) = &luau {
                assert_eq!(got, other, "{work}: the answers differ");
            }
            let luau = luau.map_or("-".to_owned(), |(luau, _)| format!("{luau:.1}"));
            println!("  {work:34} {luau:>9} {table:>9.1}");
        }
    }
}
