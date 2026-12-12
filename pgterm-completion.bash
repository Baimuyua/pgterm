# Use source ./pgterm-completion.bash or eval "$(pgterm --completions bash)" in Bash.
_pgterm() {
    local cur="${COMP_WORDS[COMP_CWORD]}" prev="${COMP_WORDS[COMP_CWORD-1]}" value
    COMPREPLY=()
    case "$prev" in
        -f|--file|--pgclirc|--log-file) compopt -o default 2>/dev/null || true; return ;;
        -h|--host) if declare -F _known_hosts_real >/dev/null; then _known_hosts_real "$cur"; return; fi ;;
    esac
    # Bash treats '=' as a word break by default.
    local prefix=
    if [[ $prev == service && $cur == = ]]; then
        prefix=service=
        cur=
    elif [[ $prev == = && $COMP_CWORD -ge 2 && ${COMP_WORDS[COMP_CWORD-2]} == service ]]; then
        prefix=service=
    fi
    while IFS= read -r value; do
        COMPREPLY+=("${value#"$prefix"}")
    done < <("${COMP_WORDS[0]}" --_complete "$prev" "$prefix$cur" 2>/dev/null)
    if [[ ${#COMPREPLY[@]} -eq 0 && ( $prev == -U || $prev == --user || $prev == --username ) ]]; then
        while IFS= read -r value; do COMPREPLY+=("$value"); done < <(compgen -u -- "$cur")
    fi
}
complete -F _pgterm pgterm
