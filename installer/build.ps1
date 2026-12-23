# Compila o release e gera target\installer\TraceWipe-<versão>-setup.exe.
$ErrorActionPreference = 'Stop'
$raiz = Split-Path $PSScriptRoot
$iscc = @("$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}, $env:ProgramFiles) |
    ForEach-Object { Join-Path $_ 'Inno Setup 6\ISCC.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 não encontrado: winget install JRSoftware.InnoSetup' }
Set-Location $raiz
cargo build --release
if ($LASTEXITCODE) { throw 'falha no cargo build' }
$versao = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
& $iscc "/DVersao=$versao" installer\tracewipe.iss
if ($LASTEXITCODE) { throw 'falha no Inno Setup' }
