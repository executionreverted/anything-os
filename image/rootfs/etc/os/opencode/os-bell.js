// os-bell for OpenCode: rings the OS Doorbell when a session goes idle (done) or asks for a
// permission (blocked). Opt-in: link it into ~/.config/opencode/plugins/ (see the os-system skill).
// The shell's own agent runs with OS_BELL_OFF=1 (it already reports over ACP), so it stays quiet there.
import { spawn } from "node:child_process";

const BELL = "/usr/local/bin/os-bell";

function ring(args) {
  if (process.env.OS_BELL_OFF) return;
  try {
    spawn(BELL, ["--harness", "opencode", ...args], { stdio: "ignore", detached: true }).unref();
  } catch {}
}

export const OsBell = async ({ directory }) => {
  const cwd = typeof directory === "string" ? directory : process.cwd();
  return {
    event: async ({ event }) => {
      const sid = String(event?.properties?.sessionID ?? "");
      if (event?.type === "session.idle") {
        ring(["--state", "done", "--session", sid, "--cwd", cwd]);
      } else if (event?.type === "permission.asked") {
        ring(["--state", "blocked", "--session", sid, "--cwd", cwd, "--title", String(event.properties?.permission ?? "")]);
      }
    },
  };
};
