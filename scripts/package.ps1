param([string]$TauriConfig)

$ErrorActionPreference='Stop'
$root=[System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
& (Join-Path $root 'scripts/build-plugins.ps1') -Release
Push-Location $root
try {
    $arguments = @('tauri', 'build', '--bundles', 'nsis')
    if ($TauriConfig) { $arguments += @('--config', $TauriConfig) }
    & pnpm @arguments
    if ($LASTEXITCODE -ne 0) { throw 'Tauri build failed' }
}
finally { Pop-Location }
