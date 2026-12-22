# Sprawdza zestaw na laptopie przed podłączeniem płytki. Nie otwiera żadnego portu.
param(
    # Pomija hamownia.exe, który pokazuje okno.
    [switch]$BezOkna
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$script:failed = 0

function Test-Item([string]$Name, [scriptblock]$Check) {
    try { $problem = & $Check } catch { $problem = $_.Exception.Message }
    if ($problem) {
        $script:failed++
        Write-Host "[BŁĄD] ${Name}: $problem"
    } else {
        Write-Host "[OK]   $Name"
    }
}

# Zwraca opis problemu, gdy program nie kończy się kodem 0.
function Get-RunProblem([string]$File, [string[]]$Arguments) {
    $ErrorActionPreference = 'Continue'
    $output = & (Join-Path $here $File) @Arguments 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) { "kod $LASTEXITCODE. $($output.Trim())" }
}

Test-Item '64-bitowy Windows 10 lub 11' {
    if (-not [Environment]::Is64BitOperatingSystem -or [Environment]::OSVersion.Version.Major -lt 10) {
        "to $([Environment]::OSVersion.VersionString). Użyj innego laptopa"
    }
}
Test-Item 'pliki zgodne z SUMY.txt' {
    foreach ($entry in Get-Content -LiteralPath (Join-Path $here 'SUMY.txt') -Encoding UTF8) {
        $sum, $name = $entry -split '  ', 2
        $path = Join-Path $here $name
        if (-not (Test-Path -LiteralPath $path)) { "brakuje $name"; return }
        if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $sum) { "zmieniony $name"; return }
    }
}
Test-Item 'hamownia-cli' { Get-RunProblem 'hamownia-cli.exe' @('--version') }
Test-Item 'lista portów' { Get-RunProblem 'hamownia-cli.exe' @('devices') }
Test-Item 'odtworzenie nagrania wzorcowego' { Get-RunProblem 'hamownia-cli.exe' @('replay', (Join-Path $here 'wzorzec.krt')) }
Test-Item 'zapis awaryjny' { Get-RunProblem 'zapis-awaryjny.cmd' @('-Sprawdz') }
Test-Item 'podgląd portu' { Get-RunProblem 'podglad-portu.cmd' @('-Sprawdz') }
Test-Item 'przygotowanie przywracania' { Get-RunProblem 'przygotuj-przywracanie.cmd' @('-Sprawdz') }
Test-Item 'avrdude' { Get-RunProblem 'avrdude.exe' @('-C', (Join-Path $here 'avrdude.conf'), '-p', 'm328p/s') }
if (-not $BezOkna) {
    Test-Item 'hamownia.exe (okno zamknie się samo)' {
        $process = Start-Process -FilePath (Join-Path $here 'hamownia.exe') -PassThru
        for ($i = 0; $i -lt 60 -and -not $process.HasExited; $i++) {
            Start-Sleep -Milliseconds 500
            # Program w jednym pliku pokazuje okno z procesu potomnego.
            $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($process.Id)")
            $window = $children | ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue } |
                Where-Object { $_.MainWindowHandle -ne 0 }
            if ($window) { $window | ForEach-Object { [void]$_.CloseMainWindow() }; return }
        }
        if ($process.HasExited) { "zakończył się od razu, kod $($process.ExitCode)" } else { 'okno nie pojawiło się w 30 s' }
    }
}
Test-Item 'zapis w katalogu nagrania' {
    $path = Join-Path $here ('nagrania\' + [Guid]::NewGuid().ToString())
    [IO.File]::WriteAllText($path, 'próba')
    Remove-Item -LiteralPath $path
}
Test-Item 'wolne miejsce, co najmniej 1 GB' {
    $free = (New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($here))).AvailableFreeSpace
    if ($free -lt 1GB) { "zostało $([Math]::Round($free / 1MB)) MB" }
}

if ($script:failed) {
    Write-Host "Nie podłączaj płytki. Liczba błędów: $script:failed"
    exit 1
}
Write-Host 'Zestaw jest gotowy. Można podłączyć płytkę.'
exit 0
