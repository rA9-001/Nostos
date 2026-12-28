//! Turns the two string tables into one sorted static array, so the program neither carries the
//! JSON nor parses it: a lookup is a binary search in read-only memory.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let mut table: BTreeMap<String, [Option<String>; 2]> = BTreeMap::new();
    for (i, code) in ["en", "de"].iter().enumerate() {
        let path = format!("src/localization/{code}.json");
        println!("cargo:rerun-if-changed={path}");
        let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let parser = Parser { rest: text.trim_start_matches('\u{feff}'), path: &path };
        for (key, value) in parser.table() {
            table.entry(key).or_default()[i] = Some(value);
        }
    }

    let mut code = format!("static TABLE: [(&str, [Option<&str>; 2]); {}] = [\n", table.len());
    for (key, values) in &table {
        writeln!(code, "    ({key:?}, {values:?}),").unwrap();
    }
    code.push_str("];\n");
    fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join("strings.rs"), code).unwrap();
}

/// Reads a flat JSON object of strings, with `//` comments and trailing commas.
struct Parser<'a> {
    rest: &'a str,
    path: &'a str,
}

impl Parser<'_> {
    fn table(mut self) -> Vec<(String, String)> {
        let mut entries = Vec::new();
        self.expect('{');
        while self.peek() != '}' {
            let key = self.string();
            self.expect(':');
            entries.push((key, self.string()));
            if self.peek() == ',' {
                self.expect(',');
            }
        }
        entries
    }

    fn fail(&self, what: &str) -> ! {
        panic!("{}: {what} at {:?}", self.path, self.rest.chars().take(60).collect::<String>())
    }

    /// The next character that is neither white space nor in a comment.
    fn peek(&mut self) -> char {
        loop {
            self.rest = self.rest.trim_start();
            match self.rest.strip_prefix("//") {
                Some(comment) => self.rest = comment.split_once('\n').map_or("", |(_, rest)| rest),
                None => return self.rest.chars().next().unwrap_or_else(|| self.fail("unexpected end")),
            }
        }
    }

    fn expect(&mut self, c: char) {
        if self.peek() != c {
            self.fail(&format!("expected {c}"));
        }
        self.rest = &self.rest[c.len_utf8()..];
    }

    fn string(&mut self) -> String {
        self.expect('"');
        let mut out = String::new();
        loop {
            let c = self.next();
            match c {
                '"' => return out,
                '\\' => match self.next() {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    c @ ('"' | '\\' | '/') => out.push(c),
                    'u' => {
                        let hex: String = (0..4).map(|_| self.next()).collect();
                        let c = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32);
                        out.push(c.unwrap_or_else(|| self.fail("write that character as it is")));
                    }
                    _ => self.fail("unknown escape"),
                },
                '\n' => self.fail("a line break in a string"),
                c => out.push(c),
            }
        }
    }

    fn next(&mut self) -> char {
        let c = self.rest.chars().next().unwrap_or_else(|| self.fail("unexpected end"));
        self.rest = &self.rest[c.len_utf8()..];
        c
    }
}
