use crate::types::DataType;

// ---------------------------------------------------------------------------
// Top‐level statement
// ---------------------------------------------------------------------------

/// A parsed SQL statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    CreateTable(CreateTableStatement),
    Insert(InsertStatement),
    Select(SelectStatement),
    Update(UpdateStatement),
    Delete(DeleteStatement),
    // Phase 4: DDL extensions
    DropTable(DropTableStatement),
    AlterTable(AlterTableStatement),
    // Phase 6: Transactions
    Begin,
    Commit,
    Rollback,
}

// ---------------------------------------------------------------------------
// CREATE TABLE
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct CreateTableStatement {
    pub table_name: String,
    pub columns: Vec<ColumnDef>,
    pub if_not_exists: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnDef {
    pub name: String,
    pub data_type: DataType,
    pub is_primary_key: bool,
    pub is_nullable: bool,
    pub is_autoincrement: bool,
}

// ---------------------------------------------------------------------------
// DROP TABLE (Phase 4)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct DropTableStatement {
    pub table_name: String,
    pub if_exists: bool,
}

// ---------------------------------------------------------------------------
// ALTER TABLE (Phase 4)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct AlterTableStatement {
    pub table_name: String,
    pub action: AlterAction,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AlterAction {
    AddColumn(ColumnDef),
    RenameTable(String),
    RenameColumn { old_name: String, new_name: String },
}

// ---------------------------------------------------------------------------
// INSERT (Phase 5: multi-row)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct InsertStatement {
    pub table_name: String,
    /// Column names specified by the user (may be empty → positional).
    pub columns: Vec<String>,
    /// Multiple rows of values.
    pub value_rows: Vec<Vec<Expression>>,
}

// ---------------------------------------------------------------------------
// SELECT (Phases 1 & 2: full featured)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct SelectStatement {
    pub table_name: String,
    pub columns: Vec<SelectItem>,
    pub distinct: bool,
    pub where_clause: Option<Expression>,
    pub group_by: Vec<String>,
    pub having: Option<Expression>,
    pub order_by: Vec<OrderByItem>,
    pub limit: Option<Expression>,
    pub offset: Option<Expression>,
}

/// A single item in the SELECT column list.
#[derive(Debug, Clone, PartialEq)]
pub enum SelectItem {
    /// `*` — select all columns.
    AllColumns,
    /// A plain column reference, optionally aliased.
    Column { name: String, alias: Option<String> },
    /// An aggregate function call, optionally aliased.
    Aggregate { func: AggFunc, arg: AggArg, alias: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggFunc {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

/// Argument to an aggregate function.
#[derive(Debug, Clone, PartialEq)]
pub enum AggArg {
    /// `COUNT(*)` — all rows.
    Wildcard,
    /// `SUM(column_name)` etc.
    Column(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderByItem {
    pub column: String,
    pub descending: bool,
}

// ---------------------------------------------------------------------------
// UPDATE
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateStatement {
    pub table_name: String,
    pub assignments: Vec<Assignment>,
    pub where_clause: Option<Expression>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    pub column: String,
    pub value: Expression,
}

// ---------------------------------------------------------------------------
// DELETE
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct DeleteStatement {
    pub table_name: String,
    pub where_clause: Option<Expression>,
}

// ---------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Expression {
    /// A literal value.
    Literal(LiteralValue),
    /// A column reference.
    ColumnRef(String),
    /// A binary operation: `lhs op rhs`.
    BinaryOp {
        left: Box<Expression>,
        op: BinaryOperator,
        right: Box<Expression>,
    },
    /// A unary NOT.
    UnaryNot(Box<Expression>),
    /// `expr LIKE 'pattern'` / `expr NOT LIKE 'pattern'` (Phase 3)
    Like {
        expr: Box<Expression>,
        pattern: String,
        negated: bool,
    },
    /// `expr IS NULL` / `expr IS NOT NULL` (Phase 3)
    IsNull {
        expr: Box<Expression>,
        negated: bool,
    },
    /// `expr IN (v1, v2, ...)` / `expr NOT IN (...)` (Phase 3)
    InList {
        expr: Box<Expression>,
        list: Vec<Expression>,
        negated: bool,
    },
    /// `expr BETWEEN low AND high` / `expr NOT BETWEEN ...` (Phase 3)
    Between {
        expr: Box<Expression>,
        low: Box<Expression>,
        high: Box<Expression>,
        negated: bool,
    },
    /// An aggregate function used inside HAVING (Phase 2)
    AggregateExpr {
        func: AggFunc,
        arg: AggArg,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiteralValue {
    Integer(i64),
    Real(f64),
    Text(String),
    Boolean(bool),
    Null,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOperator {
    Eq,    // =
    NotEq, // != or <>
    Lt,    // <
    Gt,    // >
    LtEq,  // <=
    GtEq,  // >=
    And,
    Or,
}
