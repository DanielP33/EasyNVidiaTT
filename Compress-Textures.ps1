[CmdletBinding()]
param(
    [string]$InputDirectory,
    [string]$OutputDirectory,
    [string]$ExporterPath,
    [switch]$DryRun,
    [switch]$Help
)

Set-StrictMode -Version 2.0
$ErrorActionPreference = 'Stop'

function Show-Usage {
    Write-Host 'Usage: batch_compression.bat -InputDirectory "C:\textures" -OutputDirectory "C:\compressed" [-ExporterPath "C:\NVTT\nvtt_export.exe"] [-DryRun]'
}

function Test-NameContainsAny {
    param([string]$Name, [string[]]$Tokens)

    foreach ($token in $Tokens) {
        if ($Name.IndexOf($token, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            return $true
        }
    }

    return $false
}

function Get-TextureFormat {
    param([string]$Name)

    # Preserve the original filename heuristic and override order.
    $format = 'bc7'
    if (Test-NameContainsAny $Name @('_n', '_nm', '_normal', 'bump', 'normal', 'norm', 'nrm')) {
        $format = 'bc5'
    }
    if (Test-NameContainsAny $Name @('rough', 'roughness', 'r_', 'metal', 'metalness', 'm_', 'ao', 'a_')) {
        $format = 'bc4'
    }
    if (Test-NameContainsAny $Name @('ui', 'hud', 'crosshair', 'reticle', 'dot', 'sight', 'icon')) {
        $format = 'bc7'
    }

    return $format
}

function Resolve-Exporter {
    param([string]$RequestedPath)

    if (-not [string]::IsNullOrWhiteSpace($RequestedPath)) {
        $item = Get-Item -LiteralPath $RequestedPath
        if ($item.PSIsContainer -or $item.Name -ine 'nvtt_export.exe') {
            throw 'ExporterPath must point to the installed nvtt_export.exe.'
        }
        return $item.FullName
    }

    $localExporter = Join-Path $PSScriptRoot 'nvtt_export.exe'
    if (Test-Path -LiteralPath $localExporter -PathType Leaf) {
        return $localExporter
    }

    $command = Get-Command nvtt_export.exe -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($command) {
        return $command.Source
    }

    throw 'nvtt_export.exe was not found. Pass -ExporterPath with its full installed path.'
}

if ($Help) {
    Show-Usage
    exit 0
}

if ([string]::IsNullOrWhiteSpace($InputDirectory) -or [string]::IsNullOrWhiteSpace($OutputDirectory)) {
    Show-Usage
    exit 2
}

try {
    $source = Get-Item -LiteralPath $InputDirectory
    if (-not $source.PSIsContainer -or $source.PSProvider.Name -ne 'FileSystem') {
        throw 'InputDirectory must be an existing filesystem directory.'
    }

    $provider = $null
    $drive = $null
    $destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath(
        $OutputDirectory, [ref]$provider, [ref]$drive
    )
    if ($provider.Name -ne 'FileSystem') {
        throw 'OutputDirectory must be a filesystem path.'
    }
    if ((Test-Path -LiteralPath $destination) -and
        -not (Test-Path -LiteralPath $destination -PathType Container)) {
        throw 'OutputDirectory already exists as a file.'
    }

    $sourcePath = $source.FullName
    if ($sourcePath.TrimEnd([char[]]@('\', '/')) -ieq
        $destination.TrimEnd([char[]]@('\', '/'))) {
        throw 'Choose a different output directory to protect your original textures.'
    }

    $textures = @(Get-ChildItem -LiteralPath $sourcePath -Filter '*.dds' -File |
        Where-Object { $_.Extension -ieq '.dds' } | Sort-Object Name)
    if ($textures.Count -eq 0) {
        throw 'No .dds files were found in the input directory.'
    }

    if (-not $DryRun) {
        $exporter = Resolve-Exporter $ExporterPath
        [void][IO.Directory]::CreateDirectory($destination)
    }

    $processed = 0
    $planned = 0
    $skipped = 0
    $failed = 0

    foreach ($texture in $textures) {
        $format = Get-TextureFormat $texture.Name
        $output = Join-Path $destination $texture.Name

        if (Test-Path -LiteralPath $output) {
            Write-Host ("SKIP (destination exists): {0}" -f $texture.Name)
            $skipped++
            continue
        }

        if ($DryRun) {
            Write-Host ("PLAN [{0}]: {1}" -f $format, $texture.Name)
            $planned++
            continue
        }

        # Write to a unique temporary DDS path first. File.Move refuses overwrite.
        $temporary = Join-Path $destination ('nvtt-' + [Guid]::NewGuid().ToString('N') + '.dds')
        try {
            Write-Host ("PROCESS [{0}]: {1}" -f $format, $texture.Name)
            $nvttArguments = @(
                $texture.FullName,
                '--output', $temporary,
                '--format', $format,
                '--quality', 'normal',
                '--mips',
                '--mip-filter', 'box',
                '--zcmp', '22',
                '--serialized-effects-v1', '1 22 0 50 1 1 1 0 2 0.5 0.5 0 1 1 0 1'
            )
            & $exporter @nvttArguments
            if ($LASTEXITCODE -ne 0) {
                throw ("NVTT exited with code {0}." -f $LASTEXITCODE)
            }
            if (-not [IO.File]::Exists($temporary) -or (Get-Item -LiteralPath $temporary).Length -eq 0) {
                throw 'NVTT did not produce a non-empty output file.'
            }

            [IO.File]::Move($temporary, $output)
            $processed++
        }
        catch {
            Write-Warning ("FAILED: {0}: {1}" -f $texture.Name, $_.Exception.Message)
            $failed++
        }
        finally {
            if ([IO.File]::Exists($temporary)) {
                try {
                    [IO.File]::Delete($temporary)
                }
                catch {
                    Write-Warning ("Could not remove temporary file: {0}" -f $temporary)
                }
            }
        }
    }

    Write-Host ("Summary: {0} compressed, {1} planned, {2} skipped, {3} failed." -f $processed, $planned, $skipped, $failed)
    if ($failed -gt 0) {
        exit 1
    }
    exit 0
}
catch {
    Write-Error $_.Exception.Message -ErrorAction Continue
    exit 1
}
