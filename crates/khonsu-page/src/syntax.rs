//! JSON with positions: the text of a `.page` file as a tree that knows the
//! line, column and bytes every value came from, so a mistake is reported
//! where it was written. `serde_json` reads JSON but says nothing of where.
//!
//! Strict JSON, no comments or trailing commas: what any tool writes, this
//! reads. A key given twice is a mistake here, not a silent last-one-wins.

/// Containers inside containers: far past any page, and short of the stack.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct At {
    pub line: usize,
    /// 1-based, in characters: columns count what a reader counts.
    pub col: usize,
    /// Byte offsets, half-open.
    pub span: (usize, usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub value: Value,
    pub at: At,
    /// The line it ends on: with `at.line`, a block's extent.
    pub end_line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    List(Vec<Node>),
    Object(Vec<Member>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub key: String,
    /// Where the key is, quotes included.
    pub at: At,
    pub value: Node,
}

/// The first thing that is not JSON: there is no tree to go on with past it.
#[derive(Debug, Clone, PartialEq)]
pub struct SyntaxError {
    pub at: At,
    pub message: String,
}

pub fn parse(source: &str) -> Result<Node, SyntaxError> {
    let mut parser = Parser { source, pos: 0, line: 1, line_start: 0 };
    parser.skip_space();
    if parser.peek().is_none() {
        return Err(parser.error("The file is empty; a page is a JSON object with format, version and root"));
    }
    let node = parser.value(0)?;
    parser.skip_space();
    if parser.peek().is_some() {
        return Err(parser.error("Nothing may follow the page's closing brace"));
    }
    Ok(node)
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    line: usize,
    line_start: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        if c == '\n' {
            self.line += 1;
            self.line_start = self.pos;
        }
        Some(c)
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.bump();
        }
    }

    /// Here, one character wide.
    fn here(&self) -> At {
        let width = self.peek().map_or(0, char::len_utf8);
        At { line: self.line, col: self.source[self.line_start..self.pos].chars().count() + 1, span: (self.pos, self.pos + width) }
    }

    fn error(&self, message: impl Into<String>) -> SyntaxError {
        SyntaxError { at: self.here(), message: message.into() }
    }

    fn since(&self, start: At) -> At {
        At { span: (start.span.0, self.pos), ..start }
    }

    fn value(&mut self, depth: usize) -> Result<Node, SyntaxError> {
        if depth > MAX_DEPTH {
            return Err(self.error(format!("Nested deeper than {MAX_DEPTH} levels")));
        }
        let start = self.here();
        let value = match self.peek() {
            None => return Err(self.error("The file ends where a value was expected")),
            Some('{') => Value::Object(self.members(depth)?),
            Some('[') => Value::List(self.items(depth)?),
            Some('"') => Value::Str(self.string()?),
            Some(c) if c == '-' || c.is_ascii_digit() => self.number()?,
            Some(c) if c.is_ascii_alphabetic() => self.word()?,
            Some('/' | '#') => return Err(self.error("JSON has no comments; say it in \"about\"")),
            Some(c) => return Err(self.error(format!("Expected a value, found {c:?}"))),
        };
        Ok(Node { value, at: self.since(start), end_line: self.line })
    }

    /// After an item: whether another follows, else the closing `close` is taken.
    fn more(&mut self, close: char, opened: At) -> Result<bool, SyntaxError> {
        self.skip_space();
        match self.peek() {
            Some(',') => {
                let comma = self.here();
                self.bump();
                self.skip_space();
                if self.peek() == Some(close) {
                    return Err(SyntaxError { at: comma, message: format!("A comma before {close:?}: JSON allows none after the last item") });
                }
                Ok(true)
            }
            Some(c) if c == close => {
                self.bump();
                Ok(false)
            }
            Some(_) => Err(self.error(format!("Expected ',' or {close:?}"))),
            None => Err(SyntaxError { at: opened, message: format!("This is never closed: the file ends before its {close:?}") }),
        }
    }

    fn items(&mut self, depth: usize) -> Result<Vec<Node>, SyntaxError> {
        let opened = self.here();
        self.bump();
        self.skip_space();
        let mut items = Vec::new();
        if self.peek() == Some(']') {
            self.bump();
            return Ok(items);
        }
        loop {
            items.push(self.value(depth + 1)?);
            if !self.more(']', opened)? {
                return Ok(items);
            }
        }
    }

    fn members(&mut self, depth: usize) -> Result<Vec<Member>, SyntaxError> {
        let opened = self.here();
        self.bump();
        self.skip_space();
        let mut members: Vec<Member> = Vec::new();
        if self.peek() == Some('}') {
            self.bump();
            return Ok(members);
        }
        loop {
            if self.peek() != Some('"') {
                return Err(self.error("Expected a key in double quotes"));
            }
            let start = self.here();
            let key = self.string()?;
            let at = self.since(start);
            if members.iter().any(|m| m.key == key) {
                return Err(SyntaxError { at, message: format!("{key:?} is given twice") });
            }
            self.skip_space();
            if self.peek() != Some(':') {
                return Err(self.error(format!("Expected ':' after {key:?}")));
            }
            self.bump();
            self.skip_space();
            let value = self.value(depth + 1)?;
            members.push(Member { key, at, value });
            if !self.more('}', opened)? {
                return Ok(members);
            }
        }
    }

    fn string(&mut self) -> Result<String, SyntaxError> {
        let opened = self.here();
        self.bump();
        let mut out = String::new();
        loop {
            match self.peek() {
                None => return Err(SyntaxError { at: opened, message: "A string is never closed".into() }),
                Some('"') => {
                    self.bump();
                    return Ok(out);
                }
                Some('\\') => {
                    let start = self.pos;
                    let at = self.here();
                    self.bump();
                    match self.bump() {
                        Some('u') => {
                            for _ in 0..4 {
                                self.bump();
                            }
                            // A character past U+FFFF is two of them.
                            if self.source[self.pos..].starts_with("\\u") && self.source.get(start + 2..start + 4).is_some_and(|h| matches!(h.to_ascii_lowercase().as_str(), "d8" | "d9" | "da" | "db")) {
                                for _ in 0..6 {
                                    self.bump();
                                }
                            }
                        }
                        Some(_) => {}
                        None => return Err(SyntaxError { at: opened, message: "A string is never closed".into() }),
                    }
                    let escape = &self.source[start..self.pos];
                    match serde_json::from_str::<String>(&format!("\"{escape}\"")) {
                        Ok(text) => out.push_str(&text),
                        Err(_) => return Err(SyntaxError { at, message: format!("{escape} is not an escape JSON has; a backslash is written \\\\") }),
                    }
                }
                Some(c) if (c as u32) < 0x20 => {
                    return Err(self.error("A string holds no line break or tab as such: write \\n, or give a list of lines"));
                }
                Some(c) => {
                    out.push(c);
                    self.bump();
                }
            }
        }
    }

    fn number(&mut self) -> Result<Value, SyntaxError> {
        let start = self.here();
        while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || matches!(c, '-' | '+' | '.')) {
            self.bump();
        }
        let text = &self.source[start.span.0..self.pos];
        match serde_json::from_str::<serde_json::Number>(text).ok().and_then(|n| n.as_f64()) {
            Some(number) => Ok(Value::Number(number)),
            None => Err(SyntaxError { at: self.since(start), message: format!("{text} is not a number") }),
        }
    }

    fn word(&mut self) -> Result<Value, SyntaxError> {
        let start = self.here();
        while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
            self.bump();
        }
        match &self.source[start.span.0..self.pos] {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            "null" => Ok(Value::Null),
            word => Err(SyntaxError { at: self.since(start), message: format!("{word} is not a value; text goes in double quotes") }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(source: &str) -> (usize, usize, String) {
        let e = parse(source).unwrap_err();
        (e.at.line, e.at.col, e.message)
    }

    /// Without its positions, as `serde_json` has it.
    fn plain(node: &Node) -> serde_json::Value {
        match &node.value {
            Value::Null => serde_json::Value::Null,
            Value::Bool(b) => (*b).into(),
            Value::Number(n) => (*n).into(),
            Value::Str(s) => s.clone().into(),
            Value::List(items) => items.iter().map(plain).collect(),
            Value::Object(members) => serde_json::Value::Object(members.iter().map(|m| (m.key.clone(), plain(&m.value))).collect()),
        }
    }

    #[test]
    fn it_reads_what_serde_json_reads() {
        let source = r#" {"a": [1.0, -2.5e3, true, false, null, []], "\u00e9\n\"": "x\\y \ud83d\ude00 中", "o": {"k": {}}} "#;
        assert_eq!(plain(&parse(source).unwrap()), serde_json::from_str::<serde_json::Value>(source).unwrap());
    }

    #[test]
    fn everything_knows_where_it_was_written() {
        let node = parse("{\n  \"中\": 1, \"b\": [\n  2]\n}").unwrap();
        let Value::Object(members) = &node.value else { panic!() };
        assert_eq!((node.at.line, node.end_line), (1, 4));
        assert_eq!((members[1].at.line, members[1].at.col), (2, 11), "columns count characters");
        assert_eq!((members[1].value.at.line, members[1].value.end_line), (2, 3));
    }

    #[test]
    fn a_mistake_is_said_where_it_is() {
        assert_eq!(error("{\"a\": 1,}").1, 8);
        assert!(error("{\"a\": 1,}").2.contains("comma"));
        assert_eq!(error("{\n  a: 1}"), (2, 3, "Expected a key in double quotes".into()));
        assert!(error("{\"a\": 1, \"a\": 2}").2.contains("twice"));
        assert!(error("{\"a\": hello}").2.contains("double quotes"));
        assert!(error("{\"a\": 01}").2.contains("not a number"));
        assert!(error("{\"a\": \"x\ny\"}").2.contains("list of lines"));
        assert!(error("{\"a\": \"\\q\"}").2.contains("escape"));
        assert_eq!(error("{\"a\": [1").1, 7, "an unclosed list is pointed at where it opens");
        assert!(error("// hi\n{}").2.contains("no comments"));
        assert!(error("").2.contains("empty"));
        assert!(error("{} {}").2.contains("follow"));
        assert!(error(&"[".repeat(5000)).2.contains("deeper"));
        assert!(parse("\"\\ud83d\"").is_err());
        assert!(parse("\"\\u12").is_err());
    }
}
