use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How often something took how long. Two of them add up exactly, so the reports of many devices
/// can be merged and still give percentiles, which averages can't.
///
/// Each power of two has four buckets, so a percentile is at most a quarter too high.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Histogram {
    pub count: u64,
    pub total_us: u64,
    pub max_us: u64,
    /// Only those that aren't empty.
    pub buckets: BTreeMap<u8, u64>,
}

impl Histogram {
    pub fn add(&mut self, us: u64) {
        self.count = self.count.saturating_add(1);
        self.total_us = self.total_us.saturating_add(us);
        self.max_us = self.max_us.max(us);
        let bucket = self.buckets.entry(bucket_of(us)).or_default();
        *bucket = bucket.saturating_add(1);
    }

    pub fn merge(&mut self, other: &Self) {
        self.count = self.count.saturating_add(other.count);
        self.total_us = self.total_us.saturating_add(other.total_us);
        self.max_us = self.max_us.max(other.max_us);
        for (&bucket, &count) in &other.buckets {
            let sum = self.buckets.entry(bucket).or_default();
            *sum = sum.saturating_add(count);
        }
    }

    /// The time that `share` of all entries stayed within, from 0 to 1. 0 without entries.
    pub fn percentile_us(&self, share: f64) -> u64 {
        let rank = (self.count as f64 * share.clamp(0.0, 1.0)).ceil().max(1.0) as u64;
        let mut seen = 0u64;
        for (&bucket, &count) in &self.buckets {
            seen = seen.saturating_add(count);
            if seen >= rank {
                return end_of(bucket).min(self.max_us);
            }
        }
        self.max_us
    }
}

fn bucket_of(us: u64) -> u8 {
    if us < 4 {
        return us as u8;
    }
    let power = us.ilog2();
    let quarter = (us >> (power - 2)) & 3;
    // At most 4 * 62 + 3.
    (4 * (power - 1) + quarter as u32) as u8
}

/// The largest time in a bucket.
fn end_of(bucket: u8) -> u64 {
    let bucket = u32::from(bucket);
    if bucket < 4 {
        return u64::from(bucket);
    }
    let power = bucket / 4 + 1;
    let ends = (u128::from(bucket % 4) + 5) << (power - 2);
    u64::try_from(ends - 1).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_time_is_in_its_bucket() {
        let mut before = 0;
        for power in 0..64 {
            for us in [1u64 << power, (1u64 << power) + (1u64 << power) / 3] {
                let bucket = bucket_of(us);
                assert!(bucket >= before && end_of(bucket) >= us);
                assert!(bucket == 0 || end_of(bucket - 1) < us, "{us}");
                assert!((end_of(bucket) - us) as f64 <= us as f64 / 4.0, "{us}");
                before = bucket;
            }
        }
        assert_eq!(end_of(bucket_of(u64::MAX)), u64::MAX);
    }

    #[test]
    fn percentiles_survive_merging() {
        let (mut all, mut odd, mut even) = <(Histogram, Histogram, Histogram)>::default();
        for us in 1..=1000 {
            all.add(us);
            if us % 2 == 0 { &mut even } else { &mut odd }.add(us);
        }
        odd.merge(&even);
        assert_eq!(odd, all);
        assert!((500..=625).contains(&all.percentile_us(0.5)));
        assert_eq!(all.percentile_us(1.0), 1000);
        assert_eq!(Histogram::default().percentile_us(0.95), 0);
    }
}
