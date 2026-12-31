$ErrorActionPreference = "Stop"

function Invoke-FixtureDownload {
    param(
        [Parameter(Mandatory = $true)][string]$Uri,
        [Parameter(Mandatory = $true)][string]$Destination
    )

    $maxAttempts = 5
    for ($attempt = 1; $attempt -le $maxAttempts; $attempt++) {
        try {
            Invoke-WebRequest -Uri $Uri -OutFile $Destination -TimeoutSec 120 -Headers @{
                "User-Agent" = "NewDay-raw-fixture-validator"
            }
            return
        }
        catch {
            Remove-Item -LiteralPath $Destination -Force -ErrorAction SilentlyContinue
            if ($attempt -eq $maxAttempts) {
                throw "Fixture download failed after $maxAttempts attempts: $Uri. Last error: $($_.Exception.Message)"
            }

            $delaySeconds = [Math]::Min(60, [int](5 * [Math]::Pow(2, $attempt - 1)))
            Write-Warning "Fixture download attempt $attempt/$maxAttempts failed; retrying in $delaySeconds seconds: $Uri"
            Start-Sleep -Seconds $delaySeconds
        }
    }
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$tempRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
$fixtureDir = Join-Path $tempRoot "newday-dng-cc0"
New-Item -ItemType Directory -Force -Path $fixtureDir | Out-Null

$fixturePath = Join-Path $fixtureDir "Ricoh-GR-III.DNG"
$fixtureUrl = "https://github.com/tellodaniel/revelraw-sample-raw-files/releases/download/v1/Ricoh-GR-III.DNG"
$expectedSha256 = "05513ee72f7cac4165534c9f64995412084f414a033c80c473c79fd94154292e"
if (-not (Test-Path $fixturePath)) {
    Write-Host "Downloading CC0 Ricoh GR III DNG fixture"
    Invoke-FixtureDownload -Uri $fixtureUrl -Destination $fixturePath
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
    cargo test -p newday-core --features rawler-decoder,dng-color --test rawler_fixtures decodes_public_ricoh_gr_iii_dng_and_extracts_camera_profile -- --ignored --exact --nocapture
    if ($LASTEXITCODE -ne 0) { throw "DNG fixture validation failed with exit code $LASTEXITCODE" }
}
finally {
    Remove-Item Env:NEWDAY_DNG_FIXTURE -ErrorAction SilentlyContinue
    Pop-Location
}
