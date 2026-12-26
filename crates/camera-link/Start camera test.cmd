@echo off
rem Opens the LogicCut camera test. It changes no Windows setting.
setlocal
title LogicCut camera test
cd /d "%~dp0"
set "APP=dist\logiccut-camera-test.exe"

rem One number stands for every file the program is made from. The program is
rem built again when that number changes, so an old one is never tested by mistake.
set "SOURCE="
set "BUILT="
for /f %%H in ('powershell -NoProfile -Command "$h = (Get-ChildItem src, web, Cargo.toml, Cargo.lock, ..\media-core\src, ..\media-core\Cargo.toml, ..\..\studio-ui\Inter.woff2 -Recurse -File -ErrorAction Stop | Sort-Object FullName | Get-FileHash).Hash -join ' '; (Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::ASCII.GetBytes($h)))).Hash"') do set "SOURCE=%%H"
if exist "%APP%" if exist dist\built-from.txt set /p BUILT=<dist\built-from.txt
if defined SOURCE if "%SOURCE%"=="%BUILT%" goto run

echo Building the program from the files on this PC.
echo This can take several minutes and downloads nothing.
cargo build --release --locked --offline -j 3 --target-dir target
if errorlevel 1 goto failed
if not exist dist mkdir dist
if exist dist\built-from.txt del dist\built-from.txt
copy /y target\release\logiccut-camera-test.exe dist\ >nul
if errorlevel 1 goto busy
if defined SOURCE >dist\built-from.txt echo %SOURCE%

:run
"%APP%" %*
exit /b %errorlevel%

:busy
echo.
echo The new program could not be saved. Close any other camera test window, then open this again.
pause
exit /b 1

:failed
echo.
echo The camera test could not be built. Nothing was started.
pause
exit /b 1
