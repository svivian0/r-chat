CREATE TABLE users (
 id INTEGER PRIMARY KEY,
 handle TEXT NOT NULL UNIQUE COLLATE NOCASE,
 name TEXT NOT NULL,
 password_hash TEXT,
 google_sub TEXT UNIQUE,
 is_master INTEGER NOT NULL DEFAULT 0 CHECK(is_master IN (0,1)),
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE sessions (
 token_hash TEXT PRIMARY KEY,
 user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
 expires_at INTEGER NOT NULL
);
CREATE INDEX sessions_user ON sessions(user_id);
CREATE TABLE shops (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 name TEXT NOT NULL,
 theme TEXT NOT NULL,
 description TEXT NOT NULL,
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE memberships (
 shop_id INTEGER NOT NULL REFERENCES shops(id) ON DELETE CASCADE,
 user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
 role TEXT NOT NULL DEFAULT 'member' CHECK(role IN ('member','admin')),
 PRIMARY KEY(shop_id,user_id)
);
CREATE TABLE threads (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 shop_id INTEGER NOT NULL REFERENCES shops(id) ON DELETE CASCADE,
 author_id INTEGER NOT NULL REFERENCES users(id),
 title TEXT NOT NULL,
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX threads_shop ON threads(shop_id,id);
CREATE TABLE messages (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
 author_id INTEGER NOT NULL REFERENCES users(id),
 body TEXT NOT NULL,
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX messages_thread ON messages(thread_id,id);
CREATE TABLE conversations (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 user_low INTEGER NOT NULL REFERENCES users(id),
 user_high INTEGER NOT NULL REFERENCES users(id),
 CHECK(user_low < user_high),
 UNIQUE(user_low,user_high)
);
CREATE TABLE direct_messages (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 author_id INTEGER NOT NULL REFERENCES users(id),
 body TEXT NOT NULL,
 created_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE INDEX dm_conversation ON direct_messages(conversation_id,id);
CREATE TABLE oauth_states (
 state_hash TEXT PRIMARY KEY,
 verifier TEXT NOT NULL,
 expires_at INTEGER NOT NULL
);
