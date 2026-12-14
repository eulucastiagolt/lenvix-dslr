param([string]$SdkDir = $env:LENVIX_EDSDK_DIR)

$ErrorActionPreference = 'Stop'
if (-not $SdkDir) {
    throw 'Indique a pasta das DLLs x64 com -SdkDir ou LENVIX_EDSDK_DIR.'
}
$dll = Get-Item -LiteralPath (Join-Path $SdkDir 'EDSDK.dll')
$reader = [IO.BinaryReader]::new($dll.OpenRead())
try {
    if ($reader.ReadUInt16() -ne 0x5A4D) { throw 'Arquivo sem assinatura MZ.' }
    $reader.BaseStream.Position = 0x3C
    $offset = $reader.ReadUInt32()
    $reader.BaseStream.Position = $offset
    if ($reader.ReadUInt32() -ne 0x4550) { throw 'Arquivo PE invalido.' }
    if ($reader.ReadUInt16() -ne 0x8664) { throw 'O Lenvix requer o EDSDK para Windows x64.' }
    $reader.BaseStream.Position = $offset + 22
    if (-not ($reader.ReadUInt16() -band 0x2000)) { throw 'O arquivo PE precisa ser uma DLL.' }
} finally {
    $reader.Dispose()
}

$msys = if ($env:LENVIX_MSYS2_ROOT) {
    $env:LENVIX_MSYS2_ROOT
} else {
    Join-Path $PSScriptRoot '../target/windows-toolchain/msys64'
}
$objdump = Join-Path $msys 'ucrt64/bin/objdump.exe'
if (-not (Test-Path -LiteralPath $objdump)) {
    $objdump = (Get-Command objdump.exe).Source
}
$details = & $objdump -p $dll.FullName
if ($LASTEXITCODE) { throw 'Falha ao inspecionar EDSDK.dll.' }
$required = @(
    'EdsInitializeSDK', 'EdsTerminateSDK', 'EdsGetCameraList',
    'EdsGetChildCount', 'EdsGetChildAtIndex', 'EdsGetDeviceInfo',
    'EdsOpenSession', 'EdsCloseSession', 'EdsRelease', 'EdsGetEvent',
    'EdsGetPropertyData', 'EdsSetPropertyData', 'EdsCreateMemoryStream',
    'EdsCreateEvfImageRef', 'EdsDownloadEvfImage', 'EdsGetPointer', 'EdsGetLength',
    'EdsGetPropertyDesc', 'EdsSendCommand', 'EdsSetCapacity', 'EdsSetObjectEventHandler',
    'EdsGetDirectoryItemInfo', 'EdsDownload', 'EdsDownloadComplete', 'EdsDownloadCancel'
)
$missing = foreach ($symbol in $required) {
    if (-not ($details -cmatch "^\s*\[\s*\d+\]\s+(?:\+base\[\s*\d+\]\s+)?(?:[0-9a-fA-F]+\s+)?$symbol\s*$")) { $symbol }
}
if ($missing) { throw "Exportacoes ausentes: $($missing -join ', ')" }
Write-Output "EDSDK x64: $($dll.VersionInfo.FileVersion) - $($required.Count) exportacoes encontradas."
