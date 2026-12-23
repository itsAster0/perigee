//! Measured text, bounded by entries and by estimated bytes. Obsolete metric generations go
//! first, then the oldest use.

use std::collections::BTreeMap;

use perigee_types::MemoryPressure;

use crate::FastMap;
use crate::measure::TextKey;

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
    entries: FastMap<TextKey, Entry>,
    /// By metric generation, then last use.
    order: BTreeMap<(u32, u64), TextKey>,
    bytes: usize,
    clock: u64,
}

impl TextCache {
    pub fn new(limits: CacheLimits) -> Self {
        Self {
            limits,
            entries: FastMap::default(),
            order: BTreeMap::new(),
            bytes: 0,
            clock: 0,
        }
    }

    pub fn get(&mut self, request: &TextKey) -> Option<Measured> {
        let entry = self.entries.get_mut(request)?;
        let generation = request.content.key.generation;
        self.clock += 1;
        let request = self.order.remove(&(generation, entry.used));
        entry.used = self.clock;
        self.order
            .extend(request.map(|it| ((generation, self.clock), it)));
        Some(entry.measured)
    }

    /// An answer that is larger than the whole cache isn't kept.
    pub fn insert(&mut self, request: TextKey, measured: Measured) {
        let bytes = estimate(&request);
        if bytes > self.limits.bytes || self.limits.entries == 0 {
            return;
        }
        let incoming = request.content.key.generation;
        self.remove(&request);
        while self.entries.len() >= self.limits.entries || self.bytes + bytes > self.limits.bytes {
            if !self.evict_one(incoming) {
                break;
            }
        }
        self.clock += 1;
        self.bytes += bytes;
        self.order.insert((incoming, self.clock), request.clone());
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

    /// Evicts the least recently used entry from an obsolete generation before touching the
    /// incoming generation.
    fn evict_one(&mut self, incoming: u32) -> bool {
        let victim = if let Some((&(generation, _), _)) = self.order.first_key_value()
            && generation < incoming
        {
            self.order.pop_first()
        } else if let Some(next_gen) = incoming.checked_add(1)
            && let Some((&key, _)) = self.order.range((next_gen, 0)..).next()
        {
            self.order.remove_entry(&key)
        } else {
            self.order.pop_first()
        };
        match victim {
            Some((_, oldest)) => {
                self.remove(&oldest);
                true
            }
            None => false,
        }
    }

    fn remove(&mut self, request: &TextKey) {
        if let Some(entry) = self.entries.remove(request) {
            self.bytes -= entry.bytes;
            self.order
                .remove(&(request.content.key.generation, entry.used));
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }

    /// Sheds cached text measurements under host memory pressure.
    ///
    /// `Moderate` drops obsolete metric generations first and trims to at most half capacity
    /// while preserving the hottest entries. `Critical` clears the entire reconstructible cache.
    pub fn trim(&mut self, pressure: MemoryPressure) {
        match pressure {
            MemoryPressure::Critical => self.clear(),
            MemoryPressure::Moderate => {
                let Some((&(newest_gen, _), _)) = self.order.last_key_value() else {
                    return;
                };
                let target_entries = (self.entries.len() / 2).min(self.limits.entries / 2);
                let target_bytes = self.limits.bytes / 2;
                let stale: Vec<TextKey> = self
                    .order
                    .iter()
                    .take_while(|((generation, _), _)| *generation < newest_gen)
                    .map(|(_, req)| req.clone())
                    .collect();
                for req in stale {
                    self.remove(&req);
                }
                while self.entries.len() > target_entries || self.bytes > target_bytes {
                    if !self.evict_one(newest_gen) {
                        break;
                    }
                }
            }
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
fn estimate(request: &TextKey) -> usize {
    let content = &request.content;
    let spans: usize = (content.spans.iter())
        .map(|span| span.text.len() + size_of_val(span))
        .sum();
    let names = content.key.locale.len() + content.style.control.as_ref().map_or(0, |it| it.len());
    // Both maps keep some room free.
    2 * (size_of::<TextKey>() * 2 + size_of::<Entry>() + size_of::<(u32, u64)>())
        + size_of_val::<perigee_types::text::TextContent>(content)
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
    use crate::measure::Content;

    fn request(text: &str) -> TextKey {
        request_with(text, 0, 0)
    }

    fn request_gen(text: &str, generation: u32) -> TextKey {
        request_with(text, generation, 0)
    }

    fn request_with(text: &str, generation: u32, selection: u64) -> TextKey {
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
                tabular_nums: false,
                emphasized: false,
            },
            max_lines: None,
            key: Arc::new(MetricsKey {
                density: Finite::new(1.0),
                font_scale: Finite::new(1.0),
                font_rev: 0,
                generation,
                locale: "en".to_owned(),
                rtl: false,
                selection,
            }),
        };
        TextKey {
            content: Content::new(Arc::new(content)),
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

    #[test]
    fn evicts_stale_generations_before_older_current_entries() {
        let mut cache = TextCache::new(CacheLimits {
            entries: 3,
            bytes: 1 << 20,
        });
        let cur_old = request_gen("cur_old", 2);
        let cur_new = request_gen("cur_new", 2);
        let stale = request_gen("stale", 1);
        let incoming = request_gen("incoming", 2);

        cache.insert(cur_old.clone(), Measured::default());
        cache.insert(cur_new.clone(), Measured::default());
        cache.insert(stale.clone(), Measured::default());
        // Touch `stale` so its recency is newer than `cur_old` and `cur_new`.
        assert!(cache.get(&stale).is_some());

        cache.insert(incoming.clone(), Measured::default());
        check(&cache);
        assert!(
            cache.get(&stale).is_none(),
            "stale generation should be evicted first even though it was used most recently"
        );
        assert!(cache.get(&cur_old).is_some());
        assert!(cache.get(&cur_new).is_some());
        assert!(cache.get(&incoming).is_some());
    }

    #[test]
    fn provider_selection_isolates_cache_even_with_matching_generation_and_sizes() {
        let mut cache = TextCache::new(CacheLimits {
            entries: 8,
            bytes: 1 << 20,
        });
        let material = request_with("Save", 1, 0x1111);
        let foundation = request_with("Save", 1, 0x2222);
        let measured = Measured {
            width: 80,
            height: 24,
            first: Some(18.0),
            last: Some(18.0),
        };
        cache.insert(material.clone(), measured);
        assert_eq!(cache.get(&material), Some(measured));
        assert_eq!(
            cache.get(&foundation),
            None,
            "provider swap must miss cache even when generation and metrics match"
        );
    }

    #[test]
    fn trim_evicts_obsolete_generations_then_coldest_entries() {
        let mut cache = TextCache::new(CacheLimits {
            entries: 8,
            bytes: 1 << 20,
        });
        let stale1 = request_gen("stale1", 1);
        let stale2 = request_gen("stale2", 1);
        let cold = request_gen("cold", 2);
        let warm = request_gen("warm", 2);
        let hot = request_gen("hot", 2);
        let hotter = request_gen("hotter", 2);

        for req in [&stale1, &stale2, &cold, &warm, &hot, &hotter] {
            cache.insert(req.clone(), Measured::default());
        }
        // Touch stale1 and hot/hotter so stale1 has high recency but still gets evicted first.
        assert!(cache.get(&stale1).is_some());
        assert!(cache.get(&hot).is_some());
        assert!(cache.get(&hotter).is_some());

        cache.trim(MemoryPressure::Moderate);
        check(&cache);
        assert_eq!(cache.len(), 3);
        assert!(cache.get(&stale1).is_none());
        assert!(cache.get(&stale2).is_none());
        assert!(cache.get(&cold).is_none());
        assert!(cache.get(&warm).is_some());
        assert!(cache.get(&hot).is_some());
        assert!(cache.get(&hotter).is_some());

        cache.trim(MemoryPressure::Critical);
        check(&cache);
        assert_eq!((cache.len(), cache.bytes()), (0, 0));
    }
}
