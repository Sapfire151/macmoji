# Installs (or updates) Apple's emoji as the Windows 11 emoji font.
#   irm https://raw.githubusercontent.com/Sapfire151/macmoji/HEAD/install.ps1 | iex
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = 'Tls12'

    $dir = Join-Path $env:LOCALAPPDATA 'macmoji'
    $temp = Join-Path $env:TEMP "macmoji-$([guid]::NewGuid().ToString('N'))"
    $fonts = 'https://github.com/samuelngs/apple-emoji-ttf/releases'

    function Get-File($url, $name) {
        Invoke-WebRequest $url -OutFile (Join-Path $temp $name) -UseBasicParsing
    }
    function Assert-Success($step) {
        if ($LASTEXITCODE -ne 0) { throw "$step failed (exit code $LASTEXITCODE)." }
    }

    # A private Rust, deleted afterwards. The gnu toolchain brings its own linker, so Visual Studio
    # is not needed, and any Rust that is already installed is left alone.
    $settings = @{
        CARGO_HOME                  = "$temp\cargo"
        RUSTUP_HOME                 = "$temp\rustup"
        RUSTUP_TOOLCHAIN            = 'stable-x86_64-pc-windows-gnu'
        RUSTUP_INIT_SKIP_PATH_CHECK = 'yes'
    }
    $before = @{}
    foreach ($name in $settings.Keys) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }

    try {
        New-Item -ItemType Directory $temp | Out-Null
        foreach ($name in $settings.Keys) { [Environment]::SetEnvironmentVariable($name, $settings[$name]) }

        Write-Host '1/5 Getting a temporary copy of Rust...'
        Get-File 'https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-gnu/rustup-init.exe' 'rustup-init.exe'
        & "$temp\rustup-init.exe" -y --quiet --no-modify-path --profile minimal --default-host x86_64-pc-windows-gnu --default-toolchain $settings.RUSTUP_TOOLCHAIN | Out-Null
        Assert-Success 'Installing Rust'

        Write-Host '2/5 Building emoji-win...'
        Get-File 'https://github.com/Sapfire151/macmoji/archive/HEAD.zip' 'source.zip'
        Expand-Archive "$temp\source.zip" "$temp\source"
        $manifest = (Get-Item "$temp\source\*\converter\Cargo.toml").FullName
        & "$temp\cargo\bin\cargo.exe" build --release --locked --quiet --manifest-path $manifest --target-dir "$temp\target"
        Assert-Success 'Building emoji-win'

        Write-Host '3/5 Downloading the Apple fonts (160 MB)...'
        Get-File "$fonts/latest/download/AppleColorEmoji-Linux.ttf" 'new.ttf'
        Get-File "$fonts/download/v18.4/AppleColorEmoji.ttf" 'old.ttf'

        Write-Host '4/5 Converting...'
        & "$temp\target\release\emoji-win.exe" convert "$temp\new.ttf" "$temp\macmoji.ttf" "$temp\old.ttf" | Where-Object { $_ -notlike 'Next:*' }
        Assert-Success 'Converting the font'

        # Kept because uninstall.ps1 needs it.
        New-Item -ItemType Directory -Force $dir | Out-Null
        Copy-Item -Force "$temp\target\release\emoji-win.exe" $dir

        Write-Host '5/5 Installing. Accept the administrator prompt, then press Enter in the window that opens.'
        & "$dir\emoji-win.exe" install "$temp\macmoji.ttf"
        Assert-Success 'Installing the font'

        # The panel takes over Win + . while it runs, and it starts with Windows. An older one has to
        # stop before it can be replaced.
        $panel = Join-Path $dir 'macmoji-panel.exe'
        Stop-Process -Name macmoji-panel -Force -ErrorAction SilentlyContinue
        Wait-Process -Name macmoji-panel -Timeout 10 -ErrorAction SilentlyContinue
        Copy-Item -Force "$temp\target\release\macmoji-panel.exe" $panel
        [Microsoft.Win32.Registry]::SetValue('HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run', 'macmoji', "`"$panel`"")
        explorer.exe $panel # so that it does not run as administrator, even if this script does
        Write-Host 'macmoji is installed, and Win + . opens its emoji panel. Restart Windows to see the new emoji.'
    }
    finally {
        foreach ($name in $before.Keys) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
        Remove-Item -Recurse -Force $temp -ErrorAction SilentlyContinue
    }
}
