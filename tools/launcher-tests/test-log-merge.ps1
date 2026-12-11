param([Parameter(Mandatory=$true)][string]$Helper)
$ErrorActionPreference = 'Stop'
. $Helper
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('larp-log-merge-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $testRoot
$log = Join-Path $testRoot 'play [test].log'
$err = "$log.err"
$utf8 = New-Object Text.UTF8Encoding($false)
$errorText = "stderr " + [char]0x4e2d + [char]0x6587 + "`n"
try {
    [IO.File]::WriteAllText($log, "stdout`n", $utf8)
    [IO.File]::WriteAllText($err, $errorText, $utf8)
    $held = [IO.File]::Open($log, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::Read)
    try {
        if (Complete-LarpLog -LogPath $log -ErrorPath $err -Attempts 2 -DelayMilliseconds 0 -WarningAction SilentlyContinue) {
            throw 'merge must refuse a locked destination'
        }
        if (-not (Test-Path -LiteralPath $err)) { throw 'stderr must survive a failed merge' }
    } finally { $held.Dispose() }
    if (-not (Complete-LarpLog -LogPath $log -ErrorPath $err)) { throw 'merge must succeed after the lock is released' }
    if ([IO.File]::ReadAllText($log) -ne ("stdout`n" + $errorText)) { throw 'merged UTF-8 content differs' }
    if (Test-Path -LiteralPath $err) { throw 'merged stderr should be removed' }
    if (-not (Complete-LarpLog -LogPath $log -ErrorPath $err)) { throw 'an already merged log is a no-op' }
    [IO.File]::WriteAllBytes($err, [byte[]]@())
    if (-not (Complete-LarpLog -LogPath $log -ErrorPath $err)) { throw 'empty stderr should merge' }
    Write-Output 'Log merge tests passed: locked file retention, retry after release, UTF-8, literal paths, empty/missing stderr'
} finally {
    $absolute = [IO.Path]::GetFullPath($testRoot)
    $parent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
    if ($absolute.StartsWith($parent, [StringComparison]::OrdinalIgnoreCase) -and
        (Split-Path -Leaf $absolute).StartsWith('larp-log-merge-')) {
        Remove-Item -LiteralPath $absolute -Recurse -Force
    }
}
