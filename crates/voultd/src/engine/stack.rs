//! What a handler leaves on the stack after it returns: hash and cipher states,
//! argument spills, copies the compiler made. None of it is wiped by a `Drop`,
//! so the engine loop wipes the stack below itself after everything it runs.
//! The network threads hold private keys only while this computer joins a vault;
//! what they do with them goes through [`wiped`].

use std::mem::MaybeUninit;

/// Deeper than any handler goes; the engine thread's stack is larger. Signing
/// takes about 240 KB (ML-DSA unpacks its key and its matrix there).
const DEPTH: usize = 1024 * 1024;

/// Zeroes the `DEPTH` bytes of stack under the caller's frame.
#[inline(never)]
pub(crate) fn wipe_below() {
    let mut area = MaybeUninit::<[u8; DEPTH]>::uninit();
    // SAFETY: writes `DEPTH` bytes into a local of that size. `explicit_bzero`
    // is not removed by the optimiser although nothing reads them.
    unsafe { libc::explicit_bzero(area.as_mut_ptr().cast(), DEPTH) }
}

/// Runs `work` in a frame of its own and wipes the stack it used. For threads
/// without a loop that wipes: a network thread may sleep for days with what the
/// last task left on its stack.
pub(crate) fn wiped<T>(work: impl FnOnce() -> T) -> T {
    // Not inlined, so that all of it lies below this frame.
    #[inline(never)]
    fn run<T>(work: impl FnOnce() -> T) -> T {
        work()
    }
    let result = run(work);
    wipe_below();
    result
}

#[cfg(test)]
mod tests {
    use std::hint::black_box;

    use voult_core::crypto::{DeviceKeys, Principal, hpke_seal};

    use super::*;

    /// What is marked, from `NEAR` below a frame down to `AREA` below it. The
    /// first part belongs to whatever writes and reads the marks.
    const AREA: usize = 4 * 1024 * 1024;
    const NEAR: usize = 4096;
    const MARK: u8 = 0xa5;

    /// Overwrites the stack under this frame. Not through a local array: an
    /// unoptimised build copies one while it makes it.
    #[inline(never)]
    fn mark_below(frame: *mut u8) {
        // SAFETY: the caller's thread has far more stack than `AREA`, all of it
        // mapped, and nothing below the frames in use holds anything.
        unsafe { frame.sub(AREA).write_bytes(MARK, AREA - NEAR) }
    }

    /// How far under the frame the marks are gone.
    #[inline(never)]
    fn used_below(frame: *const u8) -> usize {
        // SAFETY: as in `mark_below`, which wrote these bytes.
        let marked = |depth: usize| unsafe { frame.sub(depth).read_volatile() } == MARK;
        let mut depth = AREA;
        while depth > NEAR && marked(depth) {
            depth -= 1;
        }
        depth
    }

    #[inline(never)]
    fn depth_of(work: &dyn Fn()) -> usize {
        let mut here = 0u8;
        let frame = black_box(&raw mut here);
        mark_below(frame);
        work();
        used_below(frame)
    }

    /// The unpacked ML-DSA key is 4 KB of secrets and the matrices beside it are
    /// far larger, all on the stack. The wipe has to reach under them.
    #[test]
    fn the_wipe_reaches_below_signing_and_opening() {
        let measure = || {
            let keys = DeviceKeys::generate();
            let kem = keys.kem_pub();
            let sealed = hpke_seal(&kem, "info", b"", &[7; 32]).unwrap();
            let work: [(&str, &dyn Fn()); 4] = [
                ("making keys", &|| drop(black_box(keys.pubs()))),
                ("signing", &|| {
                    black_box(keys.sign("context", b"message"));
                }),
                ("sealing", &|| {
                    black_box(hpke_seal(&kem, "info", b"", &[7; 32]).unwrap());
                }),
                ("opening", &|| {
                    black_box(keys.hpke_open("info", b"", &sealed).unwrap());
                }),
            ];
            for (name, work) in work {
                let depth = depth_of(work);
                println!("{name}: {depth} bytes");
                // Room for the frames of a handler above it.
                assert!(depth > NEAR && depth < DEPTH / 2, "{name}: {depth}");
            }
        };
        let thread = std::thread::Builder::new().stack_size(3 * AREA);
        thread.spawn(measure).unwrap().join().unwrap();
    }
}
