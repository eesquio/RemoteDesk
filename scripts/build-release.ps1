# Gera os arquivos de distribuição em dist\release:
#   RemoteDesk-Setup.exe, RemoteDesk-Portable.zip, RemoteDesk.apk, SHA256SUMS.txt
#
# Requisitos: ver docs\desenvolvimento.md (flutter no PATH ou em $env:FLUTTER_HOME).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$app = Join-Path $root 'apps\remotedesk'
$out = Join-Path $root 'dist\release'
$stage = Join-Path $root 'dist\stage'

# Programas externos escrevem avisos em stderr; o que vale é o código de saída.
function Run([string]$what, [scriptblock]$command) {
    $ErrorActionPreference = 'Continue'
    & $command
    if ($LASTEXITCODE -ne 0) { throw "Falhou: $what (código $LASTEXITCODE)" }
}

if ($env:FLUTTER_HOME) { $env:PATH = "$env:FLUTTER_HOME\bin;$env:PATH" }
$flutter = (Get-Command flutter -ErrorAction Stop).Source

$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version = "([^"]+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value

# Não gravar caminhos da máquina de build (nome de usuário) nos binários.
$sep = [char]0x1f
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "--remap-path-prefix=$env:USERPROFILE=~",
    "--remap-path-prefix=$root=remotedesk"
) -join $sep

foreach ($d in $out, $stage) {
    if (Test-Path $d) { Remove-Item $d -Recurse -Force }
    New-Item -ItemType Directory -Force $d | Out-Null
}

Push-Location $app
try {
    Run 'app Windows' { & $flutter build windows --release "--split-debug-info=$root\dist\symbols\windows" }
    Run 'APK' { & $flutter build apk --release "--split-debug-info=$root\dist\symbols\android" }
}
finally { Pop-Location }

# Pasta do aplicativo Windows (usada pelo portátil e pelo instalador).
$appDir = Join-Path $stage 'RemoteDesk'
New-Item -ItemType Directory -Force $appDir | Out-Null
Copy-Item "$app\build\windows\x64\runner\Release\*" $appDir -Recurse

# Runtime do Visual C++ (redistribuível junto ao aplicativo).
$installs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -all -products * -property installationPath
$crt = $installs | ForEach-Object { Get-Item "$_\VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT" -ErrorAction SilentlyContinue } |
    Sort-Object Name, FullName | Select-Object -Last 1
if (-not $crt) { throw 'Runtime redistribuível do Visual C++ não encontrado.' }
foreach ($dll in 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') {
    Copy-Item (Join-Path $crt.FullName $dll) $appDir
}

Copy-Item (Join-Path $root 'LICENSE') (Join-Path $appDir 'LICENSE.txt')
Run 'licenças' { & node (Join-Path $root 'scripts\gen-licenses.mjs') (Join-Path $appDir 'LICENCAS-DE-TERCEIROS.txt') }

# Portátil
$portable = Join-Path $stage 'portable\RemoteDesk'
New-Item -ItemType Directory -Force $portable | Out-Null
Copy-Item "$appDir\*" $portable -Recurse
Copy-Item (Join-Path $root 'scripts\LEIA-ME-PORTATIL.txt') (Join-Path $portable 'LEIA-ME.txt')
Compress-Archive -Path $portable -DestinationPath (Join-Path $out 'RemoteDesk-Portable.zip')

# Instalador
$iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
Run 'instalador' { & $iscc /Qp "/DAppVersion=$version" "/DSourceDir=$appDir" "/O$out" (Join-Path $root 'installer\RemoteDesk.iss') }

Copy-Item "$app\build\app\outputs\flutter-apk\app-release.apk" (Join-Path $out 'RemoteDesk.apk')

$sums = Get-ChildItem $out -File | Sort-Object Name | ForEach-Object {
    "{0}  {1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name
}
# Quebra de linha LF: é o formato que o sha256sum entende.
[IO.File]::WriteAllText((Join-Path $out 'SHA256SUMS.txt'), (($sums -join "`n") + "`n"))

"Versão $version gerada em $out"
Get-ChildItem $out | Select-Object Name, @{n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } }
