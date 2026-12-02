param([Parameter(Mandatory)][string]$ReleaseTag)

$ErrorActionPreference = 'Stop'
$root = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$config = Get-Content -LiteralPath (Join-Path $root 'src-tauri/tauri.conf.json') -Raw | ConvertFrom-Json
$package = Get-Content -LiteralPath (Join-Path $root 'package.json') -Raw | ConvertFrom-Json
$version = $config.version
if ($version -cnotmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$' -or
    $ReleaseTag -cne "v$version" -or $package.version -cne $version) {
    throw 'Release tag, Tauri version, and package version must agree on a stable release.'
}
if (-not $env:DESKTOP_ALCHEMY_UPDATE_PUBLIC_KEY -or
    (-not $env:TAURI_SIGNING_PRIVATE_KEY -and -not $env:TAURI_SIGNING_PRIVATE_KEY_PATH)) {
    throw 'Configure the Desktop Alchemy update public key and the Tauri signing private key.'
}

$overlay = Join-Path ([System.IO.Path]::GetTempPath()) ("desktop-alchemy-updater-" + [guid]::NewGuid() + '.json')
$artifactDir = Join-Path $root 'output/signed-update'
$installerName = "Desktop-Alchemy-Windows-x64-v$version-setup.exe"
$installer = Join-Path $artifactDir $installerName
try {
    $publicKey = $env:DESKTOP_ALCHEMY_UPDATE_PUBLIC_KEY.Trim()
    $overlayConfig = @{ plugins = @{ updater = @{ pubkey = $publicKey } } } | ConvertTo-Json -Depth 8
    [System.IO.File]::WriteAllText($overlay, $overlayConfig)
    $started = [DateTime]::UtcNow
    $signingKey = $env:TAURI_SIGNING_PRIVATE_KEY
    $signingKeyPath = $env:TAURI_SIGNING_PRIVATE_KEY_PATH
    $signingPassword = $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD
    try {
        $env:TAURI_SIGNING_PRIVATE_KEY = $null
        $env:TAURI_SIGNING_PRIVATE_KEY_PATH = $null
        $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $null
        & (Join-Path $PSScriptRoot 'package.ps1') -TauriConfig $overlay
    } finally {
        $env:TAURI_SIGNING_PRIVATE_KEY = $signingKey
        $env:TAURI_SIGNING_PRIVATE_KEY_PATH = $signingKeyPath
        $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $signingPassword
    }
    $bundleRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'src-tauri/target' }
    $nsisDir = Join-Path $bundleRoot 'release/bundle/nsis'
    $packages = @(Get-ChildItem -LiteralPath $nsisDir -Filter "*_${version}_x64-setup.exe" -File |
        Where-Object { $_.LastWriteTimeUtc -ge $started.AddSeconds(-2) })
    if ($packages.Count -ne 1) { throw 'The build must produce exactly one fresh Windows x64 NSIS installer.' }
    New-Item -ItemType Directory -Force -Path $artifactDir | Out-Null
    $manifestPath = Join-Path $artifactDir 'latest.json'
    if (Test-Path -LiteralPath $manifestPath) { Remove-Item -LiteralPath $manifestPath }
    Copy-Item -LiteralPath $packages[0].FullName -Destination $installer -Force
    Push-Location $root
    try {
        & pnpm exec tauri signer sign --app-version $version $installer
        if ($LASTEXITCODE -ne 0) { throw 'Could not sign the NSIS installer.' }
        & node scripts/verify-update-signature.mjs $version $installer
        if ($LASTEXITCODE -ne 0) { throw 'Update signature did not pass verification.' }
    } finally { Pop-Location }

    $manifest = @{
        version = $version
        platforms = @{
            'windows-x86_64' = @{
                url = "https://github.com/Desktop-Alchemy/Desktop-Alchemy/releases/download/$ReleaseTag/$installerName"
                signature = [System.IO.File]::ReadAllText("$installer.sig").Trim()
            }
        }
    }
    [System.IO.File]::WriteAllText($manifestPath, ($manifest | ConvertTo-Json -Depth 8))
} finally {
    if (Test-Path -LiteralPath $overlay) { Remove-Item -LiteralPath $overlay }
}
