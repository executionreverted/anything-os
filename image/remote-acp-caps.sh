# ACP: dumps the initialize + session/new results (model/mode/config options). Makes no model call.
set -a; [ -f ~/.config/os/secrets.env ] && . ~/.config/os/secrets.env; set +a
export PATH="$HOME/.npm-global/bin:$PATH"
export OPENCODE_CONFIG=/etc/os/opencode.json
cd ~ || exit 1
cat > /tmp/acp-caps.mjs <<'EOF'
import { spawn } from "node:child_process";
import readline from "node:readline";
const agent = spawn("opencode", ["acp"], { stdio: ["pipe", "pipe", "ignore"] });
let id = 1; const pending = new Map();
const send = (method, params) => new Promise((res) => { const i = id++; pending.set(i, res);
  agent.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: i, method, params }) + "\n"); });
readline.createInterface({ input: agent.stdout }).on("line", (l) => { try { const m = JSON.parse(l);
  if (m.id && pending.has(m.id) && !m.method) { pending.get(m.id)(m.result ?? m.error); pending.delete(m.id); } } catch {} });
const init = await send("initialize", { protocolVersion: 1, clientCapabilities: {} });
console.log("== initialize.agentCapabilities", JSON.stringify(init.agentCapabilities));
const s = await send("session/new", { cwd: process.env.HOME, mcpServers: [] });
const summary = (v) => JSON.stringify(v, (k, x) => Array.isArray(x) && x.length > 8 ? [...x.slice(0, 8), `…(+${x.length - 8})`] : x);
console.log("== session/new keys:", Object.keys(s).join(", "));
for (const k of Object.keys(s)) if (k !== "sessionId") console.log(`-- ${k}:`, summary(s[k]).slice(0, 1500));
agent.kill(); process.exit(0);
EOF
timeout 40 node /tmp/acp-caps.mjs
