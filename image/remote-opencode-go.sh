# Loads secrets.env, lists which models OpenCode sees and runs a short test.
set -a; . ~/.config/os/secrets.env; set +a
export PATH="$HOME/.npm-global/bin:$PATH"
cd ~ || exit 1
echo "== models (opencode)"
opencode models 2>/dev/null | grep -vE 'free$' | head -40
echo "== total: $(opencode models 2>/dev/null | wc -l)"
