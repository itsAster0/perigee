//! `@perigee/table` from a script, through the real engine.

#![forbid(unsafe_code)]

mod common;

use std::sync::{Arc, Mutex};

use perigee_core::Limits;
use perigee_plugin_table::TablePlugin;
use perigee_types::Value;

const PRELUDE: &str = r#"
local ui = require("@perigee/std")
local tables = require("@perigee/table")
local note = require("@test/note").note

local function same(a, b)
    if type(a) ~= "table" or type(b) ~= "table" then return a == b end
    for k, v in a do if not same(v, b[k]) then return false end end
    for k in b do if a[k] == nil then return false end end
    return true
end
local function show(v)
    if type(v) ~= "table" then return tostring(v) end
    local parts = {}
    for k, item in v do table.insert(parts, `{k}={show(item)}`) end
    table.sort(parts)
    return "{" .. table.concat(parts, ",") .. "}"
end
local function eq(got, want) assert(same(got, want), `got {show(got)}, want {show(want)}`) end
local function attempt(fn)
    local ok, err = pcall(fn)
    if not ok then note(`FAILED {if type(err) == "table" then err.message or err.code else tostring(err)}`) end
end
local function refused(code, fn)
    local ok, err = pcall(fn)
    assert(not ok and type(err) == "table" and err.code == code, `wanted {code}, got {ok} {if type(err) == "table" then err.code else tostring(err)}`)
end
local function ids(t, args)
    local result = t:query(args)
    local out = {}
    for i, row in result.rows do out[i] = row.id end
    return out, result.total
end
local FIELDS = { id = "number", title = "string", due = "number", done = "boolean" }
local function tasks()
    local t = tables.create({ key = "id", fields = FIELDS })
    t:upsert({ rows = {
        { id = 1, title = "Buy milk", due = 30, done = false },
        { id = 2, title = "anna's Party", due = 10, done = true },
        { id = 3, title = "Milk the cow", due = 20 },
        { id = 4, title = "call Bob", done = false },
        { id = 5, due = 10, done = true },
    } })
    return t
end
"#;

fn run(tables: TablePlugin, body: &str) -> Vec<Value> {
    let notes = Arc::<Mutex<Vec<Value>>>::default();
    let (heard, seen) = (notes.clone(), notes.clone());
    let source = format!(
        "{PRELUDE}\nreturn function()\nattempt(function()\n{body}\nend)\nreturn ui.Show({{ when = function() return false end, render = function() return ui.View({{}}) end }})\nend"
    );
    let done = Value::Str("done".to_owned());
    let last = done.clone();
    let _engine = common::run(
        &source,
        tables,
        Limits::default(),
        move |value| {
            if let Value::Str(text) = &value {
                assert!(!text.starts_with("FAILED"), "{text}");
            }
            heard.lock().expect("notes").push(value);
        },
        move || seen.lock().expect("notes").contains(&last),
    );
    let notes = notes.lock().expect("notes");
    (notes.iter())
        .filter(|note| **note != done)
        .cloned()
        .collect()
}

#[test]
fn a_query_filters_searches_sorts_and_pages() {
    run(
        TablePlugin::default(),
        r#"
    local t = tasks()
    eq(ids(t, {}), { 1, 2, 3, 4, 5 })
    eq(ids(t, { sort = { { field = "due" } } }), { 2, 5, 3, 1, 4 })
    eq(ids(t, { sort = { { field = "due", descending = true } } }), { 1, 3, 2, 5, 4 })
    eq(ids(t, { sort = { { field = "due" }, { field = "id", descending = true } } }), { 5, 2, 3, 1, 4 })
    -- Without regard to case, and the row without a title comes last.
    eq(ids(t, { sort = { { field = "title" } } }), { 2, 1, 4, 3, 5 })
    eq(ids(t, { search = { text = "MILK" } }), { 1, 3 })
    eq(ids(t, { search = { text = "" } }), { 1, 2, 3, 4, 5 })
    eq(ids(t, { where = { { field = "done", op = "eq", value = false } } }), { 1, 4 })
    eq(ids(t, { where = { { field = "done", op = "ne", value = true } } }), { 1, 3, 4 })
    eq(ids(t, { where = { { field = "due", op = "le", value = 20 }, { field = "due", op = "gt", value = 10 } } }), { 3 })
    eq(ids(t, { where = { { field = "title", op = "eq", value = "Buy milk" } } }), { 1 })
    eq(ids(t, { where = { { field = "title", op = "eq", value = "buy milk" } } }), {})

    -- Every page agrees with the whole order, whichever part of the sort it needed.
    local all = ids(t, { sort = { { field = "due" } } })
    for limit = 0, 6 do
        for offset = 0, 6 do
            local page, total = ids(t, { sort = { { field = "due" } }, offset = offset, limit = limit })
            eq(page, table.move(all, offset + 1, math.min(offset + limit, 5), 1, {}))
            eq(total, 5)
        end
    end

    eq(t:query({ fields = { "title" }, limit = 1 }).rows, { { title = "Buy milk" } })
    eq(t:get({ key = 4 }), { id = 4, title = "call Bob", done = false })
    eq(t:get({ key = 9 }), nil)
    eq(t:totals({ field = "due" }), { count = 4, sum = 70, min = 10, max = 30 })
    eq(t:totals({ field = "due", search = { text = "bob" } }), { count = 0, sum = 0 })
    note("done")
"#,
    );
}

#[test]
fn rows_change_in_place_and_a_refused_change_leaves_them_alone() {
    run(
        TablePlugin::default(),
        r#"
    local t = tasks()
    -- The search makes the lowercase copies, which later changes have to follow.
    eq(ids(t, { search = { text = "bob" } }), { 4 })
    eq(t:upsert({ rows = { { id = 4, title = "Call ANNA" }, { id = 6, title = "Anna again" } } }), 2)
    eq(ids(t, { search = { text = "anna" } }), { 2, 4, 6 })
    eq(ids(t, { search = { text = "bob" } }), {})
    eq(t:get({ key = 4 }), { id = 4, title = "Call ANNA", done = false })

    eq(t:remove({ keys = { 2, 2, 99, 1 } }), 2)
    eq(ids(t, {}), { 3, 4, 5, 6 })
    eq(t:get({ key = 6 }).title, "Anna again")
    eq(ids(t, { search = { text = "anna" } }), { 4, 6 })

    local before = t:query({})
    refused("invalid_argument", function() t:upsert({ rows = { { id = 7 }, { title = "no key" } } }) end)
    refused("invalid_argument", function() t:upsert({ rows = { { id = 7 }, { id = 8, due = "soon" } } }) end)
    refused("invalid_argument", function() t:upsert({ rows = { { id = 7, colour = "red" } } }) end)
    refused("invalid_argument", function() t:query({ sort = { { field = "colour" } } }) end)
    refused("invalid_argument", function() t:query({ where = { { field = "due", op = "eq", value = "x" } } }) end)
    refused("invalid_argument", function() t:query({ search = { text = "x", fields = { "due" } } }) end)
    refused("invalid_argument", function() t:query({ offset = -1 }) end)
    refused("invalid_argument", function() t:totals({ field = "title" }) end)
    refused("invalid_argument", function() tables.create({ key = "nope", fields = FIELDS }) end)
    refused("invalid_argument", function() tables.create({ key = "done", fields = FIELDS }) end)
    eq(t:query({}), before)

    t:close()
    refused("stale_handle", function() t:query({}) end)
    note("done")
"#,
    );
}

#[test]
fn json_loads_on_a_worker_and_tells_whoever_watches() {
    let notes = run(
        TablePlugin::default(),
        r#"
    local t = tasks()
    local state = t:watch()
    ui.effect(function()
        local now = state.value()
        if now then note(`{now.version}:{now.count}`) end
    end)
    ui.spawn(function() attempt(function()
        local text = [[{"meta":{"rows":[1]},"data":{"items":[
            {"id":1,"title":"Buy \u00e9clairs","tags":["x",{"y":1}],"due":null},
            {"id":7,"title":"New","done":true,"due":1.5}
        ]}}]]
        eq(ui.await(t:load_json({ json = text, path = "data.items" })), 2)
        eq(t:get({ key = 1 }), { id = 1, title = "Buy éclairs", done = false })
        eq(t:get({ key = 7 }), { id = 7, title = "New", done = true, due = 1.5 })

        local before = t:query({})
        for _, bad in {
            { json = text }, { json = text, path = "data.nope" }, { json = "[{" },
            { json = [=[[{"id":8},{"id":"9"}]]=] }, { json = [=[[{"title":"no key"}]]=] },
            { json = "[] trailing" },
        } do
            refused("invalid_argument", function() ui.await(t:load_json(bad)) end)
        end
        eq(t:query({}), before)
        ui.await(t:load_json({ json = "[]" }))
        note("done")
    end) end)
"#,
    );
    assert_eq!(notes.first(), Some(&Value::Str("2:5".to_owned())));
    assert_eq!(notes.last(), Some(&Value::Str("3:6".to_owned())));
}

#[test]
fn json_can_replace_the_rows_and_only_a_difference_counts() {
    run(
        TablePlugin::default(),
        r#"
    local t = tasks()
    local state = t:watch()
    ids(t, { search = { text = "milk" } })
    ui.spawn(function() attempt(function()
        local seen = state.value().version
        local function changes(by)
            -- The stream has a turn of its own, and an empty load takes some.
            for _ = 1, 3 do ui.await(t:load_json({ json = "[]" })) end
            local now = state.value().version
            eq(now - seen, by)
            seen = now
        end
        t:upsert({ rows = { { id = 1, title = "Buy milk" }, { id = 3, due = 20 } } })
        changes(0)
        t:upsert({ rows = { { id = 1, title = "Buy milk" }, { id = 3, due = 21 } } })
        changes(1)

        local text = [=[[{"id":7,"title":"MILK","due":null},{"id":3,"title":"Cow"}]]=]
        eq(ui.await(t:load_json({ json = text, replace = true })), 2)
        changes(1)
        eq(t:query({}), { total = 2, rows = { { id = 7, title = "MILK" }, { id = 3, title = "Cow" } } })
        eq(ids(t, { search = { text = "milk" } }), { 7 })
        eq(t:get({ key = 1 }), nil)
        eq(ui.await(t:load_json({ json = text, replace = true })), 2)
        changes(0)

        local other = [=[[{"id":3,"title":"Cow"},{"id":7,"title":"MILK"}]]=]
        ui.await(t:load_json({ json = other, replace = true }))
        changes(1)
        eq(ids(t, {}), { 3, 7 })
        refused("invalid_argument", function()
            ui.await(t:load_json({ json = [=[[{"id":1},{"title":"no key"}]]=], replace = true }))
        end)
        eq(ids(t, {}), { 3, 7 })
        ui.await(t:load_json({ json = "[]", replace = true }))
        changes(1)
        eq(ids(t, {}), {})
        note("done")
    end) end)
"#,
    );
}

#[test]
fn replaced_rows_give_their_memory_back() {
    run(
        TablePlugin::default().max_bytes(60 * 1024),
        r#"
    local t = tables.create({ key = "id", fields = FIELDS })
    local function json(from)
        local parts = {}
        for i = 1, 20 do parts[i] = `\{"id":{from + i},"title":"{string.rep("x", 1000)}"}` end
        return "[" .. table.concat(parts, ",") .. "]"
    end
    ui.spawn(function() attempt(function()
        for round = 1, 50 do
            eq(ui.await(t:load_json({ json = json(round), replace = true })), 20)
        end
        note("done")
    end) end)
"#,
    );
}

#[test]
fn a_context_has_one_memory_limit_and_gets_it_back() {
    run(
        TablePlugin::default().max_bytes(60 * 1024),
        r#"
    local function fill(t, from, text)
        local rows = {}
        for i = 1, 20 do rows[i] = { id = from + i, title = text } end
        t:upsert({ rows = rows })
    end
    local text = string.rep("x", 1000)
    local a, b = tables.create({ key = "id", fields = FIELDS }), tables.create({ key = "id", fields = FIELDS })
    fill(a, 0, text)
    fill(b, 0, text)
    refused("limit", function() fill(b, 100, text) end)
    eq(b:query({ limit = 0 }).total, 20)
    -- The lowercase copy counts as well.
    refused("limit", function() a:query({ search = { text = "x" } }) end)
    -- Changing, removing and closing give back exactly what they free. A leak would add up.
    for _ = 1, 50 do
        fill(a, 0, "short")
        fill(a, 0, text)
        b:remove({ keys = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20 } })
        fill(b, 0, text)
        b:close()
        b = tables.create({ key = "id", fields = FIELDS })
        fill(b, 0, text)
    end
    note("done")
"#,
    );
}
