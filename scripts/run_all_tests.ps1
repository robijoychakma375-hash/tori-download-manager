$ErrorActionPreference = "Continue"
$env:CARGO_TARGET_DIR = "F:\TORI\targets\gate38_2"
$env:TORI_ALLOW_LOOPBACK = "1"
Set-Location "F:\TORI\worktrees\gate38_7a-integration-closure\crates\tdm-core"

$testFiles = Get-ChildItem "tests" -Filter "*.rs" | Select-Object -ExpandProperty BaseName

$results = @()
$totalPassed = 0
$totalFailed = 0

Write-Output "Starting execution of $($testFiles.Count) integration test suites..."

foreach ($testName in $testFiles) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $output = cargo test --test $testName -- --nocapture 2>&1
    $sw.Stop()
    $exitCode = $LASTEXITCODE

    # Parse passed/failed count
    $passed = 0
    $failed = 0
    foreach ($line in $output) {
        if ($line -match "test result:.* (\d+) passed; (\d+) failed") {
            $passed = [int]$matches[1]
            $failed = [int]$matches[2]
        }
    }

    $status = if ($exitCode -eq 0 -and $failed -eq 0) { "PASSED" } else { "FAILED" }
    $totalPassed += $passed
    $totalFailed += $failed

    Write-Output "[$status] $testName ($passed passed, $failed failed, $([math]::Round($sw.Elapsed.TotalSeconds, 2))s)"

    if ($status -eq "FAILED") {
        Write-Output "--- OUTPUT FOR $testName ---"
        Write-Output ($output -join "`n")
        Write-Output "----------------------------"
    }

    $results += [PSCustomObject]@{
        Suite = $testName
        Status = $status
        Passed = $passed
        Failed = $failed
        DurationSec = [math]::Round($sw.Elapsed.TotalSeconds, 2)
    }
}

Write-Output ""
Write-Output "=== TEST EXECUTION SUMMARY ==="
Write-Output "Suites executed: $($results.Count)"
Write-Output "Total passed: $totalPassed"
Write-Output "Total failed: $totalFailed"

$results | Export-Csv -Path "F:\TORI\worktrees\gate38_7a-integration-closure\test_results.csv" -NoTypeInformation
