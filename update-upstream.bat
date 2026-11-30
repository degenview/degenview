@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "update_exit=1"
pushd "%~dp0"
if errorlevel 1 exit /b 1

echo === Update DegenView dari repo asli ===
echo.
where git >nul 2>&1
if errorlevel 1 (
    echo Git tidak ditemukan. Instal Git for Windows terlebih dahulu.
    goto finish
)
git rev-parse --show-toplevel >nul 2>&1
if errorlevel 1 (
    echo Folder ini bukan repository Git.
    goto finish
)
set "update_branch="
for /f "delims=" %%B in ('git symbolic-ref --quiet --short HEAD') do set "update_branch=%%B"
if not "%update_branch%"=="custom" (
    echo Update hanya dijalankan di branch custom.
    echo Jalankan git switch custom terlebih dahulu.
    goto finish
)
git rev-parse --quiet --verify MERGE_HEAD >nul 2>&1
if not errorlevel 1 (
    echo Masih ada proses merge. Selesaikan atau batalkan terlebih dahulu.
    echo Untuk membatalkan: git merge --abort
    goto finish
)
git status --porcelain >nul
if errorlevel 1 goto finish
set "update_dirty="
for /f "delims=" %%S in ('git status --porcelain -uall') do set "update_dirty=1"
if defined update_dirty (
    echo Ada perubahan lokal yang belum di-commit, termasuk file baru.
    git status --short
    echo.
    echo Commit perubahan yang ingin disimpan, lalu jalankan file ini lagi.
    goto finish
)
set "update_remote="
for /f "delims=" %%U in ('git remote get-url upstream 2^>nul') do set "update_remote=%%U"
if not defined update_remote (
    echo Remote upstream belum tersedia. Jalankan:
    echo git remote add upstream https://github.com/degenview/degenview.git
    goto finish
)
if "%update_remote%"=="https://github.com/degenview/degenview.git" goto fetch
if "%update_remote%"=="git@github.com:degenview/degenview.git" goto fetch
echo Remote upstream tidak menunjuk ke URL repo asli yang diharapkan.
echo Periksa dengan: git remote -v
goto finish

:fetch
echo Mengambil upstream/main...
git fetch upstream refs/heads/main:refs/remotes/upstream/main
if errorlevel 1 (
    echo Gagal mengambil pembaruan. Periksa koneksi dan akses GitHub.
    goto finish
)
echo.
echo Menggabungkan pembaruan ke custom...
git merge --no-edit upstream/main
if errorlevel 1 (
    echo.
    echo Merge belum selesai. Periksa output di atas dan jalankan git status.
    echo Jika ada konflik, selesaikan file terkait, lalu git add dan git commit --no-edit.
    echo Untuk membatalkan merge: git merge --abort
    goto finish
)
set "update_exit=0"
echo.
echo Sinkronisasi selesai. Langkah berikutnya:
echo   cargo test --locked
echo Setelah tes lolos, simpan ke fork dengan:
echo   git push -u origin custom
echo Untuk menjalankan aplikasi: cargo run --locked

:finish
echo.
popd
if /i not "%~1"=="--no-pause" pause
exit /b %update_exit%
