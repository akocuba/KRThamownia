# Zapisuje bajty z portu bez interpretacji, niezależnie od hamownia-cli.
# Służy jako wzorzec do porównania i narzędzie zapasowe.
#
#   .\zapis-awaryjny.cmd -Port COM3 -Plik wzorzec.txt -Sekundy 60
#
# Kody: 0 zapisano dane, 2 błędne argumenty, 3 problem z plikiem, 4 problem z portem lub brak danych.
param(
    [string]$Port,
    [string]$Plik,
    [int]$Sekundy = 0,
    # Próba na sztucznych danych. Nie otwiera portu.
    [switch]$Sprawdz
)
$ErrorActionPreference = 'Stop'

# $Read zwraca kolejną porcję bajtów albo $null, gdy danych nie ma.
function Save-Stream([scriptblock]$Read, [IO.FileStream]$File, [int]$Seconds) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $result = @{ Bytes = 0L; Problem = $null; FileProblem = $null }
    $flushed = 0
    $shown = 0
    while ($clock.Elapsed.TotalSeconds -lt $Seconds) {
        try { $chunk = & $Read } catch { $result.Problem = $_.Exception.Message; break }
        # Bez $null porcja z jednym bajtem 0 byłaby fałszem.
        if ($null -ne $chunk) {
            # Bufor pliku jest wyłączony, więc błąd dysku widać od razu.
            try { $File.Write($chunk, 0, $chunk.Length) } catch { $result.FileProblem = $_.Exception.Message; break }
            $result.Bytes += $chunk.Length
        } else {
            Start-Sleep -Milliseconds 10
        }
        $second = [int][Math]::Floor($clock.Elapsed.TotalSeconds)
        # Ctrl+C i utrata zasilania zostawiają dane do ostatniej pełnej sekundy.
        if ($second -gt $flushed) {
            try { $File.Flush($true) } catch { $result.FileProblem = $_.Exception.Message; break }
            $flushed = $second
        }
        if ($second -ge $shown + 5) { Write-Host "$second s: $($result.Bytes) B"; $shown = $second }
    }
    # Zaznaczenie w oknie wstrzymuje skrypt, także poza ustalony czas. Dane czekają wtedy w buforze portu.
    if (-not $result.Problem -and -not $result.FileProblem) {
        try { $chunk = & $Read } catch { $result.Problem = $_.Exception.Message; $chunk = $null }
        if ($null -ne $chunk) {
            try {
                $File.Write($chunk, 0, $chunk.Length)
                $result.Bytes += $chunk.Length
            } catch { $result.FileProblem = $_.Exception.Message }
        }
    }
    try { $File.Flush($true) } catch { $result.FileProblem = $_.Exception.Message }
    $result
}

function New-RecordingFile([string]$Path) {
    New-Object IO.FileStream($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read, 1)
}

if ($Sprawdz) {
    # Dostępna biblioteka portu i wierny zapis wszystkich wartości bajtu.
    (New-Object IO.Ports.SerialPort).Dispose()
    $path = Join-Path ([IO.Path]::GetTempPath()) ([Guid]::NewGuid().ToString() + '.bin')
    # Także porcje jednobajtowe, w tym bajt 0.
    $chunks = [Collections.Generic.Queue[byte[]]]::new()
    foreach ($chunk in ([byte[]](0..255)), ([byte[]](0)), ([byte[]](13)), ([byte[]](255..0))) { $chunks.Enqueue($chunk) }
    # Ostatnia porcja czeka, aż minie czas.
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $expected = [byte[]]((0..255) + 0 + 13 + (255..0))
    $file = New-RecordingFile $path
    try {
        $result = Save-Stream {
            if ($chunks.Count -eq 1 -and $clock.ElapsedMilliseconds -lt 1500) { Start-Sleep -Milliseconds 1500 }
            elseif ($chunks.Count) { ,$chunks.Dequeue() }
        } $file 1
        $file.Dispose()
        $saved = [BitConverter]::ToString([IO.File]::ReadAllBytes($path))
        $same = $saved -eq [BitConverter]::ToString($expected)
    } finally {
        $file.Dispose()
        Remove-Item -LiteralPath $path
    }
    if ($result.Bytes -ne $expected.Length -or -not $same) { Write-Host 'Błąd: zapis nie jest wierny'; exit 1 }
    # Zamknięty plik zachowuje się jak dysk, który przestał przyjmować dane.
    $result = Save-Stream { ,[byte[]](1, 2) } $file 1
    if (-not $result.FileProblem -or $result.Bytes) { Write-Host 'Błąd: pominięty błąd zapisu'; exit 1 }
    Write-Host 'Zapis awaryjny działa na danych próbnych'
    exit 0
}

if (-not $Port -or -not $Plik -or $Sekundy -lt 1) {
    Write-Host 'Poprawne wywołanie: .\zapis-awaryjny.cmd -Port COM3 -Plik wzorzec.txt -Sekundy 60'
    exit 2
}
$path = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Plik)
# Połączenie restartuje płytkę, więc plik sprawdzamy wcześniej.
if (Test-Path -LiteralPath $path) {
    Write-Host "Błąd: $path już istnieje i pozostał bez zmian. Podaj nową nazwę"
    exit 3
}
if (-not (Test-Path -LiteralPath ([IO.Path]::GetDirectoryName($path)) -PathType Container)) {
    Write-Host "Błąd: nie można utworzyć $path, bo katalog nie istnieje"
    exit 3
}
Write-Host "Odciąż tensometr. Łączę z $Port."
$serial = New-Object IO.Ports.SerialPort($Port, 115200, [IO.Ports.Parity]::None, 8, [IO.Ports.StopBits]::One)
# Tak łączy się dotychczasowy program w Pythonie.
$serial.DtrEnable = $true
$serial.RtsEnable = $true
$serial.ReadBufferSize = 65536
try { $serial.Open() } catch {
    Write-Host "Błąd: nie można otworzyć portu $Port ($($_.Exception.Message))"
    exit 4
}
try {
    try { $file = New-RecordingFile $path } catch {
        Write-Host "Błąd: nie można utworzyć pliku $path ($($_.Exception.Message))"
        exit 3
    }
    try {
        $read = {
            $count = $serial.BytesToRead
            if ($count -gt 0) {
                $buffer = New-Object byte[] $count
                $received = $serial.Read($buffer, 0, $count)
                if ($received -lt $count) { [Array]::Resize([ref]$buffer, $received) }
                ,$buffer
            }
        }
        $result = Save-Stream $read $file $Sekundy
    } finally { $file.Dispose() }
} finally {
    # Po wyjęciu kabla zamknięcie też może zgłosić błąd.
    try { $serial.Dispose() } catch { }
}
$end = if ($result.FileProblem) { "błąd zapisu ($($result.FileProblem)). Późniejszych danych nie ma" } elseif ($result.Problem) { "błąd portu ($($result.Problem))" } else { 'czas' }
Write-Host "Zapisano $($result.Bytes) bajtów do $path, koniec: $end"
if ($result.FileProblem) { exit 3 }
if ($result.Problem -or $result.Bytes -eq 0) { exit 4 }
exit 0
