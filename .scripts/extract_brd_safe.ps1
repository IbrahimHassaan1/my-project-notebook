# Robust BRD extractor using .NET Zip API
$cwd = Get-Location
$file = Get-ChildItem -Path $cwd -Filter 'BRD*' -File -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $file) {
    Write-Error 'BRD file not found in current directory'
    exit 2
}
$tmp = Join-Path $cwd 'tmp_brd'
if (Test-Path $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force }
Add-Type -AssemblyName System.IO.Compression.FileSystem
try {
    [System.IO.Compression.ZipFile]::ExtractToDirectory($file.FullName, $tmp)
} catch {
    Write-Error "Failed to extract DOCX as ZIP: $($_.Exception.Message)"
    exit 3
}
$docpath = Join-Path $tmp 'word\document.xml'
if (-not (Test-Path $docpath)) { Write-Error 'document.xml not found in extracted docx'; exit 4 }
$xml = Get-Content -LiteralPath $docpath -Raw
$text = $xml -replace '<[^>]+>',' ' -replace '\s+',' '
$out = Join-Path $cwd 'tmp_brd.txt'
Set-Content -LiteralPath $out -Value $text -Encoding UTF8
Write-Output "Extracted to $out"
Get-Content -LiteralPath $out -TotalCount 400
