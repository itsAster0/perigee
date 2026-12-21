//! Fast pure-Rust index-based search/ranking (`filter_rank`) and multi-key natural/case-folded
//! sorting (`sort_indices`) returning 1-based Luau indices.

use std::cmp::Ordering;

use perigee_types::{ModuleFault, Value};

use crate::text::{case_fold, natural_compare_raw};

/// Matching strategy for [`filter_rank`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMode {
    /// Exact > prefix > word-boundary substring > substring > fuzzy subsequence.
    Fuzzy,
    /// Exact > prefix > word-boundary substring > substring only.
    Substring,
    /// Exact > prefix only.
    Prefix,
}

/// One ranked match returned by [`filter_rank`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RankMatch {
    /// 1-based index into the input `items` slice.
    pub index: usize,
    /// Higher score means a stronger match.
    pub score: i64,
}

/// Filters and ranks `items` against `query`, returning 1-based indices sorted by descending score
/// (ties broken by shorter length, then ascending original index).
pub fn filter_rank(
    items: &[String],
    query: &str,
    mode: FilterMode,
    case_sensitive: bool,
    limit: Option<usize>,
) -> Vec<RankMatch> {
    let max_out = limit.unwrap_or(items.len()).min(items.len());
    if max_out == 0 || items.is_empty() {
        return Vec::new();
    }

    let trimmed = query.trim();
    if trimmed.is_empty() {
        return (0..max_out)
            .map(|i| RankMatch {
                index: i + 1,
                score: 0,
            })
            .collect();
    }

    let q_folded = if case_sensitive {
        trimmed.to_owned()
    } else {
        case_fold(trimmed)
    };
    let q_chars: Vec<char> = q_folded.chars().collect();
    if q_chars.is_empty() {
        return (0..max_out)
            .map(|i| RankMatch {
                index: i + 1,
                score: 0,
            })
            .collect();
    }

    let mut scored: Vec<(i64, usize, usize)> = Vec::new();
    for (idx, raw) in items.iter().enumerate() {
        let candidate = if case_sensitive {
            raw.as_str()
        } else {
            // Allocate folded copy only when case-insensitive.
            ""
        };
        let owned_folded;
        let cand = if case_sensitive {
            candidate
        } else {
            owned_folded = case_fold(raw);
            owned_folded.as_str()
        };

        if let Some(score) = score_candidate(raw, cand, &q_folded, &q_chars, mode) {
            scored.push((score, cand.chars().count(), idx));
        }
    }

    scored.sort_unstable_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    scored.truncate(max_out);
    scored
        .into_iter()
        .map(|(score, _, idx)| RankMatch {
            index: idx + 1,
            score,
        })
        .collect()
}

fn score_candidate(
    raw: &str,
    cand: &str,
    q_folded: &str,
    q_chars: &[char],
    mode: FilterMode,
) -> Option<i64> {
    if cand == q_folded {
        return Some(10_000);
    }

    if cand.starts_with(q_folded) {
        let excess = cand.len().saturating_sub(q_folded.len()).min(1500) as i64;
        return Some(8_000 + (1500 - excess));
    }

    if mode == FilterMode::Prefix {
        return None;
    }

    if let Some(pos) = cand.find(q_folded) {
        // Prefer word-boundary matches and earlier occurrences.
        let mut best_boundary = is_word_boundary_byte(cand, pos);
        if !best_boundary {
            let mut search_from = pos + 1;
            while search_from < cand.len() {
                if !cand.is_char_boundary(search_from) {
                    search_from += 1;
                    continue;
                }
                if let Some(rel) = cand[search_from..].find(q_folded) {
                    let abs = search_from + rel;
                    if is_word_boundary_byte(cand, abs) {
                        best_boundary = true;
                        break;
                    }
                    search_from = abs + 1;
                } else {
                    break;
                }
            }
        }
        let boundary_bonus = if best_boundary { 1_000 } else { 0 };
        let pos_penalty = (pos as i64 * 4).min(800);
        let len_penalty = (cand.len().saturating_sub(q_folded.len()) as i64).min(500);
        return Some(5_000 + boundary_bonus + (1_300 - pos_penalty - len_penalty));
    }

    if mode == FilterMode::Substring {
        return None;
    }

    fuzzy_subsequence_score(raw, cand, q_chars)
}

fn is_word_boundary_byte(s: &str, byte_idx: usize) -> bool {
    if byte_idx == 0 {
        return true;
    }
    let Some(prev) = s[..byte_idx].chars().next_back() else {
        return true;
    };
    is_separator(prev)
}

fn is_separator(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '-' | '_' | '/' | '\\' | '.' | ':' | ',' | '(' | '[')
}

fn fuzzy_subsequence_score(raw: &str, cand: &str, q_chars: &[char]) -> Option<i64> {
    let cand_chars: Vec<char> = cand.chars().collect();
    if q_chars.len() > cand_chars.len() {
        return None;
    }
    let raw_chars: Vec<char> = raw.chars().collect();
    let same_len = raw_chars.len() == cand_chars.len();

    let mut score: i64 = 1_000;
    let mut ci = 0usize;
    let mut prev_match: Option<usize> = None;
    let mut consecutive = 0i64;

    for &qc in q_chars {
        // Prefer a boundary match if one exists ahead before falling back to first match.
        let mut chosen: Option<usize> = None;
        let mut first: Option<usize> = None;
        let mut scan = ci;
        while scan < cand_chars.len() {
            if cand_chars[scan] == qc {
                if first.is_none() {
                    first = Some(scan);
                }
                let boundary = scan == 0
                    || is_separator(cand_chars[scan - 1])
                    || (same_len
                        && raw_chars[scan].is_uppercase()
                        && raw_chars[scan - 1].is_lowercase());
                if boundary {
                    chosen = Some(scan);
                    break;
                }
                if prev_match.is_some_and(|p| scan == p + 1) {
                    chosen = Some(scan);
                    break;
                }
            }
            scan += 1;
        }

        let pos = chosen.or(first)?;
        if let Some(prev) = prev_match {
            if pos == prev + 1 {
                consecutive += 1;
                score += 60 + (consecutive * 20).min(120);
            } else {
                consecutive = 0;
                score -= ((pos - prev - 1) as i64 * 4).min(80);
            }
        } else {
            score -= (pos as i64 * 3).min(120);
        }

        let boundary = pos == 0
            || is_separator(cand_chars[pos - 1])
            || (same_len && raw_chars[pos].is_uppercase() && raw_chars[pos - 1].is_lowercase());
        if boundary {
            score += 80;
        }

        prev_match = Some(pos);
        ci = pos + 1;
    }

    let excess = (cand_chars.len().saturating_sub(q_chars.len()) as i64).min(400);
    Some((score - excess).clamp(1, 3_999))
}

/// One column in a multi-key [`sort_indices`] request.
#[derive(Clone, Debug)]
pub struct SortKeyColumn {
    pub values: Vec<Value>,
    pub descending: bool,
    pub natural: bool,
    pub case_sensitive: bool,
    pub nulls_last: bool,
}

enum PreparedKey {
    Null,
    Bool(bool),
    Number(f64),
    Str { raw: String, folded: Option<String> },
}

struct PreparedColumn {
    keys: Vec<PreparedKey>,
    descending: bool,
    natural: bool,
    nulls_last: bool,
}

/// Computes a stable 1-based index permutation sorting rows by one or more key columns.
pub fn sort_indices(
    columns: &[SortKeyColumn],
    max_items: usize,
) -> Result<Vec<usize>, ModuleFault> {
    if columns.is_empty() {
        return Ok(Vec::new());
    }
    let len = columns[0].values.len();
    if len > max_items {
        return Err(ModuleFault::limit("sort_indices exceeds max_items"));
    }
    for col in columns.iter().skip(1) {
        if col.values.len() != len {
            return Err(ModuleFault::invalid_argument(
                "all sort key columns must have equal length",
            ));
        }
    }
    if len == 0 {
        return Ok(Vec::new());
    }

    let mut prepared = Vec::with_capacity(columns.len());
    for col in columns {
        let mut keys = Vec::with_capacity(len);
        for v in &col.values {
            let pk = match v {
                Value::Null => PreparedKey::Null,
                Value::Bool(b) => PreparedKey::Bool(*b),
                Value::Number(n) => {
                    if !n.is_finite() {
                        return Err(ModuleFault::invalid_argument(
                            "sort key contains non-finite number",
                        ));
                    }
                    PreparedKey::Number(*n)
                }
                Value::Str(s) => PreparedKey::Str {
                    folded: if col.case_sensitive {
                        None
                    } else {
                        Some(case_fold(s))
                    },
                    raw: s.clone(),
                },
                _ => {
                    return Err(ModuleFault::invalid_argument(
                        "sort key values must be string, number, bool, or nil",
                    ));
                }
            };
            keys.push(pk);
        }
        prepared.push(PreparedColumn {
            keys,
            descending: col.descending,
            natural: col.natural,
            nulls_last: col.nulls_last,
        });
    }

    let mut order: Vec<usize> = (0..len).collect();
    order.sort_by(|&a, &b| {
        for col in &prepared {
            let ord = compare_prepared(&col.keys[a], &col.keys[b], col);
            if ord != Ordering::Equal {
                return ord;
            }
        }
        a.cmp(&b)
    });

    Ok(order.into_iter().map(|i| i + 1).collect())
}

fn compare_prepared(a: &PreparedKey, b: &PreparedKey, col: &PreparedColumn) -> Ordering {
    match (a, b) {
        (PreparedKey::Null, PreparedKey::Null) => Ordering::Equal,
        (PreparedKey::Null, _) => {
            if col.nulls_last {
                Ordering::Greater
            } else {
                Ordering::Less
            }
        }
        (_, PreparedKey::Null) => {
            if col.nulls_last {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        }
        _ => {
            let base = match (a, b) {
                (PreparedKey::Bool(x), PreparedKey::Bool(y)) => x.cmp(y),
                (PreparedKey::Number(x), PreparedKey::Number(y)) => x.total_cmp(y),
                (
                    PreparedKey::Str {
                        raw: ra,
                        folded: fa,
                    },
                    PreparedKey::Str {
                        raw: rb,
                        folded: fb,
                    },
                ) => compare_strings(ra, fa.as_deref(), rb, fb.as_deref(), col.natural),
                (x, y) => key_rank(x).cmp(&key_rank(y)),
            };
            if col.descending { base.reverse() } else { base }
        }
    }
}

fn compare_strings(
    ra: &str,
    fa: Option<&str>,
    rb: &str,
    fb: Option<&str>,
    natural: bool,
) -> Ordering {
    match (fa, fb) {
        (Some(a), Some(b)) => {
            if natural {
                natural_compare_raw(a, b).then_with(|| natural_compare_raw(ra, rb))
            } else {
                a.cmp(b).then_with(|| ra.cmp(rb))
            }
        }
        _ => {
            if natural {
                natural_compare_raw(ra, rb)
            } else {
                ra.cmp(rb)
            }
        }
    }
}

const fn key_rank(k: &PreparedKey) -> u8 {
    match k {
        PreparedKey::Null => 0,
        PreparedKey::Bool(_) => 1,
        PreparedKey::Number(_) => 2,
        PreparedKey::Str { .. } => 3,
    }
}
