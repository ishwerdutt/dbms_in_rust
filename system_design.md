# 🌟 MiniDB Architecture & System Design Specification 🌟

```text
  ┌──────────────────────────────────────────────────────────────┐
  │  __  __ _       _ _____  ____      ____                      │
  │ |  \/  (_)_ __ (_)  __ \|  _ \    / ___| _   _ ___           │
  │ | |\/| | | '_ \| | |  | | |_) |   \___ \| | | / __|          │
  │ | |  | | | | | | | |__| |  _ <     ___) | |_| \__ \          │
  │ |_|  |_|_|_| |_|_|_____/|_| \_\   |____/ \__, |___/          │
  │                                          |___/               │
  │       Embedded SQL Relational Database Engine in Rust        │
  └──────────────────────────────────────────────────────────────┘
```

Welcome to the **MiniDB System Design Manual**. MiniDB is an embedded, page-persistent, transaction-safe relational database engine built entirely from scratch in Rust. It utilizes a custom recursive-descent SQL parser, an AST query planner, an in-memory transactional page journal, and a page-allocated B-Tree storage system.

---

## 🗺️ 1. Architecture Flowchart

The database operates through a decoupled front-to-back pipeline. Each query moves from raw text tokens to disk cache manipulation:

```mermaid
graph TD
    %% Styling
    classDef default fill:#1e1e24,stroke:#3e3e4a,color:#e4e4e7,stroke-width:1px;
    classDef highlight fill:#2d1b4e,stroke:#7c3aed,color:#f5f3ff,stroke-width:2px;
    
    subgraph Frontend ["🖥️ SQL Processing Pipeline"]
        A["Tokenizer (tokenizer.rs)"] -->|"Token Streams"| B["Parser (parser.rs)"]
        B -->|"AST Statements (ast.rs)"| C["Query Executor (executor.rs)"]
    end
    
    subgraph CatalogSystem ["📇 Table Metadata Catalog"]
        D["Catalog Manager (schema.rs)"]
        C <-->|"DDL / Table Schemas"| D
    end

    subgraph Backend ["💾 Slotted Page Storage Engine"]
        C <-->|"Records / Operations"| E["B-Tree System (btree.rs)"]
        D <-->|"Catalog Storage"| E
        E <-->|"Read / Write Pages"| F["Pager Cache (pager.rs)"]
        F <-->|"Rollback Snapshots"| G["Transaction Journal (pager.rs)"]
    end

    subgraph Hardware ["💿 Physical Disk Disk"]
        F <-->|".db File"| H[("4KB Block Disk Storage")]
    end
    
    class C,E,G highlight;
```

---

## 📊 2. Storage & Page Architecture

MiniDB partitions the physical database file into uniform **4KB (4,096 bytes)** blocks called **Pages**.

> [!IMPORTANT]
> Page 0 contains a critical 100-byte **Database File Header** followed by the catalog B-Tree root page details. Corrupting these bytes will make the database unreadable.

### 💾 2.1 Database File Header (Page 0 Offset)

```text
 0                      8                     12                     16                    20                     100 Bytes
┌──────────────────────┬──────────────────────┬──────────────────────┬─────────────────────┬──────────────────────┐
│  MAGIC (8 bytes)     │  PAGE_SIZE (4 bytes) │  TOTAL_PAGES (4B)    │ CATALOG_ROOT (4B)   │ RESERVED (80 bytes)  │
│  "MiniDB\x00\x01"    │  4096 (LE)           │  Total Allocated     │ Root Page Number    │ Zero-filled Padding  │
└──────────────────────┴──────────────────────┴──────────────────────┴─────────────────────┴──────────────────────┘
```

---

### 🧱 2.2 Slotted Page B-Tree Node Layout

B-Tree nodes are stored using a **Slotted-Page Architecture**. The cell pointers grow downward from the header, while cell contents (keys and values) grow upward from the bottom of the page.

```text
 0          6 (Leaf) / 10 (Internal)
┌──────────┬────────────────────────────────────────────────────────┐
│ Page Hdr │ Cell Pointer Array (grows downwards ->)                │
├──────────┴────────────────────────────────────────────────────────┤
│                                                                   │
│                     < ─── FREE SPACE AREA ─── >                   │
│                                                                   │
├───────────────────────────────────────────────────────────────────┤
│                                  Cell Content Array (<- grows up) │
└───────────────────────────────────────────────────────────────────┘
 4095 Bytes
```

#### 📌 Page Header Formats
*   **Leaf Node Header (`6 Bytes`)**:
    *   `0..1`: `Page Type` (`0x02` = Leaf)
    *   `1..3`: `Cell Count` (`u16` Little Endian)
    *   `3..5`: `Free Space Offset` (`u16` Little Endian)
*   **Internal Node Header (`10 Bytes`)**:
    *   `0..1`: `Page Type` (`0x01` = Internal)
    *   `1..3`: `Cell Count` (`u16` Little Endian)
    *   `3..5`: `Free Space Offset` (`u16` Little Endian)
    *   `5..9`: `Rightmost Child Page Pointer` (`u32` Little Endian)

---

## 🔏 3. Serialization & Cell Layouts

All data values are serialized dynamically with strong-typing type tags before writing to disk.

### 🏷️ 3.1 DataType Serializers

| Tag Byte | Type | Payload Memory Layout | Example |
| :---: | :--- | :--- | :--- |
| `0` | **NULL** | 0 bytes | `Null` |
| `1` | **INTEGER** | 8 bytes (`i64` Little Endian) | `42` |
| `2` | **REAL** | 8 bytes (`f64` Little Endian) | `3.14159` |
| `3` | **TEXT** | 4-byte length (`u32` LE) + UTF-8 payload bytes | `"Alice"` |
| `4` | **BOOLEAN** | 1 byte (`0x00` = False, `0x01` = True) | `True` |

---

### 📦 3.2 Cell Structure Details

#### 🟢 Leaf Cell Layout (Row Storage)
Used in B-Tree leaves to store rows indexed by a key:
```text
┌──────────────────────┬──────────────────────┬──────────────────────┬──────────────────────┐
│  Key Length (2B, LE) │  Val Length (4B, LE) │  Key Data (Variable) │  Val Data (Variable) │
└──────────────────────┴──────────────────────┴──────────────────────┴──────────────────────┘
```

#### 🟡 Internal Cell Layout (Routing Key)
Used in internal nodes to route search paths:
```text
┌──────────────────────────────┬──────────────────────────────┬─────────────────────────────┐
│  Left Child Page Pointer(4B) │  Separator Key Length (2B)   │  Separator Key (Variable)   │
└──────────────────────────────┴──────────────────────────────┴─────────────────────────────┘
```

---

## ⚙️ 4. Query Execution Pipeline

The execution engine follows a pull-based scanning model with multi-stage aggregation, ordering, and slicing operators.

```text
       ┌────────────────────────┐
       │   Table B-Tree Scan    │  <- Pulls serialized rows from pages
       └───────────┬────────────┘
                   │
                   ▼
       ┌────────────────────────┐
       │      WHERE Filter      │  <- Evaluates row boolean logic
       └───────────┬────────────┘
                   │
                   ▼
        Aggregations & Grouping?
          ├── Yes ──> [ Group Key Hashing ] ──> [ HAVING Filter ]
          └── No  ───────────────────────────────────┘
                   │
                   ▼
       ┌────────────────────────┐
       │  SELECT Projection     │  <- Resolves output columns & expressions
       └───────────┬────────────┘
                   │
                   ▼
       ┌────────────────────────┐
       │      DISTINCT Pruning  │  <- Dedupes matching rows
       └───────────┬────────────┘
                   │
                   ▼
       ┌────────────────────────┐
       │     ORDER BY Sort      │  <- Sorts via comparison keys
       └───────────┬────────────┘
                   │
                   ▼
       ┌────────────────────────┐
       │    LIMIT / OFFSET      │  <- Slices final results
       └────────────────────────┘
```

> [!TIP]
> **Float-Safe Grouping:** Since floats (`f64`) do not implement `Hash` or `Eq` in Rust, Group By keys are serialized into a binary byte vector (`Vec<u8>`). This vector is used as the unique hash key in the aggregation mapping.

---

## 🛡️ 5. Advanced Engine Mechanics

### 🌀 5.1 B-Tree Insertion & Splitting Algorithm
When a page runs out of free space during an insert, it undergoes a **B-Tree Node Split**:

1.  **Distribute Cells**: A new page is allocated. Half of the sorted cells remain on the original page; the other half are moved to the new page.
2.  **Parent Separation**: The median cell's key is pushed up to the parent node as a dividing separator.
3.  **Root Promotion**: If the root page splits, a new root page is initialized, and the B-Tree height increases by 1.

---

### 🔑 5.2 Implicit RowIDs (B-Tree Key Guarantee)
For tables created **without a primary key**:
*   To keep B-Tree keys unique, MiniDB automatically assigns a hidden, auto-incrementing `rowid` to each row on insert.
*   This ensures duplicate rows can coexist safely without key collisions.
*   For updates, this `rowid` key remains constant.

---

### 📓 5.3 Rollback Journal Transactions
MiniDB implements atomic transactions utilizing a **Rollback Journal** mechanism:

```text
[ BEGIN ]    ──> Snapshots metadata (total_pages, catalog_root_page)
                  Sets state to `in_transaction = true`
                   │
                   ▼
[ MUTATION ] ──> Copies the clean, original page to an in-memory 
                  journal map before writing any mutations to the page cache
                   │
                   ▼
             Did transaction succeed?
               ├── Yes (COMMIT)   ──> Flushes page cache to disk, clears journal,
               │                       and sets `in_transaction = false`
               └── No  (ROLLBACK) ──> Replaces modified pages in the cache with the
                                       snapshots, restores metadata, and clears journal
```

---

## 💻 6. Shell Command Guideline

MiniDB contains an interactive REPL with native SQL parsing and custom meta-commands:

```text
minidb> .help
  Meta-commands:
    .open <file>      Open/create a database file
    .tables           List all tables
    .schema <tbl>     Show CREATE TABLE for <tbl>
    .import <csv> <t> Import CSV file <csv> into table <t>
    .export <t> <csv> Export table <t> to CSV file <csv>
    .dump [tbl]       Dump table schema and inserts (all if omitted)
    .count <tbl>      Get quick row count for <tbl>
    .exit             Exit the REPL
    .help             Show this help

  SQL commands:
    CREATE TABLE, DROP TABLE, ALTER TABLE, INSERT, SELECT, UPDATE, DELETE
    BEGIN, COMMIT, ROLLBACK
    End SQL statements with a semicolon (;).
```
