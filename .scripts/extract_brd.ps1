# Extract BRD docx to plaintext
$cwd = Get-Location
$file = Get-ChildItem -Path $cwd -Filter 'BRD*' -File | Select-Object -First 1
if (-not $file) {
    Write-Error 'BRD file not found'
    exit 2
}
$tmp = Join-Path $cwd 'tmp_brd'
if (Test-Path $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force }
Expand-Archive -LiteralPath $file.FullName -DestinationPath $tmp -Force
$docpath = Join-Path $tmp 'word\document.xml'
if (-not (Test-Path $docpath)) { Write-Error 'document.xml not found in docx'; exit 3 }
$xml = Get-Content -LiteralPath $docpath -Raw
# crude strip tags
$text = $xml -replace '<[^>]+>',' ' -replace '\s+',' '
$out = Join-Path $cwd 'tmp_brd.txt'
Set-Content -LiteralPath $out -Value $text -Encoding UTF8
Write-Output "Extracted to $out"
# Print first 400 lines for inspection
Get-Content -LiteralPath $out -TotalCount 400
