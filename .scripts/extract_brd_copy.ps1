# Copy locked DOCX to temp ZIP then extract document.xml
$cwd = Get-Location
$file = Get-ChildItem -Path $cwd -Filter 'BRD*' -File -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $file) { Write-Error 'BRD file not found'; exit 2 }
$rand = [System.IO.Path]::GetRandomFileName()
$tmpZip = Join-Path $env:TEMP ($rand + '.zip')
try {
    Copy-Item -LiteralPath $file.FullName -Destination $tmpZip -Force
} catch {
    Write-Error "Could not copy DOCX to temp file: $($_.Exception.Message)"
    exit 3
}
$tmpDir = Join-Path $cwd 'tmp_brd'
if (Test-Path $tmpDir) { Remove-Item -LiteralPath $tmpDir -Recurse -Force }
Add-Type -AssemblyName System.IO.Compression.FileSystem
try {
    [System.IO.Compression.ZipFile]::ExtractToDirectory($tmpZip, $tmpDir)
} catch {
    Write-Error "Failed to extract temp ZIP: $($_.Exception.Message)"
    Remove-Item -LiteralPath $tmpZip -Force -ErrorAction SilentlyContinue
    exit 4
}
Remove-Item -LiteralPath $tmpZip -Force -ErrorAction SilentlyContinue
$docpath = Join-Path $tmpDir 'word\document.xml'
if (-not (Test-Path $docpath)) { Write-Error 'document.xml not found in extracted docx'; exit 5 }
$xml = Get-Content -LiteralPath $docpath -Raw
$text = $xml -replace '<[^>]+>',' ' -replace '\s+',' '
$out = Join-Path $cwd 'tmp_brd.txt'
Set-Content -LiteralPath $out -Value $text -Encoding UTF8
Write-Output "Extracted to $out"
Get-Content -LiteralPath $out -TotalCount 400
