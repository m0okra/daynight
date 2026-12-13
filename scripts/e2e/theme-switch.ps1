#requires -Version 7
<#
.SYNOPSIS
    End-to-end check of the daynight dark and light theme switch.

.DESCRIPTION
    Runs the real executable in scratch directories and verifies that the theme
    follows the Sun only when a target is enabled, that the system and
    application targets are independent, that an already correct value is left
    alone, and that a configuration without a [theme] section changes nothing.

    The three values under Themes\Personalize are snapshotted before anything
    runs and restored in a finally block, including values that did not exist.
    The screen visibly flickers while the test runs. The configurations point at
    wallpapers that do not exist, so the desktop is never repainted by this
    script; the one exception is the run that checks the generated default
    configuration, and the original wallpaper is restored for it as well.

.PARAMETER Executable
    The executable to test. Defaults to target/release/daynight.exe next to the
    repository, so a fresh `cargo build --release` is what gets exercised.

.PARAMETER Latitude
.PARAMETER Longitude
    Coordinates written into the test configurations. Default to 32 and 119.

.EXAMPLE
    pwsh -File scripts/e2e/theme-switch.ps1
#>
[CmdletBinding()]
param(
    [string]$Executable,
    [double]$Latitude = 32,
    [double]$Longitude = 119
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$PersonalizeKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize'
$ThemeValues = @('SystemUsesLightTheme', 'AppsUseLightTheme')
$ValueNames = $ThemeValues + 'ColorPrevalence'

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
$processes = [System.Collections.Generic.List[System.Diagnostics.Process]]::new()

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if ($Condition) {
        Write-Host "  PASS  $Message" -ForegroundColor Green
    } else {
        Write-Host "  FAIL  $Message" -ForegroundColor Red
        $failures.Add($Message)
    }
}

function Get-ThemeSnapshot {
    $properties = Get-ItemProperty -Path $PersonalizeKey -ErrorAction SilentlyContinue
    $snapshot = @{}
    foreach ($name in $ValueNames) {
        $present = $null -ne $properties -and ($properties.PSObject.Properties.Name -contains $name)
        $snapshot[$name] = if ($present) { [int]$properties.$name } else { $null }
    }
    return $snapshot
}

function Set-ThemeValue {
    param([string]$Name, [int]$Value)
    Set-ItemProperty -Path $PersonalizeKey -Name $Name -Value $Value -Type DWord
}

function Restore-ThemeSnapshot {
    param([hashtable]$Snapshot)

    foreach ($name in $ValueNames) {
        $value = $Snapshot[$name]
        if ($null -eq $value) {
            Remove-ItemProperty -Path $PersonalizeKey -Name $name -ErrorAction SilentlyContinue
        } else {
            Set-ThemeValue -Name $name -Value $value
        }
    }
}

function Format-Snapshot {
    param([hashtable]$Snapshot)
    return ($ValueNames | ForEach-Object { "$_=$($Snapshot[$_])" }) -join ' '
}

function New-RunDirectory {
    param([string]$Name)

    $directory = Join-Path $scratch $Name
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    Copy-Item $binary $directory
    return $directory
}

function Write-TestConfig {
    param(
        [string]$Directory,
        [bool]$IncludeTheme,
        [bool]$System = $false,
        [bool]$Apps = $false
    )

    # The wallpapers deliberately do not exist: the theme must be applied even
    # when the wallpaper cannot be, and the desktop is left alone.
    $lines = @(
        '[location]',
        "latitude = $Latitude",
        "longitude = $Longitude",
        '',
        '[wallpaper]',
        "day = '$(Join-Path $Directory 'missing-day.png')'",
        "night = '$(Join-Path $Directory 'missing-night.png')'",
        '',
        '[state]',
        'auto_switch = true'
    )
    if ($IncludeTheme) {
        $lines += @(
            '',
            '[theme]',
            "system = $($System.ToString().ToLowerInvariant())",
            "apps = $($Apps.ToString().ToLowerInvariant())"
        )
    }
    Set-Content -LiteralPath (Join-Path $Directory 'config.toml') -Value ($lines -join "`n") -Encoding utf8NoBOM
}

function Start-DayNight {
    param([string]$Directory)

    $process = Start-Process -FilePath (Join-Path $Directory 'daynight.exe') -WorkingDirectory $Directory -PassThru
    $processes.Add($process)
    Start-Sleep -Seconds 3
    return $process
}

function Stop-DayNight {
    param([System.Diagnostics.Process]$Process)

    if ($null -eq $Process -or $Process.HasExited) { return $false }
    & taskkill /PID $Process.Id | Out-Null
    return $Process.WaitForExit(5000)
}

function Get-Log {
    param([string]$Directory)

    $log = Join-Path $Directory 'runtime.log'
    if (Test-Path $log) { return Get-Content -LiteralPath $log }
    return @()
}

$repository = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Executable) { $Executable = Join-Path $repository 'target\release\daynight.exe' }
if (-not (Test-Path $Executable)) { throw "executable not found: $Executable" }
$Executable = (Resolve-Path $Executable).Path

$scratch = Join-Path $repository '.e2e-theme'
if (Test-Path $scratch) { Remove-Item $scratch -Recurse -Force }
New-Item -ItemType Directory -Path $scratch | Out-Null

$binary = Join-Path $scratch 'daynight.exe'
Copy-Item $Executable $binary

$original = Get-ThemeSnapshot
$originalWallpaper = [Wallpaper]::Get()
Write-Host "personalize key : $PersonalizeKey"
Write-Host "original values : $(Format-Snapshot $original)"
Write-Host "scratch directory: $scratch"

$expectedPhase = Get-ExpectedPhase -Now (Get-Date) -Latitude $Latitude -Longitude $Longitude
if ($null -eq $expectedPhase) { throw 'the reference formula produced no phase for this date' }
$expected = if ($expectedPhase -eq 'day') { 1 } else { 0 }
$opposite = 1 - $expected
Write-Host "expected phase  : $expectedPhase ($expected)"

try {
    Write-Host 'running with no [theme] section'
    $off = New-RunDirectory 'theme-off'
    Write-TestConfig -Directory $off -IncludeTheme $false
    $process = Start-DayNight -Directory $off
    Assert-True (-not $process.HasExited) 'the process stays alive'
    $after = Get-ThemeSnapshot
    Assert-True ((Format-Snapshot $after) -eq (Format-Snapshot $original)) 'the registry values are untouched when theme switching is off'
    $log = Get-Log -Directory $off
    Assert-True (-not ($log -match 'wrote (System|Apps)UsesLightTheme')) 'nothing was written when theme switching is off'
    Assert-True (-not ($log -match 'cleared ColorPrevalence')) 'the accent colour was never cleared'
    Assert-True ([bool]($log -match 'theme=false/false')) 'the log records both targets as disabled'
    Stop-DayNight -Process $process | Out-Null

    Write-Host 'running with both targets enabled'
    $both = New-RunDirectory 'theme-both'
    Write-TestConfig -Directory $both -IncludeTheme $true -System $true -Apps $true
    foreach ($name in $ThemeValues) { Set-ThemeValue -Name $name -Value $opposite }
    $process = Start-DayNight -Directory $both
    $after = Get-ThemeSnapshot
    Assert-True ($after['SystemUsesLightTheme'] -eq $expected) 'the system theme follows the phase'
    Assert-True ($after['AppsUseLightTheme'] -eq $expected) 'the application theme follows the phase'
    Assert-True ($after['ColorPrevalence'] -eq $original['ColorPrevalence']) 'the accent colour is left alone by default'
    $log = Get-Log -Directory $both
    Assert-True ([bool]($log -match "wrote SystemUsesLightTheme = $expected")) 'the log records the system write'
    Assert-True ([bool]($log -match "wrote AppsUseLightTheme = $expected")) 'the log records the application write'
    Assert-True ([bool]($log -match 'wallpaper missing')) 'a missing wallpaper does not block the theme'
    Assert-True (Stop-DayNight -Process $process) 'the process shuts down when asked'

    # A fresh instance is the only way to reconcile again: the running copy
    # keeps its applied phase in memory and the single-instance mutex stops a
    # second copy in the same directory from doing any work at all.
    Write-Host 'running again with both values already correct'
    $again = New-RunDirectory 'theme-again'
    Write-TestConfig -Directory $again -IncludeTheme $true -System $true -Apps $true
    $process = Start-DayNight -Directory $again
    $log = Get-Log -Directory $again
    Assert-True ([bool]($log -match "SystemUsesLightTheme already $expected")) 'an already correct system value is left alone'
    Assert-True ([bool]($log -match "AppsUseLightTheme already $expected")) 'an already correct application value is left alone'
    Assert-True (-not ($log -match 'wrote (System|Apps)UsesLightTheme')) 'nothing is rewritten when both values already match'

    Write-Host 'launching a second copy'
    $second = Start-Process -FilePath (Join-Path $again 'daynight.exe') -WorkingDirectory $again -PassThru
    $processes.Add($second)
    $exited = $second.WaitForExit(5000)
    Assert-True $exited 'the second copy exits instead of starting a duplicate'
    Assert-True (-not $process.HasExited) 'the first copy survives the second launch'
    Assert-True (Stop-DayNight -Process $process) 'the process shuts down when asked'
    Assert-True ([bool]((Get-Log -Directory $again) -match 'exit normally')) 'the log records a clean exit'

    Write-Host 'running with only the system target enabled'
    $systemOnly = New-RunDirectory 'theme-system'
    Write-TestConfig -Directory $systemOnly -IncludeTheme $true -System $true -Apps $false
    Set-ThemeValue -Name 'SystemUsesLightTheme' -Value $opposite
    Set-ThemeValue -Name 'AppsUseLightTheme' -Value $opposite
    $process = Start-DayNight -Directory $systemOnly
    $after = Get-ThemeSnapshot
    Assert-True ($after['SystemUsesLightTheme'] -eq $expected) 'the enabled target follows the phase'
    Assert-True ($after['AppsUseLightTheme'] -eq $opposite) 'the disabled target is never touched'
    Stop-DayNight -Process $process | Out-Null

    Write-Host 'running with no configuration at all'
    $fresh = New-RunDirectory 'theme-fresh'
    $process = Start-DayNight -Directory $fresh
    $generated = Join-Path $fresh 'config.toml'
    Assert-True (Test-Path $generated) 'config.toml is created next to the executable'
    if (Test-Path $generated) {
        $text = Get-Content -LiteralPath $generated -Raw
        Assert-True ($text -match '(?m)^\[theme\]$') 'the generated configuration has a [theme] section'
        Assert-True ($text -match '(?m)^system = false$') 'the system target defaults to false'
        Assert-True ($text -match '(?m)^apps = false$') 'the application target defaults to false'
    }
    $after = Get-ThemeSnapshot
    Assert-True ($after['SystemUsesLightTheme'] -eq $expected) 'the default configuration leaves the system theme alone'
    Assert-True ($after['AppsUseLightTheme'] -eq $opposite) 'the default configuration leaves the application theme alone'
    Stop-DayNight -Process $process | Out-Null
} finally {
    foreach ($process in $processes) {
        try {
            if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force }
        } catch { }
    }
    Restore-ThemeSnapshot -Snapshot $original
    Write-Host "restored values : $(Format-Snapshot (Get-ThemeSnapshot))"
    [Wallpaper]::Set($originalWallpaper)
    Write-Host "restored wallpaper: $([Wallpaper]::Get())"
    if (Test-Path $scratch) { Remove-Item $scratch -Recurse -Force }
}

if ($failures.Count -gt 0) {
    Write-Host "$($failures.Count) check(s) failed" -ForegroundColor Red
    exit 1
}
Write-Host 'all checks passed' -ForegroundColor Green
exit 0
