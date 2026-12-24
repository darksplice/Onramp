#!/bin/bash
# starts the pretend server, then runs the given command with a clean home
export HOME=/tmp/h NM=/tmp/nm PATH=/w/bin:$PATH; mkdir -p $HOME/.local/bin $NM
python3 /w/mock.py >/tmp/mock.err 2>&1 & for i in $(seq 100); do [ -e /tmp/ready ] && break; sleep .1; done; [ -e /tmp/ready ] || cat /tmp/mock.err
"$@"
