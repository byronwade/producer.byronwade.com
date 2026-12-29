@echo off
title Cue - Your local teleprompter
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0Start-Cue.ps1"
if errorlevel 1 pause
