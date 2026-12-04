@echo off
setlocal enabledelayedexpansion
title AeroPulse Widget - Building Standalone Release...
cd /d "%~dp0"

echo ====================================================
echo   AEROPULSE WIDGET - BUILD STANDALONE RELEASE EXE
echo ====================================================
echo.

taskkill /im AeroPulse.exe /f >nul 2>&1

rem Prefer MSVC if link.exe is available (creates statically linked CRT binary)
where link.exe >nul 2>&1
if %ERRORLEVEL%==0 (
    echo [1/3] Dang build voi toolchain MSVC (+crt-static^)...
    set "RUSTFLAGS=-C target-feature=+crt-static"
    cargo +stable-x86_64-pc-windows-msvc build --release || goto :fail
) else (
    echo [1/3] Dang build voi toolchain Rust GNU + WinLibs UCRT...
    set "MINGW_BIN="
    for /d %%D in ("%LOCALAPPDATA%\Microsoft\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT*") do set "MINGW_BIN=%%D\mingw64\bin"
    if not defined MINGW_BIN (
        for /d %%D in ("%LOCALAPPDATA%\Microsoft\WinGet\Packages\BrechtSanders.WinLibs*") do (
            if exist "%%D\mingw64\bin\gcc.exe" set "MINGW_BIN=%%D\mingw64\bin"
        )
    )
    if not defined MINGW_BIN (
        echo Khong tim thay MSVC Build Tools hoac WinLibs MinGW 64-bit!
        echo Cai WinLibs bang lenh: winget install BrechtSanders.WinLibs.POSIX.UCRT
        goto :fail
    )
    set "PATH=!MINGW_BIN!;!PATH!"
    cargo +stable-x86_64-pc-windows-gnu build --release || goto :fail
)

echo [2/3] Copy AeroPulse.exe ra thu muc goc...
copy /y "target\release\AeroPulse.exe" "AeroPulse.exe" >nul || goto :fail

echo [3/3] Kiem tra PE Import Table (dam bao chay duoc tren moi may Windows^)...
powershell -NoProfile -Command "$bytes=[IO.File]::ReadAllBytes('AeroPulse.exe'); $pe=[BitConverter]::ToInt32($bytes,0x3C); $opt=$pe+24; $magic=[BitConverter]::ToUInt16($bytes,$opt); $nsec=[BitConverter]::ToUInt16($bytes,$pe+6); $osize=[BitConverter]::ToUInt16($bytes,$pe+20); $irva=[BitConverter]::ToInt32($bytes,$opt+$(if($magic-eq 0x20b){120}else{104})); $st=$opt+$osize; function r2o($r){for($i=0;$i-lt $nsec;$i++){$s=$st+$i*40;$va=[BitConverter]::ToUInt32($bytes,$s+12);$vs=[BitConverter]::ToUInt32($bytes,$s+8);$rs=[BitConverter]::ToUInt32($bytes,$s+16);$rp=[BitConverter]::ToUInt32($bytes,$s+20);$sp=[Math]::Max($vs,$rs);if($r-ge $va-and $r-lt($va+$sp)){return $rp+($r-$va)}}return -1}; $o=r2o $irva; $bad=@(); while($true){$nr=[BitConverter]::ToUInt32($bytes,$o+12);if($nr-eq 0){break};$no=r2o $nr;$e=$no;while($bytes[$e]-ne 0){$e++};$d=[Text.Encoding]::ASCII.GetString($bytes,$no,$e-$no);$ok=(Test-Path \"C:\Windows\System32\$d\")-or($d-match '^api-ms-win-(crt|core)-');if(-not $ok){$bad+=$d};$o+=20}; if($bad.Count-gt 0){Write-Error ('Thieu DLL he thong: '+($bad -join ', ')); exit 1} else { $sz=(Get-Item 'AeroPulse.exe').Length/1KB; Write-Host ('OK! AeroPulse.exe ('+[Math]::Round($sz,0)+' KB) chi phu thuoc DLL he thong Windows.') }" || goto :fail

echo.
echo Hoan tat! Ban co the chay truc tiep file AeroPulse.exe ngay bay gio.
pause
exit /b 0

:fail
echo.
echo Build that bai!
pause
exit /b 1
