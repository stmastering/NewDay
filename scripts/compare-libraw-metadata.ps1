param(
    [Parameter(Mandatory = $true)][string]$FixtureDirectory,
    [Parameter(Mandatory = $true)][string]$LibRawExecutable,
    [Parameter(Mandatory = $true)][string]$OutputPath
)

$ErrorActionPreference = "Stop"
$fixtureRoot = (Resolve-Path -LiteralPath $FixtureDirectory).Path
$executable = (Resolve-Path -LiteralPath $LibRawExecutable).Path
$outDir = Split-Path -Parent $OutputPath
if ($outDir) { New-Item -ItemType Directory -Force -Path $outDir | Out-Null }

$targets = @(
    "Canon-EOS-R.CR3",
    "Canon-5D-Mark-IV.CR2",
    "Canon-EOS-D60.CRW",
    "Nikon-Z6III.NEF",
    "Sony-a7III.ARW"
)

$records = foreach ($name in $targets) {
    $file = Join-Path $fixtureRoot $name
    if (-not (Test-Path -LiteralPath $file)) {
        throw "Missing pinned fixture: $file"
    }

    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash.ToLowerInvariant()
    $output = & $executable -i -v $file 2>&1
    $exitCode = $LASTEXITCODE

    [PSCustomObject]@{
        File = $name
        SHA256 = $hash
        LibRawVersion = (& $executable -V 2>&1 | Out-String).Trim()
        ExitCode = $exitCode
        Output = ($output | ForEach-Object { "$_" }) -join "`n"
    }
}

$header = @(
    "NewDay LibRaw 0.22.3 metadata comparison",
    "Purpose: diagnostic metadata observation only; no pixels developed and no runtime dependency added.",
    "Fields are retained as emitted by LibRaw's identify/info mode. Do not equate cam_mul/pre_mul/cam_xyz/rgb_cam with DNG ColorMatrix or assume a common normalization without source verification.",
    ""
) -join "`n"

$body = foreach ($record in $records) {
    @(
        "FILE=$($record.File)",
        "SHA256=$($record.SHA256)",
        "LIBRAW_VERSION=$($record.LibRawVersion)",
        "EXIT_CODE=$($record.ExitCode)",
        "----- LIBRAW IDENTIFY -V -----",
        $record.Output,
        ""
    ) -join "`n"
}
Set-Content -LiteralPath $OutputPath -Value ($header + ($body -join "`n")) -Encoding UTF8
Write-Host "LibRaw metadata comparison written: $OutputPath"
if (($records | Where-Object { $_.ExitCode -ne 0 }).Count -gt 0) {
    throw "LibRaw failed to identify one or more pinned target-camera fixtures."
}
