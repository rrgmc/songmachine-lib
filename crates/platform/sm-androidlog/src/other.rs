//! Off Android there is no Android log to write to. The type still compiles so that `drain_lines`
//! can be tested on the machine doing the building.

use std::ffi::CStr;

pub fn write_line(_tag: &CStr, _line: &[u8]) {}
