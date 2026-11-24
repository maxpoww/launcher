//! A tolerant reader for Valve's text KeyValues format ("VDF"): Steam's
//! `.vdf` and `.acf` files.
//!
//! The format is small: a file is a run of `"key" "value"` pairs and
//! `"key" { … }` blocks. Tokens may be quoted or bare, `//` starts a
//! comment, and inside quotes `\n`, `\t`, `\\` and `\"` are escapes.
//!
//! Steam rewrites these files while it runs, and they are another
//! program's to change, so this reader never refuses a file: it keeps what
//! it could read and says what was wrong with the rest.

/// Blocks nested deeper than this are not read. Steam's own files go about
/// ten deep; the limit only keeps a hostile file from growing a tree so
/// deep that walking it (or dropping it) overflows the stack.
const MAX_DEPTH: usize = 64;

/// What a key holds: a string, or a block of further keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Text(String),
    Block(Block),
}

/// The pairs between two braces (or of the file itself), in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Block {
    entries: Vec<(String, Value)>,
}

impl Block {
    /// The first value under `key`. Case is ignored, as Steam does: the
    /// client itself writes `apps` in one release and `Apps` in another.
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.entries
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    /// The string under `key` (`None` when it is a block, or not there).
    pub(crate) fn text(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::Text(text) => Some(text),
            Value::Block(_) => None,
        }
    }

    /// The string under `key` read as a number.
    pub(crate) fn number<T: std::str::FromStr>(&self, key: &str) -> Option<T> {
        self.text(key)?.trim().parse().ok()
    }

    /// The block under `key` (`None` when it is a string, or not there).
    pub(crate) fn block(&self, key: &str) -> Option<&Block> {
        match self.get(key)? {
            Value::Block(block) => Some(block),
            Value::Text(_) => None,
        }
    }

    /// The block reached by following `keys` down from this one.
    pub(crate) fn path(&self, keys: &[&str]) -> Option<&Block> {
        keys.iter().try_fold(self, |block, key| block.block(key))
    }

    /// Every pair of this block, in file order.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value))
    }
}

/// A file as far as it could be read.
#[derive(Debug)]
pub(crate) struct Parsed {
    /// The file's top level (usually one block: `AppState`, `libraryfolders`…).
    pub(crate) root: Block,
    /// The first thing that was wrong with the file, if anything was.
    pub(crate) problem: Option<&'static str>,
}

enum Token {
    Open,
    Close,
    Text(String),
}

/// Cuts the text into tokens, remembering the first problem it met.
struct Lexer<'a> {
    rest: &'a str,
    problem: Option<&'static str>,
}

impl Lexer<'_> {
    /// Only the first problem is kept: in a damaged file the later ones are
    /// its consequences.
    fn note(&mut self, problem: &'static str) {
        self.problem.get_or_insert(problem);
    }

    fn next(&mut self) -> Option<Token> {
        loop {
            self.skip_blank();
            let first = self.rest.chars().next()?;
            match first {
                '{' | '}' | '"' => self.rest = &self.rest[1..],
                _ => {}
            }
            match first {
                '{' => return Some(Token::Open),
                '}' => return Some(Token::Close),
                '"' => return Some(Token::Text(self.quoted())),
                _ => {
                    let word = self.bare();
                    // `[$WIN32]` after a pair says which platform it is for.
                    // Steam's own files carry none; one that does is read
                    // as if the condition were not there.
                    if !(word.starts_with('[') && word.ends_with(']')) {
                        return Some(Token::Text(word));
                    }
                }
            }
        }
    }

    /// Whitespace and `//` comments mean nothing between tokens.
    fn skip_blank(&mut self) {
        loop {
            self.rest = self.rest.trim_start();
            match self.rest.strip_prefix("//") {
                Some(comment) => {
                    self.rest = comment.split_once('\n').map_or("", |(_, after)| after)
                }
                None => return,
            }
        }
    }

    /// The string up to the closing quote (the opening one is already
    /// taken). A file that ends first gives what there was.
    fn quoted(&mut self) -> String {
        let rest = self.rest;
        let mut out = String::new();
        let mut chars = rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '"' => {
                    self.rest = &rest[at + 1..];
                    return out;
                }
                '\\' => match chars.next() {
                    Some((_, 'n')) => out.push('\n'),
                    Some((_, 't')) => out.push('\t'),
                    Some((_, '\\')) => out.push('\\'),
                    Some((_, '"')) => out.push('"'),
                    // Not one of Valve's escapes: both characters stay, so
                    // a lone backslash in a path survives.
                    Some((_, other)) => out.extend(['\\', other]),
                    None => out.push('\\'),
                },
                _ => out.push(c),
            }
        }
        self.rest = "";
        self.note("the file ends inside a quoted string");
        out
    }

    /// A token without quotes: it runs to the next whitespace, brace or
    /// quote. Called on a character that is none of those, so it always
    /// takes at least one.
    fn bare(&mut self) -> String {
        let rest = self.rest;
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '{' | '}' | '"'))
            .unwrap_or(rest.len());
        self.rest = &rest[end..];
        rest[..end].to_owned()
    }
}

/// Read `text`, keeping whatever could be read.
pub(crate) fn parse(text: &str) -> Parsed {
    let mut lexer = Lexer {
        rest: text,
        problem: None,
    };
    // The blocks being filled, outermost first, each under the key it will
    // be stored by. The first is the file itself and is never closed.
    let mut open: Vec<(String, Block)> = vec![(String::new(), Block::default())];
    let mut key: Option<String> = None;

    while let Some(token) = lexer.next() {
        match token {
            Token::Text(text) => match key.take() {
                None => key = Some(text),
                Some(key) => push(&mut open, key, Value::Text(text)),
            },
            Token::Open => {
                if open.len() > MAX_DEPTH {
                    lexer.note("blocks are nested too deep; the rest was not read");
                    break;
                }
                if key.is_none() {
                    lexer.note("a block has no name");
                }
                // A nameless block is kept under an empty key: nothing
                // looks it up, and the braces after it still pair up.
                open.push((key.take().unwrap_or_default(), Block::default()));
            }
            Token::Close => {
                if key.take().is_some() {
                    lexer.note("a key has no value");
                }
                if open.len() > 1 {
                    close(&mut open);
                } else {
                    lexer.note("a closing brace has no block to close");
                }
            }
        }
    }
    if key.is_some() {
        lexer.note("the file ends after a key, before its value");
    }
    if open.len() > 1 {
        lexer.note("the file ends with a block still open");
    }
    while open.len() > 1 {
        close(&mut open);
    }
    let root = open.pop().map(|(_, block)| block).unwrap_or_default();
    Parsed {
        root,
        problem: lexer.problem,
    }
}

/// Add a pair to the innermost open block.
fn push(open: &mut [(String, Block)], key: String, value: Value) {
    if let Some((_, block)) = open.last_mut() {
        block.entries.push((key, value));
    }
}

/// The innermost open block is complete: it becomes a value of its parent.
fn close(open: &mut Vec<(String, Block)>) {
    if let Some((key, block)) = open.pop() {
        push(open, key, Value::Block(block));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A manifest as Steam writes it: tabs, quoted tokens, nested blocks.
    const MANIFEST: &str = "\"AppState\"\n{\n\t\"appid\"\t\t\"620\"\n\t\"Universe\"\t\t\"1\"\n\t\"name\"\t\t\"Portal 2\"\n\t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Portal 2\"\n\t\"UserConfig\"\n\t{\n\t\t\"language\"\t\t\"english\"\n\t}\n}\n";

    #[test]
    fn reads_a_manifest_and_ignores_the_case_of_keys() {
        let parsed = parse(MANIFEST);
        assert_eq!(parsed.problem, None);
        let state = parsed.root.block("appstate").expect("the AppState block");
        assert_eq!(state.text("NAME"), Some("Portal 2"));
        assert_eq!(state.number::<u32>("appID"), Some(620));
        assert_eq!(state.number::<u64>("stateflags"), Some(4));
        assert_eq!(
            parsed
                .root
                .path(&["AppState", "userconfig"])
                .and_then(|c| c.text("language")),
            Some("english")
        );
        // A string is not a block, a block is not a string, a missing key is neither.
        assert!(state.block("name").is_none());
        assert!(state.text("UserConfig").is_none());
        assert!(state.get("nothing").is_none());
        assert_eq!(state.number::<u32>("name"), None);
    }

    #[test]
    fn reads_bare_tokens_escapes_comments_and_conditionals() {
        let text = "// written by hand\nroot {\n  bare value // trailing words\n  \"path\" \"C:\\\\Games\\\\Steam\"\n  \"say\" \"a \\\"quoted\\\" word\\tand\\na line\"\n  \"odd\" \"keeps \\x as it is\"\n  \"only windows\" \"1\" [$WIN32]\n  \"url\" \"http://example.org/a//b\"\n}";
        let parsed = parse(text);
        assert_eq!(parsed.problem, None);
        let root = parsed.root.block("root").expect("the root block");
        assert_eq!(root.text("bare"), Some("value"));
        assert_eq!(root.text("path"), Some("C:\\Games\\Steam"));
        assert_eq!(root.text("say"), Some("a \"quoted\" word\tand\na line"));
        assert_eq!(root.text("odd"), Some("keeps \\x as it is"));
        assert_eq!(root.text("only windows"), Some("1"));
        // Two slashes inside quotes are part of the string, not a comment.
        assert_eq!(root.text("url"), Some("http://example.org/a//b"));
        assert_eq!(
            root.entries().count(),
            6,
            "the conditional is not a pair of its own"
        );
    }

    #[test]
    fn a_truncated_file_gives_what_was_read_and_says_so() {
        // Cut in the middle of the name, as a file caught half written.
        let cut = MANIFEST.find("tal 2").expect("the name is in the sample");
        let parsed = parse(&MANIFEST[..cut]);
        assert_eq!(parsed.problem, Some("the file ends inside a quoted string"));
        let state = parsed
            .root
            .block("AppState")
            .expect("the block that was open");
        assert_eq!(state.number::<u32>("appid"), Some(620));
        assert_eq!(state.text("name"), Some("Por"));
        assert_eq!(state.text("StateFlags"), None);

        // Cut between a key and its value, inside two open blocks.
        let parsed = parse("\"a\" { \"b\" { \"c\" \"1\" \"d\"");
        assert_eq!(
            parsed.problem,
            Some("the file ends after a key, before its value")
        );
        assert_eq!(
            parsed.root.path(&["a", "b"]).and_then(|b| b.text("c")),
            Some("1")
        );
    }

    #[test]
    fn unbalanced_braces_never_lose_the_pairs_around_them() {
        // One brace too few.
        let parsed = parse("\"a\" { \"b\" { \"c\" \"1\" } \"d\" \"2\"");
        assert_eq!(
            parsed.problem,
            Some("the file ends with a block still open")
        );
        assert_eq!(parsed.root.block("a").and_then(|a| a.text("d")), Some("2"));

        // One brace too many: what follows it is still read.
        let parsed = parse("\"a\" { \"c\" \"1\" } } \"e\" \"3\"");
        assert_eq!(
            parsed.problem,
            Some("a closing brace has no block to close")
        );
        assert_eq!(parsed.root.block("a").and_then(|a| a.text("c")), Some("1"));
        assert_eq!(parsed.root.text("e"), Some("3"));

        // A key left without a value, and a block without a name.
        let parsed = parse("\"a\" { \"lonely\" } { \"x\" \"1\" } \"e\" \"3\"");
        assert_eq!(parsed.problem, Some("a key has no value"));
        assert_eq!(parsed.root.text("e"), Some("3"));
        assert!(parsed
            .root
            .block("a")
            .is_some_and(|a| a.entries().count() == 0));
    }

    #[test]
    fn hostile_input_is_read_without_a_crash() {
        // Deeper than any stack: reading stops at the limit.
        let deep = "\"k\" {".repeat(200_000);
        let parsed = parse(&deep);
        assert_eq!(
            parsed.problem,
            Some("blocks are nested too deep; the rest was not read")
        );
        assert!(parsed.root.block("k").is_some());

        for junk in [
            "",
            "   \n\t",
            "{",
            "}",
            "\"",
            "\\",
            "}}}}{{{{",
            "\"a\"",
            "// only a comment",
            "[$X]",
            "\u{0}\u{1}\u{2}",
            "\"k\" \"v\\",
        ] {
            let _ = parse(junk);
        }
        // Bytes that are not text at all (a binary VDF opened by mistake).
        let binary: Vec<u8> = (0u8..=255).cycle().take(4096).collect();
        let _ = parse(&String::from_utf8_lossy(&binary));
    }
}
