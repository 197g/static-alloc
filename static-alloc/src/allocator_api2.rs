use crate::{
    bump::{Bump, BumpSlice, BumpView, Level},
    unsync,
};

use core::{
    alloc::{AllocError, Allocator, Layout},
    cell,
    ptr::NonNull,
};

/// Safety: See `BumpView<'_>`.
///
/// All such are disjoint regions of memory unless `Bump::clear(&mut self)` is called which also
/// invalidates the blocks and is thus okay. Since any value of `Bump<T>` has size at most
/// `isize::MAX`, it's certified to be a well-formed type by it having a value of itself created,
/// this applies to all regions inside it, too.
unsafe impl<T> Allocator for &'_ Bump<T> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        Allocator::allocate(&self.as_view(), layout)
    }

    /// Safety:
    ///
    /// Does not invalidate any pointers.
    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    /// Safety by case distinction:
    ///
    /// If the old region is suitable for the new layout (that is, its alignment is proper), it is
    /// returned and the return value is current allocated, as follows from the caller requirements.
    ///
    /// If the old region is not suitable for the layout, a new region is created as if by
    /// `allocate`. On success its contents are that of overlap of the old region.
    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: passing along requirements. These two allocators serve the same allocations, a
        // property we permit for these two of our own types.
        unsafe { Allocator::shrink(&self.as_view(), ptr, old_layout, new_layout) }
    }
}

#[cfg(feature = "alloc")]
unsafe impl<T, A> Allocator for alloc::boxed::Box<Bump<T>, A>
where
    A: Allocator,
{
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        Allocator::allocate(&self.as_ref(), layout)
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: passing along requirements. These two allocators serve the same allocations, a
        // property we permit for these two of our own types.
        unsafe { Allocator::shrink(&self.as_ref(), ptr, old_layout, new_layout) }
    }
}

/// Safety: See `BumpView<'_>`.
///
/// You can not construct a value to `BumpSlice`.
unsafe impl Allocator for &'_ BumpSlice {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        Allocator::allocate(&self.as_view(), layout)
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: passing along requirements. These two allocators serve the same allocations, a
        // property we permit for these two of our own types.
        unsafe { Allocator::shrink(&self.as_view(), ptr, old_layout, new_layout) }
    }
}

#[cfg(feature = "alloc")]
unsafe impl<A> Allocator for alloc::boxed::Box<BumpSlice, A>
where
    A: Allocator,
{
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        Allocator::allocate(&self.as_ref(), layout)
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: passing along requirements. These two allocators serve the same allocations, a
        // property we permit for these two of our own types.
        unsafe { Allocator::shrink(&self.as_ref(), ptr, old_layout, new_layout) }
    }
}

/// Safety:
///
/// The currently allocated blocks, pointers passed via `allocate`, all point into the viewed region
/// which is valid at least until the shared reference expires.
///
/// To the best of my knowledge the methods are free of panics.
unsafe impl Allocator for BumpView<'_> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let len = layout.size();
        match self.get_layout(layout) {
            None => Err(AllocError),
            Some(allocation) => Ok(NonNull::slice_from_raw_parts(allocation.ptr, len)),
        }
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: Caller guarantees `ptr` was allocated from `self` (or equivalent, for transitive
        // use of this) which requires it to be valid and described by `old_layout`.
        match unsafe { shrink_in_place(ptr, old_layout, new_layout) } {
            Some(new_ptr) => Ok(new_ptr),
            None => {
                let dst = self.allocate(new_layout)?;
                // Safety: `dst` is a valid allocation of at least `new_layout.size()` bytes, and
                // `ptr` is a valid for `old_layout`. Per caller requirements `new_layout.size() <=
                // old_layout.size()`. We never deallocate the old allocation, we just consume its
                // ownership back into the arena.
                unsafe { ptr.copy_to_nonoverlapping(dst.cast(), new_layout.size()) };
                Ok(dst)
            }
        }
    }
}

unsafe impl<T> Allocator for &'_ unsync::Bump<T> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        <&'_ unsync::BumpSlice as Allocator>::allocate(&(self as &unsync::BumpSlice), layout)
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: passing along requirements. These two allocators serve the same allocations, a
        // property we permit for these two of our own types.
        unsafe {
            <&'_ unsync::BumpSlice as Allocator>::shrink(
                &(self as &unsync::BumpSlice),
                ptr,
                old_layout,
                new_layout,
            )
        }
    }
}

#[cfg(feature = "alloc")]
unsafe impl<T, A> Allocator for alloc::boxed::Box<unsync::Bump<T>, A>
where
    A: Allocator,
{
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        Allocator::allocate(&self.as_ref(), layout)
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: passing along requirements. These two allocators serve the same allocations, a
        // property we permit for these two of our own types.
        unsafe { Allocator::shrink(&self.as_ref(), ptr, old_layout, new_layout) }
    }
}

unsafe impl Allocator for &'_ unsync::BumpSlice {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let len = layout.size();
        match self.alloc(layout) {
            None => Err(AllocError),
            Some(allocation) => Ok(NonNull::slice_from_raw_parts(allocation, len)),
        }
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: Caller guarantees `ptr` was allocated from `self` (or equivalent, for transitive
        // use of this) which requires it to be valid and described by `old_layout`.
        match unsafe { shrink_in_place(ptr, old_layout, new_layout) } {
            Some(new_ptr) => Ok(new_ptr),
            None => {
                let dst = self.allocate(new_layout)?;
                // Safety: `dst` is a valid allocation of at least `new_layout.size()` bytes, and
                // `ptr` is a valid for `old_layout`. Per caller requirements `new_layout.size() <=
                // old_layout.size()`. We never deallocate the old allocation, we just consume its
                // ownership back into the arena.
                unsafe { ptr.copy_to_nonoverlapping(dst.cast(), new_layout.size()) };
                Ok(dst)
            }
        }
    }
}

#[cfg(feature = "alloc")]
unsafe impl<A> Allocator for alloc::boxed::Box<unsync::BumpSlice, A>
where
    A: Allocator,
{
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        Allocator::allocate(&self.as_ref(), layout)
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: passing along requirements. These two allocators serve the same allocations, a
        // property we permit for these two of our own types.
        unsafe { Allocator::shrink(&self.as_ref(), ptr, old_layout, new_layout) }
    }
}

/// Safety: caller must only call this on `ptr` point to a valid allocation with the fitting layout
/// `old_layout`. Returns a derived pointer into the same allocation on success.
unsafe fn shrink_in_place(
    ptr: NonNull<u8>,
    old_layout: Layout,
    new_layout: Layout,
) -> Option<NonNull<[u8]>> {
    debug_assert!(new_layout.size() <= old_layout.size());
    let len = new_layout.size();
    let offset = ptr.align_offset(new_layout.align());

    if offset > 0 {
        if old_layout
            .size()
            .checked_sub(offset)
            .is_none_or(|n| n < len)
        {
            // Won't fit in-place. Sorry.
            return None;
        }

        // Safety: in-bounds as we just verified that old layout has at least as many bytes as
        // offset, and the caller was required to pass a live allocation with corresponding
        // layout; implying that it also has that many bytes.
        let dst = unsafe { ptr.byte_add(offset) };
        // Safety: just verified that layout has at least `len` bytes after the offset so `dst`
        // also has provenance according to the caller's requirements.
        unsafe { ptr.copy_to(dst, len) };
        Some(NonNull::slice_from_raw_parts(dst, len))
    } else {
        Some(NonNull::slice_from_raw_parts(ptr, len))
    }
}

/// Wrapper around an allocator, that gathers stats about the underlying store while allocating.
///
/// The `allocator_api2` design intentionally avoids generics in its result types. Allocations in
/// the bump arena however provide some auxiliary information such as the usage level of the bump
/// before and after an allocation (at least a snapshot of it for a Sync allocator). This
/// information can be especially useful in case of an allocation failure but gather it separately
/// would be racy. Allocating with this wrapper avoids the race.
///
/// For these use cases you can replace the allocator handle with this wrapper. The wrapper is
/// [equivalent] to the underlying allocator.
///
/// [equivalent]: https://doc.rust-lang.org/stable/std/alloc/trait.Allocator.html#equivalent-allocators
///
/// # Usage
///
/// ```
/// use static_alloc::allocator_api2::WithAllocationInfo;
/// use static_alloc::bump::Bump;
/// ```
///
/// # Design
///
/// Interestingly, we could also provide per-call allocator configuration. For a `Bump` shared
/// between threads for instance there is an inner loop around a fallible CAS. A parameter could
/// constrain this loop to exit early on a case-by-case basis. It does not make too much sense to
/// enforce it for all allocations in the arena. You would often prefer to use a non-racy
/// thread-local arena in those cases (please open an issue if you have a use case). A handle
/// wrapper on the other hand would provide surgical amounts of control.
pub struct WithAllocationInfo<A> {
    /// The placement of the last allocation, as byte offset in the arena.
    allocation: cell::Cell<Level>,
    /// The observed usage of the allocator.
    observed_level: cell::Cell<Level>,
    /// We could have a type-erased other type where this is a direct `BumpView` instead. Making
    /// this work would require complicated generics though.
    inner: A,
}

impl<'lt, A: ?Sized> WithAllocationInfo<&'lt A> {
    /// Wrap an arena to gather stats.
    ///
    /// This does not constrain the type `A`. However, it can only be sensibly used with a
    /// [`Bump`](`crate::bump::Bump`) or [`BumpSlice`](`crate::bump::BumpSlice`) or the unsync
    /// [`BumpSlice`](`crate::unsync::BumpSlice`). It does *not* work with unsync's `Bump` due to
    /// current design differences. (It is implemented with Deref into a `BumpSlice` instead of a
    /// view used for both. This will post-monomorphization error which we do not want to hide).
    pub fn new(arena: &'lt A) -> Self {
        WithAllocationInfo {
            allocation: cell::Cell::new(Level(0)),
            observed_level: cell::Cell::new(Level(0)),
            inner: arena,
        }
    }
}

impl<A> WithAllocationInfo<A> {
    /// Query the consumed level observed by the last allocation call.
    ///
    /// The value is updated both on success and failure.
    ///
    /// # Usage
    ///
    /// You will get information about the consumed bytes with each attempted allocation.
    ///
    /// ```
    /// use static_alloc::allocator_api2::WithAllocationInfo;
    /// use static_alloc::bump::Bump;
    ///
    /// let arena =  Bump::<[usize; 4]>::uninit();
    /// let hdl = WithAllocationInfo::new(&arena);
    ///
    /// let mut vec = Vec::<u32, _>::with_capacity_in(1, hdl);
    /// assert_eq!(vec.allocator().last_observed_level().byte_offset(), 4);
    ///
    /// // This will not fit, and fail to allocate.
    /// vec.try_reserve(32);
    /// assert_eq!(vec.allocator().last_observed_level().byte_offset(), 4);
    ///
    /// // This will, reallocating the vector.
    /// vec.try_reserve_exact(2);
    /// assert_eq!(vec.allocator().last_observed_level().byte_offset(), 12);
    /// ```
    ///
    /// The information is updated also when the arena is used concurrently for another purpose,
    /// too.
    ///
    /// ```
    /// use static_alloc::allocator_api2::WithAllocationInfo;
    /// use static_alloc::bump::Bump;
    ///
    /// let arena =  Bump::<[usize; 4]>::uninit();
    /// let hdl = WithAllocationInfo::new(&arena);
    ///
    /// let mut vec = Vec::<u32, _>::new_in(hdl);
    /// let _ = arena.leak(0u32);
    ///
    /// // Afterwards exactly three `u32` allocator, the one leaked and the 2 reserved.
    /// vec.try_reserve_exact(2);
    /// assert_eq!(vec.allocator().last_observed_level().byte_offset(), 12);
    /// ```
    pub fn last_observed_level(&self) -> Level {
        self.observed_level.get()
    }

    /// Get the [`Level`] at which the last successful allocation sits.
    ///
    /// This is provided for all allocations, sized and unsized.
    ///
    /// # Usage
    ///
    /// ```
    /// use static_alloc::allocator_api2::WithAllocationInfo;
    /// use static_alloc::bump::Bump;
    ///
    /// let arena =  Bump::<[usize; 4]>::uninit();
    /// let hdl = WithAllocationInfo::new(&arena);
    ///
    /// let mut vec = Vec::<u32, _>::with_capacity_in(1, hdl);
    /// assert_eq!(vec.allocator().last_allocation_start().byte_offset(), 0);
    ///
    /// // This will reallocate the vector, after the previous one.
    /// vec.try_reserve_exact(2);
    /// assert_eq!(vec.allocator().last_allocation_start().byte_offset(), 4);
    /// ```
    pub fn last_allocation_start(&self) -> Level {
        self.allocation.get()
    }
}

unsafe impl<T> Allocator for WithAllocationInfo<&'_ Bump<T>> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let len = layout.size();
        match self.inner.as_view().try_alloc(layout) {
            Ok(allocation) => {
                self.allocation.set(Level(allocation.level.0 - len));
                self.observed_level.set(allocation.level);
                Ok(NonNull::slice_from_raw_parts(allocation.ptr, len))
            }
            Err(level) => {
                self.observed_level.set(level);
                Err(AllocError)
            }
        }
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: forwarding arguments, i.e  requirements, to an equivalent allocator.
        unsafe { Allocator::shrink(&self.inner, ptr, old_layout, new_layout) }
    }
}

unsafe impl Allocator for WithAllocationInfo<&'_ BumpSlice> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let len = layout.size();
        match self.inner.as_view().try_alloc(layout) {
            Ok(allocation) => {
                self.allocation.set(Level(allocation.level.0 - len));
                self.observed_level.set(allocation.level);
                Ok(NonNull::slice_from_raw_parts(allocation.ptr, len))
            }
            Err(level) => {
                self.observed_level.set(level);
                Err(AllocError)
            }
        }
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: forwarding arguments, i.e  requirements, to an equivalent allocator.
        unsafe { Allocator::shrink(&self.inner, ptr, old_layout, new_layout) }
    }
}

// Not implemented for `unsync::Bump<T>` due to having to deref internally then.
unsafe impl Allocator for WithAllocationInfo<&'_ unsync::BumpSlice> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let len = layout.size();
        match self.inner.try_alloc(layout) {
            Ok(allocation) => {
                self.allocation.set(Level(allocation.level.0 - len));
                self.observed_level.set(allocation.level);
                Ok(NonNull::slice_from_raw_parts(allocation.ptr, len))
            }
            Err(level) => {
                self.observed_level.set(level);
                Err(AllocError)
            }
        }
    }

    unsafe fn deallocate(&self, _: NonNull<u8>, _: Layout) {}

    unsafe fn shrink(
        &self,
        ptr: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        // Safety: forwarding arguments, i.e  requirements, to an equivalent allocator.
        unsafe { Allocator::shrink(&self.inner, ptr, old_layout, new_layout) }
    }
}
