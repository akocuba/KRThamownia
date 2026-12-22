# Wycina z pełnego odczytu pamięci płytki sam program, bez bootloadera.
# Tylko taki plik wolno zapisać z powrotem. Nie łączy się z płytką.
#
#   .\przygotuj-przywracanie.cmd -Odczyt nagrania\stary-1.hex -Wynik nagrania\stary-program.hex
#
# Optiboot z pakietu Arduino kasuje każdą stronę, której adres dostanie, także
# własną. Przed skasowaniem chronią go tylko bity blokady płytki, których nie znamy.
#
# Kody: 0 plik gotowy, 2 błędne argumenty, 3 odmowa, 4 problem z plikiem.
# Po odmowie nie zapisuj programu na płytkę.
param(
    [string]$Odczyt,
    [string]$Wynik,
    # Próba na sztucznych danych.
    [switch]$Sprawdz
)
$ErrorActionPreference = 'Stop'
$FlashSize = 0x8000
$PageSize = 128
# Możliwe początki sekcji startowej ATmega328P według ustawień BOOTSZ.
$BootStarts = 0x7000, 0x7800, 0x7C00, 0x7E00
$BootSection = 0x7000

# Zwraca całą pamięć. Bajty, których nie ma w pliku, mają wartość 0xFF, jak po skasowaniu.
function Read-Hex([string[]]$Lines) {
    $flash = New-Object byte[] $FlashSize
    for ($i = 0; $i -lt $FlashSize; $i++) { $flash[$i] = 0xFF }
    $seen = New-Object bool[] $FlashSize
    $ended = $false
    $number = 0
    foreach ($line in $Lines) {
        $number++
        $line = $line.Trim()
        if (-not $line) { continue }
        if ($ended) { throw "linia ${number}: dane po końcu pliku" }
        if ($line -notmatch '^:([0-9A-Fa-f]{2}){5,}$') { throw "linia ${number}: to nie jest zapis Intel HEX" }
        $bytes = New-Object byte[] (($line.Length - 1) / 2)
        $sum = 0
        for ($i = 0; $i -lt $bytes.Length; $i++) {
            $bytes[$i] = [Convert]::ToByte($line.Substring(1 + 2 * $i, 2), 16)
            $sum += $bytes[$i]
        }
        $count = [int]$bytes[0]
        if ($bytes.Length -ne $count + 5) { throw "linia ${number}: zła długość" }
        if ($sum % 256) { throw "linia ${number}: zła suma kontrolna" }
        $address = 256 * [int]$bytes[1] + $bytes[2]
        switch ($bytes[3]) {
            0 {
                if ($address + $count -gt $FlashSize) { throw "linia ${number}: adres poza pamięcią ATmega328P" }
                for ($i = 0; $i -lt $count; $i++) {
                    if ($seen[$address + $i]) { throw "linia ${number}: powtórzony adres" }
                    $seen[$address + $i] = $true
                    $flash[$address + $i] = $bytes[4 + $i]
                }
            }
            1 { $ended = $true }
            # Adres rozszerzony równy zero niczego nie przesuwa.
            { $_ -in 2, 4 } {
                if ($count -ne 2 -or $bytes[4] -or $bytes[5]) { throw "linia ${number}: adres poza pamięcią ATmega328P" }
            }
            # Adres startu nie dotyczy zawartości pamięci.
            { $_ -in 3, 5 } { }
            default { throw "linia ${number}: nieznany rodzaj rekordu" }
        }
    }
    if (-not $ended) { throw 'plik jest ucięty, brakuje rekordu końca' }
    ,$flash
}

# Zwraca długość programu i początek bootloadera albo zgłasza, dlaczego nie da się ich ustalić.
function Find-Boundary([byte[]]$Flash) {
    $boot = $BootSection
    while ($boot -lt $FlashSize -and $Flash[$boot] -eq 0xFF) { $boot++ }
    if ($boot -eq $FlashSize) { throw 'w odczycie nie widać bootloadera' }
    if ($boot -notin $BootStarts) {
        throw ('dane od 0x{0:X4} nie zaczynają się tam, gdzie może zaczynać się bootloader' -f $boot)
    }
    $end = $BootSection
    while ($end -gt 0 -and $Flash[$end - 1] -eq 0xFF) { $end-- }
    if ($end -eq 0) { throw 'w odczycie nie ma programu' }
    if ($end -gt $BootSection - $PageSize) {
        throw ('między programem a sekcją startową (0x{0:X4}) nie ma pustej strony' -f $BootSection)
    }
    # Wektor startu ma prowadzić do programu. Niektóre bootloadery podmieniają go na własny.
    $first = [int]$Flash[0] + 256 * $Flash[1]
    if ($first -eq 0x940C) {
        $target = 2 * ([int]$Flash[2] + 256 * $Flash[3])
    } elseif (($first -band 0xF000) -eq 0xC000) {
        # rjmp: 12-bitowe przesunięcie w słowach, z zawinięciem na końcu pamięci.
        $target = (2 + 2 * ($first -band 0x0FFF)) % 0x2000
        if ($first -band 0x0800) { $target += $FlashSize - 0x2000 }
    } else {
        throw 'pamięć nie zaczyna się od skoku do programu'
    }
    if ($target -ge $end) { throw ('wektor startu prowadzi poza program, do 0x{0:X4}' -f $target) }
    @{ ProgramEnd = $end; BootStart = $boot }
}

# Zapisuje też bajty 0xFF wewnątrz programu, żeby avrdude sprawdził cały zakres.
function ConvertTo-Hex([byte[]]$Flash, [int]$Length) {
    for ($address = 0; $address -lt $Length; $address += 16) {
        $count = [Math]::Min(16, $Length - $address)
        $record = [byte[]]($count, [Math]::Floor($address / 256), ($address % 256), 0) + $Flash[$address..($address + $count - 1)]
        $sum = 0
        foreach ($byte in $record) { $sum += $byte }
        ':' + (-join ($record | ForEach-Object { $_.ToString('X2') })) + ((256 - $sum % 256) % 256).ToString('X2')
    }
    ':00000001FF'
}

# Zwraca linie bezpiecznego pliku i granice, z których powstał.
function Get-Program([string[]]$Lines) {
    $flash = Read-Hex $Lines
    $boundary = Find-Boundary $flash
    $program = [string[]](ConvertTo-Hex $flash $boundary.ProgramEnd)
    # Kontrola gotowego pliku niezależna od sposobu, w jaki powstał.
    $written = Read-Hex $program
    for ($i = 0; $i -lt $FlashSize; $i++) {
        $expected = if ($i -lt $BootSection) { $flash[$i] } else { 0xFF }
        if ($written[$i] -ne $expected) { throw ('gotowy plik różni się od odczytu pod 0x{0:X4}' -f $i) }
    }
    @{ Lines = $program; ProgramEnd = $boundary.ProgramEnd; BootStart = $boundary.BootStart }
}

if ($Sprawdz) {
    $flash = New-Object byte[] $FlashSize
    for ($i = 0; $i -lt $FlashSize; $i++) { $flash[$i] = 0xFF }
    # Skok pod 0x0004 i kilka stron programu, a dalej bootloader.
    0x0C, 0x94, 0x02, 0x00 | ForEach-Object { $i = 0 } { $flash[$i++] = $_ }
    for ($i = 4; $i -lt 300; $i++) { $flash[$i] = $i % 251 }
    for ($i = 0x7E00; $i -lt $FlashSize; $i++) { $flash[$i] = 0x11 }
    $result = Get-Program ([string[]](ConvertTo-Hex $flash $FlashSize))
    if ($result.ProgramEnd -ne 300 -or $result.BootStart -ne 0x7E00) { Write-Host 'Błąd: zła granica programu'; exit 1 }
    Write-Host 'Przygotowanie przywracania działa na danych próbnych'
    exit 0
}

if (-not $Odczyt -or -not $Wynik) {
    Write-Host 'Poprawne wywołanie: .\przygotuj-przywracanie.cmd -Odczyt nagrania\stary-1.hex -Wynik nagrania\stary-program.hex'
    exit 2
}
$file = $null
try {
    $source = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Odczyt)
    $target = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Wynik)
    if (Test-Path -LiteralPath $target) { throw "$target już istnieje i pozostał bez zmian. Podaj nową nazwę" }
    $lines = [IO.File]::ReadAllLines($source)
} catch {
    Write-Host "Błąd pliku: $($_.Exception.Message)"
    exit 4
}
try { $result = Get-Program $lines } catch {
    Write-Host "Odmowa: $($_.Exception.Message)"
    Write-Host 'Plik do przywracania nie powstał. Nie zapisuj programu na płytkę.'
    exit 3
}
try {
    $file = New-Object IO.FileStream($target, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    try {
        $content = [Text.Encoding]::ASCII.GetBytes(($result.Lines -join "`r`n") + "`r`n")
        $file.Write($content, 0, $content.Length)
        $file.Flush($true)
    } finally { $file.Dispose() }
} catch {
    Write-Host "Błąd pliku: $($_.Exception.Message)"
    # Ucięty plik nie może wyglądać na gotowy. Cudzego nie ruszamy.
    if ($file) { Remove-Item -LiteralPath $target }
    exit 4
}
Write-Host ('Program: 0x0000-0x{0:X4}. Bootloader od 0x{1:X4}, pominięty.' -f ($result.ProgramEnd - 1), $result.BootStart)
Write-Host "Gotowy plik: $target"
exit 0
