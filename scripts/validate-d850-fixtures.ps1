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
# GitHub Actions exposes RUNNER_TEMP as runner.temp. Fall back to TEMP for
# local runs so the uploaded manifest and local fixture directory stay aligned.
$tempRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
$fixtureDir = Join-Path $tempRoot "newday-d850-cc0"
New-Item -ItemType Directory -Force -Path $fixtureDir | Out-Null

# Public-domain (CC0) original NEFs listed by the raw.pixls.us archive.
# IDs and camera/settings are cross-referenced by the RAWSnap D850 sample index.
$samples = @(
    @{ Id = 1842; Name = "d850-14bit-uncompressed.nef"; RemoteName = "Nikon - D850 - 14bit 14bit uncompressed (3:2).NEF" },
    @{ Id = 1840; Name = "d850-14bit-lossless.nef"; RemoteName = "Nikon - D850 - 14bit 14bit compressed (Lossless) (3:2).NEF" },
    @{ Id = 1841; Name = "d850-14bit-lossy-type2.nef"; RemoteName = "Nikon - D850 - 14bit 14bit compressed (Lossy (type 2)) (3:2).NEF" },
    @{ Id = 1838; Name = "d850-12bit-compressed.nef"; RemoteName = "Nikon - D850 - 12bit 12bit compressed ((6)) (3:2).NEF" },
    @{ Id = 1837; Name = "d850-12bit-lossless.nef"; RemoteName = "Nikon - D850 - 12bit 12bit compressed (Lossless) (3:2).NEF" },
    @{ Id = 1839; Name = "d850-12bit-lossy-type2.nef"; RemoteName = "Nikon - D850 - 12bit 12bit compressed (Lossy (type 2)) (3:2).NEF" },
    @{ Id = 1836; Name = "d850-12bit-medium.nef"; RemoteName = "Nikon - D850 - 12bit 12bit compressed (Lossless) (3:2).NEF" },
    @{ Id = 1835; Name = "d850-12bit-small.nef"; RemoteName = "Nikon - D850 - 12bit 12bit compressed (Lossless) (3:2).NEF" }
)

foreach ($sample in $samples) {
    $destination = Join-Path $fixtureDir $sample.Name
    if (-not (Test-Path $destination)) {
        $encodedName = [uri]::EscapeDataString($sample.RemoteName)
        $url = "https://raw.pixls.us/getfile.php/$($sample.Id)/nice/$encodedName"
        Write-Host "Downloading $($sample.Name)"
        Invoke-FixtureDownload -Uri $url -Destination $destination
    }
}

$dngPath = Join-Path $fixtureDir "Ricoh-GR-III.DNG"
$dngUrl = "https://github.com/tellodaniel/revelraw-sample-raw-files/releases/download/v1/Ricoh-GR-III.DNG"
$dngExpectedSha256 = "05513ee72f7cac4165534c9f64995412084f414a033c80c473c79fd94154292e"
if (-not (Test-Path $dngPath)) {
    Write-Host "Downloading Ricoh GR III DNG fixture (CC0)"
    Invoke-FixtureDownload -Uri $dngUrl -Destination $dngPath
}
$dngHash = (Get-FileHash -Algorithm SHA256 -Path $dngPath).Hash.ToLowerInvariant()
if ($dngHash -ne $dngExpectedSha256) {
    throw "Ricoh DNG fixture SHA-256 mismatch: expected $dngExpectedSha256, got $dngHash"
}

$manifest = foreach ($sample in $samples) {
    $path = Join-Path $fixtureDir $sample.Name
    $hash = Get-FileHash -Algorithm SHA256 -Path $path
    [PSCustomObject]@{
        File = $sample.Name
        ArchiveId = $sample.Id
        Bytes = (Get-Item $path).Length
        SHA256 = $hash.Hash.ToLowerInvariant()
        Source = "https://raw.pixls.us/getfile.php/$($sample.Id)/nice/$([uri]::EscapeDataString($sample.RemoteName))"
        License = "CC0 (archive declaration; verify item metadata before redistribution)"
    }
}
$manifest += [PSCustomObject]@{
    File = "Ricoh-GR-III.DNG"
    ArchiveId = 3115
    Bytes = (Get-Item $dngPath).Length
    SHA256 = $dngHash
    Source = $dngUrl
    License = "CC0 1.0 (sample repository release; original raw.pixls.us item 3115)"
}
$manifestPath = Join-Path $fixtureDir "SHA256SUMS.csv"
$manifest | Export-Csv -NoTypeInformation -Encoding UTF8 -Path $manifestPath
Write-Host "Fixture manifest: $manifestPath"

Push-Location $repoRoot
try {
    $env:NEWDAY_D850_FIXTURES = $fixtureDir
    $env:NEWDAY_DNG_FIXTURE = $dngPath
    cargo test -p newday-core --features rawler-decoder --test rawler_fixtures -- --ignored --nocapture
    if ($LASTEXITCODE -ne 0) { throw "RAW fixture validation failed with exit code $LASTEXITCODE" }
}
finally {
    Remove-Item Env:NEWDAY_D850_FIXTURES -ErrorAction SilentlyContinue
    Remove-Item Env:NEWDAY_DNG_FIXTURE -ErrorAction SilentlyContinue
    Pop-Location
}
