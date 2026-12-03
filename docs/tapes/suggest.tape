# abx suggest finds abbreviations in your history, abx add saves one.
Output docs/suggest.gif
Source docs/tapes/common.tape
Set Height 560

Hide
Type "source docs/tapes/demo-env.zsh docs/tapes/suggest.toml docs/tapes/suggest_history" Enter
Sleep 1.5s
Ctrl+L
Show

Sleep 600ms
Type "abx suggest .zsh_history --limit 5" Sleep 400ms Enter Sleep 3s
Type "abx add dcud 'docker compose up -d'" Sleep 400ms Enter Sleep 1.5s
Type "dcud" Sleep 500ms Space Sleep 2s
