//! HTML fragments and a bounded subset of CSS selectors.

use super::HtmlPluginBuilder;
use perigee_sdk::CancelFlag;
use perigee_types::ModuleFault;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub(crate) struct Document {
    pub(crate) nodes: Vec<Node>,
    pub(crate) scripts: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub(crate) parent: Option<usize>,
    pub(crate) children: Vec<usize>,
    pub(crate) kind: NodeKind,
}

#[derive(Debug, Clone)]
pub(crate) enum NodeKind {
    Root,
    Element(ElementData),
    Text(String),
}

#[derive(Debug, Clone)]
pub(crate) struct ElementData {
    pub(crate) tag: String,
    pub(crate) attrs: BTreeMap<String, String>,
}

impl ElementData {
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub(crate) fn id(&self) -> &str {
        self.attr("id").unwrap_or("")
    }

    pub(crate) fn class_name(&self) -> &str {
        self.attr("class").unwrap_or("")
    }

    pub(crate) fn has_class(&self, needle: &str) -> bool {
        self.class_name()
            .split(is_html_space)
            .any(|token| token == needle)
    }
}

impl Document {
    pub(crate) fn parse(
        html: &str,
        limits: HtmlPluginBuilder,
        cancel: &CancelFlag,
    ) -> Result<Self, ModuleFault> {
        if cancel.is_cancelled() {
            return Err(ModuleFault::cancelled("HTML parsing cancelled"));
        }
        if html.len() > limits.max_html_bytes {
            return Err(ModuleFault::limit("HTML input exceeds max_html_bytes"));
        }
        let mut doc = Self {
            nodes: vec![Node {
                parent: None,
                children: Vec::new(),
                kind: NodeKind::Root,
            }],
            scripts: Vec::new(),
        };
        let mut stack: Vec<usize> = vec![0];
        let bytes = html.as_bytes();
        let mut pos = 0usize;

        while pos < bytes.len() {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("HTML parsing cancelled"));
            }
            let Some(rel_lt) = html.get(pos..).and_then(|s| s.find('<')) else {
                doc.push_text(
                    stack.last().copied().unwrap_or(0),
                    &html[pos..],
                    limits.max_nodes,
                )?;
                break;
            };
            let lt = pos + rel_lt;
            if lt > pos {
                doc.push_text(
                    stack.last().copied().unwrap_or(0),
                    &html[pos..lt],
                    limits.max_nodes,
                )?;
            }

            let next_byte = bytes.get(lt + 1).copied();
            match next_byte {
                Some(b'!') => {
                    if html.get(lt..lt + 4) == Some("<!--") {
                        pos = skip_comment(html, lt + 4);
                    } else {
                        pos = skip_until_gt(html, lt + 2);
                    }
                }
                Some(b'?') => {
                    pos = skip_until_gt(html, lt + 2);
                }
                Some(b'/') => {
                    let (name, after) = scan_end_tag(html, lt);
                    pos = after;
                    if !name.is_empty() {
                        close_tag(&doc.nodes, &mut stack, &name);
                    }
                }
                Some(b) if b.is_ascii_alphabetic() => {
                    let (name, attrs, self_closing, after) = scan_start_tag(html, lt);
                    pos = after;
                    if name.is_empty() {
                        continue;
                    }
                    apply_implicit_close(&doc.nodes, &mut stack, &name);
                    if stack.len() > limits.max_depth {
                        return Err(ModuleFault::limit("HTML exceeds max_depth"));
                    }
                    doc.check_room(limits.max_nodes)?;
                    if is_raw_text_tag(&name) {
                        let (raw_body, next_pos) = scan_raw_text(html, pos, &name);
                        pos = next_pos;
                        if name == "script" && !raw_body.trim().is_empty() {
                            doc.scripts.push(raw_body.to_owned());
                        }
                        continue;
                    }
                    let parent = stack.last().copied().unwrap_or(0);
                    let id = doc.nodes.len();
                    doc.nodes.push(Node {
                        parent: Some(parent),
                        children: Vec::new(),
                        kind: NodeKind::Element(ElementData {
                            tag: name.clone(),
                            attrs,
                        }),
                    });
                    doc.nodes[parent].children.push(id);
                    if !self_closing && !is_void_tag(&name) {
                        stack.push(id);
                    }
                }
                _ => {
                    doc.push_text(stack.last().copied().unwrap_or(0), "<", limits.max_nodes)?;
                    pos = lt + 1;
                }
            }
        }

        Ok(doc)
    }

    fn check_room(&self, max_nodes: usize) -> Result<(), ModuleFault> {
        // The synthetic root is free. Retained script bodies count as nodes.
        if self.nodes.len() - 1 + self.scripts.len() >= max_nodes {
            return Err(ModuleFault::limit("HTML exceeds max_nodes"));
        }
        Ok(())
    }

    fn push_text(&mut self, parent: usize, raw: &str, max_nodes: usize) -> Result<(), ModuleFault> {
        self.check_room(max_nodes)?;
        let decoded = decode_entities(raw);
        let id = self.nodes.len();
        self.nodes.push(Node {
            parent: Some(parent),
            children: Vec::new(),
            kind: NodeKind::Text(decoded),
        });
        self.nodes[parent].children.push(id);
        Ok(())
    }

    pub(crate) fn element(&self, id: usize) -> Option<&ElementData> {
        match &self.nodes.get(id)?.kind {
            NodeKind::Element(el) => Some(el),
            _ => None,
        }
    }

    pub(crate) fn compact_text(&self, root_id: usize) -> String {
        let mut out = String::new();
        let mut pending_space = false;
        self.collect_text(root_id, &mut out, &mut pending_space);
        out
    }

    fn collect_text(&self, id: usize, out: &mut String, pending_space: &mut bool) {
        let Some(node) = self.nodes.get(id) else {
            return;
        };
        match &node.kind {
            NodeKind::Text(text) => {
                for ch in text.chars() {
                    if ch.is_whitespace() || ch == '\u{00A0}' {
                        if !out.is_empty() {
                            *pending_space = true;
                        }
                    } else {
                        if *pending_space {
                            out.push(' ');
                            *pending_space = false;
                        }
                        out.push(ch);
                    }
                }
            }
            NodeKind::Element(el) => {
                let is_break = matches!(
                    el.tag.as_str(),
                    "br" | "p" | "div" | "li" | "tr" | "td" | "th"
                );
                if is_break && !out.is_empty() {
                    *pending_space = true;
                }
                for &child in &node.children {
                    self.collect_text(child, out, pending_space);
                }
                if is_break && !out.is_empty() {
                    *pending_space = true;
                }
            }
            NodeKind::Root => {
                for &child in &node.children {
                    self.collect_text(child, out, pending_space);
                }
            }
        }
    }

    pub(crate) fn descendants(&self, root_id: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![root_id];
        while let Some(id) = stack.pop() {
            if id != root_id {
                out.push(id);
            }
            if let Some(node) = self.nodes.get(id) {
                for &child in node.children.iter().rev() {
                    stack.push(child);
                }
            }
        }
        out
    }

    pub(crate) fn select(
        &self,
        root_id: usize,
        selector: &str,
        max_results: usize,
    ) -> Result<Vec<usize>, String> {
        if selector.len() > 2048 {
            return Err("selector too long".into());
        }
        let parsed = parse_selector_list(selector)?;
        let terms = parsed
            .iter()
            .flat_map(|s| &s.parts)
            .map(|p| 1 + p.compound.classes.len() + p.compound.attrs.len())
            .sum::<usize>();
        if terms > 64 {
            return Err("too many selector terms".into());
        }
        let ids = self.descendants(root_id);
        if parsed.len() == 1 && parsed[0].parts.len() == 1 {
            let compound = &parsed[0].parts[0].compound;
            return Ok(ids
                .into_iter()
                .filter(|&id| self.matches_compound(id, compound))
                .take(max_results)
                .collect());
        }
        let mut selected = vec![false; self.nodes.len()];
        // Track matched prefixes in document order. Backtracking over repeated descendant
        // combinators would explore exponentially many paths through a deep tree.
        let mut prefix = vec![false; self.nodes.len()];
        let mut ancestor = vec![false; self.nodes.len()];
        for complex in parsed {
            for part in complex.parts {
                // Walk forward to propagate the previous part, then replace its matches.
                for &id in &ids {
                    let parent = self.nodes[id].parent.unwrap_or(root_id);
                    ancestor[id] = match part.combinator {
                        None => true,
                        Some(Combinator::Child) => prefix[parent],
                        Some(Combinator::Descendant) => prefix[parent] || ancestor[parent],
                    };
                }
                for &id in &ids {
                    prefix[id] = ancestor[id] && self.matches_compound(id, &part.compound);
                }
            }
            for &id in &ids {
                selected[id] |= prefix[id];
            }
        }
        Ok(ids
            .into_iter()
            .filter(|&id| selected[id])
            .take(max_results)
            .collect())
    }

    fn matches_compound(&self, id: usize, compound: &CompoundSelector) -> bool {
        let Some(el) = self.element(id) else {
            return false;
        };
        if let Some(tag) = &compound.tag
            && tag != "*"
            && el.tag != *tag
        {
            return false;
        }
        if let Some(expected_id) = &compound.id
            && el.id() != expected_id.as_str()
        {
            return false;
        }
        for class in &compound.classes {
            if !el.has_class(class) {
                return false;
            }
        }
        for attr in &compound.attrs {
            let Some(val) = el.attr(&attr.name) else {
                return false;
            };
            let matched = match &attr.op {
                AttrOp::Exists => true,
                AttrOp::Equals(target) => val == target,
                AttrOp::Contains(target) => !target.is_empty() && val.contains(target.as_str()),
                AttrOp::StartsWith(target) => {
                    !target.is_empty() && val.starts_with(target.as_str())
                }
                AttrOp::EndsWith(target) => !target.is_empty() && val.ends_with(target.as_str()),
            };
            if !matched {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
}

struct ComplexSelector {
    parts: Vec<SelectorPart>,
}

struct SelectorPart {
    combinator: Option<Combinator>,
    compound: CompoundSelector,
}

#[derive(Default)]
struct CompoundSelector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<AttrSelector>,
}

struct AttrSelector {
    name: String,
    op: AttrOp,
}

enum AttrOp {
    Exists,
    Equals(String),
    Contains(String),
    StartsWith(String),
    EndsWith(String),
}

fn parse_selector_list(input: &str) -> Result<Vec<ComplexSelector>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("selector must not be empty".to_owned());
    }
    let mut out = Vec::new();
    for raw in split_top_level_commas(trimmed) {
        let part = raw.trim();
        if part.is_empty() {
            return Err("empty selector segment".to_owned());
        }
        out.push(parse_complex_selector(part)?);
    }
    Ok(out)
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<char> = None;
    for (i, ch) in s.char_indices() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            ',' if bracket_depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

fn parse_complex_selector(input: &str) -> Result<ComplexSelector, String> {
    let bytes = input.as_bytes();
    let mut pos = 0usize;
    let mut parts: Vec<SelectorPart> = Vec::new();
    let mut next_combinator: Option<Combinator> = None;

    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        if bytes[pos] == b'>' {
            if parts.is_empty() || next_combinator.is_some() {
                return Err("selector cannot start with '>'".to_owned());
            }
            next_combinator = Some(Combinator::Child);
            pos += 1;
            continue;
        }
        let (compound, next_pos) = parse_compound_selector(input, pos)?;
        let combinator = if parts.is_empty() {
            None
        } else {
            Some(next_combinator.unwrap_or(Combinator::Descendant))
        };
        parts.push(SelectorPart {
            combinator,
            compound,
        });
        next_combinator = None;
        pos = next_pos;
    }
    if parts.is_empty() || next_combinator.is_some() {
        return Err("invalid selector".to_owned());
    }
    Ok(ComplexSelector { parts })
}

fn parse_compound_selector(input: &str, start: usize) -> Result<(CompoundSelector, usize), String> {
    let bytes = input.as_bytes();
    let mut pos = start;
    let mut compound = CompoundSelector::default();
    let mut matched_any = false;

    if pos < bytes.len() && bytes[pos] == b'*' {
        compound.tag = Some("*".to_owned());
        pos += 1;
        matched_any = true;
    } else if pos < bytes.len() && bytes[pos].is_ascii_alphabetic() {
        let tag_start = pos;
        while pos < bytes.len()
            && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'-' || bytes[pos] == b'_')
        {
            pos += 1;
        }
        compound.tag = Some(input[tag_start..pos].to_ascii_lowercase());
        matched_any = true;
    }

    while pos < bytes.len() {
        match bytes[pos] {
            b'#' => {
                pos += 1;
                let id_start = pos;
                while pos < bytes.len() && is_ident_byte(bytes[pos]) {
                    pos += 1;
                }
                if pos == id_start {
                    return Err("expected id after '#'".to_owned());
                }
                compound.id = Some(input[id_start..pos].to_owned());
                matched_any = true;
            }
            b'.' => {
                pos += 1;
                let cls_start = pos;
                while pos < bytes.len() && is_ident_byte(bytes[pos]) {
                    pos += 1;
                }
                if pos == cls_start {
                    return Err("expected class after '.'".to_owned());
                }
                compound.classes.push(input[cls_start..pos].to_owned());
                matched_any = true;
            }
            b'[' => {
                let (attr, next_pos) = parse_attr_selector(input, pos + 1)?;
                compound.attrs.push(attr);
                pos = next_pos;
                matched_any = true;
            }
            b' ' | b'\t' | b'\n' | b'\r' | b'>' => break,
            other => {
                return Err(format!(
                    "unexpected character '{}' in selector",
                    other as char
                ));
            }
        }
    }

    if !matched_any {
        return Err("empty compound selector".to_owned());
    }
    Ok((compound, pos))
}

fn parse_attr_selector(input: &str, mut pos: usize) -> Result<(AttrSelector, usize), String> {
    let bytes = input.as_bytes();
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    let name_start = pos;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    if pos == name_start {
        return Err("expected attribute name in [...]".to_owned());
    }
    let name = input[name_start..pos].to_ascii_lowercase();
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    if pos < bytes.len() && bytes[pos] == b']' {
        return Ok((
            AttrSelector {
                name,
                op: AttrOp::Exists,
            },
            pos + 1,
        ));
    }
    let op_kind = if input.get(pos..pos + 2) == Some("*=") {
        pos += 2;
        "*"
    } else if input.get(pos..pos + 2) == Some("^=") {
        pos += 2;
        "^"
    } else if input.get(pos..pos + 2) == Some("$=") {
        pos += 2;
        "$"
    } else if bytes.get(pos) == Some(&b'=') {
        pos += 1;
        "="
    } else {
        return Err("expected attribute operator in [...]".to_owned());
    };
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    let val = if let Some(&q @ (b'"' | b'\'')) = bytes.get(pos) {
        pos += 1;
        let val_start = pos;
        let Some(rel) = input.get(pos..).and_then(|s| s.find(q as char)) else {
            return Err("unterminated quoted attribute value".to_owned());
        };
        let end = pos + rel;
        pos = end + 1;
        input[val_start..end].to_owned()
    } else {
        let val_start = pos;
        while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b']' {
            pos += 1;
        }
        input[val_start..pos].to_owned()
    };
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    if bytes.get(pos) != Some(&b']') {
        return Err("expected closing ']' in attribute selector".to_owned());
    }
    let op = match op_kind {
        "*" => AttrOp::Contains(val),
        "^" => AttrOp::StartsWith(val),
        "$" => AttrOp::EndsWith(val),
        _ => AttrOp::Equals(val),
    };
    Ok((AttrSelector { name, op }, pos + 1))
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':')
}

fn is_html_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

fn is_html_space_byte(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0C')
}

fn is_raw_text_tag(name: &str) -> bool {
    matches!(name, "script" | "style")
}

fn is_void_tag(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn skip_comment(html: &str, start: usize) -> usize {
    if let Some(rel) = html.get(start..).and_then(|s| s.find("-->")) {
        start + rel + 3
    } else {
        html.len()
    }
}

fn skip_until_gt(html: &str, start: usize) -> usize {
    if let Some(rel) = html.get(start..).and_then(|s| s.find('>')) {
        start + rel + 1
    } else {
        html.len()
    }
}

fn scan_raw_text<'a>(html: &'a str, start: usize, tag: &str) -> (&'a str, usize) {
    let mut cursor = start;
    while let Some(rel) = html.get(cursor..).and_then(|s| s.find("</")) {
        let close_start = cursor + rel;
        let name_start = close_start + 2;
        let name_end = name_start + tag.len();
        if html
            .get(name_start..name_end)
            .is_some_and(|cand| cand.eq_ignore_ascii_case(tag))
            && matches!(
                html.as_bytes().get(name_end).copied(),
                Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r' | b'\x0C') | None
            )
        {
            let after = skip_until_gt(html, name_end);
            return (&html[start..close_start], after);
        }
        cursor = name_start;
    }
    (&html[start..], html.len())
}

fn scan_end_tag(html: &str, lt: usize) -> (String, usize) {
    let bytes = html.as_bytes();
    let name_start = lt + 2;
    let mut i = name_start;
    while let Some(&b) = bytes.get(i) {
        if is_html_space_byte(b) || b == b'>' || b == b'/' {
            break;
        }
        i += 1;
    }
    let name = html.get(name_start..i).unwrap_or("").to_ascii_lowercase();
    let after = skip_until_gt(html, i);
    (name, after)
}

fn scan_start_tag(html: &str, lt: usize) -> (String, BTreeMap<String, String>, bool, usize) {
    let bytes = html.as_bytes();
    let name_start = lt + 1;
    let mut i = name_start;
    while let Some(&b) = bytes.get(i) {
        if is_html_space_byte(b) || b == b'>' || b == b'/' {
            break;
        }
        i += 1;
    }
    let name = html.get(name_start..i).unwrap_or("").to_ascii_lowercase();
    let mut attrs = BTreeMap::new();
    let mut self_closing = false;

    while i < bytes.len() {
        while i < bytes.len() && is_html_space_byte(bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'>' {
            i += 1;
            break;
        }
        if bytes[i] == b'/' {
            if bytes.get(i + 1) == Some(&b'>') {
                self_closing = true;
                i += 2;
                break;
            }
            i += 1;
            continue;
        }
        let attr_start = i;
        while i < bytes.len()
            && !is_html_space_byte(bytes[i])
            && !matches!(bytes[i], b'=' | b'>' | b'/')
        {
            i += 1;
        }
        let attr_name = html.get(attr_start..i).unwrap_or("").to_ascii_lowercase();
        if attr_name.is_empty() {
            i += 1;
            continue;
        }
        while i < bytes.len() && is_html_space_byte(bytes[i]) {
            i += 1;
        }
        let value = if bytes.get(i) == Some(&b'=') {
            i += 1;
            while i < bytes.len() && is_html_space_byte(bytes[i]) {
                i += 1;
            }
            match bytes.get(i).copied() {
                Some(q @ (b'"' | b'\'')) => {
                    i += 1;
                    let val_start = i;
                    if let Some(rel) = html.get(i..).and_then(|s| s.find(q as char)) {
                        let val_end = i + rel;
                        i = val_end + 1;
                        decode_entities(&html[val_start..val_end])
                    } else {
                        i = bytes.len();
                        decode_entities(&html[val_start..])
                    }
                }
                Some(_) => {
                    let val_start = i;
                    while i < bytes.len() && !is_html_space_byte(bytes[i]) && bytes[i] != b'>' {
                        i += 1;
                    }
                    decode_entities(&html[val_start..i])
                }
                None => String::new(),
            }
        } else {
            String::new()
        };
        attrs.entry(attr_name).or_insert(value);
    }

    (name, attrs, self_closing, i)
}

fn tag_of(nodes: &[Node], id: usize) -> Option<&str> {
    match &nodes.get(id)?.kind {
        NodeKind::Element(el) => Some(el.tag.as_str()),
        _ => None,
    }
}

fn apply_implicit_close(nodes: &[Node], stack: &mut Vec<usize>, next_tag: &str) {
    match next_tag {
        "td" | "th" => {
            while let Some(&top) = stack.last() {
                match tag_of(nodes, top) {
                    Some("td" | "th") => {
                        stack.pop();
                    }
                    Some("tr" | "tbody" | "thead" | "tfoot" | "table") | None => break,
                    _ => {
                        if stack
                            .iter()
                            .rev()
                            .any(|&id| matches!(tag_of(nodes, id), Some("td" | "th")))
                        {
                            stack.pop();
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        "tr" => {
            while let Some(&top) = stack.last() {
                match tag_of(nodes, top) {
                    Some("table" | "tbody" | "thead" | "tfoot") | None => break,
                    _ => {
                        if stack
                            .iter()
                            .rev()
                            .any(|&id| tag_of(nodes, id) == Some("tr"))
                        {
                            stack.pop();
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        "tbody" | "thead" | "tfoot" => {
            while let Some(&top) = stack.last() {
                match tag_of(nodes, top) {
                    Some("table") | None => break,
                    _ => {
                        if stack.iter().rev().any(|&id| {
                            matches!(tag_of(nodes, id), Some("tbody" | "thead" | "tfoot"))
                        }) {
                            stack.pop();
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        "option" if stack.last().and_then(|&id| tag_of(nodes, id)) == Some("option") => {
            stack.pop();
        }
        "p" if stack.last().and_then(|&id| tag_of(nodes, id)) == Some("p") => {
            stack.pop();
        }
        _ => {}
    }
}

fn close_tag(nodes: &[Node], stack: &mut Vec<usize>, closing: &str) {
    // Only pop up to the nearest matching ancestor; don't cross table boundaries for cell/row tags.
    let stop_at_table = matches!(closing, "td" | "th" | "tr" | "tbody" | "thead" | "tfoot");
    let mut found = None;
    for idx in (1..stack.len()).rev() {
        let Some(tag) = tag_of(nodes, stack[idx]) else {
            continue;
        };
        if tag == closing {
            found = Some(idx);
            break;
        }
        if stop_at_table && tag == "table" {
            break;
        }
    }
    if let Some(idx) = found {
        stack.truncate(idx);
    }
}

pub(crate) fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        let Some(semi) = after_amp.bytes().take(17).position(|b| b == b';') else {
            out.push('&');
            rest = after_amp;
            continue;
        };
        let entity = &after_amp[..semi];
        if let Some(decoded) = decode_one_entity(entity) {
            out.push_str(&decoded);
            rest = &after_amp[semi + 1..];
        } else {
            out.push('&');
            rest = after_amp;
        }
    }
    out.push_str(rest);
    out
}

fn decode_one_entity(entity: &str) -> Option<String> {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        let code = u32::from_str_radix(hex, 16).ok()?;
        let ch = char::from_u32(code)?;
        return Some(ch.to_string());
    }
    if let Some(dec) = entity.strip_prefix('#') {
        let code = dec.parse::<u32>().ok()?;
        let ch = char::from_u32(code)?;
        return Some(ch.to_string());
    }
    let ch = match entity {
        "amp" | "AMP" => "&",
        "lt" | "LT" => "<",
        "gt" | "GT" => ">",
        "quot" | "QUOT" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "ndash" => "–",
        "mdash" => "—",
        "copy" => "©",
        _ => return None,
    };
    Some(ch.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use perigee_types::error::FaultCode;

    #[test]
    fn limits_include_text_and_scripts_and_reject_partial_trees() {
        let limits = HtmlPluginBuilder::default().max_nodes(2).max_depth(1);
        let cancel = CancelFlag::new();
        for input in ["<b>x</b>", "<script>x</script><br>"] {
            Document::parse(input, limits, &cancel).unwrap();
        }
        for input in ["<b><i>", "<b>x</b>y", "<script>x</script><br>z"] {
            let err = Document::parse(input, limits, &cancel).unwrap_err();
            assert_eq!(err.code, FaultCode::Limit);
        }
        cancel.cancel();
        assert_eq!(
            Document::parse("<b>", limits, &cancel).unwrap_err().code,
            FaultCode::Cancelled
        );
    }

    #[test]
    fn selectors_are_scoped_ordered_and_bounded() {
        let html = format!(
            "<main><div><b>α</b></div><b>β</b></main><b>γ</b>{}",
            "<section>".repeat(100)
        );
        let doc = Document::parse(&html, Default::default(), &CancelFlag::new()).unwrap();
        let root = doc.select(0, "main", 1).unwrap()[0];
        let matches = doc.select(root, "div > b, b", 10).unwrap();
        assert_eq!(matches.len(), 2);
        assert_eq!(doc.compact_text(matches[0]), "α");
        assert!(doc.select(root, "main b", 2).unwrap().is_empty());
        assert!(
            doc.select(0, &format!("missing {}", "section ".repeat(30)), 1)
                .unwrap()
                .is_empty()
        );
        for bad in ["", "b >", "div >> b", "[x=", &"b ".repeat(65)] {
            assert!(doc.select(0, bad, 1).is_err());
        }
        assert_eq!(decode_entities("&&&#x1F600;&unknown;"), "&&😀&unknown;");
    }
}
