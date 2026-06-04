use mini_db::engine::executor::ExecutionResult;
use mini_db::types::Value;
use mini_db::Database;
use std::fs;

fn temp_db_path(name: &str) -> String {
    let dir = std::env::current_dir().unwrap().join("test_data");
    fs::create_dir_all(&dir).unwrap();
    dir.join(name).to_string_lossy().into_owned()
}

#[test]
fn test_autoincrement_and_filtering() {
    let path = temp_db_path("test_filtering.db");
    let _ = fs::remove_file(&path);

    let mut db = Database::open(&path).unwrap();

    // 1. Create table with AUTOINCREMENT
    db.execute_sql("CREATE TABLE products (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, stock INTEGER, rating REAL);").unwrap();

    // 2. Insert with explicit and implicit values
    db.execute_sql("INSERT INTO products (name, stock, rating) VALUES ('Apple iPad', 10, 4.8);").unwrap();
    db.execute_sql("INSERT INTO products (name, stock, rating) VALUES ('Samsung Galaxy', 15, 4.5);").unwrap();
    db.execute_sql("INSERT INTO products (name, stock, rating) VALUES ('Apple iPhone', 8, 4.9);").unwrap();
    db.execute_sql("INSERT INTO products (name, stock, rating) VALUES ('Google Pixel', NULL, 4.2);").unwrap();

    // 3. Test LIKE wildcard
    let res = db.execute_sql("SELECT name FROM products WHERE name LIKE 'Apple%';").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0], Value::Text("Apple iPad".into()));
        assert_eq!(rows[1][0], Value::Text("Apple iPhone".into()));
    } else {
        panic!("Expected Selected result");
    }

    // 4. Test BETWEEN operator
    let res = db.execute_sql("SELECT name FROM products WHERE stock BETWEEN 9 AND 16;").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows.len(), 2); // iPad (10) and Galaxy (15)
    } else {
        panic!("Expected Selected result");
    }

    // 5. Test IN operator
    let res = db.execute_sql("SELECT name FROM products WHERE stock IN (8, 15);").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows.len(), 2); // Galaxy and iPhone
    } else {
        panic!("Expected Selected result");
    }

    // 6. Test IS NULL
    let res = db.execute_sql("SELECT name FROM products WHERE stock IS NULL;").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], Value::Text("Google Pixel".into()));
    } else {
        panic!("Expected Selected result");
    }

    let _ = fs::remove_file(&path);
}

#[test]
fn test_aggregates_group_by_having() {
    let path = temp_db_path("test_aggregates.db");
    let _ = fs::remove_file(&path);

    let mut db = Database::open(&path).unwrap();

    db.execute_sql("CREATE TABLE orders (id INTEGER PRIMARY KEY AUTOINCREMENT, category TEXT, amount REAL);").unwrap();
    db.execute_sql("INSERT INTO orders (category, amount) VALUES ('Tech', 1200.0), ('Tech', 800.0), ('Home', 150.0), ('Tech', 500.0), ('Home', 250.0);").unwrap();

    // Group By and aggregations
    let res = db.execute_sql("SELECT category, COUNT(*), SUM(amount), AVG(amount) FROM orders GROUP BY category;").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows.len(), 2);
        // Find category "Tech" index
        let tech_row = rows.iter().find(|r| r[0] == Value::Text("Tech".into())).unwrap();
        assert_eq!(tech_row[1], Value::Integer(3)); // 3 rows
        assert_eq!(tech_row[2], Value::Real(2500.0)); // sum: 1200 + 800 + 500
        assert_eq!(tech_row[3], Value::Real(2500.0 / 3.0)); // avg

        let home_row = rows.iter().find(|r| r[0] == Value::Text("Home".into())).unwrap();
        assert_eq!(home_row[1], Value::Integer(2));
        assert_eq!(home_row[2], Value::Real(400.0));
    } else {
        panic!("Expected Selected result");
    }

    // HAVING clause filtering
    let res = db.execute_sql("SELECT category FROM orders GROUP BY category HAVING COUNT(*) > 2;").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], Value::Text("Tech".into()));
    } else {
        panic!("Expected Selected result");
    }

    let _ = fs::remove_file(&path);
}

#[test]
fn test_distinct_orderby_limit() {
    let path = temp_db_path("test_sorting.db");
    let _ = fs::remove_file(&path);

    let mut db = Database::open(&path).unwrap();

    db.execute_sql("CREATE TABLE data (val INTEGER);").unwrap();
    db.execute_sql("INSERT INTO data VALUES (10), (20), (10), (30), (20);").unwrap();

    // DISTINCT
    let res = db.execute_sql("SELECT DISTINCT val FROM data ORDER BY val ASC;").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0][0], Value::Integer(10));
        assert_eq!(rows[1][0], Value::Integer(20));
        assert_eq!(rows[2][0], Value::Integer(30));
    } else {
        panic!("Expected Selected result");
    }

    // LIMIT & OFFSET
    let res = db.execute_sql("SELECT DISTINCT val FROM data ORDER BY val DESC LIMIT 2 OFFSET 1;").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0], Value::Integer(20)); // After 30
        assert_eq!(rows[1][0], Value::Integer(10)); // Next
    } else {
        panic!("Expected Selected result");
    }

    let _ = fs::remove_file(&path);
}

#[test]
fn test_rollback_journal_transactions() {
    let path = temp_db_path("test_tx.db");
    let _ = fs::remove_file(&path);

    let mut db = Database::open(&path).unwrap();

    db.execute_sql("CREATE TABLE users (name TEXT PRIMARY KEY);").unwrap();

    // 1. Transaction that gets rolled back
    db.execute_sql("BEGIN;").unwrap();
    db.execute_sql("INSERT INTO users VALUES ('Alice');").unwrap();
    db.execute_sql("INSERT INTO users VALUES ('Bob');").unwrap();

    let res = db.execute_sql("SELECT COUNT(*) FROM users;").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows[0][0], Value::Integer(2));
    }

    db.execute_sql("ROLLBACK;").unwrap();

    let res = db.execute_sql("SELECT COUNT(*) FROM users;").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows[0][0], Value::Integer(0)); // Rolled back!
    }

    // 2. Transaction that commits
    db.execute_sql("BEGIN;").unwrap();
    db.execute_sql("INSERT INTO users VALUES ('Alice');").unwrap();
    db.execute_sql("INSERT INTO users VALUES ('Bob');").unwrap();
    db.execute_sql("COMMIT;").unwrap();

    let res = db.execute_sql("SELECT COUNT(*) FROM users;").unwrap();
    if let ExecutionResult::Selected { rows, .. } = res {
        assert_eq!(rows[0][0], Value::Integer(2)); // Commended!
    }

    let _ = fs::remove_file(&path);
}

#[test]
fn test_alter_and_drop_table() {
    let path = temp_db_path("test_ddl.db");
    let _ = fs::remove_file(&path);

    let mut db = Database::open(&path).unwrap();

    db.execute_sql("CREATE TABLE old_table (id INTEGER PRIMARY KEY);").unwrap();
    db.execute_sql("INSERT INTO old_table VALUES (100);").unwrap();

    // 1. Rename table
    db.execute_sql("ALTER TABLE old_table RENAME TO new_table;").unwrap();
    assert!(db.execute_sql("SELECT * FROM old_table;").is_err()); // Old table shouldn't exist

    // 2. Add column
    db.execute_sql("ALTER TABLE new_table ADD COLUMN description TEXT;").unwrap();
    let res = db.execute_sql("SELECT * FROM new_table;").unwrap();
    if let ExecutionResult::Selected { columns, rows, .. } = res {
        assert_eq!(columns, vec!["id", "description"]);
        assert_eq!(rows[0][0], Value::Integer(100));
        assert_eq!(rows[0][1], Value::Null); // Default value for added column is Null
    }

    // 3. Rename column
    db.execute_sql("ALTER TABLE new_table RENAME COLUMN description TO desc;").unwrap();
    let res = db.execute_sql("SELECT * FROM new_table;").unwrap();
    if let ExecutionResult::Selected { columns, .. } = res {
        assert_eq!(columns, vec!["id", "desc"]);
    }

    // 4. Drop table
    db.execute_sql("DROP TABLE new_table;").unwrap();
    assert!(db.execute_sql("SELECT * FROM new_table;").is_err());

    let _ = fs::remove_file(&path);
}

#[test]
fn test_csv_import_export_utilities() {
    let path = temp_db_path("test_csv.db");
    let csv_path = temp_db_path("test_export.csv");
    let _ = fs::remove_file(&path);
    let _ = fs::remove_file(&csv_path);

    let mut db = Database::open(&path).unwrap();

    db.execute_sql("CREATE TABLE clients (id INTEGER PRIMARY KEY, name TEXT, email TEXT);").unwrap();
    db.execute_sql("INSERT INTO clients VALUES (1, 'Alice', 'alice@mail.com'), (2, 'Bob', 'bob@mail.com');").unwrap();

    // 1. Export
    let exported = db.export_csv("clients", &csv_path).unwrap();
    assert_eq!(exported, 2);

    // Verify CSV content
    let content = fs::read_to_string(&csv_path).unwrap();
    assert!(content.contains("id,name,email"));
    assert!(content.contains("1,\"Alice\",\"alice@mail.com\""));

    // 2. Clear table and import back
    db.execute_sql("DELETE FROM clients;").unwrap();
    assert_eq!(db.row_count("clients").unwrap(), 0);

    let imported = db.import_csv("clients", &csv_path).unwrap();
    assert_eq!(imported, 2);
    assert_eq!(db.row_count("clients").unwrap(), 2);

    let _ = fs::remove_file(&path);
    let _ = fs::remove_file(&csv_path);
}
