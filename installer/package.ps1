[CmdletBinding()]
param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$Version = "1.2.2"
$StageRoot = Join-Path $Root "dist\stage"
$PluginStage = Join-Path $StageRoot "obs-laminar"
$LocaleStage = Join-Path $PluginStage "data\locale"
$SdkStage = Join-Path $StageRoot "laminar-sdk"
$MonitorStage = Join-Path $StageRoot "laminar-monitor"
$SdkBin = Join-Path $SdkStage "bin"
$SdkInclude = Join-Path $SdkStage "include"
$SdkLib = Join-Path $SdkStage "lib"
$DistDir = Join-Path $Root "dist"

$ObsPluginDll = Join-Path $Root ".build\msvc\obs-laminar.dll"
$ReleaseDir = Join-Path $Root "target\x86_64-pc-windows-msvc\release"

if (-not $SkipBuild) {
    Write-Host "==> Building release artifacts (obs-laminar Qt6 plugin + laminar.dll + laminar-cli.exe + laminar-monitor.exe)..."
    & (Join-Path $Root "scripts\build.ps1") -SkipTests
    if ($LASTEXITCODE -ne 0) { throw "Release build failed" }
}
foreach ($req in @($ObsPluginDll, (Join-Path $ReleaseDir "laminar.dll"), (Join-Path $ReleaseDir "laminar-cli.exe"), (Join-Path $ReleaseDir "laminar-monitor.exe"))) {
    if (-not (Test-Path $req)) { throw "Missing required release binary: $req" }
}

Write-Host "==> Staging OBS plugin, Monitor, and SDK layouts..."
if (Test-Path $StageRoot) { Remove-Item -Recurse -Force $StageRoot }
if (Test-Path $DistDir) {
    Get-ChildItem -Path $DistDir -File | Where-Object { $_.Extension -in ".zip", ".exe" -or $_.Name -eq "SHA256SUMS.txt" } | Remove-Item -Force
}
New-Item -ItemType Directory -Force -Path $PluginStage, $LocaleStage, $MonitorStage, $SdkBin, $SdkInclude | Out-Null

Copy-Item $ObsPluginDll (Join-Path $PluginStage "obs-laminar.dll") -Force
Copy-Item (Join-Path $Root "data\locale\en-US.ini") (Join-Path $LocaleStage "en-US.ini") -Force
Copy-Item (Join-Path $Root "LICENSE") (Join-Path $StageRoot "LICENSE") -Force

$SdkCmake = Join-Path $SdkStage "cmake"
$SdkBindingsCs = Join-Path $SdkStage "bindings\csharp"
$SdkBindingsPy = Join-Path $SdkStage "bindings\python"
$SdkDocs = Join-Path $SdkStage "docs"
$SdkExamples = Join-Path $SdkStage "examples"
New-Item -ItemType Directory -Force -Path $SdkCmake, $SdkBindingsCs, $SdkBindingsPy, $SdkDocs, $SdkExamples | Out-Null

Copy-Item (Join-Path $ReleaseDir "laminar.dll") (Join-Path $SdkBin "laminar.dll") -Force
Copy-Item (Join-Path $ReleaseDir "laminar-cli.exe") (Join-Path $SdkBin "laminar-cli.exe") -Force
Copy-Item (Join-Path $ReleaseDir "laminar-monitor.exe") (Join-Path $SdkBin "laminar-monitor.exe") -Force
Copy-Item (Join-Path $ReleaseDir "laminar-monitor.exe") (Join-Path $MonitorStage "laminar-monitor.exe") -Force
Copy-Item (Join-Path $Root "LICENSE") (Join-Path $MonitorStage "LICENSE") -Force
Copy-Item (Join-Path $Root "include\laminar.h") (Join-Path $SdkInclude "laminar.h") -Force
Copy-Item (Join-Path $Root "include\laminar.hpp") (Join-Path $SdkInclude "laminar.hpp") -Force
Copy-Item (Join-Path $Root "cmake\LaminarConfig.cmake") (Join-Path $SdkCmake "LaminarConfig.cmake") -Force
Copy-Item (Join-Path $Root "bindings\csharp\Laminar.cs") (Join-Path $SdkBindingsCs "Laminar.cs") -Force
Copy-Item (Join-Path $Root "bindings\csharp\PlexusForge.Laminar.csproj") (Join-Path $SdkBindingsCs "PlexusForge.Laminar.csproj") -Force
Copy-Item (Join-Path $Root "bindings\python\laminar.py") (Join-Path $SdkBindingsPy "laminar.py") -Force
Copy-Item (Join-Path $Root "bindings\python\pyproject.toml") (Join-Path $SdkBindingsPy "pyproject.toml") -Force
Copy-Item (Join-Path $Root "docs\PROTOCOL.md") (Join-Path $SdkDocs "PROTOCOL.md") -Force
Copy-Item (Join-Path $Root "docs\INTEGRATION.md") (Join-Path $SdkDocs "INTEGRATION.md") -Force
Copy-Item (Join-Path $Root "examples\*") $SdkExamples -Force
Copy-Item (Join-Path $Root "LICENSE") (Join-Path $SdkStage "LICENSE") -Force

$ImplibPath = Join-Path $ReleaseDir "laminar.dll.lib"
if (Test-Path $ImplibPath) {
    New-Item -ItemType Directory -Force -Path $SdkLib | Out-Null
    Copy-Item $ImplibPath (Join-Path $SdkLib "laminar.dll.lib") -Force
}

Write-Host "==> Auditing PE exports and imports..."
$Dumpbin = Get-ChildItem "C:\Program Files\Microsoft Visual Studio" -Recurse -Filter "dumpbin.exe" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match "Hostx64\\x64\\dumpbin\.exe$" } |
    Select-Object -First 1 -ExpandProperty FullName

if (-not $Dumpbin) {
    $Dumpbin = Get-ChildItem "C:\Program Files (x86)\Microsoft Visual Studio" -Recurse -Filter "dumpbin.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match "Hostx64\\x64\\dumpbin\.exe$" } |
        Select-Object -First 1 -ExpandProperty FullName
}

if ($Dumpbin) {
    $ObsDllPath = Join-Path $PluginStage "obs-laminar.dll"
    $ObsExports = & $Dumpbin /NOLOGO /EXPORTS $ObsDllPath
    $RequiredObsExports = @(
        "obs_module_set_pointer",
        "obs_module_ver",
        "obs_module_load",
        "obs_module_unload",
        "obs_module_set_locale",
        "obs_module_free_locale",
        "obs_module_get_string",
        "obs_module_author",
        "obs_module_name",
        "obs_module_description"
    )
    foreach ($sym in $RequiredObsExports) {
        if (-not ($ObsExports | Select-String -SimpleMatch $sym)) {
            throw "Missing required export in obs-laminar.dll: $sym"
        }
    }
    Write-Host "    Verified $($RequiredObsExports.Count)/$($RequiredObsExports.Count) required OBS exports in obs-laminar.dll."

    $SdkDllPath = Join-Path $SdkBin "laminar.dll"
    $SdkExports = & $Dumpbin /NOLOGO /EXPORTS $SdkDllPath
    $RequiredSdkExports = @(
        "laminar_version",
        "laminar_now_ns",
        "laminar_clean_orphans",
        "laminar_sender_create_d3d11",
        "laminar_receiver_create_d3d11"
    )
    foreach ($sym in $RequiredSdkExports) {
        if (-not ($SdkExports | Select-String -SimpleMatch $sym)) {
            throw "Missing required export in laminar.dll: $sym"
        }
    }
    Write-Host "    Verified $($RequiredSdkExports.Count)/$($RequiredSdkExports.Count) key SDK exports in laminar.dll."

    # obs-laminar.dll uses OBS 33's bundled Qt6Core/Gui/Widgets (zero Qt6Svg / Debug / Spout DLLs)
    $ForbiddenObs = @(
        "VCRUNTIME140D.dll",
        "ucrtbased.dll",
        "Qt6Svg.dll",
        "SpoutLibrary.dll",
        "Spout.dll"
    )
    $ObsImports = & $Dumpbin /NOLOGO /DEPENDENTS $ObsDllPath
    foreach ($bad in $ForbiddenObs) {
        if ($ObsImports | Select-String -SimpleMatch $bad) {
            throw "Forbidden DLL dependency '$bad' found in obs-laminar.dll"
        }
    }

    # SDK and CLI stay 100% pure Rust with zero Qt6 dependencies.
    $ForbiddenSdk = @(
        "VCRUNTIME140D.dll",
        "ucrtbased.dll",
        "Qt6Core.dll",
        "Qt6Gui.dll",
        "Qt6Widgets.dll",
        "Qt6Svg.dll",
        "SpoutLibrary.dll",
        "Spout.dll"
    )
    foreach ($binPath in @((Join-Path $SdkBin "laminar.dll"), (Join-Path $SdkBin "laminar-cli.exe"), (Join-Path $SdkBin "laminar-monitor.exe"))) {
        $Imports = & $Dumpbin /NOLOGO /DEPENDENTS $binPath
        $Leaf = Split-Path -Leaf $binPath
        foreach ($bad in $ForbiddenSdk) {
            if ($Imports | Select-String -SimpleMatch $bad) {
                throw "Forbidden DLL dependency '$bad' found in $Leaf"
            }
        }
    }
    Write-Host "    Verified 0 forbidden DLL imports across all 4 binaries."
} else {
    Write-Warning "dumpbin.exe not found; skipping PE export/import audit."
}

Write-Host "==> Creating portable OBS plugin zip..."
$PluginZip = Join-Path $DistDir "obs-laminar-$Version-windows-x64.zip"
if (Test-Path $PluginZip) { Remove-Item -Force $PluginZip }
Compress-Archive -Path $PluginStage, (Join-Path $StageRoot "LICENSE") -DestinationPath $PluginZip -CompressionLevel Optimal

Write-Host "==> Creating portable Laminar Monitor zip..."
$MonitorZip = Join-Path $DistDir "laminar-monitor-$Version-windows-x64.zip"
if (Test-Path $MonitorZip) { Remove-Item -Force $MonitorZip }
Compress-Archive -Path $MonitorStage -DestinationPath $MonitorZip -CompressionLevel Optimal

Write-Host "==> Creating Laminar SDK zip..."
$SdkZip = Join-Path $DistDir "laminar-sdk-$Version-windows-x64.zip"
if (Test-Path $SdkZip) { Remove-Item -Force $SdkZip }
Compress-Archive -Path $SdkStage -DestinationPath $SdkZip -CompressionLevel Optimal

Write-Host "==> Compiling Inno Setup 6 installer..."
$Iscc = @(
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "C:\Program Files\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $Iscc) { throw "Inno Setup 6 (ISCC.exe) not found" }

& $Iscc "/DAppVersion=$Version" "/DStageRoot=$StageRoot" "/DOutputDir=$DistDir" (Join-Path $PSScriptRoot "obs-laminar.iss")
if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }

if (Test-Path $StageRoot) { Remove-Item -Recurse -Force $StageRoot }

Write-Host "==> Writing SHA256SUMS.txt..."
$InstallerPath = Join-Path $DistDir "obs-laminar-$Version-windows-x64-installer.exe"
$Sums = @($PluginZip, $MonitorZip, $SdkZip, $InstallerPath) | ForEach-Object {
    $h = (Get-FileHash -Algorithm SHA256 $_).Hash.ToLowerInvariant()
    "$h  $(Split-Path -Leaf $_)"
}
Set-Content -Path (Join-Path $DistDir "SHA256SUMS.txt") -Value $Sums -Encoding ASCII

Write-Host "==> Packaging complete:"
Get-ChildItem $DistDir -File | ForEach-Object { Write-Host ("    {0} ({1:N0} bytes)" -f $_.Name, $_.Length) }
