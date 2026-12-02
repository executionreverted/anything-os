# Tries the models one by one with a short request (secrets.env is loaded). Usage: bash remote-try-models.sh [model...]
set -a; [ -f ~/.config/os/secrets.env ] && . ~/.config/os/secrets.env; set +a
export PATH="$HOME/.npm-global/bin:$PATH"
cd ~ || exit 1
MODELS="${*:-opencode/deepseek-v4.1-flash opencode/glm-5.3-flash opencode/kimi-k2.5 opencode/qwen3.6-coder opencode/gemini-3.8-flash}"
for m in $MODELS; do
  SECONDS=0
  out=$(timeout 60 opencode run -m "$m" 'Just write "ok".' </dev/null 2>&1 | grep -v '^\s*$' | tail -n 1)
  echo "$m (${SECONDS}s): ${out:0:110}"
done
