# Build D-Browser trên Windows. Cần: Rust (https://rustup.rs) và Visual Studio Build Tools (Desktop C++).
# Có NSIS 3 (https://nsis.sourceforge.io) thì tạo thêm bộ cài trong thư mục phat-hanh.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
cargo test
if ($LASTEXITCODE) { throw 'cargo test lỗi' }
cargo build --release
if ($LASTEXITCODE) { throw 'cargo build lỗi' }
Copy-Item target\release\D-Browser.exe ..\D-Browser.exe -Force
Write-Host 'Xong: D-Browser.exe'

$nsis = @("${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($nsis) {
    $v = ([regex]'(?m)^version = "(.+?)"').Match((Get-Content Cargo.toml -Raw)).Groups[1].Value
    New-Item phat-hanh\goc\tools -ItemType Directory -Force | Out-Null
    Copy-Item ..\D-Browser.exe, ..\WebView2Loader.dll, README.md, LICENSE.txt phat-hanh\goc -Force
    Copy-Item ..\tools\aria2c.exe, ..\tools\aria2-COPYING.txt phat-hanh\goc\tools -Force
    & $nsis "-DVERSION=$v" "-DSRC=$PSScriptRoot\phat-hanh\goc" installer\setup.nsi
    if ($LASTEXITCODE) { throw 'makensis lỗi' }
    Move-Item installer\D-Browser-Setup.exe phat-hanh\ -Force
    $h = (Get-FileHash phat-hanh\D-Browser-Setup.exe -Algorithm SHA256).Hash.ToLower()
    [IO.File]::WriteAllText("$PSScriptRoot\phat-hanh\SHA256SUMS.txt", "$h  D-Browser-Setup.exe`n")
    Write-Host "Xong: phat-hanh\D-Browser-Setup.exe ($v)"
}
