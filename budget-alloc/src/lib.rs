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
//! See [`docs`] for details.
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
#![cfg_attr(docsrs, feature(doc_cfg))]
#![deny(missing_docs)]
extern crate alloc;

#[cfg(not(feature = "portable-atomic"))]
mod sync {
    pub(crate) use core::sync::atomic::AtomicUsize;
}

#[cfg(feature = "portable-atomic")]
mod sync {
    pub(crate) use portable_atomic::AtomicUsize;
}

/// A module with standalone guides and documentation.
#[cfg(doc)]
#[cfg_attr(docsrs, doc(cfg(doc)))]
pub mod docs {
    /// The Readme markdown file from the crate.
    ///
    #[doc = include_str!("../Readme.md")]
    pub const README: () = {};
}

use core::{
    alloc::{AllocError, Allocator, Layout},
    ops::Range,
    ptr,
};

use crate::sync::AtomicUsize;
use alloc::sync::Arc;

/// Shared access to some amount of memory, to be consumed for allocations.
///
/// This implements equality (and hashing) by verifying if two accounts refer to the same underlying
/// budget.
#[derive(Clone)]
pub struct Account {
    budget: Arc<BudgetInner>,
}

impl Account {
    /// Create an allocator, budgeted with this account.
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
    ///
    /// Returns an `Err` if the request is larger than the remaining budget of if it is larger than
    /// Rust allows for allocations. Otherwise, returns an [`AccountGuard`] that will release the
    /// acquired bytes back to the budget when it is dropped.
    ///
    /// The guard retains the number of bytes of a successful allocation. This certifies that the
    /// request would be a valid layout.
    pub fn guard(&self, req: MemoryRequest) -> Result<AccountGuard, AllocError> {
        let size = Layout::try_from(req)?.size();
        self.budget.acquire_many(size).ok_or(AllocError)?;
        Ok(AccountGuard {
            account: self.clone(),
            size,
        })
    }

    /// Steal some bytes from the budget.
    ///
    /// Returns an `Err` if the request is larger than the remaining budget of if it is larger than
    /// Rust allows for allocations. This won't perform a memory allocation and also won't release
    /// any memory back by itself. See [`Self::release_unguarded`].
    ///
    /// ## Usage
    ///
    /// ```
    /// use budget_alloc::{Budget, MemoryRequest};
    ///
    /// let account = Budget::new(100).into_account();
    /// let request = MemoryRequest::array::<u8>(50);
    ///
    /// let layout = account.acquire_unguarded(request).unwrap();
    /// assert_eq!(layout.size(), 50);
    /// assert_eq!(account.fetch_remaining(), 50);
    /// ```
    ///
    /// ```
    /// use budget_alloc::{Budget, MemoryRequest};
    ///
    /// let account = Budget::new(100).into_account();
    /// let request = MemoryRequest::array::<u8>(150);
    /// // Request larger than budget.
    /// assert!(account.acquire_unguarded(request).is_err());
    /// // Request larger than address space.
    /// let request = MemoryRequest::array::<u8>(usize::MAX);
    /// assert!(account.acquire_unguarded(request).is_err());
    /// ```
    pub fn acquire_unguarded(&self, req: MemoryRequest) -> Result<Layout, AllocError> {
        let layout = Layout::try_from(req)?;
        self.budget
            .acquire_many(layout.size())
            .then_some(layout)
            .ok_or(AllocError)
    }

    /// Release some previously acquired bytes.
    ///
    /// This makes no attempt to validate the size, or if it's been previously acquired correctly.
    /// You should only call this with the number of bytes owned from [`Account::acquire_unguarded`]
    /// or with the guarded bytes after [`AccountGuard::release`]. Otherwise, may increase the
    /// budget arbitrarily (and potentially overflow it).
    ///
    /// ## Usage
    ///
    /// ```
    /// use budget_alloc::{Budget, MemoryRequest};
    ///
    /// let account = Budget::new(100).into_account();
    /// let request = MemoryRequest::array::<u8>(50);
    ///
    /// let layout = account.acquire_unguarded(request).unwrap();
    /// assert_eq!(layout.size(), 50);
    ///
    /// // Later ..
    /// account.release_unguarded(layout.size());
    /// assert_eq!(account.fetch_remaining(), 100);
    /// ```
    pub fn release_unguarded(&self, size: usize) {
        self.budget.release(size);
    }

    /// Acquire some bytes, only if the shared budget at the time of acquisition is `budget`.
    ///
    /// This will never loop internally and instead allows a very weak but precise update of the
    /// internal budget. Most useful if you're sure the account is currently not shared across
    /// threads or synchronized externally, and you want to divide it into precise pieces.
    ///
    /// ## Usage
    ///
    /// ```
    /// use budget_alloc::{Budget, MemoryRequest};
    ///
    /// let account = Budget::new(100).into_account();
    /// let request = MemoryRequest::array::<u8>(50);
    ///
    /// let layout = account.acquire_exchange(request, 100).unwrap();
    /// assert_eq!(layout.owned_bytes(), 50);
    /// assert_eq!(account.fetch_remaining(), 50);
    /// ```
    ///
    /// However, this will fail:
    ///
    /// ```
    /// use budget_alloc::{Budget, MemoryRequest};
    ///
    /// let account = Budget::new(100).into_account();
    /// let request = MemoryRequest::array::<u8>(50);
    ///
    /// // Acquire a single bytes concurrently.
    /// let _ =account.acquire_unguarded(MemoryRequest::new::<u8>()).unwrap();
    ///
    /// // Fails, as budget is no longer 100.
    /// assert!(account.acquire_exchange(request, 100).is_err());
    /// assert_eq!(account.fetch_remaining(), 99);
    /// ```
    pub fn acquire_exchange(
        &self,
        req: MemoryRequest,
        budget: usize,
    ) -> Result<AccountGuard, AllocError> {
        let size = Layout::try_from(req)?.size();
        let remain = budget.strict_sub(size);
        self.budget
            .acquire_exchange(remain..budget)
            .ok_or(AllocError)?;
        Ok(AccountGuard {
            account: self.clone(),
            size,
        })
    }
}

impl core::fmt::Debug for Account {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Account")
            .field("remaining", &self.fetch_remaining())
            .finish()
    }
}

impl core::cmp::PartialEq for Account {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.budget, &other.budget)
    }
}

impl core::cmp::Eq for Account {}

impl core::hash::Hash for Account {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.budget).hash(state);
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
///
/// ## Future extensions
///
/// This should derive [`AllocatorClone`](`core::alloc::AllocatorClone`) and
/// [`StaticAllocator`](`core::alloc::StaticAllocator`) when those are stabilized. Since we do not
/// influence drop order or allocator equivalence by proxying *all* calls related to existing
/// allocations, both of these should be straightforward to justify.
#[derive(Clone, Debug)]
pub struct AccountAlloc<A: ?Sized> {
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
    ///
    /// [`Vec::allocator`]: alloc::vec::Vec::allocator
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

        if !self.account.budget.acquire_many(size) {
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
    pub(crate) fn acquire_many(&self, size: usize) -> bool {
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

    pub(crate) fn acquire_exchange(&self, size: Range<usize>) -> bool {
        self.ctr
            .compare_exchange(
                size.end,
                size.start,
                core::sync::atomic::Ordering::Relaxed,
                core::sync::atomic::Ordering::Relaxed,
            )
            .is_ok()
    }

    fn release(&self, size: usize) {
        self.ctr
            .fetch_add(size, core::sync::atomic::Ordering::Relaxed);
    }
}

/// A designation of an allocation budget.
///
/// After the definition of the budgeted bytes, this can be turned into an [`Account`], a shared
/// and synchronized handle that can be attached to an allocator or used by itself. This is
/// a build, use [`Self::into_account`] when ready.
///
/// Creating a budget allocates the budget tracking state as a small value in an
/// [`Arc`](`alloc::sync::Arc`). It will always use the global allocator for this. All further
/// operations, including on the [`Account`]  only increment and decrement its reference counts but
/// do not allocate themselves except for deallocating the `Arc` when the last handle is dropped.
///
/// ## Usage
///
/// ```
/// use budget_alloc::Budget;
///
/// let account = Budget::new(1 << 10).into_account();
/// assert_eq!(account.fetch_remaining(), 1 << 10);
/// ```
pub struct Budget {
    /// An *owned* `Arc`.
    inner: Arc<BudgetInner>,
}

impl Budget {
    /// Create a budget with an initial number of bytes.
    ///
    /// This will allocate a small number of bytes with the global allocator. No further bytes are
    /// allocate with later methods unless explicitly indicated.
    pub fn new(ctr: usize) -> Self {
        Self {
            inner: Arc::new(BudgetInner {
                ctr: AtomicUsize::new(ctr),
            }),
        }
    }

    /// Modify the budgeted number of bytes.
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

impl core::fmt::Debug for Budget {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("Budget")
            .field(&self.inner.ctr.load(core::sync::atomic::Ordering::Relaxed))
            .finish()
    }
}

/// A total byte requirement for values, internalizes overflows until allocations.
///
/// This is complementary to [`Layout`](`core::alloc::Layout`), which describes the layout of a
/// value that can be allocated. Constructing a layout is a fallible operation: the Rust language
/// requires that allocations _padded to their alignment_ fit into `isize::MAX` bytes (so at most
/// half the address space) and many combinators can overflow this limit.  Especially for budgeting
/// allocators we intend to treat any violations as simple allocation errors, not a separate error
/// path, as they present just another way of requesting too many resources. Handling the size is
/// however somewhat subtle.
///
/// This type wraps an _option_ of a layout that fits into the address space. Using the combinators
/// on this type will internally propagate any overflows. Using this value as a request to a
/// budgeted allocator then fails with `AllocError` if such an overflow occurred _before_ any other
/// operations, such as acquiring from the budget or real memory from the underlying allocator. This
/// ensures that custom allocations can be turned into budgeted allocations with only a single
/// allocation path that is likely already present.
///
/// ## Design notes
///
/// We strictly design this after [`core::alloc::Layout`]. Since that takes `&self` arguments on its
/// methods, we do as well despite mostly having copy operations.
#[derive(Clone, Copy)]
#[must_use = "This value is inert. The combinators return a new result and do not modify `self`."]
pub struct MemoryRequest {
    /// All values above `isize::MAX as usize` are considered equivalent.
    isize_usize: usize,
    align: usize,
}

impl MemoryRequest {
    /// Construct from a valid type.
    ///
    /// All well-formed types fit into the address space. Attempting to instantiate a type that is
    /// too large (e.g. `[u8; isize::MAX as usize]`) will always fail to compile. This is a
    /// short-hand for [`MemoryRequest::from_layout`].
    ///
    /// # Usage
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let req = MemoryRequest::new::<[u8; 65536]>();
    /// assert_eq!(req.size(), Some(65536));
    /// ```
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// fn hidden_error<T>() -> MemoryRequest {
    ///     // Unless `T` is a ZST, this array can not fit.
    ///     MemoryRequest::new::<[T; usize::MAX]>()
    /// }
    ///
    /// // This causes a zero-sized instantiation.
    /// let req = hidden_error::<()>();
    /// assert_eq!(req.size(), Some(0));
    /// ```
    ///
    /// ```compile_fail
    /// use budget_alloc::MemoryRequest;
    ///
    /// fn hidden_error<T>() -> MemoryRequest {
    ///     // Unless `T` is a ZST, this array can not fit.
    ///     MemoryRequest::new::<[T; usize::MAX]>()
    /// }
    ///
    /// // Causes an error by instantiating [u8; usize::MAX], a type with
    /// // `size_of::<[u8; usize::MAX]>() = usize::MAx > isize::MAX`.
    /// hidden_error::<u8>();
    /// ```
    pub fn new<T>() -> Self {
        Self {
            isize_usize: core::mem::size_of::<T>(),
            align: core::mem::align_of::<T>(),
        }
    }

    /// A memory request with a specified size and alignment.
    ///
    /// You may check if the request is violates the preconditions of [`Layout`] (and by extension,
    /// could not be allocated) by checking if [`Self::size`] is `None`.
    ///
    /// ## Panics
    ///
    /// This method panics when `align` is not a power of two.
    pub fn from_size_align(size: usize, align: usize) -> Self {
        assert!(align.is_power_of_two(), "Alignment must be a power of two");
        Self {
            isize_usize: size,
            align,
        }
    }

    /// Creates a layout describing the record for a `[T; n]`.
    ///
    /// In contrast to calling [`Self::new`] for the type this will not panic or cause a compile
    /// error if such an array (or slice) is a not well-formed type that fits into the address
    /// space. It will instad create an overflow representation if the size exceeds `isize::MAX`.
    ///
    /// ## Usage
    ///
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let req = MemoryRequest::array::<u8>(65536);
    /// assert_eq!(req.size(), Some(65536));
    /// ```
    ///
    /// The compile error from [`Self::new`] is now a runtime error representation:
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// fn no_more_error<T>() -> MemoryRequest {
    ///     // Unless `T` is a ZST, this array can not fit.
    ///     MemoryRequest::array::<T>(usize::MAX)
    /// }
    ///
    /// let zst = no_more_error::<()>();
    /// assert_eq!(zst.size(), Some(0));
    /// let overflow = no_more_error::<u8>();
    /// assert_eq!(overflow.size(), None);
    /// ```
    pub fn array<T>(count: usize) -> Self {
        Self::new::<T>().repeat_packed(count)
    }

    /// Construct from a layout.
    ///
    /// The [`Layout`] type verifies that the size fits into the address space. This is probably
    /// better than using [`Self::from_byte_count`], as the type avoids silently missing overflows,
    /// but you're encouraged to handle overflows within this type instead of as errors on the
    /// layout when requesting memory from a budgeted allocator.
    pub fn from_layout(layout: Layout) -> Self {
        Self {
            isize_usize: layout.size(),
            align: layout.align(),
        }
    }

    /// Construct from a requested number of bytes.
    ///
    /// You're encouraged to use the combinators on this type instead of performing arithmetic on
    /// the size directly. For instance, [`Self::align_to`], [`Self::repeat_packed`], and
    /// [`Self::extend_packed`] will internally track any overflows. Also, this constructor does
    /// indicate any alignment (so we assume `1`) even though alignment is part of the
    /// considerations of what makes a layout valid for the address space.
    ///
    /// ## Usage
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    /// let req = MemoryRequest::from_byte_count(65536);
    /// assert_eq!(req.size(), Some(65536));
    ///
    /// // More bytes than fit in an allocation.
    /// let overflow = MemoryRequest::from_byte_count(usize::MAX);
    /// assert_eq!(overflow.size(), None);
    /// ```
    pub fn from_byte_count(size: usize) -> Self {
        Self {
            isize_usize: size,
            align: 1,
        }
    }

    /// Increase the alignment of the layout.
    ///
    /// Note that this *may* overflow it. All valid Rust layouts are required to fit into the
    /// address space when padded to their alignment. Since method increases the alignment, it may
    /// case further padding to be required, blowing past the limit.
    ///
    /// Note that this method does not, by itself, pad the byte length of the request!
    ///
    /// ## Panics
    ///
    /// This method panics when `align` is not a power of two.
    ///
    /// ## Usage
    ///
    /// Using a `C` allocator will, by the standard, silently pad all allocations to the alignment
    /// of `void*`. We can account for this internally:
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let req = MemoryRequest::new::<u8>()
    ///     .align_to(align_of::<*const ()>())
    ///     .pad_to_align();
    /// assert!(req.size() >= Some(2));
    /// ```
    ///
    /// Intermediately, this creates the layout of a non-Rust type that is not padded to its own
    /// alignment.
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let overaligned = MemoryRequest::new::<u8>().align_to(align_of::<*const ()>());
    /// assert_eq!(overaligned.size(), Some(1));
    /// ```
    ///
    /// Padding to large boundaries, such as huge pages, can cause an overflow of the address space
    /// requirements. For instance, in a dramatic example, an alignment with only the
    /// most-significant bit set is invalid for any non-zero-sized value:
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let huge_align = !(isize::MAX as usize);
    /// let overflow = MemoryRequest::new::<u8>().align_to(huge_align);
    /// assert_eq!(overflow.size(), None);
    ///
    /// // ZSTs might be aligned to any boundary, still stay ZSTs.
    /// let empty = MemoryRequest::new::<()>().align_to(huge_align);
    /// assert_eq!(empty.size(), Some(0));
    /// ```
    pub fn align_to(&self, align: usize) -> Self {
        assert!(align.is_power_of_two(), "Alignment must be a power of two");

        Self {
            isize_usize: self.isize_usize,
            align: align.max(self.align),
        }
    }

    /// Pad the layout to its natural alignment.
    ///
    /// See [`Layout::pad_to_align`].
    ///
    /// Unlike [`Self::align_to`] this can not cause any valid layout to become invalid, as the
    /// requirement that this padding fits inside the address space is already a precondition of the
    /// validity of a layout.
    ///
    /// ## Usage
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let unaligned = MemoryRequest::from_size_align(1, 8);
    /// assert_eq!(unaligned.size(), Some(1));
    /// let padded = unaligned.pad_to_align();
    /// assert_eq!(padded.size(), Some(8));
    /// ```
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let unaligned = MemoryRequest::from_size_align(1, !(isize::MAX as usize));
    /// // Already an invalid layout!
    /// assert_eq!(unaligned.size(), None);
    /// let padded = unaligned.pad_to_align();
    /// // Still invalid.
    /// assert_eq!(padded.size(), None);
    /// ```
    #[must_use = "This method does nothing on its own."]
    pub fn pad_to_align(&self) -> Self {
        // If this was valid, this can not have overflowed.
        let size = self
            .isize_usize
            .checked_next_multiple_of(self.align)
            .unwrap_or(usize::MAX);

        Self {
            isize_usize: size,
            align: self.align,
        }
    }

    /// Repeat this type as-if for a slice of `count` elements.
    ///
    ///
    /// This is analogous to [`Layout::repeat`], but internalizes the overflow. Repeating an invalid
    /// layout zero times results in a __valid__ layout of size `0`.
    ///
    /// ## Usage
    ///
    /// As a notable detail, the last element is not padded to its alignment.
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let unaligned = MemoryRequest::from_size_align(1, 8);
    /// assert_eq!(unaligned.size(), Some(1));
    ///
    /// let repeated = unaligned.repeat(3);
    /// assert_eq!(repeated.size(), Some(17));
    /// ```
    ///
    /// An empty array may cause a previously invalid layout to become valid.
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let invalid = MemoryRequest::array::<u8>(usize::MAX);
    /// assert_eq!(invalid.size(), None);
    /// let empty = invalid.repeat(0);
    /// assert_eq!(empty.size(), Some(0));
    /// ```
    pub fn repeat(&self, count: usize) -> Self {
        // We do *not* pad the last element, but every element is placed at a stride that's padded
        // to the alignment.
        if let Some(start) = count.checked_sub(1) {
            self.pad_to_align().repeat_packed(start).extend(*self)
        } else {
            // `count == 0`.
            Self {
                isize_usize: 0,
                align: self.align,
            }
        }
    }

    /// Repeat the current length `count` times, as-if for a packed slice.
    ///
    /// This is analogous to [`Layout::repeat_packed`], but internalizes the overflow. Note that
    /// repeating an invalid layout zero times results in a __valid__ layout of size `0`.
    ///
    /// ## Usage
    ///
    /// ```
    /// use budget_alloc::MemoryRequest;
    ///
    /// let unaligned = MemoryRequest::from_size_align(1, 8);
    /// assert_eq!(unaligned.size(), Some(1));
    ///
    /// let repeated = unaligned.repeat_packed(3);
    /// assert_eq!(repeated.size(), Some(3));
    ///
    /// assert_eq!(unaligned.pad_to_align(), repeated.pad_to_align());
    /// ```
    #[must_use = "This method does nothing on its own."]
    pub fn repeat_packed(&self, count: usize) -> Self {
        Self {
            // Overflowing into a size that would fit into the address space itself, but does not
            // fit when padded to the alignment is handled by normalization.
            isize_usize: self.isize_usize.saturating_mul(count),
            align: self.align,
        }
    }

    /// See [`Layout::extend`].
    ///
    /// This does not return any offsets, as offsets might be invalid.
    #[must_use = "This method does nothing on its own."]
    pub fn extend(&self, other: Self) -> Self {
        self.align_to(other.align)
            .pad_to_align()
            .extend_packed(other)
    }

    /// Add another request to this one, as-if for a packed tuple.
    ///
    /// This is analogous to [`Layout::extend_packed`], but internalizes the overflow. The alignment
    /// of `other` is ignored.
    #[must_use = "This method does nothing on its own."]
    pub fn extend_packed(&self, other: Self) -> Self {
        Self {
            isize_usize: self.isize_usize.saturating_add(other.isize_usize),
            align: self.align,
        }
    }

    /// Return the number of bytes, if it potentially fits into a single allocation.
    pub fn size(self) -> Option<usize> {
        if self.isize_usize < self.padding_based_size_bound() {
            Some(self.isize_usize)
        } else {
            None
        }
    }

    /// Return the number of bytes as an offset, if it potentially fits into a single allocation.
    pub fn byte_offset(self) -> Option<isize> {
        if self.isize_usize < self.padding_based_size_bound() {
            assert!(self.isize_usize <= isize::MAX as usize);
            Some(self.isize_usize as isize)
        } else {
            None
        }
    }

    fn padding_based_size_bound(&self) -> usize {
        const ISIZE_MAX_USIZE: usize = isize::MAX as usize + 1;
        // Anything not smaller than `bound` would overflow the address space when padded to the
        // alignment. That is, such a layout is invalid. We treat them all alike and normalize those
        // sizes to that exact value.
        (ISIZE_MAX_USIZE - self.align) + 1
    }

    fn normalize(self) -> (usize, usize) {
        let bound = self.padding_based_size_bound();
        (self.isize_usize.min(bound), self.align)
    }
}

impl core::cmp::PartialEq for MemoryRequest {
    fn eq(&self, other: &Self) -> bool {
        self.normalize() == other.normalize()
    }
}

impl core::cmp::Eq for MemoryRequest {}

impl core::fmt::Debug for MemoryRequest {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MemoryRequest")
            .field("size", &self.size())
            .field("align", &self.align)
            .finish()
    }
}

/// Conversion returns `AllocError`, assuming that you might use it as part of an allocator
/// implementation. We do not preserve all details relevant to `LayoutError` anyways, the value is
/// lossy for invalid layouts.
///
/// This conversion succeeds if [`Layout::size`] is `Some`, and fails if it is `None`.
impl TryFrom<MemoryRequest> for Layout {
    type Error = AllocError;

    fn try_from(value: MemoryRequest) -> Result<Self, Self::Error> {
        match Layout::from_size_align(value.isize_usize, value.align) {
            Ok(layout) => {
                debug_assert_eq!(value.size(), Some(layout.size()));
                Ok(layout)
            }
            Err(_) => {
                debug_assert!(value.size().is_none());
                Err(AllocError)
            }
        }
    }
}
