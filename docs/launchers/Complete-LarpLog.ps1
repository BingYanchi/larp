# Dot-source from launch.ps1 after waiting for the title and saving its exit code.
function Complete-LarpLog {
    param(
        [Parameter(Mandatory=$true)][string]$LogPath,
        [Parameter(Mandatory=$true)][string]$ErrorPath,
        [ValidateRange(1,200)][int]$Attempts = 40,
        [ValidateRange(0,1000)][int]$DelayMilliseconds = 50
    )
    if (-not (Test-Path -LiteralPath $ErrorPath -PathType Leaf)) { return $true }
    $stream = $null
    for ($attempt = 0; $attempt -lt $Attempts; $attempt++) {
        try {
            # Start-Process's redirected streams can remain open briefly after
            # WaitForExit. Read stderr first and retry only before any append.
            $bytes = [IO.File]::ReadAllBytes($ErrorPath)
            $stream = [IO.File]::Open($LogPath, [IO.FileMode]::Append,
                [IO.FileAccess]::Write, [IO.FileShare]::ReadWrite)
            break
        } catch [IO.IOException] {
            if ($attempt + 1 -lt $Attempts -and $DelayMilliseconds) {
                Start-Sleep -Milliseconds $DelayMilliseconds
            }
        }
    }
    if ($null -eq $stream) {
        Write-Warning "Log merge could not open the files. Details are preserved in: $ErrorPath"
        return $false
    }
    try {
        # Byte copying keeps UTF-8 output intact, also in Windows PowerShell 5.1.
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Flush()
    } catch {
        Write-Warning "Log merge failed. Details are preserved in ${ErrorPath}: $($_.Exception.Message)"
        return $false
    } finally {
        $stream.Dispose()
    }
    try {
        Remove-Item -LiteralPath $ErrorPath -ErrorAction Stop
    } catch {
        Write-Warning "Logs were merged, but the stderr file is still in use: $ErrorPath"
    }
    return $true
}
