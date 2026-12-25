# Pokazuje linie z portu i wysyła t (tara). Niczego nie zapisuje.
# Pomija surowe dane czujników, bo jest ich do 100 linii na sekundę.
#
#   .\podglad-portu.cmd -Port COM3
param(
    [string]$Port,
    # Sprawdza bibliotekę portu i rozpoznawanie surowych linii. Nie otwiera portu.
    [switch]$Sprawdz
)
$ErrorActionPreference = 'Stop'

function Test-RawLine([string]$Line) { $Line -cmatch '^[PWZ][0-9A-F]' }

if ($Sprawdz) {
    (New-Object IO.Ports.SerialPort).Dispose()
    foreach ($raw in 'P0A3F-07BFA480+1148*42', 'W01C207BFB120 -182344*BE', 'Z07BFB120 -201133 214.4*D0') {
        if (-not (Test-RawLine $raw)) { Write-Host "Błąd: nierozpoznana surowa linia $raw"; exit 1 }
    }
    foreach ($shown in 'RPM:0.0;G:0.3', 'TARE_OK', 'Zerowanie', '') {
        if (Test-RawLine $shown) { Write-Host "Błąd: ukryta zwykła linia $shown"; exit 1 }
    }
    Write-Host 'Podgląd portu jest gotowy'
    exit 0
}
if (-not $Port) {
    Write-Host 'Poprawne wywołanie: .\podglad-portu.cmd -Port COM3'
    exit 2
}
Write-Host "Odciąż tensometr. Łączę z $Port. Klawisze: t tara, q koniec."
$serial = New-Object IO.Ports.SerialPort($Port, 115200, [IO.Ports.Parity]::None, 8, [IO.Ports.StopBits]::One)
$serial.DtrEnable = $true
$serial.RtsEnable = $true
# Każdy bajt spoza ASCII widać jako znak, a nie jako pytajnik.
$serial.Encoding = [Text.Encoding]::GetEncoding(28591)
try { $serial.Open() } catch {
    Write-Host "Błąd: nie można otworzyć portu $Port ($($_.Exception.Message))"
    exit 4
}
$clock = [Diagnostics.Stopwatch]::StartNew()
$line = ''
try {
    while ($true) {
        $line += $serial.ReadExisting()
        while (($end = $line.IndexOf("`n")) -ge 0) {
            $shown = $line.Substring(0, $end).TrimEnd("`r")
            $line = $line.Substring($end + 1)
            if (Test-RawLine $shown) { continue }
            Write-Host ('{0,8:0.0} s  {1}' -f $clock.Elapsed.TotalSeconds, $shown)
        }
        if ([Console]::KeyAvailable) {
            $key = [Console]::ReadKey($true).KeyChar
            if ($key -eq 'q') { break }
            if ($key -ceq 't') {
                $serial.Write('t')
                Write-Host ('{0,8:0.0} s  >>> wysłano t' -f $clock.Elapsed.TotalSeconds)
            }
        }
        Start-Sleep -Milliseconds 20
    }
} catch {
    Write-Host "Błąd portu: $($_.Exception.Message)"
    exit 4
} finally {
    try { $serial.Dispose() } catch { }
}
exit 0
