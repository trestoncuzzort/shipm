//! Numbers of which several byte patterns are one value.
//!
//! The model checker works with values, a real program with bytes. It takes
//! any byte but 0 for a `_Bool` that is true, where no C program stores one
//! but 1 and the sanitizers stop at any other. And to it all NaNs are one
//! number, where the machine keeps the bytes of one operand, and which one
//! hangs on the order the compiler writes them in. Neither is a difference
//! between two versions. So a `_Bool` that is true is 1 in every input that a
//! program runs on, one that the model checker proposes for a difference
//! included; and to the runs that stand behind a `same`, all NaNs are one.

use std::collections::{BTreeMap, BTreeSet};

use crate::cbmc::CbmcResult;
use crate::model::InputValue;
use crate::replay::{ReplayRun, DURING};

/// The inputs and the results of one function that are such numbers, or
/// arrays of them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Numbers {
    booleans: BTreeSet<String>,
    /// How many bytes one has, by the name of the result.
    floats: BTreeMap<String, usize>,
}

impl Numbers {
    /// A number of the type `c_type`, without typedefs, or an array of them:
    /// `input` is what a replay reads it as, and `result` what a run reports
    /// it as afterwards.
    pub fn add(&mut self, input: &str, result: &str, c_type: &str) {
        match c_type {
            "_Bool" | "bool" => {
                self.booleans.insert(input.to_string());
            }
            "float" | "double" => {
                self.floats.insert(result.to_string(), if c_type == "float" { 4 } else { 8 });
            }
            _ => {}
        }
    }

    /// Every `_Bool` that is true as 1, in the inputs the model checker
    /// proposes. The model itself keeps every byte, so this leaves nothing
    /// unlooked at: what shows only on another byte (the code reads it as an
    /// `unsigned char`) is a proposal that no replay confirms.
    pub fn store(&self, found: &mut CbmcResult) {
        for property in &mut found.properties {
            self.store_in(&mut property.inputs);
        }
    }

    fn store_in(&self, input: &mut [InputValue]) {
        for value in input.iter_mut().filter(|value| self.booleans.contains(&value.name)) {
            value.bytes_hex = each(&value.bytes_hex, 1, |byte| if byte == "00" { "00" } else { "01" });
        }
    }

    /// `inputs` with every `_Bool` that is true as 1, each only once.
    pub fn stored(&self, inputs: &[Vec<InputValue>]) -> Vec<Vec<InputValue>> {
        let mut stored: Vec<Vec<InputValue>> = Vec::new();
        for input in inputs {
            let mut input = input.clone();
            self.store_in(&mut input);
            if !stored.contains(&input) {
                stored.push(input);
            }
        }
        stored
    }

    /// `run` with every NaN in a result as the same one. What the function
    /// returns is written so already.
    pub fn one_nan(&self, mut run: ReplayRun) -> ReplayRun {
        for (name, hex) in &mut run.values {
            // What a global held during a call, `during.f.g`, is that global's.
            let during = name.strip_prefix(DURING).and_then(|name| name.rsplit('.').next());
            let result = during.map_or(name.clone(), |global| format!("global.{global}"));
            if let Some(size) = self.floats.get(&result) {
                *hex = each(hex, *size, |number| if is_nan(number) { &NAN[..number.len()] } else { number });
            }
        }
        run
    }
}

/// More digits than any number here has.
const NAN: &str = "ffffffffffffffff";

/// `hex` with each number of `size` bytes in it replaced.
fn each<'a>(hex: &'a str, size: usize, by: impl Fn(&'a str) -> &'a str) -> String {
    let digits = 2 * size;
    let whole = hex.is_ascii() && hex.len().is_multiple_of(digits);
    match whole {
        true => (0..hex.len() / digits).map(|k| by(&hex[k * digits..(k + 1) * digits])).collect(),
        false => hex.to_string(),
    }
}

/// Whether the bytes of a float or a double, the lowest first, are a NaN.
fn is_nan(hex: &str) -> bool {
    let bytes = hex.as_bytes().chunks(2).rev().map(|two| std::str::from_utf8(two).unwrap_or_default());
    match u64::from_str_radix(&bytes.collect::<String>(), 16) {
        Ok(bits) if hex.len() == 8 => f32::from_bits(bits as u32).is_nan(),
        Ok(bits) => f64::from_bits(bits).is_nan(),
        Err(_) => false,
    }
}
