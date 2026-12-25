# Has PowerShell mark its prompts, so that the terminal knows commands from their output,
# and say where it is. The prompt is the person's own, with marks that do not show.
if ($ExecutionContext.SessionState.LanguageMode -eq 'FullLanguage' -and -not $global:OriPrompt) {
    $global:OriPrompt = $function:prompt
    # Whether PowerShell itself failed in the last line: the exit code is then of a program
    # that ran before. What a program printed as an error also counts as one here, and is not.
    $global:OriFailed = {
        $failed = if ($Error.Count) { $Error[0] }
        $line = Get-History -Count 1
        $line -and $failed -is [Management.Automation.ErrorRecord] -and $failed.InvocationInfo -and
            $failed.InvocationInfo.HistoryId -eq $line.Id -and $failed.FullyQualifiedErrorId -notmatch '^(NativeCommandError|ProgramExitedWithNonZeroCode)'
    }
    function global:prompt {
        $good = $?
        $last = $global:LASTEXITCODE
        $code = if ($good) { 0 } elseif ($last -and -not (& $global:OriFailed)) { $last } else { 1 }
        $begin = [char]27 + ']'
        $end = [char]7
        $place = $executionContext.SessionState.Path.CurrentLocation
        $where = if ($place.Provider.Name -eq 'FileSystem') { $begin + '9;9;' + $place.ProviderPath + $end }
        if (-not $good) { Write-Error 'x' -ErrorAction Ignore }
        $own = & $global:OriPrompt
        $global:LASTEXITCODE = $last
        $begin + '133;D;' + $code + ';aid=' + $PID + $end + $where + $begin + '133;A;redraw=0;aid=' + $PID + $end + $own + $begin + '133;B' + $end
    }
    if (Get-Module PSReadLine) {
        $global:OriReadLine = $function:PSConsoleHostReadLine
        function global:PSConsoleHostReadLine {
            $line = & $global:OriReadLine
            [Console]::Write([char]27 + ']133;C' + [char]7)
            $line
        }
    }
}
