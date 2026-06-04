# MiniDB

MiniDB is a small SQLite-like database engine written from scratch in Rust. It includes a SQL tokenizer and parser, a query execution layer, a page-based storage engine, and a B-Tree-backed table format persisted in a local `.db` file.

## What it does

- Executes core SQL statements including `CREATE TABLE`, `ALTER TABLE`, `DROP TABLE`, `INSERT`, `SELECT`, `UPDATE`, and `DELETE`
- Supports transactions with `BEGIN`, `COMMIT`, and `ROLLBACK`
- Stores data in fixed-size pages with a custom pager and rollback journal
- Organizes table and catalog records in a B-Tree structure
- Provides an interactive REPL with useful meta-commands for inspecting and moving data

## Current feature set

- Table creation with typed columns and primary key support
- Auto-increment primary keys
- Filtering with expressions such as `LIKE`, `IN`, `BETWEEN`, and `IS NULL`
- `GROUP BY`, `HAVING`, aggregate functions, `DISTINCT`, `ORDER BY`, `LIMIT`, and `OFFSET`
- CSV import and export helpers
- Schema inspection, table listing, dump output, and row counting from the REPL

## Running the project

```bash
cargo run
```

To open a specific database file:

```bash
cargo run -- my_data.db
```

Run the test suite with:

```bash
cargo test
```

## REPL example

```sql
CREATE TABLE users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    email TEXT
);

INSERT INTO users (name, email)
VALUES ('Alice', 'alice@example.com'), ('Bob', 'bob@example.com');

SELECT id, name FROM users ORDER BY id;
```

Useful meta-commands:

- `.help`
- `.tables`
- `.schema <table>`
- `.dump [table]`
- `.count <table>`
- `.import <csv> <table>`
- `.export <table> <csv>`

## Project structure

- `src/sql/`: tokenizer, parser, and AST definitions
- `src/engine/`: statement execution and query processing
- `src/storage/`: pager, page format, and B-Tree implementation
- `src/catalog/`: table metadata and schema catalog
- `tests/advanced_tests.rs`: higher-level SQL behavior tests

## Design notes

The project is meant to be educational as well as functional. If you want the deeper storage and execution walkthrough, see:

- [system_design.md](system_design.md)
- [system_design.html](system_design.html)
