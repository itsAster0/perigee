//! Adds up reports from many devices and prints what took longest.
//!
//! `cargo run -p perigee-plugin-insights --example merge -- reports/*.json`
//!
//! With `--stacks` it prints only stacks, in the format that flame graph tools read.
#![forbid(unsafe_code)]

use perigee_plugin_insights::{Report, Timing};

fn main() -> Result<(), String> {
    let (options, files): (Vec<_>, Vec<_>) =
        (std::env::args().skip(1)).partition(|arg| arg.starts_with("--"));
    let mut all = Report::default();
    for file in &files {
        let text = std::fs::read_to_string(file).map_err(|error| format!("{file}: {error}"))?;
        // Anyone can send a report, so one that makes no sense is left out.
        match Report::from_json(&text) {
            Ok(report) if report.version == 1 => all.merge(&report),
            Ok(report) => eprintln!("{file}: version {} is unknown", report.version),
            Err(error) => eprintln!("{file}: {error}"),
        }
    }
    if options.iter().any(|option| option == "--stacks") {
        for (stack, count) in &all.stacks {
            println!("{stack} {count}");
        }
        return Ok(());
    }

    let ms = |us: u64| us as f64 / 1_000.0;
    let blocked = |run: &Timing| {
        let known = run.cpu.total_us.saturating_add(run.blocked_us).max(1);
        run.blocked_us as f64 * 100.0 / known as f64
    };
    println!("{} reports, {} with details\n", all.reports, all.detailed);
    println!(
        "{:>9} {:>9} {:>9} {:>10} {:>9} {:>8}  span",
        "p95 ms", "max ms", "cpu p95", "blocked %", "count", "failed"
    );
    for span in all.spans.iter().take(30) {
        let time = &span.run.time;
        println!(
            "{:>9.1} {:>9.1} {:>9.1} {:>10.0} {:>9} {:>8}  {} {} ({})",
            ms(time.percentile_us(0.95)),
            ms(time.max_us),
            ms(span.run.cpu.percentile_us(0.95)),
            blocked(&span.run),
            time.count,
            span.failed,
            span.kind,
            span.name,
            span.pack
        );
    }
    println!("\n{:>9} {:>9}  function", "own %", "total %");
    for found in all.functions.iter().take(30) {
        let samples = all.samples.get(&found.pack).copied().unwrap_or(0).max(1) as f64;
        let share = |count: u64| count as f64 * 100.0 / samples;
        println!(
            "{:>9.1} {:>9.1}  {} ({})",
            share(found.own),
            share(found.total),
            found.name,
            found.pack
        );
    }
    let frames = &all.frames;
    println!(
        "\nframes: {}, p95 {:.1} ms, {} missed, {} frozen",
        frames.time.count,
        ms(frames.time.percentile_us(0.95)),
        frames.missed,
        frames.frozen
    );
    for (fault, count) in &all.faults {
        println!("fault {fault}: {count}");
    }
    Ok(())
}
