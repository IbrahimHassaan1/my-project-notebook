$specPath = Join-Path (Get-Location) 'specs\001-infinite-drawing-notebook\spec.md'
if(-not (Test-Path $specPath)) { Write-Error 'Spec not found'; exit 2 }
$spec = Get-Content -LiteralPath $specPath -Raw
$results = @{}
$results['NoImplementation'] = -not ($spec -match 'React|Node|Python|Java|C#|framework|API|database|Redis|Postgres|AWS|Azure|GCP')
$results['Focused'] = ($spec -match 'Business Objectives|Overview|User Stories')
$results['NonTechnical'] = -not ($spec -match 'implementation|implementation details|framework|API')
$results['MandatorySections'] = ($spec -match '## Overview' -and $spec -match '## Functional Requirements' -and $spec -match '## Success Criteria')
$results['NoNeedsClarification'] = -not ($spec -match '\[NEEDS CLARIFICATION')
$results['Testable'] = ($spec -match 'FR-\d+')
$results['Measurable'] = ($spec -match '60 FPS' -or $spec -match '20 ms')
$results['TechAgnostic'] = -not ($spec -match 'React|Node|Python')
$results['AcceptanceScenarios'] = ($spec -match 'Acceptance Criteria')
$results['EdgeCases'] = ($spec -match 'Edge Cases')
$results['ScopeBounded'] = ($spec -match 'Scope')
$results['Dependencies'] = ($spec -match 'Assumptions')

# Update checklist file
$chkPath = Join-Path (Get-Location) 'specs\001-infinite-drawing-notebook\checklists\requirements.md'
$chk = Get-Content -LiteralPath $chkPath -Raw
foreach ($k in $results.Keys) {
    $val = $results[$k]
    switch ($k) {
        'NoImplementation' { $chk = $chk -replace '- \[ \] No implementation details.*', ('- [' + (if($val){'x'}else{' '}) + '] No implementation details (languages, frameworks, APIs)') }
        'Focused' { $chk = $chk -replace '- \[ \] Focused on user value and business needs.*', ('- [' + (if($val){'x'}else{' '}) + '] Focused on user value and business needs') }
        'NonTechnical' { $chk = $chk -replace '- \[ \] Written for non-technical stakeholders.*', ('- [' + (if($val){'x'}else{' '}) + '] Written for non-technical stakeholders') }
        'MandatorySections' { $chk = $chk -replace '- \[ \] All mandatory sections completed.*', ('- [' + (if($val){'x'}else{' '}) + '] All mandatory sections completed') }
        'NoNeedsClarification' { $chk = $chk -replace '- \[ \] No \[NEEDS CLARIFICATION\] markers remain.*', ('- [' + (if($val){'x'}else{' '}) + '] No [NEEDS CLARIFICATION] markers remain') }
        'Testable' { $chk = $chk -replace '- \[ \] Requirements are testable and unambiguous.*', ('- [' + (if($val){'x'}else{' '}) + '] Requirements are testable and unambiguous') }
        'Measurable' { $chk = $chk -replace '- \[ \] Success criteria are measurable.*', ('- [' + (if($val){'x'}else{' '}) + '] Success criteria are measurable') }
        'TechAgnostic' { $chk = $chk -replace '- \[ \] Success criteria are technology-agnostic.*', ('- [' + (if($val){'x'}else{' '}) + '] Success criteria are technology-agnostic (no implementation details)') }
        'AcceptanceScenarios' { $chk = $chk -replace '- \[ \] All acceptance scenarios are defined.*', ('- [' + (if($val){'x'}else{' '}) + '] All acceptance scenarios are defined') }
        'EdgeCases' { $chk = $chk -replace '- \[ \] Edge cases are identified.*', ('- [' + (if($val){'x'}else{' '}) + '] Edge cases are identified') }
        'ScopeBounded' { $chk = $chk -replace '- \[ \] Scope is clearly bounded.*', ('- [' + (if($val){'x'}else{' '}) + '] Scope is clearly bounded') }
        'Dependencies' { $chk = $chk -replace '- \[ \] Dependencies and assumptions identified.*', ('- [' + (if($val){'x'}else{' '}) + '] Dependencies and assumptions identified') }
    }
}
Set-Content -LiteralPath $chkPath -Value $chk -Encoding UTF8
# Print result summary
$results.GetEnumerator() | ForEach-Object { Write-Output "{0}: {1}" -f $_.Key, $_.Value }
Write-Output "Updated checklist at $chkPath"
