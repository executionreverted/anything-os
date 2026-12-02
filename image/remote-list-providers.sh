set -a; . ~/.config/os/secrets.env; set +a
export PATH="$HOME/.npm-global/bin:$PATH"
cd ~ || exit 1
echo "== providers"
opencode models 2>/dev/null | cut -d/ -f1 | sort | uniq -c
echo "== models outside opencode"
opencode models 2>/dev/null | grep -v '^opencode/' | head -40
