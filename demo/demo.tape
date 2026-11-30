# Each scene: a comment says what to watch, then the keys, then a pause on the result.
# Ctrl+C abandons the line but leaves it on screen, so every result stays visible.
Output demo/demo.gif
Output demo/demo.txt
Set Shell zsh
Set FontSize 20
Set Width 1200
Set Height 720
Set TypingSpeed 120ms
Set Theme "Catppuccin Mocha"

Hide
Type "ZDOTDIR=$PWD/demo zsh -i" Enter
Sleep 1s
Type "clear" Enter
Sleep 300ms
Show

Type "# 1) type 'gs' then SPACE -> becomes 'git status'" Enter
Sleep 1s
Type "gs" Sleep 1s Space Sleep 2s Ctrl+C
Sleep 500ms

Type "# 2) works after sudo too" Enter
Sleep 1s
Type "sudo gs" Sleep 1s Space Sleep 2s Ctrl+C
Sleep 500ms

Type "# 3) '%' in the expansion = where the cursor lands" Enter
Sleep 1s
Type "gcm" Sleep 1s Space Sleep 1.5s Type "fix typo" Sleep 2s Ctrl+C
Sleep 500ms

Type "# 4) global abbreviation: 'G' expands anywhere" Enter
Sleep 1s
Type "ls -la G" Sleep 1s Space Sleep 1.5s Type "toml" Sleep 2s Ctrl+C
Sleep 500ms

Type "# 5) 'gs' as an argument is left alone" Enter
Sleep 1s
Type "echo gs" Sleep 1s Space Sleep 2s Ctrl+C
Sleep 500ms

Type "# 6) Ctrl+SPACE = plain space, no expansion" Enter
Sleep 1s
Type "gs" Sleep 1s Ctrl+@ Sleep 2s Ctrl+C
Sleep 500ms

Type "# 7) add one from the CLI; it works at the next prompt" Enter
Sleep 1s
Type "abx add ll 'ls -lah'" Sleep 500ms Enter Sleep 1.5s
Type "ll" Sleep 1s Space Sleep 2s Ctrl+C
Sleep 3s
