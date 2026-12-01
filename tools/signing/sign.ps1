# Signs the release binaries with Azure Artifact Signing (account and profile in metadata.json).
#
# Needs: `az login` as a user with the "Artifact Signing Certificate Profile Signer" role, the
# Windows SDK (signtool.exe) and the Artifact Signing client tools (Azure.CodeSigning.Dlib.dll).
#
#   cargo build --release
#   tools\signing\sign.ps1                      # signs treecraft.exe and treecraft-cli.exe
#   tools\signing\sign.ps1 path\to\other.exe    # signs the given files instead
param([string[]]$Files)

$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot\..\.."

if (-not $Files) {
    $Files = 'treecraft.exe', 'treecraft-cli.exe' |
        ForEach-Object { Join-Path $root "target\release\$_" } |
        Where-Object { Test-Path $_ }
}
if (-not $Files) { throw 'Nothing to sign. Run cargo build --release first.' }

$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
if (-not $signtool) { throw 'signtool.exe not found. Install the Windows SDK.' }

$dlib = 'MicrosoftArtifactSigningClientTools', 'MicrosoftTrustedSigningClientTools' |
    ForEach-Object { Join-Path $env:LOCALAPPDATA "Microsoft\$_\Azure.CodeSigning.Dlib.dll" } |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $dlib) {
    throw 'Azure.CodeSigning.Dlib.dll not found. Run: winget install Microsoft.Azure.ArtifactSigningClientTools'
}

& $signtool.FullName sign /v /fd SHA256 /td SHA256 /tr 'http://timestamp.acs.microsoft.com' `
    /dlib $dlib /dmdf (Join-Path $PSScriptRoot 'metadata.json') @Files
if ($LASTEXITCODE -ne 0) { throw "signtool failed with exit code $LASTEXITCODE" }
