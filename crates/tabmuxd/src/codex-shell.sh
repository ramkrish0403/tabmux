# >>> tabmux codex >>>
if [ -n "${TABMUX_TAB_ID:-}" ] && [ -n "${TABMUX_SOCKET:-}" ] &&
   ! alias codex >/dev/null 2>&1 && ! typeset -f codex >/dev/null 2>&1; then
    function codex {
        case "${1:-}" in
            ""|resume|fork) command codex --no-daemon "$@" ;;
            *) command codex "$@" ;;
        esac
    }
fi
# <<< tabmux codex <<<
