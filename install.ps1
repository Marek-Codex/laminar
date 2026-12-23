<#
.SYNOPSIS
    Installs obs-laminar into C:\ProgramData\obs-studio\plugins\obs-laminar.
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$Root = $PSScriptRoot
$PluginName = "obs-laminar"
$Dll = Join-Path $Root ".build\msvc\$PluginName.dll"
$LocaleSrc = Join-Path $Root "data\locale\en-US.ini"
$TargetDir = "C:\ProgramData\obs-studio\plugins\$PluginName"

function Remove-LegacyLayout {
    param([Parameter(Mandatory)][string]$PluginDir, [Parameter(Mandatory)][string[]]$LegacyFiles)
    $LegacyBin = Join-Path $PluginDir "bin\64bit"
    try {
        foreach ($name in $LegacyFiles) {
            $oldFile = Join-Path $LegacyBin $name
            if (Test-Path $oldFile) {
                Remove-Item -Path $oldFile -Force
            }
        }
        if ((Test-Path $LegacyBin) -and -not (Get-ChildItem -Path $LegacyBin -Force -ErrorAction SilentlyContinue)) {
            Remove-Item -Path $LegacyBin -Force
        }
        $BinDir = Join-Path $PluginDir "bin"
        if ((Test-Path $BinDir) -and -not (Get-ChildItem -Path $BinDir -Force -ErrorAction SilentlyContinue)) {
            Remove-Item -Path $BinDir -Force
        }
        $StrayLicense = Join-Path $PluginDir "LICENSE"
        if (Test-Path $StrayLicense) {
            Remove-Item -Path $StrayLicense -Force
        }
    } catch {
        throw "The new flattened plugin DLL is installed and SHA-256 verified at '$PluginDir', but removing the obsolete legacy files under '$LegacyBin' failed ($($_.Exception.Message)). Re-run install.ps1 from an elevated Administrator PowerShell or run the Windows .exe installer to finish removing the legacy bin\64bit files."
    }
}

$obsProc = Get-Process obs64 -ErrorAction SilentlyContinue
if ($obsProc) {
    Write-Error "OBS Studio (obs64.exe) is currently running (PID: $($obsProc.Id -join ', ')). Please close OBS Studio first and re-run install.ps1."
    exit 1
}

if (-not $SkipBuild -or -not (Test-Path $Dll)) {
    Write-Host "==> Building obs-laminar..."
    & (Join-Path $Root "scripts\build.ps1") -SkipTests
    if ($LASTEXITCODE -ne 0) { throw "Build failed" }
}
if (-not (Test-Path $Dll) -or (Get-Item $Dll).Length -le 0) {
    throw "Plugin DLL not found at $Dll."
}
if (-not (Test-Path $LocaleSrc) -or (Get-Item $LocaleSrc).Length -le 0) {
    throw "Locale file not found at $LocaleSrc."
}

$DestDll = Join-Path $TargetDir "$PluginName.dll"
$DestLocale = Join-Path $TargetDir "data\locale\en-US.ini"
$ExpectedHash = (Get-FileHash -Path $Dll -Algorithm SHA256).Hash

New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $TargetDir "data\locale") | Out-Null

Copy-Item -Path $Dll -Destination $DestDll -Force
Copy-Item -Path $LocaleSrc -Destination $DestLocale -Force

if (-not (Test-Path $DestDll) -or (Get-FileHash -Path $DestDll -Algorithm SHA256).Hash -ne $ExpectedHash) {
    throw "SHA-256 verification failed for $DestDll"
}
if (-not (Test-Path $DestLocale) -or (Get-Item $DestLocale).Length -le 0) {
    throw "Locale verification failed for $DestLocale"
}

Remove-LegacyLayout -PluginDir $TargetDir -LegacyFiles @("$PluginName.dll")

Write-Host "==> Installed obs-laminar to $TargetDir"
Get-ChildItem -Path $TargetDir -Recurse -File | Sort-Object FullName | ForEach-Object {
    Write-Host ("    {0} ({1:N0} bytes)" -f $_.FullName, $_.Length)
}
