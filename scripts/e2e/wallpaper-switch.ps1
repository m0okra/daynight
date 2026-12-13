#requires -Version 7
<#
.SYNOPSIS
    End-to-end check of the daynight wallpaper switch.

.DESCRIPTION
    Runs the real executable in a scratch directory and verifies that a first
    run without a configuration copies the current wallpaper next to the
    executable, that it applies the wallpaper that matches the current phase,
    that the second launch exits instead of starting a duplicate, and that it
    shuts down cleanly.

    The desktop wallpaper is changed while the test runs and is always restored
    in a finally block. No synthetic input is sent, so the test never touches
    whatever window currently has focus.

.PARAMETER Executable
    The executable to test. Defaults to target/release/daynight.exe next to the
    repository, so a fresh `cargo build --release` is what gets exercised.

.PARAMETER Latitude
.PARAMETER Longitude
    Coordinates written into the test configuration. Default to 32 and 119.

.EXAMPLE
    pwsh -File scripts/e2e/wallpaper-switch.ps1
#>
[CmdletBinding()]
param(
    [string]$Executable,
    [double]$Latitude = 32,
    [double]$Longitude = 119
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class Wallpaper {
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern int SystemParametersInfoW(uint action, uint param, string value, uint flags);

    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern int SystemParametersInfoW(uint action, uint param, StringBuilder value, uint flags);

    public static string Get() {
        var buffer = new StringBuilder(260);
        if (SystemParametersInfoW(0x0073, 260, buffer, 0) == 0) {
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        }
        return buffer.ToString();
    }

    public static void Set(string path) {
        if (SystemParametersInfoW(0x0014, 0, path, 0x01 | 0x02) == 0) {
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        }
    }
}
'@ -Language CSharp

#region Solar position

# The PowerToys sunrise equation, kept independent from the Rust implementation
# so the test cross-checks it rather than repeating its arithmetic.
function Get-SunTimes {
    param(
        [datetime]$Date,
        [double]$Latitude,
        [double]$Longitude
    )

    $zenith = 90.833
    $n1 = [int][Math]::Floor(275.0 * $Date.Month / 9.0)
    $n2 = [int][Math]::Floor(($Date.Month + 9.0) / 12.0)
    $n3 = [int][Math]::Floor(1.0 + [Math]::Floor(($Date.Year - (4.0 * [Math]::Floor($Date.Year / 4.0)) + 2.0) / 3.0))
    $n = $n1 - ($n2 * $n3) + $Date.Day - 30
    $longitudeHours = $Longitude / 15.0

    $toRadians = { param($d) $d * [Math]::PI / 180.0 }
    $toDegrees = { param($r) $r * 180.0 / [Math]::PI }

    function Measure-Time([bool]$IsSunrise) {
        $t = if ($IsSunrise) { $n + ((6 - $longitudeHours) / 24.0) } else { $n + ((18 - $longitudeHours) / 24.0) }
        $meanAnomaly = (0.9856 * $t) - 3.289
        $trueLongitude = $meanAnomaly +
            (1.916 * [Math]::Sin((& $toRadians $meanAnomaly))) +
            (0.020 * [Math]::Sin(2 * (& $toRadians $meanAnomaly))) + 282.634
        $trueLongitude %= 360.0
        if ($trueLongitude -lt 0) { $trueLongitude += 360.0 }

        $rightAscension = & $toDegrees ([Math]::Atan(0.91764 * [Math]::Tan((& $toRadians $trueLongitude))))
        $rightAscension %= 360.0
        if ($rightAscension -lt 0) { $rightAscension += 360.0 }
        $longitudeQuadrant = [Math]::Floor($trueLongitude / 90.0) * 90.0
        $ascensionQuadrant = [Math]::Floor($rightAscension / 90.0) * 90.0
        $rightAscension = ($rightAscension + ($longitudeQuadrant - $ascensionQuadrant)) / 15.0

        $sinDeclination = 0.39782 * [Math]::Sin((& $toRadians $trueLongitude))
        $cosDeclination = [Math]::Cos([Math]::Asin($sinDeclination))
        $cosHourAngle = ([Math]::Cos((& $toRadians $zenith)) -
            ($sinDeclination * [Math]::Sin((& $toRadians $Latitude)))) /
            ($cosDeclination * [Math]::Cos((& $toRadians $Latitude)))
        if ($cosHourAngle -gt 1.0 -or $cosHourAngle -lt -1.0) { return $null }

        $hourAngle = if ($IsSunrise) {
            360.0 - (& $toDegrees ([Math]::Acos($cosHourAngle)))
        } else {
            & $toDegrees ([Math]::Acos($cosHourAngle))
        }
        $hourAngle /= 15.0
        $localMeanTime = $hourAngle + $rightAscension - (0.06571 * $t) - 6.622
        $utcHours = ($localMeanTime - $longitudeHours) % 24.0
        if ($utcHours -lt 0) { $utcHours += 24.0 }
        return $utcHours
    }

    function Convert-ToLocal([double]$UtcHours) {
        $hours = [int][Math]::Floor($UtcHours)
        $minutes = [int](($UtcHours - $hours) * 60.0)
        if ($minutes -eq 60) { $minutes = 0; $hours = ($hours + 1) % 24 }
        # The equation yields a time of day, not an instant: at 119 degrees east
        # the local sunrise of a date is 22:55 UTC on the day before. Trying the
        # neighbouring UTC dates and keeping the one that converts back to the
        # requested local date removes the ambiguity without assuming an offset.
        foreach ($offset in -1, 0, 1) {
            $utc = [datetime]::new($Date.Year, $Date.Month, $Date.Day, $hours, $minutes, 0, [System.DateTimeKind]::Utc).AddDays($offset)
            $local = [System.TimeZoneInfo]::ConvertTimeFromUtc($utc, [System.TimeZoneInfo]::Local)
            if ($local.Date -eq $Date.Date) { return $local }
        }
        return $null
    }

    $rise = Measure-Time $true
    $set = Measure-Time $false
    [pscustomobject]@{
        Sunrise = if ($null -ne $rise) { Convert-ToLocal $rise } else { $null }
        Sunset  = if ($null -ne $set) { Convert-ToLocal $set } else { $null }
    }
}

function Get-ExpectedPhase {
    param([datetime]$Now, [double]$Latitude, [double]$Longitude)

    $today = Get-SunTimes -Date $Now.Date -Latitude $Latitude -Longitude $Longitude
    if (-not $today.Sunrise -or -not $today.Sunset) { return $null }
    if ($Now -ge $today.Sunrise -and $Now -lt $today.Sunset) { return 'day' }

    # Before sunrise the active phase started at yesterday's sunset.
    $yesterday = Get-SunTimes -Date $Now.Date.AddDays(-1) -Latitude $Latitude -Longitude $Longitude
    if (-not $yesterday.Sunset -or -not $today.Sunrise) { return $null }
    if ($Now -lt $today.Sunrise -and $Now -ge $yesterday.Sunset) { return 'night' }
    if ($Now -ge $today.Sunset) { return 'night' }
    return $null
}

#endregion

$failures = [System.Collections.Generic.List[string]]::new()

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if ($Condition) {
        Write-Host "  PASS  $Message" -ForegroundColor Green
    } else {
        Write-Host "  FAIL  $Message" -ForegroundColor Red
        $failures.Add($Message)
    }
}

function Remove-ScratchHistory {
    param([string]$Prefix)

    # Setting the wallpaper also appends it to the shell's recent-wallpaper
    # list, so the scratch images are taken back out of it.
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers'
    if (-not (Test-Path $key)) { return }
    $properties = Get-ItemProperty -Path $key
    foreach ($property in $properties.PSObject.Properties) {
        if ($property.Name -notmatch '^BackgroundHistoryPath\d+$') { continue }
        if ($property.Value -isnot [string]) { continue }
        if ($property.Value.StartsWith($Prefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            Remove-ItemProperty -Path $key -Name $property.Name -ErrorAction SilentlyContinue
            Write-Host "  removed stale history entry $($property.Name)"
        }
    }
}

$repository = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Executable) { $Executable = Join-Path $repository 'target\release\daynight.exe' }
if (-not (Test-Path $Executable)) { throw "executable not found: $Executable" }
$Executable = (Resolve-Path $Executable).Path

$scratch = Join-Path $repository '.e2e'
if (Test-Path $scratch) { Remove-Item $scratch -Recurse -Force }
New-Item -ItemType Directory -Path $scratch | Out-Null

$original = [Wallpaper]::Get()
Write-Host "original wallpaper: $original"
Write-Host "scratch directory : $scratch"

$dayImage = Join-Path $scratch 'day.png'
$nightImage = Join-Path $scratch 'night.png'
$first = $null
$second = $null
$seed = $null

try {
    # Two solid-colour images that belong to this test only, so a passing run
    # cannot be confused with the user's own wallpapers.
    Add-Type -AssemblyName System.Drawing
    foreach ($spec in @(@($dayImage, 255, 196, 61), @($nightImage, 40, 52, 96))) {
        $bitmap = New-Object System.Drawing.Bitmap(64, 64)
        $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
        $graphics.Clear([System.Drawing.Color]::FromArgb(255, $spec[1], $spec[2], $spec[3]))
        $graphics.Dispose()
        $bitmap.Save($spec[0], [System.Drawing.Imaging.ImageFormat]::Png)
        $bitmap.Dispose()
    }

    $binary = Join-Path $scratch 'daynight.exe'
    Copy-Item $Executable $binary

    # A run without a configuration seeds both entries from the image the shell
    # is showing, so this has to happen before the intended pair is written.
    Write-Host 'checking the first-run provisioning'
    $fresh = Join-Path $scratch 'first-run'
    New-Item -ItemType Directory -Path $fresh | Out-Null
    $freshBinary = Join-Path $fresh 'daynight.exe'
    Copy-Item $Executable $freshBinary
    [Wallpaper]::Set($nightImage)
    $seed = Start-Process -FilePath $freshBinary -WorkingDirectory $fresh -PassThru
    Start-Sleep -Seconds 3
    & taskkill /PID $seed.Id | Out-Null
    $null = $seed.WaitForExit(5000)

    $seededDay = Join-Path $fresh 'day.png'
    $seededNight = Join-Path $fresh 'night.png'
    Assert-True (Test-Path $seededDay) 'the current wallpaper is copied next to the executable as day.<ext>'
    Assert-True (Test-Path $seededNight) 'the current wallpaper is copied next to the executable as night.<ext>'
    Assert-True ((Get-FileHash $seededDay).Hash -eq (Get-FileHash $nightImage).Hash) 'the copy is the image that was showing'
    $seeded = Join-Path $fresh 'config.toml'
    Assert-True (Test-Path $seeded) 'the first run writes a configuration of its own'
    if (Test-Path $seeded) {
        $seededText = Get-Content -LiteralPath $seeded -Raw
        Assert-True ($seededText -match [regex]::Escape($seededDay)) 'the configuration points at day.<ext>'
        Assert-True ($seededText -match [regex]::Escape($seededNight)) 'the configuration points at night.<ext>'
        # The coordinates are not asserted here: the detection worker may have
        # already replaced the (0, 0) placeholder before the process is stopped.
    }

    Write-Host 'running the configured executable'

    $config = @"
[location]
latitude = $Latitude
longitude = $Longitude

[wallpaper]
day = '$dayImage'
night = '$nightImage'

[state]
auto_switch = true
"@
    Set-Content -LiteralPath (Join-Path $scratch 'config.toml') -Value $config -Encoding utf8NoBOM

    Write-Host 'running the executable'
    $first = Start-Process -FilePath $binary -WorkingDirectory $scratch -PassThru
    Start-Sleep -Seconds 3

    Assert-True (-not $first.HasExited) 'the process stays alive'

    $expected = Get-ExpectedPhase -Now (Get-Date) -Latitude $Latitude -Longitude $Longitude
    $applied = [Wallpaper]::Get()
    Write-Host "  expected phase: $expected"
    Write-Host "  wallpaper now : $applied"
    Assert-True ($null -ne $expected) 'the reference formula produced a phase'
    if ($expected -eq 'day') {
        Assert-True ($applied -eq $dayImage) 'the daytime wallpaper was applied'
    } elseif ($expected -eq 'night') {
        Assert-True ($applied -eq $nightImage) 'the night-time wallpaper was applied'
    }

    $written = Join-Path $scratch 'config.toml'
    Assert-True (Test-Path $written) 'config.toml exists next to the executable'
    $log = Join-Path $scratch 'runtime.log'
    Assert-True (Test-Path $log) 'runtime.log exists next to the executable'
    if (Test-Path $log) {
        $entries = Get-Content -LiteralPath $log
        Assert-True ([bool]($entries -match 'applied')) 'the log records the applied wallpaper'
        Assert-True (-not ($entries -match 'cannot update the tray icon')) 'the tray icon was registered'
    }

    Write-Host 'launching a second copy'
    $second = Start-Process -FilePath $binary -WorkingDirectory $scratch -PassThru
    $exited = $second.WaitForExit(5000)
    Assert-True $exited 'the second copy exits instead of starting a duplicate'
    Assert-True (-not $first.HasExited) 'the first copy survives the second launch'

    Write-Host 'requesting a graceful shutdown'
    & taskkill /PID $first.Id | Out-Null
    $stopped = $first.WaitForExit(5000)
    Assert-True $stopped 'the process shuts down when asked'
    if (Test-Path $log) {
        Assert-True ([bool]((Get-Content -LiteralPath $log) -match 'exit normally')) 'the log records a clean exit'
    }
} finally {
    foreach ($process in @($first, $second, $seed)) {
        if ($null -ne $process) {
            try { if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force } } catch { }
        }
    }
    [Wallpaper]::Set($original)
    Write-Host "restored wallpaper: $([Wallpaper]::Get())"
    Remove-ScratchHistory -Prefix $scratch
    if (Test-Path $scratch) { Remove-Item $scratch -Recurse -Force }
}

if ($failures.Count -gt 0) {
    Write-Host "$($failures.Count) check(s) failed" -ForegroundColor Red
    exit 1
}
Write-Host 'all checks passed' -ForegroundColor Green
exit 0
