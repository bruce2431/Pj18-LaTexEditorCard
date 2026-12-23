param(
    [switch]$Offline,
    [switch]$Install,
    [switch]$Integration,
    [string]$TargetDir = (Join-Path ([IO.Path]::GetTempPath()) 'pj18-pdf-target')
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
$tools=Join-Path $root '.tool/rust'
$sharedRust=Join-Path (Split-Path $root -Parent) '.tools/rust'
$rust=@($tools,$sharedRust) | Where-Object { Test-Path -LiteralPath (Join-Path $_ 'bin/cargo.exe') } | Select-Object -First 1
$oldPath,$oldHome,$oldTarget,$oldLib=$env:PATH,$env:CARGO_HOME,$env:CARGO_TARGET_DIR,$env:PJ18_WINDOWS_LIB
Push-Location $PSScriptRoot
try {
    if($rust) {
        $mingw=Join-Path $tools 'mingw64/bin'
        if(!(Test-Path -LiteralPath "$mingw/gcc.exe")){throw '需要 .tool/rust/mingw64/bin/gcc.exe'}
        if([IO.Path]::GetFullPath($TargetDir) -match '[^\x00-\x7F]'){throw 'GNU 构建目录需要英文路径，请用 -TargetDir 指定。'}
        $env:PATH="$(Join-Path $rust 'bin');$mingw;$oldPath"
        $env:CARGO_HOME=Join-Path $tools 'cargo_home'
    }
    $env:CARGO_TARGET_DIR=[IO.Path]::GetFullPath($TargetDir)
    $flags=@('--locked','--release')
    if($Offline){$flags+='--offline'}
    if($rust){
        # MinGW cannot resolve the non-ASCII registry path when linking WinRT.
        & cargo fetch --locked --target x86_64-pc-windows-gnu $(if($Offline){'--offline'})
        if($LASTEXITCODE){throw '缺少 Windows 绑定'}
        $deps=Join-Path $env:CARGO_TARGET_DIR 'release/deps'
        New-Item -ItemType Directory -Force -Path $deps | Out-Null
        $lib=Get-Item "$env:CARGO_HOME/registry/src/*/windows_x86_64_gnu-0.52.6/lib/libwindows.0.52.0.a" | Select-Object -First 1
        Copy-Item -LiteralPath $lib.FullName -Destination $deps -Force
        $env:PJ18_WINDOWS_LIB=$deps
    }
    & cargo fmt --check
    if($LASTEXITCODE){throw 'Rust 格式检查失败'}
    & cargo test @flags
    if($LASTEXITCODE){throw 'Rust 测试失败'}
    if($Integration){
        $oldBin=$env:FLORIA_TEX_BIN
        try {
            if(!$oldBin){$env:FLORIA_TEX_BIN=Join-Path $root '.claude/preview/pdf/backend/tex/texmfs/install/miktex/bin/x64'}
            & cargo test @flags -- --ignored
            if($LASTEXITCODE){throw '临时书稿回归测试失败'}
        }finally{$env:FLORIA_TEX_BIN=$oldBin}
    }
    & cargo build @flags
    if($LASTEXITCODE){throw 'Rust 构建失败'}
    $binary=Join-Path $env:CARGO_TARGET_DIR 'release/PDFComplier.exe'
    & $binary --version
    if($LASTEXITCODE){throw 'exe 无法运行'}
    if($Install){
        $backend=Join-Path $root '.claude/preview/pdf/backend'
        $dest=Join-Path $backend 'PDFComplier.exe'
        $archive=Join-Path $root '.achrives/backups/pdf-card'
        New-Item -ItemType Directory -Force -Path $archive,$backend | Out-Null
        $stage=Join-Path $backend ("PDFComplier-"+[Guid]::NewGuid().ToString('N')+'.tmp')
        Copy-Item -LiteralPath $binary -Destination $stage
        try {
            if(Test-Path -LiteralPath $dest){
                $backup=Join-Path $archive ('PDFComplier-'+(Get-Date -Format yyyyMMddHHmmssffff)+'.exe')
                [IO.File]::Replace($stage,$dest,$backup)
            }else{[IO.File]::Move($stage,$dest)}
        } finally {if(Test-Path -LiteralPath $stage){Remove-Item -LiteralPath $stage}}
        Write-Output "已安装 $dest"
    }
    Write-Output "构建完成 $binary"
} finally {
    Pop-Location
    $env:PJ18_WINDOWS_LIB=$oldLib
    $env:PATH,$env:CARGO_HOME,$env:CARGO_TARGET_DIR=$oldPath,$oldHome,$oldTarget
}
