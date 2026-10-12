$cwd = Get-Location
$specs = Join-Path $cwd 'specs'
if(-not (Test-Path $specs)){
    New-Item -Path $specs -ItemType Directory | Out-Null
    Write-Output 'Created specs/'
} else {
    Write-Output 'specs/ exists'
}
Get-ChildItem -Path $specs -Force -ErrorAction SilentlyContinue | Select-Object -First 10
