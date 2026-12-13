@echo off
setlocal EnableExtensions DisableDelayedExpansion
chcp 65001 >nul
title TeamSeatWatch 一键启动

set "TSW_EXIT_CODE=1"
set "PYTHONUTF8=1"
if /i "%~1"=="--help" goto usage
if /i "%~1"=="-h" goto usage

if not exist "%~dp0deploy\manage.py" (
    echo [错误] 缺少 deploy\manage.py，请将启动脚本保留在项目根目录。
    goto finish
)

rem 直接调用 Windows Python 和 Docker，不执行 wsl.exe。
where docker.exe >nul 2>&1
if errorlevel 1 if exist "%ProgramFiles%\Docker\Docker\resources\bin\docker.exe" set "PATH=%ProgramFiles%\Docker\Docker\resources\bin;%PATH%"

py -3 --version >nul 2>&1
if not errorlevel 1 (
    py -3 "%~dp0deploy\manage.py" %*
    goto result
)
python --version >nul 2>&1
if not errorlevel 1 (
    python "%~dp0deploy\manage.py" %*
    goto result
)
echo [错误] 未找到 Python 3，请安装 Windows 版 Python 3 并加入 PATH。
goto finish

:result
set "TSW_EXIT_CODE=%errorlevel%"
if not "%TSW_EXIT_CODE%"=="0" echo [错误] 操作未完成，请查看上方提示和 docs\deployment.md。
goto finish

:usage
echo TeamSeatWatch 一键启动
echo.
echo 双击 start.bat 即可启动；首次启动按提示设置至少 12 个字符的管理员密码。
echo 前提：Windows Python 3 和 Docker Desktop，使用 Linux 容器模式。
echo 直接调用 Docker，不需要 Ubuntu、WSL 集成或 Docker 主机网络功能。
echo Docker Desktop 自身仍需使用 WSL2 或 Hyper-V 后端运行 Linux 容器。
echo.
echo 用法：
echo   start.bat                       启动或首次安装
echo   start.bat --check               只检查运行环境
echo   start.bat start --build         重建镜像并启动
echo   start.bat status                查看状态
echo   start.bat logs                  查看日志
echo   start.bat stop                  停止服务
echo   start.bat reset-password        重设管理员密码
echo.
echo 安装资料默认保存在 %%LOCALAPPDATA%%\Apophis-TeamSeatWatch。
echo --data-dir 可指定 Windows 路径；同一安装始终使用相同目录。
set "TSW_EXIT_CODE=0"

:finish
echo.
if not defined TSW_NO_PAUSE pause
exit /b %TSW_EXIT_CODE%
