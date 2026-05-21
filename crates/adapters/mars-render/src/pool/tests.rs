#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use tiny_skia::Pixmap as SkPixmap;

use super::{MAX_DEPTH_PER_SIZE, acquire, release};

fn fresh(w: u32, h: u32) -> SkPixmap {
    SkPixmap::new(w, h).expect("alloc pixmap")
}

#[test]
fn acquire_on_empty_pool_returns_none() {
    assert!(acquire(64, 64).is_none());
}

#[test]
fn release_then_acquire_returns_buffer() {
    let pm = fresh(128, 128);
    let addr = pm.data().as_ptr() as usize;
    release(pm);
    let got = acquire(128, 128).expect("pool hit");
    assert_eq!(got.data().as_ptr() as usize, addr, "same allocation reused");
}

#[test]
fn pool_keys_by_size() {
    release(fresh(100, 100));
    assert!(acquire(100, 200).is_none(), "wrong size must not hit");
    assert!(acquire(100, 100).is_some());
}

#[test]
fn pool_depth_is_bounded() {
    for _ in 0..(MAX_DEPTH_PER_SIZE + 4) {
        release(fresh(32, 32));
    }
    let mut popped = 0;
    while acquire(32, 32).is_some() {
        popped += 1;
    }
    assert_eq!(
        popped, MAX_DEPTH_PER_SIZE,
        "pool must cap depth at {MAX_DEPTH_PER_SIZE}"
    );
}
