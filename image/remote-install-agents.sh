# Installs Node and the agent CLIs on the VM/laptop (as user cnr, npm global prefix ~/.npm-global).
# The npm cache is cleaned after each package (to keep space free on small disks).
sudo pacman -S --noconfirm --needed nodejs npm git ripgrep >/dev/null 2>&1
sudo pacman -Scc --noconfirm >/dev/null 2>&1
rm -rf ~/.npm/_cacache ~/.npm/_logs
echo "node $(node --version), npm $(npm --version)"
npm config set prefix "$HOME/.npm-global"
grep -q npm-global ~/.bashrc 2>/dev/null || echo 'export PATH="$HOME/.npm-global/bin:$PATH"' >> ~/.bashrc
export PATH="$HOME/.npm-global/bin:$PATH"
echo "free space at start: $(df -h / --output=avail | tail -1)"
for p in @anthropic-ai/claude-code opencode-ai @openai/codex @zed-industries/claude-code-acp @zed-industries/codex-acp; do
  if npm install -g --no-fund --no-audit "$p" >/tmp/npm.log 2>&1; then
    echo "installed: $p  (remaining: $(df -h / --output=avail | tail -1 | tr -d ' '))"
  else
    echo "ERROR: $p"; tail -3 /tmp/npm.log
  fi
  npm cache clean --force >/dev/null 2>&1
done
echo "== versions"
claude --version 2>&1 | head -1
opencode --version 2>&1 | head -1
codex --version 2>&1 | head -1
du -sh ~/.npm-global 2>/dev/null
df -h / | tail -1
