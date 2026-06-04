use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::{DbError, Result};
use crate::storage::page::{Page, PAGE_SIZE};

/// Magic bytes at the start of the database file.
const MAGIC: &[u8; 8] = b"MiniDB\x00\x01";

/// File header occupies the first 100 bytes of page 0.
/// Layout:
///   [0..8]   magic
///   [8..12]  page_size (u32 LE)
///   [12..16] total_pages (u32 LE)
///   [16..20] catalog_root_page (u32 LE)
///   [20..100] reserved
const FILE_HEADER_SIZE: usize = 100;

/// Manages the database file and an in‐memory page cache.
pub struct Pager {
    file: File,
    pub total_pages: u32,
    pub catalog_root_page: u32,
    cache: HashMap<u32, Page>,
    dirty: HashMap<u32, bool>,
    // Transaction journal
    pub in_transaction: bool,
    journal: HashMap<u32, Page>,        // original page snapshots
    journal_total_pages: u32,           // total_pages at BEGIN
    journal_catalog_root: u32,          // catalog_root_page at BEGIN
}

impl Pager {
    /// Open (or create) a database file.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path = path.as_ref();
        let exists = path.exists() && std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false);

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;

        let mut pager = Pager {
            file,
            total_pages: 0,
            catalog_root_page: 0,
            cache: HashMap::new(),
            dirty: HashMap::new(),
            in_transaction: false,
            journal: HashMap::new(),
            journal_total_pages: 0,
            journal_catalog_root: 0,
        };

        if exists {
            pager.read_file_header()?;
        } else {
            // brand‐new file: write page 0 with header
            pager.total_pages = 1;
            pager.catalog_root_page = 0; // will be set when catalog is initialized
            let page = Page::new_leaf();
            pager.cache.insert(0, page);
            pager.dirty.insert(0, true);
            pager.write_file_header()?;
            pager.flush()?;
        }

        Ok(pager)
    }

    // -- file header --------------------------------------------------------

    fn read_file_header(&mut self) -> Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        let mut buf = [0u8; FILE_HEADER_SIZE];
        self.file.read_exact(&mut buf)?;

        if &buf[0..8] != MAGIC {
            return Err(DbError::Storage("Invalid database file (bad magic)".into()));
        }

        let page_size = u32::from_le_bytes(buf[8..12].try_into().unwrap()) as usize;
        if page_size != PAGE_SIZE {
            return Err(DbError::Storage(format!(
                "Page size mismatch: file has {page_size}, expected {PAGE_SIZE}"
            )));
        }

        self.total_pages = u32::from_le_bytes(buf[12..16].try_into().unwrap());
        self.catalog_root_page = u32::from_le_bytes(buf[16..20].try_into().unwrap());
        Ok(())
    }

    fn write_file_header(&mut self) -> Result<()> {
        let mut header = [0u8; FILE_HEADER_SIZE];
        header[0..8].copy_from_slice(MAGIC);
        header[8..12].copy_from_slice(&(PAGE_SIZE as u32).to_le_bytes());
        header[12..16].copy_from_slice(&self.total_pages.to_le_bytes());
        header[16..20].copy_from_slice(&self.catalog_root_page.to_le_bytes());

        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        Ok(())
    }

    // -- page access --------------------------------------------------------

    /// Get an immutable reference to a page. Loads from disk if needed.
    pub fn get_page(&mut self, page_num: u32) -> Result<&Page> {
        if !self.cache.contains_key(&page_num) {
            self.load_page(page_num)?;
        }
        Ok(self.cache.get(&page_num).unwrap())
    }

    /// Get a mutable reference to a page. Marks it dirty.
    /// If in a transaction, snapshots the original page before first mutation.
    pub fn get_page_mut(&mut self, page_num: u32) -> Result<&mut Page> {
        if !self.cache.contains_key(&page_num) {
            self.load_page(page_num)?;
        }
        // Journal: save original before first write
        if self.in_transaction && !self.journal.contains_key(&page_num) {
            if let Some(page) = self.cache.get(&page_num) {
                self.journal.insert(page_num, page.clone());
            }
        }
        self.dirty.insert(page_num, true);
        Ok(self.cache.get_mut(&page_num).unwrap())
    }

    /// Allocate a new page and return its page number.
    pub fn allocate_page(&mut self) -> u32 {
        let page_num = self.total_pages;
        self.total_pages += 1;
        let page = Page::new_leaf(); // default to leaf; caller reconfigures
        self.cache.insert(page_num, page);
        self.dirty.insert(page_num, true);
        page_num
    }

    /// Flush all dirty pages and the file header to disk.
    pub fn flush(&mut self) -> Result<()> {
        let dirty_pages: Vec<u32> = self.dirty.iter()
            .filter(|(_, &d)| d)
            .map(|(&p, _)| p)
            .collect();

        for page_num in dirty_pages {
            if let Some(page) = self.cache.get(&page_num) {
                let offset = page_num as u64 * PAGE_SIZE as u64;
                self.file.seek(SeekFrom::Start(offset))?;
                self.file.write_all(&page.data)?;
            }
        }
        self.dirty.clear();
        self.write_file_header()?;
        self.file.flush()?;
        Ok(())
    }

    // -- transaction support ------------------------------------------------

    /// Begin a transaction — snapshot current state for rollback.
    pub fn begin_transaction(&mut self) -> Result<()> {
        if self.in_transaction {
            return Err(DbError::Execution("Already in a transaction".into()));
        }
        self.in_transaction = true;
        self.journal.clear();
        self.journal_total_pages = self.total_pages;
        self.journal_catalog_root = self.catalog_root_page;
        Ok(())
    }

    /// Commit the current transaction — flush and discard journal.
    pub fn commit_transaction(&mut self) -> Result<()> {
        if !self.in_transaction {
            return Err(DbError::Execution("No active transaction".into()));
        }
        self.flush()?;
        self.in_transaction = false;
        self.journal.clear();
        Ok(())
    }

    /// Rollback the current transaction — restore pages from journal.
    pub fn rollback_transaction(&mut self) -> Result<()> {
        if !self.in_transaction {
            return Err(DbError::Execution("No active transaction".into()));
        }
        // Restore original pages
        for (page_num, original_page) in self.journal.drain() {
            self.cache.insert(page_num, original_page);
        }
        // Restore metadata
        self.total_pages = self.journal_total_pages;
        self.catalog_root_page = self.journal_catalog_root;
        // Clear dirty flags — we don't want to write rolled-back data
        self.dirty.clear();
        self.in_transaction = false;
        // Re‐flush to restore consistent state on disk
        self.flush()?;
        Ok(())
    }

    // -- internal -----------------------------------------------------------

    fn load_page(&mut self, page_num: u32) -> Result<()> {
        if page_num >= self.total_pages {
            // page beyond file — create empty leaf
            let page = Page::new_leaf();
            self.cache.insert(page_num, page);
            return Ok(());
        }

        let offset = page_num as u64 * PAGE_SIZE as u64;
        self.file.seek(SeekFrom::Start(offset))?;
        let mut buf = [0u8; PAGE_SIZE];
        self.file.read_exact(&mut buf)?;
        self.cache.insert(page_num, Page { data: buf });
        Ok(())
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
    fn create_and_reopen() {
        let path = temp_path("test_create.db");
        let _ = fs::remove_file(&path);

        {
            let mut pager = Pager::open(&path).unwrap();
            let pg = pager.allocate_page();
            let page = pager.get_page_mut(pg).unwrap();
            page.insert_leaf_cell(0, b"hello", b"world");
            pager.flush().unwrap();
        }

        {
            let mut pager = Pager::open(&path).unwrap();
            assert!(pager.total_pages >= 2);
            let page = pager.get_page(1).unwrap();
            let (k, v) = page.read_leaf_cell(page.cell_offset(0));
            assert_eq!(k, b"hello");
            assert_eq!(v, b"world");
        }

        let _ = fs::remove_file(&path);
    }
}
