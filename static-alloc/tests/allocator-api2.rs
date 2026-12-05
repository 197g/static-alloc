extern crate alloc;
use alloc as astd;

use astd::vec::Vec;
use core::alloc::Layout;
use static_alloc::{Bump, leaked::LeakBox, unsync};

#[test]
fn local_vector() {
    let storage = Bump::<[u8; 128]>::uninit();

    let mut v = Vec::<u8, _>::new_in(&storage);
    assert_eq!(v.len(), 0);
    v.extend(0..64);
    assert_eq!(v.len(), 64);

    assert!(
        v.try_reserve(64).is_err(),
        "Reserved more space than available"
    );

    let _ = v.as_mut_slice();
    assert!(v.capacity() <= 128);
}

#[test]
fn unsync_vector() {
    let storage = unsync::Bump::<[u8; 128]>::uninit();

    let mut v = Vec::<u8, _>::new_in(&storage);
    assert_eq!(v.len(), 0);
    v.extend(0..64);
    assert_eq!(v.len(), 64);

    assert!(
        v.try_reserve(64).is_err(),
        "Reserved more space than available"
    );

    let _ = v.as_mut_slice();
    assert!(v.capacity() <= 128);
}

#[test]
fn unsized_leak_box() {
    let storage = Bump::<[u8; 128]>::uninit();
    let boxed = astd::boxed::Box::new_in("look, a &str", &storage);
    // `std`'s box is `Unsize` so we can coerce it to a `Box<dyn Display>` while retaining the
    // allocator. Then that box can be readily converted into our own `LeakBox` to erase the
    // allocator handle and type. This leaves us with a pure dyn-trait object pointer and its
    // lifetime.
    let _decay: LeakBox<'_, dyn core::fmt::Display> =
        LeakBox::from(boxed as astd::boxed::Box<dyn core::fmt::Display, _>);
}

#[test]
fn convert_leaked_vec() {
    let storage = unsync::Bump::<[u8; 128]>::uninit();

    let mut v = Vec::<u8, _>::with_capacity_in(64, &storage);
    v.extend(0u8..32);
    assert_eq!(v.len(), 32);
    assert_eq!(v.capacity(), 64);

    let leaked: LeakBox<'_, [u8]> = LeakBox::from(v);

    assert_eq!(
        leaked.len(),
        32,
        "Leak box only references initialized elements"
    );

    assert!(
        leaked
            .iter()
            .enumerate()
            .all(|(idx, &v)| idx == usize::from(v))
    );
}

#[test]
fn convert_empty_vec() {
    let storage = unsync::Bump::<[u8; 128]>::uninit();
    // This non-allocating vector won't necessarily use the pointer by the allocator. That's fine,
    // let's just verify that this still works and that miri can catch soundness problems (e.g
    // provenance being incorrect despite this being a zero-length region).
    let v = Vec::<u8, _>::with_capacity_in(0, &storage);
    assert_eq!(v.capacity(), 0);
    let leaked: LeakBox<'_, [u8]> = LeakBox::from(v);
    assert_eq!(leaked.len(), 0);
}

#[test]
fn shrink_to_fit() {
    let storage = unsync::Bump::<[u8; 64]>::uninit();

    let mut v = Vec::<u8, _>::with_capacity_in(64, &storage);
    v.extend(0u8..32);
    assert_eq!(v.len(), 32);
    assert_eq!(v.capacity(), 64);

    // The allocator makes this cheap and shrinks in place.
    v.shrink_to_fit();
    assert_eq!(v.len(), 32);
    assert_eq!(v.capacity(), 32);
}

#[test]
fn shrink_and_align_up() {
    let storage = unsync::Bump::<[u8; 64]>::uninit();

    // Cause an allocation that ensures the next align-1 will not be aligned to 8.
    let (base, _) = Box::into_raw_with_allocator(Box::new_in(0u8, &storage));
    let mut v = Vec::<u8, _>::new_in(&storage);

    // The alignment offset is from the `base` itself but `v` starts at the next byte after it, so
    // if we extend it by that many bytes we are unaligned exactly 1 after that alignment.
    v.try_reserve_exact(base.align_offset(8))
        .expect("Allocator should have enough space to reserve");

    let mut boxed = Box::new_in(0u8, &storage);
    *boxed = 1;

    let (ptr, allocator) = Box::into_raw_with_allocator(boxed);
    assert_eq!(ptr.align_offset(8), 7, "Allocator should unalign to 8");

    let ptr = core::ptr::NonNull::new(ptr).expect("Allocator should not return null");
    let new_layout = Layout::from_size_align(1, 8).unwrap();

    let old_addr = ptr.as_ptr().addr();
    let mut new_ptr =
        // There is no stable function to do this for us.
        unsafe { std::alloc::Allocator::shrink(&allocator, ptr, Layout::new::<u8>(), new_layout) }
            .expect("Allocator shrinks in place, we have enough room")
            .cast::<u8>();

    assert_eq!(new_ptr.align_offset(8), 0, "Allocator must align to 8");

    assert_ne!(
        old_addr,
        new_ptr.as_ptr().addr(),
        "Allocator can not shrink in place"
    );

    let boxed = unsafe { new_ptr.as_mut() };
    assert_eq!(*boxed, 1, "Allocator must preserve contents when shrinking");
}

#[test]
fn shrink_and_align_inplace() {
    let storage = unsync::Bump::<[u8; 64]>::uninit();

    // Cause an allocation that ensures the next align-1 will not be aligned to 8.
    let (base, _) = Box::into_raw_with_allocator(Box::new_in(0u8, &storage));
    let mut v = Vec::<u8, _>::new_in(&storage);

    // The alignment offset is from the `base` itself but `v` starts at the next byte after it, so
    // if we extend it by that many bytes we are unaligned exactly 1 after that alignment.
    v.try_reserve_exact(base.align_offset(8))
        .expect("Allocator should have enough space to reserve");

    let mut boxed = Box::new_in([0u8; 8], &storage);
    *boxed = [0, 1, 2, 3, 4, 5, 6, 7];
    let old_layout = Layout::for_value(boxed.as_ref());

    let (ptr, allocator) = Box::into_raw_with_allocator(boxed);
    assert_ne!(ptr.align_offset(8), 0, "Allocator should unalign to 8");

    let ptr = core::ptr::NonNull::new(ptr)
        .expect("Allocator should not return null")
        .cast::<u8>();
    // We know the exact alignment offset to align `4` is exactly `3` bytes, shrinking this
    // allocation by at least that number ensures it can be done in-place.
    let new_layout = Layout::from_size_align(4, 4).unwrap();

    let old_addr = ptr.as_ptr().addr();
    let mut new_ptr =
        // There is no stable function to do this for us.
        unsafe { std::alloc::Allocator::shrink(&allocator, ptr, old_layout, new_layout) }
            .expect("Allocator shrinks in place, we have enough room");

    assert_eq!(
        new_ptr.cast::<u8>().align_offset(4),
        0,
        "Allocator must align to 8"
    );

    assert_eq!(
        new_ptr.as_ptr().addr(),
        old_addr + 3,
        "Allocator must shrink in place"
    );

    let boxed = unsafe { new_ptr.as_mut() };

    assert_eq!(
        *boxed,
        [0, 1, 2, 3],
        "Allocator must preserve contents when shrinking"
    );
}
