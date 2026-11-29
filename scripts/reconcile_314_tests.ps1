$env:CARGO_TARGET_DIR = "F:\TORI\targets\gate38_2"
Set-Location "F:\TORI\worktrees\gate38_7b-desktop-verification"

Write-Output "=== HISTORICAL TEST INVENTORY DISCOVERY ==="

# 1. Unit tests in tdm-core
$coreUnits = cargo test -p tdm-core --lib -- --list
$coreUnitCount = ($coreUnits | Where-Object { $_ -match ": test$" }).Count
Write-Output "tdm-core unit tests: $coreUnitCount"

# 2. Native host tests
$nativeTests = cargo test -p tdm-native-host -- --list
$nativeTestCount = ($nativeTests | Where-Object { $_ -match ": test$" }).Count
Write-Output "tdm-native-host tests: $nativeTestCount"

# 3. List all integration test files in crates/tdm-core/tests
$testFiles = Get-ChildItem -Path "crates/tdm-core/tests" -Filter "*.rs"
$totalIntegration = 0

foreach ($tf in $testFiles) {
    $tName = $tf.BaseName
    $list = cargo test -p tdm-core --test $tName -- --list 2>$null
    $count = ($list | Where-Object { $_ -match ": test$" }).Count
    $totalIntegration += $count
    Write-Output "  $tName : $count tests"
}

Write-Output "Total integration tests: $totalIntegration"
Write-Output "Grand Total across tdm-core & native-host: $($coreUnitCount + $nativeTestCount + $totalIntegration)"
