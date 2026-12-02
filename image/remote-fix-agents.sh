# Manually runs the install (postinstall) scripts that npm did not run.
export PATH="$HOME/.npm-global/bin:$PATH"
G=$HOME/.npm-global/lib/node_modules
echo "npm ignore-scripts: $(npm config get ignore-scripts)"
for pkg in @anthropic-ai/claude-code opencode-ai; do
  dir=$G/$pkg
  script=$(node -e "const p=require('$dir/package.json'); console.log((p.scripts||{}).postinstall||'')")
  echo "== $pkg postinstall: $script"
  if [ -n "$script" ]; then (cd "$dir" && sh -c "$script" 2>&1 | tail -3); fi
done
echo "== versions"
claude --version 2>&1 | head -1
opencode --version 2>&1 | head -1
codex --version 2>&1 | head -1
df -h / | tail -1
