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
    $output = & $executable -v $file 2>&1
    $exitCode = $LASTEXITCODE
    $outputText = ($output | ForEach-Object { "$_" }) -join "`n"
    $decodeError = $outputText -match "(?i)Cannot decode"

    [PSCustomObject]@{
        File = $name
        SHA256 = $hash
        LibRawVersion = "0.22.3 (source commit cf02d66eb5c19d4e46df7aee0582e47a4918509a)"
        ExitCode = $exitCode
        DecodeError = $decodeError
        Output = $outputText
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
        "----- LIBRAW IDENTIFY -v -----",
        $record.Output,
        ""
    ) -join "`n"
}
Set-Content -LiteralPath $OutputPath -Value ($header + ($body -join "`n")) -Encoding UTF8
Write-Host "LibRaw metadata comparison written: $OutputPath"
if (($records | Where-Object { $_.ExitCode -ne 0 -or $_.DecodeError }).Count -gt 0) {
    throw "LibRaw failed to identify one or more pinned target-camera fixtures."
}
