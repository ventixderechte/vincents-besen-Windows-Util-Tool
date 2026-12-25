# Copies Vincents Besen to "Program Files", so that the areas with administrator rights work, and
# adds an entry to the start menu. -Remove undoes both.
param([switch]$Remove, [string]$Checksum)

# First and without any cmdlet: load modules from Windows only. Otherwise a module in the documents
# folder could replace commands and would run with administrator rights.
$env:PSModulePath = [IO.Path]::Combine([Environment]::SystemDirectory, 'WindowsPowerShell\v1.0\Modules')

$ErrorActionPreference = 'Stop'
$german = [Globalization.CultureInfo]::CurrentUICulture.TwoLetterISOLanguageName -eq 'de'
function Get-Text([string]$De, [string]$En) { if ($german) { $De } else { $En } }

$source = Join-Path $PSScriptRoot '..\target\release\vincents-besen.exe'
$folder = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Vincents Besen'
$target = Join-Path $folder 'vincents-besen.exe'
# GetFolderPath('CommonPrograms') follows the environment variable ProgramData, which a user can change.
$drive = [IO.Path]::GetPathRoot([Environment]::SystemDirectory)
$programs = Join-Path $drive 'ProgramData\Microsoft\Windows\Start Menu\Programs'
$shortcut = Join-Path $programs 'Vincents Besen.lnk'

$me = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    $arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    if ($Remove) {
        $arguments += ' -Remove'
    } elseif (Test-Path -LiteralPath $source) {
        $arguments += " -Checksum $((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash)"
    } else {
        Write-Host (Get-Text 'Das Programm fehlt. Zuerst bauen: cargo build --release' 'The program is missing. Build it first: cargo build --release')
        exit 1
    }
    try {
        $process = Start-Process (Join-Path ([Environment]::SystemDirectory) 'WindowsPowerShell\v1.0\powershell.exe') $arguments -Verb RunAs -Wait -PassThru
    } catch {
        Write-Host (Get-Text 'Abgebrochen. Es wurde nichts verändert.' 'Cancelled. Nothing was changed.')
        exit 1
    }
    if ($process.ExitCode -eq 0) { Write-Host (Get-Text 'Fertig.' 'Done.') } else { Write-Host (Get-Text 'Das hat nicht geklappt.' 'That did not work.') }
    exit $process.ExitCode
}

try {
    if ($Remove) {
        # Only what this script created. Settings and history in the user profile stay.
        foreach ($file in $shortcut, $target) {
            if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file }
        }
        if ((Test-Path -LiteralPath $folder) -and -not (Get-ChildItem -LiteralPath $folder -Force)) {
            Remove-Item -LiteralPath $folder
        }
        exit 0
    }
    if (-not (Test-Path -LiteralPath $source)) {
        throw (Get-Text 'Das Programm fehlt. Zuerst bauen: cargo build --release' 'The program is missing. Build it first: cargo build --release')
    }
    # A new folder inherits the rights of "Program Files": only administrators may change it.
    if (-not (Test-Path -LiteralPath $folder)) { New-Item -ItemType Directory -Path $folder | Out-Null }
    Copy-Item -LiteralPath $source -Destination $target -Force
    # The copy is checked, because no normal program can change it from now on.
    if ($Checksum -and (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash -ne $Checksum) {
        Remove-Item -LiteralPath $target
        throw (Get-Text 'Die Programmdatei wurde während der Installation verändert. Die Kopie ist wieder entfernt.' 'The program file was changed during the installation. The copy has been removed again.')
    }
    if (-not (Test-Path -LiteralPath $programs)) { exit 0 }
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    $link.TargetPath = $target
    $link.Description = (Get-Text 'Windows aufräumen' 'Clean up Windows')
    $link.Save()
    exit 0
} catch {
    Write-Host "$(Get-Text 'Fehler' 'Error'): $($_.Exception.Message)"
    Write-Host (Get-Text 'Läuft Vincents Besen noch? Dann zuerst schließen.' 'Is Vincents Besen still running? Close it first.')
    Read-Host (Get-Text 'Eingabetaste zum Beenden' 'Press Enter to close')
    exit 1
}
