param([switch]$Remove)
$ErrorActionPreference = 'Stop'
if (![Environment]::Is64BitProcess) { throw 'Use 64-bit PowerShell.' }
$id = '{DAE6571C-2526-46BD-AB67-6AA1E03E5D48}'
$root = [Microsoft.Win32.Registry]::CurrentUser
$classes = 'Software\Classes\CLSID'
$instance = "$classes\{860BB310-5D01-11D0-BD3B-00A0C911CE86}\Instance\$id"
$folder = Join-Path $env:LOCALAPPDATA 'Lenvix\Camera'
$dll = Join-Path $folder 'LenvixCamera.dll'
if ($Remove) {
    $root.DeleteSubKeyTree($instance, $false)
    $root.DeleteSubKeyTree("$classes\$id", $false)
    if (Test-Path -LiteralPath $folder) {
        Get-ChildItem -LiteralPath $folder -File | Where-Object { $_.Name -match '^LenvixCamera(-[0-9a-f]{64})?\.dll$' } | ForEach-Object {
            Remove-Item -LiteralPath $_.FullName
        }
    }
    Write-Output 'Lenvix camera removed.'
    return
}
$source = Join-Path $PSScriptRoot 'LenvixCamera.dll'
New-Item -ItemType Directory -Force -Path $folder | Out-Null
if (!(Test-Path -LiteralPath $dll) -or (Get-FileHash $dll).Hash -ne (Get-FileHash $source).Hash) {
    Copy-Item -LiteralPath $source -Destination $dll -Force
}
$key = $root.CreateSubKey("$classes\$id\InprocServer32")
$key.SetValue('', $dll)
$key.SetValue('ThreadingModel', 'Both')
$key.Close()
$key = $root.CreateSubKey($instance)
$key.SetValue('CLSID', $id)
$key.SetValue('FriendlyName', 'Lenvix')
$key.Close()
Write-Output 'Lenvix camera installed. Restart your video apps.'
