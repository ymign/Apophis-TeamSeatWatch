@echo off
setlocal EnableExtensions DisableDelayedExpansion
chcp 65001 >nul
title Apophis-TeamSeatWatch 2.0

set "ROOT=%~dp0"
set "EXE=%ROOT%teamseatwatch.exe"
set "CARGO_TARGET_DIR=%LOCALAPPDATA%\tsw-rust-target"
set "RELEASE_EXE=%CARGO_TARGET_DIR%\release\teamseatwatch.exe"
if "%TSW_DATA_DIR%"=="" set "TSW_DATA_DIR=%ROOT%data"
set "REBUILD=0"

if "%TSW_BIND%"=="" set "TSW_BIND=127.0.0.1:18443"

:parse_args
if "%~1"=="" goto after_args
if /i "%~1"=="--help" goto usage
if /i "%~1"=="-h" goto usage
if /i "%~1"=="--rebuild" (
    set "REBUILD=1"
    shift
    goto parse_args
)
if /i "%~1"=="--port" (
    if "%~2"=="" (
        echo [ERROR] Missing port number after --port.
        exit /b 1
    )
    set "TSW_BIND=127.0.0.1:%~2"
    shift
    shift
    goto parse_args
)
shift
goto parse_args

:after_args
if "%REBUILD%"=="1" goto build_app
if exist "%EXE%" goto run_app
if exist "%RELEASE_EXE%" (
    copy /Y "%RELEASE_EXE%" "%EXE%" >nul
    goto run_app
)

:build_app
echo.
echo [1/2] Building frontend workbench (web/dist)...
if exist "%ROOT%web\package.json" (
    pushd "%ROOT%web"
    where pnpm >nul 2>&1
    if errorlevel 1 (
        echo [ERROR] pnpm not found. Please install Node.js and pnpm first.
        popd
        if "%TSW_NO_PAUSE%"=="" pause
        exit /b 1
    )
    if not exist "node_modules" call pnpm install
    call pnpm run build
    if errorlevel 1 (
        echo [ERROR] Frontend build failed.
        popd
        if "%TSW_NO_PAUSE%"=="" pause
        exit /b 1
    )
    popd
)

echo.
echo [2/2] Building Rust single-file executable (Release)...
set "VS2022_BT=C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools"
if exist "%VS2022_BT%\VC\Tools\MSVC" (
    for /f "delims=" %%V in ('dir /b /ad /o-n "%VS2022_BT%\VC\Tools\MSVC"') do (
        set "MSVC_DIR=%VS2022_BT%\VC\Tools\MSVC\%%V"
        goto found_msvc
    )
)
:found_msvc
if defined MSVC_DIR (
    set "VSINSTALLDIR=%VS2022_BT%\"
    set "VCINSTALLDIR=%VS2022_BT%\VC\"
    set "VSCMD_ARG_TGT_ARCH=x64"
    set "VCToolsInstallDir=%MSVC_DIR%\"
    set "SDK_ROOT=C:\Program Files (x86)\Windows Kits\10"
    for /f "delims=" %%S in ('dir /b /ad /o-n "C:\Program Files (x86)\Windows Kits\10\Lib" 2^>nul') do (
        if exist "C:\Program Files (x86)\Windows Kits\10\Include\%%S\um\Windows.h" (
            set "SDK_VER=%%S"
            goto found_sdk
        )
    )
)
:found_sdk
if defined MSVC_DIR if defined SDK_VER (
    set "VC_BIN=%MSVC_DIR%\bin\Hostx64\x64"
    set "WindowsSdkDir=%SDK_ROOT%\"
    set "WindowsSDKVersion=%SDK_VER%\"
    set "PATH=%VC_BIN%;%SDK_ROOT%\bin\%SDK_VER%\x64;%PATH%"
    set "INCLUDE=%MSVC_DIR%\include;%SDK_ROOT%\Include\%SDK_VER%\ucrt;%SDK_ROOT%\Include\%SDK_VER%\um;%SDK_ROOT%\Include\%SDK_VER%\shared;%SDK_ROOT%\Include\%SDK_VER%\winrt"
    set "LIB=%MSVC_DIR%\lib\x64;%SDK_ROOT%\Lib\%SDK_VER%\ucrt\x64;%SDK_ROOT%\Lib\%SDK_VER%\um\x64"
    set "CC=%VC_BIN%\cl.exe"
    set "CXX=%VC_BIN%\cl.exe"
    set "CC_x86_64_pc_windows_msvc=%VC_BIN%\cl.exe"
    set "CXX_x86_64_pc_windows_msvc=%VC_BIN%\cl.exe"
    set "CMAKE_GENERATOR=NMake Makefiles"
)
set "PATH=%USERPROFILE%\.cargo\bin;C:\Program Files\CMake\bin;C:\Program Files\NASM;%LOCALAPPDATA%\bin\NASM;C:\Program Files\LLVM\bin;%PATH%"
if exist "C:\Program Files\LLVM\bin\libclang.dll" set "LIBCLANG_PATH=C:\Program Files\LLVM\bin"
where cargo >nul 2>&1
if errorlevel 1 (
    echo [ERROR] Rust cargo not found. Install from https://rustup.rs first.
    if "%TSW_NO_PAUSE%"=="" pause
    exit /b 1
)
pushd "%ROOT%"
if exist "src\static_assets.rs" copy /b "src\static_assets.rs"+,, >nul 2>&1
cargo build --release
if errorlevel 1 (
    echo [ERROR] Rust release build failed. Check logs above.
    popd
    if "%TSW_NO_PAUSE%"=="" pause
    exit /b 1
)
copy /Y "%RELEASE_EXE%" "%EXE%" >nul
popd

:run_app
echo.
echo ============================================================
echo   Apophis-TeamSeatWatch 2.0 (Rust Pure Protocol / Zero Docker)
echo   URL:  http://%TSW_BIND%
echo   Data: %TSW_DATA_DIR%
echo   Press Ctrl+C to stop gracefully.
echo ============================================================
echo.
"%EXE%"
set "EXIT_CODE=%errorlevel%"
if not "%EXIT_CODE%"=="0" (
    echo.
    echo [WARN] Process exited with code: %EXIT_CODE%
    if "%TSW_NO_PAUSE%"=="" pause
)
exit /b %EXIT_CODE%

:usage
echo Doraemon TSW Workbench (Apophis-TeamSeatWatch 2.0) Launcher
echo.
echo Usage:
echo   start.bat                  Start server and open workbench in browser
echo   start.bat --port 19000     Start server on a custom local port
echo   start.bat --rebuild        Rebuild frontend + Rust release binary then start
echo.
echo Environment variables:
echo   TSW_BIND                   Listen address (default: 127.0.0.1:18443)
echo   TSW_DATA_DIR               SQLite + master.key + backups directory (default: .\data)
echo   TSW_NO_OPEN=1              Disable auto-opening browser (alias: TSW_NO_BROWSER=1)
echo   TSW_NO_PAUSE=1             Do not pause on exit
echo.
exit /b 0