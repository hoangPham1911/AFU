param(
    [Parameter(Mandatory = $true)][string]$PgBin,
    [Parameter(Mandatory = $true)][string]$DataDirectory,
    [ValidateRange(1024, 65535)][int]$Port = 55432
)

$ErrorActionPreference = 'Stop'
if (-not $env:APP_DB_PASSWORD) {
    throw 'Set APP_DB_PASSWORD before starting PostgreSQL.'
}

$binPath = (Resolve-Path -LiteralPath $PgBin).ProviderPath
$cluster = [IO.Path]::GetFullPath($DataDirectory)
$init = Join-Path $binPath 'initdb.exe'
$control = Join-Path $binPath 'pg_ctl.exe'
$psql = Join-Path $binPath 'psql.exe'
$create = Join-Path $binPath 'createdb.exe'
foreach ($binary in @($init, $control, $psql, $create)) {
    if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) {
        throw "Missing PostgreSQL executable: $binary"
    }
}

if (-not (Test-Path -LiteralPath (Join-Path $cluster 'PG_VERSION'))) {
    if ((Test-Path -LiteralPath $cluster) -and (Get-ChildItem -Force -LiteralPath $cluster)) {
        throw 'The target database directory already has unrelated files.'
    }
    $parent = Split-Path -Parent $cluster
    New-Item -Path $parent -ItemType Directory -Force | Out-Null
    $passwordFile = Join-Path $parent ('.initdb-' + [Guid]::NewGuid().ToString('N'))
    [IO.File]::WriteAllText($passwordFile, $env:APP_DB_PASSWORD, [Text.UTF8Encoding]::new($false))
    try {
        & $init -D $cluster -U admin -A scram-sha-256 -E UTF8 --locale=C "--pwfile=$passwordFile"
        if ($LASTEXITCODE -ne 0) { throw 'initdb failed.' }
    } finally {
        Remove-Item -LiteralPath $passwordFile -Force -ErrorAction SilentlyContinue
    }
}

& $control status -D $cluster
if ($LASTEXITCODE -ne 0) {
    $log = Join-Path $cluster 'local-server.log'
    & $control start -D $cluster -l $log -o "-h 127.0.0.1 -p $Port" -w
    if ($LASTEXITCODE -ne 0) { throw 'PostgreSQL could not start. Review local-server.log.' }
}

$previous = $env:PGPASSWORD
$env:PGPASSWORD = $env:APP_DB_PASSWORD
try {
    $connection = @('-h', '127.0.0.1', '-p', "$Port", '-U', 'admin', '-w')
    $exists = & $psql @connection -d postgres -X -At -v ON_ERROR_STOP=1 -c "SELECT 1 FROM pg_database WHERE datname='ai_van_hanh'"
    if ($LASTEXITCODE -ne 0) { throw 'Could not authenticate to the local PostgreSQL cluster.' }
    if ($exists -ne '1') {
        & $create @connection --owner=admin ai_van_hanh
        if ($LASTEXITCODE -ne 0) { throw 'Database creation failed.' }
    }
    & $psql @connection -d ai_van_hanh -X -At -v ON_ERROR_STOP=1 -c "SELECT current_database(),current_user,inet_server_addr(),inet_server_port()"
    if ($LASTEXITCODE -ne 0) { throw 'Database verification failed.' }
} finally {
    $env:PGPASSWORD = $previous
}
