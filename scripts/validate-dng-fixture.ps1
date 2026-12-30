$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$tempRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
$fixtureDir = Join-Path $tempRoot "newday-dng-cc0"
New-Item -ItemType Directory -Force -Path $fixtureDir | Out-Null

$fixturePath = Join-Path $fixtureDir "Ricoh-GR-III.DNG"
$fixtureUrl = "https://github.com/tellodaniel/revelraw-sample-raw-files/releases/download/v1/Ricoh-GR-III.DNG"
$expectedSha256 = "05513ee72f7cac4165534c9f64995412084f414a033c80c473c79fd94154292e"
if (-not (Test-Path $fixturePath)) {
    Write-Host "Downloading CC0 Ricoh GR III DNG fixture"
    Invoke-WebRequest -Uri $fixtureUrl -OutFile $fixturePath
}

$actualSha256 = (Get-FileHash -Algorithm SHA256 -Path $fixturePath).Hash.ToLowerInvariant()
if ($actualSha256 -ne $expectedSha256) {
    throw "DNG fixture SHA-256 mismatch: expected $expectedSha256, got $actualSha256"
}

[PSCustomObject]@{
    File = "Ricoh-GR-III.DNG"
    ArchiveId = 3115
    Bytes = (Get-Item $fixturePath).Length
    SHA256 = $actualSha256
    Source = $fixtureUrl
    License = "CC0 1.0 (sample repository release; original raw.pixls.us item 3115)"
} | Export-Csv -NoTypeInformation -Encoding UTF8 -Path (Join-Path $fixtureDir "SHA256SUMS.csv")

Push-Location $repoRoot
try {
    $env:NEWDAY_DNG_FIXTURE = $fixturePath
    cargo test -p newday-core --features rawler-decoder --test rawler_fixtures decodes_public_ricoh_gr_iii_dng_and_extracts_camera_profile -- --ignored --exact --nocapture
    if ($LASTEXITCODE -ne 0) { throw "DNG fixture validation failed with exit code $LASTEXITCODE" }
}
finally {
    Remove-Item Env:NEWDAY_DNG_FIXTURE -ErrorAction SilentlyContinue
    Pop-Location
}
