param(
    [ValidateSet("x64", "arm64")]
    [string]$Arch = "x64",
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
Set-Location $RepoRoot

if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = (Get-Content -Raw (Join-Path $RepoRoot "VERSION")).Trim()
}
$Version = $Version.TrimStart("v")

$Triple = if ($Arch -eq "arm64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
$BuiltExe = Join-Path $RepoRoot "target\$Triple\release\QuillDock.exe"
$SourceExe = Join-Path $RepoRoot "dist\QuillDock-$Arch.exe"
if (Test-Path $BuiltExe) {
    New-Item -ItemType Directory -Force -Path (Join-Path $RepoRoot "dist") | Out-Null
    Copy-Item $BuiltExe $SourceExe -Force
}
if (-not (Test-Path $SourceExe)) {
    throw "Missing built binary: $SourceExe"
}

$iscc = Get-Command iscc.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -First 1
if (-not $iscc) {
    $candidates = @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles}\Inno Setup 6\ISCC.exe",
        "${env:LOCALAPPDATA}\Programs\Inno Setup 6\ISCC.exe"
    )
    $iscc = $candidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
}
if (-not $iscc) {
    throw "Inno Setup compiler (ISCC.exe) not found."
}

& $iscc "/DAppVersion=$Version" "/DAppArch=$Arch" "windows\resources\installer.iss"
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

$Installer = Join-Path $RepoRoot "dist\QuillDock-$Version-windows-$Arch-setup.exe"
if (-not (Test-Path $Installer)) {
    throw "Expected installer not found: $Installer"
}
Write-Host "Created $Installer"
