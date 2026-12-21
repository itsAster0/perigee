//! Lightweight streaming XML tokenizer for OOXML spreadsheet parts.
//!
//! Deliberately ignores `<!DOCTYPE ...>` / custom entity declarations so XML entity-expansion
//! (Billion Laughs) and XXE attacks are impossible by construction. Only the 5 standard XML
//! predefined entities and numeric character references are decoded.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum XmlEvent<'a> {
    Start {
        name: &'a str,
        attrs: Vec<(&'a str, String)>,
        empty: bool,
    },
    End(&'a str),
    Text(String),
}

pub(crate) struct XmlReader<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> XmlReader<'a> {
    pub(crate) fn new(input: &'a str) -> Self {
        // Strip UTF-8 BOM if present.
        let trimmed = input.strip_prefix('\u{feff}').unwrap_or(input);
        Self {
            input: trimmed,
            pos: 0,
        }
    }

    pub(crate) fn next_event(&mut self) -> Option<XmlEvent<'a>> {
        loop {
            if self.pos >= self.input.len() {
                return None;
            }
            let rest = &self.input[self.pos..];
            if !rest.starts_with('<') {
                let next_lt = rest.find('<').unwrap_or(rest.len());
                let raw = &rest[..next_lt];
                self.pos += next_lt;
                if !raw.is_empty() {
                    return Some(XmlEvent::Text(unescape_xml(raw)));
                }
                continue;
            }
            // Comments: <!-- ... -->
            if rest.starts_with("<!--") {
                if let Some(end) = rest.find("-->") {
                    self.pos += end + 3;
                } else {
                    self.pos = self.input.len();
                }
                continue;
            }
            // CDATA: <![CDATA[ ... ]]>
            if let Some(after) = rest.strip_prefix("<![CDATA[") {
                if let Some(end) = after.find("]]>") {
                    let text = after[..end].to_owned();
                    self.pos += 9 + end + 3;
                    return Some(XmlEvent::Text(text));
                } else {
                    self.pos = self.input.len();
                    return None;
                }
            }
            // Processing instructions: <? ... ?>
            if rest.starts_with("<?") {
                if let Some(end) = rest.find("?>") {
                    self.pos += end + 2;
                } else {
                    self.pos = self.input.len();
                }
                continue;
            }
            // DOCTYPE or other declarations: <! ... > (never expand custom entities).
            if rest.starts_with("<!") {
                let mut depth = 0usize;
                let mut in_quote: Option<u8> = None;
                let bytes = rest.as_bytes();
                let mut i = 0usize;
                while i < bytes.len() {
                    let b = bytes[i];
                    if let Some(q) = in_quote {
                        if b == q {
                            in_quote = None;
                        }
                    } else if b == b'"' || b == b'\'' {
                        in_quote = Some(b);
                    } else if b == b'<' {
                        depth += 1;
                    } else if b == b'>' {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    i += 1;
                }
                self.pos += i.max(1);
                continue;
            }
            // Closing tag: </name>
            if let Some(after) = rest.strip_prefix("</") {
                let end = after.find('>')?;
                let raw_name = after[..end].trim();
                self.pos += 2 + end + 1;
                return Some(XmlEvent::End(local_name(raw_name)));
            }
            // Opening or self-closing tag: <name attr="val" ... />
            let tag_end = find_tag_end(rest)?;
            let inside = &rest[1..tag_end];
            self.pos += tag_end + 1;
            let (inside, empty) = match inside.trim_end().strip_suffix('/') {
                Some(stripped) => (stripped, true),
                None => (inside, false),
            };
            let trimmed = inside.trim_start();
            let name_end = trimmed
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(trimmed.len());
            let name = local_name(&trimmed[..name_end]);
            let attrs = parse_attrs(&trimmed[name_end..]);
            return Some(XmlEvent::Start { name, attrs, empty });
        }
    }
}

pub(crate) fn local_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    }
}

fn find_tag_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut in_quote: Option<u8> = None;
    for (i, &b) in bytes.iter().enumerate().skip(1) {
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            in_quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
    }
    None
}

fn parse_attrs(mut s: &str) -> Vec<(&str, String)> {
    let mut attrs = Vec::new();
    loop {
        s = s.trim_start();
        if s.is_empty() {
            break;
        }
        let Some(eq) = s.find('=') else {
            break;
        };
        let raw_key = s[..eq].trim();
        let after_eq = s[eq + 1..].trim_start();
        let Some(quote) = after_eq.chars().next().filter(|&c| c == '"' || c == '\'') else {
            break;
        };
        let val_start = &after_eq[1..];
        let Some(val_end) = val_start.find(quote) else {
            break;
        };
        let raw_val = &val_start[..val_end];
        attrs.push((local_name(raw_key), unescape_xml(raw_val)));
        s = &val_start[val_end + 1..];
    }
    attrs
}

pub(crate) fn attr<'a>(attrs: &'a [(&str, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.as_str())
}

pub(crate) fn unescape_xml(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let entity = &after[..semi];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
            } else {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}
