-- The Computer Use Manager: Windows computers whose agent connects to the hub.
INSERT INTO servers(id,slug,name,description,kind,config,enabled,created_at,updated_at,native) VALUES
 ('native-computer','native-computer-'||lower(hex(randomblob(3))),'Computer Use Manager','Mouse, keyboard, windows and browser of your Windows computers','rest','{"prefix":""}',0,0,0,'computer');

CREATE TABLE computers (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  -- SHA-256 of the token that only the agent has. NULL after the access was taken away.
  token_hash TEXT,
  enabled INTEGER NOT NULL DEFAULT 1,
  -- Permissions, limits, approvals and picture quality.
  rules TEXT NOT NULL DEFAULT '{}',
  -- What the agent said about itself at the last connection.
  info TEXT NOT NULL DEFAULT '{}',
  created_by TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  last_seen_at INTEGER
);

CREATE TABLE computer_workflows (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  description TEXT NOT NULL DEFAULT '',
  -- JSON: the actions, with {{placeholders}} in their texts.
  actions TEXT NOT NULL,
  created_by TEXT NOT NULL DEFAULT '',
  updated_at INTEGER NOT NULL,
  runs INTEGER NOT NULL DEFAULT 0,
  last_run_at INTEGER
);
