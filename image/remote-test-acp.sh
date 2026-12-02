# ACP smoke test: starts an agent over ACP (JSON-RPC, stdio), opens a session and sends a prompt.
# Usage: bash remote-test-acp.sh <opencode|claude|codex>
export PATH="$HOME/.npm-global/bin:$PATH"
AGENT=${1:-opencode}
mkdir -p ~/.config/opencode
[ -f ~/.config/opencode/opencode.json ] || \
  printf '{\n  "$schema": "https://opencode.ai/config.json",\n  "model": "opencode/deepseek-v4.1-flash-free"\n}\n' > ~/.config/opencode/opencode.json

case "$AGENT" in
  opencode) CMD="opencode acp" ;;
  claude)   CMD="claude-code-acp" ;;
  codex)    CMD="codex-acp" ;;
  *) echo "unknown agent: $AGENT"; exit 1 ;;
esac

cat > /tmp/acp-smoke.mjs <<'EOF'
import { spawn } from "node:child_process";
import readline from "node:readline";

const [cmd, ...args] = process.argv[2].split(" ");
const agent = spawn(cmd, args, { stdio: ["pipe", "pipe", "pipe"] });
agent.stderr.on("data", () => {});
let nextId = 1;
const pending = new Map();
const t0 = Date.now();
const ms = () => `${((Date.now() - t0) / 1000).toFixed(1)}s`;

function send(method, params) {
  const id = nextId++;
  agent.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
}
function reply(id, result) {
  agent.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\n");
}

let text = "";
const tools = [];
readline.createInterface({ input: agent.stdout }).on("line", (line) => {
  let msg;
  try { msg = JSON.parse(line); } catch { return; }
  if (msg.id !== undefined && pending.has(msg.id) && !msg.method) {
    const p = pending.get(msg.id); pending.delete(msg.id);
    msg.error ? p.reject(new Error(JSON.stringify(msg.error))) : p.resolve(msg.result);
  } else if (msg.method === "session/update") {
    const u = msg.params.update;
    if (u.sessionUpdate === "agent_message_chunk" && u.content?.type === "text") text += u.content.text;
    if (u.sessionUpdate === "tool_call") tools.push(u.title || u.kind || "tool");
  } else if (msg.method === "session/request_permission") {
    // Test: print the permission request and auto-approve the first "allow" option.
    console.log(`PERMISSION REQUESTED (${ms()}): ${msg.params.toolCall?.title} | options: ${msg.params.options.map((o) => o.kind).join(", ")}`);
    const opt = msg.params.options.find((o) => o.kind?.startsWith("allow")) || msg.params.options[0];
    reply(msg.id, { outcome: { outcome: "selected", optionId: opt.optionId } });
  } else if (msg.id !== undefined && msg.method) {
    reply(msg.id, null);
  }
});

const timer = setTimeout(() => { console.log(`TIMEOUT (${ms()})`); agent.kill(); process.exit(2); }, 150000);
try {
  const init = await send("initialize", {
    protocolVersion: 1,
    clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
  });
  console.log(`initialize ok (${ms()}) protocol=${init.protocolVersion} auth=${JSON.stringify((init.authMethods || []).map((a) => a.id))}`);
  const s = await send("session/new", { cwd: process.env.HOME, mcpServers: [] });
  console.log(`session/new ok (${ms()}) id=${s.sessionId}`);
  const r = await send("session/prompt", {
    sessionId: s.sessionId,
    prompt: [{ type: "text", text: process.env.ACP_PROMPT || "Answer in one sentence: run the uname -r command and tell me the kernel version." }],
  });
  console.log(`session/prompt done (${ms()}) stopReason=${r.stopReason}`);
  console.log(`tools: ${tools.join(", ") || "-"}`);
  console.log(`answer: ${text.trim()}`);
} catch (e) {
  console.log(`ERROR (${ms()}): ${e.message}`);
}
clearTimeout(timer);
agent.kill();
process.exit(0);
EOF

[ -f /etc/os/opencode.json ] && export OPENCODE_CONFIG=/etc/os/opencode.json
echo "== ACP test: $AGENT ($CMD)"
if [ "${2:-}" = permissions ]; then
  export ACP_PROMPT="Run only this command and report its output in one word: ls ~ | head -3"
  echo "-- safe command (no permission should be requested)"
  node /tmp/acp-smoke.mjs "$CMD"
  export ACP_PROMPT="Run only this command and report its output in one word: sudo whoami"
  echo "-- sudo (permission should be requested)"
  node /tmp/acp-smoke.mjs "$CMD"
  export ACP_PROMPT="Run only this command: rm -f /tmp/os-perm-test.txt"
  echo "-- rm (permission should be requested)"
  node /tmp/acp-smoke.mjs "$CMD"
else
  node /tmp/acp-smoke.mjs "$CMD"
fi
