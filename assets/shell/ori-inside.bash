# Has bash on Windows say in which folder it is, that of Git and one inside WSL alike:
# the system can tell neither. It is read beside ori.bash.

# WSL starts whatever shell the person has, so nothing can be said to bash itself. It finds
# this in its environment, and runs it when its files are read and the first prompt is due.
if [[ -v ORI_INSIDE ]]; then
    builtin unset ORI_INSIDE
    # What bash runs in turn is not to look for it.
    builtin export -n PROMPT_COMMAND
    __ori_first='eval "$ORI_INSIDE"'
    PROMPT_COMMAND="${PROMPT_COMMAND/"$__ori_first"/:}"
    builtin unset __ori_first
    if [[ "${PROMPT_COMMAND[*]}" == : ]]; then builtin unset PROMPT_COMMAND; fi
fi

__ori_where() {
    if [[ "$PWD" == *[[:cntrl:]]* ]]; then return 0; fi
    # Git for Windows has said one and now says the other.
    if [[ "$OSTYPE" != msys && "$OSTYPE" != cygwin ]]; then
        builtin printf '\e]7;file://localhost%s\a' "${PWD//\%/%25}"
    elif [[ "$PWD" =~ ^/([a-zA-Z])(/.*)?$ ]]; then
        builtin printf '\e]9;9;%s\a' "${BASH_REMATCH[1]}:${BASH_REMATCH[2]:-/}"
    else
        # Its own folders lie wherever it was put, which only it knows.
        builtin printf '\e]9;9;%s\a' "$(builtin pwd -W)"
    fi
}
if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 501)); then
    PROMPT_COMMAND+=(__ori_where)
else
    PROMPT_COMMAND="${PROMPT_COMMAND:+$PROMPT_COMMAND$'\n'}__ori_where"
fi
