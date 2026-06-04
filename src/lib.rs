pub mod catalog;
pub mod engine;
pub mod error;
pub mod sql;
pub mod storage;
pub mod types;

use crate::catalog::schema::Catalog;
use crate::engine::executor::{ExecutionResult, Executor};
use crate::error::Result;
use crate::sql::parser::Parser;
use crate::sql::tokenizer::Tokenizer;
use crate::storage::pager::Pager;
use crate::types::{DataType, Value, Row};
use crate::storage::btree::BTree;

/// High‑level database facade.
pub struct Database {
    pager: Pager,
}

impl Database {
    /// Open (or create) a database at the given file path.
    pub fn open(path: &str) -> Result<Self> {
        let mut pager = Pager::open(path)?;
        Catalog::initialize(&mut pager)?;
        pager.flush()?;
        Ok(Self { pager })
    }

    /// Execute a SQL string and return the result.
    pub fn execute_sql(&mut self, sql: &str) -> Result<ExecutionResult> {
        let tokens = Tokenizer::new(sql).tokenize()?;
        let stmt = Parser::new(tokens).parse()?;
        let mut executor = Executor::new(&mut self.pager);
        executor.execute(stmt)
    }

    /// List all table names.
    pub fn list_tables(&mut self) -> Result<Vec<String>> {
        Catalog::list_tables(&mut self.pager)
    }

    /// Get schema info for a table (formatted as a string).
    pub fn table_schema(&mut self, name: &str) -> Result<String> {
        let schema = Catalog::get_table(&mut self.pager, name)?
            .ok_or_else(|| crate::error::DbError::TableNotFound(name.into()))?;

        let mut out = format!("CREATE TABLE {} (\n", schema.name);
        for (i, col) in schema.columns.iter().enumerate() {
            out.push_str(&format!("  {} {}", col.name, col.data_type));
            if col.is_primary_key {
                out.push_str(" PRIMARY KEY");
                if col.is_autoincrement {
                    out.push_str(" AUTOINCREMENT");
                }
            }
            if !col.is_nullable && !col.is_primary_key {
                out.push_str(" NOT NULL");
            }
            if i < schema.columns.len() - 1 {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str(");");
        Ok(out)
    }

    /// Flush all changes to disk.
    pub fn flush(&mut self) -> Result<()> {
        self.pager.flush()
    }

    /// Import a CSV file into an existing table.
    pub fn import_csv(&mut self, table_name: &str, csv_path: &str) -> Result<usize> {
        use std::fs::File;
        use std::io::{BufRead, BufReader};
        
        let schema = Catalog::get_table(&mut self.pager, table_name)?
            .ok_or_else(|| crate::error::DbError::TableNotFound(table_name.into()))?;

        let file = File::open(csv_path)?;
        let reader = BufReader::new(file);
        let mut lines = reader.lines();

        // Read header line
        let header_line = match lines.next() {
            Some(line) => line?,
            None => return Err(crate::error::DbError::Execution("CSV file is empty".into())),
        };
        let csv_cols = parse_csv_line(&header_line);

        // Find column indices in schema
        let mut col_indices = Vec::new();
        for col_name in &csv_cols {
            let idx = schema.column_index(col_name)
                .ok_or_else(|| crate::error::DbError::ColumnNotFound(col_name.clone()))?;
            col_indices.push(idx);
        }

        let mut inserted = 0;
        
        let was_in_tx = self.pager.in_transaction;
        if !was_in_tx {
            self.pager.begin_transaction()?;
        }

        for line_res in lines {
            let line = line_res?;
            if line.trim().is_empty() { continue; }
            let fields = parse_csv_line(&line);
            if fields.len() != csv_cols.len() {
                if !was_in_tx {
                    let _ = self.pager.rollback_transaction();
                }
                return Err(crate::error::DbError::Execution(format!(
                    "CSV line field count mismatch: expected {}, got {}", csv_cols.len(), fields.len()
                )));
            }

            // Map fields to values
            let mut values = vec![Value::Null; schema.columns.len()];
            for (i, &schema_idx) in col_indices.iter().enumerate() {
                let field_str = &fields[i];
                if field_str.to_uppercase() == "NULL" || field_str.is_empty() {
                    values[schema_idx] = Value::Null;
                } else {
                    let col = &schema.columns[schema_idx];
                    let val = match col.data_type {
                        DataType::Integer => {
                            let v: i64 = field_str.parse().map_err(|_| {
                                crate::error::DbError::Execution(format!("Invalid integer: '{field_str}'"))
                            })?;
                            Value::Integer(v)
                        }
                        DataType::Real => {
                            let v: f64 = field_str.parse().map_err(|_| {
                                crate::error::DbError::Execution(format!("Invalid real: '{field_str}'"))
                            })?;
                            Value::Real(v)
                        }
                        DataType::Text => Value::Text(field_str.clone()),
                        DataType::Boolean => {
                            let v = match field_str.to_uppercase().as_str() {
                                "TRUE" | "1" | "T" => true,
                                "FALSE" | "0" | "F" => false,
                                _ => return Err(crate::error::DbError::Execution(format!("Invalid boolean: '{field_str}'"))),
                            };
                            Value::Boolean(v)
                        }
                    };
                    values[schema_idx] = val;
                }
            }

            // Auto-increment check
            let mut updated_schema = schema.clone();
            let mut schema_changed = false;
            if let Some(pk_idx) = updated_schema.primary_key_index() {
                if updated_schema.columns[pk_idx].is_autoincrement && values[pk_idx] == Value::Null {
                    let next_val = if updated_schema.auto_increment_next == 0 { 1 } else { updated_schema.auto_increment_next };
                    values[pk_idx] = Value::Integer(next_val as i64);
                    updated_schema.auto_increment_next = next_val + 1;
                    schema_changed = true;
                }
            }

            // Check non-nullable
            for (i, col) in updated_schema.columns.iter().enumerate() {
                if !col.is_nullable && values[i] == Value::Null {
                    if !was_in_tx {
                        let _ = self.pager.rollback_transaction();
                    }
                    return Err(crate::error::DbError::Execution(format!(
                        "Column '{}' cannot be NULL", col.name
                    )));
                }
            }

            // Insert to tree
            let row = Row::new(values);
            let row_bytes = row.serialize();
            let key = if let Some(pk_idx) = updated_schema.primary_key_index() {
                row.values[pk_idx].serialize()
            } else {
                row.serialize()
            };

            let mut tree = BTree::new(&mut self.pager, updated_schema.root_page);
            tree.insert(key, row_bytes)?;
            let new_root = tree.root_page;

            if new_root != updated_schema.root_page {
                updated_schema.root_page = new_root;
                schema_changed = true;
            }

            if schema_changed {
                Catalog::update_table(&mut self.pager, &updated_schema)?;
            }

            inserted += 1;
        }

        if !was_in_tx {
            self.pager.commit_transaction()?;
        }

        Ok(inserted)
    }

    /// Export a table's data to a CSV file.
    pub fn export_csv(&mut self, table_name: &str, csv_path: &str) -> Result<usize> {
        use std::fs::File;
        use std::io::Write;

        let schema = Catalog::get_table(&mut self.pager, table_name)?
            .ok_or_else(|| crate::error::DbError::TableNotFound(table_name.into()))?;

        let mut file = File::create(csv_path)?;

        // Write header
        let header: Vec<String> = schema.columns.iter().map(|c| c.name.clone()).collect();
        file.write_all(header.join(",").as_bytes())?;
        file.write_all(b"\n")?;

        let mut tree = BTree::new(&mut self.pager, schema.root_page);
        let entries = tree.scan()?;

        let mut count = 0;
        for (_, row_bytes) in entries {
            let row = Row::deserialize(&row_bytes)?;
            let mut formatted_vals = Vec::new();
            for val in row.values {
                match val {
                    Value::Null => formatted_vals.push("".to_string()),
                    Value::Integer(i) => formatted_vals.push(i.to_string()),
                    Value::Real(r) => formatted_vals.push(r.to_string()),
                    Value::Boolean(b) => formatted_vals.push(b.to_string()),
                    Value::Text(s) => {
                        let escaped = s.replace("\"", "\"\"");
                        formatted_vals.push(format!("\"{escaped}\""));
                    }
                }
            }
            file.write_all(formatted_vals.join(",").as_bytes())?;
            file.write_all(b"\n")?;
            count += 1;
        }

        Ok(count)
    }

    /// Dump a table schema and all insert statements.
    pub fn dump_table(&mut self, table_name: &str) -> Result<String> {
        let schema = Catalog::get_table(&mut self.pager, table_name)?
            .ok_or_else(|| crate::error::DbError::TableNotFound(table_name.into()))?;

        let mut out = self.table_schema(table_name)?;
        out.push('\n');

        let mut tree = BTree::new(&mut self.pager, schema.root_page);
        let entries = tree.scan()?;

        for (_, row_bytes) in entries {
            let row = Row::deserialize(&row_bytes)?;
            let cols: Vec<String> = schema.columns.iter().map(|c| c.name.clone()).collect();
            let mut vals = Vec::new();
            for val in row.values {
                match val {
                    Value::Null => vals.push("NULL".to_string()),
                    Value::Integer(i) => vals.push(i.to_string()),
                    Value::Real(r) => vals.push(r.to_string()),
                    Value::Boolean(b) => vals.push(b.to_string().to_uppercase()),
                    Value::Text(s) => {
                        let escaped = s.replace("'", "''");
                        vals.push(format!("'{escaped}'"));
                    }
                }
            }
            out.push_str(&format!(
                "INSERT INTO {} ({}) VALUES ({});\n",
                table_name,
                cols.join(", "),
                vals.join(", ")
            ));
        }

        Ok(out)
    }

    /// Get total row count of a table.
    pub fn row_count(&mut self, table_name: &str) -> Result<usize> {
        let schema = Catalog::get_table(&mut self.pager, table_name)?
            .ok_or_else(|| crate::error::DbError::TableNotFound(table_name.into()))?;
        let mut tree = BTree::new(&mut self.pager, schema.root_page);
        let entries = tree.scan()?;
        Ok(entries.len())
    }
}

fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            if in_quotes && i + 1 < chars.len() && chars[i+1] == '"' {
                current.push('"');
                i += 1;
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == ',' && !in_quotes {
            fields.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(c);
        }
        i += 1;
    }
    fields.push(current.trim().to_string());
    fields
}
