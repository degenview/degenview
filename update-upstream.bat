@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "update_exit=1"
set "no_pause=0"
set "run_tests=0"
set "auto_push=0"

:parse_args
if "%~1"=="" goto args_done
if /i "%~1"=="--no-pause" set "no_pause=1"
if /i "%~1"=="--test" set "run_tests=1"
if /i "%~1"=="--push" set "auto_push=1"
shift
goto parse_args

:args_done
pushd "%~dp0"
if errorlevel 1 exit /b 1

echo ========================================================
echo   Update DegenView: upstream/main -^> main -^> custom
echo ========================================================
echo.

:: 1. Cek Git dan repository
where git >nul 2>&1
if errorlevel 1 (
    echo [ERROR] Git tidak ditemukan. Instal Git for Windows terlebih dahulu.
    goto finish
)

git rev-parse --show-toplevel >nul 2>&1
if errorlevel 1 (
    echo [ERROR] Folder ini bukan repository Git.
    goto finish
)

:: 2. Cek proses merge yang masih menggantung
git rev-parse --quiet --verify MERGE_HEAD >nul 2>&1
if not errorlevel 1 (
    echo [ERROR] Masih ada proses merge yang belum selesai.
    echo Selesaikan atau batalkan dengan: git merge --abort
    goto finish
)

:: 3. Cek working tree bersih (termasuk file baru / untracked)
set "update_dirty="
for /f "delims=" %%S in ('git status --porcelain -uall') do set "update_dirty=1"
if defined update_dirty (
    echo [ERROR] Ada perubahan lokal yang belum di-commit, termasuk file baru:
    git status --short
    echo.
    echo Commit atau stash perubahan terlebih dahulu sebelum menjalankan skrip.
    goto finish
)

:: 4. Validasi remote upstream (HTTPS atau SSH)
set "update_remote="
for /f "delims=" %%U in ('git remote get-url upstream 2^>nul') do set "update_remote=%%U"
if not defined update_remote (
    echo [ERROR] Remote "upstream" belum tersedia. Tambahkan dengan:
    echo   git remote add upstream https://github.com/degenview/degenview.git
    goto finish
)

if /i "%update_remote%"=="https://github.com/degenview/degenview.git" goto remote_ok
if /i "%update_remote%"=="https://github.com/degenview/degenview" goto remote_ok
if /i "%update_remote%"=="git@github.com:degenview/degenview.git" goto remote_ok

echo [ERROR] Remote "upstream" tidak sesuai repo asli: %update_remote%
echo Periksa dengan: git remote -v
goto finish

:remote_ok
:: 5. Pastikan branch main ada secara lokal
git show-ref --verify --quiet refs/heads/main
if errorlevel 1 (
    echo [ERROR] Branch lokal "main" tidak ditemukan.
    goto finish
)

:: 6. Fetch upstream/main
echo [1/4] Mengambil pembaruan dari upstream/main...
git fetch upstream refs/heads/main:refs/remotes/upstream/main
if errorlevel 1 (
    echo [ERROR] Gagal fetch dari upstream. Periksa koneksi dan akses GitHub.
    goto finish
)

:: 7. Merge upstream/main ke main
echo.
echo [2/4] Menggabungkan upstream/main ke branch main...
git switch main >nul 2>&1
if errorlevel 1 git checkout main
if errorlevel 1 (
    echo [ERROR] Gagal berpindah ke branch main.
    goto finish
)

git merge --no-edit upstream/main
if errorlevel 1 (
    echo.
    echo [ERROR] Merge ke "main" belum selesai atau mengalami konflik.
    echo Selesaikan konflik, lalu jalankan: git add . ^&^& git commit --no-edit
    echo Untuk membatalkan: git merge --abort
    goto finish
)

:: 8. Switch/buat branch custom lalu merge main ke custom
echo.
echo [3/4] Menyiapkan branch custom dan menggabungkan perubahan dari main...
git show-ref --verify --quiet refs/heads/custom
if errorlevel 1 (
    echo [INFO] Branch "custom" belum ada, membuat branch baru dari main...
    git switch -c custom >nul 2>&1
    if errorlevel 1 git checkout -b custom main
    if errorlevel 1 (
        echo [ERROR] Gagal membuat branch "custom".
        goto finish
    )
) else (
    git switch custom >nul 2>&1
    if errorlevel 1 git checkout custom
    if errorlevel 1 (
        echo [ERROR] Gagal berpindah ke branch "custom".
        goto finish
    )

    git merge --no-edit main
    if errorlevel 1 (
        echo.
        echo [ERROR] Merge "main" ke "custom" belum selesai atau mengalami konflik.
        echo Selesaikan konflik, lalu jalankan: git add . ^&^& git commit --no-edit
        echo Untuk membatalkan: git merge --abort
        goto finish
    )
)

:: 9. Opsional: jalankan cargo test --locked jika flag --test dipakai
if "%run_tests%"=="1" (
    echo.
    echo [4/4] Menjalankan cargo test --locked...
    where cargo >nul 2>&1
    if errorlevel 1 (
        echo [ERROR] "cargo" tidak ditemukan di PATH.
        goto finish
    )
    cargo test --locked
    if errorlevel 1 (
        echo [ERROR] "cargo test --locked" gagal. Push dibatalkan.
        goto finish
    )
) else (
    echo.
    echo [4/4] Melewati tes otomatis ^(gunakan --test untuk menjalankan cargo test --locked^).
)

:: 10. Opsional: push ke origin jika flag --push dipakai
if "%auto_push%"=="1" (
    echo.
    echo Mengirim branch main dan custom ke origin...
    git push origin main
    if errorlevel 1 (
        echo [ERROR] Gagal push branch "main" ke origin.
        goto finish
    )
    git push -u origin custom
    if errorlevel 1 (
        echo [ERROR] Gagal push branch "custom" ke origin.
        goto finish
    )
    set "update_exit=0"
    echo.
    echo [SUKSES] Sinkronisasi, validasi, dan push ke origin selesai.
    goto finish
)

set "update_exit=0"
echo.
echo [SUKSES] Sinkronisasi upstream/main -^> main -^> custom selesai.
echo Langkah berikutnya yang disarankan:
echo   cargo test --locked
echo   git push origin main
echo   git push -u origin custom
echo   cargo run --locked

:finish
echo.
popd
if "%no_pause%"=="0" pause
exit /b %update_exit%