use std::fmt;

use crate::error::{DbError, Result};

// ---------------------------------------------------------------------------
// DataType — the SQL types we support
// ---------------------------------------------------------------------------

/// Supported column data types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataType {
    Integer,
    Real,
    Text,
    Boolean,
}

impl fmt::Display for DataType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataType::Integer => write!(f, "INTEGER"),
            DataType::Real => write!(f, "REAL"),
            DataType::Text => write!(f, "TEXT"),
            DataType::Boolean => write!(f, "BOOLEAN"),
        }
    }
}

impl DataType {
    /// Parse a data‐type name (case‐insensitive).
    pub fn from_str_name(s: &str) -> Result<Self> {
        match s.to_uppercase().as_str() {
            "INTEGER" | "INT" => Ok(DataType::Integer),
            "REAL" | "FLOAT" | "DOUBLE" => Ok(DataType::Real),
            "TEXT" | "VARCHAR" | "STRING" => Ok(DataType::Text),
            "BOOLEAN" | "BOOL" => Ok(DataType::Boolean),
            _ => Err(DbError::Parse(format!("Unknown data type: '{s}'"))),
        }
    }

    /// Tag byte used during serialization.
    pub fn type_tag(&self) -> u8 {
        match self {
            DataType::Integer => 1,
            DataType::Real => 2,
            DataType::Text => 3,
            DataType::Boolean => 4,
        }
    }
}

// ---------------------------------------------------------------------------
// Value — a runtime value
// ---------------------------------------------------------------------------

/// A dynamically‐typed database value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Boolean(bool),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Null => write!(f, "NULL"),
            Value::Integer(v) => write!(f, "{v}"),
            Value::Real(v) => write!(f, "{v}"),
            Value::Text(v) => write!(f, "{v}"),
            Value::Boolean(v) => write!(f, "{v}"),
        }
    }
}

/// Tag bytes for value serialization.
const TAG_NULL: u8 = 0;
const TAG_INTEGER: u8 = 1;
const TAG_REAL: u8 = 2;
const TAG_TEXT: u8 = 3;
const TAG_BOOLEAN: u8 = 4;

impl Value {
    // ---- serialization ----------------------------------------------------

    /// Serialize this value into bytes: `[type_tag(1)] [payload]`.
    ///
    /// Payload formats:
    /// - Null: (no payload)
    /// - Integer: 8 bytes (i64 LE)
    /// - Real: 8 bytes (f64 LE)
    /// - Text: 4‑byte length (u32 LE) + UTF‑8 bytes
    /// - Boolean: 1 byte (0 or 1)
    pub fn serialize(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        match self {
            Value::Null => {
                buf.push(TAG_NULL);
            }
            Value::Integer(v) => {
                buf.push(TAG_INTEGER);
                buf.extend_from_slice(&v.to_le_bytes());
            }
            Value::Real(v) => {
                buf.push(TAG_REAL);
                buf.extend_from_slice(&v.to_le_bytes());
            }
            Value::Text(v) => {
                buf.push(TAG_TEXT);
                let bytes = v.as_bytes();
                buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                buf.extend_from_slice(bytes);
            }
            Value::Boolean(v) => {
                buf.push(TAG_BOOLEAN);
                buf.push(if *v { 1 } else { 0 });
            }
        }
        buf
    }

    /// Deserialize a value from `data` starting at `offset`.
    /// Returns the value and the number of bytes consumed.
    pub fn deserialize(data: &[u8], offset: usize) -> Result<(Self, usize)> {
        if offset >= data.len() {
            return Err(DbError::Storage("Unexpected end of data".into()));
        }
        let tag = data[offset];
        match tag {
            TAG_NULL => Ok((Value::Null, 1)),
            TAG_INTEGER => {
                let start = offset + 1;
                let end = start + 8;
                if end > data.len() {
                    return Err(DbError::Storage("Truncated integer value".into()));
                }
                let v = i64::from_le_bytes(data[start..end].try_into().unwrap());
                Ok((Value::Integer(v), 9))
            }
            TAG_REAL => {
                let start = offset + 1;
                let end = start + 8;
                if end > data.len() {
                    return Err(DbError::Storage("Truncated real value".into()));
                }
                let v = f64::from_le_bytes(data[start..end].try_into().unwrap());
                Ok((Value::Real(v), 9))
            }
            TAG_TEXT => {
                let len_start = offset + 1;
                let len_end = len_start + 4;
                if len_end > data.len() {
                    return Err(DbError::Storage("Truncated text length".into()));
                }
                let len =
                    u32::from_le_bytes(data[len_start..len_end].try_into().unwrap()) as usize;
                let str_end = len_end + len;
                if str_end > data.len() {
                    return Err(DbError::Storage("Truncated text value".into()));
                }
                let s = String::from_utf8(data[len_end..str_end].to_vec())
                    .map_err(|e| DbError::Storage(format!("Invalid UTF-8: {e}")))?;
                Ok((Value::Text(s), 1 + 4 + len))
            }
            TAG_BOOLEAN => {
                if offset + 1 >= data.len() {
                    return Err(DbError::Storage("Truncated boolean value".into()));
                }
                let v = data[offset + 1] != 0;
                Ok((Value::Boolean(v), 2))
            }
            _ => Err(DbError::Storage(format!("Unknown type tag: {tag}"))),
        }
    }

    /// Returns the data‐type that corresponds to this value (Null → None).
    pub fn data_type(&self) -> Option<DataType> {
        match self {
            Value::Null => None,
            Value::Integer(_) => Some(DataType::Integer),
            Value::Real(_) => Some(DataType::Real),
            Value::Text(_) => Some(DataType::Text),
            Value::Boolean(_) => Some(DataType::Boolean),
        }
    }
}

// ---------------------------------------------------------------------------
// Column — describes a column in a table schema
// ---------------------------------------------------------------------------

/// A column definition within a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub data_type: DataType,
    pub is_primary_key: bool,
    pub is_nullable: bool,
    pub is_autoincrement: bool,
}

// ---------------------------------------------------------------------------
// Row — an ordered collection of values
// ---------------------------------------------------------------------------

/// Represents a single row of data.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub values: Vec<Value>,
}

impl Row {
    pub fn new(values: Vec<Value>) -> Self {
        Self { values }
    }

    /// Serialize the entire row: `[num_cols(2)] [value1] [value2] ...`
    pub fn serialize(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(&(self.values.len() as u16).to_le_bytes());
        for v in &self.values {
            buf.extend(v.serialize());
        }
        buf
    }

    /// Deserialize a row from bytes.
    pub fn deserialize(data: &[u8]) -> Result<Self> {
        if data.len() < 2 {
            return Err(DbError::Storage("Row data too short".into()));
        }
        let num_cols = u16::from_le_bytes(data[0..2].try_into().unwrap()) as usize;
        let mut offset = 2;
        let mut values = Vec::with_capacity(num_cols);
        for _ in 0..num_cols {
            let (val, consumed) = Value::deserialize(data, offset)?;
            offset += consumed;
            values.push(val);
        }
        Ok(Row { values })
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_roundtrip_integer() {
        let v = Value::Integer(42);
        let bytes = v.serialize();
        let (decoded, _) = Value::deserialize(&bytes, 0).unwrap();
        assert_eq!(v, decoded);
    }

    #[test]
    fn value_roundtrip_text() {
        let v = Value::Text("hello world".into());
        let bytes = v.serialize();
        let (decoded, _) = Value::deserialize(&bytes, 0).unwrap();
        assert_eq!(v, decoded);
    }

    #[test]
    fn value_roundtrip_null() {
        let v = Value::Null;
        let bytes = v.serialize();
        let (decoded, _) = Value::deserialize(&bytes, 0).unwrap();
        assert_eq!(v, decoded);
    }

    #[test]
    fn value_roundtrip_real() {
        let v = Value::Real(3.14);
        let bytes = v.serialize();
        let (decoded, _) = Value::deserialize(&bytes, 0).unwrap();
        assert_eq!(v, decoded);
    }

    #[test]
    fn value_roundtrip_boolean() {
        let v = Value::Boolean(true);
        let bytes = v.serialize();
        let (decoded, _) = Value::deserialize(&bytes, 0).unwrap();
        assert_eq!(v, decoded);
    }

    #[test]
    fn row_roundtrip() {
        let row = Row::new(vec![
            Value::Integer(1),
            Value::Text("Alice".into()),
            Value::Boolean(false),
            Value::Null,
            Value::Real(9.81),
        ]);
        let bytes = row.serialize();
        let decoded = Row::deserialize(&bytes).unwrap();
        assert_eq!(row, decoded);
    }

    #[test]
    fn data_type_from_string() {
        assert_eq!(DataType::from_str_name("INTEGER").unwrap(), DataType::Integer);
        assert_eq!(DataType::from_str_name("text").unwrap(), DataType::Text);
        assert_eq!(DataType::from_str_name("BOOL").unwrap(), DataType::Boolean);
        assert!(DataType::from_str_name("BLOB").is_err());
    }
}
