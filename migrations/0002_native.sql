-- Services built into the hub. They are rows in `servers`, so endpoints, tool switches and user limits work for them too.
-- `kind` cannot name them without rebuilding the table, so this column does.
ALTER TABLE servers ADD COLUMN native TEXT;
INSERT INTO servers(id,slug,name,description,kind,config,enabled,created_at,updated_at,native) VALUES
 ('native-ssh','native-ssh-'||lower(hex(randomblob(3))),'SSH Manager','Linux and Unix servers over SSH','rest','{"prefix":""}',0,0,0,'ssh'),
 ('native-windows','native-windows-'||lower(hex(randomblob(3))),'Windows Manager','Windows computers over SSH and PowerShell','rest','{"prefix":""}',0,0,0,'windows');

CREATE TABLE native_credentials (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('password','key')),
  secret BLOB NOT NULL,
  -- Fingerprint of the public half of a key.
  fingerprint TEXT,
  -- May be chosen for other servers too.
  shared INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE native_groups (
  id TEXT PRIMARY KEY,
  manager TEXT NOT NULL CHECK (manager IN ('ssh','windows')),
  name TEXT NOT NULL,
  rule TEXT NOT NULL DEFAULT '{}',
  UNIQUE (manager, name)
);

CREATE TABLE native_targets (
  id TEXT PRIMARY KEY,
  manager TEXT NOT NULL CHECK (manager IN ('ssh','windows')),
  name TEXT NOT NULL COLLATE NOCASE,
  description TEXT NOT NULL DEFAULT '',
  connection TEXT NOT NULL DEFAULT 'ssh' CHECK (connection IN ('ssh','local')),
  host TEXT NOT NULL DEFAULT '',
  port INTEGER NOT NULL DEFAULT 22,
  username TEXT NOT NULL DEFAULT '',
  auth TEXT NOT NULL DEFAULT 'password' CHECK (auth IN ('password','key','agent')),
  credential_id TEXT REFERENCES native_credentials(id),
  group_id TEXT REFERENCES native_groups(id) ON DELETE SET NULL,
  tags TEXT NOT NULL DEFAULT '[]',
  config TEXT NOT NULL DEFAULT '{}',
  rule TEXT NOT NULL DEFAULT '{}',
  enabled INTEGER NOT NULL DEFAULT 1,
  -- What was detected at the last connection.
  facts TEXT,
  last_connected_at INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  UNIQUE (manager, name)
);

CREATE TABLE native_host_keys (
  target_id TEXT PRIMARY KEY REFERENCES native_targets(id) ON DELETE CASCADE,
  host_key TEXT,
  fingerprint TEXT,
  trusted_by TEXT,
  trusted_at INTEGER,
  -- A key that was offered but is not trusted yet.
  seen_key TEXT,
  seen_fingerprint TEXT,
  seen_at INTEGER
) WITHOUT ROWID;

-- What one key or app may do with the managers. The id is key:<id> or app:<name>.
CREATE TABLE native_clients (
  id TEXT PRIMARY KEY,
  mode TEXT NOT NULL DEFAULT '' CHECK (mode IN ('','compact','full','both')),
  rule TEXT NOT NULL DEFAULT '{}',
  -- NULL means every server; otherwise a JSON array of target ids.
  targets TEXT
) WITHOUT ROWID;

CREATE TABLE native_presets (
  id TEXT PRIMARY KEY,
  manager TEXT NOT NULL CHECK (manager IN ('ssh','windows')),
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  command TEXT NOT NULL,
  approval INTEGER NOT NULL DEFAULT 0,
  UNIQUE (manager, name)
);

CREATE TABLE native_approvals (
  id TEXT PRIMARY KEY,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  manager TEXT NOT NULL,
  target TEXT NOT NULL,
  op TEXT NOT NULL,
  user TEXT NOT NULL,
  client TEXT NOT NULL,
  risk TEXT NOT NULL,
  -- The exact parameters, encrypted because they can hold file contents.
  params BLOB,
  -- Covers operation, parameters, targets, client and user.
  hash TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','approved','rejected','used','expired')),
  decided_by TEXT,
  decided_at INTEGER,
  used_at INTEGER
);
CREATE INDEX idx_native_approvals ON native_approvals(hash, state);
CREATE INDEX idx_native_approvals_time ON native_approvals(created_at);

CREATE TABLE native_activity (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  manager TEXT NOT NULL,
  target_id TEXT,
  target TEXT NOT NULL DEFAULT '',
  user TEXT NOT NULL,
  client TEXT NOT NULL,
  op TEXT NOT NULL,
  params TEXT NOT NULL DEFAULT '',
  duration_ms INTEGER NOT NULL DEFAULT 0,
  exit_code INTEGER,
  approval TEXT NOT NULL DEFAULT '',
  ok INTEGER NOT NULL,
  error TEXT
);
CREATE INDEX idx_native_activity_ts ON native_activity(ts);
CREATE INDEX idx_native_activity_target ON native_activity(target_id, id);
