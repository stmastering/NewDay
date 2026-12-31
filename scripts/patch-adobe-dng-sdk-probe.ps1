param(
    [Parameter(Mandatory = $true)]
    [string]$SdkDirectory
)

$ErrorActionPreference = "Stop"

$validatorSource = Join-Path $SdkDirectory "dng_sdk/source/dng_validate.cpp"
if (-not (Test-Path -LiteralPath $validatorSource)) {
    throw "Adobe dng_validate.cpp not found: $validatorSource"
}

$source = [System.IO.File]::ReadAllText($validatorSource)
if (-not $source.Contains("#include <cstdio>")) {
    $source = $source.Replace(
        '#include "dng_color_space.h"',
        '#include <cstdio>' + [Environment]::NewLine + '#include "dng_color_space.h"'
    )
}

$probeLines = @(
    'std::fprintf(stderr, "DNGSDK_COLOR_CHANNELS %u\n", negative->ColorChannels());'
    'for (uint32 channel = 0; channel < negative->ColorChannels(); ++channel)'
    '  std::fprintf(stderr, "DNGSDK_ANALOG_BALANCE %u %.17g\n", channel, negative->AnalogBalance(channel));'
    'for (uint32 profileIndex = 0; profileIndex < negative->ProfileCount(); ++profileIndex)'
    '{'
    '  const dng_camera_profile &profile = negative->ProfileByIndex(profileIndex);'
    '  std::fprintf(stderr, "DNGSDK_PROFILE %u ILLUMINANTS %u %u TEMPERATURES %.17g %.17g\n",'
    '    profileIndex, profile.CalibrationIlluminant1(), profile.CalibrationIlluminant2(),'
    '    profile.CalibrationTemperature1(), profile.CalibrationTemperature2());'
    '  const dng_matrix *matrices[2] = { &profile.ColorMatrix1(), &profile.ColorMatrix2() };'
    '  const bool matrixPresent[2] = { profile.HasColorMatrix1(), profile.HasColorMatrix2() };'
    '  for (uint32 matrixIndex = 0; matrixIndex < 2; ++matrixIndex)'
    '    {'
    '    if (!matrixPresent[matrixIndex]) continue;'
    '    const dng_matrix &matrix = *matrices[matrixIndex];'
    '    std::fprintf(stderr, "DNGSDK_MATRIX %u %u %u", profileIndex, matrixIndex + 1, matrix.Rows() * matrix.Cols());'
    '    for (uint32 row = 0; row < matrix.Rows(); ++row)'
    '      for (uint32 column = 0; column < matrix.Cols(); ++column)'
    '        std::fprintf(stderr, " %.17g", matrix[row][column]);'
    '    std::fprintf(stderr, "\n");'
    '    }'
    '}'
)
$probe = $probeLines -join [Environment]::NewLine
$anchor = "negative->PostParse (host, stream, info);"
if (-not $source.Contains($anchor)) {
    throw "Adobe SDK profile probe insertion point was not found."
}

$source = $source.Replace($anchor, $anchor + [Environment]::NewLine + [Environment]::NewLine + $probe)
[System.IO.File]::WriteAllText(
    $validatorSource,
    $source,
    [System.Text.UTF8Encoding]::new($false)
)

Write-Host "Inserted temporary DNG profile matrix probe into $validatorSource"
