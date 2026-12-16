# Updates WacOS (System Settings > General > Software Update).
# Since 05/12/2026 WacOS is published on two places, checked in this order:
#  1. GitHub: the latest release of github.com/renzyxreal/WacOS (releases API).
#  2. GitLab, only when GitHub can't be reached or has no release: atualizacao.json on the main branch of
#     gitlab.com/renzyx/WacOS (same shape as the GitHub releases API: tag_name, published_at, body and
#     assets[].browser_download_url/digest/size); the .zip itself lives on the downloads branch.
# GitLab issue #3: the old GitHub account (renzyxx) was suspended and is never used; each place may only point to a
# package of its own project, and a package without a SHA-256 is refused.
#  -Verificar -Saida <file>: only checks (System Settings calls it when the page opens) and writes one item per line:
#     atual=<installed version>  novo=<latest version>  data=<its date>  erro=<reason>  commit=<message> (what is missing)
#  without -Verificar: downloads the .zip, extracts it to a temp folder and runs its instalar.ps1 -Atualizar -Silencioso
#     (replaces only programs, icons, sounds and tools; settings stay)
param([switch]$Verificar, [string]$Saida = '', [string]$Bin = '')
$ErrorActionPreference = 'Stop'
# where to look, in order: name, list of the latest version, and the only place its package may come from
$fontes = @(
  @{ Nome = 'GitHub'; Manifesto = 'https://api.github.com/repos/renzyxreal/WacOS/releases/latest'; Origem = 'https://github.com/renzyxreal/WacOS/releases/download/' },
  @{ Nome = 'GitLab'; Manifesto = 'https://gitlab.com/renzyx/WacOS/-/raw/main/atualizacao.json'; Origem = 'https://gitlab.com/renzyx/WacOS/' }
)
if (-not $Bin) { $Bin = Join-Path $env:LOCALAPPDATA 'Programs\WacOS\bin' }
$out = New-Object System.Collections.Generic.List[string]

function Grava { if ($Saida) { Set-Content -Encoding utf8 $Saida $out } }
function Fim($msg, $espera = 4) { if ($Verificar) { Grava; exit }; Write-Host $msg; Start-Sleep $espera; exit }
function Erro($msg) { $out.Add("erro=$msg"); Fim $msg 8 }

if (-not $Verificar) { try { $host.UI.RawUI.WindowTitle = 'WacOS - Update' } catch { } }  # no console in the automatic background install
$atual = ''
$vf = Join-Path $Bin 'versao.txt'
if (Test-Path $vf) { $v = @(Get-Content $vf); if ($v.Count -ge 1) { $atual = $v[0].Trim() } }
$out.Add("atual=$atual")
if (-not $Verificar) { Write-Host "Installed WacOS: $(if ($atual) { $atual } else { 'unknown version' })" }

$h = @{ 'User-Agent' = 'WacOS-atualizador' }
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$rel = $null; $origem = ''; $falhas = @()
foreach ($f in $fontes) {
  if (-not $Verificar) { Write-Host "Looking for the latest version on $($f.Nome)..." }
  try {
    $r = Invoke-RestMethod -Headers $h -Uri $f.Manifesto -TimeoutSec 20
    if ($r -and $r.tag_name) { $rel = $r; $origem = $f.Origem; break }
    $falhas += "$($f.Nome): no release"
  } catch { $falhas += "$($f.Nome): $($_.Exception.Message)" }
}
if (-not $rel) { Erro "could not reach GitHub or GitLab ($($falhas -join '; '))" }
$novo = [string]$rel.tag_name
$out.Add("novo=$novo")
if ($rel.published_at) { try { $out.Add("data=$(([datetime]$rel.published_at).ToLocalTime().ToString('dd/MM/yyyy HH:mm'))") } catch { } }
function Get-WacOSBuild([string]$Tag) {
    [uint64]$number = 0
    if ($Tag.Trim() -cmatch '^build-([0-9]+)$' -and [uint64]::TryParse($Matches[1], [ref]$number)) {
        return $number
    }
}
$currentBuild = Get-WacOSBuild $atual
$nextBuild = Get-WacOSBuild $novo
if ($null -eq $currentBuild -or $null -eq $nextBuild) { Erro 'Could not compare WacOS build numbers.' }
if ($nextBuild -le $currentBuild) { Fim 'WacOS is up to date.' }

# what changes: the release notes
$msgs = @()
if ($rel.body) { $msgs = @(([string]$rel.body) -split "`n" | ForEach-Object { $_.Trim().TrimStart('-', '*', ' ') } | Where-Object { $_ }) }
foreach ($m in ($msgs | Select-Object -First 40)) { $out.Add("commit=$m") }
if ($Verificar) { Fim '' }

Write-Host "Latest version: $novo"
if ($msgs) { Write-Host 'What changes:'; $msgs | Select-Object -First 20 | ForEach-Object { Write-Host "  - $_" } }
function Get-WacOSPackage($Release) {
    $expected = "WacOS-$($Release.tag_name).zip"
    return $Release.assets | Where-Object { $_.name -eq $expected } | Select-Object -First 1
}
$asset = Get-WacOSPackage $rel
if (-not $asset) { throw "No WacOS package for $novo." }
$url = [string]$asset.browser_download_url
# only a package of the project itself, and only with its SHA-256 (GitLab issue #3: fail closed)
if (-not $url.StartsWith($origem, [StringComparison]::OrdinalIgnoreCase)) { Fim 'The package is not on the WacOS project. Nothing was installed.' 8 }
if (-not ([string]$asset.digest -match '^sha256:([0-9a-fA-F]{64})$')) { Fim 'The package has no SHA-256 to check. Nothing was installed.' 8 }
$sha = $Matches[1].ToUpper()
$tmp = Join-Path $env:TEMP ('wacos-atualizar-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force $tmp | Out-Null
$zip = Join-Path $tmp ([IO.Path]::GetFileName([string]$asset.name))
Write-Host "Downloading $($asset.name)$(if ($asset.size) { " ($([math]::Round($asset.size / 1MB)) MB)" })..."
$ProgressPreference = 'SilentlyContinue'  # the PowerShell progress bar makes downloads very slow
try {
    Invoke-WebRequest -UseBasicParsing -Headers $h -Uri $url -OutFile $zip -TimeoutSec 1200
    if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $sha) { throw 'The downloaded package failed SHA-256 verification.' }
    Write-Host 'SHA-256 checked.'
    Write-Host 'Extracting...'
    Expand-Archive $zip (Join-Path $tmp 'pacote') -Force
    $scripts = @(Get-ChildItem (Join-Path $tmp 'pacote') -Recurse -File -Filter instalar.ps1 | Where-Object {
        Test-Path -LiteralPath (Join-Path $_.DirectoryName 'bin\WacOSShell.exe')
    })
    if ($scripts.Count -ne 1) { throw 'Expected one WacOS installer beside bin.' }
    $script = $scripts[0]
    $version = Get-Content -LiteralPath (Join-Path $script.DirectoryName 'bin\versao.txt') -TotalCount 1
    if ($version.Trim() -cne $novo) { throw 'The package build does not match the release.' }
    Write-Host 'Installing WacOS...'
    & $script.FullName -Atualizar -Silencioso
    if ($LASTEXITCODE -ne 0) { throw "Installation failed ($LASTEXITCODE)." }
    if ((Get-Content -LiteralPath $vf -TotalCount 1).Trim() -cne $novo) {
        throw 'The installed build did not change as expected.'
    }
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
Fim "Done: WacOS $novo installed."
