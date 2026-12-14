# Native HUD Target Ring (`p1.ring`), Echo Caller, and Notification Clips

AI-assisted (Antigravity / Gemini 4 Neon).

Own-words behavioral note from static native analysis of `Borderlands2.exe` (`tools/ghidra/run.ps1`, 2026-12-14)
covering `WillowHUDGFxMovie` target enemy bar updates, ECHO caller popups, world discovery banners, and mission
status fanfare. **Status: `UNVERIFIED` in the running game** (confirmed against native code and installed
`UI_HUD/HUD.swf`; not yet confirmed against a live `bl-sdk` frame trace).

## 1. `WillowHUDGFxMovie.UpdateCurrentTarget` & `UpdateTargetInformation` (`p1.ring`)

- **Boss deduplication:** When the aimed target matches the active boss-bar actor already displayed by
  `p1.bossModule`, `p1.ring` is not shown for that target.
- **Lifecycle timeline labels on `p1.ring`:**
  - Acquiring a new target plays `"go"`; re-acquiring the same target while it is fading plays `"fadein"`.
  - Losing the target plays `"fade"` (and if the target's health pool dropped below `1e-8`, snaps `p1.ring.health`
    to frame `100` first).
- **Bar frame formula:** `p1.ring.health`, `p1.ring.shield`, and `p1.ring.minibar` each map a normalized fill
  `f` in `[0.0, 1.0]` to frame `(1.0 - f) * 99.0 + 1.0` (`1` = full, `100` = empty). When target health is `< 1e-8`,
  `p1.ring.shield._visible` is forced `false`.
- **Health bar & threat state:**
  - Hostile armored health sets `p1.ring.health.bar` to `"armor"`; hostile flesh sets `"enemy"`; friendly sets both
    `p1.ring.health.bar` and `p1.ring.dangerous` to `"friendly"`.
  - Hostile level-delta tiers on `p1.ring.dangerous`: frame `1` (normal), `"dangerous"` when enemy level reaches
    `player_level + dangerous_delta`, and `"deadly"` (animated skull) when enemy level reaches
    `player_level + deadly_delta`.
  - Enemy healing drives `p1.ring.health.enemyheal` (`gotoAndPlay` while healing, `gotoAndStop` when idle).
- **Text & badges:**
  - `p1.ring.dangerous.elevel.text` is formatted **two-digit zero-padded (`"%02d"`)**, e.g. `"08"`.
  - `p1.ring.dangerous.ename.text` sets the target name with `textAutoSize = "shrink"`.
  - `p1.ring.champion._visible` toggles the champion/badass emblem; `p1.ring.npc._visible` is set `false` for
    standard enemy targets; targets in the no-level-display list hide both `elevel._visible` and `skull._visible`.

## 2. Notifications & ECHO Caller (No Top-Center Status Toast Bar)

Borderlands 2's native `WillowHUDGFxMovie` has **no** generic top-center status toast strip (and no 5×7 bitmap
subtitle box). Instead, real gameplay notifications route through dedicated `UI_HUD/HUD.swf` clips:

- **Mission status fanfare (`DoMissionStatusFanfare`):** Dispatched via `HUDWidget_Missions` into
  `p1.MissionFeedbackController` (mission accepted / objective / turn-in fanfare).
- **World / area discovery (`ShowWorldDiscovery`):** Plays `p1.WorldDiscovery` (`"go"` on first discovery,
  `"revisit"` on return), populates `p1.WorldDiscovery.youHaveDiscovered.discoveredText.htmlText` from localized
  `WillowMenu.WorldDiscovery` text, and writes the area title to
  `p1.WorldDiscovery.LocationName.inner.DispText.htmlText` (expanding `_height` by `+30.0`).
- **ECHO caller popup (`ShowEchoCaller` / `HideEchoCaller`):** Plays `p1.minimapEcho.echo`, writes caller name to
  `p1.minimapEcho.echo.name.text`, loads the caller portrait into `p1.minimapEcho.echo.avatar.avatars` (falling
  back to `/ package/UI_HUD_EchoPortraits/Echo-Generic.swf`), and switches `p1.minimapEcho.echo.background` to
  `"static"` when static interference is requested.
- **Training text box (`OpenTrainingTextBox` / `DrawTrainingText`):** Plays `p1.training`.

## 3. Host Implication (`ow-host --play`)

- When native Scaleform `HUD.swf` (`bl2_hud_ready == true`) is active, `PlayDrawer` must **not** draw host
  fallback `rects_status_toast` banners (such as `ENCOUNTERS SPAWNED` or `FIRING RANGE REACHED`) or the fallback
  5×7 bitmap `rects_dialog_subtitle` box over the native HUD; both remain strictly headless / `!bl2_hud_ready`
  fallbacks.
- `Bl2HudDriver` formats `p1.ring.dangerous.elevel` with `%02d`, explicitly hides `p1.ring.champion` / `p1.ring.npc`
  / `p1.ring.minibar`, stops `p1.ring.health.enemyheal` cleanly, and suppresses `p1.ring` when `p1.bossModule` is
  already showing the same boss.
