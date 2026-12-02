-- Synthetic OpenCode 1.19 database (tables and JSON shapes as found on the dev VM; values invented).
CREATE TABLE project (id TEXT PRIMARY KEY, worktree TEXT NOT NULL, vcs TEXT, name TEXT, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL);
CREATE TABLE session (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL, workspace_id TEXT, parent_id TEXT, slug TEXT, directory TEXT NOT NULL, path TEXT,
  title TEXT NOT NULL, version TEXT NOT NULL, share_url TEXT, summary_additions INTEGER, summary_deletions INTEGER, summary_files INTEGER,
  cost REAL, tokens_input INTEGER, tokens_output INTEGER, tokens_reasoning INTEGER, tokens_cache_read INTEGER, tokens_cache_write INTEGER,
  permission TEXT, agent TEXT, model TEXT,
  time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, time_compacting INTEGER, time_archived INTEGER
);
CREATE INDEX session_parent_idx ON session (parent_id);
CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT NOT NULL, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, data TEXT NOT NULL);
CREATE INDEX message_session_idx ON message (session_id, time_created, id);
CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT NOT NULL, session_id TEXT NOT NULL, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, data TEXT NOT NULL);
CREATE INDEX part_message_idx ON part (message_id, id);
CREATE INDEX part_session_idx ON part (session_id);
CREATE TABLE account (id TEXT PRIMARY KEY, data TEXT);

INSERT INTO project VALUES ('global', '/', NULL, NULL, 1796100000000, 1796100000000);

INSERT INTO session (id, project_id, parent_id, slug, directory, path, title, version, agent, model, time_created, time_updated)
VALUES ('ses_proj0000000000000000000002', 'global', NULL, 'refactor', '/home/cnr/proj', '/home/cnr/proj', 'Refactor the parser', '1.19.6', 'build',
        '{"id":"claude-sonnet-5","providerID":"anthropic","variant":null}', 1796100000000, 1796100060000);
INSERT INTO session (id, project_id, parent_id, slug, directory, path, title, version, agent, model, time_created, time_updated)
VALUES ('ses_shell000000000000000000001', 'global', NULL, 'shell', '/home/cnr', '/home/cnr', 'New session - 2026-12-02', '1.19.6', 'build',
        '{"id":"gpt-5","providerID":"openai"}', 1796200000000, 1796200090000);
INSERT INTO session (id, project_id, parent_id, slug, directory, path, title, version, agent, model, time_created, time_updated)
VALUES ('ses_child000000000000000000003', 'global', 'ses_proj0000000000000000000002', 'child', '/home/cnr/proj', '/home/cnr/proj', 'Subagent', '1.19.6', 'general', NULL, 1796100010000, 1796100020000);
INSERT INTO session (id, project_id, parent_id, slug, directory, path, title, version, agent, model, time_created, time_updated, time_archived)
VALUES ('ses_old0000000000000000000004', 'global', NULL, 'old', '/home/cnr', '/home/cnr', 'Archived', '1.19.6', 'build', NULL, 1796000000000, 1796000010000, 1796000020000);

INSERT INTO message VALUES ('msg_a0001', 'ses_proj0000000000000000000002', 1796100001000, 1796100001000,
  '{"role":"user","agent":"build","model":{"providerID":"anthropic","modelID":"claude-sonnet-5"},"summary":{"diffs":[]},"time":{"created":1796100001000}}');
INSERT INTO message VALUES ('msg_a0002', 'ses_proj0000000000000000000002', 1796100002000, 1796100050000,
  '{"role":"assistant","agent":"build","mode":"build","providerID":"anthropic","modelID":"claude-sonnet-5","parentID":"msg_a0001","path":{"cwd":"/home/cnr/proj","root":"/home/cnr/proj"},"cost":0.01,"tokens":{"input":10,"output":20,"reasoning":0,"total":30,"cache":{"read":0,"write":0}},"finish":"stop","time":{"created":1796100002000,"completed":1796100050000}}');
INSERT INTO message VALUES ('msg_b0001', 'ses_shell000000000000000000001', 1796200001000, 1796200001000,
  '{"role":"user","agent":"build","model":{"providerID":"openai","modelID":"gpt-5"},"time":{"created":1796200001000}}');
INSERT INTO message VALUES ('msg_b0002', 'ses_shell000000000000000000001', 1796200002000, 1796200090000,
  '{"role":"assistant","agent":"build","mode":"build","providerID":"openai","modelID":"gpt-5","parentID":"msg_b0001","path":{"cwd":"/home/cnr","root":"/"},"cost":0,"tokens":{"input":1,"output":1,"reasoning":0,"total":2,"cache":{"read":0,"write":0}},"time":{"created":1796200002000}}');

INSERT INTO part VALUES ('prt_a0001', 'msg_a0001', 'ses_proj0000000000000000000002', 1796100001000, 1796100001000,
  '{"type":"text","text":"refactor the parser into modules","time":{"start":1796100001000,"end":1796100001000}}');
INSERT INTO part VALUES ('prt_a0001b', 'msg_a0001', 'ses_proj0000000000000000000002', 1796100001000, 1796100001000,
  '{"type":"text","text":"<file>injected context</file>","synthetic":true}');
INSERT INTO part VALUES ('prt_a0002', 'msg_a0002', 'ses_proj0000000000000000000002', 1796100002000, 1796100002000, '{"type":"step-start"}');
INSERT INTO part VALUES ('prt_a0003', 'msg_a0002', 'ses_proj0000000000000000000002', 1796100003000, 1796100004000,
  '{"type":"reasoning","text":"thinking about modules","time":{"start":1796100003000,"end":1796100004000}}');
INSERT INTO part VALUES ('prt_a0004', 'msg_a0002', 'ses_proj0000000000000000000002', 1796100005000, 1796100006000,
  '{"type":"text","text":"Splitting the parser into lexer and grammar modules.","time":{"start":1796100005000,"end":1796100006000}}');
INSERT INTO part VALUES ('prt_a0005', 'msg_a0002', 'ses_proj0000000000000000000002', 1796100007000, 1796100009000,
  '{"type":"tool","tool":"bash","callID":"call_1","state":{"status":"completed","input":{"command":"cargo check","description":"Check"},"output":"ok","title":"cargo check","metadata":{"output":"ok","exit":0,"truncated":false},"time":{"start":1796100007000,"end":1796100009000}}}');
INSERT INTO part VALUES ('prt_a0006', 'msg_a0002', 'ses_proj0000000000000000000002', 1796100010000, 1796100011000,
  '{"type":"tool","tool":"edit","callID":"call_2","state":{"status":"error","input":{"filePath":"/home/cnr/proj/src/parser.rs","oldString":"a","newString":"b"},"error":"oldString not found","time":{"start":1796100010000,"end":1796100011000}}}');
INSERT INTO part VALUES ('prt_a0007', 'msg_a0002', 'ses_proj0000000000000000000002', 1796100050000, 1796100050000,
  '{"type":"step-finish","reason":"stop","cost":0.01,"tokens":{"input":10,"output":20}}');
INSERT INTO part VALUES ('prt_b0001', 'msg_b0001', 'ses_shell000000000000000000001', 1796200001000, 1796200001000,
  '{"type":"text","text":"what is using the disk?","time":{"start":1796200001000,"end":1796200001000}}');

-- A session with OpenCode's placeholder title (the list shows its first prompt) and an empty one (hidden).
INSERT INTO session (id, project_id, parent_id, slug, directory, path, title, version, agent, model, time_created, time_updated)
VALUES ('ses_dflt0000000000000000000005', 'global', NULL, 'dflt', '/home/cnr', '/home/cnr', 'New session - 2026-12-01T10:00:00.000Z', '1.19.6', 'build', NULL, 1796000100000, 1796000200000);
INSERT INTO session (id, project_id, parent_id, slug, directory, path, title, version, agent, model, time_created, time_updated)
VALUES ('ses_empty000000000000000000006', 'global', NULL, 'empty', '/home/cnr', '/home/cnr', 'New session - 2026-12-01T11:00:00.000Z', '1.19.6', 'build', NULL, 1796000300000, 1796000300000);
INSERT INTO message VALUES ('msg_c0001', 'ses_dflt0000000000000000000005', 1796000100500, 1796000100500,
  '{"role":"user","agent":"build","model":{"providerID":"openai","modelID":"gpt-5"},"time":{"created":1796000100500}}');
INSERT INTO part VALUES ('prt_c0000', 'msg_c0001', 'ses_dflt0000000000000000000005', 1796000100500, 1796000100500,
  '{"type":"text","text":"<system-reminder>ctx</system-reminder>","synthetic":true}');
INSERT INTO part VALUES ('prt_c0001', 'msg_c0001', 'ses_dflt0000000000000000000005', 1796000100500, 1796000100500,
  '{"type":"text","text":"why is the build slow?","time":{"start":1796000100500,"end":1796000100500}}');
