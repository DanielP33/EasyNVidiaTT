# Windows integration test with a mock exporter, not NVIDIA software.
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ('easy-nvtt-mock-' + [Guid]::NewGuid().ToString('N'))
$source = Join-Path $root 'input files'
$destination = Join-Path $root 'output files'
$mock = Join-Path $root 'nvtt_export.exe'
$launcher = Join-Path (Split-Path $PSScriptRoot -Parent) 'batch_compression.bat'

function Assert-True {
    param([bool]$Condition, [string]$Message)
    if (-not $Condition) {
        throw $Message
    }
}

try {
    [void][IO.Directory]::CreateDirectory($source)
    [void][IO.Directory]::CreateDirectory($destination)
    $names = @('texture.dds', 'rock_normal.dds', 'rock_roughness.dds', 'z_fail.dds', 'z_invalid.dds', 'z_missing.dds', 'z_truncated.dds', 'z_wrong.dds', 'zz_success.dds')
    $hashes = @{}
    foreach ($name in $names) {
        $path = Join-Path $source $name
        [IO.File]::WriteAllText($path, 'mock input ' + $name)
        $hashes[$name] = (Get-FileHash -LiteralPath $path).Hash
    }

    $existing = Join-Path $destination 'texture.dds'
    [IO.File]::WriteAllText($existing, 'keep me')

    # This disposable executable checks the incoming command arguments and
    # simulates output/failure. It never uses NVTT or reads actual textures.
    $mockSourceCode = @'
using System;
using System.IO;

public static class MockExporter {
    public static int Main(string[] args) {
        if (args.Length != 14 || args[1] != "--output" ||
            args[3] != "--format" || args[5] != "--quality" ||
            args[6] != "normal" || args[7] != "--mips" ||
            args[8] != "--mip-filter" || args[9] != "box" ||
            args[10] != "--zcmp" || args[11] != "22" ||
            args[12] != "--serialized-effects-v1" ||
            args[13] != "1 22 0 50 1 1 1 0 2 0.5 0.5 0 1 1 0 1" ||
            !File.Exists(args[0]) || File.Exists(args[2])) {
            return 25;
        }
        if (Path.GetFileName(args[0]) == "z_fail.dds") {
            File.WriteAllText(args[2], "partial file");
            return 17;
        }
        if (Array.IndexOf(new string[] { "bc7", "bc5", "bc4" }, args[4]) < 0) {
            return 26;
        }
        string name = Path.GetFileName(args[0]);
        if (name == "z_invalid.dds") { File.WriteAllText(args[2], "not a DDS"); return 0; }
        if (name == "z_missing.dds") { return 0; }
        int format = args[4] == "bc4" ? 80 : args[4] == "bc5" ? 83 : 98;
        if (name == "z_wrong.dds") format = 71;
        int block = format == 80 ? 8 : 16;
        byte[] bytes = new byte[148 + (name == "z_truncated.dds" ? block - 1 : block)];
        Array.Copy(System.Text.Encoding.ASCII.GetBytes("DDS "), bytes, 4);
        int[] offsets = { 4, 8, 12, 16, 28, 76, 80, 108, 128, 132, 140 };
        int[] values = { 124, 0x81007, 4, 4, 1, 32, 4, 0x1000, format, 3, 1 };
        for (int i=0; i<offsets.Length; i++) Array.Copy(BitConverter.GetBytes(values[i]),0,bytes,offsets[i],4);
        Array.Copy(System.Text.Encoding.ASCII.GetBytes("DX10"),0,bytes,84,4);
        File.WriteAllBytes(args[2],bytes);
        return 0;
    }
}
'@
    $mockSource = Join-Path $root 'MockExporter.cs'
    [IO.File]::WriteAllText($mockSource, $mockSourceCode)
    $compiler = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    & $compiler /nologo /target:exe "/out:$mock" $mockSource
    Assert-True ($LASTEXITCODE -eq 0) 'Could not compile the disposable mock exporter.'

    $lines = @(& $launcher -InputDirectory $source -OutputDirectory $destination -ExporterPath $mock)
    $status = $LASTEXITCODE
    Assert-True ($status -eq 1) 'A single exporter failure must return exit 1.'
    Assert-True ($lines -contains 'Summary: 3 compressed, 0 planned, 1 skipped, 5 failed.') 'Summary must reflect successful, skipped and failed files.'
    Assert-True ([IO.File]::ReadAllText($existing) -eq 'keep me') 'Existing destination should not change.'
    Assert-True ([BitConverter]::ToUInt32([IO.File]::ReadAllBytes((Join-Path $destination 'rock_normal.dds')),128) -eq 83) 'BC5 argument missing.'
    Assert-True ([BitConverter]::ToUInt32([IO.File]::ReadAllBytes((Join-Path $destination 'rock_roughness.dds')),128) -eq 80) 'BC4 argument missing.'
    Assert-True ([BitConverter]::ToUInt32([IO.File]::ReadAllBytes((Join-Path $destination 'zz_success.dds')),128) -eq 98) 'Processing should continue after the failed file.'
    foreach ($bad in @('z_fail.dds','z_invalid.dds','z_missing.dds','z_truncated.dds','z_wrong.dds')) {
        Assert-True (-not (Test-Path -LiteralPath (Join-Path $destination $bad))) "Invalid output must not become final: $bad"
    }
    Assert-True (@(Get-ChildItem -LiteralPath $destination -Filter 'nvtt-*.dds').Count -eq 0) 'Staging files should be cleaned.'
    foreach ($name in $names) {
        Assert-True ((Get-FileHash -LiteralPath (Join-Path $source $name)).Hash -eq $hashes[$name]) "Original changed: $name"
    }

    # Also exercise two invalid-input guards at the real batch entry point.
    $ErrorActionPreference = 'Continue'
    try {
        $null = & $launcher -InputDirectory $source -OutputDirectory $source -DryRun 2>&1
        $sameDirectoryStatus = $LASTEXITCODE
        $null = & $launcher -InputDirectory (Join-Path $root 'missing') -OutputDirectory $destination -DryRun 2>&1
        $missingInputStatus = $LASTEXITCODE
    }
    finally {
        $ErrorActionPreference = 'Stop'
    }
    Assert-True ($sameDirectoryStatus -eq 1) 'Same-directory output must be rejected.'
    Assert-True ($missingInputStatus -eq 1) 'Missing input must be rejected.'

    Write-Host 'PASS: actual Windows launcher, mock NVTT argument passing, no overwrite, successful staging, invalid/missing/truncated/wrong-format output rejection, failure cleanup, continuing after failure, and input guards.'
}
finally {
    if (Test-Path -LiteralPath $root) {
        Remove-Item -LiteralPath $root -Recurse -Force
    }
}
