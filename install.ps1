$ErrorActionPreference = "Stop"

$Root = $PSScriptRoot
$StagePlugin = Join-Path $Root "dist\stage\obs-laminar"
$Dll = Join-Path $StagePlugin "bin\64bit\obs-laminar.dll"
$TargetDir = "C:\ProgramData\obs-studio\plugins\obs-laminar"

if (Get-Process obs64 -ErrorAction SilentlyContinue) {
    Write-Error "OBS Studio (obs64.exe) is currently running. Please close OBS Studio first and re-run install.ps1."
    exit 1
}

if (-not (Test-Path $Dll)) {
    Write-Host "==> Packaged plugin not found; building first..."
    & (Join-Path $Root "installer\package.ps1")
    if ($LASTEXITCODE -ne 0) { throw "Packaging failed" }
}

if (Test-Path $TargetDir) {
    Remove-Item -Recurse -Force $TargetDir
}
New-Item -ItemType Directory -Force -Path "C:\ProgramData\obs-studio\plugins" | Out-Null
Copy-Item -Path $StagePlugin -Destination "C:\ProgramData\obs-studio\plugins\" -Recurse -Force

Write-Host "==> Installed obs-laminar to $TargetDir"
Get-ChildItem -Path $TargetDir -Recurse -File | ForEach-Object {
    Write-Host ("    {0} ({1:N0} bytes)" -f $_.FullName, $_.Length)
}
