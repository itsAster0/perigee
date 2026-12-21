//! Extensible first-party utility plugin (`@perigee/util`) for sandboxed Luau packs.
//!
//! Provides pluggable [`WallClock`] and [`EntropySource`] traits alongside configurable byte/depth
//! bounds for wall-clock & calendar math, ISO-8601 and HTTP date parsing, bounded JSON
//! encode/decode, RFC 3986 URL & form encoding, Base64/Base64URL, hex, SHA-256, HMAC-SHA256,
//! BLAKE3, UUID v4, and CSPRNG hex bytes.

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod clock;
mod crypto;
mod encoding;
mod entropy;
mod json;

use std::collections::BTreeMap;
use std::sync::Arc;

use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};

use crate::modules::{UtilAdapter, UtilModule, util};

pub use perigee_types::{
    HOST_TIMEZONE_ID_KEY, HOST_UTC_OFFSET_MINUTES_KEY, clear_host_utc_offset_minutes,
    host_utc_offset_minutes, set_host_utc_offset_minutes,
};

pub use crate::clock::{
    DateTimeParts, FixedWallClock, MAX_OFFSET_MINUTES, SystemWallClock, UtcOffsetProvider,
    WallClock, format_iso8601, parse_http_date, parse_iso8601, timestamp_parts,
};
pub use crate::crypto::{blake3_hex, hmac_sha256, hmac_sha256_hex, sha256, sha256_hex};
pub use crate::encoding::{
    base64_decode, base64_encode, form_decode, form_encode, hex_decode, hex_encode, url_decode,
    url_encode,
};
pub use crate::entropy::{
    DeterministicEntropySource, EntropySource, OsEntropySource, format_uuid_v4,
};
pub use crate::json::{json_decode_bounded, json_encode_bounded};

/// Configurable resource limits enforced by [`UtilPlugin`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UtilLimits {
    pub max_json_bytes: usize,
    pub max_json_depth: usize,
    pub max_input_bytes: usize,
    pub max_random_bytes: usize,
}

impl Default for UtilLimits {
    fn default() -> Self {
        Self {
            max_json_bytes: 256 * 1024,
            max_json_depth: 16,
            max_input_bytes: 256 * 1024,
            max_random_bytes: 4096,
        }
    }
}

/// Builder for [`UtilPlugin`].
pub struct UtilPluginBuilder {
    clock: Arc<dyn WallClock>,
    entropy: Arc<dyn EntropySource>,
    limits: UtilLimits,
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

    pub fn build(self) -> UtilPlugin {
        UtilPlugin {
            shared: Arc::new(UtilShared {
                clock: self.clock,
                entropy: self.entropy,
                limits: self.limits,
            }),
        }
    }
}

struct UtilShared {
    clock: Arc<dyn WallClock>,
    entropy: Arc<dyn EntropySource>,
    limits: UtilLimits,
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
        registrar.module(Arc::new(UtilFactory {
            spec: util::spec(),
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
}
