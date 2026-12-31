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
foreach ($include in @(
    '#include <cstdio>',
    '#include "dng_camera_profile.h"',
    '#include "dng_color_spec.h"',
    '#include "dng_temperature.h"'
)) {
    if (-not $source.Contains($include)) {
        $source = $source.Replace(
            '#include "dng_color_space.h"',
            $include + [Environment]::NewLine + '#include "dng_color_space.h"'
        )
    }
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
    'dng_camera_profile_id probeProfileId;'
    'dng_color_spec *probeColorSpec = negative->MakeColorSpec(probeProfileId);'
    'probeColorSpec->SetWhiteXY(dng_temperature(5000.0, 0.0).Get_xy_coord());'
    'delete probeColorSpec;'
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


# Instrument the SDK's own FindXYZtoCamera interpolation, not a reimplementation.
$colorSpecSource = Join-Path $SdkDirectory "dng_sdk/source/dng_color_spec.cpp"
if (-not (Test-Path -LiteralPath $colorSpecSource)) {
    throw "Adobe dng_color_spec.cpp not found: $colorSpecSource"
}
$colorSource = [System.IO.File]::ReadAllText($colorSpecSource)
if (-not $colorSource.Contains("#include <cstdio>")) {
    $colorSource = $colorSource.Replace(
        '#include "dng_color_spec.h"',
        '#include <cstdio>' + [Environment]::NewLine + '#include "dng_color_spec.h"'
    )
}
$matrixPattern = 'else\\s+colorMatrix\\s*=\\s*\\(\\s*g\\s*\\)\\s*\\*\\s*fColorMatrix1\\s*\\+\\s*\\(1.0\\s*-\\s*g\\)\\s*\\*\\s*fColorMatrix2;'
$matrixProbe = @(
    'std::fprintf(stderr, "DNGSDK_INTERPOLATED temperature=%.17g weight1=%.17g rows=%u cols=%u",'
    '             td.Temperature(), g, colorMatrix.Rows(), colorMatrix.Cols());'
    'for (uint32 probeRow = 0; probeRow < colorMatrix.Rows(); ++probeRow)'
    '  for (uint32 probeColumn = 0; probeColumn < colorMatrix.Cols(); ++probeColumn)'
    '    std::fprintf(stderr, " %.17g", colorMatrix[probeRow][probeColumn]);'
    'std::fprintf(stderr, "\\n");'
) -join [Environment]::NewLine
$colorSource = [System.Text.RegularExpressions.Regex]::Replace(
    $colorSource,
    $matrixPattern,
    [System.Text.RegularExpressions.MatchEvaluator]{
        param($match)
        $match.Value + [Environment]::NewLine + $matrixProbe
    },
    [System.Text.RegularExpressions.RegexOptions]::Singleline
)
if (-not $colorSource.Contains("DNGSDK_INTERPOLATED")) {
    throw "Failed to instrument Adobe FindXYZtoCamera interpolation."
}
[System.IO.File]::WriteAllText(
    $colorSpecSource,
    $colorSource,
    [System.Text.UTF8Encoding]::new($false)
)

Write-Host "Inserted SDK-native FindXYZtoCamera interpolation probe into $colorSpecSource"
