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
}

pub struct AccountAlloc<A> {
    account: Account,
    alloc: A,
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
