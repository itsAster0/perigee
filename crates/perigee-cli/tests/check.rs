//! `perigee check` on the fixtures in `tests/luau-tools`, with the real analyzer.

#![forbid(unsafe_code)]

mod common;

use std::fs;

use common::{generate, perigee, repository, write};

#[test]
fn fixtures_pass_or_fail_on_the_marked_line() {
    let app = repository().join("tests/luau-tools");
    let check = |path: &str| perigee(&["check", app.join(path).to_str().expect("UTF-8")]);
    generate("--app", &app).expect("generate");
    check("valid").expect("the valid pack");

    let mut seen = 0;
    for entry in fs::read_dir(app.join("invalid")).expect("the invalid pack") {
        let path = entry.expect("an entry").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("UTF-8");
        if !name.ends_with(".luau") || name == "main.luau" {
            continue;
        }
        let source = fs::read_to_string(&path).expect("a fixture");
        let line = source.lines().position(|line| line.ends_with("-- error"));
        let place = format!("{name}({},", line.expect("a marked line") + 1);
        let error = check(&format!("invalid/{name}")).expect_err(name);
        assert!(error.contains(&place), "expected {place} in: {error}");
        // Nothing else is wrong, in the fixture or in the modules it imports.
        assert_eq!(error.matches("TypeError").count(), 1, "{error}");
        seen += 1;
    }
    assert_eq!(seen, 10);

    // Types from stale output would prove nothing.
    let stale = app.join(".perigee/luau/perigee/std.luau");
    let original = fs::read_to_string(&stale).expect("a generated module");
    write(&stale, &format!("{original}\n"));
    let error = check("valid").expect_err("a stale module");
    assert!(error.contains("std.luau is out of date"), "{error}");
    write(&stale, &original);

    let outside = check("perigee.json").expect_err("not a pack");
    assert!(
        outside.contains("isn't in one of the app's packs"),
        "{outside}"
    );

    // 1. >200 live locals in one function passes luau-analyze but fails bytecode compile.
    let overflow = app.join("valid/_tmp_overflow_check.luau");
    let mut src = String::from("--!strict\nlocal function big(x: number): number\n");
    for i in 1..=205 {
        src.push_str(&format!("\tlocal v{i} = x + {i}\n"));
    }
    let sum = (1..=205)
        .map(|i| format!("v{i}"))
        .collect::<Vec<_>>()
        .join(" + ");
    src.push_str(&format!("\treturn {sum}\nend\nreturn big\n"));
    write(&overflow, &src);
    let err = perigee(&["check", overflow.to_str().expect("UTF-8")]);
    let _ = fs::remove_file(&overflow);
    let err = err.expect_err("205 locals should fail bytecode compile check");
    assert!(
        err.contains("local registers")
            || err.contains("register")
            || err.contains("compile error"),
        "expected compile error in: {err}"
    );

    // 2. Unknown literal key inside a style function return (`scale` instead of `scale_x`).
    let bad_style = app.join("valid/_tmp_bad_style_check.luau");
    write(
        &bad_style,
        "--!strict\nlocal ui = require(\"@perigee/std\")\nreturn function()\n\treturn ui.View({\n\t\tstyle = function(): ui.ViewStyle\n\t\t\treturn { scale = 0.5 }\n\t\tend,\n\t})\nend\n",
    );
    let err = perigee(&["check", bad_style.to_str().expect("UTF-8")]);
    let _ = fs::remove_file(&bad_style);
    let err = err.expect_err("unknown style key in style function should fail check");
    assert!(
        err.contains("unknown style key `scale`"),
        "expected unknown style key error in: {err}"
    );

    // 3. Unknown literal props, which strict Luau lets through on most components.
    let bad_props = app.join("valid/_tmp_bad_props_check.luau");
    write(
        &bad_props,
        r#"--!strict
local ui = require("@perigee/std")
local function node(): ui.Node
	return ui.Text({ text = "a", style = { color = "primary" }, a11y = { label = "b" } })
end
local function yes(): boolean
	return true
end
return {
	ui.Show({ when = yes, render = node, enter = "fade", fallback = node }),
	ui.For({
		each = function(): { number }
			return { 1 }
		end,
		key = function(item: number): number
			return item
		end,
		render = function(): ui.Node
			return ui.Button({ label = "a", labl = "b" })
		end,
		extra = 1,
	}),
	ui.Badge({ nope = 1 }),
	ui.Web({ url = "https://example.com", load_timeout_ms = 0 }),
	ui.Text({ text = "a", nope = 1 } :: any),
	ui.Catch({ render = node, fallback = node }),
	ui.Show({
		when = yes,
		render = function(): ui.Node
			local a, b = 1, 2
			a, b = b, a
			return ui.Text({ text = tostring(a + b) })
		end,
		later = 1,
	}),
	ui.View({
		style = function(): ui.ViewStyle
			local a, b = 1, if yes() then 2 else 3
			return { gap = a + b }
		end,
	}),
}
"#,
    );
    let err = perigee(&["check", bad_props.to_str().expect("UTF-8")]);
    let _ = fs::remove_file(&bad_props);
    let err = err.expect_err("unknown props should fail check");
    for expected in [
        ":10: Show has no prop `fallback`",
        ":19: Button has no prop `labl`",
        ":21: For has no prop `extra`",
        ":23: Badge has no prop `nope`",
        ":34: Show has no prop `later`",
    ] {
        assert!(err.contains(expected), "expected {expected} in: {err}");
    }
    assert_eq!(err.matches("has no prop").count(), 5, "{err}");
}
