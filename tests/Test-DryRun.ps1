# Run on Windows without NVIDIA Texture Tools. No real texture compression.
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ('easy-nvtt-test-' + [Guid]::NewGuid().ToString('N'))
$source = Join-Path $root 'input files'
$destination = Join-Path $root 'output files'
$script = Join-Path (Split-Path $PSScriptRoot -Parent) 'Compress-Textures.ps1'

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if (-not $Condition) {
        throw $Message
    }
}

try {
    [void][IO.Directory]::CreateDirectory($source)
    foreach ($name in @('texture.dds', 'rock_normal.dds', 'rock_roughness.dds', 'hud_icon_normal.dds')) {
        # Only filenames matter in dry-run mode; placeholder data is not a valid DDS.
        [IO.File]::WriteAllText((Join-Path $source $name), 'dry-run fixture')
    }
    $originalHash = (Get-FileHash -LiteralPath (Join-Path $source 'texture.dds')).Hash

    $lines = @(& powershell.exe -NoLogo -NoProfile -File $script -InputDirectory $source -OutputDirectory $destination -DryRun)
    Assert-True ($LASTEXITCODE -eq 0) 'Dry run should succeed.'
    foreach ($expected in @('PLAN [bc7]: texture.dds', 'PLAN [bc5]: rock_normal.dds', 'PLAN [bc4]: rock_roughness.dds', 'PLAN [bc7]: hud_icon_normal.dds')) {
        Assert-True ($lines -contains $expected) "Missing dry-run result: $expected"
    }
    Assert-True (-not (Test-Path -LiteralPath $destination)) 'Dry run must not create output.'
    Assert-True ((Get-FileHash -LiteralPath (Join-Path $source 'texture.dds')).Hash -eq $originalHash) 'Input should remain unchanged.'

    [void][IO.Directory]::CreateDirectory($destination)
    $existing = Join-Path $destination 'texture.dds'
    [IO.File]::WriteAllText($existing, 'keep me')
    $lines = @(& powershell.exe -NoLogo -NoProfile -File $script -InputDirectory $source -OutputDirectory $destination -DryRun)
    Assert-True ($LASTEXITCODE -eq 0) 'Dry run with existing output should succeed.'
    Assert-True ($lines -contains 'SKIP (destination exists): texture.dds') 'Existing destination should be skipped.'
    Assert-True ([IO.File]::ReadAllText($existing) -eq 'keep me') 'Existing destination should not change.'

    Write-Host 'PASS: format selection, spaces in paths, dry-run isolation, and skip behavior.'
}
finally {
    if (Test-Path -LiteralPath $root) {
        Remove-Item -LiteralPath $root -Recurse -Force
    }
}
