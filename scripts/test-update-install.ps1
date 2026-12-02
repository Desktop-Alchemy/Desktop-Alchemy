param([string]$MakeNsis = (Join-Path $env:LOCALAPPDATA 'tauri/NSIS/makensis.exe'))

$ErrorActionPreference = 'Stop'
$root = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$fixture = Join-Path $root ('.local/updater-nsis-test-' + [guid]::NewGuid().ToString('N'))
$key = Join-Path $fixture 'update.key'
$install = Join-Path $fixture 'installed'
$oldInstaller = Join-Path $fixture 'old.exe'
$newInstaller = Join-Path $fixture 'new.exe'
$lastCrypto = $env:TAURI_SIGNING_PRIVATE_KEY_PATH
$lastPassword = $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD
$lastPrivateKey = $env:TAURI_SIGNING_PRIVATE_KEY
$lastConfig = $env:TAURI_CONFIG
$lastFixture = $env:ALCHEMY_UPDATE_TEST_FIXTURE
New-Item -ItemType Directory -Path $fixture -Force | Out-Null
Push-Location $root
try {
    foreach ($item in @(@{ Installer = $oldInstaller; Version = '0.1.0' }, @{ Installer = $newInstaller; Version = '0.2.0' })) {
        $source = Join-Path $fixture "v$($item.Version).txt"
        $restart = Join-Path $fixture 'fixture-client.cmd'
        $script = Join-Path $fixture 'fixture.nsi'
        [IO.File]::WriteAllText($source, $item.Version)
        [IO.File]::WriteAllLines($restart, @('@echo off', 'copy /y "%~dp0version.txt" "%~dp0started.txt" > nul'))
        @'
!include LogicLib.nsh
!include FileFunc.nsh
Name "Desktop Alchemy update fixture"
OutFile "${OUTPUT}"
InstallDir "${FIXTURE_INSTALL}"
RequestExecutionLevel user
Section
  SetOutPath "$INSTDIR"
  File "/oname=version.txt" "${VERSION_FILE}"
  File "${RESTART_FILE}"
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/R" $1
  ${IfNot} ${Errors}
    Exec '"$SYSDIR\cmd.exe" /d /c ""$INSTDIR\fixture-client.cmd""'
  ${EndIf}
SectionEnd
'@ | Set-Content -LiteralPath $script -Encoding UTF8
        & $MakeNsis /V2 "/DOUTPUT=$($item.Installer)" "/DFIXTURE_INSTALL=$install" "/DVERSION_FILE=$source" "/DRESTART_FILE=$restart" $script
        if ($LASTEXITCODE -ne 0) { throw 'Could not compile isolated NSIS fixture.' }
    }
    $initial = Start-Process -FilePath $oldInstaller -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
    if ($initial.ExitCode -ne 0) { throw 'Baseline fixture install failed.' }
    $preferences = Join-Path $install 'preferences.json'
    [IO.File]::WriteAllText($preferences, '{"fixture":"preserve"}')

    $null = & pnpm exec tauri signer generate --ci --password '' --write-keys $key
    if ($LASTEXITCODE -ne 0) { throw 'Temporary update test key generation failed.' }
    $env:TAURI_SIGNING_PRIVATE_KEY = $null
    $env:TAURI_SIGNING_PRIVATE_KEY_PATH = $key
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ''
    $null = & pnpm exec tauri signer sign --app-version 0.2.0 $newInstaller
    if ($LASTEXITCODE -ne 0) { throw 'Could not sign the NSIS fixture.' }
    Remove-Item -LiteralPath $key
    $env:TAURI_SIGNING_PRIVATE_KEY_PATH = $null
    $env:TAURI_CONFIG = '{"bundle":{"resources":[]}}'
    & cargo build --manifest-path src-tauri/Cargo.toml --locked --features diagnostics --bin desktop-alchemy
    if ($LASTEXITCODE -ne 0) { throw 'Native updater fixture build failed.' }
    $env:ALCHEMY_UPDATE_TEST_FIXTURE = $fixture
    $fixtureClient = Start-Process -FilePath (Join-Path $root 'src-tauri/target/debug/desktop-alchemy.exe') -WindowStyle Hidden -Wait -PassThru
    if ($fixtureClient.ExitCode -ne 0) { throw "Native updater fixture failed ($($fixtureClient.ExitCode))." }
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    $marker = Join-Path $install 'started.txt'
    while (-not (Test-Path -LiteralPath $marker) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 200 }
    if (-not (Test-Path -LiteralPath $marker) -or [IO.File]::ReadAllText($marker) -ne '0.2.0' -or
        [IO.File]::ReadAllText($preferences) -ne '{"fixture":"preserve"}') {
        throw 'Update did not relaunch the new fixture with preferences preserved.'
    }
    'Verified signed quiet NSIS upgrade, restart, preferences, tamper rejection and version binding.'
} finally {
    if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key }
    $env:TAURI_SIGNING_PRIVATE_KEY_PATH = $lastCrypto
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $lastPassword
    $env:TAURI_SIGNING_PRIVATE_KEY = $lastPrivateKey
    $env:TAURI_CONFIG = $lastConfig
    $env:ALCHEMY_UPDATE_TEST_FIXTURE = $lastFixture
    Pop-Location
}
