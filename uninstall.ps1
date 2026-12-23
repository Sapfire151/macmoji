# Goes back to the original Windows emoji and removes macmoji.
#   irm https://raw.githubusercontent.com/Sapfire151/macmoji/HEAD/uninstall.ps1 | iex
& {
    $ErrorActionPreference = 'Stop'
    $dir = Join-Path $env:LOCALAPPDATA 'macmoji'
    $exe = Join-Path $dir 'emoji-win.exe'
    if (-not (Test-Path $exe)) {
        throw "$exe not found, so macmoji was not installed with install.ps1. If you built it yourself, run .\emoji-win.bat restore instead."
    }

    Write-Host 'Accept the administrator prompt, then press Enter in the window that opens.'
    & $exe restore
    # Keep the tool if this failed, so that uninstalling can be tried again.
    if ($LASTEXITCODE -ne 0) { throw 'The Windows emoji were not restored. Nothing was removed.' }

    # The Windows emoji panel answers Win + . again as soon as macmoji's is gone.
    $settings = 'HKCU:\Software\Microsoft\Windows\CurrentVersion'
    Remove-ItemProperty "$settings\Run", "$settings\Explorer\StartupApproved\Run" macmoji -ErrorAction SilentlyContinue
    Stop-Process -Name macmoji-panel -Force -ErrorAction SilentlyContinue
    Wait-Process -Name macmoji-panel -Timeout 10 -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $dir
    Write-Host 'macmoji is uninstalled. Restart Windows to see the original emoji.'

    # Windows cannot delete a font that open apps are still using.
    $left = Get-ChildItem "$env:SystemRoot\Fonts\emoji-win-*.ttf" -ErrorAction SilentlyContinue
    if ($left) {
        Write-Host "The font file is still in use. To free the space, run this as administrator after restarting:"
        Write-Host "  Remove-Item `"$env:SystemRoot\Fonts\emoji-win-*.ttf`""
    }
}
