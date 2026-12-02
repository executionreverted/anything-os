# Read-only: socket names, /proc scan cost, opencode activity timestamps (no content).
export XDG_RUNTIME_DIR=/run/user/1000
export HYPRLAND_INSTANCE_SIGNATURE=$(ls -t /run/user/1000/hypr | head -1)
ls -a /run/user/1000/hypr/$HYPRLAND_INSTANCE_SIGNATURE/
echo "procs: $(ls -d /proc/[0-9]* | wc -l)"
s=$(date +%s%N); for f in /proc/[0-9]*/comm; do read -r c < $f; done 2>/dev/null; e=$(date +%s%N); echo "bash comm scan ms: $(( (e-s)/1000000 ))"
python3 - <<'PY'
import os,time
t=time.perf_counter()
for _ in range(20):
    n=0
    for d in os.listdir('/proc'):
        if d.isdigit():
            try:
                c=open(f'/proc/{d}/comm').read().strip()
                if c in('claude','codex','opencode','node'): open(f'/proc/{d}/cmdline','rb').read(); os.readlink(f'/proc/{d}/cwd')
                n+=1
            except Exception: pass
print("python comm+candidate scan avg ms:", round((time.perf_counter()-t)/20*1000,2), "procs", n)
PY
echo "shell session id matches opencode session row: $(sqlite3 -readonly ~/.local/share/opencode/opencode.db "select count(*) from session where id='$(cat ~/.local/state/os-shell/session)'")"
sqlite3 -readonly ~/.local/share/opencode/opencode.db "select (strftime('%s','now')*1000 - max(time_updated))/1000 || ' s since last session update', count(*) from session; select directory, count(*) from session group by directory;"
echo "db-wal age s: $(( $(date +%s) - $(stat -c %Y ~/.local/share/opencode/opencode.db-wal) ))"
python3 -c "import sqlite3;print('python sqlite ro ok', sqlite3.connect('file:'+__import__('os').path.expanduser('~/.local/share/opencode/opencode.db')+'?mode=ro',uri=True).execute('select count(*) from session').fetchone())"
