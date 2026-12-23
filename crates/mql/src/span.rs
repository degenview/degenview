//! Source files, byte spans and line/column lookup.
//!
//! Spans point into the original source text (never into preprocessed or pasted buffers), so a
//! diagnostic from a macro expansion or included file still shows the original line.

/// An index into a [`SourceMap`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct FileId(pub u32);

impl FileId {
    pub const ROOT: FileId = FileId(0);
}

/// A half-open byte range in one source file.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Span {
    pub file: FileId,
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub const fn new(file: FileId, start: u32, end: u32) -> Self {
        Self { file, start, end }
    }

    /// A zero-width span at `offset`.
    pub const fn point(file: FileId, offset: u32) -> Self {
        Self {
            file,
            start: offset,
            end: offset,
        }
    }

    pub const fn dummy() -> Self {
        Self {
            file: FileId::ROOT,
            start: 0,
            end: 0,
        }
    }

    /// The smallest span covering both. Two spans from different files (should not happen for an
    /// expression) keep `self`.
    pub fn merge(self, other: Span) -> Span {
        if self.file != other.file {
            return self;
        }
        Self {
            file: self.file,
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    pub const fn is_empty(self) -> bool {
        self.start >= self.end
    }
}

impl Default for Span {
    fn default() -> Self {
        Self::dummy()
    }
}

/// One source file with its line starts precomputed.
#[derive(Clone, Debug)]
pub struct SourceFile {
    name: String,
    text: String,
    line_starts: Vec<u32>,
}

impl SourceFile {
    fn new(name: String, text: String) -> Self {
        let mut line_starts = vec![0u32];
        for (index, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                let next = u32::try_from(index + 1).unwrap_or(u32::MAX);
                line_starts.push(next);
            }
        }
        Self {
            name,
            text,
            line_starts,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// 1-based line and 1-based character column for a byte offset.
    pub fn line_col(&self, offset: u32) -> (u32, u32) {
        let offset = offset.min(u32::try_from(self.text.len()).unwrap_or(u32::MAX));
        let line_index = match self.line_starts.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        };
        let line_start = self.line_starts.get(line_index).copied().unwrap_or(0) as usize;
        let start = line_start.min(self.text.len());
        let end = (offset as usize).min(self.text.len());
        let column =
            if start <= end && self.text.is_char_boundary(start) && self.text.is_char_boundary(end)
            {
                self.text.get(start..end).map_or(1, |slice| {
                    u32::try_from(slice.chars().count()).unwrap_or(u32::MAX) + 1
                })
            } else {
                1
            };
        (u32::try_from(line_index + 1).unwrap_or(u32::MAX), column)
    }

    /// The text of the line containing `offset`, without its trailing newline.
    pub fn line_text(&self, offset: u32) -> &str {
        let offset = offset.min(u32::try_from(self.text.len()).unwrap_or(u32::MAX));
        let line_index = match self.line_starts.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        };
        let start = self.line_starts.get(line_index).copied().unwrap_or(0) as usize;
        let end = self
            .line_starts
            .get(line_index + 1)
            .copied()
            .map_or(self.text.len(), |next| next as usize)
            .min(self.text.len());
        if start > self.text.len()
            || end < start
            || !self.text.is_char_boundary(start)
            || !self.text.is_char_boundary(end)
        {
            return "";
        }
        let line = self.text.get(start..end).unwrap_or("");
        line.trim_end_matches(['\n', '\r'])
    }
}

/// All files read for one parse, in the order they were added.
#[derive(Clone, Debug, Default)]
pub struct SourceMap {
    files: Vec<SourceFile>,
}

impl SourceMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, name: impl Into<String>, text: impl Into<String>) -> FileId {
        let id = FileId(u32::try_from(self.files.len()).unwrap_or(u32::MAX));
        self.files.push(SourceFile::new(name.into(), text.into()));
        id
    }

    pub fn file(&self, id: FileId) -> Option<&SourceFile> {
        self.files.get(id.0 as usize)
    }

    pub fn name(&self, id: FileId) -> &str {
        self.file(id).map_or("", SourceFile::name)
    }

    pub fn text(&self, id: FileId) -> &str {
        self.file(id).map_or("", SourceFile::text)
    }

    pub fn line_col(&self, span: Span) -> Option<(u32, u32)> {
        self.file(span.file).map(|file| file.line_col(span.start))
    }

    pub fn line_text(&self, span: Span) -> Option<&str> {
        self.file(span.file).map(|file| file.line_text(span.start))
    }

    /// The original source text covered by `span`, if the span is valid UTF-8 boundaries.
    pub fn slice(&self, span: Span) -> &str {
        let Some(file) = self.file(span.file) else {
            return "";
        };
        let start = span.start as usize;
        let end = span.end as usize;
        if start > end
            || end > file.text.len()
            || !file.text.is_char_boundary(start)
            || !file.text.is_char_boundary(end)
        {
            return "";
        }
        file.text.get(start..end).unwrap_or("")
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}
