# Shared by the window tests: a virtual screen and a few helpers.
export DISPLAY=:9; unset WAYLAND_DISPLAY; B=$HOME/.local/bin/onramp; cp $1 $B; mkdir -p /shots; R=$HOME/.local/share/onramp
Xvfb :9 -screen 0 700x760x24 >/dev/null 2>&1 & sleep .8; openbox >/dev/null 2>&1 & sleep .4
mkdir -p $R; echo '{"tray":false,"updates":false}' > $R/settings.json; exec 2>/tmp/stderr
link(){ echo "arubadp:/provision?data=$(echo -n '{"token":"'$1'","config_endpoint":"https://x.arubanetworks.com/config"}' | base64 -w0 | sed 's/=/%3D/g;s/+/%2B/g')"; }
LINK=$(link once) OTHER=$(link other)
ok(){ if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fi; }
win(){ xdotool search --onlyvisible --name '^Onramp$' | tail -1; }
start(){ "$B" "$@" & PID=$!; W=; for i in $(seq 100); do W=$(win); [ -n "$W" ] && break; sleep .02; done; sleep .5; }
shot(){ import -window $W /shots/$1.png; }
click(){ xdotool mousemove --window $W $1 $2 click 1; sleep ${3:-.45}; }
differ(){ compare -metric AE "/shots/$1.png$3" "/shots/$2.png$3" null: 2>&1; }
asked(){ grep -c "$1" /tmp/server.log; }
# clicks Continue on the confirm page and waits until it asks about the network; the next click there agrees
agree(){ local n=$(asked /pass); click 90 245 .1; until_ "[ \$(asked /pass) -gt $n ]"; sleep .9; }
profiles(){ ls $NM/*.profile 2>/dev/null | wc -l; }
until_(){ for i in $(seq 100); do eval "$1" && return 0; sleep .1; done; return 1; }
close(){ xdotool windowactivate --sync $W; xdotool key --clearmodifiers alt+F4; }
