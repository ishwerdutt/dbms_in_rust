use crate::error::{DbError, Result};
use crate::storage::page::{Page, PageType, INVALID_PAGE};
use crate::storage::pager::Pager;

/// A B‑Tree backed by a [`Pager`].
///
/// Keys and values are arbitrary byte slices. The tree keeps keys sorted
/// lexicographically and supports insert, search, delete, and full scan.
pub struct BTree<'a> {
    pager: &'a mut Pager,
    pub root_page: u32,
}

impl<'a> BTree<'a> {
    pub fn new(pager: &'a mut Pager, root_page: u32) -> Self {
        Self { pager, root_page }
    }

    // -----------------------------------------------------------------------
    // Search
    // -----------------------------------------------------------------------

    /// Look up `key`. Returns the value bytes if found.
    pub fn find(&mut self, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.find_in_page(self.root_page, key)
    }

    fn find_in_page(&mut self, page_num: u32, key: &[u8]) -> Result<Option<Vec<u8>>> {
        let page = self.pager.get_page(page_num)?;
        match page.page_type() {
            PageType::Leaf => {
                let n = page.num_cells();
                for i in 0..n {
                    let (k, v) = page.read_leaf_cell(page.cell_offset(i));
                    match k.cmp(key) {
                        std::cmp::Ordering::Equal => return Ok(Some(v.to_vec())),
                        std::cmp::Ordering::Greater => return Ok(None),
                        _ => {}
                    }
                }
                Ok(None)
            }
            PageType::Internal => {
                let child = self.find_child_for_key(page_num, key)?;
                self.find_in_page(child, key)
            }
        }
    }

    /// Given an internal page, determine which child page to follow for `key`.
    fn find_child_for_key(&mut self, page_num: u32, key: &[u8]) -> Result<u32> {
        let page = self.pager.get_page(page_num)?;
        let n = page.num_cells();
        for i in 0..n {
            let (child, k) = page.read_internal_cell(page.cell_offset(i));
            if key < k {
                return Ok(child);
            }
        }
        // key >= all separator keys → follow right child
        let right = page.right_child();
        if right == INVALID_PAGE {
            Err(DbError::Storage("Internal node has no right child".into()))
        } else {
            Ok(right)
        }
    }

    // -----------------------------------------------------------------------
    // Insert
    // -----------------------------------------------------------------------

    /// Insert a key‑value pair. Returns `Err` if the key already exists.
    pub fn insert(&mut self, key: Vec<u8>, value: Vec<u8>) -> Result<()> {
        // find the leaf page for this key
        let leaf = self.find_leaf(self.root_page, &key)?;
        self.insert_into_leaf(leaf, &key, &value)
    }

    fn find_leaf(&mut self, page_num: u32, key: &[u8]) -> Result<u32> {
        let page = self.pager.get_page(page_num)?;
        match page.page_type() {
            PageType::Leaf => Ok(page_num),
            PageType::Internal => {
                let child = self.find_child_for_key(page_num, key)?;
                self.find_leaf(child, key)
            }
        }
    }

    fn insert_into_leaf(&mut self, page_num: u32, key: &[u8], value: &[u8]) -> Result<()> {
        // find sorted position
        let page = self.pager.get_page(page_num)?;
        let n = page.num_cells();
        let mut insert_idx = n;
        for i in 0..n {
            let (k, _) = page.read_leaf_cell(page.cell_offset(i));
            match k.cmp(key) {
                std::cmp::Ordering::Equal => {
                    return Err(DbError::PrimaryKeyViolation { table: String::new() });
                }
                std::cmp::Ordering::Greater => {
                    insert_idx = i;
                    break;
                }
                _ => {}
            }
        }

        // try to insert
        let page = self.pager.get_page_mut(page_num)?;
        if page.insert_leaf_cell(insert_idx, key, value) {
            return Ok(());
        }

        // page is full → split
        self.split_leaf(page_num, insert_idx, key, value)
    }

    fn split_leaf(&mut self, old_page_num: u32, insert_idx: u16, new_key: &[u8], new_val: &[u8]) -> Result<()> {
        // Collect all existing cells + the new one
        let old_page = self.pager.get_page(old_page_num)?;
        let n = old_page.num_cells();
        let mut cells: Vec<(Vec<u8>, Vec<u8>)> = Vec::with_capacity(n as usize + 1);
        for i in 0..n {
            let (k, v) = old_page.read_leaf_cell(old_page.cell_offset(i));
            cells.push((k.to_vec(), v.to_vec()));
        }
        cells.insert(insert_idx as usize, (new_key.to_vec(), new_val.to_vec()));

        let mid = cells.len() / 2;
        let right_cells = cells.split_off(mid);
        let left_cells = cells;

        // The median key (first key of the right page) is pushed up to the parent
        let median_key = right_cells[0].0.clone();

        // Allocate a new page for the right half
        let new_page_num = self.pager.allocate_page();

        // Rewrite old page (left half)
        let parent_page_num = {
            let old_page = self.pager.get_page(old_page_num)?;
            old_page.parent()
        };

        let old_page = self.pager.get_page_mut(old_page_num)?;
        *old_page = Page::new_leaf();
        old_page.set_parent(parent_page_num);
        for (k, v) in &left_cells {
            let idx = old_page.num_cells();
            old_page.insert_leaf_cell(idx, k, v);
        }

        // Write new page (right half)
        let new_page = self.pager.get_page_mut(new_page_num)?;
        *new_page = Page::new_leaf();
        new_page.set_parent(parent_page_num);
        for (k, v) in &right_cells {
            let idx = new_page.num_cells();
            new_page.insert_leaf_cell(idx, k, v);
        }

        // Push median key up to parent
        self.insert_into_parent(old_page_num, &median_key, new_page_num)
    }

    fn insert_into_parent(&mut self, left_child: u32, key: &[u8], right_child: u32) -> Result<()> {
        let parent = {
            let page = self.pager.get_page(left_child)?;
            page.parent()
        };

        if parent == INVALID_PAGE {
            // root was split → create new root
            let new_root = self.pager.allocate_page();
            let root_page = self.pager.get_page_mut(new_root)?;
            *root_page = Page::new_internal();
            root_page.insert_internal_cell(0, left_child, key);
            root_page.set_right_child(right_child);

            // update children's parent pointers
            self.pager.get_page_mut(left_child)?.set_parent(new_root);
            self.pager.get_page_mut(right_child)?.set_parent(new_root);

            self.root_page = new_root;
            return Ok(());
        }

        // insert into existing internal node
        let page = self.pager.get_page(parent)?;
        let n = page.num_cells();
        let mut insert_idx = n;
        for i in 0..n {
            let (_, k) = page.read_internal_cell(page.cell_offset(i));
            if key < k {
                insert_idx = i;
                break;
            }
        }

        let page = self.pager.get_page_mut(parent)?;
        if insert_idx < n {
            // The right child of the new cell should be the left child of the cell
            // that was previously at insert_idx. We shift and update.
            // Actually, for a simpler approach: the right_child of this new separator
            // is the right_child that was previously associated.
            // We set the old cell's left_child to right_child, and insert our new cell
            // with left_child pointing to left_child.

            // Simpler: insert the cell and update right_child pointers via the
            // old right_child stored in the cell at insert_idx.
            if page.insert_internal_cell(insert_idx, left_child, key) {
                // The right child for this new separator is `right_child`, which
                // becomes the left_child of the *next* cell. But in our format
                // each internal cell stores its own left_child, and the page's
                // right_child handles the rightmost pointer.
                // The new cell at insert_idx has left_child already set.
                // We need to make sure the cell at insert_idx+1 has its left_child = right_child.
                // But we can't modify an existing cell in-place easily.
                // Instead, let's use a different approach: just update the pointer.
                // Actually, the B-tree internal format is:
                //   cell[0].left_child | cell[0].key | cell[1].left_child | cell[1].key | ... | right_child
                // So after inserting our new cell, the cell at insert_idx has left_child = left_child,
                // and the old cell at insert_idx+1 still has its original left_child.
                // We need to update that old cell's left_child to right_child.
                // Let's do that by reading and rewriting.
                let next_off = page.cell_offset(insert_idx + 1) as usize;
                page.data[next_off..next_off + 4].copy_from_slice(&right_child.to_le_bytes());

                self.pager.get_page_mut(right_child)?.set_parent(parent);
                return Ok(());
            }
        } else {
            // insert at end: new cell's left_child = left_child,
            // and the page's right_child becomes right_child
            let old_right = page.right_child();
            if page.insert_internal_cell(insert_idx, old_right, key) {
                page.set_right_child(right_child);
                self.pager.get_page_mut(right_child)?.set_parent(parent);
                return Ok(());
            }
        }

        // internal node is full → split it
        self.split_internal(parent, insert_idx, left_child, key, right_child)
    }

    fn split_internal(&mut self, page_num: u32, insert_idx: u16, left_child: u32, key: &[u8], right_child: u32) -> Result<()> {
        let page = self.pager.get_page(page_num)?;
        let n = page.num_cells();
        let old_right = page.right_child();
        let parent_of_this = page.parent();

        // Collect all cells + new one
        let mut cells: Vec<(u32, Vec<u8>)> = Vec::with_capacity(n as usize + 1);
        for i in 0..n {
            let (child, k) = page.read_internal_cell(page.cell_offset(i));
            cells.push((child, k.to_vec()));
        }

        // Determine the actual left_child and right_child for the new entry
        if (insert_idx as usize) < cells.len() {
            let original_left = cells[insert_idx as usize].0;
            cells[insert_idx as usize].0 = right_child;
            cells.insert(insert_idx as usize, (left_child, key.to_vec()));
            let _ = original_left; // replaced above
        } else {
            cells.push((old_right, key.to_vec()));
            // right_child becomes the new right_child of the new right page
        }

        let mid = cells.len() / 2;
        let median_key = cells[mid].1.clone();
        let median_right_child = if insert_idx as usize >= cells.len() - 1 {
            right_child
        } else {
            // The right child associated with median is the left child of mid+1 cell
            if mid + 1 < cells.len() { cells[mid + 1].0 } else { old_right }
        };

        let left_cells: Vec<(u32, Vec<u8>)> = cells[..mid].to_vec();
        let right_cells: Vec<(u32, Vec<u8>)> = cells[mid + 1..].to_vec();

        let new_right_child = if insert_idx as usize == cells.len() - 1 {
            right_child
        } else {
            old_right
        };

        // Allocate new page for right half
        let new_page_num = self.pager.allocate_page();

        // Rewrite old page (left half)
        let old_page = self.pager.get_page_mut(page_num)?;
        *old_page = Page::new_internal();
        old_page.set_parent(parent_of_this);
        for (child, k) in &left_cells {
            let idx = old_page.num_cells();
            old_page.insert_internal_cell(idx, *child, k);
        }
        old_page.set_right_child(median_right_child);

        // Write new page (right half)
        let new_page = self.pager.get_page_mut(new_page_num)?;
        *new_page = Page::new_internal();
        new_page.set_parent(parent_of_this);
        for (child, k) in &right_cells {
            let idx = new_page.num_cells();
            new_page.insert_internal_cell(idx, *child, k);
        }
        new_page.set_right_child(new_right_child);

        // Update children's parent pointers
        for (child, _) in &left_cells {
            self.pager.get_page_mut(*child)?.set_parent(page_num);
        }
        self.pager.get_page_mut(median_right_child)?.set_parent(page_num);
        for (child, _) in &right_cells {
            self.pager.get_page_mut(*child)?.set_parent(new_page_num);
        }
        self.pager.get_page_mut(new_right_child)?.set_parent(new_page_num);

        // Push median up
        self.insert_into_parent(page_num, &median_key, new_page_num)
    }

    // -----------------------------------------------------------------------
    // Delete
    // -----------------------------------------------------------------------

    /// Delete the entry with the given key. Returns true if found and deleted.
    pub fn delete(&mut self, key: &[u8]) -> Result<bool> {
        let leaf = self.find_leaf(self.root_page, key)?;
        let page = self.pager.get_page(leaf)?;
        let n = page.num_cells();

        let mut found_idx = None;
        for i in 0..n {
            let (k, _) = page.read_leaf_cell(page.cell_offset(i));
            if k == key {
                found_idx = Some(i);
                break;
            }
        }

        match found_idx {
            Some(idx) => {
                let page = self.pager.get_page_mut(leaf)?;
                page.delete_cell(idx);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    // -----------------------------------------------------------------------
    // Scan (in‐order traversal)
    // -----------------------------------------------------------------------

    /// Return all (key, value) pairs in sorted order.
    pub fn scan(&mut self) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let mut results = Vec::new();
        self.scan_page(self.root_page, &mut results)?;
        Ok(results)
    }

    fn scan_page(&mut self, page_num: u32, results: &mut Vec<(Vec<u8>, Vec<u8>)>) -> Result<()> {
        let page = self.pager.get_page(page_num)?;
        match page.page_type() {
            PageType::Leaf => {
                let n = page.num_cells();
                for i in 0..n {
                    let (k, v) = page.read_leaf_cell(page.cell_offset(i));
                    results.push((k.to_vec(), v.to_vec()));
                }
            }
            PageType::Internal => {
                let n = page.num_cells();
                // Collect children first to avoid borrow issues
                let mut children = Vec::with_capacity(n as usize + 1);
                for i in 0..n {
                    let (child, _) = page.read_internal_cell(page.cell_offset(i));
                    children.push(child);
                }
                let right = page.right_child();

                for child in children {
                    self.scan_page(child, results)?;
                }
                if right != INVALID_PAGE {
                    self.scan_page(right, results)?;
                }
            }
        }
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
    fn insert_and_find() {
        let path = temp_path("btree_basic.db");
        let _ = fs::remove_file(&path);

        let mut pager = Pager::open(&path).unwrap();
        let root = pager.allocate_page();
        {
            let page = pager.get_page_mut(root).unwrap();
            *page = Page::new_leaf();
        }

        let mut tree = BTree::new(&mut pager, root);
        tree.insert(b"key1".to_vec(), b"val1".to_vec()).unwrap();
        tree.insert(b"key3".to_vec(), b"val3".to_vec()).unwrap();
        tree.insert(b"key2".to_vec(), b"val2".to_vec()).unwrap();

        assert_eq!(tree.find(b"key1").unwrap(), Some(b"val1".to_vec()));
        assert_eq!(tree.find(b"key2").unwrap(), Some(b"val2".to_vec()));
        assert_eq!(tree.find(b"key3").unwrap(), Some(b"val3".to_vec()));
        assert_eq!(tree.find(b"key4").unwrap(), None);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn scan_sorted() {
        let path = temp_path("btree_scan.db");
        let _ = fs::remove_file(&path);

        let mut pager = Pager::open(&path).unwrap();
        let root = pager.allocate_page();
        {
            let page = pager.get_page_mut(root).unwrap();
            *page = Page::new_leaf();
        }

        let mut tree = BTree::new(&mut pager, root);
        tree.insert(b"c".to_vec(), b"3".to_vec()).unwrap();
        tree.insert(b"a".to_vec(), b"1".to_vec()).unwrap();
        tree.insert(b"b".to_vec(), b"2".to_vec()).unwrap();

        let entries = tree.scan().unwrap();
        let keys: Vec<&[u8]> = entries.iter().map(|(k, _)| k.as_slice()).collect();
        assert_eq!(keys, vec![b"a".as_slice(), b"b", b"c"]);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn delete_key() {
        let path = temp_path("btree_del.db");
        let _ = fs::remove_file(&path);

        let mut pager = Pager::open(&path).unwrap();
        let root = pager.allocate_page();
        {
            let page = pager.get_page_mut(root).unwrap();
            *page = Page::new_leaf();
        }

        let mut tree = BTree::new(&mut pager, root);
        tree.insert(b"a".to_vec(), b"1".to_vec()).unwrap();
        tree.insert(b"b".to_vec(), b"2".to_vec()).unwrap();

        assert!(tree.delete(b"a").unwrap());
        assert_eq!(tree.find(b"a").unwrap(), None);
        assert_eq!(tree.find(b"b").unwrap(), Some(b"2".to_vec()));
        assert!(!tree.delete(b"z").unwrap());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn insert_many_triggers_split() {
        let path = temp_path("btree_split.db");
        let _ = fs::remove_file(&path);

        let mut pager = Pager::open(&path).unwrap();
        let root = pager.allocate_page();
        {
            let page = pager.get_page_mut(root).unwrap();
            *page = Page::new_leaf();
        }

        let mut tree = BTree::new(&mut pager, root);
        // Insert enough entries to trigger at least one split
        for i in 0..100u32 {
            let key = format!("key_{:04}", i);
            let val = format!("val_{:04}", i);
            tree.insert(key.into_bytes(), val.into_bytes()).unwrap();
        }

        // Verify all entries are findable
        for i in 0..100u32 {
            let key = format!("key_{:04}", i);
            let val = format!("val_{:04}", i);
            let found = tree.find(key.as_bytes()).unwrap();
            assert_eq!(found, Some(val.into_bytes()), "Missing key: {key}");
        }

        // Verify sorted scan
        let entries = tree.scan().unwrap();
        assert_eq!(entries.len(), 100);
        for i in 0..entries.len() - 1 {
            assert!(entries[i].0 < entries[i + 1].0, "Not sorted at index {i}");
        }

        let _ = fs::remove_file(&path);
    }
}
