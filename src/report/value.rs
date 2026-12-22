//! The bytes of an input or a result, written as the C values they are.

use crate::ctypes::{classify, is_unsigned, number_text, size_of, Kind};
use crate::harness::{ELSEWHERE, NEXT_BUFFER, NULL};
use crate::receipt::Parameter;

/// How the bytes of a value are read.
#[derive(Debug, Clone, Default)]
pub struct Shape {
    /// The built-in type of the number, or of each one in it; empty when
    /// nothing says.
    pub number: String,
    /// It is a buffer or an array, of `count` elements when that is known.
    pub many: bool,
    pub count: Option<u32>,
    /// It is an array of arrays.
    pub rows: bool,
}

impl Shape {
    /// One value of type `c_type`, where a typedef name stands for
    /// `base_type` (see [`Parameter::base_type`]).
    pub fn of(c_type: &str, base_type: &str) -> Shape {
        let number = match base_type.is_empty() {
            true => number_text(c_type).unwrap_or_default(),
            false => base_type.to_string(),
        };
        Shape { number, ..Shape::default() }
    }

    /// The size of one element, of a value of `size` bytes.
    pub fn width(&self, size: u64) -> Option<usize> {
        let counted = || {
            let count = u64::from(self.count?);
            (count > 0 && size.is_multiple_of(count)).then(|| usize::try_from(size / count).ok()).flatten()
        };
        let known = if self.number == "void" { Some(1) } else { size_of(&self.number) };
        known.or_else(counted).filter(|w| matches!(w, 1 | 2 | 4 | 8 | 16))
    }

    pub fn element(&self, bytes: &[u8]) -> String {
        match (self.number.as_str(), bytes) {
            ("char", [byte]) => character(*byte),
            ("void", _) => decode(&hex::encode(bytes), "unsigned char"),
            _ => decode(&hex::encode(bytes), &self.number),
        }
    }
}

/// A file-scope variable, whose type is written `int` or `int []`.
pub fn global(p: &Parameter) -> Shape {
    let rows = p.c_type.matches("[]").count();
    Shape { many: rows > 0, rows: rows > 1, ..Shape::of(&p.c_type, &p.base_type) }
}

/// Where a cursor stopped, from its offset in bytes: `buffer start + 2`, in
/// elements as C counts, or where else it points (see
/// [`ELSEWHERE`](crate::harness::ELSEWHERE)).
pub fn stop(shape: &Shape, hex: &str) -> String {
    let bytes = decode(hex, "long");
    let Ok(place) = bytes.parse::<i64>() else { return format!("buffer start + {bytes} bytes") };
    let (start, at) = match place {
        ELSEWHERE => return "a place outside its buffer".into(),
        NULL => return "a null pointer".into(),
        NEXT_BUFFER.. => (format!("start of parameter {}'s buffer", place / NEXT_BUFFER), place % NEXT_BUFFER),
        _ => ("buffer start".to_string(), place),
    };
    match size_of(&shape.number) {
        _ if at == 0 => start,
        Some(width) if at % width as i64 == 0 => format!("{start} + {}", at / width as i64),
        _ => format!("{start} + {at} bytes"),
    }
}

/// The bytes of a `char` buffer as C would write them.
pub fn string(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    for (k, byte) in bytes.iter().enumerate() {
        let digit_next = bytes.get(k + 1).is_some_and(u8::is_ascii_digit);
        match byte {
            b'"' => out.push_str("\\\""),
            b'\'' => out.push('\''),
            0 if !digit_next => out.push_str("\\0"),
            _ => out.push_str(&escaped(*byte)),
        }
    }
    out + "\""
}

/// A text argument of an outside call, from the characters a stand-in saw:
/// `"disk"`, or `"no space left on"...` when they stop before a zero byte.
pub fn text(hex: &str) -> String {
    match hex::decode(hex).as_deref() {
        Err(_) => format!("0x{hex}"),
        Ok([]) => "no text".into(),
        Ok([shown @ .., 0]) => string(shown),
        Ok(shown) => format!("{}...", string(shown)),
    }
}

/// One `char` as C would write it.
fn character(byte: u8) -> String {
    match byte {
        0 => "'\\0'".into(),
        _ => format!("'{}'", escaped(byte)),
    }
}

/// Octal, and always three digits: no character after it can join it.
fn escaped(byte: u8) -> String {
    match byte {
        b'\n' => "\\n".into(),
        b'\t' => "\\t".into(),
        b'\r' => "\\r".into(),
        b'\\' => "\\\\".into(),
        b'\'' => "\\'".into(),
        b' '..=b'~' => char::from(byte).to_string(),
        _ => format!("\\{byte:03o}"),
    }
}

/// A value from its bytes (little-endian, as the harness stored it), read
/// as `c_type`; the bytes themselves when the type is not a plain number.
pub fn decode(hex: &str, c_type: &str) -> String {
    let Ok(bytes) = hex::decode(hex) else { return format!("0x{hex}") };
    // Written out, the largest double has 309 digits.
    let is_long = |f: f64| f.is_finite() && f != 0.0 && !(1e-5..1e16).contains(&f.abs());
    match classify(c_type) {
        Kind::Int { c_type } if matches!(bytes.len(), 1 | 2 | 4 | 8) => {
            let mut buf = [0u8; 8];
            buf[..bytes.len()].copy_from_slice(&bytes);
            let raw = u64::from_le_bytes(buf);
            if is_unsigned(&c_type) {
                raw.to_string()
            } else {
                let shift = 64 - 8 * bytes.len() as u32;
                (((raw << shift) as i64) >> shift).to_string()
            }
        }
        Kind::Float { .. } if bytes.len() == 4 => {
            let f = f32::from_le_bytes(bytes[..4].try_into().unwrap());
            if is_long(f.into()) {
                format!("{f:e}")
            } else {
                f.to_string()
            }
        }
        Kind::Float { .. } if bytes.len() == 8 => {
            let f = f64::from_le_bytes(bytes[..8].try_into().unwrap());
            if is_long(f) {
                format!("{f:e}")
            } else {
                f.to_string()
            }
        }
        _ => format!("0x{hex}"),
    }
}
