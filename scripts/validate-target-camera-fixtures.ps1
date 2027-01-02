$ErrorActionPreference = "Stop"

function Invoke-FixtureDownload {
    param(
    [switch]$DownloadOnly
        [Parameter(Mandatory = $true)][string]$Uri,
        [Parameter(Mandatory = $true)][string]$Destination
    )

    $maxAttempts = 5
    for ($attempt = 1; $attempt -le $maxAttempts; $attempt++) {
        try {
            Invoke-WebRequest -Uri $Uri -OutFile $Destination -TimeoutSec 180 -Headers @{
                "User-Agent" = "NewDay-target-camera-fixture-validator"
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
$fixtureDir = Join-Path $tempRoot "newday-target-camera-cc0"
New-Item -ItemType Directory -Force -Path $fixtureDir | Out-Null
$releaseBase = "https://github.com/tellodaniel/revelraw-sample-raw-files/releases/download/v1"

# Release assets are documented as CC0 1.0 by their photographers. Pin both
# the exact release asset and its GitHub-published SHA-256 digest.
$samples = @(
    @{ File = "Canon-EOS-R.CR3"; Make = "Canon"; Model = "EOS R"; Sha256 = "cfd118af4477ef37538eb953421572a7a5c80694e59764049223107cc0c9ae83" },
    @{ File = "Canon-5D-Mark-IV.CR2"; Make = "Canon"; Model = "5D Mark IV"; Sha256 = "02b23f9cc6dc4c99fb39aa4d1f65ac227804d06461ac1bd0f842aa2f3beb8fe4" },
    @{ File = "Canon-EOS-D60.CRW"; Make = "Canon"; Model = "D60"; Sha256 = "2b98659ecff170af1dfe44f89b493139e75e995b2979686f6ff0847cfb56b97f" },
    @{ File = "Nikon-Z6III.NEF"; Make = "Nikon"; Model = "Z6III"; Sha256 = "17180e80555c149c5954a8a2f09459ede593b49731f1941f7094be105f3520e2" },
    @{ File = "Sony-a7III.ARW"; Make = "Sony"; Model = "ILCE-7M3"; Sha256 = "250784580ea527442c09004417bb0eead484f2bf3ee8f9121a776ac65bb50d0f" }
)

$manifest = foreach ($sample in $samples) {
    $destination = Join-Path $fixtureDir $sample.File
    $url = "$releaseBase/$($sample.File)"
    if (-not (Test-Path $destination)) {
        Write-Host "Downloading $($sample.File)"
        Invoke-FixtureDownload -Uri $url -Destination $destination
    }

    $actual = (Get-FileHash -Algorithm SHA256 -Path $destination).Hash.ToLowerInvariant()
    if ($actual -ne $sample.Sha256) {
        Remove-Item -LiteralPath $destination -Force
        throw "$($sample.File) SHA-256 mismatch: expected $($sample.Sha256), got $actual"
    }

    [PSCustomObject]@{
        File = $sample.File
        Make = $sample.Make
        Model = $sample.Model
        Bytes = (Get-Item $destination).Length
        SHA256 = $actual
        Source = $url
        License = "CC0 1.0 (photographer declaration in sample repository; verify before redistribution)"
    }
}

if ($DownloadOnly) {
    Write-Host "Pinned target-camera fixtures downloaded and SHA-256 verified."
    exit 0
}

$manifestPath = Join-Path $fixtureDir "SHA256SUMS.csv"
$manifest | Export-Csv -NoTypeInformation -Encoding UTF8 -Path $manifestPath
Write-Host "Pinned target-camera fixture manifest: $manifestPath"

Push-Location $repoRoot
try {
    $env:NEWDAY_TARGET_RAW_FIXTURES = $fixtureDir
    $env:NEWDAY_TARGET_RAW_AUDIT_OUTPUT = Join-Path $fixtureDir "RAW-CAMERA-METADATA-AUDIT.txt"
    Remove-Item -LiteralPath $env:NEWDAY_TARGET_RAW_AUDIT_OUTPUT -Force -ErrorAction SilentlyContinue
    cargo test -p newday-core --features rawler-decoder --test rawler_fixtures decodes_public_canon_nikon_sony_native_raw_fixtures -- --ignored --exact --nocapture
    if ($LASTEXITCODE -eq 0 -and -not (Test-Path -LiteralPath $env:NEWDAY_TARGET_RAW_AUDIT_OUTPUT)) {
        throw "Native RAW metadata audit report was not produced"
    }
    if ($LASTEXITCODE -ne 0) { throw "Canon/Nikon/Sony RAW fixture validation failed with exit code $LASTEXITCODE" }
}
finally {
    Remove-Item Env:NEWDAY_TARGET_RAW_FIXTURES -ErrorAction SilentlyContinue
    Remove-Item Env:NEWDAY_TARGET_RAW_AUDIT_OUTPUT -ErrorAction SilentlyContinue
    Pop-Location
}
