## 2026-12-05: Clean-room analysis of remaining `class_route` (`GetDefinition` and `LoadPlayerPawnDataAsync`) `NotRead` gaps

AI-assisted (Antigravity). Analyst-only documentation lane (`ANALYST-CLASS-ROUTE-GAPS`, branch
`docs/native-class-route-gaps`); no runtime code is edited here, and a separate clean-room implementer lane codes these
contracts from [NATIVE_CLASS_ROUTE_GAPS.md](../../verification/NATIVE_CLASS_ROUTE_GAPS.md) alone. Every behavioral rule
is **UNVERIFIED** in the running game (no live `bl-sdk` session was run).

### Decision

Record clean-room native rules closing all 11 runtime `NotRead` call sites in `crates/ow-world/src/world/class_route.rs`:

1. **`Engine.GBXDefinition.GetDefinition(DefinitionClass, DefinitionName)` (`class_route.rs:132`, `153`, `158`, `164`,
   `180`, `193`, `239`):**
   - **Class filter (`IsA`):** both Step 1 (`StaticFindObject` with `ANY_PACKAGE`, `ExactClass` false) and Step 2
     (`StaticLoadObject`, `ExactClass` false) filter by `IsA(DefinitionClass)` (exact class or any subclass). Unrelated
     classes are skipped in memory and return `None` without loading on disk (preserving the #431 pre-load check via
     `DefStore::holder_class` and class-table `is_child_of`).
   - **Bare names (no `"."`):** Step 1 searches live `IsA(DefinitionClass)` objects across all packages (most recently
     allocated matching object wins under UE3's hash-bucket head insertion); if none is in memory, neither Step 2 nor
     Step 3 can load a bare-name `GBXDefinition` from disk, so it returns `None`.
   - **Retry fixed text:** Step 3 splits `DefinitionName` on `"."`, calls `LoadPackage` on the package prefix before the
     first `"."`, and retries `StaticLoadObject`. Because `DefStore` already indexes all installed packages, when memory
     and `DefStore` both miss, Step 3 also misses and returns `None`.
   - **Top-level unnamed objects:** objects with `Outer` absent cannot match a dotted path and are skipped; any remaining
     unnameable non-top-level `path_name` refusal is reclassified from `NotRead` to `NotPorted`.
2. **`WillowGame.WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync(...)` (`class_route.rs:282`, `297`, `320`, `349`):**
   - **Bare paths (no `"."`):** calls `FindAlreadyLoadedObject` (`StaticFindObject` with `InOuter` null, not
     `ANY_PACKAGE`), which matches only live top-level objects with `Outer` absent (never packaged objects). On a miss
     with no `"."`, `LoadPlayerPawnDataAsync` is an exact no-op.
   - **Dotted-path miss:** checks `GIsEditor` (always `false` in shipping `Borderlands2.exe`) and queues
     `LoadPackageAsync` (appending `"_SF"` when seek-free loading is enabled and not already present) whose completion
     callback resolves the loaded `WillowPlayerPawn` and reports via `IStreamingDataEvent`. Reclassify the unported
     async background streaming boundary (`297`) from `NotRead` to `NotPorted`.
   - **`IStreamingDataEvent` dispatch:** natively uses `PlayerContext.QueryInterface(GearboxFramework.IStreamingDataEvent)`.
     Dispatch via `Vm::query_interface`: invoke `RunStreamingDataEvent` on the answering target, and treat `None` as a
     clean no-op (retiring `320`).
   - **Callback signature:** verified against `GearboxFramework.upk` as `(name, object, object, int, float)`; any
     mismatch on a synthetic function is `VmError::Script` (retiring `349`).
3. **`ParityMode::Reference`:** `class_route::register` remains unbound under `Reference`. Zero `NotRead` stops remain
   in `class_route.rs`.

### Verification

- Documentation-only change: no Rust or C++ code changed and no test counts moved.
- Verified with `python tools/decisions_index.py --check --baseline origin/main --at HEAD`,
  `python -I -S tools/leak_gate.py --range origin/main..HEAD`, and `git diff --check origin/main...HEAD`.
- Every behavioral rule remains **UNVERIFIED** until confirmed in the running game via `bl-sdk`.
