@echo off
setlocal enabledelayedexpansion

set "input=[Path_of_folder_you_wanna_compress]"
set "output=[Path_of_folder_of_new_textures_compressed]"

if not exist "%output%" mkdir "%output%"

for %%f in ("%input%\*.dds") do (
    set "file=%%~nxf"
    set "format=bc7"   REM default

    REM ----- NORMAL MAPS → BC5 -----
    echo !file! | findstr /i "_n _nm _normal bump normal norm nrm" >nul && set "format=bc5"

    REM ----- GRAYSCALE MAPS → BC4 -----
    echo !file! | findstr /i "rough roughness r_ metal metalness m_ ao a_" >nul && set "format=bc4"

    REM ----- UI / CROSSHAIR → BC7 -----
    echo !file! | findstr /i "ui hud crosshair reticle dot sight icon" >nul && set "format=bc7"

    echo Processing !file! with !format!

    nvtt_export.exe ^
        "%%f" ^
        --output "%output%\%%~nxf" ^
        --format !format! ^
        --quality normal ^
        --mips ^
        --mip-filter box ^
        --zcmp 22 ^
        --serialized-effects-v1 "1 22 0 50 1 1 1 0 2 0.5 0.5 0 1 1 0 1"
)

pause
