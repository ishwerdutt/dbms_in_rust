use crate::error::{DbError, Result};
use crate::storage::btree::BTree;
use crate::storage::page::Page;
use crate::storage::pager::Pager;
use crate::types::{Column, DataType};

/// Schema information for a single table.
#[derive(Debug, Clone)]
pub struct TableSchema {
    pub name: String,
    pub columns: Vec<Column>,
    /// The B‑Tree root page for this table's data.
    pub root_page: u32,
    /// Next auto‑increment value (0 means no autoincrement).
    pub auto_increment_next: u64,
}

impl TableSchema {
    /// Serialize to bytes for storage in the catalog B‑Tree.
    pub fn serialize(&self) -> Vec<u8> {
        let mut buf = Vec::new();

        // table name
        let name_bytes = self.name.as_bytes();
        buf.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        buf.extend_from_slice(name_bytes);

        // root page
        buf.extend_from_slice(&self.root_page.to_le_bytes());

        // auto_increment_next
        buf.extend_from_slice(&self.auto_increment_next.to_le_bytes());

        // columns
        buf.extend_from_slice(&(self.columns.len() as u16).to_le_bytes());
        for col in &self.columns {
            let col_name = col.name.as_bytes();
            buf.extend_from_slice(&(col_name.len() as u16).to_le_bytes());
            buf.extend_from_slice(col_name);
            buf.push(col.data_type.type_tag());
            buf.push(if col.is_primary_key { 1 } else { 0 });
            buf.push(if col.is_nullable { 1 } else { 0 });
            buf.push(if col.is_autoincrement { 1 } else { 0 });
        }

        buf
    }

    /// Deserialize from bytes, with backward-compatibility for older schema formats.
    pub fn deserialize(data: &[u8]) -> Result<Self> {
        let mut off = 0;

        // table name
        if off + 2 > data.len() { return Err(DbError::Storage("Schema data too short".into())); }
        let name_len = u16::from_le_bytes(data[off..off + 2].try_into().unwrap()) as usize;
        off += 2;
        if off + name_len > data.len() { return Err(DbError::Storage("Schema data too short".into())); }
        let name = String::from_utf8(data[off..off + name_len].to_vec())
            .map_err(|e| DbError::Storage(format!("Invalid table name: {e}")))?;
        off += name_len;

        // root page
        if off + 4 > data.len() { return Err(DbError::Storage("Schema data too short".into())); }
        let root_page = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
        off += 4;

        let start_off = off;
        match Self::deserialize_new_format(data, &name, root_page, start_off) {
            Ok(schema) => Ok(schema),
            Err(_) => Self::deserialize_old_format(data, &name, root_page, start_off),
        }
    }

    fn deserialize_new_format(data: &[u8], name: &str, root_page: u32, mut off: usize) -> Result<Self> {
        if off + 8 + 2 > data.len() {
            return Err(DbError::Storage("Too short for new format".into()));
        }
        let auto_increment_next = u64::from_le_bytes(data[off..off + 8].try_into().unwrap());
        off += 8;
        let num_cols = u16::from_le_bytes(data[off..off + 2].try_into().unwrap()) as usize;
        off += 2;

        let mut columns = Vec::with_capacity(num_cols);
        for _ in 0..num_cols {
            if off + 2 > data.len() { return Err(DbError::Storage("Truncated column".into())); }
            let col_name_len = u16::from_le_bytes(data[off..off + 2].try_into().unwrap()) as usize;
            off += 2;
            if off + col_name_len + 4 > data.len() { return Err(DbError::Storage("Truncated column name/flags".into())); }
            let col_name = String::from_utf8(data[off..off + col_name_len].to_vec())
                .map_err(|e| DbError::Storage(format!("Invalid column name: {e}")))?;
            off += col_name_len;

            let data_type = match data[off] {
                1 => DataType::Integer,
                2 => DataType::Real,
                3 => DataType::Text,
                4 => DataType::Boolean,
                t => return Err(DbError::Storage(format!("Unknown type tag: {t}"))),
            };
            off += 1;
            let is_primary_key = data[off] != 0;
            off += 1;
            let is_nullable = data[off] != 0;
            off += 1;
            let is_autoincrement = data[off] != 0;
            off += 1;

            columns.push(Column { name: col_name, data_type, is_primary_key, is_nullable, is_autoincrement });
        }

        if off != data.len() {
            return Err(DbError::Storage("Trailing bytes in new format".into()));
        }

        Ok(TableSchema {
            name: name.to_string(),
            columns,
            root_page,
            auto_increment_next,
        })
    }

    fn deserialize_old_format(data: &[u8], name: &str, root_page: u32, mut off: usize) -> Result<Self> {
        if off + 2 > data.len() {
            return Err(DbError::Storage("Too short for old format".into()));
        }
        let num_cols = u16::from_le_bytes(data[off..off + 2].try_into().unwrap()) as usize;
        off += 2;

        let mut columns = Vec::with_capacity(num_cols);
        for _ in 0..num_cols {
            if off + 2 > data.len() { return Err(DbError::Storage("Truncated column".into())); }
            let col_name_len = u16::from_le_bytes(data[off..off + 2].try_into().unwrap()) as usize;
            off += 2;
            if off + col_name_len + 3 > data.len() { return Err(DbError::Storage("Truncated column name/flags".into())); }
            let col_name = String::from_utf8(data[off..off + col_name_len].to_vec())
                .map_err(|e| DbError::Storage(format!("Invalid column name: {e}")))?;
            off += col_name_len;

            let data_type = match data[off] {
                1 => DataType::Integer,
                2 => DataType::Real,
                3 => DataType::Text,
                4 => DataType::Boolean,
                t => return Err(DbError::Storage(format!("Unknown type tag: {t}"))),
            };
            off += 1;
            let is_primary_key = data[off] != 0;
            off += 1;
            let is_nullable = data[off] != 0;
            off += 1;

            columns.push(Column {
                name: col_name,
                data_type,
                is_primary_key,
                is_nullable,
                is_autoincrement: false,
            });
        }

        if off != data.len() {
            return Err(DbError::Storage("Trailing bytes in old format".into()));
        }

        Ok(TableSchema {
            name: name.to_string(),
            columns,
            root_page,
            auto_increment_next: 0,
        })
    }

    /// Find the index of the primary key column, if any.
    pub fn primary_key_index(&self) -> Option<usize> {
        self.columns.iter().position(|c| c.is_primary_key)
    }

    /// Find a column index by name (case‐insensitive).
    pub fn column_index(&self, name: &str) -> Option<usize> {
        let upper = name.to_uppercase();
        self.columns.iter().position(|c| c.name.to_uppercase() == upper)
    }

    /// Check if the primary key column has AUTOINCREMENT.
    pub fn has_autoincrement(&self) -> bool {
        self.columns.iter().any(|c| c.is_primary_key && c.is_autoincrement)
    }
}

/// The catalog manages table schemas. Backed by a B‑Tree stored in the database file.
pub struct Catalog;

impl Catalog {
    /// Ensure the catalog root page exists. Call once on database open.
    pub fn initialize(pager: &mut Pager) -> Result<()> {
        if pager.catalog_root_page == 0 {
            let page_num = pager.allocate_page();
            let page = pager.get_page_mut(page_num)?;
            *page = Page::new_leaf();
            pager.catalog_root_page = page_num;
        }
        Ok(())
    }

    /// Store a new table schema.
    pub fn create_table(pager: &mut Pager, schema: &TableSchema) -> Result<()> {
        if Self::get_table(pager, &schema.name)?.is_some() {
            return Err(DbError::DuplicateTable(schema.name.clone()));
        }

        let root = pager.catalog_root_page;
        let key = schema.name.to_uppercase().into_bytes();
        let value = schema.serialize();

        let mut tree = BTree::new(pager, root);
        tree.insert(key, value)?;
        let new_root = tree.root_page;
        pager.catalog_root_page = new_root;
        Ok(())
    }

    /// Look up a table schema by name.
    pub fn get_table(pager: &mut Pager, name: &str) -> Result<Option<TableSchema>> {
        let root = pager.catalog_root_page;
        let key = name.to_uppercase().into_bytes();
        let mut tree = BTree::new(pager, root);
        match tree.find(&key)? {
            Some(data) => Ok(Some(TableSchema::deserialize(&data)?)),
            None => Ok(None),
        }
    }

    /// Update an existing table schema (e.g. after ALTER TABLE or autoincrement bump).
    pub fn update_table(pager: &mut Pager, schema: &TableSchema) -> Result<()> {
        let root = pager.catalog_root_page;
        let key = schema.name.to_uppercase().into_bytes();

        let mut tree = BTree::new(pager, root);
        tree.delete(&key)?;
        let new_root = tree.root_page;
        pager.catalog_root_page = new_root;

        let value = schema.serialize();
        let mut tree = BTree::new(pager, pager.catalog_root_page);
        tree.insert(key, value)?;
        pager.catalog_root_page = tree.root_page;
        Ok(())
    }

    /// Drop a table from the catalog.
    pub fn drop_table(pager: &mut Pager, name: &str) -> Result<bool> {
        let root = pager.catalog_root_page;
        let key = name.to_uppercase().into_bytes();
        let mut tree = BTree::new(pager, root);
        let deleted = tree.delete(&key)?;
        pager.catalog_root_page = tree.root_page;
        Ok(deleted)
    }

    /// List all table names.
    pub fn list_tables(pager: &mut Pager) -> Result<Vec<String>> {
        let root = pager.catalog_root_page;
        let mut tree = BTree::new(pager, root);
        let entries = tree.scan()?;
        let mut names = Vec::new();
        for (_, v) in entries {
            let schema = TableSchema::deserialize(&v)?;
            names.push(schema.name);
        }
        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::current_dir().unwrap().join("test_data");
        fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    #[test]
    fn schema_roundtrip_with_autoincrement() {
        let schema = TableSchema {
            name: "users".into(),
            columns: vec![
                Column { name: "id".into(), data_type: DataType::Integer, is_primary_key: true, is_nullable: false, is_autoincrement: true },
                Column { name: "name".into(), data_type: DataType::Text, is_primary_key: false, is_nullable: false, is_autoincrement: false },
            ],
            root_page: 42,
            auto_increment_next: 100,
        };
        let bytes = schema.serialize();
        let decoded = TableSchema::deserialize(&bytes).unwrap();
        assert_eq!(decoded.name, "users");
        assert_eq!(decoded.root_page, 42);
        assert_eq!(decoded.auto_increment_next, 100);
        assert!(decoded.columns[0].is_autoincrement);
        assert!(!decoded.columns[1].is_autoincrement);
    }

    #[test]
    fn catalog_create_drop_list() {
        let path = temp_path("catalog_adv_test.db");
        let _ = fs::remove_file(&path);

        let mut pager = Pager::open(&path).unwrap();
        Catalog::initialize(&mut pager).unwrap();

        let root = pager.allocate_page();
        let page = pager.get_page_mut(root).unwrap();
        *page = Page::new_leaf();

        let schema = TableSchema {
            name: "users".into(),
            columns: vec![
                Column { name: "id".into(), data_type: DataType::Integer, is_primary_key: true, is_nullable: false, is_autoincrement: false },
            ],
            root_page: root,
            auto_increment_next: 0,
        };
        Catalog::create_table(&mut pager, &schema).unwrap();

        assert!(Catalog::get_table(&mut pager, "users").unwrap().is_some());
        assert_eq!(Catalog::list_tables(&mut pager).unwrap(), vec!["users"]);

        // Drop
        assert!(Catalog::drop_table(&mut pager, "users").unwrap());
        assert!(Catalog::get_table(&mut pager, "users").unwrap().is_none());
        assert!(Catalog::list_tables(&mut pager).unwrap().is_empty());

        let _ = fs::remove_file(&path);
    }
}
