# Install vuoro, the digital KVM, from the latest GitHub release.
#
#   irm https://raw.githubusercontent.com/jacksonsieben/vuoro/main/install.ps1 | iex
#
# Installs for the current user (no admin needed) and starts vuoro.
# Set $env:VUORO_VERSION = "v0.1.0" to pick a release.

$ErrorActionPreference = "Stop"
$repo = "jacksonsieben/vuoro"
$version = if ($env:VUORO_VERSION) { $env:VUORO_VERSION } else { "latest" }

$api = if ($version -eq "latest") {
    "https://api.github.com/repos/$repo/releases/latest"
} else {
    "https://api.github.com/repos/$repo/releases/tags/$version"
}

Write-Host "> Looking up the $version release"
$release = Invoke-RestMethod -Uri $api -Headers @{ "User-Agent" = "vuoro-installer" }

$arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }
$asset = $release.assets | Where-Object { $_.name -like "*_$arch-setup.exe" } | Select-Object -First 1
if (-not $asset) {
    # No native ARM64 build yet: Windows on ARM runs the x64 one.
    $asset = $release.assets | Where-Object { $_.name -like "*_x64-setup.exe" } | Select-Object -First 1
}
if (-not $asset) { throw "No Windows installer in $($release.tag_name)" }

$out = Join-Path $env:TEMP $asset.name
Write-Host "> Downloading $($asset.name)"
Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $out -UseBasicParsing

Write-Host "> Installing"
Start-Process -FilePath $out -ArgumentList "/S" -Wait

$exe = Join-Path $env:LOCALAPPDATA "vuoro\vuoro.exe"
if (Test-Path $exe) {
    Write-Host "> Starting vuoro"
    Start-Process -FilePath $exe
}
Remove-Item $out -ErrorAction SilentlyContinue
Write-Host "vuoro $($release.tag_name) is installed. It lives in your tray."
