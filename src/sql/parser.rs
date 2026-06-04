use crate::error::{DbError, Result};
use crate::sql::ast::*;
use crate::sql::tokenizer::Token;
use crate::types::DataType;

/// Recursive‐descent SQL parser.
pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Self { tokens, pos: 0 }
    }

    /// Parse a single SQL statement.
    pub fn parse(&mut self) -> Result<Statement> {
        let stmt = match self.peek() {
            Token::Select => self.parse_select(),
            Token::Insert => self.parse_insert(),
            Token::Create => self.parse_create_table(),
            Token::Update => self.parse_update(),
            Token::Delete => self.parse_delete(),
            Token::Drop => self.parse_drop_table(),
            Token::Alter => self.parse_alter_table(),
            Token::Begin => self.parse_begin(),
            Token::Commit => { self.advance(); Ok(Statement::Commit) }
            Token::Rollback => { self.advance(); Ok(Statement::Rollback) }
            tok => Err(DbError::Parse(format!("Unexpected token: {tok}"))),
        }?;
        // consume optional trailing semicolon
        if self.peek() == &Token::Semicolon { self.advance(); }
        Ok(stmt)
    }

    // -- helpers ------------------------------------------------------------

    fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }
    fn peek_nth(&self, n: usize) -> &Token {
        self.tokens.get(self.pos + n).unwrap_or(&Token::Eof)
    }
    fn advance(&mut self) -> &Token {
        let tok = self.tokens.get(self.pos).unwrap_or(&Token::Eof);
        self.pos += 1;
        tok
    }
    fn expect(&mut self, expected: &Token) -> Result<()> {
        let tok = self.advance().clone();
        if &tok == expected { Ok(()) }
        else { Err(DbError::Parse(format!("Expected {expected}, got {tok}"))) }
    }
    fn expect_identifier(&mut self) -> Result<String> {
        let tok = self.advance().clone();
        match tok {
            Token::Identifier(name) => Ok(name),
            Token::Asc => Ok("asc".into()),
            Token::Desc => Ok("desc".into()),
            Token::Key => Ok("key".into()),
            Token::Column => Ok("column".into()),
            Token::Transaction => Ok("transaction".into()),
            Token::Count => Ok("count".into()),
            Token::Sum => Ok("sum".into()),
            Token::Avg => Ok("avg".into()),
            Token::Min => Ok("min".into()),
            Token::Max => Ok("max".into()),
            _ => Err(DbError::Parse(format!("Expected identifier, got {tok}"))),
        }
    }
    /// Accept an identifier OR a keyword that can be used as a name.
    fn expect_name(&mut self) -> Result<String> {
        let tok = self.advance().clone();
        match tok {
            Token::Identifier(name) => Ok(name),
            // Allow reserved words as column/table names in some contexts
            Token::Count => Ok("count".into()),
            Token::Sum => Ok("sum".into()),
            Token::Avg => Ok("avg".into()),
            Token::Min => Ok("min".into()),
            Token::Max => Ok("max".into()),
            Token::Key => Ok("key".into()),
            Token::Column => Ok("column".into()),
            Token::Transaction => Ok("transaction".into()),
            _ => Err(DbError::Parse(format!("Expected name, got {tok}"))),
        }
    }

    // -- CREATE TABLE -------------------------------------------------------

    fn parse_create_table(&mut self) -> Result<Statement> {
        self.expect(&Token::Create)?;
        self.expect(&Token::Table)?;

        let if_not_exists = if self.peek() == &Token::If {
            self.advance(); self.expect(&Token::Not)?; self.expect(&Token::Exists)?;
            true
        } else { false };

        let table_name = self.expect_identifier()?;
        self.expect(&Token::LeftParen)?;

        let mut columns = Vec::new();
        loop {
            let col_name = self.expect_identifier()?;
            let type_name = self.expect_identifier()?;
            let data_type = DataType::from_str_name(&type_name)?;

            let mut is_primary_key = false;
            let mut is_nullable = true;
            let mut is_autoincrement = false;

            loop {
                match self.peek() {
                    Token::Primary => {
                        self.advance(); self.expect(&Token::Key)?;
                        is_primary_key = true; is_nullable = false;
                    }
                    Token::Not => {
                        self.advance(); self.expect(&Token::Null)?;
                        is_nullable = false;
                    }
                    Token::Autoincrement => {
                        self.advance();
                        is_autoincrement = true;
                    }
                    _ => break,
                }
            }

            columns.push(ColumnDef { name: col_name, data_type, is_primary_key, is_nullable, is_autoincrement });
            if self.peek() == &Token::Comma { self.advance(); } else { break; }
        }
        self.expect(&Token::RightParen)?;
        Ok(Statement::CreateTable(CreateTableStatement { table_name, columns, if_not_exists }))
    }

    // -- DROP TABLE ---------------------------------------------------------

    fn parse_drop_table(&mut self) -> Result<Statement> {
        self.expect(&Token::Drop)?;
        self.expect(&Token::Table)?;
        let if_exists = if self.peek() == &Token::If {
            self.advance(); self.expect(&Token::Exists)?;
            true
        } else { false };
        let table_name = self.expect_identifier()?;
        Ok(Statement::DropTable(DropTableStatement { table_name, if_exists }))
    }

    // -- ALTER TABLE --------------------------------------------------------

    fn parse_alter_table(&mut self) -> Result<Statement> {
        self.expect(&Token::Alter)?;
        self.expect(&Token::Table)?;
        let table_name = self.expect_identifier()?;

        let action = match self.peek() {
            Token::Add => {
                self.advance();
                // optional COLUMN keyword
                if self.peek() == &Token::Column { self.advance(); }
                let col_name = self.expect_identifier()?;
                let type_name = self.expect_identifier()?;
                let data_type = DataType::from_str_name(&type_name)?;
                let mut is_nullable = true;
                if self.peek() == &Token::Not {
                    self.advance(); self.expect(&Token::Null)?;
                    is_nullable = false;
                }
                AlterAction::AddColumn(ColumnDef {
                    name: col_name, data_type, is_primary_key: false,
                    is_nullable, is_autoincrement: false,
                })
            }
            Token::Rename => {
                self.advance();
                if self.peek() == &Token::To {
                    // RENAME TO new_name
                    self.advance();
                    let new_name = self.expect_identifier()?;
                    AlterAction::RenameTable(new_name)
                } else if self.peek() == &Token::Column {
                    // RENAME COLUMN old TO new
                    self.advance();
                    let old_name = self.expect_identifier()?;
                    self.expect(&Token::To)?;
                    let new_name = self.expect_identifier()?;
                    AlterAction::RenameColumn { old_name, new_name }
                } else {
                    // RENAME old_col TO new_col (without COLUMN keyword)
                    let old_name = self.expect_identifier()?;
                    self.expect(&Token::To)?;
                    let new_name = self.expect_identifier()?;
                    AlterAction::RenameColumn { old_name, new_name }
                }
            }
            tok => return Err(DbError::Parse(format!("Expected ADD or RENAME after ALTER TABLE, got {tok}"))),
        };
        Ok(Statement::AlterTable(AlterTableStatement { table_name, action }))
    }

    // -- BEGIN --------------------------------------------------------------

    fn parse_begin(&mut self) -> Result<Statement> {
        self.expect(&Token::Begin)?;
        // optional TRANSACTION keyword
        if self.peek() == &Token::Transaction { self.advance(); }
        Ok(Statement::Begin)
    }

    // -- INSERT (multi-row) -------------------------------------------------

    fn parse_insert(&mut self) -> Result<Statement> {
        self.expect(&Token::Insert)?;
        self.expect(&Token::Into)?;
        let table_name = self.expect_identifier()?;

        let mut columns = Vec::new();
        if self.peek() == &Token::LeftParen {
            self.advance();
            loop {
                columns.push(self.expect_identifier()?);
                if self.peek() == &Token::Comma { self.advance(); } else { break; }
            }
            self.expect(&Token::RightParen)?;
        }

        self.expect(&Token::Values)?;

        let mut value_rows = Vec::new();
        loop {
            self.expect(&Token::LeftParen)?;
            let mut values = Vec::new();
            loop {
                values.push(self.parse_expression()?);
                if self.peek() == &Token::Comma { self.advance(); } else { break; }
            }
            self.expect(&Token::RightParen)?;
            value_rows.push(values);

            if self.peek() == &Token::Comma { self.advance(); } else { break; }
        }

        Ok(Statement::Insert(InsertStatement { table_name, columns, value_rows }))
    }

    // -- SELECT (full featured) ---------------------------------------------

    fn parse_select(&mut self) -> Result<Statement> {
        self.expect(&Token::Select)?;

        let distinct = if self.peek() == &Token::Distinct { self.advance(); true } else { false };

        let columns = self.parse_select_items()?;

        self.expect(&Token::From)?;
        let table_name = self.expect_identifier()?;

        let where_clause = if self.peek() == &Token::Where {
            self.advance(); Some(self.parse_expression()?)
        } else { None };

        let group_by = if self.peek() == &Token::Group {
            self.advance(); self.expect(&Token::By)?;
            let mut cols = Vec::new();
            loop {
                cols.push(self.expect_identifier()?);
                if self.peek() == &Token::Comma { self.advance(); } else { break; }
            }
            cols
        } else { Vec::new() };

        let having = if self.peek() == &Token::Having {
            self.advance(); Some(self.parse_expression()?)
        } else { None };

        let order_by = if self.peek() == &Token::Order {
            self.advance(); self.expect(&Token::By)?;
            let mut items = Vec::new();
            loop {
                let column = self.expect_identifier()?;
                let descending = if self.peek() == &Token::Desc { self.advance(); true }
                    else if self.peek() == &Token::Asc { self.advance(); false }
                    else { false };
                items.push(OrderByItem { column, descending });
                if self.peek() == &Token::Comma { self.advance(); } else { break; }
            }
            items
        } else { Vec::new() };

        let limit = if self.peek() == &Token::Limit {
            self.advance(); Some(self.parse_expression()?)
        } else { None };

        let offset = if self.peek() == &Token::Offset {
            self.advance(); Some(self.parse_expression()?)
        } else { None };

        Ok(Statement::Select(SelectStatement {
            table_name, columns, distinct, where_clause,
            group_by, having, order_by, limit, offset,
        }))
    }

    fn parse_select_items(&mut self) -> Result<Vec<SelectItem>> {
        let mut items = Vec::new();
        loop {
            let item = self.parse_select_item()?;
            items.push(item);
            if self.peek() == &Token::Comma { self.advance(); } else { break; }
        }
        Ok(items)
    }

    fn parse_select_item(&mut self) -> Result<SelectItem> {
        // Check for * (all columns)
        if self.peek() == &Token::Asterisk {
            self.advance();
            return Ok(SelectItem::AllColumns);
        }

        // Check for aggregate functions: COUNT, SUM, AVG, MIN, MAX
        let agg = match self.peek() {
            Token::Count => Some(AggFunc::Count),
            Token::Sum => Some(AggFunc::Sum),
            Token::Avg => Some(AggFunc::Avg),
            Token::Min => Some(AggFunc::Min),
            Token::Max => Some(AggFunc::Max),
            _ => None,
        };

        if let Some(func) = agg {
            // Only treat as aggregate if followed by `(`
            if self.peek_nth(1) == &Token::LeftParen {
                self.advance(); // consume function name
                self.expect(&Token::LeftParen)?;
                let arg = if self.peek() == &Token::Asterisk {
                    self.advance();
                    AggArg::Wildcard
                } else {
                    let col = self.expect_identifier()?;
                    AggArg::Column(col)
                };
                self.expect(&Token::RightParen)?;
                let alias = self.parse_optional_alias()?;
                return Ok(SelectItem::Aggregate { func, arg, alias });
            }
        }

        // Plain column
        let name = self.expect_identifier()?;
        let alias = self.parse_optional_alias()?;
        Ok(SelectItem::Column { name, alias })
    }

    fn parse_optional_alias(&mut self) -> Result<Option<String>> {
        if self.peek() == &Token::As {
            self.advance();
            Ok(Some(self.expect_name()?))
        } else {
            Ok(None)
        }
    }

    // -- UPDATE -------------------------------------------------------------

    fn parse_update(&mut self) -> Result<Statement> {
        self.expect(&Token::Update)?;
        let table_name = self.expect_identifier()?;
        self.expect(&Token::Set)?;

        let mut assignments = Vec::new();
        loop {
            let column = self.expect_identifier()?;
            self.expect(&Token::Equals)?;
            let value = self.parse_expression()?;
            assignments.push(Assignment { column, value });
            if self.peek() == &Token::Comma { self.advance(); } else { break; }
        }

        let where_clause = if self.peek() == &Token::Where {
            self.advance(); Some(self.parse_expression()?)
        } else { None };

        Ok(Statement::Update(UpdateStatement { table_name, assignments, where_clause }))
    }

    // -- DELETE --------------------------------------------------------------

    fn parse_delete(&mut self) -> Result<Statement> {
        self.expect(&Token::Delete)?;
        self.expect(&Token::From)?;
        let table_name = self.expect_identifier()?;

        let where_clause = if self.peek() == &Token::Where {
            self.advance(); Some(self.parse_expression()?)
        } else { None };

        Ok(Statement::Delete(DeleteStatement { table_name, where_clause }))
    }

    // -- expressions (with precedence) --------------------------------------
    // Precedence (low→high): OR, AND, NOT, comparison/LIKE/IS/IN/BETWEEN, primary

    fn parse_expression(&mut self) -> Result<Expression> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expression> {
        let mut left = self.parse_and()?;
        while self.peek() == &Token::Or {
            self.advance();
            let right = self.parse_and()?;
            left = Expression::BinaryOp {
                left: Box::new(left), op: BinaryOperator::Or, right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expression> {
        let mut left = self.parse_comparison()?;
        while self.peek() == &Token::And {
            self.advance();
            let right = self.parse_comparison()?;
            left = Expression::BinaryOp {
                left: Box::new(left), op: BinaryOperator::And, right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expression> {
        let left = self.parse_primary()?;

        // IS [NOT] NULL
        if self.peek() == &Token::Is {
            self.advance();
            let negated = if self.peek() == &Token::Not { self.advance(); true } else { false };
            self.expect(&Token::Null)?;
            return Ok(Expression::IsNull { expr: Box::new(left), negated });
        }

        // [NOT] LIKE 'pattern'
        let mut negated_prefix = false;
        if self.peek() == &Token::Not {
            // could be NOT LIKE, NOT IN, NOT BETWEEN
            match self.peek_nth(1) {
                Token::Like | Token::In | Token::Between => {
                    self.advance(); // consume NOT
                    negated_prefix = true;
                }
                _ => {}
            }
        }

        if self.peek() == &Token::Like {
            self.advance();
            let pat_tok = self.advance().clone();
            let pattern = match pat_tok {
                Token::StringLiteral(s) => s,
                _ => return Err(DbError::Parse("LIKE expects a string pattern".into())),
            };
            return Ok(Expression::Like { expr: Box::new(left), pattern, negated: negated_prefix });
        }

        // [NOT] IN (val, val, ...)
        if self.peek() == &Token::In {
            self.advance();
            self.expect(&Token::LeftParen)?;
            let mut list = Vec::new();
            loop {
                list.push(self.parse_expression()?);
                if self.peek() == &Token::Comma { self.advance(); } else { break; }
            }
            self.expect(&Token::RightParen)?;
            return Ok(Expression::InList { expr: Box::new(left), list, negated: negated_prefix });
        }

        // [NOT] BETWEEN low AND high
        if self.peek() == &Token::Between {
            self.advance();
            let low = self.parse_primary()?;
            self.expect(&Token::And)?;
            let high = self.parse_primary()?;
            return Ok(Expression::Between {
                expr: Box::new(left), low: Box::new(low), high: Box::new(high), negated: negated_prefix,
            });
        }

        // Standard comparison operators
        let op = match self.peek() {
            Token::Equals => Some(BinaryOperator::Eq),
            Token::NotEquals => Some(BinaryOperator::NotEq),
            Token::LessThan => Some(BinaryOperator::Lt),
            Token::GreaterThan => Some(BinaryOperator::Gt),
            Token::LessEqual => Some(BinaryOperator::LtEq),
            Token::GreaterEqual => Some(BinaryOperator::GtEq),
            _ => None,
        };
        if let Some(op) = op {
            self.advance();
            let right = self.parse_primary()?;
            Ok(Expression::BinaryOp {
                left: Box::new(left), op, right: Box::new(right),
            })
        } else {
            Ok(left)
        }
    }

    fn parse_primary(&mut self) -> Result<Expression> {
        // Check for aggregate functions in expressions (e.g. HAVING COUNT(*) > 5)
        let agg = match self.peek() {
            Token::Count => Some(AggFunc::Count),
            Token::Sum => Some(AggFunc::Sum),
            Token::Avg => Some(AggFunc::Avg),
            Token::Min => Some(AggFunc::Min),
            Token::Max => Some(AggFunc::Max),
            _ => None,
        };
        if let Some(func) = agg {
            if self.peek_nth(1) == &Token::LeftParen {
                self.advance();
                self.expect(&Token::LeftParen)?;
                let arg = if self.peek() == &Token::Asterisk {
                    self.advance(); AggArg::Wildcard
                } else {
                    AggArg::Column(self.expect_identifier()?)
                };
                self.expect(&Token::RightParen)?;
                return Ok(Expression::AggregateExpr { func, arg });
            }
        }

        let tok = self.advance().clone();
        match tok {
            Token::IntegerLiteral(v) => Ok(Expression::Literal(LiteralValue::Integer(v))),
            Token::RealLiteral(v) => Ok(Expression::Literal(LiteralValue::Real(v))),
            Token::StringLiteral(s) => Ok(Expression::Literal(LiteralValue::Text(s))),
            Token::True => Ok(Expression::Literal(LiteralValue::Boolean(true))),
            Token::False => Ok(Expression::Literal(LiteralValue::Boolean(false))),
            Token::Null => Ok(Expression::Literal(LiteralValue::Null)),
            Token::Identifier(name) => Ok(Expression::ColumnRef(name)),
            Token::Not => {
                let expr = self.parse_primary()?;
                Ok(Expression::UnaryNot(Box::new(expr)))
            }
            Token::LeftParen => {
                let expr = self.parse_expression()?;
                self.expect(&Token::RightParen)?;
                Ok(expr)
            }
            _ => Err(DbError::Parse(format!("Unexpected token in expression: {tok}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql::tokenizer::Tokenizer;

    fn parse_sql(sql: &str) -> Statement {
        let tokens = Tokenizer::new(sql).tokenize().unwrap();
        Parser::new(tokens).parse().unwrap()
    }

    #[test]
    fn parse_create_table() {
        let stmt = parse_sql("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT);");
        match stmt {
            Statement::CreateTable(ct) => {
                assert_eq!(ct.table_name, "users");
                assert_eq!(ct.columns.len(), 3);
                assert!(ct.columns[0].is_primary_key);
            }
            _ => panic!("Expected CreateTable"),
        }
    }

    #[test]
    fn parse_create_if_not_exists() {
        let stmt = parse_sql("CREATE TABLE IF NOT EXISTS t (id INTEGER PRIMARY KEY);");
        match stmt {
            Statement::CreateTable(ct) => assert!(ct.if_not_exists),
            _ => panic!("Expected CreateTable"),
        }
    }

    #[test]
    fn parse_drop_table() {
        let stmt = parse_sql("DROP TABLE IF EXISTS users;");
        match stmt {
            Statement::DropTable(dt) => {
                assert_eq!(dt.table_name, "users");
                assert!(dt.if_exists);
            }
            _ => panic!("Expected DropTable"),
        }
    }

    #[test]
    fn parse_alter_add_column() {
        let stmt = parse_sql("ALTER TABLE users ADD COLUMN age INTEGER;");
        match stmt {
            Statement::AlterTable(at) => {
                assert_eq!(at.table_name, "users");
                match at.action {
                    AlterAction::AddColumn(cd) => assert_eq!(cd.name, "age"),
                    _ => panic!("Expected AddColumn"),
                }
            }
            _ => panic!("Expected AlterTable"),
        }
    }

    #[test]
    fn parse_multi_row_insert() {
        let stmt = parse_sql("INSERT INTO t (a, b) VALUES (1, 'x'), (2, 'y'), (3, 'z');");
        match stmt {
            Statement::Insert(ins) => {
                assert_eq!(ins.value_rows.len(), 3);
                assert_eq!(ins.columns, vec!["a", "b"]);
            }
            _ => panic!("Expected Insert"),
        }
    }

    #[test]
    fn parse_select_distinct_order_limit() {
        let stmt = parse_sql("SELECT DISTINCT name FROM users ORDER BY name ASC LIMIT 10 OFFSET 5;");
        match stmt {
            Statement::Select(sel) => {
                assert!(sel.distinct);
                assert_eq!(sel.order_by.len(), 1);
                assert!(!sel.order_by[0].descending);
                assert!(sel.limit.is_some());
                assert!(sel.offset.is_some());
            }
            _ => panic!("Expected Select"),
        }
    }

    #[test]
    fn parse_select_aggregate() {
        let stmt = parse_sql("SELECT COUNT(*), AVG(score) AS avg_score FROM t GROUP BY city HAVING COUNT(*) > 3;");
        match stmt {
            Statement::Select(sel) => {
                assert_eq!(sel.columns.len(), 2);
                assert_eq!(sel.group_by, vec!["city"]);
                assert!(sel.having.is_some());
            }
            _ => panic!("Expected Select"),
        }
    }

    #[test]
    fn parse_like() {
        let stmt = parse_sql("SELECT * FROM t WHERE name LIKE '%alice%';");
        match stmt {
            Statement::Select(sel) => {
                match sel.where_clause.unwrap() {
                    Expression::Like { pattern, negated, .. } => {
                        assert_eq!(pattern, "%alice%");
                        assert!(!negated);
                    }
                    _ => panic!("Expected Like"),
                }
            }
            _ => panic!("Expected Select"),
        }
    }

    #[test]
    fn parse_is_null() {
        let stmt = parse_sql("SELECT * FROM t WHERE email IS NOT NULL;");
        match stmt {
            Statement::Select(sel) => {
                match sel.where_clause.unwrap() {
                    Expression::IsNull { negated, .. } => assert!(negated),
                    _ => panic!("Expected IsNull"),
                }
            }
            _ => panic!("Expected Select"),
        }
    }

    #[test]
    fn parse_in_list() {
        let stmt = parse_sql("SELECT * FROM t WHERE id IN (1, 2, 3);");
        match stmt {
            Statement::Select(sel) => {
                match sel.where_clause.unwrap() {
                    Expression::InList { list, negated, .. } => {
                        assert_eq!(list.len(), 3);
                        assert!(!negated);
                    }
                    _ => panic!("Expected InList"),
                }
            }
            _ => panic!("Expected Select"),
        }
    }

    #[test]
    fn parse_between() {
        let stmt = parse_sql("SELECT * FROM t WHERE age BETWEEN 18 AND 65;");
        match stmt {
            Statement::Select(sel) => {
                match sel.where_clause.unwrap() {
                    Expression::Between { negated, .. } => assert!(!negated),
                    _ => panic!("Expected Between"),
                }
            }
            _ => panic!("Expected Select"),
        }
    }

    #[test]
    fn parse_transaction() {
        assert_eq!(parse_sql("BEGIN TRANSACTION;"), Statement::Begin);
        assert_eq!(parse_sql("COMMIT;"), Statement::Commit);
        assert_eq!(parse_sql("ROLLBACK;"), Statement::Rollback);
    }

    #[test]
    fn parse_autoincrement() {
        let stmt = parse_sql("CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT);");
        match stmt {
            Statement::CreateTable(ct) => {
                assert!(ct.columns[0].is_autoincrement);
            }
            _ => panic!("Expected CreateTable"),
        }
    }

    #[test]
    fn parse_select_with_where() {
        let stmt = parse_sql("SELECT name FROM users WHERE id = 1;");
        match stmt {
            Statement::Select(sel) => {
                assert!(sel.where_clause.is_some());
                assert_eq!(sel.columns.len(), 1);
            }
            _ => panic!("Expected Select"),
        }
    }

    #[test]
    fn parse_update() {
        let stmt = parse_sql("UPDATE users SET name = 'Bob' WHERE id = 1;");
        match stmt {
            Statement::Update(upd) => {
                assert_eq!(upd.assignments.len(), 1);
                assert!(upd.where_clause.is_some());
            }
            _ => panic!("Expected Update"),
        }
    }

    #[test]
    fn parse_delete() {
        let stmt = parse_sql("DELETE FROM users WHERE id = 2;");
        match stmt {
            Statement::Delete(del) => assert!(del.where_clause.is_some()),
            _ => panic!("Expected Delete"),
        }
    }
}
