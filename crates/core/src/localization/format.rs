use std::fmt::Write;
use std::sync::OnceLock;

use crate::Timestamp;
use crate::time::Civil;

/// How the PC's region writes a date (`d`) or a time (`t`). This crate has no Windows in it, so
/// the program says how (see `nostos_sys::time::init`); until it does, both are culture-neutral.
static REGIONAL: OnceLock<fn(Civil, &str) -> Option<String>> = OnceLock::new();

pub fn set_regional_dates(write: fn(Civil, &str) -> Option<String>) {
    let _ = REGIONAL.set(write);
}

/// `d` is a date, `t` a time without its seconds, `g` both.
pub fn regional(when: Civil, format: &str) -> String {
    let Civil { year, month, day, hour, minute, .. } = when;
    match format {
        "d" | "t" => match REGIONAL.get().and_then(|write| write(when, format)) {
            Some(text) => text,
            None if format == "d" => format!("{month:02}/{day:02}/{year:04}"),
            None => format!("{hour:02}:{minute:02}"),
        },
        _ => format!("{} {}", regional(when, "d"), regional(when, "t")),
    }
}

/// A value to fill into a text.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Text(String),
    Int(i64),
    Float(f64),
    /// As a clock on the wall shows it.
    Date(Civil),
}

impl From<&str> for Arg {
    fn from(v: &str) -> Self {
        Self::Text(v.into())
    }
}

impl From<String> for Arg {
    fn from(v: String) -> Self {
        Self::Text(v)
    }
}

impl From<&String> for Arg {
    fn from(v: &String) -> Self {
        Self::Text(v.clone())
    }
}

impl From<f64> for Arg {
    fn from(v: f64) -> Self {
        Self::Float(v)
    }
}

impl From<Civil> for Arg {
    fn from(v: Civil) -> Self {
        Self::Date(v)
    }
}

/// In local time.
impl From<Timestamp> for Arg {
    fn from(v: Timestamp) -> Self {
        Self::Date(v.local())
    }
}

macro_rules! whole_numbers {
    ($($t:ty)*) => {$(
        impl From<$t> for Arg {
            fn from(v: $t) -> Self {
                Self::Int(v as i64)
            }
        }
    )*};
}

whole_numbers!(i32 i64 u8 u16 u32 u64 usize);

impl Arg {
    /// The formats the tables use: `N0` groups thousands, for dates see [`regional`].
    fn write(&self, out: &mut String, format: &str) {
        let _ = match (self, format) {
            (Self::Text(v), _) => out.write_str(v),
            (Self::Int(v), "N0") => out.write_str(&grouped(*v)),
            (Self::Float(v), "N0") => out.write_str(&grouped(v.round() as i64)),
            (Self::Int(v), _) => write!(out, "{v}"),
            (Self::Float(v), _) => write!(out, "{v}"),
            (Self::Date(d), _) => out.write_str(&regional(*d, format)),
        };
    }
}

/// 1234567 as "1,234,567".
fn grouped(v: i64) -> String {
    let digits = v.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() * 4 / 3 + 1);
    if v < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `{0}` and `{1:N0}` replaced, `{{` and `}}` as single braces. `None` when the text is malformed
/// or asks for a value that was not given.
pub(super) fn fill(text: &str, args: &[Arg]) -> Option<String> {
    let mut out = String::with_capacity(text.len() + 16 * args.len());
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let brace = &rest[at..=at];
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix(brace) {
            out.push_str(brace);
            rest = after;
            continue;
        }
        if brace == "}" {
            return None;
        }
        let (hole, after) = rest.split_once('}')?;
        let (index, format) = hole.split_once(':').unwrap_or((hole, ""));
        args.get(index.trim().parse::<usize>().ok()?)?.write(&mut out, format);
        rest = after;
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_filled_in_as_dotnet_does_without_a_culture() {
        let date = Timestamp::parse("2026-12-07T09:05:03Z").unwrap().utc();
        let args = [Arg::from("C:"), 1_234_567.into(), 2.5.into(), date.into(), (-1000).into()];
        for (text, expected) in [
            ("{0} {1}", "C: 1234567"),
            ("{1:N0}, {2:N0}, {4:N0}", "1,234,567, 3, -1,000"),
            ("{2} von {2}", "2.5 von 2.5"),
            ("{3:d}|{3:t}|{3:g}", "12/07/2026|09:05|12/07/2026 09:05"),
            ("{{{0}}}", "{C:}"),
            ("no holes", "no holes"),
        ] {
            assert_eq!(fill(text, &args).as_deref(), Some(expected), "{text}");
        }
        for bad in ["{9}", "{x}", "{0", "a } b"] {
            assert_eq!(fill(bad, &args), None, "{bad}");
        }
    }
}
