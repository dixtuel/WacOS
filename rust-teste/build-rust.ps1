# Build da versão em Rust do WacOS, separada da do C++ (não usa nem mexe no build.cmd, no tools\publicar.ps1 nem em
# bin\). Saída: rust-teste\dist\WacOS-Rust\bin com os mesmos nomes de arquivo do C++, pronta para o instalar-rust.ps1.
#   powershell -File rust-teste\build-rust.ps1 [-SemRecursos] [-Debug]
# Passos: 1) ícones e VERSIONINFO pelo mesmo tools\recursos.ps1 do C++, mas numa pasta própria (target\res), e o rc
# do Windows SDK; 2) cargo build --release (64 bits) com WACOS_RES apontando para lá; 3) a WacOSWindow32.dll (alvo
# i686); 4) copia para dist.
# -Unica (01/12/2026, o usuário decidiu publicar só o Rust): compila como a edição única (comum::edicao::UNICA:
# Programs\WacOS, tarefa "WacOS", atualiza pelo GitHub), numa pasta de compilação à parte (target-unica, para não
# misturar com o beta), saída em dist\WacOS-Unica\bin, sem o WacOSTroca. O tools\publicar.ps1 -SoRust empacota daqui.
param([switch]$SemRecursos, [switch]$Debug, [switch]$Zip, [string]$Versao, [switch]$Unica,
    [string]$BuildRoot, [string]$PackageDir, [string]$SdkRoot)
$ErrorActionPreference = 'Stop'
$aqui = $PSScriptRoot
$repo = Split-Path $aqui -Parent
$alvoBuild = if ($BuildRoot) { [IO.Path]::GetFullPath($BuildRoot) } else { $aqui }
$res = Join-Path $alvoBuild $(if ($BuildRoot) { 'res' } else { 'target\res' })
$dist = if ($PackageDir) { [IO.Path]::GetFullPath($PackageDir) } else { Join-Path $aqui $(if ($Unica) { 'dist\WacOS-Unica' } else { 'dist\WacOS-Rust' }) }
$tgt = Join-Path $alvoBuild $(if ($Unica) { 'target-unica' } else { 'target' })
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
# os caminhos do código (C:\Users\<conta>\...) ficam dentro dos .exe nas mensagens de pânico: trocados por um
# genérico, o nome da conta do Windows não vai no pacote (o tools\empacotar.ps1 recusa o pacote se achar)
# +crt-static: o runtime do Visual C++ (VCRUNTIME140.dll) vai dentro de cada .exe/.dll; num Windows recém-formatado,
# sem o Visual C++ Redistributable, nem o instalador abria. (O UCRT, api-ms-win-crt-*, já vem no Windows 10/11.)
# CARGO_ENCODED_RUSTFLAGS (separados por 0x1F): no RUSTFLAGS o cargo separa por espaço, e uma conta com espaço no nome
# (C:\Users\Nome Sobrenome) partia o --remap-path-prefix ao meio e o build nem começava
Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$($env:USERPROFILE)=C:\Users\user", '-C', 'target-feature=+crt-static') -join [char]0x1F
if ($Unica) { $env:WACOS_EDICAO_UNICA = '1'; $env:CARGO_TARGET_DIR = $tgt }
else { Remove-Item Env:WACOS_EDICAO_UNICA -ErrorAction SilentlyContinue; Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue }

if (-not $SemRecursos) {
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $repo 'tools\recursos.ps1') -Out $res | Out-Null
    # o rc.exe mais novo do Windows SDK
    $rcBase = if ($SdkRoot) { Join-Path ([IO.Path]::GetFullPath($SdkRoot)) 'bin' } else { "${env:ProgramFiles(x86)}\Windows Kits\10\bin" }
    $rc = Get-ChildItem (Join-Path $rcBase '*\x64\rc.exe') -ErrorAction SilentlyContinue |
        Sort-Object { [version]($_.Directory.Parent.Name) } -ErrorAction SilentlyContinue | Select-Object -Last 1
    if (-not $rc) { throw 'rc.exe do Windows SDK não encontrado (informe -SdkRoot com o SDK do Windows 10/11)' }
    $inc = if ($SdkRoot) { Join-Path ([IO.Path]::GetFullPath($SdkRoot)) 'Include' } else { Join-Path (Split-Path (Split-Path (Split-Path $rc.FullName))) '..\Include' }
    $ver = $rc.Directory.Parent.Name
    $incs = @("$inc\$ver\um", "$inc\$ver\shared") | Where-Object { Test-Path $_ }
    Push-Location $res
    try {
        foreach ($f in Get-ChildItem *.rc) {
            # Pass include arguments without embedding quote characters. PowerShell handles
            # native argument quoting; literal quotes here make rc.exe treat the path as
            # part of the include directory and fail to find SDK headers.
            $rcArgs = @('/nologo') + ($incs | ForEach-Object { "/i$_" }) + @("/fo$($f.BaseName).res", $f.Name)
            & $rc.FullName @rcArgs | Out-Null
            if ($LASTEXITCODE) { throw "rc falhou em $($f.Name)" }
        }
    } finally { Pop-Location }
    $env:WACOS_RES = $res
    Write-Host "recursos: $((Get-ChildItem $res -Filter *.res).Count) .res em $res"
} else { Remove-Item Env:WACOS_RES -ErrorAction SilentlyContinue }

Push-Location $aqui
try {
    $perfil = @()
    if (-not $Debug) { $perfil += '--release' }
    & cargo build @perfil --workspace
    if ($LASTEXITCODE) { throw 'cargo build (64 bits) falhou' }
    # as DLLs que entram nos programas dos outros: perfil dll (panic = "unwind", o pânico não derruba o programa)
    $pdll = if ($Debug) { @() } else { @('--profile', 'dll') }
    & cargo build @pdll -p wacos-janelas -p wacos-dialogo
    if ($LASTEXITCODE) { throw 'cargo build das DLLs (64 bits) falhou' }
    & cargo build @pdll --target i686-pc-windows-msvc -p wacos-janelas -p wacos-dialogo
    if ($LASTEXITCODE) { throw 'cargo build da WacOSWindow32.dll falhou' }
} finally { Pop-Location }

$sai = if ($Debug) { 'debug' } else { 'release' }
$sdll = if ($Debug) { 'debug' } else { 'dll' }
$t64 = Join-Path $tgt $sai
$d64 = Join-Path $tgt $sdll
$t32 = Join-Path $tgt "i686-pc-windows-msvc\$sdll"
$bin = Join-Path $dist 'bin'
New-Item -ItemType Directory -Force $bin | Out-Null
# fora da release (-Unica): o WacOSTroca (não há outra edição para trocar) e os apps que ainda não estão prontos.
# O Safari (07/12/2026, decisão do usuário) fica fora até ficar pronto; para voltar, tire-o de $foraDaRelease.
$foraDaRelease = @('WacOSTroca.exe', 'WacOSSafari.exe', 'WacOSKitGallery.exe')
Get-ChildItem $t64 -Filter 'WacOS*.exe' | Where-Object { -not ($Unica -and $foraDaRelease -contains $_.Name) } | Copy-Item -Destination $bin -Force
if ($Unica) { foreach ($n in $foraDaRelease) { Remove-Item (Join-Path $bin $n) -Force -ErrorAction SilentlyContinue } }
Copy-Item (Join-Path $d64 'WacOSWindow.dll') $bin -Force
Copy-Item (Join-Path $d64 'DialogoMac.dll') $bin -Force
Copy-Item (Join-Path $t32 'WacOSWindow.dll') (Join-Path $bin 'WacOSWindow32.dll') -Force
# o Abrir/Salvar do Mac nos programas de 32 bits (WOW6432Node), como a DialogoMac32.dll do C++
Copy-Item (Join-Path $t32 'DialogoMac.dll') (Join-Path $bin 'DialogoMac32.dll') -Force
# ferramentas de teste à parte (não vão para a instalação)
$ferr = Join-Path $dist 'ferramentas'
New-Item -ItemType Directory -Force $ferr | Out-Null
foreach ($n in 'DialogoTeste', 'BandejaTeste', 'MenuTeste', 'perfil', 'svg2png') { Copy-Item (Join-Path $t64 "$n.exe") $ferr -Force }
# a carregadora do gancho fica a do C++ (determinística, ver memória dll-janelas-build): só é copiada se existir
# (num worktree o bin\ fica só no checkout principal: procura nele também)
$principal = Split-Path (git -C $repo rev-parse --path-format=absolute --git-common-dir) -Parent
foreach ($g in 'WacOSGancho.dll', 'WacOSGancho32.dll') {
    $c = @("$repo\bin\$g", "$principal\bin\$g") | Where-Object { Test-Path $_ } | Select-Object -First 1
    if ($c) { Copy-Item $c $bin -Force } else { Write-Warning "sem $g do C++ (rode build.cmd janelas no repositório principal)" }
}
# o pacote como o do C++ (o WacOSSetup ao lado de bin\ instala daqui para %LOCALAPPDATA%\Programs\WacOS-Rust):
# icones\: o repositório não tem tudo (leopard\ e goldengate\ saem do pacote montado no PC), então a base é o
# icones\ da instalação do C++, e o do repositório por cima; sons\ e o cursor também vêm da instalação do C++
# (como no tools\empacotar.ps1). Tudo só lido.
Copy-Item (Join-Path $bin 'WacOSSetup.exe') $dist -Force
$cpp = Join-Path $env:LOCALAPPDATA 'Programs\WacOS'
foreach ($d in @(@("$cpp\icones", 'icones'), @("$repo\icones", 'icones'), @("$principal\icones", 'icones'), @("$cpp\sons", 'sons'), @("$cpp\cursor\Leopard", 'cursor-leopard\Leopard'))) {
    $alvo = Join-Path $dist $d[1]
    if (Test-Path $d[0]) {
        New-Item -ItemType Directory -Force $alvo | Out-Null
        robocopy $d[0] $alvo /E /XO /R:1 /W:1 /NFL /NDL /NJH /NJS /NP | Out-Null
    }
}
# Limpeza: cada mudança de feature do crate windows gera uma cópia nova (~600 MB) em <perfil>\build\windows\<hash>
# e o cargo nunca apaga as velhas (35 cópias = 16 GB em 09/12). Fica só com as 2 mais recentes de cada perfil.
foreach ($w in @(Get-ChildItem $tgt -Directory -ErrorAction SilentlyContinue | ForEach-Object { Join-Path $_.FullName 'build\windows' } | Where-Object { Test-Path $_ })) {
    Get-ChildItem $w -Directory | Sort-Object LastWriteTime -Descending | Select-Object -Skip 2 | ForEach-Object {
        Remove-Item -Recurse -Force $_.FullName -ErrorAction SilentlyContinue
    }
}
$sha = (git -C $repo rev-parse --short HEAD).Trim()
# bin\versao.txt como o do publicar.ps1 (versão, commit, data); a versão diz que é a edição em Rust
# -Versao build-N (a release em que o zip vai): o Ajustes da edição em Rust compara com a mais nova do GitHub (issue #326)
$ver = if ($Versao) { $Versao } else { "rust-$sha" }
Set-Content -Encoding utf8 (Join-Path $bin 'versao.txt') @($ver, $sha, (Get-Date -Format 'yyyy-MM-dd HH:mm'))
# -Zip: o pacote como asset da release (WacOS-Rust.zip, o que o WacOSTroca --instalar baixa); as ferramentas de teste ficam de fora
if ($Zip) {
    $z = Join-Path (Split-Path $dist -Parent) 'WacOS-Rust.zip'
    Remove-Item $z -ErrorAction SilentlyContinue
    & tar.exe -a -c -f $z --exclude ferramentas -C $dist .
    Write-Host "zip: $z ($([math]::Round((Get-Item $z).Length / 1MB)) MB)"
}
Write-Host "pronto: $dist"
