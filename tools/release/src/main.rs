//! Maintainer tooling for cutting a release: generate the signing key, and sign a checksum file
//! with it. Nothing here ships to anybody; the product never references this crate.

mod key;

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use key::{SigningKey, encode_base64};
use nostos_core::updates::release_integrity::decode_signature;
use nostos_core::{Error, Result, base64};
use nostos_sys::crypto::verify_p256;

const USAGE: &str = "\
Release tooling. Run from the repository root with `cargo run -p release -- <verb>`.

  keygen --out <file>
      Generate the ECDSA P-256 release signing key. Prints the PUBLIC half to paste into
      crates/core/src/updates/release_integrity.rs, and writes the PRIVATE half to <file>, to
      store as the repository secret NOSTOS_SIGNING_KEY. Run this once, ever.

  sign --checksums <file> (--key-file <file> | --key-env <VAR>)
      Write <file>.sig: a base64 ECDSA signature over the checksum file's exact bytes.

  verify --checksums <file> --signature <file> --public-key <base64>
      Check a signature the way the updater will. Use it before publishing.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verb = args.first().map(|v| v.to_ascii_lowercase()).unwrap_or_default();
    let rest = args.get(1..).unwrap_or_default();
    let done = match verb.as_str() {
        "keygen" => keygen(rest),
        "sign" => sign(rest),
        "verify" => verify(rest),
        _ => {
            eprint!("{USAGE}");
            Ok(2)
        }
    };
    ExitCode::from(done.unwrap_or_else(|e| {
        eprintln!("{verb}: {e}");
        1
    }))
}

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a.strip_prefix("--").is_some_and(|a| a.eq_ignore_ascii_case(name)))?;
    args.get(at + 1).map(String::as_str)
}

fn keygen(args: &[String]) -> Result<u8> {
    let Some(path) = arg(args, "out") else {
        eprintln!("keygen: --out <file> is required. The private key is written there and never printed.");
        return Ok(2);
    };
    let key = SigningKey::generate()?;
    // Never over an existing file, which may be the only copy of the key in use. No newline at
    // the end: the file is stored as the secret exactly as it is.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| Error { message: format!("cannot create '{path}': {e}"), ..e.into() })?;
    file.write_all(key.to_pem().as_bytes())?;

    println!(
        "
PUBLIC KEY - paste into crates/core/src/updates/release_integrity.rs and commit:

    pub const SIGNING_PUBLIC_KEY_BASE64: &str = \"{public}\";

PRIVATE KEY - written to {path}

  Back it up somewhere durable first: a GitHub secret is write-only,
  so once it is set this file is the only copy you will ever have.

  Then store it as the repository secret. In PowerShell:
      gh secret set NOSTOS_SIGNING_KEY --body (Get-Content \"{path}\" -Raw)

  In bash, or cmd:
      gh secret set NOSTOS_SIGNING_KEY < \"{path}\"

Changing this key later orphans everyone on an older build: their copy will refuse
releases signed by the new key. Back the private half up somewhere durable.
",
        public = encode_base64(&key.public_key_info()),
    );
    Ok(0)
}

fn sign(args: &[String]) -> Result<u8> {
    let Some(checksums) = arg(args, "checksums").filter(|path| Path::new(path).is_file()) else {
        eprintln!("sign: --checksums <file> is required and must exist.");
        return Ok(2);
    };
    let pem = match (arg(args, "key-file"), arg(args, "key-env")) {
        (Some(file), _) => std::fs::read_to_string(file)?,
        (None, Some(variable)) => std::env::var(variable).unwrap_or_default(),
        (None, None) => String::new(),
    };
    if pem.trim().is_empty() {
        eprintln!("sign: give --key-file <file> or --key-env <VAR>.");
        return Ok(2);
    }

    // The file's raw bytes: read as text and encoded again, the signature would depend on this
    // machine's line endings.
    let content = std::fs::read(checksums)?;
    let key = SigningKey::from_pem(&pem)?;
    let signature = key.sign(&content)?;
    if !verify_p256(&key.public_key_info(), &content, &signature) {
        return Err(Error::other("the new signature does not verify; is the key damaged?"));
    }

    let output = format!("{checksums}.sig");
    std::fs::write(&output, encode_base64(&signature))?;
    println!("signed  {output}");
    Ok(0)
}

fn verify(args: &[String]) -> Result<u8> {
    let (Some(checksums), Some(signature), Some(public_key)) =
        (arg(args, "checksums"), arg(args, "signature"), arg(args, "public-key"))
    else {
        eprintln!("verify: --checksums, --signature and --public-key are all required.");
        return Ok(2);
    };
    let content = std::fs::read(checksums)?;
    let signature = decode_signature(&std::fs::read(signature)?);
    let ok = base64::decode(public_key).is_some_and(|key| verify_p256(&key, &content, &signature));
    println!("{}", if ok { "signature verifies" } else { "SIGNATURE DOES NOT VERIFY" });
    Ok(u8::from(!ok))
}
