use {
    super::*,
    std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
    },
};

// ---- Static Send/Sync assertions ----

const _: () = {
    const fn assert_send<T: Send>() {}
    const fn assert_sync<T: Sync>() {}
    assert_send::<PerwLock<u32>>();
    assert_sync::<PerwLock<u32>>();
    assert_send::<PerwLockReadPermit<u32>>();
    assert_sync::<PerwLockReadPermit<u32>>();
    assert_send::<PerwLockWritePermit<u32>>();
    assert_sync::<PerwLockWritePermit<u32>>();
};

// ---- Basic read / write ----

#[test]
fn try_read_returns_value() {
    let lock = PerwLock::new(42_u32);
    let guard = lock.try_read().expect("read should succeed");
    assert_eq!(*guard, 42);
}

#[test]
fn try_write_allows_mutation() {
    let lock = PerwLock::new(0_u32);
    {
        let mut guard = lock.try_write().expect("write should succeed");
        *guard = 100;
    }
    let guard = lock
        .try_read()
        .expect("read should succeed after write released");
    assert_eq!(*guard, 100);
}

#[test]
fn multiple_concurrent_reads_succeed() {
    let lock = PerwLock::new(7_u32);
    let r1 = lock.try_read().expect("first read");
    let r2 = lock.try_read().expect("second read");
    let r3 = lock.try_read().expect("third read");
    assert_eq!(*r1, 7);
    assert_eq!(*r2, 7);
    assert_eq!(*r3, 7);
}

// ---- Mutual exclusion between reads and writes ----

#[test]
fn read_guard_blocks_write_guard() {
    let lock = PerwLock::new(0_u32);
    let _r = lock.try_read().expect("read should succeed");
    assert!(matches!(
        lock.try_write(),
        Err(PerwLockError::Borrow(BorrowError::MutAfterRef))
    ));
}

#[test]
fn write_guard_blocks_read_guard() {
    let lock = PerwLock::new(0_u32);
    let _w = lock.try_write().expect("write should succeed");
    assert!(matches!(
        lock.try_read(),
        Err(PerwLockError::Borrow(BorrowError::RefAfterMut))
    ));
}

#[test]
fn write_guard_blocks_other_write_guard() {
    let lock = PerwLock::new(0_u32);
    let _w = lock.try_write().expect("write should succeed");
    assert!(matches!(
        lock.try_write(),
        Err(PerwLockError::Borrow(BorrowError::MutAfterMut))
    ));
}

// ---- Guard drop releases the permit ----

#[test]
fn dropping_read_guard_allows_write() {
    let lock = PerwLock::new(0_u32);
    let r = lock.try_read().expect("read");
    drop(r);
    let _w = lock.try_write().expect("write after read dropped");
}

#[test]
fn dropping_write_guard_allows_read() {
    let lock = PerwLock::new(0_u32);
    let w = lock.try_write().expect("write");
    drop(w);
    let _r = lock.try_read().expect("read after write dropped");
}

#[test]
fn dropping_all_read_guards_allows_write() {
    let lock = PerwLock::new(0_u32);
    let r1 = lock.try_read().expect("first read");
    let r2 = lock.try_read().expect("second read");
    // Still locked while either guard is alive.
    assert!(matches!(
        lock.try_write(),
        Err(PerwLockError::Borrow(BorrowError::MutAfterRef))
    ));
    drop(r1);
    assert!(matches!(
        lock.try_write(),
        Err(PerwLockError::Borrow(BorrowError::MutAfterRef))
    ));
    drop(r2);
    let _w = lock.try_write().expect("write after all reads dropped");
}

// ---- Permits ----

#[test]
fn read_permit_blocks_write_guard() {
    let lock = PerwLock::new(0_u32);
    let _p = lock.get_read_permit().expect("read permit");
    let result = lock.try_write();
    assert!(matches!(
        result,
        Err(PerwLockError::Borrow(BorrowError::MutAfterRef))
    ));
}

#[test]
fn write_permit_blocks_read_guard() {
    let lock = PerwLock::new(0_u32);
    let _p = lock.get_write_permit().expect("write permit");
    let result = lock.try_read();
    assert!(matches!(
        result,
        Err(PerwLockError::Borrow(BorrowError::RefAfterMut))
    ));
}

#[test]
fn write_permit_blocks_write_guard() {
    let lock = PerwLock::new(0_u32);
    let _p = lock.get_write_permit().expect("write permit");
    let result = lock.try_write();
    assert!(matches!(
        result,
        Err(PerwLockError::Borrow(BorrowError::MutAfterMut))
    ));
}

#[test]
fn read_permit_allows_other_reads() {
    let lock = PerwLock::new(0_u32);
    let _p1 = lock.get_read_permit().expect("read permit 1");
    let _p2 = lock.get_read_permit().expect("read permit 2");
    let _r = lock
        .try_read()
        .expect("concurrent read while permits exist");
}

#[test]
fn read_permit_blocks_write_permit() {
    let lock = PerwLock::new(0_u32);
    let _p = lock.get_read_permit().expect("read permit");
    let result = lock.get_write_permit();
    assert!(matches!(
        result,
        Err(PerwLockError::Borrow(BorrowError::MutAfterRef))
    ));
}

#[test]
fn write_permit_blocks_read_permit() {
    let lock = PerwLock::new(0_u32);
    let _p = lock.get_write_permit().expect("write permit");
    let result = lock.get_read_permit();
    assert!(matches!(
        result,
        Err(PerwLockError::Borrow(BorrowError::RefAfterMut))
    ));
}

#[test]
fn dropping_read_permit_allows_write() {
    let lock = PerwLock::new(0_u32);
    let p = lock.get_read_permit().expect("read permit");
    assert!(matches!(
        lock.try_write(),
        Err(PerwLockError::Borrow(BorrowError::MutAfterRef))
    ));
    drop(p);
    let _w = lock.try_write().expect("write after permit dropped");
}

#[test]
fn dropping_write_permit_allows_read() {
    let lock = PerwLock::new(0_u32);
    let p = lock.get_write_permit().expect("write permit");
    assert!(matches!(
        lock.try_read(),
        Err(PerwLockError::Borrow(BorrowError::RefAfterMut))
    ));
    drop(p);
    let _r = lock.try_read().expect("read after permit dropped");
}

#[test]
fn read_permit_try_read_returns_value() {
    let lock = PerwLock::new(99_u32);
    let permit = lock.get_read_permit().expect("read permit");
    let guard = permit.try_read().expect("guard from permit");
    assert_eq!(*guard, 99);
}

#[test]
fn write_permit_try_write_allows_mutation() {
    let lock = PerwLock::new(0_u32);
    let permit = lock.get_write_permit().expect("write permit");
    {
        let mut guard = permit.try_write().expect("guard from permit");
        *guard = 555;
    }
    // Permit still held — drop it before reading via the lock.
    drop(permit);
    let guard = lock.try_read().expect("read after permit dropped");
    assert_eq!(*guard, 555);
}

#[test]
fn read_permit_can_be_locked_multiple_times() {
    let lock = PerwLock::new(11_u32);
    let permit = lock.get_read_permit().expect("read permit");
    let g1 = permit.try_read().expect("first guard");
    let g2 = permit.try_read().expect("second guard from same permit");
    assert_eq!(*g1, 11);
    assert_eq!(*g2, 11);
}

#[test]
fn write_permit_can_be_locked_multiple_times() {
    let lock = PerwLock::new(11_u32);
    let permit = lock.get_write_permit().expect("read permit");
    let g1 = permit.try_write().expect("first guard");
    assert!(matches!(
        permit.try_write(),
        Err(PerwLockError::Borrow(BorrowError::MutAfterMut))
    ));
    assert_eq!(*g1, 11);
}

// ---- into_inner ----

#[test]
fn into_inner_returns_value_when_idle() {
    let lock = PerwLock::new(123_u32);
    assert_eq!(lock.into_inner(), Some(123));
}

#[test]
fn into_inner_succeeds_with_outstanding_permits() {
    // Permits hold a Weak reference, so into_inner is allowed to consume the lock.
    let lock = PerwLock::new(42_u32);
    let _read_permit = lock.get_read_permit().expect("read permit");
    // We can't have a write permit at the same time, so test the read case here.
    let value = lock.into_inner();
    assert_eq!(value, Some(42));
}

#[test]
fn into_inner_returns_none_when_arc_guard_outstanding() {
    let lock = PerwLock::new(42_u32);
    let permit = lock.get_read_permit().expect("read permit");
    let _guard = permit.try_read().expect("guard from permit");
    // The Arc-based guard keeps the inner value's Arc alive, so into_inner can't
    // unwrap it.
    assert!(lock.into_inner().is_none());
}

// ---- Behaviour when the lock is dropped ----

#[test]
fn permit_after_lock_drop_returns_borrow_after_drop() {
    let lock = PerwLock::new(7_u32);
    let read_permit = lock.get_read_permit().expect("read permit");
    drop(lock);
    let result = read_permit.try_read();
    assert!(matches!(result, Err(PerwLockError::BorrowAfterDrop)));
}

#[test]
fn write_permit_after_lock_drop_returns_borrow_after_drop() {
    let lock = PerwLock::new(7_u32);
    let write_permit = lock.get_write_permit().expect("write permit");
    drop(lock);
    let result = write_permit.try_write();
    assert!(matches!(result, Err(PerwLockError::BorrowAfterDrop)));
}

#[test]
fn arc_guard_outlives_lock() {
    // A guard obtained through a permit keeps the value alive after the lock is dropped.
    let lock = PerwLock::new(321_u32);
    let permit = lock.get_read_permit().expect("read permit");
    let guard = permit.try_read().expect("guard from permit");
    drop(lock);
    drop(permit);
    assert_eq!(*guard, 321);
}

// ---- Cross-thread usage ----

#[test]
fn permits_are_send_across_threads() {
    let lock = PerwLock::new(0_u32);
    let write_permit = lock.get_write_permit().expect("write permit");
    let handle = thread::spawn(move || {
        let mut guard = write_permit.try_write().expect("write on other thread");
        *guard = 999;
    });
    handle.join().expect("join writer");
    let guard = lock.try_read().expect("read after writer thread finished");
    assert_eq!(*guard, 999);
}

#[test]
fn multiple_threads_can_hold_read_permits_concurrently() {
    const N: usize = 8;
    let lock = Arc::new(PerwLock::new(0_u32));
    // Pre-take read permits on the main thread to ensure they coexist.
    let mut permits: Vec<PerwLockReadPermit<u32>> = (0..N)
        .map(|_| lock.get_read_permit().expect("read permit"))
        .collect();
    let observed = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..N {
        let permit = permits.pop().expect("permit");
        let observed = Arc::clone(&observed);
        handles.push(thread::spawn(move || {
            let g = permit.try_read().expect("read via permit");
            let _ = *g; // touch the value
            observed.fetch_add(1, Ordering::SeqCst);
        }));
    }
    for h in handles {
        h.join().expect("join");
    }
    assert_eq!(observed.load(Ordering::SeqCst), N);
    // Now no permits are outstanding, so a write should succeed.
    let _w = lock.try_write().expect("write after all permits dropped");
}

// ---- PermitCounter low-level behaviour (covered indirectly) ----

#[test]
fn rapid_acquire_release_cycle() {
    let lock = PerwLock::new(0_u32);
    for _ in 0..100 {
        let g = lock.try_read().expect("read");
        drop(g);
        let mut w = lock.try_write().expect("write");
        *w += 1;
        drop(w);
    }
    let g = lock.try_read().expect("final read");
    assert_eq!(*g, 100);
}
