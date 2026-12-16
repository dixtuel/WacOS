# Atualiza os nomes automáticos já guardados pelo MyDockFinder depois de instalar os recursos localizados.
# Execute com o MyDockFinder fechado para que ele recarregue os arquivos e não sobrescreva a migração.
param(
    [Parameter(Mandatory)][string]$DockDirectory,
    [Parameter(Mandatory)][string]$BinDirectory
)
$ErrorActionPreference = 'Stop'
$DockDirectory = (Resolve-Path -LiteralPath $DockDirectory).Path
$BinDirectory = (Resolve-Path -LiteralPath $BinDirectory).Path
$running = Get-Process -Name Dock_64, MyDock -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -and [IO.Path]::GetDirectoryName($_.Path) -eq $DockDirectory }
if ($running) { throw 'Feche o MyDockFinder antes de atualizar os nomes guardados.' }

# A lista do Shell inclui todos os apps públicos, inclusive os que ainda não foram fixados.
# Auxiliares e executáveis antigos na pasta bin não viram atalhos do Launchpad.
$names = @{}
$automaticLabels = @{}
$exeAliases = @{}
$appSource = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '..\rust-teste\shell\src\apps.rs'))
foreach ($app in [regex]::Matches($appSource, '\("(wacos[^"\r\n]+\.exe)", "([^"\r\n]+)", "([^"\r\n]+)"\)')) {
    $exe = Join-Path $BinDirectory $app.Groups[1].Value
    if (!(Test-Path -LiteralPath $exe)) { continue }
    $stem = [IO.Path]::GetFileNameWithoutExtension($exe)
    $description = [Diagnostics.FileVersionInfo]::GetVersionInfo($exe).FileDescription
    if (!$description -or $description -ieq $stem) { throw "Instale os recursos localizados antes de migrar $exe" }
    $names[$stem] = $description
    $exeAliases[($description + '.exe')] = $exe
    $automaticLabels[$stem] = @($stem, "$stem.exe", $app.Groups[2].Value, $app.Groups[3].Value, $description)
}

function Resolve-AppTarget([string]$Path) {
    if (Test-Path -LiteralPath $Path) { return $Path }
    $parent = [IO.Path]::GetDirectoryName($Path)
    $alias = [IO.Path]::GetFileName($Path)
    if ($parent -ieq $BinDirectory -and $exeAliases.ContainsKey($alias)) { return $exeAliases[$alias] }
    return $Path
}

function Save-Names([string]$Path, [string]$Before, [string]$After) {
    if ($Before -ceq $After) { return }
    # File.Replace mantém uma cópia exata e troca o arquivo inteiro numa operação.
    $temporary = "$Path.$([guid]::NewGuid().ToString('N')).tmp"
    $backup = "$Path.wacos-$([guid]::NewGuid().ToString('N')).bak"
    $bytes = [IO.File]::ReadAllBytes($Path)
    $encoding = [Text.UTF8Encoding]::new($false)
    if ($bytes.Length -ge 2 -and $bytes[0] -eq 0xff -and $bytes[1] -eq 0xfe) {
        $encoding = [Text.UnicodeEncoding]::new($false, $true)
    } elseif ($bytes.Length -ge 2 -and $bytes[0] -eq 0xfe -and $bytes[1] -eq 0xff) {
        $encoding = [Text.UnicodeEncoding]::new($true, $true)
    } elseif ($bytes.Length -ge 3 -and $bytes[0] -eq 0xef -and $bytes[1] -eq 0xbb -and $bytes[2] -eq 0xbf) {
        $encoding = [Text.UTF8Encoding]::new($true)
    }
    try {
        [IO.File]::WriteAllText($temporary, $After, $encoding)
        [IO.File]::Replace($temporary, $Path, $backup)
        Write-Host "Nomes atualizados em $Path"
    } finally {
        if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary }
    }
}

$renames = @()
$pinned = Join-Path $DockDirectory 'launchpad\Pinned'
New-Item -ItemType Directory -Force -Path $pinned | Out-Null
$links = New-Object -ComObject WScript.Shell
$shortcuts = @{}
foreach ($stem in $names.Keys) {
    $target = Join-Path $BinDirectory ($stem + '.exe')
    $localized = Join-Path $pinned ($names[$stem] + '.lnk')
    if (Test-Path -LiteralPath $localized) {
        $existing = $links.CreateShortcut($localized)
        $existingTarget = Resolve-AppTarget $existing.TargetPath
        if ($existingTarget -ine $target) {
            throw "O atalho $localized já pertence a outro programa."
        }
        if ($existing.TargetPath -ine $target) {
            $existing.TargetPath = $target
            $existing.WorkingDirectory = $BinDirectory
            $existing.Save()
        }
    }
}
Get-ChildItem -LiteralPath $pinned -Filter '*.lnk' | ForEach-Object {
    $shortcut = $links.CreateShortcut($_.FullName)
    $target = Resolve-AppTarget $shortcut.TargetPath
    $stem = [IO.Path]::GetFileNameWithoutExtension($target)
    if (!$names.ContainsKey($stem) -or $target -ine (Join-Path $BinDirectory ($stem + '.exe'))) { return }
    if ($automaticLabels[$stem] -inotcontains $_.BaseName) { return }
    $localized = Join-Path $pinned ($names[$stem] + '.lnk')
    if ($_.FullName -ieq $localized) { return }
    if (!(Test-Path -LiteralPath $localized)) { Copy-Item -LiteralPath $_.FullName -Destination $localized }
    $renames += [pscustomobject]@{ Before = $_.FullName; After = $localized }
}
foreach ($stem in $names.Keys) {
    $localized = Join-Path $pinned ($names[$stem] + '.lnk')
    if (!(Test-Path -LiteralPath $localized)) {
        $shortcut = $links.CreateShortcut($localized)
        $shortcut.TargetPath = Join-Path $BinDirectory ($stem + '.exe')
        $shortcut.WorkingDirectory = $BinDirectory
        $shortcut.IconLocation = $shortcut.TargetPath + ',0'
        $shortcut.Description = $names[$stem]
        $shortcut.Save()
        Write-Host "Atalho criado $localized"
    }
    $shortcuts[$stem] = $localized
}
foreach ($cache in @(Get-ChildItem -LiteralPath $DockDirectory -Filter 'padconfig*.xml') + @(Get-Item -LiteralPath (Join-Path $DockDirectory 'ico.ini') -ErrorAction SilentlyContinue)) {
    $before = [IO.File]::ReadAllText($cache.FullName)
    $after = $before
    foreach ($rename in $renames) {
        $after = [regex]::Replace($after, [regex]::Escape($rename.Before), [Text.RegularExpressions.MatchEvaluator]{ param($m) $rename.After }, [Text.RegularExpressions.RegexOptions]::IgnoreCase)
    }
    Save-Names $cache.FullName $before $after
}
if ($renames.Count -gt 0) {
    $originals = Join-Path $DockDirectory ('wacos-shortcuts-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $originals | Out-Null
    foreach ($rename in $renames) {
        Move-Item -LiteralPath $rename.Before -Destination $originals
        Write-Host "Atalho localizado $($rename.After)"
    }
}

$ini = Join-Path $DockDirectory 'ico.ini'
if (Test-Path -LiteralPath $ini) {
    $before = [IO.File]::ReadAllText($ini)
    $after = [regex]::Replace($before, '(?ms)^\[ico\d+\]\r?\n.*?(?=^\[|\z)', {
        param($section)
        $exe = [regex]::Match($section.Value, '(?mi)^appname=(WacOS[^\r\n]+)\.exe\r?$')
        if (!$exe.Success) { return $section.Value }
        $stem = $exe.Groups[1].Value
        if (!$names.ContainsKey($stem)) { return $section.Value }
        $tag = [regex]::Match($section.Value, '(?mi)^tag=([^\r\n]*)')
        $realPath = [regex]::Match($section.Value, '(?mi)^realpath=([^\r\n]+)')
        if (!$realPath.Success) { $realPath = [regex]::Match($section.Value, '(?mi)^filepath=([^\r\n]+)') }
        if (!$realPath.Success -or (Resolve-AppTarget $realPath.Groups[1].Value) -ine (Join-Path $BinDirectory ($stem + '.exe'))) { return $section.Value }
        if (!$tag.Success -or $automaticLabels[$stem] -inotcontains $tag.Groups[1].Value) { return $section.Value }
        return $section.Value.Remove($tag.Groups[1].Index, $tag.Groups[1].Length).Insert($tag.Groups[1].Index, $names[$stem])
    })
    Save-Names $ini $before $after
}

Get-ChildItem -LiteralPath $DockDirectory -Filter 'padconfig*.xml' | ForEach-Object {
    $before = [IO.File]::ReadAllText($_.FullName)
    # Preserva integralmente a estrutura e a formatação usadas pelo leitor do MyDockFinder.
    $after = [regex]::Replace($before, '(<ico\d+\b[^>]*\bpath="([^"]+)"[^>]*>)([^<]*)(</ico\d+>)', {
        param($entry)
        $path = [Net.WebUtility]::HtmlDecode($entry.Groups[2].Value)
        $target = $path
        if ([IO.Path]::GetExtension($path) -ieq '.lnk' -and (Test-Path -LiteralPath $path)) {
            $target = $links.CreateShortcut($path).TargetPath
        }
        $target = Resolve-AppTarget $target
        $stem = [IO.Path]::GetFileNameWithoutExtension($target)
        $label = [Net.WebUtility]::HtmlDecode($entry.Groups[3].Value)
        if (!$names.ContainsKey($stem) -or (Resolve-AppTarget $target) -ine (Join-Path $BinDirectory ($stem + '.exe'))) { return $entry.Value }
        if ($automaticLabels[$stem] -inotcontains $label) { return $entry.Value }
        $opening = $entry.Groups[1].Value.Replace($entry.Groups[2].Value, [Security.SecurityElement]::Escape($shortcuts[$stem]))
        return $opening + [Security.SecurityElement]::Escape($names[$stem]) + $entry.Groups[4].Value
    })
    Save-Names $_.FullName $before $after
}
