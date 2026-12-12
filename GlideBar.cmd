@echo off
setlocal

if not "%~1"=="" goto preview

if not exist "%~dp0GlideBar.exe" goto build
if not exist "%~dp0work\portable\windhawk.exe" goto build
if not exist "%~dp0work\portable\AppData\Engine\Mods\64\glidebar.dll" goto build

start "" "%~dp0GlideBar.exe"
exit /b 0

:build
powershell.exe -NoProfile -File "%~dp0Build.ps1"
if errorlevel 1 (
    pause
    exit /b 1
)
start "" "%~dp0GlideBar.exe"
exit /b 0

:preview
powershell.exe -NoProfile -File "%~dp0Preview.ps1" %*
if errorlevel 1 (
    pause
    exit /b 1
)
