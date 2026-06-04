use crate::error::{DbError, Result};

/// A single token produced by the SQL tokenizer.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    // ── Original keywords ──
    Select, From, Where, Insert, Into, Values, Update, Set, Delete,
    Create, Table, Primary, Key, Not, Null, And, Or, True, False,

    // ── Phase 1: ORDER BY, LIMIT, OFFSET, DISTINCT ──
    Order, By, Limit, Offset, Asc, Desc, Distinct,

    // ── Phase 2: Aggregates, GROUP BY, HAVING, AS ──
    As, Count, Sum, Avg, Min, Max, Group, Having,

    // ── Phase 3: LIKE, IS, IN, BETWEEN ──
    Like, Is, In, Between,

    // ── Phase 4: DDL extensions ──
    Drop, Alter, Add, Column, Rename, To, If, Exists, Autoincrement,

    // ── Phase 6: Transactions ──
    Begin, Commit, Rollback, Transaction,

    // ── Identifiers & literals ──
    Identifier(String), IntegerLiteral(i64), RealLiteral(f64), StringLiteral(String),

    // ── Punctuation ──
    LeftParen, RightParen, Comma, Semicolon, Asterisk, Dot,

    // ── Operators ──
    Equals, NotEquals, LessThan, GreaterThan, LessEqual, GreaterEqual,

    // ── Special ──
    Percent,   // % (used inside LIKE patterns, but also as a standalone token)
    Underscore, // _ (when standalone)

    Eof,
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Original
            Token::Select => write!(f, "SELECT"), Token::From => write!(f, "FROM"),
            Token::Where => write!(f, "WHERE"), Token::Insert => write!(f, "INSERT"),
            Token::Into => write!(f, "INTO"), Token::Values => write!(f, "VALUES"),
            Token::Update => write!(f, "UPDATE"), Token::Set => write!(f, "SET"),
            Token::Delete => write!(f, "DELETE"), Token::Create => write!(f, "CREATE"),
            Token::Table => write!(f, "TABLE"), Token::Primary => write!(f, "PRIMARY"),
            Token::Key => write!(f, "KEY"), Token::Not => write!(f, "NOT"),
            Token::Null => write!(f, "NULL"), Token::And => write!(f, "AND"),
            Token::Or => write!(f, "OR"), Token::True => write!(f, "TRUE"),
            Token::False => write!(f, "FALSE"),
            // Phase 1
            Token::Order => write!(f, "ORDER"), Token::By => write!(f, "BY"),
            Token::Limit => write!(f, "LIMIT"), Token::Offset => write!(f, "OFFSET"),
            Token::Asc => write!(f, "ASC"), Token::Desc => write!(f, "DESC"),
            Token::Distinct => write!(f, "DISTINCT"),
            // Phase 2
            Token::As => write!(f, "AS"), Token::Count => write!(f, "COUNT"),
            Token::Sum => write!(f, "SUM"), Token::Avg => write!(f, "AVG"),
            Token::Min => write!(f, "MIN"), Token::Max => write!(f, "MAX"),
            Token::Group => write!(f, "GROUP"), Token::Having => write!(f, "HAVING"),
            // Phase 3
            Token::Like => write!(f, "LIKE"), Token::Is => write!(f, "IS"),
            Token::In => write!(f, "IN"), Token::Between => write!(f, "BETWEEN"),
            // Phase 4
            Token::Drop => write!(f, "DROP"), Token::Alter => write!(f, "ALTER"),
            Token::Add => write!(f, "ADD"), Token::Column => write!(f, "COLUMN"),
            Token::Rename => write!(f, "RENAME"), Token::To => write!(f, "TO"),
            Token::If => write!(f, "IF"), Token::Exists => write!(f, "EXISTS"),
            Token::Autoincrement => write!(f, "AUTOINCREMENT"),
            // Phase 6
            Token::Begin => write!(f, "BEGIN"), Token::Commit => write!(f, "COMMIT"),
            Token::Rollback => write!(f, "ROLLBACK"), Token::Transaction => write!(f, "TRANSACTION"),
            // Identifiers & literals
            Token::Identifier(s) => write!(f, "'{s}'"),
            Token::IntegerLiteral(v) => write!(f, "{v}"),
            Token::RealLiteral(v) => write!(f, "{v}"),
            Token::StringLiteral(s) => write!(f, "\"{s}\""),
            // Punctuation
            Token::LeftParen => write!(f, "("), Token::RightParen => write!(f, ")"),
            Token::Comma => write!(f, ","), Token::Semicolon => write!(f, ";"),
            Token::Asterisk => write!(f, "*"), Token::Dot => write!(f, "."),
            // Operators
            Token::Equals => write!(f, "="), Token::NotEquals => write!(f, "!="),
            Token::LessThan => write!(f, "<"), Token::GreaterThan => write!(f, ">"),
            Token::LessEqual => write!(f, "<="), Token::GreaterEqual => write!(f, ">="),
            // Special
            Token::Percent => write!(f, "%"), Token::Underscore => write!(f, "_"),
            Token::Eof => write!(f, "EOF"),
        }
    }
}

/// Breaks a SQL string into a sequence of [`Token`]s.
pub struct Tokenizer<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Tokenizer<'a> {
    pub fn new(input: &'a str) -> Self {
        Self { input: input.as_bytes(), pos: 0 }
    }

    pub fn tokenize(&mut self) -> Result<Vec<Token>> {
        let mut tokens = Vec::new();
        loop {
            let tok = self.next_token()?;
            if tok == Token::Eof { tokens.push(Token::Eof); break; }
            tokens.push(tok);
        }
        Ok(tokens)
    }

    fn peek(&self) -> Option<u8> { self.input.get(self.pos).copied() }
    fn advance(&mut self) -> Option<u8> {
        let ch = self.input.get(self.pos).copied();
        if ch.is_some() { self.pos += 1; }
        ch
    }
    fn skip_whitespace(&mut self) {
        while let Some(ch) = self.peek() {
            if ch.is_ascii_whitespace() { self.advance(); } else { break; }
        }
    }

    fn next_token(&mut self) -> Result<Token> {
        self.skip_whitespace();
        let ch = match self.peek() { None => return Ok(Token::Eof), Some(c) => c };
        match ch {
            b'(' => { self.advance(); Ok(Token::LeftParen) }
            b')' => { self.advance(); Ok(Token::RightParen) }
            b',' => { self.advance(); Ok(Token::Comma) }
            b';' => { self.advance(); Ok(Token::Semicolon) }
            b'*' => { self.advance(); Ok(Token::Asterisk) }
            b'.' => { self.advance(); Ok(Token::Dot) }
            b'%' => { self.advance(); Ok(Token::Percent) }
            b'=' => { self.advance(); Ok(Token::Equals) }
            b'-' => {
                self.advance();
                if self.peek() == Some(b'-') {
                    self.advance();
                    while let Some(next_ch) = self.peek() {
                        self.advance();
                        if next_ch == b'\n' {
                            break;
                        }
                    }
                    self.next_token()
                } else {
                    Err(DbError::Syntax("Unexpected character: '-'".into()))
                }
            }
            b'!' => {
                self.advance();
                if self.peek() == Some(b'=') { self.advance(); Ok(Token::NotEquals) }
                else { Err(DbError::Syntax("Expected '=' after '!'".into())) }
            }
            b'<' => {
                self.advance();
                match self.peek() {
                    Some(b'=') => { self.advance(); Ok(Token::LessEqual) }
                    Some(b'>') => { self.advance(); Ok(Token::NotEquals) }
                    _ => Ok(Token::LessThan),
                }
            }
            b'>' => {
                self.advance();
                if self.peek() == Some(b'=') { self.advance(); Ok(Token::GreaterEqual) }
                else { Ok(Token::GreaterThan) }
            }
            b'\'' => self.read_string(),
            c if c.is_ascii_digit() => self.read_number(),
            c if c.is_ascii_alphabetic() || c == b'_' => self.read_identifier_or_keyword(),
            _ => Err(DbError::Syntax(format!("Unexpected character: '{}'", ch as char))),
        }
    }

    fn read_string(&mut self) -> Result<Token> {
        self.advance(); // opening quote
        let mut s = String::new();
        loop {
            match self.advance() {
                None => return Err(DbError::Syntax("Unterminated string literal".into())),
                Some(b'\'') => {
                    if self.peek() == Some(b'\'') { self.advance(); s.push('\''); }
                    else { break; }
                }
                Some(ch) => s.push(ch as char),
            }
        }
        Ok(Token::StringLiteral(s))
    }

    fn read_number(&mut self) -> Result<Token> {
        let start = self.pos;
        let mut has_dot = false;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_digit() { self.advance(); }
            else if ch == b'.' && !has_dot { has_dot = true; self.advance(); }
            else { break; }
        }
        let text = std::str::from_utf8(&self.input[start..self.pos]).unwrap();
        if has_dot {
            let val: f64 = text.parse().map_err(|_| DbError::Syntax(format!("Invalid real: '{text}'")))?;
            Ok(Token::RealLiteral(val))
        } else {
            let val: i64 = text.parse().map_err(|_| DbError::Syntax(format!("Invalid integer: '{text}'")))?;
            Ok(Token::IntegerLiteral(val))
        }
    }

    fn read_identifier_or_keyword(&mut self) -> Result<Token> {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if ch.is_ascii_alphanumeric() || ch == b'_' { self.advance(); } else { break; }
        }
        let word = std::str::from_utf8(&self.input[start..self.pos]).unwrap();
        let token = match word.to_uppercase().as_str() {
            // Original
            "SELECT" => Token::Select, "FROM" => Token::From, "WHERE" => Token::Where,
            "INSERT" => Token::Insert, "INTO" => Token::Into, "VALUES" => Token::Values,
            "UPDATE" => Token::Update, "SET" => Token::Set, "DELETE" => Token::Delete,
            "CREATE" => Token::Create, "TABLE" => Token::Table, "PRIMARY" => Token::Primary,
            "KEY" => Token::Key, "NOT" => Token::Not, "NULL" => Token::Null,
            "AND" => Token::And, "OR" => Token::Or, "TRUE" => Token::True,
            "FALSE" => Token::False,
            // Phase 1
            "ORDER" => Token::Order, "BY" => Token::By, "LIMIT" => Token::Limit,
            "OFFSET" => Token::Offset, "ASC" => Token::Asc, "DESC" => Token::Desc,
            "DISTINCT" => Token::Distinct,
            // Phase 2
            "AS" => Token::As, "COUNT" => Token::Count, "SUM" => Token::Sum,
            "AVG" => Token::Avg, "MIN" => Token::Min, "MAX" => Token::Max,
            "GROUP" => Token::Group, "HAVING" => Token::Having,
            // Phase 3
            "LIKE" => Token::Like, "IS" => Token::Is, "IN" => Token::In,
            "BETWEEN" => Token::Between,
            // Phase 4
            "DROP" => Token::Drop, "ALTER" => Token::Alter, "ADD" => Token::Add,
            "COLUMN" => Token::Column, "RENAME" => Token::Rename, "TO" => Token::To,
            "IF" => Token::If, "EXISTS" => Token::Exists,
            "AUTOINCREMENT" => Token::Autoincrement,
            // Phase 6
            "BEGIN" => Token::Begin, "COMMIT" => Token::Commit,
            "ROLLBACK" => Token::Rollback, "TRANSACTION" => Token::Transaction,
            _ => Token::Identifier(word.to_string()),
        };
        Ok(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tokenize(input: &str) -> Vec<Token> { Tokenizer::new(input).tokenize().unwrap() }

    #[test]
    fn simple_select() {
        let tokens = tokenize("SELECT * FROM users;");
        assert_eq!(tokens, vec![Token::Select, Token::Asterisk, Token::From,
            Token::Identifier("users".into()), Token::Semicolon, Token::Eof]);
    }
    #[test]
    fn order_by_limit() {
        let tokens = tokenize("ORDER BY name DESC LIMIT 10 OFFSET 5");
        assert!(tokens.contains(&Token::Order));
        assert!(tokens.contains(&Token::By));
        assert!(tokens.contains(&Token::Desc));
        assert!(tokens.contains(&Token::Limit));
        assert!(tokens.contains(&Token::Offset));
    }
    #[test]
    fn aggregates() {
        let tokens = tokenize("SELECT COUNT(*) AS total FROM t GROUP BY x HAVING COUNT(*) > 1");
        assert!(tokens.contains(&Token::Count));
        assert!(tokens.contains(&Token::As));
        assert!(tokens.contains(&Token::Group));
        assert!(tokens.contains(&Token::Having));
    }
    #[test]
    fn like_is_in_between() {
        let tokens = tokenize("WHERE name LIKE '%test%' AND age BETWEEN 18 AND 65 AND id IN (1,2) AND email IS NOT NULL");
        assert!(tokens.contains(&Token::Like));
        assert!(tokens.contains(&Token::Between));
        assert!(tokens.contains(&Token::In));
        assert!(tokens.contains(&Token::Is));
    }
    #[test]
    fn ddl_keywords() {
        let tokens = tokenize("DROP TABLE IF EXISTS t; ALTER TABLE t ADD COLUMN x INTEGER;");
        assert!(tokens.contains(&Token::Drop));
        assert!(tokens.contains(&Token::If));
        assert!(tokens.contains(&Token::Exists));
        assert!(tokens.contains(&Token::Alter));
        assert!(tokens.contains(&Token::Add));
        assert!(tokens.contains(&Token::Column));
    }
    #[test]
    fn transaction_keywords() {
        let tokens = tokenize("BEGIN TRANSACTION; COMMIT; ROLLBACK;");
        assert!(tokens.contains(&Token::Begin));
        assert!(tokens.contains(&Token::Transaction));
        assert!(tokens.contains(&Token::Commit));
        assert!(tokens.contains(&Token::Rollback));
    }
    #[test]
    fn escaped_string() {
        let tokens = tokenize("'it''s'");
        assert_eq!(tokens, vec![Token::StringLiteral("it's".into()), Token::Eof]);
    }
}
