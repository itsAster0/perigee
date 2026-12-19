use luau_arm64::{RUNAWAYS, runaway, suite};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let log = |s: &str| println!("{s}");
    match args.get(1).map(String::as_str) {
        None | Some("suite") => suite(&log),
        Some("list") => RUNAWAYS.iter().for_each(|r| println!("{}", r.0)),
        Some(case) => runaway(case, args.get(2).is_some_and(|a| a == "jit"), &log),
    }
}
