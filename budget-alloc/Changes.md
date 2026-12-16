# Changelog

## 0.1.1

- Add `Account::acquire_exchange` as an atomic single-shot CAS variant of other
  budget modifications.
- Implement `Debug` for `Account`, `Budget`, and `AccountAlloc`. 
- Implement `Eq`, `PartialEq`, and `Hash` for `Account` base on the pointer
  address of the shared budget.
