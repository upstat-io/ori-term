# Has zsh mark its prompts, so that the terminal knows commands from their output.
# It stands where zsh looks for its first file, gives back the person's own place for
# them, and reads theirs. Nothing of the person's is changed but the prompt, which gets
# marks that do not show.

if [[ -n "${ORI_ZDOTDIR+x}" ]]; then
    'builtin' 'export' ZDOTDIR="$ORI_ZDOTDIR"
    'builtin' 'unset' 'ORI_ZDOTDIR'
else
    'builtin' 'unset' 'ZDOTDIR'
fi

if [[ -o 'interactive' ]]; then
    __ori_mark() {
        if [[ "$PS1" != *'133;A'* ]]; then
            # When the width changes, zsh draws all of its prompt again. The name keeps it
            # apart from a shell that it runs.
            PS1=$'%{\e]133;D;%?;aid='"$$"$'\a\e]133;A;redraw=1;aid='"$$"$'\a%}'"$PS1"$'%{\e]133;B\a%}'
        fi
    }
    # Runs before each prompt, after what else does: many make the prompt anew every time.
    __ori_prompt() {
        'builtin' 'emulate' '-L' 'zsh'
        if [[ "${precmd_functions[-1]}" == '__ori_prompt' ]]; then
            __ori_mark
            'builtin' 'return'
        fi
        # What was added since comes before this one from the next prompt on. This one is
        # marked once it stands there.
        precmd_functions=("${(@)precmd_functions:#__ori_prompt}" '__ori_prompt')
        if (( ${+widgets[zle-line-init]} )); then 'builtin' 'zle' '-A' 'zle-line-init' '__ori_own_init'; fi
        'builtin' 'zle' '-N' 'zle-line-init' '__ori_init'
    }
    __ori_init() {
        'builtin' 'emulate' '-L' 'zsh'
        'builtin' 'zle' '-D' 'zle-line-init'
        if (( ${+widgets[__ori_own_init]} )); then
            'builtin' 'zle' '-A' '__ori_own_init' 'zle-line-init'
            'builtin' 'zle' '-D' '__ori_own_init'
        fi
        __ori_mark
        'builtin' 'zle' 'reset-prompt'
        if (( ${+widgets[zle-line-init]} )); then 'builtin' 'zle' 'zle-line-init'; fi
    }
    __ori_command() { 'builtin' 'print' '-rn' '--' $'\e]133;C\a' }
    'builtin' 'typeset' '-ga' 'precmd_functions' 'preexec_functions'
    precmd_functions+=('__ori_prompt')
    preexec_functions+=('__ori_command')
fi

if [[ -r "${ZDOTDIR:-$HOME}/.zshenv" ]]; then
    'builtin' 'source' "${ZDOTDIR:-$HOME}/.zshenv"
fi
