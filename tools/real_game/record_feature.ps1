# Universal save-protected bl-sdk Feature Recorder for BL2_ReBased.
#
# AI-assisted (Antigravity / Gemini 4 Neon).
# Captures a synchronized ground-truth Feature Spec bundle under ignored
# `local/realgame/specs/<Feature>/` containing:
#   - `timeline.jsonl`: camera POV, actor transforms + AnimSequences, Scaleform GFx clip state
#   - Pass-isolated PNG captures (via UE3 `show` toggles) when -CapturePasses is set
#
# Safety invariants (AGENTS.md Rules 1, 7, 10):
#   - Takes the machine-wide run lock (tools/ue_lock.ps1 via tools/real_game/realgame.ps1).
#   - Backs up all 4 save/config roots with SHA-256 verification and restores them byte-identically.
#   - Installs openwillow_realgame with -BlockSavesAtStart and removes it in finally.
#   - Stops only the exact PID started by this script (Stop-OwnGame), never by image name.
#   - Supports -DryRun for zero-mutation preflight validation.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$FeatureName,
    [string[]]$ActorFilters = @(),
    [string[]]$GfxClips = @('_root.p1', '_root.p1.crosshairs', '_root.p1.init'),
    [int]$Samples = 5,
    [int]$SampleIntervalMs = 500,
    [switch]$CapturePasses,
    [int]$LockWaitSeconds = 600,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
. (Join-Path $PSScriptRoot 'realgame.ps1')

$safeFeature = ($FeatureName -replace '[^A-Za-z0-9_-]', '_')
$outDir = Join-Path $repoRoot "local\realgame\specs\$safeFeature"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null
$timelinePath = Join-Path $outDir 'timeline.jsonl'
$probeScript = Join-Path $PSScriptRoot 'scripts\feature_recorder.py'

if (!(Test-Path -LiteralPath $probeScript -PathType Leaf)) {
    throw "Missing probe script: $probeScript"
}

if ($DryRun) {
    $report = [ordered]@{
        mode = 'dry_run'
        feature = $safeFeature
        output_dir = $outDir
        probe_script = $probeScript
        actor_filters = $ActorFilters
        gfx_clips = $GfxClips
        samples = $Samples
        capture_passes = [bool]$CapturePasses
        bl2_configured = [bool]$script:Game
        clean = $true
    }
    $report | ConvertTo-Json -Depth 5 | Write-Output
    return
}

# Must refuse on any pending recovery record before acquiring lock or touching files.
Assert-NoPendingRecords | ForEach-Object { Write-Host $_ }
Enter-RunLock -WaitSeconds $LockWaitSeconds
$lockHeld = $true
$backupDir = $null
$clean = $false
try {
    $backupDir = Backup-Saves
    Install-Driver -BlockSavesAtStart
    $game = Start-Game
    try {
        Wait-DriverReady
        Assert-SavesBlocked
        Invoke-GameReplyFile $probeScript -OutFolder "specs\$safeFeature" -AllowEmpty -NoTraceback | Out-Null

        $afJson = ($ActorFilters | ConvertTo-Json -Compress)
        if ($ActorFilters.Count -eq 0) { $afJson = '[]' } elseif ($ActorFilters.Count -eq 1) { $afJson = "[$afJson]" }
        $gfxJson = ($GfxClips | ConvertTo-Json -Compress)
        if ($GfxClips.Count -eq 0) { $gfxJson = '[]' } elseif ($GfxClips.Count -eq 1) { $gfxJson = "[$gfxJson]" }
        $tlEsc = $timelinePath.Replace('\', '\\')

        for ($i = 0; $i -lt $Samples; $i++) {
            Invoke-GameReply "record_snapshot_json('$tlEsc', actor_filters=$afJson, gfx_clips=$gfxJson)" -NoTraceback | Out-Null
            if ($i -eq 0) {
                Take-Shot $game (Join-Path $outDir 'ref_final.png') | Out-Null
            }
            if ($i + 1 -lt $Samples) { Start-Sleep -Milliseconds $SampleIntervalMs }
        }

        if ($CapturePasses) {
            # Pass-isolated snapshots mirroring oracle_v3_passes (toggle UE3 show flags via PC ConsoleCommand)
            $passes = @(
                @{ name = 'ref_nopost.png'; cmd = 'show postprocess' },
                @{ name = 'ref_nofog_nopost.png'; cmd = 'show fog' },
                @{ name = 'ref_nodshadow_nofog_nopost.png'; cmd = 'show dynamicshadows' }
            )
            foreach ($p in $passes) {
                Invoke-GameReply "get_pc().ConsoleCommand('$($p.cmd)')" -AllowEmpty -NoTraceback | Out-Null
                Start-Sleep -Milliseconds 350
                Take-Shot $game (Join-Path $outDir $p.name) | Out-Null
            }
            # Restore toggled flags cleanly
            foreach ($p in $passes) {
                Invoke-GameReply "get_pc().ConsoleCommand('$($p.cmd)')" -AllowEmpty -NoTraceback | Out-Null
            }
        }
    } finally {
        Stop-OwnGame $game | Out-Null
        Remove-Driver
    }
    $done = Complete-BackupRun $backupDir (Join-Path $outDir 'saves_compare.json')
    foreach ($line in $done.lines) { Write-Host $line }
    $clean = [bool]$done.clean
    if (!$clean) { throw "Save restore check failed; lock intentionally kept." }
} finally {
    Release-HeldInputs
    if ($lockHeld -and $clean) { Exit-RunLock }
}
