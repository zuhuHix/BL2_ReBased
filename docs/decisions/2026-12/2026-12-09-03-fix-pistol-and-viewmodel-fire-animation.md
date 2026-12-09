## 2026-12-09: Fix pistol and viewmodel additive fire recoil animation

AI-assisted (Antigravity / Gemini 4 Neon). Lane `lane/f6-fix-pistol-fire-anim`.

### Scope

Diagnoses and fixes the broken first-person shooting animation on the pistol (and all other additive-recoil weapon
families: SMG, Assault Rifle, Shotgun, Sniper Rifle, and Rocket Launcher) in `ow-host`'s native `.upk`
`AnimSequence` viewmodel player (`crates/ow-host/src/anim/arms.rs` and `crates/ow-host/src/viewmodel.rs`). No
changes were made to `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY.md`, `LICENSE`, `ROADMAP.md`, `crates/ow-container/`,
`crates/ow-package/`, `crates/ow-assets/`, `src/`, `app.rs`, `main.rs`, `play.rs`, or `lib.rs`.

### Root Cause (from cooked `GD_Siren_Streaming_SF.upk` `AnimSequence` inspection)

Inspecting every `AnimSet` and `AnimSequence` loaded by `ow_assets::anim_seq::load_siren_hands_anim_sets` against
`Char_Siren.Hands_Siren` revealed two bugs:

1. **Inverted additive quaternion composition order in `arms::apply_additive_locals` (`crates/ow-host/src/anim/arms.rs`):**
   - Every weapon family's `ADD_Fire_Recoil` sequence in `GD_Siren_Streaming_SF.upk` (`bIsAdditive = true`,
     `AdditiveRefName = Bind Pose`) stores pure bone-local rotation deltas (`translation = [0, 0, 0]`) across the
     eight moving arm bones (`L_Upperarm`, `L_Forearm`, `L_Hand`, `L_Forearm_Twist`, `R_Upperarm`, `R_Forearm`,
     `R_Hand`, `R_Forearm_Twist`). `Root`, `Camera`, `R_Weapon_Bone`, and fingers carry identity deltas.
   - Because our Hamilton `BoneTransform` convention (`p_parent = q p q* + t`) stores the **conjugate** of UE3's
     quaternion for every non-root bone (`q_ours = q_UE3*`) and keeps the root bone unconjugated (`q_ours = q_UE3`),
     UE3's additive product `Target_UE3 = Base_UE3 * Delta_UE3` conjugates to
     `Target_ours = (Base_UE3 * Delta_UE3)* = Delta_ours * Base_ours` (`quat_mul(dw, b.rotation)`) for child bones
     and `quat_mul(b.rotation, dw)` for the root bone.
   - `apply_additive_locals` had the exact opposite branch (`quat_mul(b.rotation, dw)` for child bones and
     `quat_mul(dw, b.rotation)` for root), applying each additive delta in the rotated child frame instead of the
     parent frame. On the pistol (`1st_Person_Pistol.ADD_Fire_Recoil` at peak frame 1), that twisted
     `R_Weapon_Bone` `-30.3 deg` sideways in yaw, dropped the right hand `-2.89 uu` downward, and flung `L_Hand`
     `+12.52 uu` up and `-13.74 uu` left — detaching Maya's two-hand grip by `15.52 uu`. The same bug twisted SMG
     `-31.8 deg` yaw, Shotgun `+34.3 deg` yaw / `+27.1 deg` roll (`5.68 uu` grip separation), and Rocket Launcher
     `+68.5 deg` yaw / `-31.1 deg` pitch (`16.13 uu` grip separation).
   - Switching `apply_additive_locals` to `quat_mul(dw, b.rotation)` for non-root bones and `quat_mul(b.rotation, dw)`
     for root collapses the two-hand grip separation error (`|dist(L_Hand, R_Hand) - idle_dist|`) at peak keyframes
     from `5.68..16.13 uu` down to `0.00..0.05 uu` across all seven `ADD_Fire_*` sequences in all six weapon
     families, proving both `ow_assets::anim_seq` track decoding and the parent-frame composition identity.

2. **Full-pose `Fire` prioritized over `ADD_Fire_Recoil` in `build_native_hands_clips` (`crates/ow-host/src/viewmodel.rs`):**
   - `build_native_hands_clips` previously checked `["Fire", "Fire_Pump"]` (`NativeFireClip::Full`) before
     `["ADD_Fire_Recoil", "ADD_Fire_Revolver_Recoil"]` (`NativeFireClip::Additive`).
   - On `1st_Person_Shotgun` and `1st_Person_SniperRifle`, the full-pose `Fire` clip barely moves `R_Weapon_Bone`
     (`~0.9 uu`, `0.0 deg` pitch), whereas all six weapon `AnimSet`s carry a full-strength `ADD_Fire_Recoil`
     sequence (`bIsAdditive = true`) authored for `WillowAnimNode_WeaponRecoil`.
   - Preferring `["ADD_Fire_Recoil", "ADD_Fire_Revolver_Recoil"]` first with `["Fire", "Fire_Pump"]` as fallback
     aligns Shotgun (`-14.89 uu` kickback, `+21.23 deg` pitch) and Sniper Rifle (`-7.54 uu` kickback) with Pistol,
     SMG, Assault Rifle, and Launcher.

3. **Zero-step rapid-fire re-trigger continuity (`crates/ow-host/src/anim/arms.rs`):**
   - Re-triggering `ArmsAction::Fire` while `Fire` is already playing now captures `native_last_locals` into a short
     `0.025 s` cross-fade (without clobbering longer weapon-switch transitions), preventing a 1-frame snap back to
     `Idle` on zero-step high-refresh frames while keeping rapid fire responsive.

### Before / After Peak Recoil Summary (Real `GD_Siren_Streaming_SF.upk` Data)

| Weapon Family (`ADD_Fire_Recoil`) | Before (`b * d`): `dWB` / yaw / grip err | After (`d * b` @ peak keyframe): `dWB` / yaw / grip err | 60 Hz `Arms` trace (`max_grip_err`, `max_\|dyaw\|`) |
|---|---|---|---|
| **Pistol** | `(-18.50, -8.92, -2.36)` / `-30.3 deg` / `15.52 uu` | `(-13.37, -0.79, +0.51)` / `+0.1 deg` / `0.05 uu` | `0.415 uu`, `0.29 deg` |
| **SMG** | `(-19.58, -9.96, -1.37)` / `-31.8 deg` / `1.03 uu` | `(-14.57, -2.29, +1.74)` / `-0.0 deg` / `0.00 uu` | `0.325 uu`, `0.32 deg` |
| **Assault Rifle** | `(-10.04, -0.84, +2.51)` / `+1.3 deg` (`+12.3 deg` roll) / `0.97 uu` | `(-9.55, -1.81, +2.07)` / `+0.5 deg` / `0.00 uu` | `0.042 uu`, `0.44 deg` |
| **Shotgun** | (bound `Fire`: `-0.92 uu`; `ADD` with `b*d`: `+34.3 deg`, `5.68 uu`) | `(-15.24, -3.88, +8.55)` / `+0.5 deg` (`+15.1 deg` pitch) / `0.01 uu` | `0.630 uu`, `1.20 deg` |
| **Sniper Rifle** | (bound `Fire`: `-0.90 uu`; `ADD` with `b*d`: `+8.6 deg` roll, `2.12 uu`) | `(-7.57, +1.20, +2.17)` / `-0.1 deg` / `0.00 uu` | `0.044 uu`, `0.15 deg` |
| **Launcher** | `(-31.34, +18.33, -7.25)` / `+68.5 deg` / `16.13 uu` | `(-26.63, -0.39, +10.75)` / `-0.1 deg` (`+7.6 deg` pitch) / `0.01 uu` | `0.791 uu`, `1.42 deg` |

### What changed

- **`crates/ow-host/src/anim/arms.rs`**:
  - Fixed `apply_additive_locals` to multiply `quat_mul(dw, b.rotation)` for non-root bones and
    `quat_mul(b.rotation, dw)` for the root bone.
  - Added a `0.025 s` local-pose cross-fade on rapid `ArmsAction::Fire` re-triggers while `Fire` is active.
- **`crates/ow-host/src/viewmodel.rs`**:
  - Updated `build_native_hands_clips` to prefer `["ADD_Fire_Recoil", "ADD_Fire_Revolver_Recoil"]`
    (`NativeFireClip::Additive`) before falling back to `["Fire", "Fire_Pump"]` (`NativeFireClip::Full`).
- **Tests (`crates/ow-host/src/anim/arms/tests.rs`, `crates/ow-host/src/viewmodel/tests.rs`)**:
  - Added synthetic unit tests `apply_additive_locals_uses_parent_frame_delta_for_child_and_shortest_arc`,
    `rapid_fire_retrigger_on_native_additive_clip_avoids_zero_step_idle_pop`, and
    `build_native_hands_clips_prefers_additive_fire_recoil_with_full_fire_fallback`.
  - Added `#[ignore]` real-install test `real_install_verifies_pistol_and_weapon_fire_animations_stay_bounded`
    verifying all six weapon families plus rapid pistol re-triggering against `GD_Siren_Streaming_SF.upk`.

### Verification

- **Static & crate-edge gates:**
  - `python tests/crate_edges_test.py`: `21/21 OK`.
  - `python tools/decisions_index.py --check --baseline origin/main --at HEAD`: `OK`.
  - `python tools/leak_gate.py --strict --range origin/main..HEAD`: `0 errors, 0 warnings`.
- **Automated unit tests (`cargo test -p ow-assets -p ow-host --locked -j 8`):**
  - `ow-assets`: `147 passed; 0 failed; 6 ignored` (0 compiler warnings).
  - `ow-host`: `417 passed; 0 failed; 45 ignored` (0 compiler warnings).
- **Real-install fire-animation verification (`cargo test -p ow-host --lib --locked -j 8 viewmodel::tests::real_install_verifies_pistol_and_weapon_fire_animations_stay_bounded -- --ignored --nocapture`):**
  - `1 passed; 0 failed` across `Pistol`, `Smg`, `AssaultRifle`, `Shotgun`, `SniperRifle`, and `Launcher`, plus rapid
    pistol re-triggering.

### UNVERIFIED & Open Items

- **Running-game verification:** Additive recoil composition order (`dw * b` for child bones, `b * dw` for root),
  `ADD_Fire_Recoil` blend-in (`0.02 s`) / blend-out (`0.08 s`) timings, `0.025 s` rapid-retrigger cross-fade, and
  `ADD_Fire_Recoil` vs `ADD_Fire_Revolver_Recoil` / `Fire_Pump` per-archetype dispatch remain **UNVERIFIED** in the
  running game (verified structurally against cooked `GD_Siren_Streaming_SF.upk` packages via the two-hand rigid
  grip invariant, not via a live `bl-sdk` session).
- **Follow-up outside this lane's file boundaries:** `crates/ow-host/src/anim/tree/eval.rs::apply_additive` still
  uses the old stand-in `mul(b.rotation, dw)` branch for non-root bones and should receive the same fix in a
  follow-up lane touching `anim/tree/`.
