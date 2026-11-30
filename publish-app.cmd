@echo off
cargo build --release --locked --manifest-path "%~dp0rust\Cargo.toml"
if errorlevel 1 exit /b 1
if not exist "%~dp0dist" mkdir "%~dp0dist"
copy /y "%~dp0rust\target\release\jagex-switcher.exe" "%~dp0dist\JagexSwitcher.exe" >nul
"%~dp0dist\JagexSwitcher.exe" --self-check
if errorlevel 1 (
  echo Self-check FAILED.
  exit /b 1
)
echo Built dist\JagexSwitcher.exe and self-check passed.
