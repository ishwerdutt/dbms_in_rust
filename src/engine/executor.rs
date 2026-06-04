use crate::catalog::schema::{Catalog, TableSchema};
use crate::error::{DbError, Result};
use crate::sql::ast::*;
use crate::storage::btree::BTree;
use crate::storage::page::Page;
use crate::storage::pager::Pager;
use crate::types::{Column, Row, Value};

/// The result of executing a SQL statement.
#[derive(Debug)]
pub enum ExecutionResult {
    Created { table_name: String },
    Inserted { count: usize },
    Selected { columns: Vec<String>, rows: Vec<Vec<Value>> },
    Updated { count: usize },
    Deleted { count: usize },
    Dropped { table_name: String },
    Altered { table_name: String },
    Executed,
}

struct SortableRow {
    projected: Vec<Value>,
    original: Row,
}

/// Executes parsed SQL statements against the storage engine.
pub struct Executor<'a> {
    pager: &'a mut Pager,
}

impl<'a> Executor<'a> {
    pub fn new(pager: &'a mut Pager) -> Self {
        Self { pager }
    }

    pub fn execute(&mut self, stmt: Statement) -> Result<ExecutionResult> {
        match stmt {
            Statement::CreateTable(ct) => self.exec_create_table(ct),
            Statement::Insert(ins) => self.exec_insert(ins),
            Statement::Select(sel) => self.exec_select(sel),
            Statement::Update(upd) => self.exec_update(upd),
            Statement::Delete(del) => self.exec_delete(del),
            Statement::DropTable(dt) => self.exec_drop_table(dt),
            Statement::AlterTable(at) => self.exec_alter_table(at),
            Statement::Begin => {
                self.pager.begin_transaction()?;
                Ok(ExecutionResult::Executed)
            }
            Statement::Commit => {
                self.pager.commit_transaction()?;
                Ok(ExecutionResult::Executed)
            }
            Statement::Rollback => {
                self.pager.rollback_transaction()?;
                Ok(ExecutionResult::Executed)
            }
        }
    }

    // -- CREATE TABLE -------------------------------------------------------

    fn exec_create_table(&mut self, ct: CreateTableStatement) -> Result<ExecutionResult> {
        if Catalog::get_table(self.pager, &ct.table_name)?.is_some() {
            if ct.if_not_exists {
                return Ok(ExecutionResult::Executed);
            } else {
                return Err(DbError::DuplicateTable(ct.table_name));
            }
        }

        let columns: Vec<Column> = ct.columns.iter().map(|c| Column {
            name: c.name.clone(),
            data_type: c.data_type.clone(),
            is_primary_key: c.is_primary_key,
            is_nullable: c.is_nullable,
            is_autoincrement: c.is_autoincrement,
        }).collect();

        // Allocate a root page for the new table's B‑Tree
        let root_page = self.pager.allocate_page();
        let page = self.pager.get_page_mut(root_page)?;
        *page = Page::new_leaf();

        let schema = TableSchema {
            name: ct.table_name.clone(),
            columns,
            root_page,
            auto_increment_next: 1,
        };

        Catalog::create_table(self.pager, &schema)?;

        if !self.pager.in_transaction {
            self.pager.flush()?;
        }

        Ok(ExecutionResult::Created { table_name: ct.table_name })
    }

    // -- DROP TABLE ---------------------------------------------------------

    fn exec_drop_table(&mut self, dt: DropTableStatement) -> Result<ExecutionResult> {
        let exists = Catalog::get_table(self.pager, &dt.table_name)?.is_some();
        if !exists {
            if dt.if_exists {
                return Ok(ExecutionResult::Executed);
            } else {
                return Err(DbError::TableNotFound(dt.table_name));
            }
        }

        Catalog::drop_table(self.pager, &dt.table_name)?;

        if !self.pager.in_transaction {
            self.pager.flush()?;
        }

        Ok(ExecutionResult::Dropped { table_name: dt.table_name })
    }

    // -- ALTER TABLE --------------------------------------------------------

    fn exec_alter_table(&mut self, at: AlterTableStatement) -> Result<ExecutionResult> {
        let mut schema = self.get_schema(&at.table_name)?;

        match at.action {
            AlterAction::AddColumn(col_def) => {
                if schema.column_index(&col_def.name).is_some() {
                    return Err(DbError::Execution(format!(
                        "Column '{}' already exists in table '{}'", col_def.name, at.table_name
                    )));
                }
                schema.columns.push(Column {
                    name: col_def.name,
                    data_type: col_def.data_type,
                    is_primary_key: col_def.is_primary_key,
                    is_nullable: col_def.is_nullable,
                    is_autoincrement: col_def.is_autoincrement,
                });
            }
            AlterAction::RenameTable(new_name) => {
                if Catalog::get_table(self.pager, &new_name)?.is_some() {
                    return Err(DbError::DuplicateTable(new_name));
                }
                let old_name = schema.name.clone();
                schema.name = new_name.clone();
                Catalog::drop_table(self.pager, &old_name)?;
                Catalog::create_table(self.pager, &schema)?;
                if !self.pager.in_transaction {
                    self.pager.flush()?;
                }
                return Ok(ExecutionResult::Altered { table_name: new_name });
            }
            AlterAction::RenameColumn { old_name, new_name } => {
                let idx = schema.column_index(&old_name)
                    .ok_or_else(|| DbError::ColumnNotFound(old_name.clone()))?;
                if schema.column_index(&new_name).is_some() {
                    return Err(DbError::Execution(format!("Column '{}' already exists", new_name)));
                }
                schema.columns[idx].name = new_name;
            }
        }

        Catalog::update_table(self.pager, &schema)?;

        if !self.pager.in_transaction {
            self.pager.flush()?;
        }

        Ok(ExecutionResult::Altered { table_name: at.table_name })
    }

    // -- INSERT -------------------------------------------------------------

    fn exec_insert(&mut self, ins: InsertStatement) -> Result<ExecutionResult> {
        let mut schema = self.get_schema(&ins.table_name)?;
        let mut inserted_count = 0;
        let mut schema_changed = false;

        for exprs in ins.value_rows {
            let mut values = self.resolve_row_values(&schema, &ins.columns, &exprs)?;

            let mut rowid = 0;
            // Auto-increment check
            if let Some(pk_idx) = schema.primary_key_index() {
                if schema.columns[pk_idx].is_autoincrement && values[pk_idx] == Value::Null {
                    let next_val = if schema.auto_increment_next == 0 { 1 } else { schema.auto_increment_next };
                    values[pk_idx] = Value::Integer(next_val as i64);
                    schema.auto_increment_next = next_val + 1;
                    schema_changed = true;
                }
            } else {
                let next_val = if schema.auto_increment_next == 0 { 1 } else { schema.auto_increment_next };
                rowid = next_val;
                schema.auto_increment_next = next_val + 1;
                schema_changed = true;
            }

            // Check non‐nullable columns
            for (i, col) in schema.columns.iter().enumerate() {
                if !col.is_nullable && values[i] == Value::Null {
                    return Err(DbError::Execution(format!(
                        "Column '{}' cannot be NULL", col.name
                    )));
                }
            }

            let key = if schema.primary_key_index().is_some() {
                self.make_key(&schema, &values)?
            } else {
                Value::Integer(rowid as i64).serialize()
            };
            let row = Row::new(values);
            let row_bytes = row.serialize();

            let root = schema.root_page;
            let mut tree = BTree::new(self.pager, root);
            tree.insert(key, row_bytes).map_err(|e| match e {
                DbError::PrimaryKeyViolation { .. } => {
                    DbError::PrimaryKeyViolation { table: ins.table_name.clone() }
                }
                other => other,
            })?;

            let new_root = tree.root_page;
            if new_root != root {
                schema.root_page = new_root;
                schema_changed = true;
            }

            inserted_count += 1;
        }

        if schema_changed {
            Catalog::update_table(self.pager, &schema)?;
        }

        if !self.pager.in_transaction {
            self.pager.flush()?;
        }

        Ok(ExecutionResult::Inserted { count: inserted_count })
    }

    fn resolve_row_values(&self, schema: &TableSchema, columns: &[String], exprs: &[Expression]) -> Result<Vec<Value>> {
        if columns.is_empty() {
            if exprs.len() != schema.columns.len() {
                return Err(DbError::Execution(format!(
                    "Expected {} values, got {}", schema.columns.len(), exprs.len()
                )));
            }
            exprs.iter().map(|e| self.eval_literal(e)).collect()
        } else {
            if columns.len() != exprs.len() {
                return Err(DbError::Execution(
                    "Column count doesn't match value count".into()
                ));
            }
            let mut values = vec![Value::Null; schema.columns.len()];
            for (i, col_name) in columns.iter().enumerate() {
                let idx = schema.column_index(col_name)
                    .ok_or_else(|| DbError::ColumnNotFound(col_name.clone()))?;
                values[idx] = self.eval_literal(&exprs[i])?;
            }
            Ok(values)
        }
    }

    fn eval_literal(&self, expr: &Expression) -> Result<Value> {
        match expr {
            Expression::Literal(lit) => match lit {
                LiteralValue::Integer(v) => Ok(Value::Integer(*v)),
                LiteralValue::Real(v) => Ok(Value::Real(*v)),
                LiteralValue::Text(v) => Ok(Value::Text(v.clone())),
                LiteralValue::Boolean(v) => Ok(Value::Boolean(*v)),
                LiteralValue::Null => Ok(Value::Null),
            },
            _ => Err(DbError::Execution("Expected a literal value".into())),
        }
    }

    fn make_key(&self, schema: &TableSchema, values: &[Value]) -> Result<Vec<u8>> {
        if let Some(pk_idx) = schema.primary_key_index() {
            Ok(values.get(pk_idx).cloned().unwrap_or(Value::Null).serialize())
        } else {
            let row = Row::new(values.to_vec());
            Ok(row.serialize())
        }
    }

    // -- SELECT -------------------------------------------------------------

    fn exec_select(&mut self, sel: SelectStatement) -> Result<ExecutionResult> {
        let schema = self.get_schema(&sel.table_name)?;
        let root = schema.root_page;

        let mut tree = BTree::new(self.pager, root);
        let entries = tree.scan()?;

        let mut filtered_rows = Vec::new();
        for (_, row_bytes) in &entries {
            let row = Row::deserialize(row_bytes)?;
            if let Some(ref where_expr) = sel.where_clause {
                if !self.eval_where(where_expr, &row, &schema)? {
                    continue;
                }
            }
            filtered_rows.push(row);
        }

        let mut has_aggregates = false;
        for col_item in &sel.columns {
            if let SelectItem::Aggregate { .. } = col_item {
                has_aggregates = true;
                break;
            }
        }
        if sel.having.is_some() {
            has_aggregates = true;
        }
        let grouping_needed = !sel.group_by.is_empty() || has_aggregates;

        let mut sortable_rows = Vec::new();

        if grouping_needed {
            let mut groups = std::collections::HashMap::new();
            if sel.group_by.is_empty() {
                let key = Vec::new();
                groups.insert(key, (Vec::new(), filtered_rows));
            } else {
                for row in filtered_rows {
                    let mut group_key_vals = Vec::new();
                    for col_name in &sel.group_by {
                        let idx = schema.column_index(col_name)
                            .ok_or_else(|| DbError::ColumnNotFound(col_name.clone()))?;
                        let val = row.values.get(idx).cloned().unwrap_or(Value::Null);
                        group_key_vals.push(val);
                    }
                    let key_bytes = Row::new(group_key_vals.clone()).serialize();
                    groups.entry(key_bytes)
                        .or_insert_with(|| (group_key_vals, Vec::new()))
                        .1.push(row);
                }
            }

            for (_, (_group_key_vals, group_rows)) in groups {
                if let Some(ref having_expr) = sel.having {
                    let having_val = self.eval_expr(having_expr, &group_rows[0], &schema, Some(&group_rows))?;
                    match having_val {
                        Value::Boolean(b) => {
                            if !b { continue; }
                        }
                        _ => return Err(DbError::Execution("HAVING clause must evaluate to boolean".into())),
                    }
                }

                let mut projected = Vec::new();
                for col_item in &sel.columns {
                    match col_item {
                        SelectItem::AllColumns => {
                            if let Some(first_row) = group_rows.first() {
                                let mut vals = first_row.values.clone();
                                while vals.len() < schema.columns.len() {
                                    vals.push(Value::Null);
                                }
                                projected.extend(vals);
                            }
                        }
                        SelectItem::Column { name, .. } => {
                            let idx = schema.column_index(name)
                                .ok_or_else(|| DbError::ColumnNotFound(name.clone()))?;
                            if let Some(first_row) = group_rows.first() {
                                projected.push(first_row.values.get(idx).cloned().unwrap_or(Value::Null));
                            } else {
                                projected.push(Value::Null);
                            }
                        }
                        SelectItem::Aggregate { func, arg, .. } => {
                            let val = eval_aggregate(*func, arg, &group_rows, &schema)?;
                            projected.push(val);
                        }
                    }
                }

                let first_row = group_rows.first().cloned().unwrap_or_else(|| Row::new(vec![]));
                sortable_rows.push(SortableRow {
                    projected,
                    original: first_row,
                });
            }
        } else {
            for row in filtered_rows {
                let mut projected = Vec::new();
                for col_item in &sel.columns {
                    match col_item {
                        SelectItem::AllColumns => {
                            let mut vals = row.values.clone();
                            while vals.len() < schema.columns.len() {
                                vals.push(Value::Null);
                            }
                            projected.extend(vals);
                        }
                        SelectItem::Column { name, .. } => {
                            let idx = schema.column_index(name)
                                .ok_or_else(|| DbError::ColumnNotFound(name.clone()))?;
                            projected.push(row.values.get(idx).cloned().unwrap_or(Value::Null));
                        }
                        SelectItem::Aggregate { .. } => unreachable!(),
                    }
                }
                sortable_rows.push(SortableRow {
                    projected,
                    original: row,
                });
            }
        }

        if sel.distinct {
            let mut seen = std::collections::HashSet::new();
            let mut unique_rows = Vec::new();
            for r in sortable_rows {
                let bytes = Row::new(r.projected.clone()).serialize();
                if seen.insert(bytes) {
                    unique_rows.push(r);
                }
            }
            sortable_rows = unique_rows;
        }

        if !sel.order_by.is_empty() {
            sortable_rows.sort_by(|a, b| {
                compare_sort_keys(a, b, &sel.order_by, &schema, &sel.columns)
            });
        }

        let mut final_rows: Vec<Vec<Value>> = sortable_rows.into_iter().map(|r| r.projected).collect();

        let limit_val = match &sel.limit {
            Some(expr) => {
                let val = self.eval_expr(expr, &Row::new(vec![]), &TableSchema {
                    name: "".into(), columns: vec![], root_page: 0, auto_increment_next: 0
                }, None)?;
                match val {
                    Value::Integer(i) if i >= 0 => Some(i as usize),
                    _ => return Err(DbError::Execution("LIMIT must be a non-negative integer".into())),
                }
            }
            None => None,
        };

        let offset_val = match &sel.offset {
            Some(expr) => {
                let val = self.eval_expr(expr, &Row::new(vec![]), &TableSchema {
                    name: "".into(), columns: vec![], root_page: 0, auto_increment_next: 0
                }, None)?;
                match val {
                    Value::Integer(i) if i >= 0 => Some(i as usize),
                    _ => return Err(DbError::Execution("OFFSET must be a non-negative integer".into())),
                }
            }
            None => None,
        };

        if let Some(offset) = offset_val {
            if offset < final_rows.len() {
                final_rows = final_rows.split_off(offset);
            } else {
                final_rows.clear();
            }
        }

        if let Some(limit) = limit_val {
            if limit < final_rows.len() {
                final_rows.truncate(limit);
            }
        }

        let mut col_names = Vec::new();
        for col_item in &sel.columns {
            match col_item {
                SelectItem::AllColumns => {
                    col_names.extend(schema.columns.iter().map(|c| c.name.clone()));
                }
                SelectItem::Column { name, alias } => {
                    col_names.push(alias.clone().unwrap_or_else(|| name.clone()));
                }
                SelectItem::Aggregate { func, arg, alias } => {
                    let default_name = match arg {
                        AggArg::Wildcard => format!("{:?}(*)", func).to_uppercase(),
                        AggArg::Column(c) => format!("{:?}({})", func, c).to_uppercase(),
                    };
                    col_names.push(alias.clone().unwrap_or(default_name));
                }
            }
        }

        Ok(ExecutionResult::Selected { columns: col_names, rows: final_rows })
    }

    // -- UPDATE -------------------------------------------------------------

    fn exec_update(&mut self, upd: UpdateStatement) -> Result<ExecutionResult> {
        let schema = self.get_schema(&upd.table_name)?;
        let root = schema.root_page;

        let mut tree = BTree::new(self.pager, root);
        let entries = tree.scan()?;

        let mut to_delete = Vec::new();
        let mut to_insert = Vec::new();

        for (key, row_bytes) in &entries {
            let mut row = Row::deserialize(row_bytes)?;

            let matches = if let Some(ref w) = upd.where_clause {
                self.eval_where(w, &row, &schema)?
            } else {
                true
            };

            if matches {
                to_delete.push(key.clone());

                for assign in &upd.assignments {
                    let idx = schema.column_index(&assign.column)
                        .ok_or_else(|| DbError::ColumnNotFound(assign.column.clone()))?;
                    row.values[idx] = self.eval_expr(&assign.value, &row, &schema, None)?;
                }

                let new_key = if schema.primary_key_index().is_some() {
                    self.make_key(&schema, &row.values)?
                } else {
                    key.clone()
                };
                to_insert.push((new_key, row.serialize()));
            }
        }

        let count = to_delete.len();

        let root = schema.root_page;
        let mut current_root = root;

        for key in &to_delete {
            let mut tree = BTree::new(self.pager, current_root);
            tree.delete(key)?;
            current_root = tree.root_page;
        }

        for (key, val) in to_insert {
            let mut tree = BTree::new(self.pager, current_root);
            tree.insert(key, val)?;
            current_root = tree.root_page;
        }

        if current_root != root {
            self.update_table_root(&upd.table_name, current_root)?;
        }

        if !self.pager.in_transaction {
            self.pager.flush()?;
        }

        Ok(ExecutionResult::Updated { count })
    }

    // -- DELETE --------------------------------------------------------------

    fn exec_delete(&mut self, del: DeleteStatement) -> Result<ExecutionResult> {
        let schema = self.get_schema(&del.table_name)?;
        let root = schema.root_page;

        let mut tree = BTree::new(self.pager, root);
        let entries = tree.scan()?;

        let mut to_delete = Vec::new();
        for (key, row_bytes) in &entries {
            let row = Row::deserialize(row_bytes)?;
            let matches = if let Some(ref w) = del.where_clause {
                self.eval_where(w, &row, &schema)?
            } else {
                true
            };
            if matches {
                to_delete.push(key.clone());
            }
        }

        let count = to_delete.len();
        let mut current_root = root;
        for key in &to_delete {
            let mut tree = BTree::new(self.pager, current_root);
            tree.delete(key)?;
            current_root = tree.root_page;
        }

        if current_root != root {
            self.update_table_root(&del.table_name, current_root)?;
        }

        if !self.pager.in_transaction {
            self.pager.flush()?;
        }

        Ok(ExecutionResult::Deleted { count })
    }

    // -- WHERE evaluation ---------------------------------------------------

    fn eval_where(&self, expr: &Expression, row: &Row, schema: &TableSchema) -> Result<bool> {
        let val = self.eval_expr(expr, row, schema, None)?;
        match val {
            Value::Boolean(b) => Ok(b),
            _ => Err(DbError::Execution("WHERE clause must evaluate to a boolean".into())),
        }
    }

    fn eval_expr(&self, expr: &Expression, row: &Row, schema: &TableSchema, group_rows: Option<&[Row]>) -> Result<Value> {
        match expr {
            Expression::Literal(lit) => match lit {
                LiteralValue::Integer(v) => Ok(Value::Integer(*v)),
                LiteralValue::Real(v) => Ok(Value::Real(*v)),
                LiteralValue::Text(v) => Ok(Value::Text(v.clone())),
                LiteralValue::Boolean(v) => Ok(Value::Boolean(*v)),
                LiteralValue::Null => Ok(Value::Null),
            },
            Expression::ColumnRef(name) => {
                let idx = schema.column_index(name)
                    .ok_or_else(|| DbError::ColumnNotFound(name.clone()))?;
                Ok(row.values.get(idx).cloned().unwrap_or(Value::Null))
            }
            Expression::BinaryOp { left, op, right } => {
                let lv = self.eval_expr(left, row, schema, group_rows)?;
                let rv = self.eval_expr(right, row, schema, group_rows)?;
                self.eval_binop(&lv, *op, &rv)
            }
            Expression::UnaryNot(inner) => {
                let v = self.eval_expr(inner, row, schema, group_rows)?;
                match v {
                    Value::Boolean(b) => Ok(Value::Boolean(!b)),
                    _ => Err(DbError::Execution("NOT requires a boolean operand".into())),
                }
            }
            Expression::IsNull { expr: inner, negated } => {
                let val = self.eval_expr(inner, row, schema, group_rows)?;
                let is_null = val == Value::Null;
                Ok(Value::Boolean(is_null ^ *negated))
            }
            Expression::Like { expr: inner, pattern, negated } => {
                let val = self.eval_expr(inner, row, schema, group_rows)?;
                match val {
                    Value::Text(s) => {
                        let matched = like_match(&s, pattern);
                        Ok(Value::Boolean(matched ^ *negated))
                    }
                    Value::Null => Ok(Value::Boolean(false)),
                    _ => Err(DbError::Execution("LIKE requires a text operand".into())),
                }
            }
            Expression::InList { expr: inner, list, negated } => {
                let val = self.eval_expr(inner, row, schema, group_rows)?;
                if val == Value::Null {
                    return Ok(Value::Boolean(false));
                }
                let mut found = false;
                for item in list {
                    let item_val = self.eval_expr(item, row, schema, group_rows)?;
                    if val == item_val {
                        found = true;
                        break;
                    }
                }
                Ok(Value::Boolean(found ^ *negated))
            }
            Expression::Between { expr: inner, low, high, negated } => {
                let val = self.eval_expr(inner, row, schema, group_rows)?;
                if val == Value::Null {
                    return Ok(Value::Boolean(false));
                }
                let low_val = self.eval_expr(low, row, schema, group_rows)?;
                let high_val = self.eval_expr(high, row, schema, group_rows)?;
                let ge_low = !compare_values(&val, &low_val)?;
                let le_high = !compare_values(&high_val, &val)?;
                Ok(Value::Boolean((ge_low && le_high) ^ *negated))
            }
            Expression::AggregateExpr { func, arg } => {
                if let Some(rows) = group_rows {
                    eval_aggregate(*func, arg, rows, schema)
                } else {
                    Err(DbError::Execution("Aggregate function not allowed in this context".into()))
                }
            }
        }
    }

    fn eval_binop(&self, lv: &Value, op: BinaryOperator, rv: &Value) -> Result<Value> {
        match op {
            BinaryOperator::And => {
                let l = self.as_bool(lv)?;
                let r = self.as_bool(rv)?;
                return Ok(Value::Boolean(l && r));
            }
            BinaryOperator::Or => {
                let l = self.as_bool(lv)?;
                let r = self.as_bool(rv)?;
                return Ok(Value::Boolean(l || r));
            }
            _ => {}
        }

        if *lv == Value::Null || *rv == Value::Null {
            return Ok(Value::Boolean(false));
        }

        let result = match (lv, rv) {
            (Value::Integer(a), Value::Integer(b)) => self.cmp_ord(a, b, op),
            (Value::Real(a), Value::Real(b)) => self.cmp_partial(a, b, op),
            (Value::Integer(a), Value::Real(b)) => self.cmp_partial(&(*a as f64), b, op),
            (Value::Real(a), Value::Integer(b)) => self.cmp_partial(a, &(*b as f64), op),
            (Value::Text(a), Value::Text(b)) => self.cmp_ord(a, b, op),
            (Value::Boolean(a), Value::Boolean(b)) => self.cmp_ord(a, b, op),
            _ => return Err(DbError::Execution(format!("Cannot compare {lv} and {rv}"))),
        };
        Ok(Value::Boolean(result))
    }

    fn cmp_ord<T: Ord>(&self, a: &T, b: &T, op: BinaryOperator) -> bool {
        match op {
            BinaryOperator::Eq => a == b,
            BinaryOperator::NotEq => a != b,
            BinaryOperator::Lt => a < b,
            BinaryOperator::Gt => a > b,
            BinaryOperator::LtEq => a <= b,
            BinaryOperator::GtEq => a >= b,
            _ => false,
        }
    }

    fn cmp_partial<T: PartialOrd>(&self, a: &T, b: &T, op: BinaryOperator) -> bool {
        match op {
            BinaryOperator::Eq => a == b,
            BinaryOperator::NotEq => a != b,
            BinaryOperator::Lt => a < b,
            BinaryOperator::Gt => a > b,
            BinaryOperator::LtEq => a <= b,
            BinaryOperator::GtEq => a >= b,
            _ => false,
        }
    }

    fn as_bool(&self, v: &Value) -> Result<bool> {
        match v {
            Value::Boolean(b) => Ok(*b),
            _ => Err(DbError::Execution(format!("Expected boolean, got {v}"))),
        }
    }

    fn get_schema(&mut self, table_name: &str) -> Result<TableSchema> {
        Catalog::get_table(self.pager, table_name)?
            .ok_or_else(|| DbError::TableNotFound(table_name.into()))
    }

    fn update_table_root(&mut self, table_name: &str, new_root: u32) -> Result<()> {
        let mut schema = self.get_schema(table_name)?;
        let cat_root = self.pager.catalog_root_page;
        let key = table_name.to_uppercase().into_bytes();

        let mut tree = BTree::new(self.pager, cat_root);
        tree.delete(&key)?;
        self.pager.catalog_root_page = tree.root_page;

        schema.root_page = new_root;
        Catalog::create_table(self.pager, &schema)?;
        Ok(())
    }
}

fn compare_values(lv: &Value, rv: &Value) -> Result<bool> {
    match (lv, rv) {
        (Value::Integer(a), Value::Integer(b)) => Ok(a < b),
        (Value::Real(a), Value::Real(b)) => Ok(a < b),
        (Value::Integer(a), Value::Real(b)) => Ok((*a as f64) < *b),
        (Value::Real(a), Value::Integer(b)) => Ok(*a < (*b as f64)),
        (Value::Text(a), Value::Text(b)) => Ok(a < b),
        (Value::Boolean(a), Value::Boolean(b)) => Ok(a < b),
        _ => Err(DbError::Execution(format!("Cannot compare {lv} and {rv}"))),
    }
}

fn compare_sort_keys(
    a: &SortableRow,
    b: &SortableRow,
    order_by: &[OrderByItem],
    schema: &TableSchema,
    sel_cols: &[SelectItem],
) -> std::cmp::Ordering {
    for item in order_by {
        let mut val_a = None;
        let mut val_b = None;
        for (i, col_item) in sel_cols.iter().enumerate() {
            let matches = match col_item {
                SelectItem::AllColumns => false,
                SelectItem::Column { name, alias } => {
                    name == &item.column || alias.as_ref() == Some(&item.column)
                }
                SelectItem::Aggregate { alias, .. } => {
                    alias.as_ref() == Some(&item.column)
                }
            };
            if matches {
                val_a = Some(a.projected[i].clone());
                val_b = Some(b.projected[i].clone());
                break;
            }
        }

        let (v_a, v_b) = match (val_a, val_b) {
            (Some(va), Some(vb)) => (va, vb),
            _ => {
                let idx = schema.column_index(&item.column);
                if let Some(idx) = idx {
                    let va = a.original.values.get(idx).cloned().unwrap_or(Value::Null);
                    let vb = b.original.values.get(idx).cloned().unwrap_or(Value::Null);
                    (va, vb)
                } else {
                    (Value::Null, Value::Null)
                }
            }
        };

        if v_a == v_b {
            continue;
        }

        let is_less = compare_values(&v_a, &v_b).unwrap_or(false);
        let ord = if is_less {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Greater
        };

        if item.descending {
            return ord.reverse();
        } else {
            return ord;
        }
    }
    std::cmp::Ordering::Equal
}

fn like_match(s: &str, pattern: &str) -> bool {
    let s_chars: Vec<char> = s.chars().map(|c| c.to_ascii_lowercase()).collect();
    let p_chars: Vec<char> = pattern.chars().map(|c| c.to_ascii_lowercase()).collect();
    fn match_helper(s: &[char], p: &[char]) -> bool {
        if p.is_empty() {
            return s.is_empty();
        }
        if p[0] == '%' {
            return match_helper(s, &p[1..]) || (!s.is_empty() && match_helper(&s[1..], p));
        }
        if !s.is_empty() && (p[0] == '_' || p[0] == s[0]) {
            return match_helper(&s[1..], &p[1..]);
        }
        false
    }
    match_helper(&s_chars, &p_chars)
}

fn eval_aggregate(func: AggFunc, arg: &AggArg, group_rows: &[Row], schema: &TableSchema) -> Result<Value> {
    match func {
        AggFunc::Count => {
            match arg {
                AggArg::Wildcard => Ok(Value::Integer(group_rows.len() as i64)),
                AggArg::Column(col_name) => {
                    let col_idx = schema.column_index(col_name)
                        .ok_or_else(|| DbError::ColumnNotFound(col_name.clone()))?;
                    let mut count = 0;
                    for r in group_rows {
                        let val = r.values.get(col_idx).unwrap_or(&Value::Null);
                        if *val != Value::Null {
                            count += 1;
                        }
                    }
                    Ok(Value::Integer(count))
                }
            }
        }
        AggFunc::Sum | AggFunc::Avg => {
            let col_name = match arg {
                AggArg::Column(name) => name,
                AggArg::Wildcard => return Err(DbError::Execution("SUM/AVG require a column argument".into())),
            };
            let col_idx = schema.column_index(col_name)
                .ok_or_else(|| DbError::ColumnNotFound(col_name.clone()))?;
            let mut sum_int = 0i64;
            let mut sum_real = 0.0f64;
            let mut is_real = false;
            let mut count = 0;
            for r in group_rows {
                let val = r.values.get(col_idx).unwrap_or(&Value::Null);
                match val {
                    Value::Integer(v) => {
                        sum_int += v;
                        sum_real += *v as f64;
                        count += 1;
                    }
                    Value::Real(v) => {
                        sum_real += v;
                        is_real = true;
                        count += 1;
                    }
                    Value::Null => {}
                    _ => return Err(DbError::Execution(format!("Cannot sum/avg non-numeric value: {val}"))),
                }
            }
            if count == 0 {
                return Ok(Value::Null);
            }
            if func == AggFunc::Sum {
                if is_real {
                    Ok(Value::Real(sum_real))
                } else {
                    Ok(Value::Integer(sum_int))
                }
            } else {
                Ok(Value::Real(sum_real / count as f64))
            }
        }
        AggFunc::Min | AggFunc::Max => {
            let col_name = match arg {
                AggArg::Column(name) => name,
                AggArg::Wildcard => return Err(DbError::Execution("MIN/MAX require a column argument".into())),
            };
            let col_idx = schema.column_index(col_name)
                .ok_or_else(|| DbError::ColumnNotFound(col_name.clone()))?;
            let mut result: Option<Value> = None;
            for r in group_rows {
                let val = r.values.get(col_idx).unwrap_or(&Value::Null);
                if *val == Value::Null {
                    continue;
                }
                match result {
                    None => result = Some(val.clone()),
                    Some(ref current) => {
                        let is_less = compare_values(val, current)?;
                        if func == AggFunc::Min {
                            if is_less {
                                result = Some(val.clone());
                            }
                        } else {
                            if !is_less && val != current {
                                result = Some(val.clone());
                            }
                        }
                    }
                }
            }
            Ok(result.unwrap_or(Value::Null))
        }
    }
}
