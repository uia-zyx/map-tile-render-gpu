@echo off
setlocal
cd /d "%~dp0"
rem Verify the actual interpreter, not just a WindowsApps/py launcher stub.
where py >nul 2>nul
if not errorlevel 1 (
  py -3 -c "import sys; sys.exit(0 if sys.version_info.major == 3 and sys.version_info.minor in range(10,100) else 1)" >nul 2>nul
  if not errorlevel 1 goto use_py
)
where python >nul 2>nul
if not errorlevel 1 (
  python -c "import sys; sys.exit(0 if sys.version_info.major == 3 and sys.version_info.minor in range(10,100) else 1)" >nul 2>nul
  if not errorlevel 1 goto use_python
)
where python3 >nul 2>nul
if not errorlevel 1 (
  python3 -c "import sys; sys.exit(0 if sys.version_info.major == 3 and sys.version_info.minor in range(10,100) else 1)" >nul 2>nul
  if not errorlevel 1 goto use_python3
)
echo A working Python 3.10+ interpreter is required. Install Python and run start.cmd again.
pause
exit /b 2
:use_py
py -3 tools\start_renderer.py --menu
set "rc=%errorlevel%"
goto finish
:use_python
python tools\start_renderer.py --menu
set "rc=%errorlevel%"
goto finish
:use_python3
python3 tools\start_renderer.py --menu
set "rc=%errorlevel%"
:finish
if not "%rc%"=="0" pause
exit /b %rc%
