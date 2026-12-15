# AetherTerm shell integration for bash, loaded with --rcfile.
# --rcfile replaces the normal startup files, so load those first.
if [[ -n "$AETHER_LOGIN" ]]; then
  unset AETHER_LOGIN
  [[ -r /etc/profile ]] && source /etc/profile
  for _aether_file in ~/.bash_profile ~/.bash_login ~/.profile; do
    if [[ -r "$_aether_file" ]]; then
      source "$_aether_file"
      break
    fi
  done
  unset _aether_file
elif [[ -r ~/.bashrc ]]; then
  source ~/.bashrc
fi

_aether_prompt_start() {
  local aether_status=$? LC_ALL=C aether_out='' aether_char aether_i
  for (( aether_i = 0; aether_i < ${#PWD}; aether_i++ )); do
    aether_char="${PWD:aether_i:1}"
    case "$aether_char" in
      [a-zA-Z0-9/._~-]) aether_out+="$aether_char" ;;
      *) printf -v aether_char '%%%02X' "'$aether_char"; aether_out+="${aether_char/FFFFFFFFFFFFFF/}" ;;
    esac
  done
  printf '\e]133;D;%d\a\e]7;file://%s%s\a\e]133;A\a' "$aether_status" "${AETHER_HOST:-$HOSTNAME}" "$aether_out"
  return $aether_status
}
_aether_prompt_end() {
  [[ "$PS1" == *'133;B'* ]] || PS1="$PS1"'\[\e]133;B\a\]'
}
# On lines of their own: the user's commands may end in a semicolon.
PROMPT_COMMAND="_aether_prompt_start${PROMPT_COMMAND:+
$PROMPT_COMMAND}
_aether_prompt_end"
# PS0 needs bash 4.4; older versions work without command blocks.
PS0='\e]133;C\a'"$PS0"
