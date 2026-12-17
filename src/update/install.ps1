$ErrorActionPreference = 'Stop'
$parent = Get-Process -Id $env:TL_PID -ErrorAction SilentlyContinue
if ($parent -and !$parent.WaitForExit(120000)) { exit 1 }
try {
    if ((Get-FileHash -LiteralPath $env:TL_INSTALLER).Hash -ne $env:TL_HASH) {
        throw 'Invalid installer'
    }
    $folder = Split-Path -LiteralPath $env:TL_EXE
    $setup = Start-Process -FilePath $env:TL_INSTALLER -Wait -PassThru `
        -ArgumentList "/SILENT /NORESTART /DIR=`"$folder`""
    if ($setup.ExitCode -ne 0) { throw 'Installation failed' }
    Remove-Item -Recurse -LiteralPath $env:TL_DIR
} catch {
    Invoke-Item -LiteralPath $env:TL_DIR
}
Start-Process -FilePath $env:TL_EXE
