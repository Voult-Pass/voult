#![no_main]
use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use voult_core::crypto::{DevicePubs, EpochKey};
use voult_core::frame::{Frame, FrameKind};
use voult_core::graph::Graph;
use voult_core::testkit::identity;

/// A real key (the genesis device of the seeds), so that both halves of a
/// signature get checked. Made once: an ML-DSA key is not free.
static KEY: LazyLock<DevicePubs> = LazyLock::new(|| identity(2).pubs());

fuzz_target!(|data: &[u8]| {
    let Ok(frame) = Frame::parse(data.to_vec()) else {
        return;
    };
    assert_eq!(frame.bytes(), data);
    assert!(frame.body().len() < data.len());
    let _ = frame.verify_signature(&KEY.sign);
    let _ = frame.open(&EpochKey::random());
    if frame.header().kind == FrameKind::Data {
        let _ = Frame::max_plain_len(frame.header());
    }
    // A parsed frame is also a candidate genesis.
    let _ = Graph::new(frame);
});
