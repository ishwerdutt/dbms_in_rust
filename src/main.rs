use std::env;

use mini_db::engine::executor::ExecutionResult;
use mini_db::Database;
use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const BANNER: &str = r#"
  ╔══════════════════════════════════════════════════════╗
  ║            ___  ___  _         _  ____   ____        ║
  ║           |   \/   |(_) _ __  (_)|  _ \ | __ )       ║
  ║           | |\  /| || || '_ \ | || | | ||  _ \       ║
  ║           | | \/ | || || | | || || |_| || |_) |      ║
  ║           |_|    |_||_||_| |_||_||____/ |____/       ║
  ║                                                      ║
  ║        A Mini SQLite-like Database in Rust            ║
  ╚══════════════════════════════════════════════════════╝
"#;

fn main() {
    let db_path = env::args().nth(1).unwrap_or_else(|| "mini.db".into());

    println!("{BANNER}");
    println!("  Version {VERSION}");
    println!("  Database: {db_path}");
    println!("  Type .help for usage information.\n");

    let mut db = match Database::open(&db_path) {
        Ok(db) => db,
        Err(e) => {
            eprintln!("Error opening database: {e}");
            std::process::exit(1);
        }
    };

    let mut rl = DefaultEditor::new().expect("Failed to initialize readline");
    let mut sql_buffer = String::new();

    loop {
        let prompt = if sql_buffer.is_empty() { "minidb> " } else { "   ... " };
        match rl.readline(prompt) {
            Ok(line) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    if !sql_buffer.is_empty() {
                        sql_buffer.push('\n');
                        sql_buffer.push_str(&line);
                    }
                    continue;
                }

                if trimmed.starts_with('.') && sql_buffer.is_empty() {
                    let _ = rl.add_history_entry(trimmed);
                    if trimmed.starts_with(".open") {
                        let parts: Vec<&str> = trimmed.split_whitespace().collect();
                        if parts.len() < 2 {
                            eprintln!("Usage: .open <database_path>");
                            continue;
                        }
                        let new_path = parts[1];
                        match Database::open(new_path) {
                            Ok(new_db) => {
                                db = new_db;
                                println!("  Database opened: {new_path}");
                            }
                            Err(e) => eprintln!("Error: {e}"),
                        }
                    } else {
                        handle_meta_command(trimmed, &mut db);
                    }
                } else {
                    if !sql_buffer.is_empty() {
                        sql_buffer.push('\n');
                    }
                    sql_buffer.push_str(&line);

                    let normalized = sql_buffer.trim();
                    if normalized.ends_with(';') {
                        let _ = rl.add_history_entry(&sql_buffer);
                        handle_sql(&sql_buffer, &mut db);
                        sql_buffer.clear();
                    }
                }
            }
            Err(ReadlineError::Interrupted | ReadlineError::Eof) => {
                println!("Goodbye!");
                break;
            }
            Err(err) => {
                eprintln!("Error: {err}");
                break;
            }
        }
    }
}

fn handle_meta_command(input: &str, db: &mut Database) {
    let parts: Vec<&str> = input.split_whitespace().collect();
    match parts[0] {
        ".exit" | ".quit" => {
            println!("Goodbye!");
            std::process::exit(0);
        }
        ".help" => {
            println!("  Meta-commands:");
            println!("    .open <file>      Open/create a database file");
            println!("    .tables           List all tables");
            println!("    .schema <tbl>     Show CREATE TABLE for <tbl>");
            println!("    .import <csv> <t> Import CSV file <csv> into table <t>");
            println!("    .export <t> <csv> Export table <t> to CSV file <csv>");
            println!("    .dump [tbl]       Dump table schema and inserts (all if omitted)");
            println!("    .count <tbl>      Get quick row count for <tbl>");
            println!("    .exit             Exit the REPL");
            println!("    .help             Show this help\n");
            println!("  SQL commands:");
            println!("    CREATE TABLE, DROP TABLE, ALTER TABLE, INSERT, SELECT, UPDATE, DELETE");
            println!("    BEGIN, COMMIT, ROLLBACK");
            println!("    End SQL statements with a semicolon (;)\n");
        }
        ".tables" => match db.list_tables() {
            Ok(tables) => {
                if tables.is_empty() {
                    println!("  (no tables)");
                } else {
                    for t in tables {
                        println!("  {t}");
                    }
                }
            }
            Err(e) => eprintln!("Error: {e}"),
        },
        ".schema" => {
            if parts.len() < 2 {
                eprintln!("Usage: .schema <table_name>");
                return;
            }
            match db.table_schema(parts[1]) {
                Ok(schema) => println!("{schema}"),
                Err(e) => eprintln!("Error: {e}"),
            }
        }
        ".import" => {
            if parts.len() < 3 {
                eprintln!("Usage: .import <csv_file> <table_name>");
                return;
            }
            match db.import_csv(parts[2], parts[1]) {
                Ok(count) => println!("  {count} row(s) imported."),
                Err(e) => eprintln!("Error: {e}"),
            }
        }
        ".export" => {
            if parts.len() < 3 {
                eprintln!("Usage: .export <table_name> <csv_file>");
                return;
            }
            match db.export_csv(parts[1], parts[2]) {
                Ok(count) => println!("  {count} row(s) exported."),
                Err(e) => eprintln!("Error: {e}"),
            }
        }
        ".dump" => {
            if parts.len() >= 2 {
                match db.dump_table(parts[1]) {
                    Ok(dump) => println!("{dump}"),
                    Err(e) => eprintln!("Error: {e}"),
                }
            } else {
                match db.list_tables() {
                    Ok(tables) => {
                        for t in tables {
                            match db.dump_table(&t) {
                                Ok(dump) => println!("{dump}"),
                                Err(e) => eprintln!("Error dumping table {t}: {e}"),
                            }
                        }
                    }
                    Err(e) => eprintln!("Error: {e}"),
                }
            }
        }
        ".count" => {
            if parts.len() < 2 {
                eprintln!("Usage: .count <table_name>");
                return;
            }
            match db.row_count(parts[1]) {
                Ok(count) => println!("  {count} row(s) in '{}'", parts[1]),
                Err(e) => eprintln!("Error: {e}"),
            }
        }
        _ => eprintln!("Unknown command: {}. Type .help", parts[0]),
    }
}

fn handle_sql(input: &str, db: &mut Database) {
    match db.execute_sql(input) {
        Ok(result) => display_result(result),
        Err(e) => eprintln!("Error: {e}"),
    }
}

fn display_result(result: ExecutionResult) {
    match result {
        ExecutionResult::Created { table_name } => {
            println!("  Table '{table_name}' created.");
        }
        ExecutionResult::Inserted { count } => {
            println!("  {count} row(s) inserted.");
        }
        ExecutionResult::Updated { count } => {
            println!("  {count} row(s) updated.");
        }
        ExecutionResult::Deleted { count } => {
            println!("  {count} row(s) deleted.");
        }
        ExecutionResult::Dropped { table_name } => {
            println!("  Table '{table_name}' dropped.");
        }
        ExecutionResult::Altered { table_name } => {
            println!("  Table '{table_name}' altered.");
        }
        ExecutionResult::Executed => {
            println!("  Statement executed.");
        }
        ExecutionResult::Selected { columns, rows } => {
            if rows.is_empty() {
                println!("  (0 rows)");
                return;
            }

            // Calculate column widths
            let mut widths: Vec<usize> = columns.iter().map(|c| c.len()).collect();
            for row in &rows {
                for (i, val) in row.iter().enumerate() {
                    let len = format!("{val}").len();
                    if len > widths[i] {
                        widths[i] = len;
                    }
                }
            }

            // Print header
            let sep: String = widths.iter().map(|w| "─".repeat(w + 2)).collect::<Vec<_>>().join("┼");
            let header: String = columns.iter().enumerate()
                .map(|(i, c)| format!(" {:<width$} ", c, width = widths[i]))
                .collect::<Vec<_>>()
                .join("│");

            println!("┌{}┐", widths.iter().map(|w| "─".repeat(w + 2)).collect::<Vec<_>>().join("┬"));
            println!("│{header}│");
            println!("├{sep}┤");

            // Print rows
            for row in &rows {
                let line: String = row.iter().enumerate()
                    .map(|(i, v)| format!(" {:<width$} ", format!("{v}"), width = widths[i]))
                    .collect::<Vec<_>>()
                    .join("│");
                println!("│{line}│");
            }

            println!("└{}┘", widths.iter().map(|w| "─".repeat(w + 2)).collect::<Vec<_>>().join("┴"));
            println!("  ({} row{})", rows.len(), if rows.len() == 1 { "" } else { "s" });
        }
    }
}
