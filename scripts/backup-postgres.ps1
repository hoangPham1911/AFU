param(
    [Parameter(Mandatory = $true)][string]$PgBin,
    [Parameter(Mandatory = $true)][string]$BackupFile,
    [ValidateRange(1024, 65535)][int]$Port = 55432,
    [ValidatePattern('^ai_van_hanh_restore_[a-z0-9_]{1,32}$')][string]$VerifyInDatabase,
    # Optional: also archive the source folder (DATA_ROOT) next to the dump.
    [string]$DataRoot
)

$ErrorActionPreference = 'Stop'
if (-not $env:APP_DB_PASSWORD) { throw 'Set APP_DB_PASSWORD.' }
if (Test-Path -LiteralPath $BackupFile) { throw 'Use a new backup filename.' }
$bin = (Resolve-Path -LiteralPath $PgBin).ProviderPath
$output = [IO.Path]::GetFullPath($BackupFile)
$dump = Join-Path $bin 'pg_dump.exe'
$restore = Join-Path $bin 'pg_restore.exe'
$psql = Join-Path $bin 'psql.exe'
$create = Join-Path $bin 'createdb.exe'
$connection = @('-h', '127.0.0.1', '-p', "$Port", '-U', 'admin', '-w')
$previous = $env:PGPASSWORD
$env:PGPASSWORD = $env:APP_DB_PASSWORD
try {
    & $dump @connection -Fc -f $output ai_van_hanh
    if ($LASTEXITCODE -ne 0) { throw 'Backup failed; any partial file is not a valid backup.' }
    & $restore -l $output | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'The backup catalog could not be read.' }
    if ($VerifyInDatabase) {
        & $create @connection --owner=admin $VerifyInDatabase
        if ($LASTEXITCODE -ne 0) { throw 'Verification needs a new empty database.' }
        & $restore @connection -d $VerifyInDatabase --exit-on-error --single-transaction $output
        if ($LASTEXITCODE -ne 0) { throw 'Backup restore verification failed.' }
        & $psql @connection -d $VerifyInDatabase -X -At -v ON_ERROR_STOP=1 -c 'SELECT current_database(), (SELECT count(*) FROM conversations), (SELECT count(*) FROM document_versions);'
        if ($LASTEXITCODE -ne 0) { throw 'Could not query the restored database.' }
    }
    if ($DataRoot) {
        $archive = "$output.data.zip"
        if (Test-Path -LiteralPath $archive) { throw 'Use a new backup filename.' }
        $source = (Resolve-Path -LiteralPath $DataRoot).ProviderPath
        Compress-Archive -Path (Join-Path $source '*') -DestinationPath $archive -CompressionLevel Optimal
        Write-Output $archive
    }
    Write-Output $output
} finally {
    $env:PGPASSWORD = $previous
}
