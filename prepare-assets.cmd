@echo off
setlocal
cd /d "%~dp0"
docker compose -f tools/compose.assets.yml run --rm --build prepare-assets %*
set "result=%ERRORLEVEL%"
if not "%result%"=="0" pause
exit /b %result%
