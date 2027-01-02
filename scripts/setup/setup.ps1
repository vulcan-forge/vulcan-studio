$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    & cargo run --locked --manifest-path setup/Cargo.toml -- @args
    $code = $LASTEXITCODE
} finally { Pop-Location }
exit $code
