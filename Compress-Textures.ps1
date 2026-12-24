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

function Confirm-EncodedDds {
    param([string]$Path, [string]$ExpectedFormat)

    $stream = [IO.File]::OpenRead($Path)
    try {
        $reader = [IO.BinaryReader]::new($stream)
        $header = $reader.ReadBytes(148)
        if ($header.Length -lt 128 -or
            [Text.Encoding]::ASCII.GetString($header, 0, 4) -cne 'DDS ' -or
            [BitConverter]::ToUInt32($header, 4) -ne 124 -or
            [BitConverter]::ToUInt32($header, 76) -ne 32 -or
            ([BitConverter]::ToUInt32($header, 80) -band 4) -eq 0) {
            throw 'Exporter did not create a block-compressed DDS.'
        }
        $width = [decimal][BitConverter]::ToUInt32($header, 16)
        $height = [decimal][BitConverter]::ToUInt32($header, 12)
        $depth = [Math]::Max([decimal]1, [decimal][BitConverter]::ToUInt32($header, 24))
        $mips = [Math]::Max([decimal]1, [decimal][BitConverter]::ToUInt32($header, 28))
        if ($width -eq 0 -or $height -eq 0 -or $mips -gt 32) { throw 'Invalid DDS dimensions or mip count.' }
        $layers = [decimal]1
        $total = [decimal]128
        $fourcc = [Text.Encoding]::ASCII.GetString($header, 84, 4)
        if ($fourcc -ceq 'DX10') {
            if ($header.Length -lt 148) { throw 'Truncated DDS DX10 header.' }
            $total = [decimal]148
            $dxgi = [BitConverter]::ToUInt32($header, 128)
            $dimension = [BitConverter]::ToUInt32($header, 132)
            $cube = ([BitConverter]::ToUInt32($header, 136) -band 4) -ne 0
            $layers = [decimal][BitConverter]::ToUInt32($header, 140)
            if ($layers -eq 0 -or
                ($dimension -eq 2 -and ($height -ne 1 -or $depth -ne 1 -or $cube)) -or
                ($dimension -eq 3 -and $depth -ne 1) -or
                ($dimension -eq 4 -and ($layers -ne 1 -or $cube)) -or
                $dimension -notin @(2,3,4)) { throw 'Invalid DDS resource dimensions.' }
            if ($cube) {
                if ($width -ne $height) { throw 'DDS cubemap faces must be square.' }
                $layers *= 6
            }
            if ($dxgi -in @(79,80,81)) { $format = 'bc4' }
            elseif ($dxgi -in @(82,83,84)) { $format = 'bc5' }
            elseif ($dxgi -in @(97,98,99)) { $format = 'bc7' }
            else { throw 'Unexpected DXGI compression format.' }
        }
        else {
            $caps = [BitConverter]::ToUInt32($header,112)
            if (($caps -band 0x200000) -eq 0) { $depth = 1 }
            if (($caps -band 0x200) -ne 0) {
                if ($width -ne $height -or ($caps -band 0x200000) -ne 0) { throw 'Invalid legacy DDS cubemap topology.' }
                $layers = 0
                foreach ($face in @(0x400,0x800,0x1000,0x2000,0x4000,0x8000)) {
                    if (($caps -band $face) -ne 0) { $layers++ }
                }
                if ($layers -eq 0) { throw 'DDS cubemap has no faces.' }
            }
            if ($fourcc -cin @('ATI1','BC4U','BC4S')) { $format = 'bc4' }
            elseif ($fourcc -cin @('ATI2','BC5U','BC5S')) { $format = 'bc5' }
            else { throw 'Unexpected legacy DDS compression format.' }
        }
        if ($format -ne $ExpectedFormat) { throw "Exporter produced $format instead of $ExpectedFormat." }
        $blockSize = if ($format -eq 'bc4') { 8 } else { 16 }
        for ($mip = 0; $mip -lt $mips; $mip++) {
            $total += [Math]::Ceiling($width / 4) * [Math]::Ceiling($height / 4) * $depth * $layers * $blockSize
            if ($total -gt $stream.Length) { throw 'Truncated DDS output payload.' }
            if ($width -eq 1 -and $height -eq 1 -and $depth -eq 1 -and $mip + 1 -lt $mips) {
                throw 'Output declares too many mip levels.'
            }
            $width = [Math]::Max([decimal]1,[Math]::Floor($width/2))
            $height = [Math]::Max([decimal]1,[Math]::Floor($height/2))
            $depth = [Math]::Max([decimal]1,[Math]::Floor($depth/2))
        }
    }
    finally { $stream.Dispose() }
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

            Confirm-EncodedDds -Path $temporary -ExpectedFormat $format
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
