//! Allocators with a budget of live allocations.
//!
//! This crate is motivated from a problem we faced in `image`. By its nature the code deals with
//! untrusted data on a system with limited resources. There is also a dispatch into codec plugins,
//! some registered at runtime, and we would strongly prefer a pit of success for developers. To
//! allow the safe running of such dynamic code, `image` exposes a configuration stage where a
//! maximum memory use can be defined at runtime. This was previously largely advisory due to the
//! difficulty of enforcing it and the difficulty of integrating assurances. The stabilization of
//! `Allocator` in `1.100` now gives us a shared vocabulary for dynamically sized containers.
//!
//! ## Usage
//!
//! TBD.
//!
//! ## Non-goals and Goals
//!
//! We want to make it ergonomic to do limited allocations right, not forbid allocations. This crate
//! is meant to be used in conjunction with other tools such as clippy's `disallowed_methods`, so
//! each user crate should tailor the boundary accordingly.
//!
//! Conversely, this implies we also must accept that some interfaces may use allocations internally
//! but not take an `Allocator` argument (or not the one we have). In such cases the approach may be
//! defining a constant limit up-front and enforcing it with an [`Account::guard`].
#![no_std]
extern crate alloc;

#[cfg(not(feature = "portable-atomic"))]
mod sync {
    pub(crate) use core::sync::atomic::AtomicUsize;
}

#[cfg(feature = "portable-atomic")]
mod sync {
    pub(crate) use portable_atomic::AtomicUsize;
}

use core::{
    alloc::{AllocError, Allocator, Layout},
    ptr,
};

use crate::sync::AtomicUsize;
use alloc::sync::Arc;

/// Shared access to some amount of memory, to be consumed for allocations.
#[derive(Clone)]
pub struct Account {
    budget: Arc<BudgetInner>,
}

impl Account {
    pub fn with_alloc<A>(self, a: A) -> AccountAlloc<A>
    where
        A: Allocator,
    {
        AccountAlloc {
            account: self,
            alloc: a,
        }
    }

    /// Load a snapshot of the remaining budget.
    pub fn fetch_remaining(&self) -> usize {
        self.budget.ctr.load(core::sync::atomic::Ordering::Relaxed)
    }

    /// Acquire some bytes from the budget without performing a memory allocation.
    pub fn guard(&self, size: usize) -> Result<AccountGuard, AllocError> {
        if self.budget.acquire_exact(size) {
            Ok(AccountGuard {
                account: self.clone(),
                size,
            })
        } else {
            Err(AllocError)
        }
    }

    /// Acquire some bytes from the budget without performing a memory allocation.
    pub fn acquire_unguarded(&self, size: usize) -> Result<(), AllocError> {
        self.budget.acquire_exact(size).ok_or(AllocError)
    }

    /// Release some previously acquired bytes.
    pub fn release_unguarded(&self, size: usize) {
        self.budget.release(size);
    }
}

/// Own some amount of the memory budget, releasing it when dropped.
pub struct AccountGuard {
    account: Account,
    size: usize,
}

impl AccountGuard {
    /// How many bytes of the budget are owned by this guard.
    #[must_use = "This method does nothing on its own."]
    pub fn owned_bytes(&self) -> usize {
        self.size
    }

    /// Release this guard, without returning the bytes to the budget.
    ///
    /// This method is called as [`AccountGuard::release`]. You're not expected to call this as a
    /// method chain immediately after acquiring a guard. Use [`Account::acquire_unguarded`]
    /// instead.
    pub fn release(mut this: Self) -> Account {
        this.size = 0;
        // Not optimal but this way we do not need to use any `unsafe` code. We'd like to
        // destructure the `this` value but it has `Drop`. There's some ideas for providing that in
        // the language by an explicit `ManuallyDrop` but nothing concrete or stable (as of 1.101).
        this.account.clone()
    }
}

impl Drop for AccountGuard {
    fn drop(&mut self) {
        self.account.budget.release(self.size);
    }
}

/// Enforces the budget of an [`Account`] before allocating from a wrapped allocator.
pub struct AccountAlloc<A> {
    account: Account,
    alloc: A,
}

impl<A> AccountAlloc<A> {
    /// Get a reference to the underlying account.
    ///
    /// Many containers expose by-reference access to their allocators (e.g. [`Vec::allocator`]).
    /// You can generally not acquire a mutable reference. This method helps you retain the account
    /// for sharing it to another allocator, linking the budgets, or reserving some bytes without
    /// making an actual allocation.
    pub fn account(&self) -> &Account {
        &self.account
    }
}

unsafe impl<A> Allocator for AccountAlloc<A>
where
    A: Allocator,
{
    fn allocate(&self, layout: Layout) -> Result<ptr::NonNull<[u8]>, AllocError> {
        let size = layout.size();

        if !self.account.budget.acquire_exact(size) {
            return Err(AllocError);
        }

        match self.alloc.allocate(layout) {
            Ok(ptr) => {
                // We must not allow overallocation, otherwise `deallocate` would overflow the
                // budget as it trusts the `layout` argument to be the consumed budget. If we want
                // to support overallocation, we must acquire more budget afterwards.
                Ok(ptr::NonNull::slice_from_raw_parts(ptr.cast(), size))
            }
            Err(e) => {
                self.account.budget.release(size);
                Err(e)
            }
        }
    }

    unsafe fn deallocate(&self, ptr: core::ptr::NonNull<u8>, layout: core::alloc::Layout) {
        self.account.budget.release(layout.size());
        unsafe { self.alloc.deallocate(ptr, layout) }
    }
}

struct BudgetInner {
    ctr: AtomicUsize,
}

impl BudgetInner {
    pub(crate) fn acquire_exact(&self, size: usize) -> bool {
        let mut old = self.ctr.load(core::sync::atomic::Ordering::Relaxed);
        loop {
            let Some(new) = old.checked_sub(size) else {
                return false;
            };

            match self.ctr.compare_exchange_weak(
                old,
                new,
                core::sync::atomic::Ordering::Relaxed,
                core::sync::atomic::Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(x) => old = x,
            }
        }
    }

    fn release(&self, size: usize) {
        self.ctr
            .fetch_add(size, core::sync::atomic::Ordering::Relaxed);
    }
}

/// A designation of an allocation budget.
///
/// The shared equivalent is [`Account`].
pub struct Budget {
    /// An *owned* `Arc`.
    inner: Arc<BudgetInner>,
}

impl Budget {
    pub fn new(ctr: usize) -> Self {
        Self {
            inner: Arc::new(BudgetInner {
                ctr: AtomicUsize::new(ctr),
            }),
        }
    }

    pub fn get_mut(&mut self) -> &mut usize {
        let ctr = &mut Arc::get_mut(&mut self.inner)
            .expect("Budget is always unshared")
            .ctr;
        ctr.get_mut()
    }

    /// Use this budget as an account, that can be cloned.
    pub fn into_account(self) -> Account {
        Account { budget: self.inner }
    }
}
