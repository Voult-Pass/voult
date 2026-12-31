//! What a handler leaves on the stack after it returns: hash and cipher states,
//! argument spills, copies the compiler made. None of it is wiped by a `Drop`,
//! so the engine loop wipes the stack below itself after everything it runs.

use std::mem::MaybeUninit;

/// Deeper than any handler goes; the engine thread's stack is far larger.
const DEPTH: usize = 512 * 1024;

/// Zeroes the `DEPTH` bytes of stack under the caller's frame.
#[inline(never)]
pub(crate) fn wipe_below() {
    let mut area = MaybeUninit::<[u8; DEPTH]>::uninit();
    // SAFETY: writes `DEPTH` bytes into a local of that size. `explicit_bzero`
    // is not removed by the optimiser although nothing reads them.
    unsafe { libc::explicit_bzero(area.as_mut_ptr().cast(), DEPTH) }
}

#[cfg(test)]
mod tests {
    use std::hint::black_box;

    use voult_core::crypto::{DeviceKeys, Principal, hpke_seal};

    use super::*;

    const AREA: usize = 4 * 1024 * 1024;
    const EDGE: usize = 64 * 1024;
    const MARK: u8 = 0xa5;

    /// Marks the `AREA` bytes of stack under the caller's frame.
    #[inline(never)]
    fn mark_below() {
        let mut area = MaybeUninit::<[u8; AREA]>::uninit();
        // SAFETY: writes `AREA` bytes into a local of that size.
        unsafe { area.as_mut_ptr().cast::<u8>().write_bytes(MARK, AREA) };
        black_box(&mut area);
    }

    /// How far under the caller's frame the marks are gone.
    #[inline(never)]
    fn used_below() -> usize {
        let mut area = MaybeUninit::<[u8; AREA]>::uninit();
        let start: *const u8 = black_box(&mut area).as_ptr().cast();
        // SAFETY: inside the local. It is stack that `mark_below` wrote, and
        // `read_volatile` keeps the compiler from assuming anything about it.
        // The lowest part is skipped: the frames of these two functions differ.
        let kept = (EDGE..AREA).take_while(|&i| unsafe { start.add(i).read_volatile() } == MARK);
        AREA - EDGE - kept.count()
    }

    #[inline(never)]
    fn depth_of(work: &dyn Fn()) -> usize {
        mark_below();
        work();
        used_below()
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
                assert!(depth > 1024 && depth < DEPTH / 2, "{name}: {depth}");
            }
        };
        let thread = std::thread::Builder::new().stack_size(3 * AREA);
        thread.spawn(measure).unwrap().join().unwrap();
    }
}
