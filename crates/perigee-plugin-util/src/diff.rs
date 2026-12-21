//! Pure-Rust keyed list diff (`diff_keys`, O(N log N) LIS minimal-move) and line-level text diff
//! (`diff_text`, Myers shortest edit script with bounded fallback).

use std::collections::HashMap;

use perigee_types::ModuleFault;

/// Operation kind emitted by [`diff_keys`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyDiffKind {
    Keep,
    Insert,
    Delete,
    Move,
}

/// One keyed list diff operation using 1-based Luau indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyDiffOp {
    pub kind: KeyDiffKind,
    pub key: String,
    pub old_index: Option<usize>,
    pub new_index: Option<usize>,
}

/// Full result of [`diff_keys`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyDiffResult {
    pub ops: Vec<KeyDiffOp>,
    pub kept: usize,
    pub inserted: usize,
    pub deleted: usize,
    pub moved: usize,
}

/// Computes a minimal-move diff between `old_keys` and `new_keys` in O(N log N) time using
/// longest increasing subsequence (LIS) over surviving keys.
///
/// Rejects duplicate keys within `old_keys` or within `new_keys`.
pub fn diff_keys(
    old_keys: &[String],
    new_keys: &[String],
    max_items: usize,
) -> Result<KeyDiffResult, ModuleFault> {
    if old_keys.len() > max_items || new_keys.len() > max_items {
        return Err(ModuleFault::limit("diff_keys exceeds max_items"));
    }

    let mut old_pos: HashMap<&str, usize> = HashMap::with_capacity(old_keys.len());
    for (i, k) in old_keys.iter().enumerate() {
        if old_pos.insert(k.as_str(), i).is_some() {
            return Err(ModuleFault::invalid_argument("duplicate key in old_keys"));
        }
    }

    let mut new_pos: HashMap<&str, usize> = HashMap::with_capacity(new_keys.len());
    for (i, k) in new_keys.iter().enumerate() {
        if new_pos.insert(k.as_str(), i).is_some() {
            return Err(ModuleFault::invalid_argument("duplicate key in new_keys"));
        }
    }

    let mut ops = Vec::with_capacity(old_keys.len() + new_keys.len());
    let mut deleted = 0usize;
    for (i, k) in old_keys.iter().enumerate() {
        if !new_pos.contains_key(k.as_str()) {
            deleted += 1;
            ops.push(KeyDiffOp {
                kind: KeyDiffKind::Delete,
                key: k.clone(),
                old_index: Some(i + 1),
                new_index: None,
            });
        }
    }

    // Collect surviving elements in new_keys order as (new_idx, old_idx) pairs.
    let mut surviving_old: Vec<usize> = Vec::with_capacity(new_keys.len());
    let mut surviving_new: Vec<usize> = Vec::with_capacity(new_keys.len());
    for (new_idx, k) in new_keys.iter().enumerate() {
        if let Some(&old_idx) = old_pos.get(k.as_str()) {
            surviving_old.push(old_idx);
            surviving_new.push(new_idx);
        }
    }

    let lis_flags = longest_increasing_subsequence_flags(&surviving_old);
    let mut is_kept_new = vec![false; new_keys.len()];
    for (pos, &in_lis) in lis_flags.iter().enumerate() {
        if in_lis {
            is_kept_new[surviving_new[pos]] = true;
        }
    }

    let mut kept = 0usize;
    let mut moved = 0usize;
    let mut inserted = 0usize;
    for (new_idx, k) in new_keys.iter().enumerate() {
        match old_pos.get(k.as_str()) {
            Some(&old_idx) => {
                if is_kept_new[new_idx] {
                    kept += 1;
                    ops.push(KeyDiffOp {
                        kind: KeyDiffKind::Keep,
                        key: k.clone(),
                        old_index: Some(old_idx + 1),
                        new_index: Some(new_idx + 1),
                    });
                } else {
                    moved += 1;
                    ops.push(KeyDiffOp {
                        kind: KeyDiffKind::Move,
                        key: k.clone(),
                        old_index: Some(old_idx + 1),
                        new_index: Some(new_idx + 1),
                    });
                }
            }
            None => {
                inserted += 1;
                ops.push(KeyDiffOp {
                    kind: KeyDiffKind::Insert,
                    key: k.clone(),
                    old_index: None,
                    new_index: Some(new_idx + 1),
                });
            }
        }
    }

    Ok(KeyDiffResult {
        ops,
        kept,
        inserted,
        deleted,
        moved,
    })
}

/// Returns a boolean mask marking one strictly increasing subsequence of maximum length.
fn longest_increasing_subsequence_flags(seq: &[usize]) -> Vec<bool> {
    let n = seq.len();
    let mut flags = vec![false; n];
    if n == 0 {
        return flags;
    }

    // tails[len - 1] = index in `seq` of the smallest tail value of an increasing subseq of length `len`.
    let mut tails: Vec<usize> = Vec::with_capacity(n);
    let mut prev: Vec<usize> = vec![usize::MAX; n];

    for (i, &val) in seq.iter().enumerate() {
        let pos = tails.partition_point(|&tail_idx| seq[tail_idx] < val);
        if pos > 0 {
            prev[i] = tails[pos - 1];
        }
        if pos == tails.len() {
            tails.push(i);
        } else {
            tails[pos] = i;
        }
    }

    let mut cur = *tails.last().expect("non-empty seq");
    while cur != usize::MAX {
        flags[cur] = true;
        cur = prev[cur];
    }
    flags
}

/// Operation kind emitted by [`diff_text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextDiffKind {
    Equal,
    Insert,
    Delete,
}

/// One line entry in a [`diff_text`] result using 1-based line numbers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextDiffLine {
    pub kind: TextDiffKind,
    pub text: String,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
}

/// Computes a line-level diff between `old_text` and `new_text` using prefix/suffix trimming and
/// Myers' shortest edit script (with a bounded edit-distance fallback for huge diffs).
pub fn diff_text(
    old_text: &str,
    new_text: &str,
    ignore_whitespace: bool,
    max_lines: usize,
) -> Result<Vec<TextDiffLine>, ModuleFault> {
    let old_lines = split_lines(old_text);
    let new_lines = split_lines(new_text);
    if old_lines.len() > max_lines || new_lines.len() > max_lines {
        return Err(ModuleFault::limit("diff_text exceeds max_lines"));
    }

    // Intern comparison keys to u32 IDs so Myers compares integers instead of strings.
    let mut intern: HashMap<String, u32> = HashMap::new();
    let mut intern_line = |line: &str| -> u32 {
        let key = if ignore_whitespace {
            collapse_ws_key(line)
        } else {
            line.to_owned()
        };
        if let Some(&id) = intern.get(&key) {
            id
        } else {
            let id = intern.len() as u32;
            intern.insert(key, id);
            id
        }
    };
    let a: Vec<u32> = old_lines.iter().map(|s| intern_line(s)).collect();
    let b: Vec<u32> = new_lines.iter().map(|s| intern_line(s)).collect();

    // Trim common prefix and suffix in O(N).
    let mut prefix = 0usize;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let a_mid = &a[prefix..a.len() - suffix];
    let b_mid = &b[prefix..b.len() - suffix];

    let mut out = Vec::with_capacity(old_lines.len().max(new_lines.len()));
    for (i, line) in new_lines.iter().enumerate().take(prefix) {
        out.push(TextDiffLine {
            kind: TextDiffKind::Equal,
            text: (*line).to_owned(),
            old_line: Some(i + 1),
            new_line: Some(i + 1),
        });
    }

    let mid_edits = myers_diff(a_mid, b_mid);
    let mut oi = prefix;
    let mut ni = prefix;
    for kind in mid_edits {
        match kind {
            TextDiffKind::Equal => {
                out.push(TextDiffLine {
                    kind: TextDiffKind::Equal,
                    text: new_lines[ni].to_owned(),
                    old_line: Some(oi + 1),
                    new_line: Some(ni + 1),
                });
                oi += 1;
                ni += 1;
            }
            TextDiffKind::Delete => {
                out.push(TextDiffLine {
                    kind: TextDiffKind::Delete,
                    text: old_lines[oi].to_owned(),
                    old_line: Some(oi + 1),
                    new_line: None,
                });
                oi += 1;
            }
            TextDiffKind::Insert => {
                out.push(TextDiffLine {
                    kind: TextDiffKind::Insert,
                    text: new_lines[ni].to_owned(),
                    old_line: None,
                    new_line: Some(ni + 1),
                });
                ni += 1;
            }
        }
    }

    let a_tail = a.len() - suffix;
    let b_tail = b.len() - suffix;
    for s in 0..suffix {
        out.push(TextDiffLine {
            kind: TextDiffKind::Equal,
            text: new_lines[b_tail + s].to_owned(),
            old_line: Some(a_tail + s + 1),
            new_line: Some(b_tail + s + 1),
        });
    }

    Ok(out)
}

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.lines().collect()
}

fn collapse_ws_key(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut prev_ws = false;
    for ch in line.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            prev_ws = false;
            out.push(ch);
        }
    }
    out
}

/// Myers O((N+M)*D) shortest edit script with a strict edit-distance cap so memory stays bounded.
fn myers_diff(a: &[u32], b: &[u32]) -> Vec<TextDiffKind> {
    let n = a.len();
    let m = b.len();
    if n == 0 {
        return vec![TextDiffKind::Insert; m];
    }
    if m == 0 {
        return vec![TextDiffKind::Delete; n];
    }

    let max_d = (n + m).min(1024);
    let offset = max_d as isize;
    let mut v = vec![0isize; 2 * max_d + 1];
    let mut trace: Vec<Vec<isize>> = Vec::new();

    for d in 0..=max_d {
        trace.push(v.clone());
        let d_i = d as isize;
        let mut k = -d_i;
        while k <= d_i {
            let idx = (k + offset) as usize;
            let mut x = if k == -d_i || (k != d_i && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = x - k;
            while (x as usize) < n && (y as usize) < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x as usize >= n && y as usize >= m {
                return backtrack_myers(&trace, n as isize, m as isize, offset);
            }
            k += 2;
        }
    }

    // Fallback when edit distance exceeds cap: emit deletions then insertions cleanly.
    let mut fallback = Vec::with_capacity(n + m);
    fallback.resize(n, TextDiffKind::Delete);
    fallback.resize(n + m, TextDiffKind::Insert);
    fallback
}

fn backtrack_myers(
    trace: &[Vec<isize>],
    mut x: isize,
    mut y: isize,
    offset: isize,
) -> Vec<TextDiffKind> {
    let mut rev_ops = Vec::new();
    for (d, v) in trace.iter().enumerate().rev() {
        let d_i = d as isize;
        let k = x - y;
        let idx = (k + offset) as usize;
        let prev_k = if d == 0 {
            0
        } else if k == -d_i || (k != d_i && v[idx - 1] < v[idx + 1]) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = if d == 0 {
            0
        } else {
            v[(prev_k + offset) as usize]
        };
        let prev_y = prev_x - prev_k;

        while x > prev_x && y > prev_y {
            rev_ops.push(TextDiffKind::Equal);
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == prev_x {
                rev_ops.push(TextDiffKind::Insert);
            } else {
                rev_ops.push(TextDiffKind::Delete);
            }
            x = prev_x;
            y = prev_y;
        }
    }
    rev_ops.reverse();
    rev_ops
}
