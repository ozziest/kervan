-- Sign-in (src/auth.rs). Only an argon2id hash of a password is kept; NULL = cannot sign in
-- with a password (users made by POST /api/users).
ALTER TABLE users ADD COLUMN password_hash VARCHAR(255);
ALTER TABLE users ADD COLUMN email_verified_at DATETIME(6);

-- Sessions, refresh tokens and one-use mail tokens. Only digests of tokens are stored.
CREATE TABLE auth_sessions (
    id BIGINT AUTO_INCREMENT PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users (id),
    kind VARCHAR(20) NOT NULL,
    token_hash VARCHAR(64) NOT NULL UNIQUE,
    family VARCHAR(64) NOT NULL,
    label VARCHAR(100),
    created_at DATETIME(6) NOT NULL,
    expires_at DATETIME(6),
    used_at DATETIME(6)
);
CREATE INDEX auth_sessions_user_id ON auth_sessions (user_id);
CREATE INDEX auth_sessions_family ON auth_sessions (family);
