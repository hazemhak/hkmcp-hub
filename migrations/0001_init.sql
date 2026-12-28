CREATE TABLE users (
  id TEXT PRIMARY KEY,
  username TEXT NOT NULL UNIQUE COLLATE NOCASE,
  password_hash TEXT NOT NULL,
  role TEXT NOT NULL CHECK (role IN ('admin','operator','viewer')),
  disabled INTEGER NOT NULL DEFAULT 0,
  totp_secret BLOB,
  totp_enabled INTEGER NOT NULL DEFAULT 0,
  totp_last_step INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  last_login_at INTEGER
);

CREATE TABLE sessions (
  id_hash TEXT PRIMARY KEY,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  csrf TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  last_seen_at INTEGER NOT NULL,
  ip TEXT,
  user_agent TEXT
);
CREATE INDEX idx_sessions_user ON sessions(user_id);

CREATE TABLE settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE settings_history (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  created_at INTEGER NOT NULL,
  user TEXT,
  value TEXT NOT NULL
);

CREATE TABLE servers (
  id TEXT PRIMARY KEY,
  slug TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  kind TEXT NOT NULL CHECK (kind IN ('stdio','http','sse','rest')),
  config TEXT NOT NULL,
  secrets BLOB,
  oauth BLOB,
  enabled INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  registry_id TEXT,
  registry_name TEXT,
  installed_version TEXT,
  previous TEXT,
  previous_secrets BLOB,
  approved_by TEXT
);

CREATE TABLE tools (
  server_id TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  definition TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  read_only INTEGER NOT NULL DEFAULT 0,
  definition_hash TEXT NOT NULL,
  first_seen INTEGER NOT NULL,
  last_seen INTEGER NOT NULL,
  PRIMARY KEY (server_id, name)
) WITHOUT ROWID;

-- Cached prompts, resources and resource templates, so lazy servers can be listed while asleep.
CREATE TABLE server_cache (
  server_id TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  value TEXT NOT NULL,
  PRIMARY KEY (server_id, kind)
) WITHOUT ROWID;

CREATE TABLE groups (
  id TEXT PRIMARY KEY,
  slug TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  enabled INTEGER NOT NULL DEFAULT 1,
  include_all INTEGER NOT NULL DEFAULT 0,
  read_only INTEGER NOT NULL DEFAULT 0,
  expose_resources INTEGER NOT NULL DEFAULT 1,
  expose_prompts INTEGER NOT NULL DEFAULT 1,
  restrict_users INTEGER NOT NULL DEFAULT 0,
  rate_limit_per_min INTEGER NOT NULL DEFAULT 0,
  max_concurrency INTEGER NOT NULL DEFAULT 0,
  timeout_secs INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);
CREATE TABLE group_servers (
  group_id TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
  server_id TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
  -- NULL means every enabled tool; otherwise a JSON array of tool names.
  tools TEXT,
  PRIMARY KEY (group_id, server_id)
) WITHOUT ROWID;
CREATE TABLE group_users (
  group_id TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  read_only INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (group_id, user_id)
) WITHOUT ROWID;
-- Explicit per-user denials.
CREATE TABLE user_tool_denies (
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  server_id TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
  tool TEXT NOT NULL,
  PRIMARY KEY (user_id, server_id, tool)
) WITHOUT ROWID;

CREATE TABLE api_keys (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  prefix TEXT NOT NULL,
  hash TEXT NOT NULL UNIQUE,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  read_only INTEGER NOT NULL DEFAULT 0,
  -- NULL means every group the user can reach; otherwise a JSON array of group ids.
  groups TEXT,
  rate_limit_per_min INTEGER NOT NULL DEFAULT 0,
  expires_at INTEGER,
  revoked_at INTEGER,
  last_used_at INTEGER,
  created_at INTEGER NOT NULL
);
CREATE INDEX idx_api_keys_user ON api_keys(user_id);

CREATE TABLE oauth_clients (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  redirect_uris TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE TABLE oauth_grants (
  id TEXT PRIMARY KEY,
  client_id TEXT NOT NULL,
  client_name TEXT NOT NULL,
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  group_id TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
  resource TEXT NOT NULL,
  read_only INTEGER NOT NULL DEFAULT 0,
  access_hash TEXT NOT NULL UNIQUE,
  access_expires_at INTEGER NOT NULL,
  refresh_hash TEXT NOT NULL UNIQUE,
  previous_refresh_hash TEXT,
  refresh_expires_at INTEGER NOT NULL,
  revoked_at INTEGER,
  created_at INTEGER NOT NULL,
  last_used_at INTEGER
);
CREATE INDEX idx_oauth_prev ON oauth_grants(previous_refresh_hash);

CREATE TABLE audit_log (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  user TEXT,
  action TEXT NOT NULL,
  target TEXT NOT NULL DEFAULT '',
  detail TEXT NOT NULL DEFAULT '',
  ip TEXT,
  ok INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX idx_audit_ts ON audit_log(ts);

CREATE TABLE request_log (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  method TEXT NOT NULL,
  server_id TEXT,
  server TEXT,
  tool TEXT,
  group_slug TEXT,
  user_id TEXT,
  credential TEXT,
  client TEXT,
  ok INTEGER NOT NULL,
  duration_us INTEGER NOT NULL,
  upstream_us INTEGER NOT NULL DEFAULT 0,
  error TEXT
);
CREATE INDEX idx_request_ts ON request_log(ts);
CREATE INDEX idx_request_server ON request_log(server_id, ts);

-- One row per minute and server ('' is the total). hist holds log-scaled latency buckets.
CREATE TABLE metrics_minute (
  minute INTEGER NOT NULL,
  server_id TEXT NOT NULL,
  count INTEGER NOT NULL,
  errors INTEGER NOT NULL,
  sum_us INTEGER NOT NULL,
  hist BLOB NOT NULL,
  PRIMARY KEY (minute, server_id)
) WITHOUT ROWID;

CREATE TABLE registries (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('mcp','npm','pypi','github','docker')),
  url TEXT NOT NULL,
  auth BLOB,
  enabled INTEGER NOT NULL DEFAULT 1,
  builtin INTEGER NOT NULL DEFAULT 0,
  allow_lan INTEGER NOT NULL DEFAULT 0,
  -- Checkpoint: written in the same transaction as the page it describes.
  cursor TEXT,
  pass_since TEXT,
  pass_started TEXT,
  synced_until TEXT,
  last_sync_at INTEGER,
  last_ok_at INTEGER,
  last_error TEXT,
  failures INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE catalog (
  id INTEGER PRIMARY KEY,
  registry_id TEXT NOT NULL REFERENCES registries(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  -- The name without common prefixes, for searching.
  keywords TEXT NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL,
  publisher TEXT NOT NULL,
  version TEXT NOT NULL,
  status TEXT NOT NULL,
  category TEXT NOT NULL,
  transports TEXT NOT NULL,
  packages TEXT NOT NULL,
  needs_auth INTEGER NOT NULL DEFAULT 0,
  installable INTEGER NOT NULL DEFAULT 0,
  icon TEXT,
  repo_url TEXT,
  dedupe_key TEXT NOT NULL,
  published_at TEXT,
  updated_at TEXT,
  -- The sync pass that last saw this row.
  pass TEXT NOT NULL DEFAULT '',
  data TEXT NOT NULL,
  UNIQUE (registry_id, name)
);
CREATE INDEX idx_catalog_updated ON catalog(status, updated_at DESC);
CREATE INDEX idx_catalog_category ON catalog(category);
CREATE INDEX idx_catalog_dedupe ON catalog(dedupe_key);
CREATE VIRTUAL TABLE catalog_fts USING fts5(
  title, keywords, description, publisher,
  content='catalog', content_rowid='id', tokenize='unicode61 remove_diacritics 2', prefix='2 3'
);
CREATE TRIGGER catalog_ai AFTER INSERT ON catalog BEGIN
  INSERT INTO catalog_fts(rowid,title,keywords,description,publisher) VALUES (new.id,new.title,new.keywords,new.description,new.publisher);
END;
CREATE TRIGGER catalog_ad AFTER DELETE ON catalog BEGIN
  INSERT INTO catalog_fts(catalog_fts,rowid,title,keywords,description,publisher) VALUES ('delete',old.id,old.title,old.keywords,old.description,old.publisher);
END;
CREATE TRIGGER catalog_au AFTER UPDATE OF title,keywords,description,publisher ON catalog BEGIN
  INSERT INTO catalog_fts(catalog_fts,rowid,title,keywords,description,publisher) VALUES ('delete',old.id,old.title,old.keywords,old.description,old.publisher);
  INSERT INTO catalog_fts(rowid,title,keywords,description,publisher) VALUES (new.id,new.title,new.keywords,new.description,new.publisher);
END;
CREATE TABLE favorites (
  user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  registry_id TEXT NOT NULL,
  name TEXT NOT NULL,
  PRIMARY KEY (user_id, registry_id, name)
) WITHOUT ROWID;

INSERT INTO groups (id, slug, name, description, include_all, created_at)
VALUES ('default', '', 'Default', 'Every enabled server on the main endpoint', 1, 0);
INSERT INTO registries (id, name, kind, url, builtin) VALUES
 ('official', 'Official MCP Registry', 'mcp', 'https://registry.modelcontextprotocol.io', 1);
INSERT INTO registries (id, name, kind, url, builtin, enabled) VALUES
 ('npm', 'npm', 'npm', 'https://registry.npmjs.org', 1, 0),
 ('pypi', 'PyPI', 'pypi', 'https://pypi.org', 1, 0),
 ('github', 'GitHub', 'github', 'https://api.github.com', 1, 0),
 ('docker', 'Docker MCP Catalog', 'docker', 'https://desktop.docker.com/mcp/catalog/v3/catalog.yaml', 1, 0);
