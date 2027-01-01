//! Whether a place in Dart text lies in a comment, as the text scans judge it.
use std::cell::OnceCell;

/// Where `/*` and `*/` start in one source. They are found on the first question, once, so that
/// each match asks the nearest ones before it instead of searching the text back to its start.
pub(crate) struct CommentMarks<'source> {
    source: &'source str,
    marks: OnceCell<(Vec<usize>, Vec<usize>)>,
}

impl<'source> CommentMarks<'source> {
    pub(crate) fn new(source: &'source str) -> Self {
        Self {
            source,
            marks: OnceCell::new(),
        }
    }

    /// Whether the text before `index` leaves it in a line comment or an open block comment: a
    /// `//` earlier on its line, or a last `/*` before it that no later `*/` closes.
    pub(crate) fn covers(&self, index: usize) -> bool {
        let source = self.source;
        let line_start = source[..index]
            .rfind('\n')
            .map_or(0, |position| position + 1);
        if source[line_start..index].contains("//") {
            return true;
        }
        let (opens, closes) = self.marks.get_or_init(|| {
            // Neither mark can overlap itself, so the matches from the front are all of them.
            let starts = |mark: &str| source.match_indices(mark).map(|(at, _)| at).collect();
            (starts("/*"), starts("*/"))
        });
        // The last mark that ends at or before `index`, as `source[..index].rfind(mark)` finds it.
        let last = |starts: &[usize]| {
            let before = starts.partition_point(|start| start + 2 <= index);
            before.checked_sub(1).map(|at| starts[at])
        };
        let last_block_open = last(opens);
        let last_block_close = last(closes);
        last_block_open.is_some_and(|open| last_block_close.is_none_or(|close| open > close))
    }
}

#[cfg(test)]
mod tests {
    use super::CommentMarks;

    /// The search back from each place, as every scan did it before.
    fn searched_back(source: &str, index: usize) -> bool {
        let line_start = source[..index]
            .rfind('\n')
            .map_or(0, |position| position + 1);
        if source[line_start..index].contains("//") {
            return true;
        }
        let last_block_open = source[..index].rfind("/*");
        let last_block_close = source[..index].rfind("*/");
        last_block_open.is_some_and(|open| last_block_close.is_none_or(|close| open > close))
    }

    #[test]
    fn each_place_is_judged_as_the_search_back_judged_it() {
        let sources = [
            "",
            "a = 'x';",
            "/* open 'x'",
            "/* closed */ 'x'",
            "/*/ 'x' */ 'y'",
            "*/* 'x' */*/ 'y' /*/",
            "// line 'x'\n'y' /* 'z'\n*/ 'w'",
            "/**/'a'/*'b'*//*/'c'*/",
            "é /* ü 'x' */ 'ß' // 'y'\n'z'",
        ];
        for source in sources {
            let marks = CommentMarks::new(source);
            for index in (0..=source.len()).filter(|index| source.is_char_boundary(*index)) {
                assert_eq!(
                    marks.covers(index),
                    searched_back(source, index),
                    "{source:?} at {index}"
                );
            }
        }
    }
}
