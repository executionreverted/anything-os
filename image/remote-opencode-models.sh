export PATH="$HOME/.npm-global/bin:$PATH"
echo "== auth"
opencode auth list 2>&1 | head -10
echo "== free / deepseek models"
opencode models 2>&1 | grep -iE 'free|deepseek' | head -25
echo "== total models: $(opencode models 2>/dev/null | wc -l)"
