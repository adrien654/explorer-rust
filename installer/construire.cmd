@echo off
rem Compile l'explorateur puis dist\Explorateur-RS-Setup.exe
setlocal
cd /d "%~dp0.." || exit /b 1
rem Les chemins de ce PC ne doivent pas figurer dans les executables. Passe par
rem --config, car RUSTFLAGS remplacerait les protections de .cargo\config.toml.
set "CH=%CARGO_HOME%"
if not defined CH set "CH=%USERPROFILE%\.cargo"
set FLAGS=--config "target.x86_64-pc-windows-msvc.rustflags=['--remap-path-prefix=%CH%=cargo','--remap-path-prefix=%CD%=explorateur-rs','-Clink-arg=/PDBALTPATH:%%_PDB%%']"
cargo build --release %FLAGS% || exit /b 1
cd installer
rem Cargo compare des dates : il garderait un ancien explorateur dans le setup.
cargo clean --release -p installateur || exit /b 1
cargo build --release --bin desinstaller %FLAGS% || exit /b 1
cargo build --release --bin setup %FLAGS% || exit /b 1
cd ..
if not exist dist mkdir dist
copy /y installer\target\release\setup.exe dist\Explorateur-RS-Setup.exe >nul || exit /b 1
echo Pret : dist\Explorateur-RS-Setup.exe
