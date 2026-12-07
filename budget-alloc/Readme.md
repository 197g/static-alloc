# budget-alloc

Limit the amount of memory handed out by an allocator by wrapping it together
with access to a shared budget. Compatible with `#[no_std]` use.

## Example

```rust
extern crate alloc;

use budget_alloc::Budget;
use alloc::alloc::Global;

let budget = Budget::new(1024); // 1 KiB budget
let limited_global = budget.into_account().with_alloc(Global);

// Do not allocate anything yet.
let mut vec = Vec::<u8, _>::new_in(limited_global);
// Equivalent to `try_with_capacity_in` but stable in 1.100
vec.try_reserve(128).unwrap(); // Ok, within budget.
vec.extend_from_slice(&[0; 128]); // Ok, in existing capacity.
assert!(vec.try_reserve(1024).is_err()); // Err, Exceeds budget.
```

Note that, to maximize the effectiveness, you must use only fallible
collections or at least only fallible collection methods. Please refer to the
standard library allocator working group, the ACP proposals, [RFC 2116] and
third-party crates for more information on the progress here.

[RFC 2116]: https://github.com/rust-lang/rfcs/pull/2116
