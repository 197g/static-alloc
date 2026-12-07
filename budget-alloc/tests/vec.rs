use budget_alloc::Budget;
use std::{alloc::Global, vec::Vec};

#[test]
fn capacities() {
    let alloc = Budget::new(8).into_account().with_alloc(Global);
    let mut vec = Vec::<u8, _>::new_in(alloc);
    assert_eq!(vec.capacity(), 0);
    assert!(vec.try_reserve(10).is_err());
    assert_eq!(vec.capacity(), 0);
    assert!(vec.try_reserve(8).is_ok());
    assert_eq!(vec.capacity(), 8);
}

/// Test that the same budget can be shared between allocators.
///
/// Part of this test could rely on current implementation behavior. We do not guarantee that
/// reallocation below will always fail though, we could specialize grow and shrink to atomically
/// acquire the difference between sizes in case of a reallocation. For now, however, those calls
/// will require both allocations to be live in an intermediate state.
#[test]
fn shared() {
    let account = Budget::new(10).into_account();
    let left = account.clone().with_alloc(Global);
    let right = account.clone().with_alloc(Global);

    let mut vecl = Vec::<u8, _>::new_in(left);
    let mut vecr = Vec::<u8, _>::new_in(right);

    vecl.reserve_exact(2);
    vecr.reserve_exact(4);

    // Actually exact, `Account` never over allocates
    assert_eq!(vecl.capacity(), 2);
    assert_eq!(vecr.capacity(), 4);

    vecl.resize(2, 0u8);
    vecr.resize(4, 0u8);

    // Note: reallocation requires a concurrent allocation of more than 13 bytes respectively. This
    // is because the old allocation still lives when trying to allocate the larger one. This detail
    // may change, so the numbers are chosen to also blow the elided budget.
    assert!(vecl.try_reserve_exact(7).is_err());
    assert!(vecr.try_reserve_exact(5).is_err());

    assert_eq!(account.fetch_remaining(), 10 - 2 - 4);
    assert!(vecl.try_reserve_exact(2).is_ok());
    assert_eq!(account.fetch_remaining(), 2);
    assert!(vecr.try_reserve(3).is_err());

    drop(vecl);
    assert_eq!(account.fetch_remaining(), 10 - 4);
    // 4 + 6 fits in all cases.
    assert!(vecr.try_reserve_exact(2).is_ok());
}

#[test]
fn canary_so_we_do_not_accidentally_make_realloc_work() {
    let alloc = Budget::new(8).into_account().with_alloc(Global);
    let mut vec = Vec::<u8, _>::new_in(alloc);
    assert!(vec.try_reserve_exact(4).is_ok());
    vec.resize(4, 0u8);

    // The defaulted `Allocator` implementation will require two allocations to live concurrently:
    // the 4 bytes already in `vec` and the new allocation of 8 bytes. This is a total of 12 bytes,
    // which exceeds the budget. If we specialize the method on the trait impl we could make this
    // work internally (but of course check if the specialization is actually correct).
    assert!(
        vec.try_reserve_exact(4).is_err(),
        "If this fails, it's time to update some comments."
    );
}
