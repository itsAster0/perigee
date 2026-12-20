//! Measured text, bounded by entries and by estimated bytes. The oldest use goes first.

use std::collections::{BTreeMap, HashMap};

use perigee_types::text::TextRequest;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheLimits {
    pub entries: usize,
    pub bytes: usize,
}

/// What layout needs of an answer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Measured {
    pub width: i32,
    pub height: i32,
    pub first: Option<f32>,
    pub last: Option<f32>,
}

struct Entry {
    measured: Measured,
    bytes: usize,
    used: u64,
}

pub(crate) struct TextCache {
    limits: CacheLimits,
    entries: HashMap<TextRequest, Entry>,
    /// By last use.
    order: BTreeMap<u64, TextRequest>,
    bytes: usize,
    clock: u64,
}

impl TextCache {
    pub fn new(limits: CacheLimits) -> Self {
        Self {
            limits,
            entries: HashMap::new(),
            order: BTreeMap::new(),
            bytes: 0,
            clock: 0,
        }
    }

    pub fn get(&mut self, request: &TextRequest) -> Option<Measured> {
        let entry = self.entries.get_mut(request)?;
        self.clock += 1;
        let request = self.order.remove(&entry.used);
        entry.used = self.clock;
        self.order.extend(request.map(|it| (self.clock, it)));
        Some(entry.measured)
    }

    /// An answer that is larger than the whole cache isn't kept.
    pub fn insert(&mut self, request: TextRequest, measured: Measured) {
        let bytes = estimate(&request);
        if bytes > self.limits.bytes || self.limits.entries == 0 {
            return;
        }
        self.remove(&request);
        while self.entries.len() >= self.limits.entries || self.bytes + bytes > self.limits.bytes {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            self.remove(&oldest);
        }
        self.clock += 1;
        self.bytes += bytes;
        self.order.insert(self.clock, request.clone());
        let used = self.clock;
        self.entries.insert(
            request,
            Entry {
                measured,
                bytes,
                used,
            },
        );
    }

    fn remove(&mut self, request: &TextRequest) {
        if let Some(entry) = self.entries.remove(request) {
            self.bytes -= entry.bytes;
            self.order.remove(&entry.used);
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

/// Charges shared text to every entry, so the real use is at most this.
fn estimate(request: &TextRequest) -> usize {
    let content = &request.content;
    let spans: usize = (content.spans.iter())
        .map(|span| span.text.len() + size_of_val(span))
        .sum();
    let names = content.key.locale.len() + content.style.control.as_ref().map_or(0, |it| it.len());
    // Both maps keep some room free.
    2 * (size_of::<TextRequest>() * 2 + size_of::<Entry>() + size_of::<u64>())
        + size_of_val(&**content)
        + size_of_val(&*content.key)
        + names
        + spans
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use perigee_types::schema::TextRole;
    use perigee_types::text::{
        Finite, MetricSpan, MetricsKey, TextContent, TextDirection, TextStyle, TextWidth,
    };

    use super::*;

    fn request(text: &str) -> TextRequest {
        let span = MetricSpan {
            text: text.to_owned(),
            size: None,
            weight: None,
            italic: false,
        };
        let content = TextContent {
            spans: vec![span],
            style: TextStyle {
                role: TextRole::Body,
                control: None,
                size: None,
                weight: None,
                tracking: None,
                leading: None,
                direction: TextDirection::Content,
                ellipsis: true,
            },
            max_lines: None,
            key: Arc::new(MetricsKey {
                density: Finite::new(1.0),
                font_scale: Finite::new(1.0),
                font_rev: 0,
                generation: 0,
                locale: "en".to_owned(),
                rtl: false,
            }),
        };
        TextRequest {
            content: Arc::new(content),
            width: TextWidth::MaxContent,
        }
    }

    fn check(cache: &TextCache) {
        assert_eq!(cache.entries.len(), cache.order.len());
        let bytes: usize = cache.entries.values().map(|entry| entry.bytes).sum();
        assert_eq!(cache.bytes, bytes);
        assert!(cache.bytes <= cache.limits.bytes);
        assert!(cache.entries.len() <= cache.limits.entries);
    }

    #[test]
    fn evicts_the_least_recently_used_entry() {
        let mut cache = TextCache::new(CacheLimits {
            entries: 2,
            bytes: 1 << 20,
        });
        let [a, b, c] = ["a", "b", "c"].map(request);
        cache.insert(a.clone(), Measured::default());
        cache.insert(b.clone(), Measured::default());
        assert!(cache.get(&a).is_some());
        cache.insert(c.clone(), Measured::default());
        check(&cache);
        assert!(cache.get(&b).is_none(), "`a` was used after it");
        assert!(cache.get(&a).is_some() && cache.get(&c).is_some());
    }

    #[test]
    fn evicts_by_bytes_and_skips_what_never_fits() {
        let small = estimate(&request("a"));
        let mut cache = TextCache::new(CacheLimits {
            entries: 100,
            bytes: 3 * small,
        });
        for text in ["a", "b", "c", "d"] {
            cache.insert(request(text), Measured::default());
            check(&cache);
        }
        assert_eq!(cache.len(), 3);
        let large = request(&"x".repeat(2 * small));
        cache.insert(large.clone(), Measured::default());
        check(&cache);
        assert!(cache.get(&large).is_none() || cache.len() == 1);
        let huge = request(&"x".repeat(3 * small));
        let before = cache.len();
        cache.insert(huge.clone(), Measured::default());
        assert!(cache.get(&huge).is_none());
        assert_eq!(cache.len(), before, "nothing was evicted for it");
    }

    #[test]
    fn inserting_twice_counts_once() {
        let mut cache = TextCache::new(CacheLimits {
            entries: 4,
            bytes: 1 << 20,
        });
        cache.insert(request("a"), Measured::default());
        let bytes = cache.bytes();
        cache.insert(request("a"), Measured::default());
        check(&cache);
        assert_eq!((cache.len(), cache.bytes()), (1, bytes));
    }
}
