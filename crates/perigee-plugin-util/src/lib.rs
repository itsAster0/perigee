//! Extensible first-party utility plugin (`@perigee/util`) for sandboxed Luau packs.
//!
//! Provides pluggable [`WallClock`] and [`EntropySource`] traits alongside configurable byte,
//! depth, and item bounds for:
//! - Wall-clock & calendar math, ISO-8601 and HTTP date parsing
//! - Bounded sync & off-thread worker JSON encode/decode and dot/wildcard path projection
//! - Fast index-based search/ranking (`filter_rank`) and multi-key natural/case-folded sorting
//!   (`sort_indices`)
//! - Minimal-move keyed list diffing (`diff_keys`) and Myers line-level text diffing (`diff_text`)
//! - Bounded RFC 4180 CSV/TSV parse & encode, URL query-string helpers, and linear-time HTML
//!   entity escape/unescape
//! - UTF-8 and binary (`Value::Bytes` / Luau `buffer`) Base64/Base64URL, hex, SHA-256,
//!   HMAC-SHA256, and BLAKE3 helpers
//! - Natural string comparison, Unicode case folding, and text normalization
//! - UUID v4 and CSPRNG hex bytes

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod clock;
mod crypto;
mod diff;
mod encoding;
mod entropy;
mod formats;
mod json;
mod search;
mod text;

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};

use crate::modules::{Pending, UtilAdapter, UtilModule, util};

pub use perigee_types::{
    HOST_TIMEZONE_ID_KEY, HOST_UTC_OFFSET_MINUTES_KEY, clear_host_utc_offset_minutes,
    host_utc_offset_minutes, set_host_utc_offset_minutes,
};

pub use crate::clock::{
    DateTimeParts, FixedWallClock, MAX_OFFSET_MINUTES, SystemWallClock, UtcOffsetProvider,
    WallClock, format_iso8601, parse_http_date, parse_iso8601, timestamp_parts,
};
pub use crate::crypto::{blake3_hex, hmac_sha256, hmac_sha256_hex, sha256, sha256_hex};
pub use crate::diff::{
    KeyDiffKind, KeyDiffOp, KeyDiffResult, TextDiffKind, TextDiffLine, diff_keys, diff_text,
};
pub use crate::encoding::{
    base64_decode, base64_encode, form_decode, form_encode, hex_decode, hex_encode, url_decode,
    url_encode,
};
pub use crate::entropy::{
    DeterministicEntropySource, EntropySource, OsEntropySource, format_uuid_v4,
};
pub use crate::formats::{
    csv_encode, csv_parse, html_escape, html_unescape, query_build, query_parse,
};
pub use crate::json::{
    json_decode_bounded, json_decode_cancellable, json_encode_bounded, json_encode_cancellable,
    json_pick_bounded,
};
pub use crate::search::{FilterMode, RankMatch, SortKeyColumn, filter_rank, sort_indices};
pub use crate::text::{case_fold, natural_compare, normalize_text};

const DESCRIPTOR_OVERHEAD_BYTES: usize = 64 * 1024;

/// Configurable resource limits enforced by [`UtilPlugin`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UtilLimits {
    pub max_json_bytes: usize,
    pub max_json_depth: usize,
    pub max_input_bytes: usize,
    pub max_random_bytes: usize,
    pub max_items: usize,
    pub max_csv_cells: usize,
}

impl Default for UtilLimits {
    fn default() -> Self {
        Self {
            max_json_bytes: 512 * 1024,
            max_json_depth: 16,
            max_input_bytes: 256 * 1024,
            max_random_bytes: 4096,
            max_items: 16_384,
            max_csv_cells: 65_536,
        }
    }
}

/// Builder for [`UtilPlugin`].
pub struct UtilPluginBuilder {
    clock: Arc<dyn WallClock>,
    entropy: Arc<dyn EntropySource>,
    limits: UtilLimits,
    max_arg_bytes_override: Option<usize>,
    max_result_bytes_override: Option<usize>,
    default_timeout_ms_override: Option<u64>,
}

impl Default for UtilPluginBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl UtilPluginBuilder {
    pub fn new() -> Self {
        Self {
            clock: Arc::new(SystemWallClock::new()),
            entropy: Arc::new(OsEntropySource),
            limits: UtilLimits::default(),
            max_arg_bytes_override: None,
            max_result_bytes_override: None,
            default_timeout_ms_override: None,
        }
    }

    /// Replaces the wall clock (e.g. [`FixedWallClock`] for deterministic tests, or a host clock).
    pub fn wall_clock(mut self, clock: Arc<dyn WallClock>) -> Self {
        self.clock = clock;
        self
    }

    /// Configures the default [`SystemWallClock`] with a fixed UTC offset in minutes.
    pub fn fixed_utc_offset_minutes(mut self, offset_minutes: i32) -> Self {
        self.clock = Arc::new(SystemWallClock::with_fixed_utc_offset(offset_minutes));
        self
    }

    /// Configures the default [`SystemWallClock`] with a dynamic host UTC offset callback.
    pub fn utc_offset_provider<F>(mut self, provider: F) -> Self
    where
        F: Fn(i64) -> i32 + Send + Sync + 'static,
    {
        self.clock = Arc::new(SystemWallClock::with_offset_provider(provider));
        self
    }

    /// Reads standard Perigee host config entries (such as `perigee.utc_offset_minutes`) and
    /// applies them to the builder's wall clock when present.
    pub fn from_host_entries(self, entries: &BTreeMap<String, String>) -> Self {
        if let Some(raw) = entries.get(HOST_UTC_OFFSET_MINUTES_KEY)
            && let Ok(offset) = raw.trim().parse::<i32>()
        {
            return self.fixed_utc_offset_minutes(offset);
        }
        self
    }

    /// Replaces the CSPRNG entropy source (e.g. [`DeterministicEntropySource`] for tests).
    pub fn entropy_source(mut self, entropy: Arc<dyn EntropySource>) -> Self {
        self.entropy = entropy;
        self
    }

    /// Overrides all resource limits at once.
    pub fn limits(mut self, limits: UtilLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn max_json_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_json_bytes = bytes;
        self
    }

    pub fn max_json_depth(mut self, depth: usize) -> Self {
        self.limits.max_json_depth = depth;
        self
    }

    pub fn max_input_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_input_bytes = bytes;
        self
    }

    pub fn max_random_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_random_bytes = bytes;
        self
    }

    pub fn max_items(mut self, items: usize) -> Self {
        self.limits.max_items = items;
        self
    }

    pub fn max_csv_cells(mut self, cells: usize) -> Self {
        self.limits.max_csv_cells = cells;
        self
    }

    /// Explicitly overrides the `@perigee/util` module descriptor's `max_arg_bytes` ceiling.
    pub fn max_arg_bytes(mut self, bytes: usize) -> Self {
        self.max_arg_bytes_override = Some(bytes.max(1));
        self
    }

    /// Explicitly overrides the `@perigee/util` module descriptor's `max_result_bytes` ceiling.
    pub fn max_result_bytes(mut self, bytes: usize) -> Self {
        self.max_result_bytes_override = Some(bytes.max(1));
        self
    }

    /// Explicitly overrides the default worker timeout in milliseconds for async util ops.
    pub fn default_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.default_timeout_ms_override = Some(timeout_ms.max(1));
        self
    }

    pub fn build(self) -> UtilPlugin {
        let base_spec = util::spec();
        let peak_payload = self.limits.max_json_bytes.max(self.limits.max_input_bytes);
        let derived_bytes = peak_payload
            .saturating_add(DESCRIPTOR_OVERHEAD_BYTES)
            .max(base_spec.limits.max_arg_bytes);
        UtilPlugin {
            shared: Arc::new(UtilShared {
                clock: self.clock,
                entropy: self.entropy,
                limits: self.limits,
                max_arg_bytes: self.max_arg_bytes_override.unwrap_or(derived_bytes),
                max_result_bytes: self
                    .max_result_bytes_override
                    .unwrap_or(derived_bytes.max(base_spec.limits.max_result_bytes)),
                default_timeout_ms: self
                    .default_timeout_ms_override
                    .unwrap_or(base_spec.limits.default_timeout_ms),
            }),
        }
    }
}

struct UtilShared {
    clock: Arc<dyn WallClock>,
    entropy: Arc<dyn EntropySource>,
    limits: UtilLimits,
    max_arg_bytes: usize,
    max_result_bytes: usize,
    default_timeout_ms: u64,
}

/// First-party pluggable utility plugin registering the `@perigee/util` Luau module.
#[derive(Clone)]
pub struct UtilPlugin {
    shared: Arc<UtilShared>,
}

impl Default for UtilPlugin {
    fn default() -> Self {
        Self::builder().build()
    }
}

impl UtilPlugin {
    pub fn builder() -> UtilPluginBuilder {
        UtilPluginBuilder::new()
    }
}

impl Plugin for UtilPlugin {
    fn id(&self) -> &'static str {
        "@perigee/util"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar) -> Result<(), PluginError> {
        let mut spec = util::spec();
        spec.limits.max_arg_bytes = self.shared.max_arg_bytes;
        spec.limits.max_result_bytes = self.shared.max_result_bytes;
        spec.limits.default_timeout_ms = self.shared.default_timeout_ms;
        registrar.module(Arc::new(UtilFactory {
            spec,
            shared: Arc::clone(&self.shared),
        }));
        registrar.script(util::SCRIPT);
        Ok(())
    }
}

struct UtilFactory {
    spec: ModuleSpec,
    shared: Arc<UtilShared>,
}

impl ModuleFactory for UtilFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(UtilAdapter(UtilInstance {
            shared: Arc::clone(&self.shared),
        })))
    }
}

struct UtilInstance {
    shared: Arc<UtilShared>,
}

impl UtilInstance {
    fn check_input_len(&self, bytes: usize) -> Result<(), ModuleFault> {
        if bytes > self.shared.limits.max_input_bytes {
            return Err(ModuleFault::limit("input exceeds max_input_bytes"));
        }
        Ok(())
    }

    fn check_offset(offset: i64) -> Result<i32, ModuleFault> {
        let off = i32::try_from(offset)
            .map_err(|_| ModuleFault::invalid_argument("utc_offset_minutes out of range"))?;
        if !(-MAX_OFFSET_MINUTES..=MAX_OFFSET_MINUTES).contains(&off) {
            return Err(ModuleFault::invalid_argument(
                "utc_offset_minutes must be within -840..=840",
            ));
        }
        Ok(off)
    }

    fn parse_delimiter(delim: Option<String>) -> Result<u8, ModuleFault> {
        match delim {
            None => Ok(b','),
            Some(s) => {
                let bytes = s.as_bytes();
                if bytes.len() != 1 || !bytes[0].is_ascii() {
                    return Err(ModuleFault::invalid_argument(
                        "delimiter must be a single ASCII character",
                    ));
                }
                Ok(bytes[0])
            }
        }
    }
}

impl UtilModule for UtilInstance {
    fn now_unix_ms(
        &mut self,
        _cx: &mut Call<'_>,
        _args: util::NowUnixMsArgs,
    ) -> Result<util::NowUnixMsResult, ModuleFault> {
        Ok(self.shared.clock.now_unix_ms())
    }

    fn now_local_parts(
        &mut self,
        _cx: &mut Call<'_>,
        _args: util::NowLocalPartsArgs,
    ) -> Result<util::NowLocalPartsResult, ModuleFault> {
        let unix_ms = self.shared.clock.now_unix_ms();
        let offset = self.shared.clock.local_utc_offset_minutes(unix_ms);
        let p = timestamp_parts(unix_ms, offset).map_err(ModuleFault::invalid_argument)?;
        Ok(util::NowLocalPartsResult {
            day: p.day,
            hour: p.hour,
            minute: p.minute,
            month: p.month,
            second: p.second,
            unix_ms: p.unix_ms,
            utc_offset_minutes: p.utc_offset_minutes,
            weekday: p.weekday,
            year: p.year,
        })
    }

    fn timestamp_parts(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::TimestampPartsArgs,
    ) -> Result<util::TimestampPartsResult, ModuleFault> {
        let offset = match args.utc_offset_minutes {
            Some(off) => Self::check_offset(off)?,
            None => self.shared.clock.local_utc_offset_minutes(args.unix_ms),
        };
        let p = timestamp_parts(args.unix_ms, offset).map_err(ModuleFault::invalid_argument)?;
        Ok(util::TimestampPartsResult {
            day: p.day,
            hour: p.hour,
            minute: p.minute,
            month: p.month,
            second: p.second,
            unix_ms: p.unix_ms,
            utc_offset_minutes: p.utc_offset_minutes,
            weekday: p.weekday,
            year: p.year,
        })
    }

    fn parse_iso8601(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::ParseIso8601Args,
    ) -> Result<util::ParseIso8601Result, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(parse_iso8601(&args.text))
    }

    fn format_iso8601(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::FormatIso8601Args,
    ) -> Result<util::FormatIso8601Result, ModuleFault> {
        let offset = match args.utc_offset_minutes {
            Some(off) => Self::check_offset(off)?,
            None => 0,
        };
        format_iso8601(args.unix_ms, offset).map_err(ModuleFault::invalid_argument)
    }

    fn parse_http_date(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::ParseHttpDateArgs,
    ) -> Result<util::ParseHttpDateResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(parse_http_date(&args.text))
    }

    fn json_decode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::JsonDecodeArgs,
    ) -> Result<util::JsonDecodeResult, ModuleFault> {
        json_decode_bounded(
            &args.text,
            self.shared.limits.max_json_bytes,
            self.shared.limits.max_json_depth,
        )
    }

    fn json_encode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::JsonEncodeArgs,
    ) -> Result<util::JsonEncodeResult, ModuleFault> {
        json_encode_bounded(
            &args.value,
            args.pretty.unwrap_or(false),
            self.shared.limits.max_json_bytes,
            self.shared.limits.max_json_depth,
        )
    }

    fn json_decode_async(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::JsonDecodeAsyncArgs,
    ) -> Result<Pending<util::JsonDecodeAsyncResult>, ModuleFault> {
        let max_bytes = self.shared.limits.max_json_bytes;
        let max_depth = self.shared.limits.max_json_depth;
        if args.text.len() > max_bytes {
            return Err(ModuleFault::limit("JSON input exceeds max_json_bytes"));
        }
        Ok(Pending::worker(move |cancel| {
            json_decode_cancellable(
                &args.text,
                args.paths.as_deref(),
                max_bytes,
                max_depth,
                Some(&cancel),
            )
        }))
    }

    fn json_encode_async(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::JsonEncodeAsyncArgs,
    ) -> Result<Pending<util::JsonEncodeAsyncResult>, ModuleFault> {
        let max_bytes = self.shared.limits.max_json_bytes;
        let max_depth = self.shared.limits.max_json_depth;
        let pretty = args.pretty.unwrap_or(false);
        Ok(Pending::worker(move |cancel| {
            json_encode_cancellable(&args.value, pretty, max_bytes, max_depth, Some(&cancel))
        }))
    }

    fn json_pick(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::JsonPickArgs,
    ) -> Result<util::JsonPickResult, ModuleFault> {
        json_pick_bounded(
            &args.text,
            &args.paths,
            self.shared.limits.max_json_bytes,
            self.shared.limits.max_json_depth,
        )
    }

    fn url_encode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::UrlEncodeArgs,
    ) -> Result<util::UrlEncodeResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(url_encode(&args.text))
    }

    fn url_decode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::UrlDecodeArgs,
    ) -> Result<util::UrlDecodeResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        url_decode(&args.text).map_err(ModuleFault::invalid_argument)
    }

    fn form_encode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::FormEncodeArgs,
    ) -> Result<util::FormEncodeResult, ModuleFault> {
        let total: usize = args
            .pairs
            .iter()
            .map(|p| p.name.len().saturating_add(p.value.len()))
            .sum();
        self.check_input_len(total)?;
        let pairs: Vec<(String, String)> =
            args.pairs.into_iter().map(|p| (p.name, p.value)).collect();
        Ok(form_encode(&pairs))
    }

    fn form_decode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::FormDecodeArgs,
    ) -> Result<util::FormDecodeResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        let pairs = form_decode(&args.text).map_err(ModuleFault::invalid_argument)?;
        Ok(pairs
            .into_iter()
            .map(|(name, value)| util::FormDecodeResultItem { name, value })
            .collect())
    }

    fn base64_encode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::Base64EncodeArgs,
    ) -> Result<util::Base64EncodeResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(base64_encode(
            args.text.as_bytes(),
            args.url_safe.unwrap_or(false),
        ))
    }

    fn base64_decode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::Base64DecodeArgs,
    ) -> Result<util::Base64DecodeResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        let bytes = base64_decode(&args.text, args.url_safe.unwrap_or(false))
            .map_err(ModuleFault::invalid_argument)?;
        String::from_utf8(bytes)
            .map_err(|_| ModuleFault::invalid_argument("decoded base64 is not valid UTF-8"))
    }

    fn hex_encode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::HexEncodeArgs,
    ) -> Result<util::HexEncodeResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(hex_encode(args.text.as_bytes()))
    }

    fn hex_decode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::HexDecodeArgs,
    ) -> Result<util::HexDecodeResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        let bytes = hex_decode(&args.text).map_err(ModuleFault::invalid_argument)?;
        String::from_utf8(bytes)
            .map_err(|_| ModuleFault::invalid_argument("decoded hex is not valid UTF-8"))
    }

    fn sha256_hex(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::Sha256HexArgs,
    ) -> Result<util::Sha256HexResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(sha256_hex(args.text.as_bytes()))
    }

    fn hmac_sha256_hex(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::HmacSha256HexArgs,
    ) -> Result<util::HmacSha256HexResult, ModuleFault> {
        self.check_input_len(args.key.len().saturating_add(args.text.len()))?;
        Ok(hmac_sha256_hex(args.key.as_bytes(), args.text.as_bytes()))
    }

    fn blake3_hex(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::Blake3HexArgs,
    ) -> Result<util::Blake3HexResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(blake3_hex(args.text.as_bytes()))
    }

    fn uuid_v4(
        &mut self,
        _cx: &mut Call<'_>,
        _args: util::UuidV4Args,
    ) -> Result<util::UuidV4Result, ModuleFault> {
        let mut buf = [0u8; 16];
        self.shared
            .entropy
            .fill_bytes(&mut buf)
            .map_err(|_| ModuleFault::unavailable("entropy source failed"))?;
        Ok(format_uuid_v4(buf))
    }

    fn random_hex(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::RandomHexArgs,
    ) -> Result<util::RandomHexResult, ModuleFault> {
        if args.byte_len <= 0 {
            return Err(ModuleFault::invalid_argument(
                "byte_len must be greater than zero",
            ));
        }
        let len = usize::try_from(args.byte_len)
            .map_err(|_| ModuleFault::invalid_argument("invalid byte_len"))?;
        if len > self.shared.limits.max_random_bytes {
            return Err(ModuleFault::limit("byte_len exceeds max_random_bytes"));
        }
        let mut buf = vec![0u8; len];
        self.shared
            .entropy
            .fill_bytes(&mut buf)
            .map_err(|_| ModuleFault::unavailable("entropy source failed"))?;
        Ok(hex_encode(&buf))
    }

    fn filter_rank(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::FilterRankArgs,
    ) -> Result<util::FilterRankResult, ModuleFault> {
        if args.items.len() > self.shared.limits.max_items {
            return Err(ModuleFault::limit("filter_rank exceeds max_items"));
        }
        let total_bytes = args
            .items
            .iter()
            .fold(args.query.len(), |acc, s| acc.saturating_add(s.len()));
        self.check_input_len(total_bytes)?;

        let mode = match args.mode {
            None | Some(util::FilterRankArgsMode::Fuzzy) => FilterMode::Fuzzy,
            Some(util::FilterRankArgsMode::Substring) => FilterMode::Substring,
            Some(util::FilterRankArgsMode::Prefix) => FilterMode::Prefix,
        };
        let limit = match args.limit {
            None => None,
            Some(n) if n < 0 => {
                return Err(ModuleFault::invalid_argument("limit must be non-negative"));
            }
            Some(n) => Some(usize::try_from(n).unwrap_or(usize::MAX)),
        };

        let matches = filter_rank(
            &args.items,
            &args.query,
            mode,
            args.case_sensitive.unwrap_or(false),
            limit,
        );
        Ok(matches
            .into_iter()
            .map(|m| util::FilterRankResultItem {
                index: m.index as i64,
                score: m.score,
            })
            .collect())
    }

    fn sort_indices(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::SortIndicesArgs,
    ) -> Result<util::SortIndicesResult, ModuleFault> {
        if args.keys.len() > 32 {
            return Err(ModuleFault::limit(
                "sort_indices supports at most 32 key columns",
            ));
        }
        let cols: Vec<SortKeyColumn> = args
            .keys
            .into_iter()
            .map(|k| SortKeyColumn {
                values: k.values,
                descending: k.descending.unwrap_or(false),
                natural: k.natural.unwrap_or(false),
                case_sensitive: k.case_sensitive.unwrap_or(false),
                nulls_last: k.nulls_last.unwrap_or(true),
            })
            .collect();
        let indices = sort_indices(&cols, self.shared.limits.max_items)?;
        Ok(indices.into_iter().map(|i| i as i64).collect())
    }

    fn diff_keys(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::DiffKeysArgs,
    ) -> Result<util::DiffKeysResult, ModuleFault> {
        let total_bytes: usize = args
            .old_keys
            .iter()
            .chain(args.new_keys.iter())
            .map(String::len)
            .sum();
        self.check_input_len(total_bytes)?;
        let res = diff_keys(&args.old_keys, &args.new_keys, self.shared.limits.max_items)?;
        Ok(util::DiffKeysResult {
            deleted: res.deleted as i64,
            inserted: res.inserted as i64,
            kept: res.kept as i64,
            moved: res.moved as i64,
            ops: res
                .ops
                .into_iter()
                .map(|op| util::DiffKeysResultOps {
                    key: op.key,
                    kind: match op.kind {
                        KeyDiffKind::Keep => util::DiffKeysResultOpsKind::Keep,
                        KeyDiffKind::Insert => util::DiffKeysResultOpsKind::Insert,
                        KeyDiffKind::Delete => util::DiffKeysResultOpsKind::Delete,
                        KeyDiffKind::Move => util::DiffKeysResultOpsKind::Move,
                    },
                    new_index: op.new_index.map(|i| i as i64),
                    old_index: op.old_index.map(|i| i as i64),
                })
                .collect(),
        })
    }

    fn diff_text(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::DiffTextArgs,
    ) -> Result<util::DiffTextResult, ModuleFault> {
        self.check_input_len(args.old_text.len().saturating_add(args.new_text.len()))?;
        let lines = diff_text(
            &args.old_text,
            &args.new_text,
            args.ignore_whitespace.unwrap_or(false),
            self.shared.limits.max_items,
        )?;
        Ok(lines
            .into_iter()
            .map(|l| util::DiffTextResultItem {
                kind: match l.kind {
                    TextDiffKind::Equal => util::DiffTextResultItemKind::Equal,
                    TextDiffKind::Insert => util::DiffTextResultItemKind::Insert,
                    TextDiffKind::Delete => util::DiffTextResultItemKind::Delete,
                },
                new_line: l.new_line.map(|n| n as i64),
                old_line: l.old_line.map(|n| n as i64),
                text: l.text,
            })
            .collect())
    }

    fn csv_parse(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::CsvParseArgs,
    ) -> Result<util::CsvParseResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        let delim = Self::parse_delimiter(args.delimiter)?;
        csv_parse(
            &args.text,
            delim,
            args.trim_empty_trailing.unwrap_or(true),
            self.shared.limits.max_items,
            self.shared.limits.max_csv_cells,
        )
    }

    fn csv_encode(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::CsvEncodeArgs,
    ) -> Result<util::CsvEncodeResult, ModuleFault> {
        if args.rows.len() > self.shared.limits.max_items {
            return Err(ModuleFault::limit("csv_encode exceeds max_items"));
        }
        let total_cells: usize = args.rows.iter().map(Vec::len).sum();
        if total_cells > self.shared.limits.max_csv_cells {
            return Err(ModuleFault::limit("csv_encode exceeds max_csv_cells"));
        }
        let delim = Self::parse_delimiter(args.delimiter)?;
        csv_encode(
            &args.rows,
            delim,
            args.crlf.unwrap_or(false),
            self.shared.limits.max_input_bytes,
        )
    }

    fn query_parse(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::QueryParseArgs,
    ) -> Result<util::QueryParseResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        let pairs = query_parse(&args.text).map_err(ModuleFault::invalid_argument)?;
        Ok(pairs
            .into_iter()
            .map(|(name, value)| util::QueryParseResultItem { name, value })
            .collect())
    }

    fn query_build(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::QueryBuildArgs,
    ) -> Result<util::QueryBuildResult, ModuleFault> {
        let base_len = args.base_url.as_ref().map_or(0, String::len);
        let total: usize = args.pairs.iter().fold(base_len, |acc, p| {
            acc.saturating_add(p.name.len())
                .saturating_add(p.value.len())
        });
        self.check_input_len(total)?;
        let pairs: Vec<(String, String)> =
            args.pairs.into_iter().map(|p| (p.name, p.value)).collect();
        Ok(query_build(&pairs, args.base_url.as_deref()))
    }

    fn html_escape(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::HtmlEscapeArgs,
    ) -> Result<util::HtmlEscapeResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(html_escape(&args.text))
    }

    fn html_unescape(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::HtmlUnescapeArgs,
    ) -> Result<util::HtmlUnescapeResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(html_unescape(&args.text))
    }

    fn base64_encode_bytes(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::Base64EncodeBytesArgs,
    ) -> Result<util::Base64EncodeBytesResult, ModuleFault> {
        self.check_input_len(args.data.len())?;
        Ok(base64_encode(&args.data, args.url_safe.unwrap_or(false)))
    }

    fn base64_decode_bytes(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::Base64DecodeBytesArgs,
    ) -> Result<util::Base64DecodeBytesResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        base64_decode(&args.text, args.url_safe.unwrap_or(false))
            .map_err(ModuleFault::invalid_argument)
    }

    fn hex_encode_bytes(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::HexEncodeBytesArgs,
    ) -> Result<util::HexEncodeBytesResult, ModuleFault> {
        self.check_input_len(args.data.len())?;
        Ok(hex_encode(&args.data))
    }

    fn hex_decode_bytes(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::HexDecodeBytesArgs,
    ) -> Result<util::HexDecodeBytesResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        hex_decode(&args.text).map_err(ModuleFault::invalid_argument)
    }

    fn sha256_hex_bytes(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::Sha256HexBytesArgs,
    ) -> Result<util::Sha256HexBytesResult, ModuleFault> {
        self.check_input_len(args.data.len())?;
        Ok(sha256_hex(&args.data))
    }

    fn hmac_sha256_hex_bytes(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::HmacSha256HexBytesArgs,
    ) -> Result<util::HmacSha256HexBytesResult, ModuleFault> {
        self.check_input_len(args.key.len().saturating_add(args.data.len()))?;
        Ok(hmac_sha256_hex(&args.key, &args.data))
    }

    fn blake3_hex_bytes(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::Blake3HexBytesArgs,
    ) -> Result<util::Blake3HexBytesResult, ModuleFault> {
        self.check_input_len(args.data.len())?;
        Ok(blake3_hex(&args.data))
    }

    fn natural_compare(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::NaturalCompareArgs,
    ) -> Result<util::NaturalCompareResult, ModuleFault> {
        self.check_input_len(args.a.len().saturating_add(args.b.len()))?;
        let ord = natural_compare(&args.a, &args.b, args.case_sensitive.unwrap_or(false));
        Ok(match ord {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        })
    }

    fn case_fold(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::CaseFoldArgs,
    ) -> Result<util::CaseFoldResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(case_fold(&args.text))
    }

    fn normalize_text(
        &mut self,
        _cx: &mut Call<'_>,
        args: util::NormalizeTextArgs,
    ) -> Result<util::NormalizeTextResult, ModuleFault> {
        self.check_input_len(args.text.len())?;
        Ok(normalize_text(
            &args.text,
            args.trim.unwrap_or(true),
            args.collapse_whitespace.unwrap_or(true),
            args.case_fold.unwrap_or(false),
            args.strip_diacritics.unwrap_or(false),
        ))
    }
}
