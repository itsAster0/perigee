//! From `tracing` into the book.

use crate::book::{LogBook, MAX_RAW};
use std::collections::BTreeMap;
use std::fmt::{self, Debug, Write};
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::subscriber::{SetGlobalDefaultError, set_global_default};
use tracing::{Event, Metadata, Subscriber, span};

impl LogBook {
    /// Stores an event if its target is allowed. An app with a subscriber of its own calls this
    /// for every event, for example from `Layer::on_event` of `tracing-subscriber`.
    pub fn event(&self, event: &Event<'_>) {
        let meta = event.metadata();
        self.store(*meta.level(), meta.target(), |fields| {
            let mut found = Found {
                message: String::new(),
                fields,
            };
            event.record(&mut found);
            found.message
        });
    }

    /// Makes the book the only subscriber of the process. Fails if the app already has one.
    pub fn install(&self) -> Result<(), SetGlobalDefaultError> {
        set_global_default(self.subscriber())
    }

    pub fn subscriber(&self) -> LogSubscriber {
        LogSubscriber(self.clone())
    }
}

/// Stores the events of a [`LogBook`]'s targets. It takes no spans.
#[derive(Clone, Debug)]
pub struct LogSubscriber(LogBook);

impl Subscriber for LogSubscriber {
    fn enabled(&self, meta: &Metadata<'_>) -> bool {
        !meta.is_span() && self.0.allows(meta.target(), *meta.level())
    }
    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(self.0.most_verbose())
    }
    fn event(&self, event: &Event<'_>) {
        self.0.event(event);
    }
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}

struct Found<'a> {
    message: String,
    fields: &'a mut BTreeMap<String, String>,
}

impl Found<'_> {
    fn take(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() != "message" && self.fields.len() == LogBook::max_fields() {
            return;
        }
        let mut text = Short(String::new());
        // An error only means that it was cut.
        let _ = write!(text, "{value:?}");
        if field.name() == "message" {
            self.message = text.0;
        } else {
            self.fields.insert(field.name().to_owned(), text.0);
        }
    }
}

impl Visit for Found<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.take(field, value);
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.take(field, &format_args!("{value}"));
    }
}

/// Stops a `Debug` that would write without end.
struct Short(String);

impl Write for Short {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = MAX_RAW - self.0.len();
        let end = text.floor_char_boundary(room);
        self.0.push_str(&text[..end]);
        if end < text.len() {
            return Err(fmt::Error);
        }
        Ok(())
    }
}
