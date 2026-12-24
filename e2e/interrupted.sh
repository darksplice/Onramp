. /w/lib.sh; echo slow > /tmp/mode; start open "$LINK"; F=$PID; agree; click 90 245 .4; close; sleep .3
ok "window closes at once" '[ -z "$(win)" ]'; ok "while work continues" 'kill -0 $F'
start; ok "a new window opens meanwhile" '[ -n "$W" ]'; wait $F; ok "work finished after closing" '[ $? = 0 ] && [ $(profiles) = 1 ]'; ok "told by notification" 'grep -q "notify-send.*is ready" /tmp/tools.log'
sleep 3.5; shot b1-new-window; close; wait $PID
# the server fails twice, then works
echo 503x2 > /tmp/mode; start; click 175 218 3; ok "two server hiccups go unnoticed" '[ $(grep -c "enroll" /tmp/server.log) = 2 ]'; shot b2-hiccup
# connection gone: sign-in is kept for another try
close; wait $PID; rm -rf $R/networks/* $NM/*; cp /etc/hosts /tmp/hosts; echo "127.0.0.1 localhost" > /etc/hosts; start open "$LINK"; click 90 245 4; shot b3-offline; ok "says it is offline, nothing half made" "[ \$(profiles) = 0 ]"; cat /tmp/hosts > /etc/hosts; : > /tmp/mode; agree; click 90 245 2.5; shot b4-retried; ok "offline, then the same sign-in works" '[ $(profiles) = 1 ]'
# signed in, but NetworkManager is off: nothing lost
close; wait $PID; rm -rf $R/networks/* $NM/*; export NM_OFF=1; start open "$LINK"; agree; E=$(asked enroll); click 90 245 2; shot b5-unfinished; ok "no certificate used up" '[ $(asked enroll) = $E ]'; ok "kept as unfinished" '[ $(ls $R/networks | wc -l) = 1 ] && [ $(profiles) = 0 ]'; close; wait $PID; unset NM_OFF; start; click 82 218 2; shot b6-finished; ok "Finish completes it without signing in" '[ $(profiles) = 1 ]'
# the power went out after the profile was made but before that was written down
close; wait $PID; I=$(ls $R/networks); sed -i 's/"profile": ".*"/"profile": ""/;s/"generation": [0-9]*/"generation": 0/' $R/networks/$I/network.json; "$B" remove $I; ok "removing a half-added network takes its profile along" '[ $(profiles) = 0 ] && [ -z "$(ls $R/networks)" ]'
