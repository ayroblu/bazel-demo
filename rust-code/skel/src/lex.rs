#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub file: usize,
    pub lo: usize,
    pub hi: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Lower(String),
    Upper(String),
    Int(i64),
    Dur(String),
    Str(String),
    Sym(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    pub line: usize,
}

pub type Error = (Span, String);

pub fn lex(src: &str, file: usize) -> Result<Vec<Token>, Error> {
    let bytes = src.as_bytes();
    let span = |lo, hi| Span { file, lo, hi };
    let mut tokens = Vec::new();
    let mut pos = 0;
    let mut line = 1;
    while pos < bytes.len() {
        let c = bytes[pos];
        if c == b'\n' {
            line += 1;
            pos += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        if bytes[pos..].starts_with(b"//") {
            while pos < bytes.len() && bytes[pos] != b'\n' {
                pos += 1;
            }
            continue;
        }
        let lo = pos;
        let start_line = line;
        let tok = if c.is_ascii_alphabetic() || c == b'_' {
            pos = word_end(bytes, pos);
            word(&src[lo..pos])
        } else if c.is_ascii_digit() {
            pos = word_end(bytes, pos);
            number(&src[lo..pos])
                .ok_or_else(|| (span(lo, pos), format!("invalid number {}", &src[lo..pos])))?
        } else if c == b'"' {
            let (text, len) = string(&src[pos..])
                .ok_or_else(|| (span(lo, lo + 1), "unterminated string".to_string()))?;
            line += src[pos..pos + len].matches('\n').count();
            pos += len;
            Tok::Str(text)
        } else {
            let sym = SYMBOLS
                .iter()
                .find(|sym| bytes[pos..].starts_with(sym.as_bytes()))
                .ok_or_else(|| (span(lo, lo + 1), "unexpected character".to_string()))?;
            pos += sym.len();
            Tok::Sym(sym)
        };
        tokens.push(Token {
            tok,
            span: span(lo, pos),
            line: start_line,
        });
    }
    tokens.push(Token {
        tok: Tok::Eof,
        span: span(pos, pos),
        line,
    });
    Ok(tokens)
}

pub fn line_col(src: &str, offset: usize) -> (usize, usize) {
    let before = &src[..offset.min(src.len())];
    let line = before.matches('\n').count() + 1;
    let col = before
        .rfind('\n')
        .map_or(before.len(), |nl| before.len() - nl - 1)
        + 1;
    (line, col)
}

pub const KEYWORDS: [&str; 35] = [
    "import",
    "client",
    "service",
    "type",
    "error",
    "actor",
    "store",
    "const",
    "fn",
    "entry",
    "mut",
    "where",
    "in",
    "let",
    "else",
    "if",
    "match",
    "for",
    "atomic",
    "return",
    "fail",
    "note",
    "catch",
    "transitions",
    "true",
    "false",
    "per",
    "var",
    "saved",
    "spawn",
    "every",
    "loop",
    "wait",
    "guard",
    "open",
];

const SYMBOLS: [&str; 27] = [
    "->", "=>", "==", "!=", "<=", ">=", "&&", "||", "{", "}", "(", ")", "[", "]", ",", ":", ".",
    "=", "<", ">", "+", "-", "!", "|", "?", "@", ";",
];

const UNITS: [&str; 5] = ["ms", "s", "m", "h", "d"];

fn word_end(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_') {
        pos += 1;
    }
    pos
}

fn word(text: &str) -> Tok {
    if text == "_" {
        return Tok::Sym("_");
    }
    if let Some(keyword) = KEYWORDS.iter().find(|keyword| **keyword == text) {
        return Tok::Sym(keyword);
    }
    if text.starts_with(|c: char| c.is_ascii_uppercase()) {
        Tok::Upper(text.to_string())
    } else {
        Tok::Lower(text.to_string())
    }
}

fn number(text: &str) -> Option<Tok> {
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = &text[digits.len()..];
    if unit.is_empty() {
        return digits.replace('_', "").parse().ok().map(Tok::Int);
    }
    UNITS.contains(&unit).then(|| Tok::Dur(text.to_string()))
}

fn string(rest: &str) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut chars = rest.char_indices().skip(1);
    while let Some((offset, c)) = chars.next() {
        match c {
            '"' => return Some((text, offset + 1)),
            '\\' => text.push(chars.next()?.1),
            _ => text.push(c),
        }
    }
    None
}
