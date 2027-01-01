-- Every device has its own switch for AI apps, and there are two more services with devices: VMware ESXi and Synology NAS.

-- The list of managers is a CHECK, which SQLite only changes with a new table. Everything that points at these tables
-- is copied first, because dropping a table also applies its ON DELETE rules.
CREATE TEMP TABLE keep_keys AS SELECT * FROM native_host_keys;
CREATE TEMP TABLE keep_targets AS SELECT * FROM native_targets;
CREATE TEMP TABLE keep_groups AS SELECT * FROM native_groups;
CREATE TEMP TABLE keep_presets AS SELECT * FROM native_presets;
DROP TABLE native_host_keys;
DROP TABLE native_targets;
DROP TABLE native_groups;
DROP TABLE native_presets;

CREATE TABLE native_groups (
  id TEXT PRIMARY KEY,
  manager TEXT NOT NULL,
  name TEXT NOT NULL,
  rule TEXT NOT NULL DEFAULT '{}',
  UNIQUE (manager, name)
);
CREATE TABLE native_targets (
  id TEXT PRIMARY KEY,
  manager TEXT NOT NULL,
  name TEXT NOT NULL COLLATE NOCASE,
  description TEXT NOT NULL DEFAULT '',
  connection TEXT NOT NULL DEFAULT 'ssh' CHECK (connection IN ('ssh','local','https')),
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
  facts TEXT,
  last_connected_at INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  -- Whether AI apps may know about this device and use it.
  mcp_enabled INTEGER NOT NULL DEFAULT 0,
  UNIQUE (manager, name)
);
-- For ESXi and Synology the "host key" is the SHA-256 fingerprint of the pinned certificate.
CREATE TABLE native_host_keys (
  target_id TEXT PRIMARY KEY REFERENCES native_targets(id) ON DELETE CASCADE,
  host_key TEXT,
  fingerprint TEXT,
  trusted_by TEXT,
  trusted_at INTEGER,
  seen_key TEXT,
  seen_fingerprint TEXT,
  seen_at INTEGER
) WITHOUT ROWID;
CREATE TABLE native_presets (
  id TEXT PRIMARY KEY,
  manager TEXT NOT NULL,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  command TEXT NOT NULL,
  approval INTEGER NOT NULL DEFAULT 0,
  UNIQUE (manager, name)
);
INSERT INTO native_groups(id,manager,name,rule) SELECT id,manager,name,rule FROM keep_groups;
-- A device that apps can use now stays usable. One that is off, or whose manager is off, starts without AI access.
INSERT INTO native_targets(id,manager,name,description,connection,host,port,username,auth,credential_id,group_id,tags,config,rule,enabled,facts,last_connected_at,created_at,updated_at,mcp_enabled)
 SELECT t.id,t.manager,t.name,t.description,t.connection,t.host,t.port,t.username,t.auth,t.credential_id,t.group_id,t.tags,t.config,t.rule,t.enabled,t.facts,t.last_connected_at,t.created_at,t.updated_at,
  t.enabled AND EXISTS(SELECT 1 FROM servers s WHERE s.native=t.manager AND s.enabled) FROM keep_targets t;
INSERT INTO native_host_keys SELECT * FROM keep_keys;
INSERT INTO native_presets(id,manager,name,description,command,approval) SELECT id,manager,name,description,command,approval FROM keep_presets;
DROP TABLE keep_keys;
DROP TABLE keep_targets;
DROP TABLE keep_groups;
DROP TABLE keep_presets;

ALTER TABLE computers ADD COLUMN mcp_enabled INTEGER NOT NULL DEFAULT 0;
UPDATE computers SET mcp_enabled=1 WHERE enabled=1 AND token_hash IS NOT NULL AND EXISTS(SELECT 1 FROM servers WHERE native='computer' AND enabled);

-- Whether an AI app did it, for "last used by AI".
ALTER TABLE native_activity ADD COLUMN mcp INTEGER NOT NULL DEFAULT 0;
UPDATE native_activity SET mcp=1 WHERE client<>'Dashboard';
CREATE INDEX idx_native_activity_mcp ON native_activity(target_id, ts) WHERE mcp=1;

-- Shown to administrators until one of them closes it.
INSERT INTO settings(key,value)
 SELECT 'device_access_notice', json_object('on', sum(m), 'off', sum(1-m)) FROM (SELECT mcp_enabled AS m FROM native_targets UNION ALL SELECT mcp_enabled FROM computers) HAVING count(*)>0;

INSERT INTO servers(id,slug,name,description,kind,config,enabled,created_at,updated_at,native) VALUES
 ('native-esxi','native-esxi-'||lower(hex(randomblob(3))),'VMware ESXi','ESXi hosts, virtual machines, storage, networking, snapshots and automated installations','rest','{"prefix":""}',0,0,0,'esxi'),
 ('native-synology','native-synology-'||lower(hex(randomblob(3))),'Synology NAS','Synology NAS: files, storage, containers, backups, cameras, photos and network','rest','{"prefix":""}',0,0,0,'synology'),
 ('native-infrastructure','native-infrastructure-'||lower(hex(randomblob(3))),'Infrastructure','Work across your devices: overview, health, transfers, backups and new servers','rest','{"prefix":""}',0,0,0,'infrastructure');

-- Long work that outlives a request: installations, transfers, backups. Kept after a restart.
CREATE TABLE native_tasks (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  title TEXT NOT NULL,
  -- JSON array of the ids of every device that takes part.
  targets TEXT NOT NULL DEFAULT '[]',
  user_id TEXT NOT NULL,
  user TEXT NOT NULL,
  client_id TEXT NOT NULL,
  client TEXT NOT NULL,
  -- Started by an AI app, so it ends when one of its devices loses AI access.
  mcp INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL DEFAULT 'running' CHECK (state IN ('running','done','failed','cancelled','interrupted')),
  step TEXT NOT NULL DEFAULT '',
  percent INTEGER NOT NULL DEFAULT 0,
  -- What was asked for, without secrets, and the report.
  input TEXT NOT NULL DEFAULT '{}',
  steps TEXT NOT NULL DEFAULT '[]',
  result TEXT,
  error TEXT,
  created_at INTEGER NOT NULL,
  ended_at INTEGER
);
CREATE INDEX idx_native_tasks ON native_tasks(created_at);

CREATE TABLE esxi_profiles (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  -- Encrypted, because the script and the product key may be private.
  config BLOB NOT NULL,
  created_by TEXT NOT NULL DEFAULT '',
  updated_at INTEGER NOT NULL
);
