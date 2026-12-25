# Has bash mark its prompts, so that the terminal knows commands from their output.
# Bash reads this in place of its own files, so it first reads those as bash would have.
# Nothing of the person's is changed but the prompt, which gets marks that do not show.

builtin set +o posix
builtin shopt -u inherit_errexit 2>/dev/null
builtin unset ENV
if [[ -v ORI_ENV ]]; then builtin export ENV="$ORI_ENV"; builtin unset ORI_ENV; fi
# What it is while bash starts the way that reads this.
if [[ "${HISTFILE-}" == ~/.sh_history ]]; then HISTFILE=~/.bash_history; fi

if builtin shopt -q login_shell; then
    if [[ -r /etc/profile ]]; then builtin . /etc/profile; fi
    if [[ -r ~/.bash_profile ]]; then builtin . ~/.bash_profile
    elif [[ -r ~/.bash_login ]]; then builtin . ~/.bash_login
    elif [[ -r ~/.profile ]]; then builtin . ~/.profile
    fi
else
    if [[ -r /etc/bash.bashrc ]]; then builtin . /etc/bash.bashrc
    elif [[ -e /etc/NIXOS && -r /etc/bashrc ]]; then builtin . /etc/bashrc
    fi
    if [[ -r ~/.bashrc ]]; then builtin . ~/.bashrc; fi
fi

# Runs before each prompt, after what else does: many make the prompt anew every time.
__ori_prompt() {
    if [[ "$PS1" != *'133;A'* ]]; then
        # When the width changes, bash draws the last line of its prompt again. The name keeps
        # it apart from a shell that it runs.
        PS1='\[\e]133;D;$?;aid=$$\a\e]133;A;redraw=last;aid=$$\a\]'"$PS1"'\[\e]133;B\a\]'
    fi
    if [[ "${PS0-}" != *'133;C'* ]]; then PS0="${PS0-}"'\e]133;C\a'; fi
}
if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 501)); then
    PROMPT_COMMAND+=(__ori_prompt)
else
    PROMPT_COMMAND="${PROMPT_COMMAND:+$PROMPT_COMMAND$'\n'}__ori_prompt"
fi
