# Restores a backup made by backup-postgres.ps1 into a NEW database (never over
# the live one) and, optionally, the archived source folder into a NEW folder.
# Then point APP_DATABASE_URL / DATA_ROOT at them, start the app, run a scan
# and "Cập nhật vector" to rebuild Qdrant from the restored documents.
param(
    [Parameter(Mandatory = $true)][string]$PgBin,
    [Parameter(Mandatory = $true)][string]$BackupFile,
    [Parameter(Mandatory = $true)][ValidatePattern('^ai_van_hanh[a-z0-9_]{0,40}$')][string]$TargetDatabase,
    [ValidateRange(1024, 65535)][int]$Port = 55432,
    # Optional: the .data.zip written next to the dump and an empty target folder.
    [string]$DataArchive,
    [string]$DataTarget
)

$ErrorActionPreference = 'Stop'
if (-not $env:APP_DB_PASSWORD) { throw 'Set APP_DB_PASSWORD.' }
if ($TargetDatabase -eq 'ai_van_hanh') { throw 'Restore into a new database, not the live ai_van_hanh.' }
if (($DataArchive -and -not $DataTarget) -or ($DataTarget -and -not $DataArchive)) {
    throw 'Give both -DataArchive and -DataTarget, or neither.'
}
if ($DataTarget -and (Test-Path -LiteralPath $DataTarget) -and (Get-ChildItem -Force -LiteralPath $DataTarget)) {
    throw 'DataTarget must be a new or empty folder.'
}
$bin = (Resolve-Path -LiteralPath $PgBin).ProviderPath
$backup = (Resolve-Path -LiteralPath $BackupFile).ProviderPath
$restore = Join-Path $bin 'pg_restore.exe'
$psql = Join-Path $bin 'psql.exe'
$create = Join-Path $bin 'createdb.exe'
$connection = @('-h', '127.0.0.1', '-p', "$Port", '-U', 'admin', '-w')
$previous = $env:PGPASSWORD
$env:PGPASSWORD = $env:APP_DB_PASSWORD
try {
    & $restore -l $backup | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'The backup catalog could not be read.' }
    & $create @connection --owner=admin $TargetDatabase
    if ($LASTEXITCODE -ne 0) { throw "Database $TargetDatabase must not exist yet." }
    & $restore @connection -d $TargetDatabase --exit-on-error --single-transaction $backup
    if ($LASTEXITCODE -ne 0) { throw 'Restore failed; drop the partial database before retrying.' }
    & $psql @connection -d $TargetDatabase -X -At -v ON_ERROR_STOP=1 -c "SELECT 'conversations=' || (SELECT count(*) FROM conversations) || ' turns=' || (SELECT count(*) FROM turns) || ' documents=' || (SELECT count(*) FROM documents) || ' versions=' || (SELECT count(*) FROM document_versions) || ' reviews=' || (SELECT count(*) FROM reviews)"
    if ($LASTEXITCODE -ne 0) { throw 'Could not query the restored database.' }
    if ($DataArchive) {
        New-Item -ItemType Directory -Force -Path $DataTarget | Out-Null
        Expand-Archive -LiteralPath $DataArchive -DestinationPath $DataTarget
        Write-Output "Source files restored to $((Resolve-Path -LiteralPath $DataTarget).ProviderPath)"
    }
    Write-Output "Restored into database $TargetDatabase"
} finally {
    $env:PGPASSWORD = $previous
}
