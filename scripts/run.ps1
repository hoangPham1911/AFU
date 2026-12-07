# Loads .env, starts PostgreSQL when needed, builds and runs the backend.
param(
    [string]$EnvFile = (Join-Path (Split-Path -Parent $PSScriptRoot) '.env')
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

if (-not (Test-Path -LiteralPath $EnvFile -PathType Leaf)) {
    throw "Missing $EnvFile. Copy .env.example to .env and fill it in."
}
$number = 0
foreach ($line in Get-Content -LiteralPath $EnvFile -Encoding UTF8) {
    $number++
    $text = $line.Trim()
    if (-not $text -or $text.StartsWith('#')) { continue }
    $index = $text.IndexOf('=')
    if ($index -lt 1) { throw "Invalid line $number in $EnvFile (expected NAME=value)." }
    $name = $text.Substring(0, $index).Trim()
    $value = $text.Substring($index + 1).Trim()
    if ($value.Length -ge 2 -and (
            ($value.StartsWith('"') -and $value.EndsWith('"')) -or
            ($value.StartsWith("'") -and $value.EndsWith("'")))) {
        $value = $value.Substring(1, $value.Length - 2)
    }
    if ($value) { Set-Item -LiteralPath "Env:$name" -Value $value }
}

$dbPort = if ($env:APP_DB_PORT) { [int]$env:APP_DB_PORT } else { 55432 }
if (-not $env:APP_DATABASE_URL) {
    if (-not $env:APP_DB_PASSWORD) { throw "Set APP_DB_PASSWORD (or APP_DATABASE_URL) in $EnvFile." }
    $encoded = [Uri]::EscapeDataString($env:APP_DB_PASSWORD)
    $env:APP_DATABASE_URL = "postgresql://admin:$encoded@127.0.0.1:$dbPort/ai_van_hanh"
}

if (-not (Get-NetTCPConnection -LocalPort $dbPort -State Listen -ErrorAction SilentlyContinue)) {
    if (-not $env:PG_BIN -or -not $env:PG_DATA) {
        throw "PostgreSQL is not running on port $dbPort. Set PG_BIN and PG_DATA in $EnvFile to start it."
    }
    if (-not $env:APP_DB_PASSWORD) { throw "Set APP_DB_PASSWORD in $EnvFile to start PostgreSQL." }
    Write-Host "Starting PostgreSQL on port $dbPort..."
    if (-not (Test-Path -LiteralPath (Join-Path $env:PG_DATA 'PG_VERSION'))) {
        # First run: create the cluster and database.
        & (Join-Path $PSScriptRoot 'start-postgres.ps1') -PgBin $env:PG_BIN -DataDirectory $env:PG_DATA -Port $dbPort
    } else {
        # Detached, so pg_ctl does not hold this console's output open.
        $log = Join-Path $env:PG_DATA 'local-server.log'
        Start-Process -FilePath (Join-Path $env:PG_BIN 'pg_ctl.exe') -WindowStyle Hidden -ArgumentList @(
            'start', '-D', "`"$env:PG_DATA`"", '-l', "`"$log`"", '-o', "`"-h 127.0.0.1 -p $dbPort`"")
        $deadline = (Get-Date).AddSeconds(30)
        while (-not (Get-NetTCPConnection -LocalPort $dbPort -State Listen -ErrorAction SilentlyContinue)) {
            if ((Get-Date) -gt $deadline) { throw "PostgreSQL did not start. See $log" }
            Start-Sleep -Milliseconds 500
        }
    }
}

if ($env:PDFTOTEXT_DIR) {
    if (-not (Test-Path -LiteralPath (Join-Path $env:PDFTOTEXT_DIR 'pdftotext.exe'))) {
        Write-Warning "pdftotext.exe not found in PDFTOTEXT_DIR. PDFs will be indexed by file name only."
    }
    $env:Path = "$env:PDFTOTEXT_DIR;$env:Path"
}
$cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -and (Test-Path -LiteralPath $cargoBin)) {
    $env:Path = "$cargoBin;$env:Path"
}

Set-Location -LiteralPath $root
# cargo reports progress on stderr; Windows PowerShell 5.1 would treat that as
# an error under 'Stop' when output is redirected, so rely on the exit code.
$ErrorActionPreference = 'Continue'
cargo build --release --bin ai-van-hanh
if ($LASTEXITCODE -ne 0) { throw 'Build failed.' }
$ErrorActionPreference = 'Stop'
$port = if ($env:APP_PORT) { $env:APP_PORT } else { '3000' }
Write-Host "Open http://127.0.0.1:$port  (Ctrl+C to stop)"
& (Join-Path $root 'target\release\ai-van-hanh.exe')
