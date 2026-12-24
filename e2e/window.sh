. /w/lib.sh; python3 /w/seed.py 2; start; shot a1-list
xdotool mousemove --window $W 260 38 click 1; for i in 1 2 3 4 5 6; do import -window $W /shots/anim-$i.png; done; sleep .3; shot a2-settings
ok "page slides" '[ $(md5sum /shots/anim-*.png | cut -d" " -f1 | sort -u | wc -l) -ge 2 ]'
xdotool key Escape; sleep .5; xdotool mousemove --window $W 480 600; sleep .3; shot a3-back; ok "Esc goes back to the same list" '[ $(differ a1-list a3-back) -lt 400 ]'
echo -n "https://x.arubanetworks.com/portal/abc" | xclip -selection clipboard; click 420 38; shot a4-add; : > /tmp/tools.log; click 90 287 1.4; ok "browser opens the page" 'grep -q "xdg-open https://x.arubanetworks.com/portal/abc" /tmp/tools.log'; shot a5-browser
xdotool key Escape; sleep .4; echo -n "my password" | xclip -selection clipboard; click 420 38; shot a6-add-empty; xdotool key Escape; sleep .4
"$B" open "$LINK"; ok "second start hands its link over" '[ $? = 0 ] && [ ! -e $R/pending-link ]'; sleep .6; shot a7-confirm
E=$(asked enroll); agree; shot a7-whose; ok "asks about the network before setting it up" '[ $(asked enroll) = $E ] && [ $(differ a7-confirm a7-whose) -gt 1000 ]'; "$B" open "$LINK"; sleep .6; shot a7-again; ok "another link keeps the page and says why" '[ $(differ a7-whose a7-again "[500x270+0+0]") -lt 50 ] && [ $(differ a7-whose a7-again) -gt 400 ]'
echo slow > /tmp/mode; click 90 245 .3; shot a8-busy; "$B" open "$LINK"; until_ '! grep -q 100 $NM/00000000-0000-4000-8000-000000000000.profile && grep -q cert- $NM/00000000-0000-4000-8000-000000000000.profile'; sleep .9; shot a9-done; : > /tmp/mode
ok "signing in again updates the network, no double" '[ $(ls $R/networks | wc -l) = 2 ] && [ $(profiles) = 2 ]'
ok "no usage report sent" '! grep -q events /tmp/server.log'
# remove the first card, with frames of it closing
click 240 218; shot a10-remove; xdotool mousemove --window $W 82 215 click 1; for i in 1 2 3 4 5 6 7 8; do import -window $W /shots/gone-$i.png; done; sleep .5; shot a11-removed
ok "removed everywhere" '[ $(ls $R/networks | wc -l) = 1 ] && [ $(profiles) = 1 ] && [ ! -e $R/deleted ]'
touch $NM/00000000-0000-4000-8000-000000000001.active $(ls $R/networks/*/network.json); sleep 3.7; shot a12-live; ok "follows outside changes by itself" '[ $(differ a11-removed a12-live) -gt 300 ]'
# another sign-in is finished in the browser while this one is being set up
"$B" open "$LINK"; sleep .6; agree; E=$(asked enroll); echo slow > /tmp/mode; click 90 245 .3; "$B" open "$OTHER"; until_ '[ $(asked enroll) -gt $E ]'; sleep 1.6; : > /tmp/mode; shot a13-next
ok "another sign-in during setup waits its turn" '[ $(profiles) = 2 ] && [ $(differ a7-confirm a13-next "[500x270+0+0]") -lt 50 ]'
close; wait $PID; ok "closes cleanly" '[ $? = 0 ]'; grep -v "xdg desktop\|BadWindow" /tmp/stderr | grep -i "panic" 
# the icon comes back when the window opens (no real icon on this screen, so a stand-in program notes that it was started)
"$B" setup; echo '{"tray":true,"installed":"9.9.9"}' > $R/settings.json; mv $B $B.real; printf '#!/bin/sh\necho "$*" >> /tmp/started\n' > $B; chmod +x $B
"$B.real" & PID=$!; sleep 1.5; ok "opening the window brings a missing icon back" 'grep -qx tray /tmp/started'; kill $PID
