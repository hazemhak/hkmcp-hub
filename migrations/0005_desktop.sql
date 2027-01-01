-- Remote Desktop to the computers of the Windows Manager. A computer without a row has it turned off.
CREATE TABLE native_desktops (
  target_id TEXT PRIMARY KEY REFERENCES native_targets(id) ON DELETE CASCADE,
  enabled INTEGER NOT NULL DEFAULT 0,
  port INTEGER NOT NULL DEFAULT 3389,
  -- Empty signs in with the account of the SSH connection.
  username TEXT NOT NULL DEFAULT '',
  -- The password of `username`, encrypted.
  secret BLOB,
  updated_at INTEGER NOT NULL
) WITHOUT ROWID;
