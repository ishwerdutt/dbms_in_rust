/// Page size in bytes (4 KiB).
pub const PAGE_SIZE: usize = 4096;

/// Byte offsets inside the page header.
pub const HEADER_PAGE_TYPE: usize = 0;       // 1 byte
pub const HEADER_NUM_CELLS: usize = 1;       // 2 bytes (u16 LE)
pub const HEADER_CELL_CONTENT_START: usize = 3; // 2 bytes (u16 LE)
pub const HEADER_RIGHT_CHILD: usize = 5;     // 4 bytes (u32 LE)
pub const HEADER_PARENT: usize = 9;          // 4 bytes (u32 LE)
pub const HEADER_SIZE: usize = 13;

/// After the header: cell pointer array — each pointer is 2 bytes (u16 LE)
/// pointing to the offset within this page where the cell content starts.
pub const CELL_POINTER_SIZE: usize = 2;

/// Sentinel for "no page".
pub const INVALID_PAGE: u32 = 0xFFFF_FFFF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageType {
    Leaf = 0x0D,
    Internal = 0x05,
}

impl PageType {
    pub fn from_byte(b: u8) -> Option<Self> {
        match b {
            0x0D => Some(PageType::Leaf),
            0x05 => Some(PageType::Internal),
            _ => None,
        }
    }
}

/// A fixed‐size page buffer.
#[derive(Clone)]
pub struct Page {
    pub data: [u8; PAGE_SIZE],
}

impl Page {
    // -- constructors -------------------------------------------------------

    pub fn new_leaf() -> Self {
        let mut p = Self { data: [0u8; PAGE_SIZE] };
        p.set_page_type(PageType::Leaf);
        p.set_num_cells(0);
        p.set_cell_content_start(PAGE_SIZE as u16);
        p.set_right_child(INVALID_PAGE);
        p.set_parent(INVALID_PAGE);
        p
    }

    pub fn new_internal() -> Self {
        let mut p = Self { data: [0u8; PAGE_SIZE] };
        p.set_page_type(PageType::Internal);
        p.set_num_cells(0);
        p.set_cell_content_start(PAGE_SIZE as u16);
        p.set_right_child(INVALID_PAGE);
        p.set_parent(INVALID_PAGE);
        p
    }

    // -- header accessors ---------------------------------------------------

    pub fn page_type(&self) -> PageType {
        PageType::from_byte(self.data[HEADER_PAGE_TYPE]).unwrap_or(PageType::Leaf)
    }
    pub fn set_page_type(&mut self, pt: PageType) {
        self.data[HEADER_PAGE_TYPE] = pt as u8;
    }

    pub fn num_cells(&self) -> u16 {
        u16::from_le_bytes([self.data[HEADER_NUM_CELLS], self.data[HEADER_NUM_CELLS + 1]])
    }
    pub fn set_num_cells(&mut self, n: u16) {
        let b = n.to_le_bytes();
        self.data[HEADER_NUM_CELLS] = b[0];
        self.data[HEADER_NUM_CELLS + 1] = b[1];
    }

    pub fn cell_content_start(&self) -> u16 {
        u16::from_le_bytes([self.data[HEADER_CELL_CONTENT_START], self.data[HEADER_CELL_CONTENT_START + 1]])
    }
    pub fn set_cell_content_start(&mut self, offset: u16) {
        let b = offset.to_le_bytes();
        self.data[HEADER_CELL_CONTENT_START] = b[0];
        self.data[HEADER_CELL_CONTENT_START + 1] = b[1];
    }

    pub fn right_child(&self) -> u32 {
        u32::from_le_bytes(self.data[HEADER_RIGHT_CHILD..HEADER_RIGHT_CHILD + 4].try_into().unwrap())
    }
    pub fn set_right_child(&mut self, page_num: u32) {
        self.data[HEADER_RIGHT_CHILD..HEADER_RIGHT_CHILD + 4].copy_from_slice(&page_num.to_le_bytes());
    }

    pub fn parent(&self) -> u32 {
        u32::from_le_bytes(self.data[HEADER_PARENT..HEADER_PARENT + 4].try_into().unwrap())
    }
    pub fn set_parent(&mut self, page_num: u32) {
        self.data[HEADER_PARENT..HEADER_PARENT + 4].copy_from_slice(&page_num.to_le_bytes());
    }

    // -- cell pointer array -------------------------------------------------

    /// Offset (from start of page data) where the Nth cell pointer lives.
    fn cell_pointer_offset(index: u16) -> usize {
        HEADER_SIZE + (index as usize) * CELL_POINTER_SIZE
    }

    /// Read the cell‐content offset stored in the Nth cell pointer.
    pub fn cell_offset(&self, index: u16) -> u16 {
        let off = Self::cell_pointer_offset(index);
        u16::from_le_bytes([self.data[off], self.data[off + 1]])
    }

    fn set_cell_pointer(&mut self, index: u16, offset: u16) {
        let off = Self::cell_pointer_offset(index);
        let b = offset.to_le_bytes();
        self.data[off] = b[0];
        self.data[off + 1] = b[1];
    }

    // -- cell read / write --------------------------------------------------

    /// Read the raw cell bytes at the given page‐internal offset.
    /// Returns (key_bytes, value_bytes) for a leaf cell.
    pub fn read_leaf_cell(&self, cell_offset: u16) -> (&[u8], &[u8]) {
        let off = cell_offset as usize;
        let key_len = u32::from_le_bytes(self.data[off..off + 4].try_into().unwrap()) as usize;
        let key = &self.data[off + 4..off + 4 + key_len];
        let val_len_off = off + 4 + key_len;
        let val_len = u32::from_le_bytes(self.data[val_len_off..val_len_off + 4].try_into().unwrap()) as usize;
        let val = &self.data[val_len_off + 4..val_len_off + 4 + val_len];
        (key, val)
    }

    /// Size of a leaf cell with the given key/value lengths.
    pub fn leaf_cell_size(key_len: usize, val_len: usize) -> usize {
        4 + key_len + 4 + val_len // key_size + key + val_size + val
    }

    /// Read an internal cell: returns (left_child_page, key_bytes).
    pub fn read_internal_cell(&self, cell_offset: u16) -> (u32, &[u8]) {
        let off = cell_offset as usize;
        let child = u32::from_le_bytes(self.data[off..off + 4].try_into().unwrap());
        let key_len = u32::from_le_bytes(self.data[off + 4..off + 8].try_into().unwrap()) as usize;
        let key = &self.data[off + 8..off + 8 + key_len];
        (child, key)
    }

    /// Size of an internal cell with the given key length.
    pub fn internal_cell_size(key_len: usize) -> usize {
        4 + 4 + key_len // child_page + key_size + key
    }

    /// Available free space for new cells in this page.
    pub fn free_space(&self) -> usize {
        let pointers_end = Self::cell_pointer_offset(self.num_cells()) + CELL_POINTER_SIZE;
        let content_start = self.cell_content_start() as usize;
        if content_start > pointers_end { content_start - pointers_end } else { 0 }
    }

    /// Insert a leaf cell (key, value) into this leaf page at the given cell index.
    /// Cells are kept sorted by insertion position; caller is responsible for choosing the right index.
    pub fn insert_leaf_cell(&mut self, index: u16, key: &[u8], value: &[u8]) -> bool {
        let cell_size = Self::leaf_cell_size(key.len(), value.len());
        let needed = cell_size + CELL_POINTER_SIZE;
        if self.free_space() < needed { return false; }

        let n = self.num_cells();
        let new_content_start = self.cell_content_start() as usize - cell_size;

        // write cell content (grows from bottom)
        let off = new_content_start;
        self.data[off..off + 4].copy_from_slice(&(key.len() as u32).to_le_bytes());
        self.data[off + 4..off + 4 + key.len()].copy_from_slice(key);
        let voff = off + 4 + key.len();
        self.data[voff..voff + 4].copy_from_slice(&(value.len() as u32).to_le_bytes());
        self.data[voff + 4..voff + 4 + value.len()].copy_from_slice(value);

        // shift cell pointers right to make room at `index`
        for i in (index..n).rev() {
            let existing = self.cell_offset(i);
            self.set_cell_pointer(i + 1, existing);
        }
        self.set_cell_pointer(index, new_content_start as u16);
        self.set_num_cells(n + 1);
        self.set_cell_content_start(new_content_start as u16);
        true
    }

    /// Insert an internal cell (left_child, key) at the given index.
    pub fn insert_internal_cell(&mut self, index: u16, left_child: u32, key: &[u8]) -> bool {
        let cell_size = Self::internal_cell_size(key.len());
        let needed = cell_size + CELL_POINTER_SIZE;
        if self.free_space() < needed { return false; }

        let n = self.num_cells();
        let new_content_start = self.cell_content_start() as usize - cell_size;

        let off = new_content_start;
        self.data[off..off + 4].copy_from_slice(&left_child.to_le_bytes());
        self.data[off + 4..off + 8].copy_from_slice(&(key.len() as u32).to_le_bytes());
        self.data[off + 8..off + 8 + key.len()].copy_from_slice(key);

        for i in (index..n).rev() {
            let existing = self.cell_offset(i);
            self.set_cell_pointer(i + 1, existing);
        }
        self.set_cell_pointer(index, new_content_start as u16);
        self.set_num_cells(n + 1);
        self.set_cell_content_start(new_content_start as u16);
        true
    }

    /// Delete a leaf cell at the given index. Does NOT compact; leaves a gap.
    pub fn delete_cell(&mut self, index: u16) {
        let n = self.num_cells();
        if index >= n { return; }
        // shift pointers left
        for i in index..n - 1 {
            let next = self.cell_offset(i + 1);
            self.set_cell_pointer(i, next);
        }
        self.set_num_cells(n - 1);
    }
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page")
            .field("type", &self.page_type())
            .field("num_cells", &self.num_cells())
            .field("content_start", &self.cell_content_start())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaf_insert_and_read() {
        let mut page = Page::new_leaf();
        let key = b"key1";
        let val = b"value1";
        assert!(page.insert_leaf_cell(0, key, val));
        assert_eq!(page.num_cells(), 1);
        let (rk, rv) = page.read_leaf_cell(page.cell_offset(0));
        assert_eq!(rk, key);
        assert_eq!(rv, val);
    }

    #[test]
    fn leaf_multiple_inserts_sorted() {
        let mut page = Page::new_leaf();
        page.insert_leaf_cell(0, b"c", b"3");
        page.insert_leaf_cell(0, b"a", b"1");
        page.insert_leaf_cell(1, b"b", b"2");
        assert_eq!(page.num_cells(), 3);
        let (k0, _) = page.read_leaf_cell(page.cell_offset(0));
        let (k1, _) = page.read_leaf_cell(page.cell_offset(1));
        let (k2, _) = page.read_leaf_cell(page.cell_offset(2));
        assert_eq!(k0, b"a");
        assert_eq!(k1, b"b");
        assert_eq!(k2, b"c");
    }

    #[test]
    fn leaf_delete() {
        let mut page = Page::new_leaf();
        page.insert_leaf_cell(0, b"a", b"1");
        page.insert_leaf_cell(1, b"b", b"2");
        page.delete_cell(0);
        assert_eq!(page.num_cells(), 1);
        let (k, _) = page.read_leaf_cell(page.cell_offset(0));
        assert_eq!(k, b"b");
    }

    #[test]
    fn internal_insert_and_read() {
        let mut page = Page::new_internal();
        assert!(page.insert_internal_cell(0, 42, b"split_key"));
        assert_eq!(page.num_cells(), 1);
        let (child, key) = page.read_internal_cell(page.cell_offset(0));
        assert_eq!(child, 42);
        assert_eq!(key, b"split_key");
    }
}
