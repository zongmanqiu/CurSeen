@echo off
REM ============================================================================
REM 5_test.bat - run the test gate
REM ----------------------------------------------------------------------------
REM This is a GATE, not a report: a failing test makes this script return 1,
REM which stops full.bat before it deploys anything.
REM
REM Two layers are run in order:
REM   [a] cargo test --release          -> integration tests (tests/*.rs, including
REM                                        tests/docs_consistency.rs and the
REM                                        registered tests/probes/*.rs)
REM   [b] cargo test --release --lib    -> unit tests inside src/
REM
REM NOTE: never pass "--lib" alone as the whole gate - it silently skips
REM tests/*.rs, which is where docs_consistency (the doc-rot gate) lives.
REM
REM NOTE: "-- --test-threads=1" is NOT optional on this machine. The default
REM multi-threaded runner has each test binary link/execute in parallel and the
REM antivirus holds a lock on the freshly-linked binaries, which stalls the run
REM (it looks like a hang). Single-threaded finishes the whole suite in seconds.
REM See docs/pitfalls/踩坑记录.md ("杀软扫描新链接二进制的已知坑").
REM
REM Environment switches:
REM   CURSEEN_SKIP_TESTS=1  skip everything (quick local loop)
REM   CURSEEN_CHAINED=1     suppress the final "press any key" (set by full.bat)
REM ============================================================================

setlocal enabledelayedexpansion

call "%~dp0_common.bat"
if %ERRORLEVEL% neq 0 (
    pause
    exit /b 1
)

echo ======================================
echo    CurSeen  [5/6] test gate
echo ======================================
echo.

if "%CURSEEN_SKIP_TESTS%"=="1" (
    echo   skipped - CURSEEN_SKIP_TESTS=1
    echo.
    cd /d "%SCRIPT_DIR%"
    if not "!CURSEEN_CHAINED!"=="1" pause
    exit /b 0
)

cd /d "%MAIN_DIR%"
set "CARGO_INCREMENTAL=0"

REM --nocapture is not cosmetic: gates say "SKIPPED ... not measured" with println!
REM and libtest swallows that into its capture buffer unless the test fails. Without
REM this switch "not measured" looks exactly like "passed" in the log.
echo [a/2] integration tests ^(tests/ + tests/probes/^)...
cargo test --release -- --test-threads=1 --nocapture
if !ERRORLEVEL! neq 0 (
    echo.
    echo   [ERROR] integration tests failed
    pause
    exit /b 1
)

echo.
echo [b/2] unit tests ^(--lib^)...
cargo test --release --lib -- --test-threads=1 --nocapture
if !ERRORLEVEL! neq 0 (
    echo.
    echo   [ERROR] unit tests failed
    pause
    exit /b 1
)

REM [c/2] (2026-11-28) static scans wired into the gate - before this they were
REM checklist-only items, i.e. "hard gates" that nothing enforced. Zero violations
REM is the expected state; a nonzero exit stops full.bat here.
if not defined PY_EXE (
    echo.
    echo   [ERROR] python not found - cannot run hygiene/layering scans
    echo           install python and put it on PATH, then re-run this step
    pause
    exit /b 1
)

echo.
echo [c/2] static scans ^(hygiene + layering^)...
"%PY_EXE%" tools\build\hygiene_scan.py
if !ERRORLEVEL! neq 0 (
    echo.
    echo   [ERROR] hygiene scan reported violations
    pause
    exit /b 1
)
"%PY_EXE%" tools\build\layering_scan.py
if !ERRORLEVEL! neq 0 (
    echo.
    echo   [ERROR] layering scan reported violations
    pause
    exit /b 1
)

echo.
echo   all tests passed
echo.

cd /d "%SCRIPT_DIR%"
if not "!CURSEEN_CHAINED!"=="1" pause
exit /b 0
