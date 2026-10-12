# Extract the epics docx to plaintext (paragraph-preserving).
# Mirrors extract_brd.ps1 but keeps one line per Word paragraph so the
# epic/task/subtask structure survives the tag strip.
$cwd = Get-Location
$file = Get-ChildItem -Path $cwd -Filter 'Inkfinity Epics*' -File | Select-Object -First 1
if (-not $file) { Write-Error 'Epics file not found'; exit 2 }
$tmp = Join-Path $cwd 'tmp_epics_x'
if (Test-Path $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force }
Expand-Archive -LiteralPath $file.FullName -DestinationPath $tmp -Force
$docpath = Join-Path $tmp 'word\document.xml'
if (-not (Test-Path $docpath)) { Write-Error 'document.xml not found in docx'; exit 3 }
$xml = Get-Content -LiteralPath $docpath -Raw
# Paragraph-preserving crude strip: one line per </w:p>, then remove tags.
$text = $xml -replace '</w:p>', "`n" -replace '<[^>]+>', '' -replace '&amp;', '&' -replace '&lt;', '<' -replace '&gt;', '>' -replace '&quot;', '"' -replace '&apos;', "'"
$out = Join-Path $cwd 'tmp_epics.txt'
Set-Content -LiteralPath $out -Value $text -Encoding UTF8
Write-Output "Extracted to $out ($((Get-Item $out).Length) bytes)"
