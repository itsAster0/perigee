use std::sync::{Mutex, PoisonError};

use perigee_types::schema::TextRole;
use perigee_types::text::{
    MeasureError, TextContent, TextMetrics, TextPort, TextRequest, TextWidth,
};

type Answer = Box<dyn Fn(&TextRequest, TextMetrics) -> Result<TextMetrics, MeasureError> + Send>;

/// Every character is half as wide as its size, and a line is 1.25 times as high. Lines break at
/// spaces, or inside a word that doesn't fit. Each font revision adds a pixel to every character.
#[derive(Default)]
pub struct FakeMeasurer {
    seen: Mutex<Vec<TextRequest>>,
    answer: Mutex<Option<Answer>>,
}

impl FakeMeasurer {
    /// Changes or refuses the usual answer from now on.
    pub fn answer_with(
        &self,
        answer: impl Fn(&TextRequest, TextMetrics) -> Result<TextMetrics, MeasureError> + Send + 'static,
    ) {
        *self.answer.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(answer));
    }

    pub fn answer_normally(&self) {
        *self.answer.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The requests since the last call, in order.
    pub fn take(&self) -> Vec<TextRequest> {
        std::mem::take(&mut *self.seen.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl TextPort for FakeMeasurer {
    fn measure(&self, request: &TextRequest) -> Result<TextMetrics, MeasureError> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.push(request.clone());
        drop(seen);
        let usual = measure(&request.content, request.width);
        match &*self.answer.lock().unwrap_or_else(PoisonError::into_inner) {
            Some(answer) => answer(request, usual),
            None => Ok(usual),
        }
    }
}

struct Char {
    advance: i32,
    space: bool,
    utf16_end: u32,
}

fn measure(content: &TextContent, width: TextWidth) -> TextMetrics {
    let (style, key) = (&content.style, &content.key);
    let scale = key.density.get() * key.font_scale.get();
    let role_size = match style.role {
        TextRole::Body => 16.0,
        TextRole::Title => 22.0,
        TextRole::Label => 14.0,
        TextRole::Display => 36.0,
        TextRole::Headline => 24.0,
    };
    let size = style.size.map_or(role_size, |size| size.get());
    let mut largest = size;
    let mut utf16 = 0_u32;
    let mut chars = Vec::new();
    for span in &content.spans {
        let size = span.size.map_or(size, |size| size.get());
        largest = largest.max(size);
        let advance = (size * scale / 2.0).round() as i32 + key.font_rev as i32;
        for ch in span.text.chars() {
            utf16 = utf16.saturating_add(ch.len_utf16() as u32);
            chars.push(Char {
                advance,
                space: ch == ' ',
                utf16_end: utf16,
            });
        }
    }
    let limit = match width {
        TextWidth::Definite(width) => width,
        TextWidth::MinContent => 0,
        TextWidth::MaxContent => i32::MAX,
    };
    let (mut line_ends, mut widest) = (Vec::new(), 0);
    let mut start = 0;
    while start < chars.len() {
        let (mut end, mut used, mut fit) = (start, 0, None);
        while let Some(char) = chars.get(end) {
            // A space at the end of a line takes no room.
            if char.space {
                fit = Some((end + 1, used));
            } else if used + char.advance > limit
                && (fit.is_some() || (end > start && width != TextWidth::MinContent))
            {
                break;
            }
            used += char.advance;
            end += 1;
        }
        let (end, used) = if end == chars.len() {
            let trailing = chars.last().is_some_and(|char| char.space);
            fit.filter(|_| trailing).unwrap_or((end, used))
        } else {
            fit.unwrap_or((end, used))
        };
        widest = widest.max(used);
        line_ends.push(chars[end - 1].utf16_end);
        start = end;
    }
    if line_ends.is_empty() {
        line_ends.push(0);
    }
    let kept = content.max_lines.map_or(usize::MAX, |lines| lines as usize);
    let overflow = line_ends.len() > kept;
    line_ends.truncate(kept);
    let height = (largest * scale * 1.25).round() as i32;
    TextMetrics {
        w_px: widest,
        h_px: height * line_ends.len() as i32,
        baselines: (0..line_ends.len())
            .map(|line| (line as i32 * height) as f32 + height as f32 * 0.75)
            .collect(),
        lines: line_ends.len() as u32,
        line_ends,
        overflow,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use perigee_types::text::{Finite, MetricSpan, MetricsKey, TextDirection, TextStyle};

    use super::*;

    fn request(text: &str, width: TextWidth) -> TextRequest {
        TextRequest {
            content: Arc::new(TextContent {
                spans: vec![MetricSpan {
                    text: text.to_owned(),
                    size: None,
                    weight: None,
                    italic: false,
                }],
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
                    generation: 0,
                    locale: "en".to_owned(),
                    rtl: false,
                    selection: 0,
                }),
            }),
            width,
        }
    }

    #[test]
    fn line_ends_count_utf16_code_units() {
        let measurer = FakeMeasurer::default();

        // BMP multi-byte UTF-8 (Telugu): 5 scalars = 5 UTF-16 code units (15 UTF-8 bytes).
        let telugu = "వార్త";
        let m = measurer
            .measure(&request(telugu, TextWidth::MaxContent))
            .expect("ok");
        assert_eq!(m.line_ends, [telugu.encode_utf16().count() as u32]);
        assert_eq!(m.line_ends, [5]);

        // Astral emoji (surrogate pairs): each emoji is 2 UTF-16 code units.
        let emoji = "a 👋 b";
        let m = measurer
            .measure(&request(emoji, TextWidth::MaxContent))
            .expect("ok");
        assert_eq!(m.line_ends, [emoji.encode_utf16().count() as u32]);
        assert_eq!(m.line_ends, [6]);

        // Wrapped line with surrogate pairs: "a👋 " (4 UTF-16 units) then "bc🎉" (4 UTF-16 units).
        // Body size 16 -> advance 8 px per char; width 24 fits 3 chars ("a👋 ") on line 1.
        let wrapped = "a👋 bc🎉";
        let m = measurer
            .measure(&request(wrapped, TextWidth::Definite(24)))
            .expect("ok");
        assert_eq!(m.line_ends, [4, wrapped.encode_utf16().count() as u32]);
        assert_eq!(m.line_ends, [4, 8]);
    }
}
