# Windows-Release: Installer bauen, außerhalb von target ablegen, Kopie prüfen, Commit taggen.
# Aufruf aus dem Repo-Stamm (PowerShell, nicht Git Bash: OpenSSL braucht Strawberry Perl):
#   powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1
#
# Vorher die Version in apps/desktop/src-tauri/tauri.conf.json (und Cargo.toml) hochsetzen und
# committen. Das Skript überschreibt weder einen abgelegten Installer noch einen Tag und pusht nichts.
param(
    [string]$Ablage = 'D:\Sicherungen\NoKuS-Installer'
)
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot -Parent
$tauri = Join-Path $root 'apps\desktop\src-tauri'
$version = (Get-Content (Join-Path $tauri 'tauri.conf.json') -Raw -Encoding UTF8 | ConvertFrom-Json).version
$tag = "v$version"
$name = "NoKuS_${version}_x64-setup.exe"
$installer = Join-Path $tauri "target\release\bundle\nsis\$name"
$kopie = Join-Path $Ablage $name

# Alles vor dem langen Build prüfen: Der Tag muss genau den gebauten Stand bezeichnen
$offen = git -C $root status --porcelain
if ($LASTEXITCODE -ne 0) { throw 'git status ist fehlgeschlagen.' }
if ($offen) { throw 'Es gibt nicht committete Änderungen. Erst committen, dann den Release bauen.' }
if (git -C $root tag -l $tag) { throw "Den Tag $tag gibt es schon. Erst die Version hochsetzen und committen." }
if (Test-Path $kopie) { throw "$kopie gibt es schon. Erst die Version hochsetzen und committen." }
$commit = git -C $root rev-parse HEAD

Write-Host "Baue NoKuS $version aus $($commit.Substring(0, 7)) ..."
$beginn = Get-Date
Push-Location $tauri
try {
    cargo tauri build
    if ($LASTEXITCODE -ne 0) { throw "Der Build ist fehlgeschlagen (Exit $LASTEXITCODE)." }
} finally {
    Pop-Location
}
if (-not (Test-Path $installer) -or (Get-Item $installer).LastWriteTime -lt $beginn) {
    throw "Der Build hat keinen neuen Installer erzeugt: $installer"
}
if ((git -C $root rev-parse HEAD) -ne $commit -or (git -C $root status --porcelain)) {
    throw 'Der Arbeitsstand hat sich während des Builds geändert. Nichts abgelegt, kein Tag gesetzt.'
}

New-Item -ItemType Directory -Force $Ablage | Out-Null
Copy-Item $installer $kopie
$hash = (Get-FileHash $installer -Algorithm SHA256).Hash
if ((Get-FileHash $kopie -Algorithm SHA256).Hash -ne $hash) {
    throw "Die Kopie weicht vom Original ab: $kopie. Kein Tag gesetzt."
}

git -C $root tag -a $tag $commit -m "NoKuS $version"
if ($LASTEXITCODE -ne 0) { throw "Der Installer liegt in $kopie, aber der Tag $tag ließ sich nicht setzen." }

Write-Host "Abgelegt: $kopie"
Write-Host "SHA-256:  $hash"
Write-Host "Tag:      $tag -> $($commit.Substring(0, 7)) (nur lokal)"
Write-Host "Online stellen: git push origin $tag"
