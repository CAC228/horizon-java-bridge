//! Validate an existing journal and emit its re-serialized contents to stdout.
//! Never writes to the input file.
use relay_journal::{Journal, MAX_BYTES};
use std::io::{Read, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("expected journal file")?;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    let saved = Journal::read(&bytes)?.bytes()?;
    if Journal::read(&saved)?.bytes()? != saved {
        return Err("unstable round trip".into());
    }
    std::io::stdout().lock().write_all(&saved)?;
    Ok(())
}
