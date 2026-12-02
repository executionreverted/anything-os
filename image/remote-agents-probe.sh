#!/bin/bash
# Read-only probe of agent session storage (OpenCode first, plus Claude Code / Codex presence).
# Prints names, sizes, schemas and JSON KEYS only - never values or transcript text.
D=~/.local/share/opencode
echo "== opencode version: $(opencode --version 2>/dev/null | head -1)"
echo "== which: $(command -v opencode) python3=$(command -v python3) sqlite3=$(command -v sqlite3) jq=$(command -v jq)"
echo "== top-level $D"
ls -la "$D" 2>/dev/null | awk '{print $5, $9}'
echo "== tree (dirs, depth 3, with file counts)"
find "$D" -maxdepth 3 -type d 2>/dev/null | while read -r d; do echo "$(find "$d" -maxdepth 1 -type f | wc -l) files  $d"; done | head -60
echo "== db/sqlite files"
find "$D" ~/.local/state/opencode ~/.cache/opencode -maxdepth 3 \( -name '*.db' -o -name '*.sqlite*' -o -name '*.db-wal' \) -printf '%s %p\n' 2>/dev/null
echo "== storage sample names"
for sub in project session message part session_diff todo; do
  p="$D/storage/$sub"; [ -d "$p" ] || continue
  echo "-- $sub: $(find "$p" -type f | wc -l) files; sample:"
  find "$p" -type f -printf '%s %P\n' | head -3
done

keys() { # print keys (recursive paths, types) of a JSON file, no values
  python3 - "$1" <<'PY'
import json,sys
def walk(o,p=""):
    if isinstance(o,dict):
        for k,v in o.items():
            q=f"{p}.{k}" if p else k
            print(f"  {q}: {type(v).__name__}")
            if isinstance(v,(dict,list)): walk(v,q)
    elif isinstance(o,list) and o:
        walk(o[0],p+"[]")
walk(json.load(open(sys.argv[1])))
PY
}
for sub in project session message part; do
  f=$(find "$D/storage/$sub" -type f -name '*.json' 2>/dev/null | head -1)
  [ -n "$f" ] && { echo "== keys of $sub file (${f#$D/})"; keys "$f"; }
done
# a part per type
if [ -d "$D/storage/part" ]; then
  echo "== part types (counts)"
  find "$D/storage/part" -type f -name '*.json' | head -400 | xargs -r python3 -c 'import json,sys,collections;print(collections.Counter(json.load(open(f)).get("type") for f in sys.argv[1:]))'
  for t in text tool reasoning step-start step-finish; do
    f=$(grep -l "\"type\": *\"$t\"" $(find "$D/storage/part" -type f -name '*.json' | head -400) 2>/dev/null | head -1)
    [ -n "$f" ] && { echo "== keys of part type=$t"; keys "$f"; }
  done
fi

DB=$(ls "$D"/*.db 2>/dev/null | head -1)
if [ -n "$DB" ]; then
  echo "== sqlite $DB schema + counts + JSON keys of data columns"
  python3 - "$DB" <<'PY'
import sqlite3,sys,json
c=sqlite3.connect(f"file:{sys.argv[1]}?mode=ro",uri=True)
for (n,s) in c.execute("select name,sql from sqlite_master where type in ('table','index') order by type desc,name"):
    print(s if s else n)
for (t,) in c.execute("select name from sqlite_master where type='table'"):
    try:
        cols=[r[1] for r in c.execute(f'pragma table_info("{t}")')]
        print(f"-- {t}: {c.execute(f'select count(*) from \"{t}\"').fetchone()[0]} rows")
        row=c.execute(f'select * from "{t}" limit 1').fetchone()
        if row:
            for col,v in zip(cols,row):
                if isinstance(v,str) and v[:1] in "{[":
                    try:
                        o=json.loads(v)
                        if isinstance(o,dict): print(f"   {col} json keys: {sorted(o.keys())}")
                    except Exception: pass
        if t=="part" and "data" in cols:
            ts={}
            for (v,) in c.execute('select data from part limit 2000'):
                try:
                    o=json.loads(v); ty=o.get("type")
                    if ty not in ts: ts[ty]=sorted(o.keys())
                except Exception: pass
            for ty,k in ts.items(): print(f"   part type={ty}: {k}")
        if t=="message" and "data" in cols:
            rs={}
            for (v,) in c.execute('select data from message limit 500'):
                try:
                    o=json.loads(v); r=o.get("role")
                    if r not in rs: rs[r]=sorted(o.keys())
                except Exception: pass
            for r,k in rs.items(): print(f"   message role={r}: {k}")
    except Exception as e: print(f"-- {t}: err {e}")
PY
fi

echo "== os-shell ACP session file"
ls -la ~/.local/state/os-shell/ 2>/dev/null | awk '{print $5, $9}'
[ -f ~/.local/state/os-shell/session ] && echo "session id length: $(wc -c < ~/.local/state/os-shell/session), prefix: $(head -c 4 ~/.local/state/os-shell/session)"

echo "== running agent processes (comm + args, truncated)"
ps -eo pid,ppid,etimes,comm,args --no-headers | grep -E 'opencode|claude|codex' | grep -v grep | cut -c1-160
for p in $(pgrep -f opencode); do echo "pid $p cwd=$(readlink /proc/$p/cwd) exe=$(readlink /proc/$p/exe)"; done

echo "== opencode CLI help (session-related)"




echo "== other harnesses present?"
ls -d ~/.claude/projects ~/.codex/sessions ~/.codex/history.jsonl 2>/dev/null
echo "== disk"; df -h / | tail -1

# ---- details pass (still keys/types/counts only) ----
OC=~/.npm-global/bin/opencode
echo "== opencode bin: $(ls -la $OC 2>/dev/null | awk '{print $9,$10,$11}') version: $($OC --version 2>/dev/null)"
$OC --help 2>&1 | grep -vE '^\s*$' | head -40
echo "--"; $OC session --help 2>&1 | head -20
echo "--"; $OC session list --help 2>&1 | head -20
echo "--"; $OC export --help 2>&1 | head -12
echo "--"; $OC run --help 2>&1 | grep -iE 'session|continue|fork|format' | head
DB=~/.local/share/opencode/opencode.db
python3 - "$DB" <<'PY'
import sqlite3,sys,json,collections
c=sqlite3.connect(f"file:{sys.argv[1]}?mode=ro",uri=True)
def shape(o,p="",out=None,depth=0):
    if isinstance(o,dict):
        for k,v in o.items():
            q=f"{p}.{k}" if p else k
            out.add(f"{q}:{type(v).__name__}")
            if depth<3: shape(v,q,out,depth+1)
    elif isinstance(o,list) and o and depth<3: shape(o[0],p+"[]",out,depth+1)
    return out
print("== session column fill (non-null counts of 22)")
cols=[r[1] for r in c.execute('pragma table_info(session)')]
for col in cols:
    n=c.execute(f'select count(*) from session where "{col}" is not null and "{col}"!=""').fetchone()[0]
    print(f"   {col}: {n}")
print("   sessions with parent_id (subagent):",c.execute("select count(*) from session where parent_id is not null").fetchone()[0])
print("   distinct directories:",c.execute("select count(distinct directory) from session").fetchone()[0])
print("   title lengths:",[r[0] for r in c.execute("select length(title) from session order by time_updated desc limit 5")])
print("   version values:",[r[0] for r in c.execute("select distinct version from session")])
print("   agent values:",[r[0] for r in c.execute("select distinct agent from session")])
print("   time_updated magnitude (ms?):",c.execute("select max(time_updated) from session").fetchone()[0])
print("   slug sample shape:",[ ''.join('a' if ch.isalpha() else ch for ch in r[0]) for r in c.execute("select slug from session limit 2")])
print("   id prefixes: session",{r[0][:4] for r in c.execute("select id from session")},"message",{r[0][:4] for r in c.execute("select id from message limit 50")},"part",{r[0][:4] for r in c.execute("select id from part limit 50")})
for col in ("metadata","summary_diffs","revert","permission","model"):
    s=set()
    for (v,) in c.execute(f'select "{col}" from session where "{col}" is not null'):
        try: shape(json.loads(v),"",s)
        except Exception: s.add("non-json")
    print(f"   session.{col} shape: {sorted(s)}")
print("== project columns shape");
pc=[r[1] for r in c.execute('pragma table_info(project)')]
row=c.execute('select * from project').fetchone()
print("  ",[(k, type(v).__name__) for k,v in zip(pc,row)])
print("   worktree is '/'?", row[pc.index('worktree')]=='/', "vcs:", row[pc.index('vcs')])
print("== message data shapes by role")
by=collections.defaultdict(set)
for (v,) in c.execute("select data from message"):
    o=json.loads(v); shape(o,"",by[o.get("role")])
for r,s in by.items(): print(f"  {r}: {sorted(s)}")
print("== part data shapes by type")
by=collections.defaultdict(set); cnt=collections.Counter()
for (v,) in c.execute("select data from part"):
    o=json.loads(v); t=o.get("type"); cnt[t]+=1; shape(o,"",by[t])
print("  counts:",dict(cnt))
for t,s in by.items(): print(f"  {t}: {sorted(s)}")
print("  tool names:",dict(collections.Counter(json.loads(v).get("tool") for (v,) in c.execute("select data from part") if json.loads(v).get("type")=="tool")))
print("  tool status values:",dict(collections.Counter(json.loads(v)["state"].get("status") for (v,) in c.execute("select data from part") if json.loads(v).get("type")=="tool")))
print("  finish values:",dict(collections.Counter(json.loads(v).get("finish") for (v,) in c.execute("select data from message") if json.loads(v).get("role")=="assistant")))
print("== event types")
print("  ",dict(collections.Counter(r[0] for r in c.execute("select type from event"))))
s=set()
for (v,) in c.execute("select data from event limit 300"): shape(json.loads(v),"",s)
print("   event data shape:",sorted(s)[:40])
print("== event_sequence owner_id fill:",c.execute("select count(owner_id) from event_sequence").fetchone()[0])
print("== ordering check: message ids sortable with time_created?")
ids=[r for r in c.execute("select id,time_created from message order by time_created limit 50")]
print("  ",[r[0] for r in ids]==sorted(r[0] for r in ids))
PY
echo "== journal mode / wal"; sqlite3 "file:$DB?mode=ro" 'pragma journal_mode;' 2>&1
echo "== os-shell session id is in db?"; python3 -c "
import sqlite3;c=sqlite3.connect('file:$DB?mode=ro',uri=True);sid=open('$HOME/.local/state/os-shell/session').read().strip()
r=c.execute('select count(*) from session where id=?',(sid,)).fetchone()[0];print('found' if r else 'missing', 'msgs:',c.execute('select count(*) from message where session_id=?',(sid,)).fetchone()[0])"
echo "== /proc/<opencode>/environ keys and fds to db"
for p in $(pgrep -x opencode); do echo "pid $p args=$(tr '\0' ' ' </proc/$p/cmdline)"; ls -l /proc/$p/fd 2>/dev/null | grep -oE '/home[^ ]*\.(db|db-wal)' | sort -u; tr '\0' '\n' </proc/$p/environ | cut -d= -f1 | grep -iE 'opencode|session' ; done
ls ~/.local/state/opencode ~/.config/opencode 2>/dev/null
