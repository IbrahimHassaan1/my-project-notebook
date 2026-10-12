# Robust epics/tasks extractor using .NET Zip API (mirrors extract_brd_safe.ps1)
$cwd = Get-Location
$file = Get-ChildItem -Path $cwd -Filter 'Inkfinity Epics*' -File -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $file) {
    Write-Error 'Epics file not found in current directory'
    exit 2
}
$tmp = Join-Path $cwd 'tmp_epics'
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
# Preserve paragraph boundaries, then strip tags.
$text = $xml -replace '</w:p>', "`n" -replace '<[^>]+>', ''
$text = $text -replace '&amp;', '&' -replace '&lt;', '<' -replace '&gt;', '>'
$out = Join-Path $cwd 'tmp_epics.txt'
Set-Content -LiteralPath $out -Value $text -Encoding UTF8
Write-Output "Extracted to $out"
