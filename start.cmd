@echo off
setlocal
cd /d "%~dp0"
where py >nul 2>nul
if not errorlevel 1 (
  py -3 tools\start_renderer.py --menu
) else (
  where python >nul 2>nul
  if errorlevel 1 (
    echo Python 3 is required. Install Python and run start.cmd again.
    pause
    exit /b 2
  )
  python tools\start_renderer.py --menu
)
if errorlevel 1 pause
