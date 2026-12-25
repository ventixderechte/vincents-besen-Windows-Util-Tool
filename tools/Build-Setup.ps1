# Builds the program and packs it into one setup file. Needs Inno Setup 7:
# winget install JRSoftware.InnoSetup.7
$ErrorActionPreference = 'Stop'
$places = "$env:LOCALAPPDATA\Programs", $env:ProgramFiles, ${env:ProgramFiles(x86)}
$compiler = $places | ForEach-Object { Join-Path $_ 'Inno Setup 7\ISCC.exe' } |
    Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not $compiler) { throw 'Inno Setup 7 is missing. Install it with: winget install JRSoftware.InnoSetup.7' }

& (Join-Path $PSScriptRoot 'Build-Release.ps1')
& $compiler /Q (Join-Path $PSScriptRoot 'Setup.iss')
if ($LASTEXITCODE -ne 0) { throw 'The setup could not be built.' }

$setup = (Resolve-Path (Join-Path $PSScriptRoot '..\target\setup\Vincents-Besen-Setup.exe')).Path
Write-Host "Setup: $setup"
Write-Host "SHA-256: $((Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash)"
