# Builds the program for passing it on. Rust writes the paths of the source files into the program,
# and with them the name of the Windows user. This replaces them and checks the result.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$out = Join-Path $root 'target\publish'

# Added to the flags in .cargo\config.toml. The variable RUSTFLAGS would replace them.
$flags = "$cargo=cargo", "$root=src" | ForEach-Object { "'--remap-path-prefix=$_'" }
$config = Join-Path $root 'target\publish.toml'
New-Item -ItemType Directory -Force (Join-Path $root 'target') | Out-Null
$text = "[target.x86_64-pc-windows-msvc]`nrustflags = [$($flags -join ', ')]`n"
[IO.File]::WriteAllText($config, $text)

Push-Location $root
try {
    cargo build --release --locked -p besen-app --config $config --target-dir $out
    if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
} finally {
    Pop-Location
}

$exe = Join-Path $out 'release\vincents-besen.exe'
$bytes = [IO.File]::ReadAllBytes($exe)
foreach ($encoding in [Text.Encoding]::GetEncoding(28591), [Text.Encoding]::Unicode) {
    if ($encoding.GetString($bytes).IndexOf("\$env:USERNAME\", [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        throw "The program still contains the user name. Do not publish it: $exe"
    }
}
Write-Host "Ready to pass on: $exe"
Write-Host "SHA-256: $((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash)"
