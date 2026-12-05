# v0.4.1

- Soundness fix: `Bump` returns memory from its inners. This makes it unsound
  to implement `Allocator` for the type itself as it can be moved when it's a
  value of an allocator field itself. Now, `Allocator` is only implemented for
  references to a `Bump`. The same applies to `BumpSlice`.

  With the `alloc` feature, the crate now also provides an implementation of
  `Allocator` for `Box<Bump<T>, A>` etc. That followed previously from a
  generic implementation for `Box<A>` that no longer applies.
- Soundness fix: `Allocator::shrink` implementations return a valid pointer
  when the new layout has a larger alignment than the old allocation.
  Previously it would always return a pointer to the old base address. The
  allocator now also handles cases where shrinking can not happen in-place.

# v0.4.0

Structural:
- The `allocator_api2` feature is removed as its functionality is now part of
  `core`. We implement the `core::alloc::Allocator` trait as part of the
  unconditional public API. For historical reasons the module with adapters
  will still be named `allocator_api2` for a while.
- The `alloc-traits` dependency is now marked as optional, but still required
  for successful compilation. The crate is partly superseded by Rust 1.100 and
  its functionality will be brought into this crate in a way that is not
  exposed in the public API.

Feature changes:
- Added `From` impls for `LeakBox` to convert an `Box` from the standard
  `alloc` crate when they are allocated via handles from this crate.
- Added `From` impls for `LeakBox` to convert a `Vec` from the standard `alloc`
  crate when they are allocated via handles from this crate into a boxed slice.
  This will never reallocate and forget about the extraneous capacity. Only the
  length is captured.
- Added `AllocTime` as a wrapper around the `alloc-traits` type of the same
  name to disentangle this public dependency surface.

# v0.3.3

Expect this to be the last version before requiring rust-version 1.100 (the
expected feature stabilization for the allocator trait).

Soundness:
- Corrected the safety comment on `Bump::get_unchecked`, advising the use of
  the correct `Level`. It previously referred to the past-the-end value of an
  allocation instead of its proper expected start.

Feature changes:
- Added `allocator_api2::WithAllocationInfo`, a by-reference adapter equivalent
  to its inner allocator that retains information about the base address and
  remaining arena space when allocations are performed via its `Allocator`
  impls. This enables access to this type-specific data even when used as a
  generic trait instance which happens especially with standard containers.
- Add `Allocation::level_start` to conveniently calculate the appropriate
  argument to the `Bump::get_unchecked` method.
- Add `Level::byte_offset` to retrieve the underlying integer representation.

# v0.3.2

Structural:
- Added optional dependency `allocator-api2@0.4.0`

Feature changes:
- `Bump`, `BumpSlice` and `unsync::Bump{,Slice}` now implement the trait
  `alloc::Allocator` from `allocator-api2` when the feature dependency is
  activated.

# v0.3.1

Structural:
- Fix unconditionally enabled MSRV 1.85 incompatible code.

Feature changes:
- Add `{Bump,BumpSlice}::capacity` for synchronized allocators.
- Add `{Bump,BumpSlice}::data_ptr` for synchronized allocators.
- Add `{Bump,unsync::Bump}::from_maybe_uninit` to initialize an allocator
  in-place of an existing reserved space for it.
- Add `{Bump,BumpSlice}::from_memory` to initialize an allocator in-place of a
  potentially fitting memory location.


# v0.3.0

Structural:
- MSRV is now 1.85.
- Atomics are now polyfilled with `portable-atomic`.

Feature changes:
- Renamed `MemBump` to `BumpSlice`.
- Added `BumpSlice` for the `Sync` allocator.
    - A static reference to this type implements `GlobalAlloc`.
- The impl `Deref<Target=BumpSlice> for sync::Bump` will no verify, through a
  post-monomorphization error, that the layouts are actually compatible. If the
  alignment of the underlying storage type is larger than `usize` this will
  produce a static compile error.
- The implementation of `Bump` methods are now handled by an untyped proxy type
  that's also shared with `BumpSlice`. This avoids monomorphization costs from
  bloated codegen if multiple container types are used.
- Added `Bump::get_slice` to produce an allocation for multiple elements.
  Future versions may complement the set of methods when it's clear how
  initialization is best handled.

Fixes:
- Fix an unsoundness related to `Deref` for `sync::Bump` (see above). If your
  code compiles without change, your code could not have been affected.

# v0.2.6

- Fix an unsoundness bug in `MemBump::new` (available under feature `alloc`)
  that left the counter of occupied bytes uninitialized.

# v0.2.5

- Bump `atomic-polyfill` to `1`, as discovered during Debian packaging.

# v0.2.4

- The Safety Requirements for `Allocation::leak` have been refined. It's now
  noted explicitly that that caller is responsible for ensuring that the public
  pointer field has not active dependent pointers.
- Added `Allocation::boxed` to wrap a value into a destructing owner.
- Added `LeakBox::from_mut_unchecked` which doesn't risk an inappropriate
  lifetime compared to a pointer cast.
- Added `unsync::Bump::{from_mem,from_mut_unchecked}` to construct the unsized
  type without an allocation.
- Added `unsync::Bump::into_mem` to retrieve the memory owned by the allocator.
- Added `unsync::Bump::capacity`.
- Added `unsync::Bump::data_ptr` as an unsafe escape hatch to the memory
  region.
- Added `unsync::Bump::get_unchecked` which wraps `data_ptr` into a very
  slightly safer API to access previously leaked allocations.

# v0.2.3

- Added support for `thumbv6m` targets through use of `atomic-polyfill`
- Added `LeakBox::into_pin`, equivalent of `Box::into_pin`
- Added dedicated guide-like documentation, explaining an example in more
  detail. These are available when building `cargo doc` or more generally with
  the doc configuration.
- Fixed use of deprecated `compare_and_swap`.

# v0.2.2

- Added a synchronous Bump allocator. Its interface is similar to the
  asynchronous version but at the same time tries to clean up minor issues,
  such as moving value on failed allocation.
- Added `LeakBox`, encapsulating a single value allocated within an
  automatically cleaned up buffer (e.g. on the stack). Compared to `Allocation`
  it has safe methods for initialization and deinitialization.
- Added `Chain`, an unstable struct for chaining several bump allocators such
  that you can allocate from one until it is empty then switching to the next.

# v0.2.1

- Fixed the documentation to refer to `without-alloc`

# v0.2.0

Remodeled the crate into independent subcrates
- This crate maintains the allocator based on a static array in the binary
- `alloc-traits` contains the interface for non-global allocations from it
- All data structures have been moved to `without-alloc`

# v0.1.2

- Implemented `DoubleEndedIterator` for `fixed_vec::Drain`
- Added some specialization trait implementions for `fixed_vec::Drain`
- Implemented `Extend` for `FixedVec`

# v0.1.1

- Fixed UB in `FixedVec::fill`. This would drop uninitialized instances while
  filling the vector, potentially leading to arbitrary code execution.
  Thanks @danielhenrymantilla for the report.

## v0.1.0

- Added `Uninit::from_maybe_uninit_slice`, slice variant of `from_maybe_uninit`.
- Added `Uninit::into_maybe_uninit` as the inverse of the constructor.
- Added `FixedVec::drain` and `Drain`: work just like the standard ones.
- Renamed `FixedVec::from_available` to `FixedVec::from_unaligned`
- Added `FixedVec::split_borrowed` to split without affecting capacity.

## v0.0.7

- Introduces `Rc`, a reference counter owned value.
- Improves `FixedVec` by adding many standard trait impls.
- Added `Bump` methods: `rc` and `fixed_vec` to create respective containers.
- Added `FixedVec` methods: `truncate` and `clear`.
- Added `Uninit::fits` to test if a `cast` would succeed without performing it.

## v0.0.6

- Introduces `Box`, an owned value within an `Uninit` allocation
- Fixed `Uninit` to never rely on references internally. Unfortunately, this
  means that unsized `Uninit` currently do no track the size of their pointer.
  That will return sooner or later when the resolution of Rust #36925 provides
  `ptr::slice_from_raw_parts`.

## v0.0.5

- Introduces `Uninit`, a lifetime tracked pointed to uninitialized memory.
- Introduces `FixedVec`, a capacity bound `Vec` equivalent built on the above.

## v0.0.4

- Fixed a bug where ZSTs had their Drop impl executed while leaking them
- Provides a new interface: `level`, `alloc_at` and `leak_at`. It ensures that
  an allocation is the first allocation to happen after a particular point in
  time, and no other allocation is placed between it and the preceding one.

## v0.0.3

- Added `Bump::leak`, a new interface to directly allocate values. Avoid
  requiring `Box` and `Box::leak` from `alloc` and allows usage a `Bump` with
  limited lifetime such as on the stack.

## v0.0.2

- `Bump::take` has been renamed to `Bump::alloc`.
- Added `uninit` and `zeroed` constructors as available for `MaybeUninit`
- Made the `new` constructor safe as no uninitialized bytes are read
- The nightly `try_reserve` feature is now called `nightly_try_reserve`
  Note: It is only used in a test and has no influence on the api
