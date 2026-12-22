//! The book without an engine. Its own process, because `install` takes the only subscriber slot.
#![forbid(unsafe_code)]
use perigee_plugin_logs::{LevelFilter, LogBook};
use perigee_test::ManualClock;
use std::sync::Arc;

#[test]
fn only_allowed_targets_are_enabled_and_a_redactor_has_the_last_word() {
    let book = LogBook::builder(Arc::new(ManualClock::new()))
        .allow("app", LevelFilter::INFO)
        .allow("app::net", LevelFilter::TRACE)
        .redact(|text| {
            // It may log, and it may fail.
            tracing::info!(target: "app", "in the redactor");
            assert!(!text.contains("drop"));
            text.replace("21BCE1234", "[student]")
        })
        .build();
    book.install().unwrap();
    assert!(book.install().is_err(), "the process has a subscriber");

    assert!(tracing::enabled!(target: "app::net", tracing::Level::TRACE));
    assert!(!tracing::enabled!(target: "app", tracing::Level::DEBUG));
    assert!(!tracing::enabled!(target: "apple", tracing::Level::ERROR));
    let span = tracing::error_span!(target: "app", "a span");
    assert!(span.is_disabled());

    tracing::info!(target: "app", "drop this");
    tracing::info!(target: "app", "signed in as 21BCE1234");
    let huge = "é".repeat(100_000);
    tracing::info!(target: "app", "{huge}");
    book.write(perigee_plugin_logs::Level::INFO, "native", &huge);
    book.write(perigee_plugin_logs::Level::INFO, "app", &huge);
    let lines = format!("{:?}", book.read(0, None, 200).lines);
    assert_eq!(lines.matches("app").count(), 3, "{}", &lines[..200]);
    assert!(lines.contains("signed in as [student]") && lines.len() < 3_000);
}
