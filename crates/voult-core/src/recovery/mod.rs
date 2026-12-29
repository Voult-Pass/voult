//! The recovery file: a one-page PDF holding the recovery secret and vault id.
//! Ported from `packages/vault-core/src/{recovery-pdf,crypto}.ts`.

mod code;
mod pdf;

use std::io::Read;

use zeroize::Zeroizing;

pub use code::{format_code, parse_code};
pub use pdf::{MAX_FILE, RecoveryFile, RecoveryFileError, build, parse};

/// The longest vault name kept in a file name. File systems allow 255 bytes.
const NAME_CHARS: usize = 64;
const NAME_BYTES: usize = 200;

/// The name a recovery file is offered under: `voult-recovery-<name>.pdf`, so
/// that the files of several vaults do not replace each other in one folder.
/// No part of the vault id is in it, which would leak into backups and search
/// indexes.
///
/// The name may come from another computer, so it is cleaned: it cannot leave
/// the folder, hide the file or change how the rest of the file name reads.
pub fn file_name(vault_name: &str) -> String {
    let mut name = String::new();
    let mut leading = true;
    for c in vault_name.trim().chars().take(NAME_CHARS) {
        leading &= c == '.';
        let c = match c {
            '/' | '\\' => '-',
            // A leading dot hides the file.
            '.' if leading => '-',
            // Controls, and the marks that reorder text on screen.
            c if c.is_control() => '-',
            '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '-',
            c => c,
        };
        if name.len() + c.len_utf8() > NAME_BYTES {
            break;
        }
        name.push(c);
    }
    match name.trim_end() {
        "" => "voult-recovery.pdf".to_owned(),
        name => format!("voult-recovery-{name}.pdf"),
    }
}

/// How a capped read ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadEnd {
    Complete,
    TooLarge,
    Failed,
}

/// Reads at most `cap` bytes into a buffer that is wiped on drop. Used for
/// every inflated stream (here and by the importers), where the plaintext may
/// hold secrets and the input may be a zip bomb.
pub(crate) fn read_wiped(mut reader: impl Read, cap: usize) -> (Zeroizing<Vec<u8>>, ReadEnd) {
    let mut out = Zeroizing::new(Vec::new());
    let mut chunk = Zeroizing::new([0u8; 8192]);
    loop {
        let n = match reader.read(&mut chunk[..]) {
            Ok(0) => return (out, ReadEnd::Complete),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return (out, ReadEnd::Failed),
        };
        let needed = out.len().saturating_add(n);
        let Some(read) = chunk.get(..n) else {
            return (out, ReadEnd::Failed);
        };
        if needed > cap {
            return (out, ReadEnd::TooLarge);
        }
        if needed > out.capacity() {
            // Grow by hand: `Vec` reallocation would leave an unwiped copy.
            let size = needed.max(out.capacity().saturating_mul(2)).min(cap);
            let mut bigger = Zeroizing::new(Vec::with_capacity(size));
            bigger.extend_from_slice(&out);
            out = bigger;
        }
        out.extend_from_slice(read);
    }
}
