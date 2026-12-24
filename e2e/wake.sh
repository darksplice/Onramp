. /w/lib.sh; python3 /w/seed.py 2; exec 2>&1; I=$(grep -l Office $R/networks/*/network.json)
cp /etc/hosts /tmp/hosts; echo "127.0.0.1 localhost" > /etc/hosts; ( sleep 20; cat /tmp/hosts > /etc/hosts ) &
t=$(date +%s); $B renew --if-due; ok "offline when it woke up, renewed by itself after $(( $(date +%s)-t )) s" '[ $? = 0 ] && grep -q "certificate renewed" /tmp/tools.log'
ok "only the network that was due" '[ $(grep -c enroll /tmp/server.log) = 1 ]'
# no systemd here: the window starts the check when it is overdue
touch -d "27 hours ago" $R/checked; echo > /tmp/server.log; start; sleep 1; ok "overdue check is started by the window" '[ $(( $(date +%s) - $(stat -c %Y $R/checked) )) -lt 5 ]'; kill $PID
