# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

function Get-LineEdit {
    param([string[]]$Old, [string[]]$New)

    # Find an increasing chain of equal lines. Don't construct a quadratic edit matrix for
    # generated URI lists with hundreds of identical blank lines or Markdown banners.
    $positions = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    for ($j = 0; $j -lt $New.Length; $j++) {
        if (!$positions.ContainsKey($New[$j])) { $positions.Add($New[$j], [Collections.Generic.List[int]]::new()) }
        $positions[$New[$j]].Add($j)
    }
    $tails = [Collections.Generic.List[int]]::new()
    $chains = [Collections.Generic.List[object]]::new()
    for ($i = 0; $i -lt $Old.Length; $i++) {
        $matchesAt = $positions[$Old[$i]]
        if ($null -eq $matchesAt -or $matchesAt.Count -gt 32) { continue }
        for ($k = $matchesAt.Count - 1; $k -ge 0; $k--) {
            $j = $matchesAt[$k]
            $at = $tails.BinarySearch($j)
            if ($at -ge 0) { continue }
            $at = -bnot $at
            $previous = if ($at -gt 0) { $chains[$at - 1] }
            $link = @{ Old = $i; New = $j; Previous = $previous }
            if ($at -eq $tails.Count) { $tails.Add($j); $chains.Add($link) }
            else { $tails[$at] = $j; $chains[$at] = $link }
        }
    }
    $anchors = [Collections.Generic.List[object]]::new()
    if ($chains.Count) {
        for ($link = $chains[-1]; $null -ne $link; $link = $link.Previous) { $anchors.Add($link) }
        $anchors.Reverse()
    }
    $anchors.Add(@{ Old = $Old.Length; New = $New.Length })
    $i = $j = 0
    foreach ($anchor in $anchors) {
        $endI = $anchor.Old; $endJ = $anchor.New
        while ($i -lt $endI -and $j -lt $endJ -and [string]::Equals($Old[$i], $New[$j], [StringComparison]::Ordinal)) { $i++; $j++ }
        while ($i -lt $endI -and $j -lt $endJ -and [string]::Equals($Old[$endI-1], $New[$endJ-1], [StringComparison]::Ordinal)) { $endI--; $endJ-- }
        if ($i -lt $endI -or $j -lt $endJ) { @{ I = $i; J = $j; EndI = $endI; EndJ = $endJ } }
        $i = $anchor.Old + 1; $j = $anchor.New + 1
    }
}

function Test-EditOverlap {
    param($Edit, $OldSpan, $NewSpan)
    return (($OldSpan -and $Edit.EndI -gt $Edit.I -and $Edit.I -lt $OldSpan.EndLine -and $Edit.EndI -ge $OldSpan.StartLine) -or
        ($NewSpan -and $Edit.EndJ -gt $Edit.J -and $Edit.J -lt $NewSpan.EndLine -and $Edit.EndJ -ge $NewSpan.StartLine))
}

function Get-SourceHunk {
    param($LeftDoc, $RightDoc, [string]$Scope, $ChangeList)
    $old = $LeftDoc.Lines; $new = $RightDoc.Lines
    $edits = @(Get-LineEdit $old $new)
    if (!$edits.Count) { return }
    $rows = [Collections.Generic.List[string]]::new()
    $windows = [Collections.Generic.List[object]]::new()
    $i = $j = 0
    foreach ($edit in $edits) {
        while ($i -lt $edit.I) {
            $rows.Add(('{0,4} {1,4} |  {2}' -f ($i+1), ($j+1), $old[$i])); $i++; $j++
        }
        $start = [Math]::Max(0, $rows.Count - 3)
        while ($i -lt $edit.EndI) { $rows.Add(('{0,4}      | -{1}' -f ($i+1), $old[$i])); $i++ }
        while ($j -lt $edit.EndJ) { $rows.Add(('     {0,4} | +{1}' -f ($j+1), $new[$j])); $j++ }
        if ($Scope -ne '' -and !(Test-EditOverlap $edit $LeftDoc.Nodes[$Scope].Source $RightDoc.Nodes[$Scope].Source)) { continue }
        if (!$windows.Count -or $start -gt $windows[-1].End) {
            $windows.Add(@{ Start = $start; Edits = [Collections.Generic.List[object]]::new() })
        }
        $windows[-1].End = $rows.Count + 3
        $windows[-1].Edits.Add($edit)
    }
    while ($i -lt $old.Length) {
        $rows.Add(('{0,4} {1,4} |  {2}' -f ($i+1), ($j+1), $old[$i])); $i++; $j++
    }
    $id = 0
    foreach ($window in $windows) {
        $id++
        foreach ($change in $ChangeList) {
            foreach ($edit in $window.Edits) {
                if (Test-EditOverlap $edit $change.Reference.Source $change.Difference.Source) {
                    $change.HunkIds += $id; break
                }
            }
        }
        $count = [Math]::Min($window.End, $rows.Count) - $window.Start
        [ordered]@{ Id = $id; ReferenceFile = $LeftDoc.Label; DifferenceFile = $RightDoc.Label
            Display = "Ref  New  |`n" + ($rows.GetRange($window.Start, $count) -join "`n") }
    }
}
