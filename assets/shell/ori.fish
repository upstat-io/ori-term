# Has fish mark its prompts, so that the terminal knows commands from their output. Fish
# does so by itself from version 4 on.

if status is-interactive; and string match -qr '^[0-3]\.' -- $version
    function __ori_before --on-event fish_prompt
        builtin printf '\e]133;A;redraw=1;aid=%s\a' $fish_pid
    end
    function __ori_command --on-event fish_preexec
        builtin printf '\e]133;C\a'
    end
    function __ori_after --on-event fish_postexec
        builtin printf '\e]133;D;%s;aid=%s\a' $status $fish_pid
    end
end
