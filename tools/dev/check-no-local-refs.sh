#!/usr/bin/env bash
#
# Nothing committed may describe the machine it was written on.
#
#   tools/dev/check-no-local-refs.sh            # exit 1 and name every offending line
#   tools/dev/check-no-local-refs.sh --list     # ...and print the shapes it looks for, then check
#
# The standing decision is `What a committed file may say about the machine it was written on` in
# docs/decisions/repository.md, and the short form is in AGENTS.md.
#
# **It enforces three shapes and not the whole rule.** Personal hardware and a person's private
# details have no mechanical shape and still require a human pass over new prose.
#
# **It matches by shape and never by value.** A deny-list naming a real folder, subnet or account
# would commit those strings to keep them out. Instead it checks the *form* of a machine-local
# reference and lets a small allowlist of standard samples through:
#
#   * a drive-letter path, except the platform's own (C:\Windows, C:\Program Files, C:\Users\Public)
#     and invented samples (D:, S:, elided paths, obvious placeholders)
#   * a private-range address outside the documented example set (192.168.1.x, 192.168.56.x,
#     172.17/28.0.1, 172.20.10.x)
#   * a home directory carrying a name: /home/<x>/ or /Users/<x>/ where <x> is not a placeholder
#
# Tracked files only, from `git ls-files`, skipping binary files via `grep -I`.

set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.."
[ -f Cargo.toml ] && [ -f AGENTS.md ] || { echo "${0##*/}: not at the repository root -- landed in $PWD" >&2; exit 1; }

self='tools/dev/check-no-local-refs.sh'

drive='\b[A-Za-z]:[\\/][A-Za-z0-9_. ()…\\/-]{0,40}'
lan='192\.168\.[0-9]+\.[0-9]+|172\.(1[6-9]|2[0-9]|3[01])\.[0-9]+\.[0-9]+'
home='/(home|Users)/[a-z][a-z0-9_-]*/'

allowed_drive='^[Cc]:[\\/](Windows|WINDOWS|Program Files|Program Files \(x86\)|ProgramData|Users[\\/]Public)|^[DdSs]:[\\/]|\.\.\.|…|^[A-Za-z]:[\\/](path|to|elsewhere|x|somewhere|folder|dir)([\\/]|$)|^[A-Za-z]:[\\/]$'
allowed_lan='^192\.168\.1\.[0-9]+$|^192\.168\.56\.[0-9]+$|^172\.(17|28)\.0\.1$|^172\.20\.10\.[0-9]+$'
allowed_home='^/(home|Users)/(you|user|name|me|someone|runner|root)/$'

if [ "${1:-}" = "--list" ]; then
  printf 'shapes checked:\n  drive  %s\n  lan    %s\n  home   %s\n\n' "$drive" "$lan" "$home"
fi

found=0

check() {
  local what="$1" pattern="$2" allow="$3" file line text
  # shellcheck disable=SC2162
  while IFS= read -r hit; do
    file=${hit%%:*}
    [ "$file" = "$self" ] && continue
    line=${hit#*:}
    text=${line#*:}
    line=${line%%:*}
    if [[ $text =~ $allow ]]; then
      continue
    fi
    printf '%s:%s: %s -- %s\n' "$file" "$line" "$what" "$text" >&2
    found=1
  done < <(git ls-files -z | xargs -0 grep -EIon "$pattern" 2>/dev/null || true)
}

check 'a local path' "$drive" "$allowed_drive"
check 'a private address' "$lan" "$allowed_lan"
check 'a home directory' "$home" "$allowed_home"

if [ "$found" -ne 0 ]; then
  cat >&2 <<'WHY'

No tracked file may name a local drive or folder, a home LAN address, personal hardware or a person.
Use an invented sample -- D:\tunes\..., /path/to/..., 192.168.1.x -- or keep machine-local values
in CLAUDE.local.md or local/ (both gitignored).

See docs/decisions/repository.md.
WHY
  exit 1
fi

echo "check-no-local-refs: clean"
