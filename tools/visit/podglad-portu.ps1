# Pokazuje linie z portu i wysyła t (tara) albo r (zerowanie RPM). Niczego nie zapisuje.
#
#   .\podglad-portu.cmd -Port COM3
param(
    [string]$Port,
    # Sprawdza tylko dostępność biblioteki portu. Nie otwiera portu.
    [switch]$Sprawdz
)
$ErrorActionPreference = 'Stop'
if ($Sprawdz) {
    (New-Object IO.Ports.SerialPort).Dispose()
    Write-Host 'Podgląd portu jest gotowy'
    exit 0
}
if (-not $Port) {
    Write-Host 'Poprawne wywołanie: .\podglad-portu.cmd -Port COM3'
    exit 2
}
Write-Host "Odciąż tensometr. Łączę z $Port. Klawisze: t tara, r zerowanie RPM, q koniec."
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
            Write-Host ('{0,8:0.0} s  {1}' -f $clock.Elapsed.TotalSeconds, $line.Substring(0, $end).TrimEnd("`r"))
            $line = $line.Substring($end + 1)
        }
        if ([Console]::KeyAvailable) {
            $key = [Console]::ReadKey($true).KeyChar
            if ($key -eq 'q') { break }
            if ($key -ceq 't' -or $key -ceq 'r') {
                $serial.Write([string]$key)
                Write-Host ('{0,8:0.0} s  >>> wysłano {1}' -f $clock.Elapsed.TotalSeconds, $key)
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
