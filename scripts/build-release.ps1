param(
    [string]$MakeNsis = 'makensis.exe',
    [string]$SigningKey = $env:GMFN_SIGNING_KEY,
    [string]$WebViewBootstrapper,
    [string]$OutputRoot
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $SigningKey) { $SigningKey = Join-Path $env:LOCALAPPDATA 'GMFN-Publishing\gmfn-update-ed25519.pem' }
if (-not $OutputRoot) { $OutputRoot = Join-Path $root 'github-upload' }
$SigningKey = (Resolve-Path -LiteralPath $SigningKey).Path
$OutputRoot = [IO.Path]::GetFullPath($OutputRoot)
$nsis = (Get-Command $MakeNsis -CommandType Application -ErrorAction Stop).Source
$config = Get-Content -Raw -LiteralPath (Join-Path $root 'ui\src-tauri\tauri.conf.json') | ConvertFrom-Json
$version = $config.version
if ($version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') { throw 'The release needs a stable x.y.z version.' }
$destination = Join-Path $OutputRoot "v$version"
if (Test-Path -LiteralPath $destination) { throw "Output already exists: $destination" }

function Invoke-Checked($Exe, $Arguments) {
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe failed (exit $LASTEXITCODE)." }
}

Push-Location $root
try {
    $hostInfo = (Invoke-Checked rustc @('-vV')) | Where-Object { $_ -like 'host: *' }
    $hostTarget = $hostInfo -replace '^host: ', ''
    if ($hostTarget -notmatch '^x86_64-pc-windows-(gnu|msvc)$') { throw 'Use a Windows x64 Rust toolchain.' }
    $metadata = (Invoke-Checked cargo @('metadata', '--locked', '--format-version', '1', '--filter-platform', $hostTarget)) | ConvertFrom-Json
    $desktop = $metadata.packages | Where-Object { $_.name -eq 'gmfn-desktop' }
    if ($desktop.version -cne $version) { throw 'Version mismatch between Cargo.toml and tauri.conf.json.' }
    $loader = $metadata.packages | Where-Object { $_.name -eq 'webview2-com-sys' }
    $dll = Join-Path (Split-Path -Parent $loader.manifest_path) 'x64\WebView2Loader.dll'

    Push-Location (Join-Path $root 'ui')
    try {
        if (-not (Test-Path -LiteralPath 'node_modules\.bin\vite.cmd')) {
            Invoke-Checked npm.cmd @('ci')
        }
        Invoke-Checked npm.cmd @('run', 'build')
    } finally { Pop-Location }
    Invoke-Checked cargo @('build', '--locked', '--release', '-p', 'gmfn-desktop', '-p', 'gmfn-updater', '--bins')
    $releaseBuild = Join-Path $metadata.target_directory 'release'

    New-Item -ItemType Directory -Path $OutputRoot -Force | Out-Null
    $staging = Join-Path $OutputRoot ('.prepare-' + [Guid]::NewGuid().ToString('N'))
    $assets = Join-Path $staging 'release'
    $sources = Join-Path $staging 'source'
    New-Item -ItemType Directory -Path $assets, $sources | Out-Null
    try {
        Copy-Item -LiteralPath (Join-Path $releaseBuild 'gmfn-desktop.exe'), $dll -Destination $assets
        Copy-Item -LiteralPath (Join-Path $releaseBuild 'gmfn-updater.exe') -Destination (Join-Path $assets 'GMFN-Launcher.exe')
        Invoke-Checked node @('scripts/sign-update.mjs', $version, $assets, $SigningKey)

        if (-not $WebViewBootstrapper) {
            $WebViewBootstrapper = Join-Path $staging 'MicrosoftEdgeWebview2Setup.exe'
            Invoke-WebRequest -UseBasicParsing -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $WebViewBootstrapper
        }
        $WebViewBootstrapper = (Resolve-Path -LiteralPath $WebViewBootstrapper).Path
        $signature = Get-AuthenticodeSignature -FilePath $WebViewBootstrapper
        if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(^|, )CN=Microsoft Corporation(,|$)') {
            throw 'The WebView2 bootstrapper must be signed by Microsoft.'
        }
        $setup = Join-Path $assets 'GMFN-Launcher-Setup.exe'
        Invoke-Checked $nsis @('/V2', '/INPUTCHARSET', 'UTF8', "/DVERSION=$version", "/DASSETS=$assets",
            "/DOUTPUT=$setup", "/DICON=$(Join-Path $root 'ui\src-tauri\icons\icon.ico')",
            "/DWEBVIEW_BOOTSTRAPPER=$WebViewBootstrapper", (Join-Path $root 'installer\gmfn.nsi'))
        if (-not (Test-Path -LiteralPath $setup)) { throw 'NSIS did not create the installer.' }
        $embeddedBootstrapper = Join-Path $staging 'MicrosoftEdgeWebview2Setup.exe'
        if (Test-Path -LiteralPath $embeddedBootstrapper) { Remove-Item -LiteralPath $embeddedBootstrapper }

        Copy-Item -LiteralPath '.gitignore', 'AGENTS.md', 'Cargo.toml', 'Cargo.lock' -Destination $sources
        Get-ChildItem -File -Filter '*.bbmodel' | Copy-Item -Destination $sources
        foreach ($directory in '.cargo', 'assets', 'demo', 'installer', 'scripts', 'src', 'tests', 'ui', 'updater') {
            & robocopy.exe (Join-Path $root $directory) (Join-Path $sources $directory) /E /XJ /R:0 /W:0 `
                /XD .git target beta github-upload node_modules dist gen /XF *.pem *.key *.pfx .env .env.* /NP /NJH /NJS /NDL /NFL
            if ($LASTEXITCODE -ge 8) { throw "Could not export $directory (Robocopy exit $LASTEXITCODE)." }
        }
        Copy-Item -LiteralPath 'scripts\PUBLISH.md' -Destination (Join-Path $OutputRoot 'README.md') -Force
        Move-Item -LiteralPath $staging -Destination $destination
        Write-Output "Release and source: $destination"
    } finally {
        if (Test-Path -LiteralPath $staging) { Remove-Item -LiteralPath $staging -Recurse -Force }
    }
} finally { Pop-Location }
