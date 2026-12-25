# Has sh, dash, ash, ksh and mksh mark their prompts, so that the terminal knows when they have
# one and how the last command ended. They read this in place of the file that ENV names, so it
# first reads that as they would have. Nothing of the person's is changed but the prompt, which
# gets marks that do not show. A prompt that is set later stands as it is set.

unset ENV
if [ -n "${ORI_ENV+x}" ]; then ENV=$ORI_ENV; export ENV; fi
unset ORI_ENV

# How marks are kept out of the width of the prompt: each has its own way, or none.
case "${BASH_VERSION:+bash}${KSH_VERSION-}" in
    bash*) __ori_way=signs ;;
    *MIRBSD*|*LEGACY*) __ori_way=first ;;
    *PD*) __ori_way= ;;
    ?*) __ori_way=bare ;;
    # Of busybox, unless it was built to take a prompt as it is.
    *) case "${RANDOM:+random}$PS1" in random*\\*) __ori_way=signs ;; *) __ori_way=bare ;; esac ;;
esac

# What it names may have variables in it. Anything else that would run is left alone.
__ori_file=${ENV-}
case "$__ori_file" in
    *[\`\"\\]*|*'$('*) ;;
    *'$'*) eval "__ori_file=\"$__ori_file\"" ;;
esac
if [ -z "$__ori_file" ]; then
    case "${KSH_VERSION-}" in
        *MIRBSD*|*LEGACY*) __ori_file=${HOME-}/.mkshrc ;;
        *PD*|'') ;;
        *) __ori_file=${HOME-}/.kshrc ;;
    esac
fi
case "$__ori_file" in ''|*/*) ;; *) __ori_file=./$__ori_file ;; esac
if [ -f "$__ori_file" ] && [ -r "$__ori_file" ]; then . "$__ori_file"; fi

case "$PS1" in *'133;A'*) __ori_way= ;; esac
# One that may not be changed would be complained of at each start.
(PS1=) 2>/dev/null || __ori_way=
if [ -n "$__ori_way" ]; then
    __ori_esc=$(printf '\033') __ori_bell=$(printf '\007')
    __ori_a="$__ori_esc]133;D;\$?;aid=\$\$$__ori_bell$__ori_esc]133;A;redraw=0;aid=\$\$$__ori_bell"
    __ori_b="$__ori_esc]133;B$__ori_bell"
    case "$__ori_way" in
        bare) PS1="$__ori_a$PS1$__ori_b" ;;
        signs) PS1="\\[$__ori_a\\]$PS1\\[$__ori_b\\]" ;;
        first)
            # The first character is the sign if a return follows it. The person may have one.
            __ori_cr=$(printf '\r.') __ori_cr=${__ori_cr%.}
            case "$PS1" in
                ?"$__ori_cr"*) __ori_sign=${PS1%"${PS1#?}"} PS1=${PS1#??} ;;
                *) __ori_sign=$(printf '\001') ;;
            esac
            PS1="$__ori_sign$__ori_cr$__ori_sign$__ori_a$__ori_sign$PS1$__ori_sign$__ori_b$__ori_sign"
            ;;
    esac
fi
unset __ori_way __ori_file __ori_esc __ori_bell __ori_a __ori_b __ori_cr __ori_sign
