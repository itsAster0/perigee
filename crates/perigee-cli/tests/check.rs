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
}
