-- Short notes that several tables share (src/tables/notes.rs): target_type says which table a
-- row belongs to ('posts' for now), target_id which row. No foreign key: target_id points at a
-- different table on each row. The index serves "the notes of one post".
CREATE TABLE notes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    target_type VARCHAR(20) NOT NULL,
    target_id INTEGER NOT NULL,
    body TEXT NOT NULL
);
CREATE INDEX notes_target ON notes (target_type, target_id);
