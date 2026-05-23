use super::ExpressionError;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token {
    Ident(String),
    Bareword(String),
    String(String),
    Number(String),
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Tilde,
    TildeStar,
    Regex { pattern: String, case_insensitive: bool },
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    LParen,
    RParen,
    Comma,
    And,
    Or,
    Not,
    In,
    Like,
    Is,
    Null,
    True,
    False,
    Eof,
}

pub(super) struct Lexer<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    line: usize,
}

impl<'a> Lexer<'a> {
    pub(super) fn new(input: &'a str, line: usize) -> Self {
        Self {
            chars: input.chars().peekable(),
            line,
        }
    }

    pub(super) fn run(&mut self) -> Result<Vec<Token>, ExpressionError> {
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            let Some(ch) = self.chars.peek().copied() else {
                out.push(Token::Eof);
                return Ok(out);
            };
            match ch {
                '[' => out.push(self.read_bracketed_ident()?),
                '\'' => out.push(self.read_single_quoted_string()?),
                '"' => out.push(self.read_double_quoted_string()?),
                '(' => {
                    self.chars.next();
                    out.push(Token::LParen);
                }
                ')' => {
                    self.chars.next();
                    out.push(Token::RParen);
                }
                ',' => {
                    self.chars.next();
                    out.push(Token::Comma);
                }
                '=' => {
                    self.chars.next();
                    // mapserver `=~` is an alias for the case-sensitive regex match `~`.
                    if self.chars.peek() == Some(&'~') {
                        self.chars.next();
                        out.push(Token::Tilde);
                    } else {
                        out.push(Token::Eq);
                    }
                }
                '~' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'*') {
                        self.chars.next();
                        out.push(Token::TildeStar);
                    } else {
                        out.push(Token::Tilde);
                    }
                }
                '/' => {
                    // `/` after a regex operator opens a `/pat/[i]` literal;
                    // anywhere else it's the division operator.
                    if matches!(out.last(), Some(Token::Tilde) | Some(Token::TildeStar)) {
                        out.push(self.read_slash_regex()?);
                    } else {
                        self.chars.next();
                        out.push(Token::Slash);
                    }
                }
                '*' => {
                    self.chars.next();
                    out.push(Token::Star);
                }
                '%' => {
                    self.chars.next();
                    out.push(Token::Percent);
                }
                '<' => {
                    self.chars.next();
                    match self.chars.peek() {
                        Some(&'>') => {
                            self.chars.next();
                            out.push(Token::Ne);
                        }
                        Some(&'=') => {
                            self.chars.next();
                            out.push(Token::Le);
                        }
                        _ => out.push(Token::Lt),
                    }
                }
                '>' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'=') {
                        self.chars.next();
                        out.push(Token::Ge);
                    } else {
                        out.push(Token::Gt);
                    }
                }
                '!' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'=') {
                        self.chars.next();
                        out.push(Token::Ne);
                    } else {
                        out.push(Token::Not);
                    }
                }
                '&' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'&') {
                        self.chars.next();
                        out.push(Token::And);
                    } else {
                        return Err(ExpressionError::Unsupported {
                            op: "&".to_string(),
                            line: self.line,
                        });
                    }
                }
                '|' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'|') {
                        self.chars.next();
                        out.push(Token::Or);
                    } else {
                        return Err(ExpressionError::Unsupported {
                            op: "|".to_string(),
                            line: self.line,
                        });
                    }
                }
                '0'..='9' => out.push(self.read_number()),
                '-' | '+' => {
                    // unary slot: previous token is none / opener / operator /
                    // keyword, so fold a following digit into a signed literal
                    // (preserves negative-literal behaviour inside IN-lists and
                    // postfix predicates). otherwise emit a binary +/- token.
                    let prev_allows_unary = matches!(
                        out.last(),
                        None | Some(
                            Token::LParen
                                | Token::Comma
                                | Token::Eq
                                | Token::Ne
                                | Token::Lt
                                | Token::Le
                                | Token::Gt
                                | Token::Ge
                                | Token::Tilde
                                | Token::TildeStar
                                | Token::Plus
                                | Token::Minus
                                | Token::Star
                                | Token::Slash
                                | Token::Percent
                                | Token::And
                                | Token::Or
                                | Token::Not
                                | Token::In
                                | Token::Like
                                | Token::Is
                        )
                    );
                    let next_is_digit = {
                        let mut peek = self.chars.clone();
                        peek.next();
                        peek.peek().is_some_and(|c| c.is_ascii_digit())
                    };
                    if prev_allows_unary && next_is_digit {
                        out.push(self.read_number());
                    } else {
                        let tok = if ch == '+' { Token::Plus } else { Token::Minus };
                        self.chars.next();
                        out.push(tok);
                    }
                }
                _ if ch.is_alphabetic() => out.push(self.read_word()?),
                _ => {
                    return Err(ExpressionError::Unsupported {
                        op: ch.to_string(),
                        line: self.line,
                    });
                }
            }
        }
    }

    fn skip_ws(&mut self) {
        while let Some(&c) = self.chars.peek() {
            if c.is_whitespace() {
                self.chars.next();
            } else {
                break;
            }
        }
    }

    fn read_bracketed_ident(&mut self) -> Result<Token, ExpressionError> {
        self.chars.next(); // '['
        let mut s = String::new();
        loop {
            match self.chars.next() {
                Some(']') => return Ok(Token::Ident(s)),
                Some(c) => s.push(c),
                None => {
                    return Err(ExpressionError::Parse {
                        msg: "unclosed [identifier".to_string(),
                        line: self.line,
                    });
                }
            }
        }
    }

    // mapfile regex literal `/pat/` with optional trailing `i` flag, e.g.
    // `/^foo$/i`. mirrors the CLASSITEM shorthand handled upstream in class.rs
    // but lifted into the general expression lexer so `[a] ~ /pat/` parses.
    fn read_slash_regex(&mut self) -> Result<Token, ExpressionError> {
        self.chars.next(); // opening '/'
        let mut pattern = String::new();
        loop {
            match self.chars.next() {
                Some('/') => {
                    let case_insensitive = if self.chars.peek() == Some(&'i') {
                        self.chars.next();
                        true
                    } else {
                        false
                    };
                    return Ok(Token::Regex {
                        pattern,
                        case_insensitive,
                    });
                }
                Some(c) => pattern.push(c),
                None => {
                    return Err(ExpressionError::Parse {
                        msg: "unclosed /regex/".to_string(),
                        line: self.line,
                    });
                }
            }
        }
    }

    fn read_single_quoted_string(&mut self) -> Result<Token, ExpressionError> {
        self.chars.next(); // '\''
        let mut s = String::new();
        loop {
            match self.chars.next() {
                Some('\'') => return Ok(Token::String(s)),
                Some(c) => s.push(c),
                None => {
                    return Err(ExpressionError::Parse {
                        msg: "unclosed 'string".to_string(),
                        line: self.line,
                    });
                }
            }
        }
    }

    fn read_double_quoted_string(&mut self) -> Result<Token, ExpressionError> {
        self.chars.next(); // '"'
        let mut s = String::new();
        loop {
            match self.chars.next() {
                Some('"') => return Ok(Token::String(s)),
                Some(c) => s.push(c),
                None => {
                    return Err(ExpressionError::Parse {
                        msg: "unclosed \"string".to_string(),
                        line: self.line,
                    });
                }
            }
        }
    }

    fn read_number(&mut self) -> Token {
        // leading sign (only entered from the unary-slot branch); digits;
        // optional '.' fraction; optional 'e/E' exponent with its own signed
        // run. `-`/`+` mid-token are only allowed right after an exponent
        // marker, so that `1-2` lexes as three tokens (number, minus, number).
        let mut s = String::new();
        if let Some(&c) = self.chars.peek()
            && (c == '-' || c == '+')
        {
            s.push(c);
            self.chars.next();
        }
        while let Some(&c) = self.chars.peek() {
            if c.is_ascii_digit() || c == '.' {
                s.push(c);
                self.chars.next();
            } else {
                break;
            }
        }
        if let Some(&c) = self.chars.peek()
            && (c == 'e' || c == 'E')
        {
            s.push(c);
            self.chars.next();
            if let Some(&c) = self.chars.peek()
                && (c == '-' || c == '+')
            {
                s.push(c);
                self.chars.next();
            }
            while let Some(&c) = self.chars.peek() {
                if c.is_ascii_digit() {
                    s.push(c);
                    self.chars.next();
                } else {
                    break;
                }
            }
        }
        Token::Number(s)
    }

    fn read_word(&mut self) -> Result<Token, ExpressionError> {
        let mut s = String::new();
        while let Some(&c) = self.chars.peek() {
            if c.is_alphanumeric() || c == '_' || c == '/' || c == '-' {
                s.push(c);
                self.chars.next();
            } else {
                break;
            }
        }
        let up = s.to_ascii_uppercase();
        let tok = match up.as_str() {
            "AND" => Token::And,
            "OR" => Token::Or,
            "NOT" => Token::Not,
            "IN" => Token::In,
            "LIKE" => Token::Like,
            "IS" => Token::Is,
            "NULL" => Token::Null,
            "TRUE" => Token::True,
            "FALSE" => Token::False,
            // mapserver keyword cmp aliases (case-insensitive)
            "EQ" => Token::Eq,
            "NE" => Token::Ne,
            "LT" => Token::Lt,
            "LE" => Token::Le,
            "GT" => Token::Gt,
            "GE" => Token::Ge,
            // not a keyword — emit a bareword so the parser can route it to
            // function-call handling or surface an Unsupported error.
            _ => Token::Bareword(s),
        };
        Ok(tok)
    }
}
