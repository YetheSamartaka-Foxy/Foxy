@echo off
setlocal EnableExtensions EnableDelayedExpansion

pushd "%~dp0\.." || exit /b 1

where cargo >nul 2>nul
if errorlevel 1 (
    echo Error: cargo was not found in PATH.
    popd
    exit /b 1
)

where iscc >nul 2>nul
if errorlevel 1 (
    echo Error: Inno Setup compiler ^(iscc^) was not found in PATH.
    echo Install Inno Setup and ensure iscc.exe is available in PATH.
    popd
    exit /b 1
)

for /f "tokens=2" %%A in ('findstr /b /c:"# " CHANGELOG.md') do (
    set "APP_VERSION=%%A"
    goto :version_found
)

:version_found
if not defined APP_VERSION (
    echo Error: Could not read release version from CHANGELOG.md.
    popd
    exit /b 1
)

for /f %%H in ('git rev-parse --short HEAD') do set "COMMIT_HASH=%%H"
if not defined COMMIT_HASH (
    echo Error: Could not get git commit hash.
    popd
    exit /b 1
)

set "OUTPUT_SUFFIX=-prerelease-%COMMIT_HASH%"

if not exist dist mkdir dist

echo [1/2] Building Windows pre-release...
cargo build --release --locked --features prerelease --target x86_64-pc-windows-msvc -p Foxy
if errorlevel 1 (
    echo Error: Windows pre-release build failed.
    popd
    exit /b 1
)

echo [2/2] Building Windows installer...
iscc /DAppVersion="%APP_VERSION%" /DSourceDir="..\..\target\x86_64-pc-windows-msvc\release" /DOutputSuffix="%OUTPUT_SUFFIX%" installer\windows\foxy-setup.iss
if errorlevel 1 (
    echo Error: Windows installer build failed.
    popd
    exit /b 1
)

set "FOXY_INSTALLER_PATH=dist\Foxy-%APP_VERSION%-setup%OUTPUT_SUFFIX%.exe"
powershell.exe -NoProfile -NonInteractive -Command "$ErrorActionPreference = 'Stop'; $path = $env:FOXY_INSTALLER_PATH; $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant(); Set-Content -LiteralPath ($path + '.sha256') -Value ($hash + '  ' + [IO.Path]::GetFileName($path) + [char]10) -Encoding Ascii -NoNewline"
if errorlevel 1 (
    echo Error: Windows installer checksum failed.
    popd
    exit /b 1
)

echo.
echo Built installer: %FOXY_INSTALLER_PATH%

popd
endlocal
