# Backup-protected RenderDoc v1.47 + 32-bit DXVK (D3D9->Vulkan) capture runner for Borderlands2.exe.
#
# Safety invariants (AGENTS.md Rules 1, 6, 10):
# - Takes the machine-wide run lock (tools/ue_lock.ps1 via tools/real_game/realgame.ps1).
# - Backs up all 4 save/config roots (SaveData, Config, sdk_settings, SanitySaver) with SHA-256 proof
#   before any game launch and restores them byte-identically in finally.
# - Refuses if Binaries\Win32\d3d9.dll already exists (never overwrites or deletes a user-installed DLL).
# - Places DXVK x32\d3d9.dll alongside Borderlands2.exe ONLY inside try { ... } finally { Remove-Item ... }
#   and proves Binaries\Win32\ is byte-identical before and after by SHA-256.
# - Directs DXVK logs and state cache to ignored local/analysis/renderdoc/ so Binaries\Win32\ stays clean.
# - Stops ONLY the exact PIDs started by this script (Stop-OwnGame + exact renderdoccmd PID/StartTime check),
#   never by image name.
# - Supports -DryRun for a zero-mutation hygiene and SHA-256 preflight check.
[CmdletBinding()]
param(
    [string]$DxvkDll = $(if ($env:OPENWILLOW_DXVK_D3D9) { $env:OPENWILLOW_DXVK_D3D9 } else { Join-Path $env:USERPROFILE 'Tools\dxvk\dxvk-3.2.1\x32\d3d9.dll' }),
    [string]$RenderDocCmd = $(if ($env:OPENWILLOW_RENDERDOC_X86) { $env:OPENWILLOW_RENDERDOC_X86 } else { 'C:\Program Files\RenderDoc\x86\renderdoccmd.exe' }),
    [string]$GameDir = $env:OPENWILLOW_BL2,
    [string]$OutputDir = '',
    [string]$CapturePrefix = 'bl2_dxvk',
    [string[]]$GameArgs = @('-windowed', '-ResX=1280', '-ResY=720', '-NoLauncher', '-NoSplash', '-NoStartupMovies'),
    [int]$LaunchTimeoutSeconds = 40,
    [int]$CaptureDelaySeconds = 20,
    [int]$CaptureWaitSeconds = 30,
    [int]$LockWaitSeconds = 600,
    [bool]$IsolateVulkanLayers = $true,
    [string]$DxvkConfig = 'dxvk.enableDescriptorBuffer = False; dxvk.enableGraphicsPipelineLibrary = False',
    [switch]$ManualCapture,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $repoRoot 'local\analysis\renderdoc'
}
$OutputDir = [IO.Path]::GetFullPath($OutputDir)

if ([string]::IsNullOrWhiteSpace($GameDir)) {
    throw 'Borderlands 2 install directory is not set. Pass -GameDir or set $env:OPENWILLOW_BL2.'
}
$env:OPENWILLOW_BL2 = $GameDir

# Dot-source real-game helpers (run lock, 4-root SHA-256 backup/restore, Stop-OwnGame, pending records).
. (Join-Path $PSScriptRoot 'real_game\realgame.ps1')

function Get-TreeDigestHex([hashtable]$Hashes) {
    $keys = @($Hashes.Keys | Sort-Object)
    $sb = [Text.StringBuilder]::new()
    foreach ($k in $keys) {
        [void]$sb.Append($k).Append('=').Append($Hashes[$k]).Append("`n")
    }
    $bytes = [Text.Encoding]::UTF8.GetBytes($sb.ToString())
    $sha = [Security.Cryptography.SHA256]::Create()
    try { -join ($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString('X2') }) } finally { $sha.Dispose() }
}

function Format-Win32Arg([string]$Arg) {
    if ($null -eq $Arg -or $Arg.Length -eq 0) { return '""' }
    if ($Arg -notmatch '[\s"]') { return $Arg }
    return '"' + ($Arg -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
}

function Find-OwnGameByMarker([string]$ExeFullPath, [string]$Marker) {
    $procs = @(Get-CimInstance Win32_Process -Filter "Name='Borderlands2.exe'" -ErrorAction SilentlyContinue)
    foreach ($p in $procs) {
        if ($p.ExecutablePath -and ([IO.Path]::GetFullPath($p.ExecutablePath) -ieq $ExeFullPath) -and $p.CommandLine -and $p.CommandLine.Contains($Marker)) {
            $proc = Get-Process -Id ([int]$p.ProcessId) -ErrorAction SilentlyContinue
            if ($proc) { return $proc }
        }
    }
    return $null
}

function Stop-OwnRenderDocCmd([Diagnostics.Process]$Proc, [datetime]$StartTime, [string]$ExeFullPath) {
    if (!$Proc) { return 'not_started' }
    $Proc.Refresh()
    if ($Proc.HasExited) { return 'exited' }
    $c = Get-CimInstance Win32_Process -Filter "ProcessId=$($Proc.Id)" -ErrorAction SilentlyContinue
    if (!$c) { return 'exited' }
    if (!$c.ExecutablePath -or ([IO.Path]::GetFullPath($c.ExecutablePath) -ine $ExeFullPath)) {
        return "refused: pid $($Proc.Id) is $($c.ExecutablePath)"
    }
    if ([math]::Abs(($c.CreationDate - $StartTime).TotalSeconds) -gt 2) {
        return "refused: pid $($Proc.Id) started $($c.CreationDate), ours $StartTime"
    }
    Stop-Process -Id $Proc.Id -Force -ErrorAction SilentlyContinue
    return 'stopped'
}

function Send-F12CaptureKey([Diagnostics.Process]$GameProc) {
    if (!$GameProc -or $GameProc.HasExited) { return $false }
    $GameProc.Refresh()
    $h = $GameProc.MainWindowHandle
    if ($h -eq [IntPtr]::Zero) { return $false }
    [OWRG.Native]::ShowWindow($h, 9) | Out-Null
    [OWRG.Native]::SetForegroundWindow($h) | Out-Null
    Start-Sleep -Milliseconds 300
    if ([OWRG.Native]::GetForegroundWindow() -ne $h) {
        # Harmless Alt tap to allow foreground switch if needed.
        [OWRG.Native]::keybd_event(0x12, 0x38, 0, [UIntPtr]::Zero)
        try { Start-Sleep -Milliseconds 30 } finally { [OWRG.Native]::keybd_event(0x12, 0x38, 2, [UIntPtr]::Zero) }
        [OWRG.Native]::SetForegroundWindow($h) | Out-Null
        Start-Sleep -Milliseconds 250
    }
    if ([OWRG.Native]::GetForegroundWindow() -ne $h) { return $false }
    # F12: VK=0x7B, scan=0x58. Always release in finally.
    [OWRG.Native]::keybd_event(0x7B, 0x58, 0, [UIntPtr]::Zero)
    try { Start-Sleep -Milliseconds 80 } finally { [OWRG.Native]::keybd_event(0x7B, 0x58, 2, [UIntPtr]::Zero) }
    return $true
}

# --- Preflight validation ---
$win32Dir = [IO.Path]::GetFullPath((Join-Path $GameDir 'Binaries\Win32'))
$bl2Exe = [IO.Path]::GetFullPath((Join-Path $win32Dir 'Borderlands2.exe'))
$targetD3d9 = Join-Path $win32Dir 'd3d9.dll'

if (!(Test-Path -LiteralPath $bl2Exe -PathType Leaf)) { throw "Borderlands2.exe not found at $bl2Exe" }
if (!(Test-Path -LiteralPath $DxvkDll -PathType Leaf)) { throw "DXVK x32 d3d9.dll not found at $DxvkDll" }
if (!(Test-Path -LiteralPath $RenderDocCmd -PathType Leaf)) { throw "RenderDoc x86 renderdoccmd.exe not found at $RenderDocCmd" }
if (Test-Path -LiteralPath $targetD3d9) {
    throw "Refusing to run: $targetD3d9 already exists. Remove or back it up manually first; this script never overwrites an existing d3d9.dll."
}

$dxvkFull = [IO.Path]::GetFullPath($DxvkDll)
$rdocFull = [IO.Path]::GetFullPath($RenderDocCmd)
$dxvkSha = Get-FileSha256 $dxvkFull
$rdocSha = Get-FileSha256 $rdocFull
$bl2Sha = Get-FileSha256 $bl2Exe

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$runStamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$reportPath = Join-Path $OutputDir ("{0}_{1}_hygiene.json" -f $CapturePrefix, $runStamp)

Enter-RunLock -WaitSeconds $LockWaitSeconds
$lockHeld = $true
$backupDir = $null
$compareFile = Join-Path $OutputDir ("{0}_{1}_saves_compare.json" -f $CapturePrefix, $runStamp)
$allClean = $false
$win32Clean = $false
$savesClean = $false
$captureFiles = @()
$runNotes = [Collections.Generic.List[string]]::new()

try {
    $win32Before = Get-TreeHashes $win32Dir
    $win32BeforeDigest = Get-TreeDigestHex $win32Before
    $roots = Get-RunRoots
    $rootBeforeDigests = [ordered]@{}
    foreach ($name in $roots.Keys) {
        if (Test-Path -LiteralPath $roots[$name]) {
            $h = Get-TreeHashes $roots[$name]
            $rootBeforeDigests[$name] = [ordered]@{ file_count = $h.Count; tree_sha256 = (Get-TreeDigestHex $h) }
        } else {
            $rootBeforeDigests[$name] = [ordered]@{ file_count = 0; tree_sha256 = 'absent' }
        }
    }

    Write-Host "=== RenderDoc + DXVK Capture Preflight ==="
    Write-Host "Mode:          $(if ($DryRun) { 'DRY-RUN (zero mutations)' } else { 'LIVE CAPTURE' })"
    Write-Host "Borderlands2:  $bl2Exe (SHA-256 $bl2Sha)"
    Write-Host "DXVK d3d9.dll: $dxvkFull (SHA-256 $dxvkSha)"
    Write-Host "RenderDoc x86: $rdocFull (SHA-256 $rdocSha)"
    Write-Host "Win32 tree:    $($win32Before.Count) files, digest $win32BeforeDigest (d3d9.dll absent)"
    foreach ($name in $rootBeforeDigests.Keys) {
        Write-Host ("Root {0,-13}: {1} files, digest {2}" -f $name, $rootBeforeDigests[$name].file_count, $rootBeforeDigests[$name].tree_sha256)
    }

    if ($DryRun) {
        $win32Clean = $true
        $savesClean = $true
        $allClean = $true
        $report = [ordered]@{
            mode = 'dry_run'
            timestamp_utc = (Get-Date).ToUniversalTime().ToString('o')
            bl2_exe_sha256 = $bl2Sha
            dxvk_d3d9_sha256 = $dxvkSha
            renderdoccmd_x86_sha256 = $rdocSha
            win32_before_files = $win32Before.Count
            win32_before_digest = $win32BeforeDigest
            win32_d3d9_preexisting = $false
            save_roots_before = $rootBeforeDigests
            clean = $true
        }
        $report | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $reportPath -Encoding UTF8
        Write-Host "DRY-RUN PASS: hygiene report written to $reportPath"
        return
    }

    # --- Live capture path ---
    $backupDir = Backup-Saves
    Write-Host "Verified 4-root backup created at $backupDir"

    $marker = "-ow_dxvk_rdoc=$([guid]::NewGuid().ToString('N'))"
    $captureTemplate = Join-Path $OutputDir ("{0}_{1}" -f $CapturePrefix, $runStamp)
    $dxvkLogDir = Join-Path $OutputDir ("{0}_{1}_dxvk_logs" -f $CapturePrefix, $runStamp)
    New-Item -ItemType Directory -Force -Path $dxvkLogDir | Out-Null

    $placedDll = $false
    $rdocProc = $null
    $rdocStart = $null
    $ownGame = $null
    $ownGameStart = $null
    $f12Sent = $false

    $prevLogPath = $env:DXVK_LOG_PATH
    $prevCachePath = $env:DXVK_STATE_CACHE_PATH
    $prevHud = $env:DXVK_HUD
    $prevDxvkConfig = $env:DXVK_CONFIG
    $prevVkDisable = $env:VK_LOADER_LAYERS_DISABLE
    $prevVkEnable = $env:VK_INSTANCE_LAYERS
    $prevSteamOverlay = $env:DISABLE_VK_LAYER_VALVE_steam_overlay_1
    $prevSteamFossilize = $env:DISABLE_VK_LAYER_VALVE_steam_fossilize_1
    $prevEosOverlay = $env:DISABLE_EOS_OVERLAY

    try {
        # Place x32\d3d9.dll strictly inside try/finally so it is ALWAYS removed.
        Copy-Item -LiteralPath $dxvkFull -Destination $targetD3d9 -ErrorAction Stop
        $placedDll = $true
        $placedSha = Get-FileSha256 $targetD3d9
        if ($placedSha -cne $dxvkSha) {
            throw "Placed d3d9.dll SHA-256 mismatch: expected $dxvkSha, got $placedSha"
        }
        Write-Host "Placed DXVK x32\d3d9.dll into Binaries\Win32 (SHA-256 verified)."

        $env:DXVK_LOG_PATH = $dxvkLogDir
        $env:DXVK_STATE_CACHE_PATH = $dxvkLogDir
        $env:DXVK_HUD = 'api,fps'
        # Disable Vulkan extensions that commonly trigger VK_ERROR_DEVICE_LOST under RenderDoc capture layers.
        $env:DXVK_CONFIG = $DxvkConfig
        if ($IsolateVulkanLayers) {
            # Disable competing 32-bit implicit overlay layers (Steam/Fossilize/EOS) without
            # stripping RenderDoc's own implicit capture layer or touching the Windows registry.
            $env:DISABLE_VK_LAYER_VALVE_steam_overlay_1 = '1'
            $env:DISABLE_VK_LAYER_VALVE_steam_fossilize_1 = '1'
            $env:DISABLE_EOS_OVERLAY = '1'
            Write-Host "Disabled competing Vulkan implicit overlays (Steam/Fossilize/EOS) while preserving RenderDoc."
        }

        $rdocArgs = @(
            'capture',
            '-d', $win32Dir,
            '-c', $captureTemplate,
            '--opt-disallow-fullscreen',
            '--opt-hook-children',
            $bl2Exe
        ) + $GameArgs + @($marker)
        $rdocArgString = ($rdocArgs | ForEach-Object { Format-Win32Arg $_ }) -join ' '

        Add-PendingChange "renderdoc+dxvk launch: $bl2Exe $marker"
        Write-Host "Launching Borderlands2.exe via RenderDoc x86 capture..."
        $rdocStdout = Join-Path $OutputDir ("{0}_{1}_rdoc_stdout.log" -f $CapturePrefix, $runStamp)
        $rdocStderr = Join-Path $OutputDir ("{0}_{1}_rdoc_stderr.log" -f $CapturePrefix, $runStamp)
        $rdocProc = Start-Process -FilePath $rdocFull -ArgumentList $rdocArgString -WorkingDirectory $win32Dir -RedirectStandardOutput $rdocStdout -RedirectStandardError $rdocStderr -PassThru
        $rdocStart = $rdocProc.StartTime

        # Wait for the child Borderlands2.exe carrying our exact marker.
        $launchDeadline = (Get-Date).AddSeconds($LaunchTimeoutSeconds)
        while ((Get-Date) -lt $launchDeadline) {
            $found = Find-OwnGameByMarker $bl2Exe $marker
            if ($found) {
                $ownGame = $found
                $ownGameStart = $ownGame.StartTime
                $script:OwnGame = $ownGame
                Save-GameLaunchRecord $ownGame $bl2Exe
                Write-Host "Detected own Borderlands2.exe PID $($ownGame.Id) (started $($ownGameStart.ToUniversalTime().ToString('o')))."
                break
            }
            if ($rdocProc.HasExited -and $rdocProc.ExitCode -ne 0) {
                $runNotes.Add("renderdoccmd exited early with code $($rdocProc.ExitCode)")
                break
            }
            Start-Sleep -Milliseconds 500
        }

        if ($ownGame) {
            # Wait for main window or CaptureDelaySeconds.
            $delayDeadline = (Get-Date).AddSeconds($CaptureDelaySeconds)
            while ((Get-Date) -lt $delayDeadline) {
                $ownGame.Refresh()
                if ($ownGame.HasExited) {
                    $runNotes.Add("Borderlands2.exe exited before capture delay elapsed (exit code $($ownGame.ExitCode))")
                    break
                }
                Start-Sleep -Milliseconds 500
            }

            $ownGame.Refresh()
            if (!$ownGame.HasExited -and !$ManualCapture) {
                Write-Host "Attempting F12 RenderDoc frame capture on PID $($ownGame.Id)..."
                $f12Sent = Send-F12CaptureKey $ownGame
                if ($f12Sent) {
                    Write-Host "F12 sent to Borderlands2.exe."
                } else {
                    $runNotes.Add('Could not focus Borderlands2.exe window to send F12 (window handle zero or foreground denied)')
                    Write-Warning $runNotes[$runNotes.Count - 1]
                }
            }

            $capDeadline = (Get-Date).AddSeconds($CaptureWaitSeconds)
            $lastSize = -1
            $stableTicks = 0
            while ((Get-Date) -lt $capDeadline) {
                $rdcs = @(Get-ChildItem -LiteralPath $OutputDir -Filter ("{0}_{1}*.rdc" -f $CapturePrefix, $runStamp) -File -ErrorAction SilentlyContinue)
                if ($rdcs.Count -gt 0) {
                    $sz = ($rdcs | Measure-Object -Property Length -Sum).Sum
                    if ($sz -gt 0 -and $sz -eq $lastSize) {
                        $stableTicks++
                        if ($stableTicks -ge 4) {
                            $captureFiles = @($rdcs | ForEach-Object { [ordered]@{ name = $_.Name; bytes = $_.Length; sha256 = (Get-FileSha256 $_.FullName) } })
                            Write-Host "Captured $($rdcs.Count) .rdc file(s) ($sz bytes total)."
                            break
                        }
                    } else {
                        $lastSize = $sz
                        $stableTicks = 0
                    }
                }
                $ownGame.Refresh()
                if ($ownGame.HasExited) {
                    $runNotes.Add("Borderlands2.exe exited while waiting for .rdc (exit code $($ownGame.ExitCode))")
                    break
                }
                Start-Sleep -Milliseconds 500
            }
        } else {
            $runNotes.Add("Borderlands2.exe with marker $marker did not appear within ${LaunchTimeoutSeconds}s")
            Write-Warning $runNotes[$runNotes.Count - 1]
        }
    } finally {
        # Restore env vars.
        $env:DXVK_LOG_PATH = $prevLogPath
        $env:DXVK_STATE_CACHE_PATH = $prevCachePath
        $env:DXVK_HUD = $prevHud
        $env:DXVK_CONFIG = $prevDxvkConfig
        $env:VK_LOADER_LAYERS_DISABLE = $prevVkDisable
        $env:VK_INSTANCE_LAYERS = $prevVkEnable
        $env:DISABLE_VK_LAYER_VALVE_steam_overlay_1 = $prevSteamOverlay
        $env:DISABLE_VK_LAYER_VALVE_steam_fossilize_1 = $prevSteamFossilize
        $env:DISABLE_EOS_OVERLAY = $prevEosOverlay

        # Stop ONLY our own Borderlands2.exe PID and renderdoccmd PID.
        if ($ownGame) {
            $stopRes = Stop-OwnGame $ownGame $ownGameStart $marker
            Write-Host "Stop-OwnGame PID $($ownGame.Id): $stopRes"
            try { $ownGame.WaitForExit(10000) | Out-Null } catch {}
        }
        if ($rdocProc) {
            $rdocStop = Stop-OwnRenderDocCmd $rdocProc $rdocStart $rdocFull
            Write-Host "Stop-OwnRenderDocCmd PID $($rdocProc.Id): $rdocStop"
            try { $rdocProc.WaitForExit(5000) | Out-Null } catch {}
        }

        # Unconditionally remove placed d3d9.dll (retry briefly if Windows is releasing the handle).
        if ($placedDll -and (Test-Path -LiteralPath $targetD3d9)) {
            $removed = $false
            for ($i = 0; $i -lt 20; $i++) {
                try {
                    Remove-Item -LiteralPath $targetD3d9 -Force -ErrorAction Stop
                    $removed = $true
                    break
                } catch {
                    Start-Sleep -Milliseconds 250
                }
            }
            if (!$removed) {
                $runNotes.Add("FAILED to remove $targetD3d9")
                Write-Warning "FAILED to remove $targetD3d9"
            } else {
                Write-Host "Removed temporary DXVK d3d9.dll from Binaries\Win32."
            }
        }

        # Move any DXVK runtime log/cache artifacts or crash dumps created in Binaries\Win32 (only if absent before run) to $dxvkLogDir.
        foreach ($dxvkArtifact in @('Borderlands2_d3d9.log', 'Borderlands2.dxvk-cache', 'Borderlands2.dxvk-cache-lock')) {
            if (!$win32Before.ContainsKey($dxvkArtifact)) {
                $artPath = Join-Path $win32Dir $dxvkArtifact
                if (Test-Path -LiteralPath $artPath) {
                    try {
                        Move-Item -LiteralPath $artPath -Destination (Join-Path $dxvkLogDir $dxvkArtifact) -Force -ErrorAction Stop
                        Write-Host "Moved DXVK runtime artifact $dxvkArtifact out of Binaries\Win32 into $dxvkLogDir."
                    } catch {
                        $runNotes.Add("FAILED to move DXVK artifact ${dxvkArtifact}: $_")
                    }
                }
            }
        }
        foreach ($mdmp in @(Get-ChildItem -LiteralPath $win32Dir -Filter 'borderlands2_*_crash_*.mdmp' -File -ErrorAction SilentlyContinue)) {
            if (!$win32Before.ContainsKey($mdmp.Name)) {
                try {
                    Move-Item -LiteralPath $mdmp.FullName -Destination (Join-Path $dxvkLogDir $mdmp.Name) -Force -ErrorAction Stop
                    Write-Host "Moved run-created crash dump $($mdmp.Name) out of Binaries\Win32 into $dxvkLogDir."
                } catch {
                    $runNotes.Add("FAILED to move crash dump $($mdmp.Name): $_")
                }
            }
        }

        # Verify Binaries\Win32\ byte-identical restoration.
        $win32After = Get-TreeHashes $win32Dir
        $win32AfterDigest = Get-TreeDigestHex $win32After
        $win32Diff = @(Compare-Hashes $win32Before $win32After)
        $win32Clean = ($win32Diff.Count -eq 0) -and !(Test-Path -LiteralPath $targetD3d9)
        if ($win32Clean) {
            Write-Host "Binaries\Win32 RESTORE PROOF: BYTE-IDENTICAL ($($win32After.Count) files, SHA-256 digest $win32AfterDigest)."
        } else {
            Write-Warning "Binaries\Win32 DIFFERS after cleanup ($($win32Diff.Count) files): $($win32Diff -join ', ')"
        }
    }

    # If any root was absent before our run and created strictly during our run (with zero games still running),
    # remove it so Complete-BackupRun verifies all 4 roots byte-identically back to pre-run state.
    if (@(Get-GameProcesses).Count -eq 0) {
        foreach ($name in $roots.Keys) {
            if ($rootBeforeDigests[$name].tree_sha256 -eq 'absent' -and (Test-Path -LiteralPath $roots[$name])) {
                Remove-Item -LiteralPath $roots[$name] -Recurse -Force -ErrorAction Stop
                Write-Host "Removed $name root created during this run (was absent before run)."
            }
        }
    }

    # Restore all 4 save/config roots byte-identically and verify SHA-256.
    $done = Complete-BackupRun $backupDir $compareFile
    foreach ($line in $done.lines) { Write-Host $line }
    $savesClean = [bool]$done.clean

    $rootAfterDigests = [ordered]@{}
    foreach ($name in $roots.Keys) {
        if (Test-Path -LiteralPath $roots[$name]) {
            $h = Get-TreeHashes $roots[$name]
            $rootAfterDigests[$name] = [ordered]@{ file_count = $h.Count; tree_sha256 = (Get-TreeDigestHex $h) }
        } else {
            $rootAfterDigests[$name] = [ordered]@{ file_count = 0; tree_sha256 = 'absent' }
        }
    }

    $allClean = $win32Clean -and $savesClean
    $report = [ordered]@{
        mode = 'live_capture'
        timestamp_utc = (Get-Date).ToUniversalTime().ToString('o')
        bl2_exe_sha256 = $bl2Sha
        dxvk_d3d9_sha256 = $dxvkSha
        renderdoccmd_x86_sha256 = $rdocSha
        f12_sent = $f12Sent
        captures = $captureFiles
        notes = @($runNotes)
        win32_before_digest = $win32BeforeDigest
        win32_after_digest = $win32AfterDigest
        win32_clean = $win32Clean
        save_roots_before = $rootBeforeDigests
        save_roots_after = $rootAfterDigests
        saves_clean = $savesClean
        backup_dir = $backupDir
        dxvk_log_dir = $dxvkLogDir
        clean = $allClean
    }
    $report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $reportPath -Encoding UTF8
    Write-Host "Hygiene report written to $reportPath"
    if (!$allClean) {
        throw "Hygiene check FAILED (win32_clean=$win32Clean, saves_clean=$savesClean); lock kept for recovery."
    }
} finally {
    if ($lockHeld -and $allClean) {
        Exit-RunLock
        Write-Host 'Released run lock.'
    } elseif ($lockHeld) {
        Write-Warning 'Run lock intentionally KEPT because cleanup did not verify 100% clean.'
    }
}
