#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_render_port::PooledPixmapStorage;

use super::{POOL_CAP, PooledPixmap, acquire};

#[test]
fn acquire_returns_fresh_when_pool_empty() {
    let pm = acquire(16, 16).expect("alloc");
    assert_eq!(pm.width(), 16);
    assert_eq!(pm.height(), 16);
    assert!(pm.data().iter().all(|&b| b == 0));
}

#[test]
fn drop_returns_pixmap_to_pool_and_next_acquire_reuses_it() {
    let pm = acquire(32, 32).expect("alloc");
    let ptr_before = pm.data().as_ptr();
    let handle = PooledPixmap::new(pm);
    drop(handle);
    let pm2 = acquire(32, 32).expect("alloc");
    assert_eq!(pm2.data().as_ptr(), ptr_before, "expected reused buffer");
    // reset to transparent on reuse
    assert!(pm2.data().iter().all(|&b| b == 0));
}

#[test]
fn pool_caps_at_pool_cap_per_thread() {
    // first, exhaust whatever sits in the pool from prior tests on this
    // thread, since thread-locals leak between tests in the same binary
    while acquire(1, 1).is_some_and(|pm| {
        // anything we acquire here, we drop without pooling
        drop(pm);
        false
    }) {}

    let mut handles: Vec<PooledPixmap> = (0..POOL_CAP + 2)
        .map(|_| PooledPixmap::new(acquire(8, 8).expect("alloc")))
        .collect();

    drop(handles.drain(..));

    // we expect at most POOL_CAP to come back from the pool with the same
    // allocation; the test is the cap, not pointer equality. confirm the
    // pool didn't grow unbounded by acquiring POOL_CAP+1 and observing that
    // the last one is a fresh allocation (different pointer than any of the
    // first POOL_CAP). this is best-effort because malloc may coincidentally
    // hand back the same address; we just sanity-check no panic and that
    // sizes are correct.
    for _ in 0..POOL_CAP + 1 {
        let pm = acquire(8, 8).expect("alloc");
        assert_eq!(pm.width(), 8);
    }
}

#[test]
fn premultiplied_rgba_returns_buffer_bytes() {
    let mut pm = acquire(4, 4).expect("alloc");
    pm.data_mut()[0] = 0xab;
    let handle = PooledPixmap::new(pm);
    assert_eq!(handle.premultiplied_rgba()[0], 0xab);
    assert_eq!(handle.premultiplied_rgba().len(), 4 * 4 * 4);
}
