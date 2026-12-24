-- RaKit SQLite development baseline (001). Add schema changes in migration 002 or later.
-- Storage applies this file transactionally and records the schema version.
-- Settings and Notes live in files. Credentials live in Keychain.

-- Shared history
-- --------------

-- Shared host autocomplete. The app refreshes recency by reinserting an address.
CREATE TABLE host_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    address TEXT NOT NULL COLLATE NOCASE UNIQUE CHECK (length(address) BETWEEN 1 AND 253)
);

-- Action identifiers for the command palette. Higher IDs are more recent.
CREATE TABLE palette_recents (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    target TEXT NOT NULL UNIQUE CHECK (length(CAST(target AS BLOB)) BETWEEN 1 AND 64)
);

-- Network Tools
-- -------------

-- New hosts stay idle until the user starts monitoring.
CREATE TABLE ping_hosts (
    id INTEGER PRIMARY KEY AUTOINCREMENT CHECK (id > 0),
    address TEXT NOT NULL COLLATE NOCASE UNIQUE CHECK (length(address) BETWEEN 1 AND 253),
    alias TEXT NOT NULL DEFAULT '' CHECK (length(alias) <= 80),
    sort_order INTEGER NOT NULL DEFAULT 0,
    resume_on_startup INTEGER NOT NULL DEFAULT 0 CHECK (resume_on_startup IN (0, 1))
);

-- A noReply incident is open. Recovery records an end time and elapsed duration.
CREATE TABLE ping_incidents (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    host_id INTEGER NOT NULL REFERENCES ping_hosts(id) ON DELETE CASCADE,
    started_at INTEGER NOT NULL CHECK (started_at >= 0),
    ended_at INTEGER CHECK (ended_at >= 0),
    duration_ms INTEGER CHECK (duration_ms >= 0),
    outcome TEXT NOT NULL CHECK (outcome IN ('noReply', 'recovered', 'interrupted')),
    CHECK (outcome != 'noReply' OR (ended_at IS NULL AND duration_ms IS NULL)),
    CHECK (outcome != 'recovered' OR (ended_at IS NOT NULL AND duration_ms IS NOT NULL))
);

-- Supports newest-first history and retention per host.
CREATE INDEX ping_incidents_host ON ping_incidents(host_id, id DESC);

-- Completed traces store structured hop data and a Unix timestamp in milliseconds.
CREATE TABLE traceroute_results (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    completed_at INTEGER NOT NULL DEFAULT (unixepoch() * 1000),
    result_json TEXT NOT NULL CHECK (length(CAST(result_json AS BLOB)) <= 65536)
);

-- SSH
-- ---

-- Keychain holds credentials. A NULL port defers to OpenSSH configuration.
CREATE TABLE ssh_hosts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    label TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 80),
    address TEXT NOT NULL CHECK (length(address) BETWEEN 1 AND 253),
    username TEXT NOT NULL DEFAULT '' CHECK (length(username) <= 64),
    port INTEGER CHECK (port BETWEEN 1 AND 65535),
    credential_ref TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0
);

-- Delete tunnel definitions before removing the host they reference.
CREATE TABLE ssh_tunnels (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    host_id INTEGER NOT NULL REFERENCES ssh_hosts(id) ON DELETE RESTRICT,
    label TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 80),
    local_port INTEGER NOT NULL CHECK (local_port BETWEEN 1024 AND 65535),
    remote_host TEXT NOT NULL CHECK (length(remote_host) BETWEEN 1 AND 253),
    remote_port INTEGER NOT NULL CHECK (remote_port BETWEEN 1 AND 65535),
    sort_order INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX ssh_tunnels_host ON ssh_tunnels(host_id);

-- Removing a host also clears its favorite entry.
CREATE TABLE tray_ssh_favorites (
    host_id INTEGER PRIMARY KEY REFERENCES ssh_hosts(id) ON DELETE CASCADE
);

-- Terminal
-- --------

-- An empty host identifies local history. SSH entries use a separate host scope.
CREATE TABLE terminal_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    command TEXT NOT NULL CHECK (length(CAST(command AS BLOB)) BETWEEN 1 AND 8192),
    cwd TEXT,
    completed_at INTEGER CHECK (completed_at IS NULL OR completed_at >= 0),
    duration_ms REAL CHECK (duration_ms IS NULL OR duration_ms >= 0),
    exit_code INTEGER CHECK (exit_code IS NULL OR exit_code >= 0),
    session_id TEXT,
    host TEXT NOT NULL DEFAULT '',
    started_at INTEGER CHECK (started_at IS NULL OR started_at >= 0),
    execution_key TEXT
);

-- A tracked execution has one history row across start and completion.
CREATE UNIQUE INDEX terminal_history_execution
    ON terminal_history (execution_key)
    WHERE execution_key IS NOT NULL;

CREATE INDEX terminal_history_host ON terminal_history (host, id);

-- A single versioned layout snapshot stores tab and pane metadata.
CREATE TABLE terminal_workspace (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    version INTEGER NOT NULL CHECK (version = 1),
    data_json TEXT NOT NULL CHECK (length(CAST(data_json AS BLOB)) <= 16384)
);

-- Plain commands keep empty arguments. Templates store their argument definitions as JSON.
CREATE TABLE saved_commands (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL CHECK (length(CAST(name AS BLOB)) BETWEEN 1 AND 128),
    command TEXT NOT NULL CHECK (length(CAST(command AS BLOB)) BETWEEN 1 AND 8192),
    template INTEGER NOT NULL DEFAULT 0 CHECK (template IN (0,1)),
    arguments_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(arguments_json) AND length(CAST(arguments_json AS BLOB)) <= 16384)
);

-- Database Workspace
-- ------------------

-- Each SQLite path has one profile. PostgreSQL passwords are stored in Keychain.
CREATE TABLE database_profiles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    label TEXT NOT NULL,
    target TEXT NOT NULL CHECK (json_valid(target)),
    sqlite_path TEXT UNIQUE,
    credential_ref TEXT UNIQUE
);

CREATE TABLE database_snippets (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL CHECK (length(CAST(name AS BLOB)) BETWEEN 1 AND 128),
    sql TEXT NOT NULL CHECK (length(CAST(sql AS BLOB)) BETWEEN 1 AND 16384),
    dialect TEXT NOT NULL CHECK (dialect IN ('sqlite', 'postgres'))
);

-- One linked folder per profile. Device and inode identify the directory.
CREATE TABLE database_query_links (
    profile_id INTEGER PRIMARY KEY REFERENCES database_profiles(id) ON DELETE CASCADE,
    link_id TEXT NOT NULL,
    path TEXT NOT NULL,
    device INTEGER NOT NULL,
    inode INTEGER NOT NULL
);

-- The empty scope denotes the workspace folder. Linked folders use their link ID.
CREATE TABLE database_query_targets (
    owner_id INTEGER NOT NULL REFERENCES database_profiles(id) ON DELETE CASCADE,
    scope TEXT NOT NULL,
    relative_path BLOB NOT NULL,
    target_id INTEGER NOT NULL REFERENCES database_profiles(id) ON DELETE CASCADE,
    PRIMARY KEY (owner_id, scope, relative_path)
);

-- Unlinking clears execution targets for that link while preserving query files.
CREATE TRIGGER delete_linked_query_targets
AFTER DELETE ON database_query_links
BEGIN
    DELETE FROM database_query_targets
    WHERE owner_id = OLD.profile_id
      AND scope = OLD.link_id;
END;

-- System Monitor
-- --------------

-- A single layout row stores card order, column widths, and visibility preferences.
CREATE TABLE system_monitor_layout (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    card_order TEXT NOT NULL,
    column_widths TEXT,
    kpi_width INTEGER CHECK (kpi_width BETWEEN 1 AND 360),
    visibility TEXT
);
