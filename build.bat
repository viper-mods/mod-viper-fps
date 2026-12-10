@echo off
rem Builds viper_fps.dll on Windows. Needs Rust (rustup). Double-click it.
setlocal
cd /d "%~dp0"
where cargo >nul 2>nul || (echo Rust not found. Install from https://rustup.rs and re-run. & pause & exit /b 1)
rustup target add x86_64-pc-windows-msvc
rem Keep local paths (your user name) out of the DLL.
cargo build --release --locked --config "target.x86_64-pc-windows-msvc.rustflags=['-C', 'link-arg=/NOENTRY', '-C', 'link-arg=/NODEFAULTLIB', '-C', 'link-arg=/DYNAMICBASE', '--remap-path-prefix=%USERPROFILE%=~']"
if errorlevel 1 (echo Build failed. & pause & exit /b 1)
if not exist dist mkdir dist
copy /y target\x86_64-pc-windows-msvc\release\viper_fps.dll dist\ >nul
copy /y viper_fps.ui.html dist\ >nul
copy /y viper_fps.toml dist\ >nul
rem Install into the game's mods folder when it is found (set GAME_MODS to override).
if not defined GAME_MODS set "GAME_MODS=C:\Grand Theft Auto VI\game\mods"
if exist "%GAME_MODS%" (
  copy /y dist\viper_fps.dll "%GAME_MODS%\" >nul && copy /y dist\viper_fps.ui.html "%GAME_MODS%\" >nul
  if not exist "%GAME_MODS%\viper_fps.toml" copy /y dist\viper_fps.toml "%GAME_MODS%\" >nul
  echo Installed into %GAME_MODS%  ^(restart the game with viper.exe^)
)
echo.
echo Built: %cd%\dist\viper_fps.dll
echo Copy dist\viper_fps.dll, viper_fps.ui.html and viper_fps.toml into the game's mods folder
echo (or the dll into the game's hotreload folder while the game runs).
pause
endlocal
