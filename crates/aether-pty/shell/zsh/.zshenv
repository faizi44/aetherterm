# AetherTerm shell integration for zsh.
# zsh reads this file because AetherTerm points ZDOTDIR here. It puts the
# user's ZDOTDIR back first, so every other startup file loads as usual.
if [[ -n "${AETHER_ZDOTDIR+x}" ]]; then
  export ZDOTDIR="$AETHER_ZDOTDIR"
  unset AETHER_ZDOTDIR
else
  unset ZDOTDIR
fi

if [[ -r "${ZDOTDIR:-$HOME}/.zshenv" ]]; then
  source "${ZDOTDIR:-$HOME}/.zshenv"
fi

if [[ -o interactive ]]; then
  _aether_precmd() {
    local aether_status=$?
    # Run after the user's own hooks, so a prompt they build is complete.
    if [[ "${precmd_functions[-1]}" != _aether_precmd ]]; then
      precmd_functions=(${precmd_functions:#_aether_precmd} _aether_precmd)
      # Not last this time: the hooks behind us may still change PS1.
    fi
    builtin printf '\e]133;D;%d\a' $aether_status
    local LC_ALL=C aether_path="$PWD" aether_out='' aether_char
    local -i aether_i
    for (( aether_i = 1; aether_i <= $#aether_path; aether_i++ )); do
      aether_char="${aether_path[aether_i]}"
      if [[ "$aether_char" == [a-zA-Z0-9/._~-] ]]; then
        aether_out+="$aether_char"
      else
        # Not in a subshell: that would start a process for every character.
        builtin printf -v aether_char '%%%02X' "'$aether_char"
        aether_out+="$aether_char"
      fi
    done
    builtin printf '\e]7;file://%s%s\a' "${AETHER_HOST:-$HOST}" "$aether_out"
    builtin printf '\e]133;A\a'
    if [[ "$PS1" != *'133;B'* ]]; then
      PS1="$PS1"$'%{\e]133;B\a%}'
    fi
  }
  _aether_preexec() { builtin printf '\e]133;C\a' }
  precmd_functions+=(_aether_precmd)
  preexec_functions+=(_aether_preexec)
fi
