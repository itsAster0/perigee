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
}

fn measure(content: &TextContent, width: TextWidth) -> TextMetrics {
    let (style, key) = (&content.style, &content.key);
    let scale = key.density.get() * key.font_scale.get();
    let role_size = match style.role {
        TextRole::Body => 16.0,
        TextRole::Title => 22.0,
        TextRole::Label => 14.0,
    };
    let size = style.size.map_or(role_size, |size| size.get());
    let mut largest = size;
    let mut chars = Vec::new();
    for span in &content.spans {
        let size = span.size.map_or(size, |size| size.get());
        largest = largest.max(size);
        let advance = (size * scale / 2.0).round() as i32 + key.font_rev as i32;
        let space = |char: char| char == ' ';
        chars.extend((span.text.chars()).map(|char| Char {
            advance,
            space: space(char),
        }));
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
        line_ends.push(end as u32);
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
