. /w/lib.sh; python3 /w/seed.py 2; PAGE=https://x.arubanetworks.com/portal/abc; X=$DISPLAY; unset DISPLAY; ESC=$(printf '\033')
# starts "onramp add" with its output in /tmp/out and waits for the text $2; type answers on fd 5
add(){ cat /tmp/out >> /tmp/all; rm -f /tmp/in; mkfifo /tmp/in; "$B" add "$1" < /tmp/in > /tmp/out 2>&1 & A=$!; exec 5>/tmp/in; until_ "grep -q '$2' /tmp/out"; }
nothing(){ [ -z "$(ls "$R/networks")" ] && [ $(profiles) = 0 ]; }
"$B" list > /tmp/list; ok "lists names, IDs and dates" 'grep -q "^Campus-Secure  [0-9a-f]*  Connected$" /tmp/list && grep -q "^Example High School · sam@example.edu$" /tmp/list && grep -q "^Good until .* (9 days left)$" /tmp/list'
ok "color on a screen, none in a file" '! grep -q "$ESC" /tmp/list && script -qc "$B list" /dev/null | grep -q "$ESC"'
"$B" connect Office-WiFi > /tmp/out; ok "connects by name" 'grep -q "Connected to Office-WiFi" /tmp/out && [ -e $NM/00000000-0000-4000-8000-000000000001.active ]'
"$B" renew Campus-Secure > /tmp/out; ok "renews by name" 'grep -q "Campus-Secure renewed" /tmp/out && [ $(asked enroll) = 1 ]'
ok "shares the link" '[ "$("$B" share Campus-Secure)" = $PAGE ]'
ok "a wrong name changes nothing" '! "$B" remove Nowhere && [ $(profiles) = 2 ]'
"$B" settings notifications off > /tmp/out; ok "changes a setting" 'grep -q "\"notifications\": false" $R/settings.json && grep -q "^notifications *off" /tmp/out'
ok "refuses an unknown setting" '! "$B" settings wifi off && ! "$B" settings icon maybe'
"$B" remove Campus-Secure > /tmp/out; "$B" remove Office-WiFi; ok "removes by name" 'grep -q "Campus-Secure removed" /tmp/out && nothing'
ok "says what to do when the list is empty" '"$B" list | grep -q "onramp add"'
# the whole way in, without a screen
: > /tmp/tools.log; E=$(asked enroll); add $PAGE "in your browser"; ok "browser opens the page" 'grep -q "xdg-open $PAGE" /tmp/tools.log'
"$B" open "arubadp:/provision?data=nonsense"; sleep .5; ok "a broken link doesn't end the wait" 'kill -0 $A && grep -q "Unreadable" /tmp/out'
"$B" open "$LINK"; ok "the sign-in comes back to the terminal" '[ $? = 0 ] && until_ "grep -q y/n /tmp/out" && grep -q "Example High School · sam@example.edu" /tmp/out'
echo >&5; sleep .5; ok "Enter alone is no answer" 'kill -0 $A && [ $(asked enroll) = $E ] && nothing'
echo y >&5; wait $A; ok "sets it up after a yes" '[ $? = 0 ] && [ $(profiles) = 1 ] && grep -q "Campus-Secure is ready" /tmp/out'
"$B" remove Campus-Secure; E=$(asked enroll)
add "$LINK" y/n; echo n >&5; wait $A; ok "nothing is set up after a no" '[ $? = 0 ] && grep -q "Nothing was set up" /tmp/out && [ $(asked enroll) = $E ] && nothing'
"$B" add "$LINK" < /dev/null > /tmp/out; ok "nor when nobody can answer" 'grep -q "Nothing was set up" /tmp/out && [ $(asked enroll) = $E ] && nothing'
ok "refuses other sites" '! "$B" add https://example.com/arubanetworks.com'
# a server without a desktop
mkdir -p /run/systemd/system /tmp/bare; printf '#!/bin/sh\nexit 3\n' > /tmp/bare/xdg-mime; cp /tmp/bare/xdg-mime /tmp/bare/xdg-open; chmod +x /tmp/bare/*; O=$PATH; PATH=/tmp/bare:$PATH; : > /tmp/tools.log
add "$LINK" y/n; echo y >&5; wait $A; ok "works on a server, with the daily check" '[ $? = 0 ] && [ $(profiles) = 1 ] && grep -q "enable --now onramp.timer" /tmp/tools.log'
add $PAGE "in your browser"; ok "without a browser it shows the page and keeps waiting" 'grep -qx $PAGE /tmp/out && kill -0 $A'; kill $A; PATH=$O; rmdir /run/systemd/system
# together with the window
export DISPLAY=$X; add $PAGE "in your browser"; t=$(date +%s%N); start; ms=$(( ($(date +%s%N)-t)/1000000 )); ok "Onramp still opens while a terminal waits ($ms ms)" '[ -n "$W" ] && [ $ms -lt 2000 ]'; wait $A; ok "and the terminal leaves it to the window" 'grep -q "window is open now" /tmp/out'
shot t1; "$B" open "$LINK"; sleep .8; shot t2; ok "which then gets the sign-in" '[ $(differ t1 t2) -gt 1000 ]'
"$B" add $PAGE < /dev/null > /tmp/out; ok "with a window open, the terminal sends you there" 'grep -q "already open in a window" /tmp/out'
# settings changed in a terminal while the window is open: a switch in the window must not undo them
"$B" settings updates on > /dev/null; sleep 3.5; xdotool key --window $W Escape; sleep .5; click 260 38; shot t3; click 200 179; sleep .4; shot t4; ok "the window keeps what a terminal changed" 'grep -q "\"notifications\": true" $R/settings.json && grep -q "\"updates\": true" $R/settings.json'; kill $PID; wait $PID
# on a real terminal, typed ahead while the browser is open
unset DISPLAY; "$B" remove Campus-Secure > /dev/null; E=$(asked enroll); rm -f /tmp/in; mkfifo /tmp/in; script -qfc "$B add $PAGE" /tmp/pty < /tmp/in > /dev/null 2>&1 & A=$!; exec 5>/tmp/in; until_ 'grep -q "in your browser" /tmp/pty'
echo y >&5; sleep .5; "$B" open "$LINK"; until_ 'grep -q y/n /tmp/pty'; sleep 1.5; ok "a yes typed too early doesn't count" '[ $(asked enroll) = $E ] && nothing'
echo y >&5; until_ 'grep -q "is ready" /tmp/pty'; ok "a real yes does" '[ $(profiles) = 1 ] && [ $(asked enroll) = $((E+1)) ]'
cat /tmp/out >> /tmp/all; ok "no crash along the way" '! grep -i panic /tmp/stderr /tmp/all /tmp/pty'
