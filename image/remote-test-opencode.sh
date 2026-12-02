export PATH="$HOME/.npm-global/bin:$PATH"
cd ~ || exit 1
SECONDS=0
timeout 150 opencode run --print-logs -m opencode/deepseek-v4.1-flash-free \
  'Answer in one sentence: which operating system are you running on? Run the uname -r command and tell me the result too.' \
  </dev/null >/tmp/oc.out 2>/tmp/oc.err
rc=$?
echo "rc=$rc duration=${SECONDS}s"
echo "== stdout"; tail -n 20 /tmp/oc.out
echo "== stderr (last lines)"; grep -viE 'debug' /tmp/oc.err | tail -n 15
